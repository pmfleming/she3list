//! Serialized workspace lifecycle. Callers get the projection, never this policy.
mod handoff;
#[expect(
    clippy::disallowed_methods,
    reason = "the journal of the workspaces, a file that only this daemon reads is JSON until it is in the store (job 12)"
)]
mod journal;
mod presentation;
mod refusal;
mod shortcut;
#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    reason = "the answers of Hyprland are JSON, and so is the journal until it is in the store (job 12)"
)]
mod tests;

use anyhow::{Context as _, Result, ensure};
use bar_api::compositor::workspaces::{
    CloseRecord, CloseStatus, Command, Done, FocusRequest, Here, NotDone, Recorded, Reservation,
    ReservationStatus, Step, Target, Which,
};
use journal::{Entry, Journal};
use refusal::{
    need, no, not_guarded, not_ordered, not_seen, number_is_right, request_is_right, unconfirmed,
};
use shelllist_daemon_core::{
    field_name,
    socket::Rule,
    workspace_wire::{self as wire, Context, Create, Lease, Placement, Purpose},
};
use shelllist_hyprland::{Client, workspace as compositor};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::{Mutex, MutexGuard};

use crate::{
    activity::refusal::{Cause, check},
    daemon::work::Work,
};
pub use shortcut::{CommandKind, run_command};

fn enabled() -> bool {
    std::env::var("SHELLLIST_TEMPORARY_WORKSPACES").as_deref() != Ok("0")
}

struct Loaded {
    journal: Journal,
    path: PathBuf,
    /// A save failed, so memory may differ from disk. Nothing more is written
    /// from this copy; the next operation reloads the journal instead.
    stale: bool,
    pins_cleaned: bool,
    empty_since: handoff::EmptySince,
}

pub(crate) struct Service {
    pub(crate) changed: Arc<tokio::sync::Notify>,
    /// What the daemon waits for when it goes away.
    pub(crate) work: Work,
    client: Client,
    loaded: Mutex<Option<Loaded>>,
    writer: String,
    journal_root: Option<PathBuf>,
    handoff_events: std::sync::Mutex<handoff::Events>,
}

impl Default for Service {
    fn default() -> Self {
        Self {
            changed: Arc::new(tokio::sync::Notify::new()),
            work: Work::default(),
            client: Client::default(),
            loaded: Mutex::new(None),
            writer: new_epoch(),
            journal_root: None,
            handoff_events: Default::default(),
        }
    }
}

impl Loaded {
    async fn save(&mut self) -> Result<()> {
        ensure!(
            !self.stale,
            "workspace journal must be reloaded after a persistence failure"
        );
        if let Err(error) = self.journal.save(&self.path).await {
            tracing::warn!(error = %format_args!("{error:#}"), "workspace journal could not be saved; reloading it on the next operation");
            self.stale = true;
            return Err(error);
        }
        Ok(())
    }
}

// Owned by the sole bar daemon within one exact compositor session.
const PIN_PREFIX: &str = "shelllist-bar-workspace-";

impl Service {
    async fn initialize<'a>(
        &self,
        slot: &'a mut Option<Loaded>,
        snapshot: &compositor::Snapshot,
    ) -> Result<&'a mut Loaded> {
        // Recover from a failed save the way a restart would: reload what is
        // durably on disk, where load fences every earlier placement writer
        // and pending close. Effects only follow a successful save, so nothing
        // unrecorded was dispatched. If disk is still failing, this fails too
        // and the next operation tries again.
        if slot.as_ref().is_some_and(|loaded| loaded.stale) {
            tracing::info!("reloading the workspace journal after a persistence failure");
            *slot = None;
        }
        let loaded = match slot {
            Some(loaded) => loaded,
            empty => {
                let root = self
                    .journal_root
                    .clone()
                    .or_else(|| std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from))
                    .context("runtime directory required")?;
                // instance_signature has already validated this path component.
                let path = root
                    .join("bar-daemon")
                    .join(format!("workspaces-{}.json", snapshot.session));
                let journal = Journal::load(&path, &snapshot.session)?;
                let loaded = empty.insert(Loaded {
                    journal,
                    path,
                    stale: false,
                    pins_cleaned: false,
                    empty_since: Default::default(),
                });
                loaded.save().await?;
                loaded
            }
        };
        need!(
            loaded.journal.session == snapshot.session,
            Changed,
            "compositor session changed"
        );
        Ok(loaded)
    }

    // Called under the loaded mutex, before either path can create new pins.
    // A failed or uncertain release is safe to retry: no new pins were admitted.
    async fn prepare_pins(&self, loaded: &mut Loaded) -> Result<()> {
        if !loaded.pins_cleaned {
            let cleaned =
                compositor::execute(&self.client, &compositor::release_prefix(PIN_PREFIX)?).await;
            cleaned.map_err(|error| not_ordered(error, NotDone::NoCompositor))?;
            loaded.pins_cleaned = true;
        }
        Ok(())
    }

    /// How the compositor is now, and what this daemon has of it. Nobody else has either
    /// while the guard is there.
    async fn look(&self) -> Result<(MutexGuard<'_, Option<Loaded>>, compositor::Snapshot)> {
        let mut guard = self.loaded.lock().await;
        let snapshot = compositor::snapshot(&self.client).await.map_err(not_seen)?;
        self.initialize(&mut guard, &snapshot).await?;
        Ok((guard, snapshot))
    }

    /// Nothing of a reservation or a lease is looked at: it is what the user asked for.
    pub async fn focus(&self, request: &FocusRequest) -> Result<()> {
        number_is_right(request.workspace_id, field_name!("workspace_id"))?;
        let (id, here) = (request.workspace_id, request.on_current_monitor);
        let command = shelllist_hyprland::lua::focus_workspace(id, here)?;
        let focused = shelllist_hyprland::lua::execute(&self.client, &command).await;
        focused.map_err(|error| not_ordered(error, NotDone::NoCompositor))
    }

    pub async fn command(self: &Arc<Self>, command: Command) -> Result<Done> {
        let result = async {
            let (mut guard, snapshot) = self.look().await?;
            self.run(ready(&mut guard)?, &snapshot, command).await
        }
        .await;
        self.changed.notify_one();
        result
    }

    pub async fn context(&self, monitor: Option<&str>) -> Result<Here> {
        let (_guard, snapshot) = self.look().await?;
        Ok(Here {
            context: invoking_context(&snapshot, monitor)?,
            request_id: new_epoch(),
        })
    }

    pub async fn create(&self, request: Create) -> Result<Reservation> {
        let result = async {
            let (mut guard, snapshot) = self.look().await?;
            self.reserve(ready(&mut guard)?, &snapshot, request).await
        }
        .await;
        self.changed.notify_one();
        result
    }

    pub async fn place(&self, request: Placement) -> Result<()> {
        let result = async {
            let (mut guard, snapshot) = self.look().await?;
            self.bring(ready(&mut guard)?, &snapshot, request).await
        }
        .await;
        self.changed.notify_one();
        result
    }

    pub async fn release(&self, lease: Lease) -> Result<()> {
        let result = async {
            let (mut guard, snapshot) = self.look().await?;
            self.give_back(ready(&mut guard)?, &snapshot, &lease).await
        }
        .await;
        self.changed.notify_one();
        result
    }

    pub async fn close(self: &Arc<Self>, request: wire::Close) -> Result<CloseRecord> {
        let result = async {
            let (mut guard, snapshot) = self.look().await?;
            self.empty(ready(&mut guard)?, &snapshot, request).await
        }
        .await;
        self.changed.notify_one();
        result
    }

    pub async fn operation(&self, query: &wire::Lookup) -> Result<Recorded> {
        let (mut guard, snapshot) = self.look().await?;
        let journal = &ready(&mut guard)?.journal;
        need!(
            query.session == snapshot.session,
            NoRequest,
            "stale session"
        );
        if let Some(record) = journal.reservations.get(&query.request_id) {
            return Ok(Recorded::Reservation(Box::new(record.clone())));
        }
        let close = journal.closes.get(&query.request_id).cloned();
        close
            .map(Recorded::Close)
            .ok_or_else(|| no(NotDone::NoRequest, "workspace operation not found"))
    }

    async fn run(
        self: &Arc<Self>,
        loaded: &mut Loaded,
        snapshot: &compositor::Snapshot,
        command: Command,
    ) -> Result<Done> {
        if let Some(done) = replay(&loaded.journal, &command)? {
            return Ok(done);
        }
        let context = invoking_context(snapshot, command.monitor.as_deref())?;
        let request_id = command.request_id.unwrap_or_else(new_epoch);
        match command.step {
            Step::Focus(which) => self.select(loaded, snapshot, which, false, &context).await,
            Step::Move(which) => self.select(loaded, snapshot, which, true, &context).await,
            Step::Create => {
                let request = Create {
                    request_id,
                    context,
                    purpose: Purpose::LandingPad,
                    workspace_id: None,
                    origin: "Workspace".into(),
                    icon: "workspace".into(),
                };
                let made = self.reserve(loaded, snapshot, request).await?;
                Ok(Done::Created(Box::new(made)))
            }
            Step::Close => {
                let request = wire::Close {
                    request_id,
                    context,
                };
                let closing = self.empty(loaded, snapshot, request).await?;
                Ok(Done::Closing(closing))
            }
            Step::Next => self.step(loaded, snapshot, &context, true).await,
            Step::Previous => self.step(loaded, snapshot, &context, false).await,
        }
    }

    /// Focuses, or moves the active window to, one workspace on this monitor.
    async fn select(
        &self,
        loaded: &mut Loaded,
        snapshot: &compositor::Snapshot,
        which: Which,
        moving: bool,
        context: &Context,
    ) -> Result<Done> {
        let id = match which {
            Which::Position(position) => {
                let least = Rule::Range {
                    least: 1,
                    most: u32::MAX.into(),
                };
                let sentence = "positions begin with one";
                check(position > 0, field_name!("step"), least, sentence)?;
                let ids = local_ids(&loaded.journal, snapshot, &context.monitor);
                let there = ids.get(position as usize - 1).copied();
                there.ok_or_else(|| {
                    no(
                        NotDone::NoWorkspace,
                        "workspace bar position does not exist on this monitor",
                    )
                })?
            }
            Which::Id(id) => id,
        };
        number_is_right(id, field_name!("step"))?;
        need!(!loaded.journal.closing(id), Closing, "workspace is closing");
        need!(
            !on_other_monitor(snapshot, id, &context.monitor),
            NoWorkspace,
            "workspace belongs to another monitor"
        );
        let retained = loaded
            .journal
            .entries
            .get(&id)
            .is_some_and(|e| e.keep_until_closed && e.monitor == context.monitor);
        let materialize = id <= 5 || retained;
        need!(
            materialize
                || snapshot
                    .workspaces
                    .iter()
                    .any(|w| w.id == Some(id) && w.monitor == context.monitor),
            NoWorkspace,
            "workspace does not exist on this monitor"
        );
        let expression = compositor::select_local(
            &context.monitor,
            context.workspace_id,
            id,
            moving,
            materialize,
        )?;
        self.order(&expression).await?;
        if moving
            && !snapshot
                .windows
                .iter()
                .any(|w| w.mapped && w.workspace.id == Some(id))
            && let Some(entry) = loaded.journal.entries.get_mut(&id)
        {
            // Preserve the observed empty transition even if event
            // coalescing sees only the newly occupied destination.
            entry.cue_empty = true;
            loaded.save().await.map_err(unconfirmed)?;
        }
        Ok(if moving {
            Done::Moved { workspace_id: id }
        } else {
            Done::Focused { workspace_id: id }
        })
    }

    async fn order(&self, expression: &shelllist_hyprland::Lua) -> Result<()> {
        let done = compositor::execute(&self.client, expression).await;
        done.map_err(not_guarded)
    }

    /// Cycles through this monitor's bar order.
    async fn step(
        &self,
        loaded: &Loaded,
        snapshot: &compositor::Snapshot,
        context: &Context,
        forward: bool,
    ) -> Result<Done> {
        let mut ids = local_ids(&loaded.journal, snapshot, &context.monitor);
        // Navigation never migrates a workspace from another monitor.
        ids.retain(|id| !on_other_monitor(snapshot, *id, &context.monitor));
        need!(!ids.is_empty(), NoWorkspace, "no local workspace");
        let position = ids
            .iter()
            .position(|id| *id == context.workspace_id)
            .unwrap_or(0);
        let index = if forward {
            (position + 1) % ids.len()
        } else {
            (position + ids.len() - 1) % ids.len()
        };
        let target = ids[index];
        let expression =
            compositor::focus_local(&context.monitor, context.workspace_id, target, true)?;
        self.order(&expression).await?;
        Ok(Done::Focused {
            workspace_id: target,
        })
    }

    async fn give_back(
        &self,
        loaded: &mut Loaded,
        snapshot: &compositor::Snapshot,
        lease: &Lease,
    ) -> Result<()> {
        self.check_lease(loaded, lease, false)?;
        let reservation = loaded
            .journal
            .reservations
            .get_mut(&lease.request_id)
            .context("unknown lease")?;
        reservation.released = true;
        if reservation.status != ReservationStatus::Unknown {
            reservation.status = ReservationStatus::Released;
        }
        loaded.save().await?;
        if let Err(error) = self.cleanup(loaded, snapshot).await {
            // It is given back, and the daemon tidies up again whenever it looks.
            tracing::warn!(error = %format_args!("{error:#}"), "the workspaces were not tidied up");
        }
        Ok(())
    }

    async fn reserve(
        &self,
        loaded: &mut Loaded,
        snapshot: &compositor::Snapshot,
        request: Create,
    ) -> Result<Reservation> {
        request_is_right(&request.request_id)?;
        need!(
            enabled() || (request.purpose == Purpose::Launch && request.workspace_id.is_some()),
            SwitchedOff,
            "temporary workspace creation disabled"
        );
        if let Some(existing) = loaded.journal.reservations.get(&request.request_id) {
            need!(
                existing.request == request,
                NameTaken,
                "request key reused with different parameters"
            );
            return Ok(existing.clone());
        }
        validate_context(
            snapshot,
            &request.context,
            request.purpose == Purpose::LandingPad,
        )?;
        let label = Rule::Length {
            least: 0,
            most: 256,
        };
        let short = |text: &str| text.len() <= 256;
        check(
            short(&request.origin),
            field_name!("origin"),
            label.clone(),
            "origin exceeds limit",
        )?;
        check(
            short(&request.icon),
            field_name!("icon"),
            label,
            "icon exceeds limit",
        )?;
        loaded
            .journal
            .admit(&request.request_id, crate::time::unix_ms())?;
        let id = match request.workspace_id {
            Some(id) => {
                number_is_right(id, field_name!("workspace_id"))?;
                need!(
                    id <= 5
                        || snapshot.workspaces.iter().any(|w| w.id == Some(id))
                        || loaded.journal.entries.get(&id).is_some_and(|entry| {
                            entry.keep_until_closed && entry.monitor == request.context.monitor
                        }),
                    NoWorkspace,
                    "destination disappeared"
                );
                id
            }
            None => loaded
                .journal
                .allocate(snapshot.workspaces.iter().filter_map(|w| w.id))?,
        };
        need!(
            !loaded.journal.closing(id),
            Closing,
            "destination is closing"
        );
        let generation = loaded
            .journal
            .entries
            .get(&id)
            .map(|e| e.generation.clone())
            .unwrap_or_else(new_epoch);
        let lease = Lease {
            session: snapshot.session.clone(),
            request_id: request.request_id.clone(),
            workspace_id: id,
            generation: generation.clone(),
        };
        if request.workspace_id.is_none() {
            loaded.journal.entries.insert(
                id,
                Entry {
                    id,
                    generation,
                    monitor: request.context.monitor.clone(),
                    occupied: false,
                    landing_pad: request.purpose == Purpose::LandingPad,
                    keep_until_closed: request.purpose == Purpose::LandingPad,
                    origin: request.origin.clone(),
                    icon: request.icon.clone(),
                    cue_assigned: request.purpose == Purpose::Launch,
                    cue_empty: true,
                },
            );
        }
        let reservation = Reservation {
            request: request.clone(),
            lease: lease.clone(),
            writer: self.writer.clone(),
            released: request.purpose == Purpose::LandingPad,
            placed: false,
            placement: None,
            status: ReservationStatus::Reserved,
        };
        loaded
            .journal
            .reservations
            .insert(request.request_id.clone(), reservation);
        loaded.save().await?;
        if request.purpose == Purpose::LandingPad {
            let result = self
                .focus_observed(
                    &request.context.monitor,
                    request.context.workspace_id,
                    id,
                    true,
                    "workspace focus was not observed",
                )
                .await;
            let record = loaded
                .journal
                .reservations
                .get_mut(&request.request_id)
                .context("reservation disappeared")?;
            record.status = if result.is_ok() {
                ReservationStatus::Focused
            } else {
                ReservationStatus::Unknown
            };
            // The workspace is there, whoever shows it.
            loaded.save().await.and(result).map_err(unconfirmed)?;
        }
        Ok(loaded.journal.reservations[&request.request_id].clone())
    }

    fn check_lease(&self, loaded: &Loaded, lease: &Lease, effect: bool) -> Result<()> {
        need!(
            lease.session == loaded.journal.session,
            Changed,
            "stale lease session"
        );
        let record = loaded.journal.reservations.get(&lease.request_id);
        let record = record.ok_or_else(|| no(NotDone::NoRequest, "unknown lease"))?;
        need!(&record.lease == lease, Changed, "stale lease identity");
        if effect {
            need!(
                !record.released && record.writer == self.writer,
                Released,
                "placement writer fenced"
            );
        }
        Ok(())
    }

    async fn bring(
        &self,
        loaded: &mut Loaded,
        snapshot: &compositor::Snapshot,
        request: Placement,
    ) -> Result<()> {
        self.check_lease(loaded, &request.lease, true)?;
        let key = request.lease.request_id.clone();
        let record = &loaded.journal.reservations[&key];
        need!(
            record.placement.as_ref().is_none_or(|it| *it == request),
            Placed,
            "placement parameters changed"
        );
        if record.placed {
            return Ok(());
        }
        if record.status != ReservationStatus::Reserved {
            return Err(Cause::Unconfirmed
                .because("placement outcome requires reconciliation; never replay"));
        }
        need!(
            maps(snapshot, &request.window, request.window.workspace_id),
            Changed,
            "stale placement candidate"
        );
        need!(
            snapshot
                .monitors
                .iter()
                .any(|m| m.name == record.request.context.monitor),
            Changed,
            "destination monitor disappeared"
        );
        let context = record.request.context.clone();
        let id = request.lease.workspace_id;
        need!(!loaded.journal.closing(id), Closing, "workspace is closing");
        // A new explicit launch from an existing process supersedes any older
        // replacement intent for that process; observers must never compete.
        let superseded: Vec<_> = loaded
            .journal
            .handoffs
            .iter()
            .filter(|(_, h)| h.window.pid == request.window.pid)
            .map(|(key, _)| key.clone())
            .collect();
        for key in superseded {
            let canceled = self.cancel_handoff(loaded, &key).await;
            canceled.map_err(|error| not_ordered(error, NotDone::NoCompositor))?;
        }
        let handoff = handoff::Handoff::prepare(loaded, &request, snapshot);
        if let Some(handoff) = &handoff {
            self.prepare_pins(loaded).await?;
            loaded.journal.handoffs.insert(key.clone(), handoff.clone());
        }
        let record = loaded
            .journal
            .reservations
            .get_mut(&key)
            .context("unknown lease")?;
        record.status = ReservationStatus::Placing;
        record.placement = Some(request.clone());
        loaded.save().await?;
        let window = &request.window;
        let destination_monitor = snapshot
            .workspaces
            .iter()
            .find(|w| w.id == Some(id))
            .map_or(context.monitor.as_str(), |w| w.monitor.as_str());
        let mut expression = compositor::move_local(
            &window.address,
            window.pid,
            window.workspace_id,
            id,
            destination_monitor,
        )?;
        if let Some(handoff) = &handoff {
            expression = expression.then(compositor::pin_window(
                &handoff.token,
                &window.address,
                window.pid,
                id,
            )?);
        }
        let result = compositor::execute(&self.client, &expression).await;
        let current = compositor::snapshot(&self.client).await;
        let current = current.map_err(unconfirmed)?;
        let verified = result.is_ok() && maps(&current, window, id);
        record_placement(&mut loaded.journal, &key, id, verified)?;
        loaded.save().await.map_err(unconfirmed)?;
        if !verified {
            let canceled = self.cancel_handoff(loaded, &key).await;
            canceled.map_err(unconfirmed)?;
            return Err(
                Cause::Unconfirmed.because("placement not observed; launch must not be replayed")
            );
        }
        if request.follow
            && validate_context(&current, &context, true).is_ok()
            && current
                .monitors
                .iter()
                .any(|m| m.focused && m.name == context.monitor)
        {
            let follow = compositor::follow_window(
                &window.address,
                window.pid,
                id,
                &context.monitor,
                context.workspace_id,
            )?;
            if let Err(error) = compositor::execute(&self.client, &follow).await {
                // The user went somewhere else in the meantime. The window is where it has to be.
                tracing::debug!(%error, "a placed window was not followed");
            }
        }
        Ok(())
    }

    async fn empty(
        self: &Arc<Self>,
        loaded: &mut Loaded,
        snapshot: &compositor::Snapshot,
        request: wire::Close,
    ) -> Result<CloseRecord> {
        request_is_right(&request.request_id)?;
        if let Some(record) = loaded.journal.closes.get(&request.request_id) {
            need!(
                record.request == request,
                NameTaken,
                "request key reused with different parameters"
            );
            return Ok(record.clone());
        }
        validate_context(snapshot, &request.context, true)?;
        if let Some(record) = loaded.journal.closes.values().find(|r| {
            r.request.context.workspace_id == request.context.workspace_id && !r.status.is_over()
        }) {
            return Ok(record.clone());
        }
        loaded
            .journal
            .admit(&request.request_id, crate::time::unix_ms())?;
        let prefix = format!("{PIN_PREFIX}close-{}", new_epoch());
        self.prepare_pins(loaded).await?;
        let snapshot = compositor::pinned_snapshot(
            &self.client,
            &request.context.monitor,
            request.context.workspace_id,
            &prefix,
        )
        .await
        .map_err(|error| {
            if error.is::<shelllist_hyprland::IpcError>() {
                not_guarded(error)
            } else {
                // It looked itself, and the display shows something else now.
                no(NotDone::Changed, error.to_string())
            }
        })?;
        let targets: Vec<_> = snapshot
            .windows
            .iter()
            .filter(|w| w.mapped && w.workspace.id == Some(request.context.workspace_id))
            .map(|w| Target {
                window: wire::WindowIdentity {
                    address: w.address.clone(),
                    pid: w.pid,
                    workspace_id: request.context.workspace_id,
                },
                token: format!("{prefix}-{}", w.address),
                attempted: false,
            })
            .collect();
        ensure!(targets.len() <= 512, "workspace window limit exceeded");
        let key = request.request_id.clone();
        let closing_id = request.context.workspace_id;
        loaded.journal.closes.insert(
            key.clone(),
            CloseRecord {
                request,
                targets: targets.clone(),
                status: CloseStatus::Dispatching,
                error: None,
            },
        );
        retire_for_close(&mut loaded.journal, closing_id);
        loaded.save().await?;
        for (index, target) in targets.iter().enumerate() {
            close_record(&mut loaded.journal, &key)?.targets[index].attempted = true;
            loaded.save().await.map_err(unconfirmed)?;
            let w = &target.window;
            let release = compositor::release_window(&target.token)?;
            if let Err(error) = compositor::execute(
                &self.client,
                &compositor::close_pinned(&target.token, &w.address, w.pid, w.workspace_id)?,
            )
            .await
            {
                close_record(&mut loaded.journal, &key)?.error = Some(error.to_string());
            }
            let _ = compositor::execute(&self.client, &release).await;
        }
        close_record(&mut loaded.journal, &key)?.status = CloseStatus::Waiting;
        loaded.save().await.map_err(unconfirmed)?;
        let service = Arc::clone(self);
        let observe_key = key.clone();
        let going = self.work.go_on();
        tokio::spawn(async move {
            let _going = going;
            service.observe_close(&observe_key).await;
        });
        Ok(loaded.journal.closes[&key].clone())
    }

    async fn observe_close(&self, key: &str) {
        for attempt in 0..26 {
            let mut guard = self.loaded.lock().await;
            let snapshot = compositor::snapshot(&self.client).await;
            let Some(loaded) = guard.as_mut() else { return };
            let Some(record) = loaded.journal.closes.get_mut(key) else {
                return;
            };
            let remaining = snapshot.as_ref().is_ok_and(|s| {
                s.windows.iter().any(|w| {
                    w.mapped
                        && record
                            .targets
                            .iter()
                            .any(|t| t.window.address == w.address && t.window.pid == w.pid)
                })
            });
            if snapshot.is_err() || !remaining || attempt == 25 {
                record.status = if snapshot.is_err() {
                    CloseStatus::Unknown
                } else if remaining {
                    CloseStatus::StillOpen
                } else {
                    CloseStatus::Closed
                };
                if loaded.save().await.is_ok()
                    && let Ok(snapshot) = snapshot
                {
                    let _ = self.cleanup(loaded, &snapshot).await;
                }
                self.changed.notify_one();
                return;
            }
            drop(guard);
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    async fn cleanup(&self, loaded: &mut Loaded, snapshot: &compositor::Snapshot) -> Result<()> {
        // A replacement changes occupancy; never retire against the old snapshot.
        let refreshed;
        let snapshot = if self.reconcile_handoffs(loaded, snapshot).await? {
            refreshed = compositor::snapshot(&self.client).await?;
            self.changed.notify_one();
            &refreshed
        } else {
            snapshot
        };
        let mut changed = record_history(&mut loaded.journal, snapshot);
        let ids: Vec<_> = loaded.journal.entries.keys().copied().collect();
        for id in ids {
            changed |= self.retire(loaded, snapshot, id).await?;
        }
        if changed {
            loaded.save().await?;
        }
        Ok(())
    }

    /// Observes one logical workspace and retires it once it is empty and
    /// nothing retains it. Returns whether the journal changed.
    async fn retire(
        &self,
        loaded: &mut Loaded,
        snapshot: &compositor::Snapshot,
        id: i64,
    ) -> Result<bool> {
        let window = snapshot
            .windows
            .iter()
            .filter(|w| w.mapped && w.workspace.id == Some(id))
            .min_by_key(|w| &w.address);
        let closing = window.is_none() && loaded.journal.closing(id);
        let entry = loaded
            .journal
            .entries
            .get_mut(&id)
            .context("workspace entry disappeared")?;
        let mut changed = entry.observe(
            snapshot.workspaces.iter().find(|w| w.id == Some(id)),
            window,
        );
        if window.is_some() {
            loaded.empty_since.remove(&id);
            return Ok(changed);
        }
        let active = snapshot
            .monitors
            .iter()
            .find(|m| m.active_workspace.id == Some(id));
        // Only a destination that has never held a window can be adopted.
        let adoptable = !entry.occupied && active.is_some();
        if closing
            || loaded
                .journal
                .reservations
                .values()
                .any(|r| r.lease.workspace_id == id && !r.released)
        {
            if !closing && !entry.landing_pad && adoptable {
                entry.landing_pad = true;
                changed = true;
            }
            return Ok(changed);
        }
        // Hyprland may discard an empty, inactive compositor workspace.
        // Keep its logical destination so focus/move can materialize it again.
        if entry.keep_until_closed || (entry.landing_pad && adoptable) {
            return Ok(changed);
        }
        let explicitly_closed = loaded
            .journal
            .closes
            .values()
            .any(|close| close.request.context.workspace_id == id);
        if entry.occupied && !explicitly_closed && self.within_grace(loaded, id) {
            return Ok(changed);
        }
        if let Some(monitor) = active {
            self.refocus_away(loaded, snapshot, &monitor.name, id)
                .await?;
        }
        loaded.journal.entries.remove(&id);
        loaded.empty_since.remove(&id);
        Ok(true)
    }

    /// A workspace that just emptied waits out the replacement grace period,
    /// and any handoff still watching it, before it can be retired.
    fn within_grace(&self, loaded: &mut Loaded, id: i64) -> bool {
        let since = loaded.empty_since.entry(id).or_insert_with(|| {
            self.wake_after_grace();
            tokio::time::Instant::now()
        });
        since.elapsed() < handoff::GRACE
            || loaded
                .journal
                .handoffs
                .values()
                .any(|h| h.watching && h.window.workspace_id == id)
    }

    /// Moves a monitor off a retiring workspace, onto a new landing pad if
    /// no local fallback exists.
    async fn refocus_away(
        &self,
        loaded: &mut Loaded,
        snapshot: &compositor::Snapshot,
        monitor: &str,
        id: i64,
    ) -> Result<()> {
        let destination = match presentation::fallback(&loaded.journal, snapshot, monitor, id) {
            Some(id) => id,
            None => {
                let next = loaded
                    .journal
                    .allocate(snapshot.workspaces.iter().filter_map(|w| w.id))?;
                loaded.journal.entries.insert(
                    next,
                    Entry {
                        id: next,
                        generation: new_epoch(),
                        monitor: monitor.into(),
                        occupied: false,
                        landing_pad: true,
                        keep_until_closed: false,
                        origin: "Workspace".into(),
                        icon: "workspace".into(),
                        cue_assigned: false,
                        cue_empty: true,
                    },
                );
                loaded.save().await?;
                next
            }
        };
        self.focus_observed(
            monitor,
            id,
            destination,
            false,
            "fallback focus was not observed",
        )
        .await
    }

    /// Focuses `to` on `monitor` and confirms the compositor shows it there.
    async fn focus_observed(
        &self,
        monitor: &str,
        from: i64,
        to: i64,
        record: bool,
        unobserved: &'static str,
    ) -> Result<()> {
        compositor::execute(
            &self.client,
            &compositor::focus_local(monitor, from, to, record)?,
        )
        .await?;
        let observed = compositor::snapshot(&self.client).await?;
        ensure!(
            observed
                .monitors
                .iter()
                .any(|m| m.name == monitor && m.active_workspace.id == Some(to)),
            unobserved
        );
        Ok(())
    }

    pub async fn project(&self, state: &mut crate::model::WorkspaceState) {
        // Cache refresh runs outside lifecycle serialization; icon lookup is decorative.
        let _ = crate::desktop_identity::refresh().await;
        let result = async {
            let mut guard = self.loaded.lock().await;
            let snapshot = compositor::snapshot(&self.client).await?;
            let loaded = self.initialize(&mut guard, &snapshot).await?;
            self.cleanup(loaded, &snapshot).await?;
            let mut strip = presentation::strip(&loaded.journal, state);
            strip.available &= enabled();
            Ok::<_, anyhow::Error>(strip)
        }
        .await;
        state.strip = match result {
            Ok(strip) => strip,
            Err(error) => {
                let mut strip = presentation::strip(&Journal::empty(String::new()), state);
                strip.available = false;
                strip.error = Some(error.to_string());
                strip
            }
        };
    }
}

/// [`Service::look`] has put it there.
fn ready(slot: &mut Option<Loaded>) -> Result<&mut Loaded> {
    slot.as_mut().context("no workspace journal")
}

fn validate_context(
    snapshot: &compositor::Snapshot,
    context: &Context,
    active: bool,
) -> Result<()> {
    need!(
        context.session == snapshot.session && context.workspace_id > 0,
        Changed,
        "stale or unsupported workspace context"
    );
    let mut monitors = snapshot.monitors.iter();
    let monitor = monitors.find(|m| m.name == context.monitor);
    need!(
        monitor.is_some_and(|it| !active || it.active_workspace.id == Some(context.workspace_id)),
        Changed,
        "workspace context changed"
    );
    Ok(())
}

fn new_epoch() -> String {
    crate::state::publication::epoch()
}

/// The named, or else focused, monitor and its ordinary active workspace.
fn invoking_context(snapshot: &compositor::Snapshot, monitor: Option<&str>) -> Result<Context> {
    let mut monitors = snapshot.monitors.iter();
    let monitor = monitors
        .find(|m| monitor.map_or(m.focused, |name| m.name == name))
        .ok_or_else(|| no(NotDone::NoWorkspace, "invoking monitor unavailable"))?;
    let shown = monitor.active_workspace.id.filter(|id| *id > 0);
    Ok(Context {
        session: snapshot.session.clone(),
        monitor: monitor.name.clone(),
        workspace_id: shown
            .ok_or_else(|| no(NotDone::NoWorkspace, "ordinary workspace required"))?,
    })
}

/// A command whose request key was already recorded returns that record,
/// provided it is the same kind of command.
fn replay(journal: &Journal, command: &Command) -> Result<Option<Done>> {
    let Some(key) = &command.request_id else {
        return Ok(None);
    };
    request_is_right(key)?;
    let same_monitor = |monitor: &str| command.monitor.as_deref().is_none_or(|m| m == monitor);
    if let Some(record) = journal.reservations.get(key) {
        need!(
            command.step == Step::Create
                && record.request.purpose == Purpose::LandingPad
                && same_monitor(&record.request.context.monitor),
            NameTaken,
            "request key reused with different command"
        );
        return Ok(Some(Done::Created(Box::new(record.clone()))));
    }
    if let Some(record) = journal.closes.get(key) {
        need!(
            command.step == Step::Close && same_monitor(&record.request.context.monitor),
            NameTaken,
            "request key reused with different command"
        );
        return Ok(Some(Done::Closing(record.clone())));
    }
    Ok(None)
}

fn local_ids(journal: &Journal, snapshot: &compositor::Snapshot, monitor: &str) -> Vec<i64> {
    presentation::workspace_ids(
        journal,
        monitor,
        snapshot
            .workspaces
            .iter()
            .filter_map(|w| Some((w.id?, w.monitor.as_str()))),
    )
}

fn on_other_monitor(snapshot: &compositor::Snapshot, id: i64, monitor: &str) -> bool {
    snapshot
        .workspaces
        .iter()
        .any(|w| w.id == Some(id) && w.monitor != monitor)
}

/// Moves each monitor's active ordinary workspace to the front of its history.
fn record_history(journal: &mut Journal, snapshot: &compositor::Snapshot) -> bool {
    let mut changed = false;
    for monitor in &snapshot.monitors {
        let Some(active) = monitor.active_workspace.id.filter(|id| *id > 0) else {
            continue;
        };
        let history = journal.history.entry(monitor.name.clone()).or_default();
        if history.first() != Some(&active) {
            history.retain(|id| *id != active);
            history.insert(0, active);
            history.truncate(128);
            changed = true;
        }
    }
    changed
}

/// The window is mapped on workspace `id`.
fn maps(snapshot: &compositor::Snapshot, window: &wire::WindowIdentity, id: i64) -> bool {
    snapshot.windows.iter().any(|w| {
        w.mapped && w.address == window.address && w.pid == window.pid && w.workspace.id == Some(id)
    })
}

/// Records an observed, or unknown, placement on the reservation, its
/// handoff and its destination's cues.
fn record_placement(journal: &mut Journal, key: &str, id: i64, verified: bool) -> Result<()> {
    let record = journal.reservations.get_mut(key).context("unknown lease")?;
    record.placed = verified;
    record.status = if verified {
        ReservationStatus::Placed
    } else {
        ReservationStatus::Unknown
    };
    if !verified {
        return Ok(());
    }
    let (origin, icon) = (record.request.origin.clone(), record.request.icon.clone());
    if let Some(handoff) = journal.handoffs.get_mut(key) {
        handoff.watching = true;
    }
    if let Some(entry) = journal.entries.get_mut(&id) {
        entry.occupied = true;
        if !entry.cue_assigned || entry.cue_empty {
            entry.origin = origin;
            entry.icon = icon;
            entry.cue_assigned = true;
        }
        entry.cue_empty = false;
    }
    Ok(())
}

fn close_record<'a>(journal: &'a mut Journal, key: &str) -> Result<&'a mut CloseRecord> {
    journal
        .closes
        .get_mut(key)
        .context("workspace close record disappeared")
}

/// Close admission fences every pending writer for this destination before the
/// first close, and persists its explicit retirement. A late window may map,
/// but cannot revive placement here.
fn retire_for_close(journal: &mut Journal, id: i64) {
    for handoff in journal
        .handoffs
        .values_mut()
        .filter(|h| h.window.workspace_id == id)
    {
        handoff.watching = false;
    }
    for reservation in journal
        .reservations
        .values_mut()
        .filter(|r| r.lease.workspace_id == id && !r.released)
    {
        reservation.released = true;
        reservation.status = ReservationStatus::Released;
    }
    if let Some(entry) = journal.entries.get_mut(&id) {
        entry.landing_pad = false;
        entry.keep_until_closed = false;
    }
}
