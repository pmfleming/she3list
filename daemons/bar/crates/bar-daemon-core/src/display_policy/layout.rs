//! Saved layouts and durable, time-limited previews. All entry points are
//! serialized with automatic laptop policy by POLICY_WRITE in the parent.
use super::{
    Backend, Output,
    refusal::{MOST_OUTPUTS, MOST_POSITION, SCALES, need, no, unconfirmed},
    rules::*,
};
use crate::{
    paths::{data_file, load_json_or_default, save_json_atomic},
    state::StateStore,
};
use anyhow::{Context, Result, bail, ensure};
pub(crate) use bar_api::compositor::displays::layout::{Document, Layout, Preview, Setting, Trial};
use bar_api::compositor::displays::{NotChanged, Problem, layout::Identity};
use shelllist_daemon_core::XdgRoot;
use shelllist_hyprland::monitor::{self, Mode, Position, Rule};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex;

pub(crate) mod advanced;
mod draft;
pub(super) mod identity;
mod outputs;
mod placement;
pub(super) use outputs::describe;

const PREVIEW_SECONDS: u64 = 20;

/// What a setting means to the compositor.
pub(crate) trait SettingRules: Sized {
    fn validate(&self) -> Result<()>;
    fn command(&self) -> Result<shelllist_hyprland::Lua>;
    fn observed_mode(output: &Output) -> String;
    fn matches(&self, output: &Output, outputs: &[Output]) -> bool;
    fn observed_in(&self, outputs: &[Output]) -> bool;
    fn observed(output: &Output, outputs: &[Output]) -> Self;
}

impl SettingRules for Setting {
    fn validate(&self) -> Result<()> {
        self.advanced.wire().validate()?;
        ensure!(connector(&self.name), "Invalid display connector");
        ensure!(mode(&self.mode).is_some(), "Invalid display mode");
        ensure!(
            self.x.unsigned_abs() <= MOST_POSITION && self.y.unsigned_abs() <= MOST_POSITION,
            "Display position is out of bounds"
        );
        ensure!(
            SCALES.contains(&self.scale),
            "Display scale must be between 0.5 and 4"
        );
        ensure!(self.transform <= 7, "Invalid display rotation");
        need!(
            self.mirror_of.is_empty()
                || (connector(&self.mirror_of) && self.mirror_of != self.name),
            NotChanged::Impossible(Problem::Mirror),
            "Invalid mirror source"
        );
        Ok(())
    }
    fn command(&self) -> Result<shelllist_hyprland::Lua> {
        self.validate()?;
        let rule = if self.enabled {
            Rule::Enable {
                mode: Mode::Exact(&self.mode),
                position: Position::Exact {
                    x: self.x,
                    y: self.y,
                },
                scale: self.scale,
                transform: Some(self.transform),
                mirror: &self.mirror_of,
            }
        } else {
            Rule::Disable
        };
        monitor::command_with_advanced(&self.name, rule, self.advanced.wire())
    }
    fn observed_mode(output: &Output) -> String {
        format!(
            "{}x{}@{:.2}",
            output.width, output.height, output.refresh_rate
        )
    }
    // Disabled outputs need no geometry match; enabled outputs must agree with
    // the compositor before skipping IPC or accepting a preview confirmation.
    fn matches(&self, output: &Output, outputs: &[Output]) -> bool {
        let mirror_matches = if self.mirror_of.is_empty() {
            !output.mirrored()
        } else {
            output
                .mirror_source(outputs)
                .is_some_and(|source| source.name == self.mirror_of && source.usable())
        };
        self.enabled != output.disabled
            && (!self.enabled
                || (mirror_matches && same_mode(&self.mode, &Self::observed_mode(output))
                    // Hyprland places mirrors at the source's position. Their
                    // own mode/scale/rotation still describe the physical output.
                    && (!self.mirror_of.is_empty() || (self.x == output.x && self.y == output.y))
                    && self.scale == output.scale
                    && self.transform == output.transform
                    && self.advanced.matches(output)))
    }
    /// The named output is present and already in this setting's state.
    fn observed_in(&self, outputs: &[Output]) -> bool {
        outputs
            .iter()
            .find(|o| o.name == self.name)
            .is_some_and(|o| self.matches(o, outputs))
    }
    fn observed(output: &Output, outputs: &[Output]) -> Self {
        Self {
            advanced: advanced::Advanced::observed(output),
            identity: Identity::observed(output)
                .filter(|identity| outputs.iter().filter(|o| identity.matches(o)).count() == 1),
            relative: None,
            match_connector: false,
            name: output.name.clone(),
            mode: outputs::current_mode(output),
            x: output.x,
            y: output.y,
            scale: output.scale,
            transform: output.transform,
            enabled: !output.disabled,
            mirror_of: if !output.disabled && output.mirrored() {
                output
                    .mirror_source(outputs)
                    .map(|source| source.name.clone())
                    .unwrap_or_else(|| output.mirror_of.clone())
            } else {
                String::new()
            },
        }
    }
}

pub(super) fn connector(value: &str) -> bool {
    ["eDP-", "LVDS-", "DSI-", "DP-", "HDMI-A-"]
        .iter()
        .any(|prefix| value.starts_with(prefix) && value.len() > prefix.len())
        && value.len() <= 64
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
}
pub(super) fn mode(value: &str) -> Option<(u32, u32, f64)> {
    let value = value.strip_suffix("Hz").unwrap_or(value);
    if value.len() > 40
        || !value
            .bytes()
            .all(|c| c.is_ascii_digit() || b"x@.".contains(&c))
    {
        return None;
    }
    let (size, refresh) = value.split_once('@')?;
    let (width, height) = size.split_once('x')?;
    let (width, height, refresh) = (
        width.parse().ok()?,
        height.parse().ok()?,
        refresh.parse::<f64>().ok()?,
    );
    ((1..=16384).contains(&width)
        && (1..=16384).contains(&height)
        && (1.0..=1000.0).contains(&refresh))
    .then_some((width, height, refresh))
}
fn same_mode(left: &str, right: &str) -> bool {
    match (mode(left), mode(right)) {
        (Some((w, h, r)), Some((ww, hh, rr))) => w == ww && h == hh && (r - rr).abs() < 0.1,
        _ => false,
    }
}

/// Whether a layout is possible, and whether it is there.
pub(crate) trait LayoutRules: Sized {
    fn observed_in(&self, outputs: &[Output]) -> bool;
    fn validate(&self, outputs: &[Output], complete: bool) -> Result<()>;
    fn observed(outputs: &[Output]) -> Self;
    fn connected(&self, outputs: &[Output]) -> Result<Self>;
}

impl LayoutRules for Layout {
    fn observed_in(&self, outputs: &[Output]) -> bool {
        self.outputs.iter().all(|s| s.observed_in(outputs))
    }
    fn validate(&self, outputs: &[Output], complete: bool) -> Result<()> {
        ensure!(
            (1..=MOST_OUTPUTS).contains(&self.outputs.len()),
            "Choose between one and sixteen outputs"
        );
        let mut seen = HashSet::new();
        for setting in &self.outputs {
            setting.validate()?;
            ensure!(seen.insert(&setting.name), "Duplicate display connector");
            let gone = || {
                no(
                    NotChanged::Changed,
                    "Display disconnected; refresh the layout",
                )
            };
            let output = outputs
                .iter()
                .find(|o| o.name == setting.name)
                .ok_or_else(gone)?;
            if setting.enabled {
                setting.advanced.validate_for(output)?;
                if !setting.mirror_of.is_empty() {
                    need!(
                        self.outputs
                            .iter()
                            .any(|source| source.name == setting.mirror_of
                                && source.enabled
                                && source.mirror_of.is_empty()),
                        NotChanged::Impossible(Problem::Mirror),
                        "Mirror source must be an enabled independent display (no chains or cycles)"
                    );
                }
                need!(
                    output
                        .available_modes
                        .iter()
                        .any(|m| same_mode(&setting.mode, m))
                        || same_mode(&setting.mode, &Setting::observed_mode(output)),
                    NotChanged::Impossible(Problem::Mode),
                    "Mode is not advertised by this display"
                );
            }
        }
        need!(
            self.outputs
                .iter()
                .any(|o| o.enabled && o.mirror_of.is_empty()),
            NotChanged::Impossible(Problem::AllOff),
            "Cannot disable every display"
        );
        if complete {
            need!(
                outputs
                    .iter()
                    .filter(|o| connector(&o.name))
                    .all(|o| seen.contains(&o.name)),
                NotChanged::Impossible(Problem::Incomplete),
                "Display topology changed; refresh the layout"
            );
        }
        Ok(())
    }
    fn observed(outputs: &[Output]) -> Self {
        Self {
            outputs: outputs
                .iter()
                .filter(|o| connector(&o.name))
                .map(|output| Setting::observed(output, outputs))
                .collect(),
        }
    }
    // Recovery/hotplug only: promote a surviving mirror when its source is gone.
    // Keep the saved document intact so reconnecting restores the chosen group.
    fn connected(&self, outputs: &[Output]) -> Result<Self> {
        let mut present = identity::resolve(self, outputs)?;
        for setting in &mut present.outputs {
            if !setting.mirror_of.is_empty() && !outputs.iter().any(|o| o.name == setting.mirror_of)
            {
                setting.mirror_of.clear();
            }
        }
        // An unplugged relative anchor must not prevent emergency recovery.
        let names: HashSet<_> = present
            .outputs
            .iter()
            .filter(|s| s.enabled && s.mirror_of.is_empty())
            .map(|s| s.name.clone())
            .collect();
        for setting in &mut present.outputs {
            if setting
                .relative
                .as_ref()
                .is_some_and(|r| !names.contains(&r.reference))
            {
                setting.relative = None;
            }
        }
        placement::resolve(&mut present)?;
        Ok(present)
    }
}
/// What of the saved layout to bring back.
pub(crate) trait DocumentRules: Sized {
    fn restoration(&self, outputs: &[Output]) -> Result<Layout>;
}

impl DocumentRules for Document {
    fn restoration(&self, outputs: &[Output]) -> Result<Layout> {
        let mut present = self.saved.connected(outputs)?;
        if !self.manual_enablement {
            // Saved geometry is still useful, but automatic docking alone owns
            // laptop enablement. Never replay a retired manual Off/On first.
            for setting in &mut present.outputs {
                if let Some(output) = outputs
                    .iter()
                    .find(|o| o.name == setting.name && o.internal())
                {
                    setting.enabled = !output.disabled;
                }
            }
            let disabled: HashSet<_> = present
                .outputs
                .iter()
                .filter(|s| !s.enabled)
                .map(|s| s.name.clone())
                .collect();
            for setting in &mut present.outputs {
                if disabled.contains(&setting.mirror_of) {
                    setting.mirror_of.clear();
                }
            }
        }
        Ok(present)
    }
}
#[derive(Default)]
pub(super) struct Runtime {
    trial: Option<String>,
    deadline: Option<Instant>,
    topology: Vec<(String, i64)>,
    since: Option<Instant>,
    applied: bool,
    error: Option<String>,
    resume: u64,
}
static RUNTIME: Mutex<Runtime> = Mutex::const_new(Runtime {
    trial: None,
    deadline: None,
    topology: Vec::new(),
    since: None,
    applied: false,
    error: None,
    resume: 0,
});
fn path() -> PathBuf {
    data_file(XdgRoot::Config, "display-layout.json")
}

// Called under POLICY_WRITE: a policy change must not outlive a reverted layout
// or disable the preview's fallback through a competing client.
pub(super) async fn ensure_policy_change_allowed() -> Result<()> {
    ensure_policy_change_allowed_at(&path()).await
}
async fn ensure_policy_change_allowed_at(path: &Path) -> Result<()> {
    let doc: Document = load_json_or_default(path, "display layout").await?;
    need!(
        doc.trial.is_none(),
        NotChanged::OnTrial,
        "Confirm or revert the display layout before changing docking policy"
    );
    Ok(())
}
pub(super) async fn use_docking_policy() -> Result<Document> {
    use_docking_policy_at(&path()).await
}
async fn use_docking_policy_at(path: &Path) -> Result<Document> {
    let mut doc: Document = load_json_or_default(path, "display layout").await?;
    if doc.manual_enablement {
        doc.manual_enablement = false;
        save_json_atomic(path, &doc).await?;
    }
    Ok(doc)
}

fn topology(outputs: &[Output]) -> Vec<(String, i64)> {
    let mut keys: Vec<_> = outputs.iter().map(|o| (o.name.clone(), o.id)).collect();
    keys.sort();
    keys
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

async fn apply<B: Backend>(backend: &B, layout: &Layout, store: &StateStore) -> Result<()> {
    let generation = store.read(|s| s.power_sleep.resume_generation).await;
    // Detach changing mirrors before converting their old source into a mirror.
    // This also supports reversing source/target without transient mirror chains.
    let current = backend.outputs().await?;
    for output in current.iter().filter(|o| o.active() && o.mirrored()) {
        if let Some(setting) = layout.outputs.iter().find(|s| s.name == output.name) {
            let old_source = output.mirror_source(&current).map(|s| s.name.as_str());
            if !setting.enabled || old_source != Some(setting.mirror_of.as_str()) {
                let mut independent = Setting::observed(output, &current);
                independent.advanced = Default::default();
                independent.mirror_of.clear();
                apply_setting(backend, &independent, store, generation).await?;
            }
        }
    }
    // Enable independent sources first, attach mirrors second, disable last,
    // so a replacement is visible before anything turns off. When a display
    // that stays independent is already usable, disable first instead: moving
    // it into the retiring display's area would otherwise overlap transiently.
    // apply_setting still rechecks the replacement before each disable.
    let current = backend.outputs().await?;
    let keeps_usable = current.iter().any(|output| {
        output.usable()
            && layout
                .outputs
                .iter()
                .find(|s| s.name == output.name)
                .is_none_or(|s| s.enabled && s.mirror_of.is_empty())
    });
    let mut ordered = layout.outputs.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|s| match (s.enabled, s.mirror_of.is_empty()) {
        (false, _) if keeps_usable => 0,
        (true, true) => 1,
        (true, false) => 2,
        (false, _) => 3,
    });
    for setting in ordered {
        apply_setting(backend, setting, store, generation).await?;
    }
    Ok(())
}

async fn restore<B: Backend>(backend: &B, previous: &Layout, store: &StateStore) -> Result<()> {
    let present = previous.connected(&backend.outputs().await?)?;
    apply(backend, &present, store).await?;
    let outputs = backend.outputs().await?;
    let present = previous.connected(&outputs)?;
    need!(
        present.observed_in(&outputs),
        NotChanged::NotShown,
        "Layout rollback is not yet observed; keeping the recovery journal"
    );
    Ok(())
}

async fn apply_setting<B: Backend>(
    backend: &B,
    setting: &Setting,
    store: &StateStore,
    generation: u64,
) -> Result<()> {
    backend.eligible().await?;
    need!(
        !super::sleep_interrupted(store, generation).await,
        NotChanged::Sleep,
        "Sleep interrupted display changes"
    );
    let outputs = backend.outputs().await?;
    let Some(output) = outputs.iter().find(|o| o.name == setting.name) else {
        return Ok(());
    };
    need!(
        setting
            .identity
            .as_ref()
            .is_none_or(|id| id.matches(output)),
        NotChanged::Changed,
        "Physical display changed before applying settings"
    );
    if setting.enabled {
        setting.advanced.validate_for(output)?;
    }
    if setting.matches(output, &outputs) {
        return Ok(());
    }
    if !setting.enabled || !setting.mirror_of.is_empty() {
        need!(
            !outputs.iter().any(|o| o.active()
                && o.mirror_source(&outputs)
                    .is_some_and(|source| source.name == setting.name)),
            NotChanged::NotShown,
            "Detach mirrors before changing their source"
        );
    }
    if setting.enabled && !setting.mirror_of.is_empty() {
        need!(
            outputs
                .iter()
                .any(|o| o.name == setting.mirror_of && o.usable()),
            NotChanged::NotShown,
            "Mirror source is not usable; keeping the current display"
        );
    }
    if !setting.enabled {
        need!(
            outputs.iter().any(|o| o.name != setting.name && o.usable()),
            NotChanged::NotShown,
            "No replacement display is usable; keeping fallback"
        );
    }
    backend.configure(setting).await?;
    Ok(())
}

// Process-scoped keyed fingerprint: restarted daemons invalidate old drafts.
// Ignore observation order and transient focus/DPMS fields, but include mode
// catalogs, physical identities, geometry, mirroring and policy ownership.
pub(super) fn baseline(
    outputs: &[Output],
    policy: &super::DisplayPolicy,
    document: &Document,
) -> String {
    use std::{collections::hash_map::RandomState, hash::BuildHasher, sync::OnceLock};
    static HASHER: OnceLock<RandomState> = OnceLock::new();
    let mut ordered: Vec<_> = outputs.iter().filter(|o| connector(&o.name)).collect();
    ordered.sort_by(|a, b| a.name.cmp(&b.name));
    let values: Vec<_> = ordered
        .iter()
        .map(|o| {
            let mut modes = o.available_modes.clone();
            modes.sort();
            let observed = Setting::observed(o, outputs);
            format!("{:?}", (o.id, &o.name, &o.description, observed, modes))
        })
        .collect();
    format!(
        "{:016x}",
        HASHER.get_or_init(RandomState::new).hash_one(format!(
            "{:?}",
            (
                policy,
                values,
                &document.saved,
                document.profiles.revision,
                &document.profiles.active
            )
        ))
    )
}

pub(super) async fn preview<B: Backend>(
    backend: &B,
    proposed: Preview,
    store: &StateStore,
) -> Result<Document> {
    preview_at(
        backend,
        proposed,
        store,
        &path(),
        &mut *RUNTIME.lock().await,
    )
    .await
}
async fn preview_at<B: Backend>(
    backend: &B,
    proposed: Preview,
    store: &StateStore,
    path: &Path,
    runtime: &mut Runtime,
) -> Result<Document> {
    backend.eligible().await?;
    super::ensure_docking_settled(store).await?;
    need!(
        !store.read(|s| s.power_sleep.preparing_for_sleep).await,
        NotChanged::Sleep,
        "Cannot preview displays during sleep preparation"
    );
    let mut doc: Document = load_json_or_default(path, "display layout").await?;
    need!(
        doc.trial.is_none(),
        NotChanged::OnTrial,
        "Confirm or revert the previous layout first"
    );
    let outputs = backend.outputs().await?;
    let policy = store.read(|s| s.display_policy.policy.clone()).await;
    need!(
        proposed.baseline == baseline(&outputs, &policy, &doc),
        NotChanged::Changed,
        "Display baseline is stale; reload the layout"
    );
    let mut proposed = Layout {
        outputs: proposed.outputs,
    };
    // Physical identity is always captured from trusted observation, never a draft.
    for setting in &mut proposed.outputs {
        setting.identity = if setting.match_connector {
            None
        } else {
            outputs
                .iter()
                .find(|o| o.name == setting.name)
                .and_then(Identity::observed)
        };
    }
    // Reject ambiguous persisted bindings while the user can explicitly choose
    // connector matching; recovery must never guess which identical screen moved.
    identity::resolve(&proposed, &outputs)?;
    placement::resolve(&mut proposed)?;
    proposed.validate(&outputs, true)?;
    let mut previous = Layout::observed(&outputs);
    for setting in &mut previous.outputs {
        let requested = proposed.outputs.iter().find(|s| s.name == setting.name);
        setting
            .advanced
            .restrict_to(&requested.map(|s| s.advanced.clone()).unwrap_or_default());
    }
    // Reject a non-recoverable snapshot before touching the compositor.
    previous.validate(&outputs, true)?;
    draft::validate_arrangement(&proposed, &previous)?;
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_nanos()
        .to_string();
    doc.trial = Some(Trial {
        profile: None,
        automatic: false,
        id: id.clone(),
        expires_at: now() + PREVIEW_SECONDS,
        proposed: proposed.clone(),
        previous,
    });
    save_json_atomic(path, &doc).await?;
    runtime.trial = Some(id);
    runtime.deadline = Some(Instant::now() + Duration::from_secs(PREVIEW_SECONDS));
    runtime.topology = topology(&outputs);
    runtime.applied = true;
    runtime.error = None;
    runtime.resume = store.read(|s| s.power_sleep.resume_generation).await;
    if let Err(error) = apply(backend, &proposed, store).await {
        // Leave durable rollback intent even if immediate recovery fails.
        runtime.trial = None;
        return Err(error);
    }
    Ok(doc)
}

pub(super) async fn finish<B: Backend>(
    backend: &B,
    id: &str,
    confirm: bool,
    store: &StateStore,
) -> Result<Document> {
    finish_at(
        backend,
        id,
        confirm,
        store,
        &path(),
        &mut *RUNTIME.lock().await,
    )
    .await
}

async fn finish_at<B: Backend>(
    backend: &B,
    id: &str,
    confirm: bool,
    store: &StateStore,
    path: &Path,
    runtime: &mut Runtime,
) -> Result<Document> {
    let mut doc: Document = load_json_or_default(path, "display layout").await?;
    let none = || no(NotChanged::NoTrial, "No layout preview is pending");
    let trial = doc.trial.take().ok_or_else(none)?;
    need!(
        trial.id == id,
        NotChanged::NoTrial,
        "This layout preview is stale"
    );
    backend.eligible().await?;
    if confirm {
        need!(
            runtime.trial.as_deref() == Some(id)
                && now() < trial.expires_at
                && runtime
                    .deadline
                    .is_some_and(|deadline| Instant::now() < deadline),
            NotChanged::NoTrial,
            "Layout confirmation expired"
        );
        need!(
            !super::sleep_interrupted(store, runtime.resume).await,
            NotChanged::Sleep,
            "Sleep interrupted the preview"
        );
        let outputs = backend.outputs().await?;
        need!(
            topology(&outputs) == runtime.topology,
            NotChanged::Changed,
            "Display topology changed during the preview"
        );
        trial.proposed.validate(&outputs, true)?;
        need!(
            trial.proposed.observed_in(&outputs),
            NotChanged::NotShown,
            "Compositor has not applied the requested layout"
        );
        doc.manual_enablement |= trial.proposed.outputs.iter().any(|setting| {
            trial.previous.outputs.iter().any(|previous| {
                previous.name == setting.name
                    && (previous.enabled != setting.enabled
                        || previous.mirror_of != setting.mirror_of)
            })
        });
        doc.saved = trial.proposed;
        if !trial.automatic {
            doc.profiles.automatic = false;
            doc.profiles.error = None;
        }
        if let Some(name) = trial.profile {
            doc.profiles.active = Some(name);
            if !trial.automatic {
                doc.profiles.automatic = false;
            }
            doc.manual_enablement = true;
        } else if let Some(name) = &doc.profiles.active {
            if let Some(profile) = doc.profiles.items.iter_mut().find(|p| &p.name == name) {
                // Preserve condition identities when a connector was renumbered.
                let old = profile.layout.outputs.clone();
                profile.required = profile
                    .required
                    .iter()
                    .filter_map(|name| {
                        let setting = old.iter().find(|s| &s.name == name)?;
                        doc.saved
                            .outputs
                            .iter()
                            .find(|s| {
                                setting
                                    .identity
                                    .as_ref()
                                    .map_or(s.name == setting.name, |id| {
                                        s.identity.as_ref() == Some(id)
                                    })
                            })
                            .map(|s| s.name.clone())
                    })
                    .collect();
                profile.layout = doc.saved.clone();
                doc.profiles.revision += 1;
            }
            doc.profiles.automatic = false;
        }
    } else {
        restore(backend, &trial.previous, store).await?;
    }
    save_json_atomic(path, &doc).await?;
    runtime.trial = None;
    runtime.applied = true;
    runtime.error = None;
    Ok(doc)
}

pub(super) async fn tick<B: Backend>(backend: &B, store: &StateStore) -> Result<(Document, bool)> {
    tick_at(
        backend,
        store,
        &path(),
        &mut *RUNTIME.lock().await,
        now(),
        Instant::now(),
    )
    .await
}
pub(super) async fn document() -> Result<Document> {
    load_json_or_default(&path(), "display layout").await
}
async fn tick_at<B: Backend>(
    backend: &B,
    store: &StateStore,
    path: &Path,
    runtime: &mut Runtime,
    now: u64,
    instant: Instant,
) -> Result<(Document, bool)> {
    let mut doc: Document = load_json_or_default(path, "display layout").await?;
    let (preparing, generation) = store
        .read(|s| {
            (
                s.power_sleep.preparing_for_sleep,
                s.power_sleep.resume_generation,
            )
        })
        .await;
    if preparing {
        runtime.trial = None;
        return Ok((doc, true));
    }
    let tick = Tick {
        backend,
        store,
        path,
        now,
        instant,
        generation,
    };
    if let Some(trial) = doc.trial.take() {
        if tick.confirms(runtime, &doc.profiles, &trial).await? {
            return Ok((
                finish_at(backend, &trial.id, true, store, path, runtime).await?,
                false,
            ));
        }
        if tick.pending(runtime, &trial).await? {
            doc.trial = Some(trial);
            return Ok((doc, true));
        }
        return tick.roll_back(runtime, doc, trial).await;
    }
    let outputs = backend.outputs().await?;
    let current_topology = topology(&outputs);
    if current_topology != runtime.topology || runtime.resume != generation {
        runtime.topology = current_topology.clone();
        runtime.resume = generation;
        runtime.since = Some(instant);
        runtime.applied = false;
        runtime.error = None;
    }
    if doc.profiles.automatic && !doc.profiles.items.is_empty() {
        if let Some(result) = tick
            .automatic(runtime, &mut doc, &outputs, &current_topology)
            .await?
        {
            return Ok((result, true));
        }
        if let Some(error) = &doc.profiles.error {
            bail!(error.clone());
        }
    }
    let paused = runtime
        .apply_saved(backend, &doc, &outputs, store, instant)
        .await?;
    Ok((doc, paused))
}

const AUTOMATIC_ROLLBACK: &str = "Automatic profile was interrupted or did not reach the requested state; previous layout restored. Edit the profile or toggle automatic switching to retry.";

/// One policy tick's inputs, shared by its trial and profile steps.
struct Tick<'a, B> {
    backend: &'a B,
    store: &'a StateStore,
    path: &'a Path,
    now: u64,
    instant: Instant,
    generation: u64,
}

impl<B: Backend> Tick<'_, B> {
    /// An automatic trial whose profile still matches and is observed applied
    /// confirms itself. A changed or ambiguous match invalidates it and must
    /// enter rollback, even when profile selection itself fails.
    async fn confirms(
        &self,
        runtime: &mut Runtime,
        profiles: &super::profiles::Catalog,
        trial: &Trial,
    ) -> Result<bool> {
        if !(trial.automatic
            && runtime.trial.as_deref() == Some(&trial.id)
            && runtime.resume == self.generation
            && self.now < trial.expires_at)
        {
            return Ok(false);
        }
        let outputs = self.backend.outputs().await?;
        let context = self.store.display_context.read().await.clone();
        let context = context.unwrap_or_default();
        let selected = profiles.select(&outputs, &context).ok().flatten();
        if selected.map(|p| p.name.as_str()) != trial.profile.as_deref()
            || topology(&outputs) != runtime.topology
        {
            runtime.trial = None;
            return Ok(false);
        }
        Ok(trial.proposed.observed_in(&outputs))
    }

    /// The preview is still live and awaiting the user's confirmation.
    async fn pending(&self, runtime: &Runtime, trial: &Trial) -> Result<bool> {
        if !(runtime.trial.as_deref() == Some(&trial.id)
            && self.now < trial.expires_at
            && runtime
                .deadline
                .is_some_and(|deadline| self.instant < deadline)
            && runtime.resume == self.generation)
        {
            return Ok(false);
        }
        Ok(topology(&self.backend.outputs().await?) == runtime.topology)
    }

    async fn roll_back(
        &self,
        runtime: &mut Runtime,
        mut doc: Document,
        trial: Trial,
    ) -> Result<(Document, bool)> {
        restore(self.backend, &trial.previous, self.store).await?;
        if trial.automatic {
            doc.profiles.error = Some(AUTOMATIC_ROLLBACK.into());
        }
        save_json_atomic(self.path, &doc).await?;
        runtime.trial = None;
        runtime.applied = true;
        if trial.automatic {
            bail!(AUTOMATIC_ROLLBACK);
        }
        Ok((doc, false))
    }

    /// Previews the matching profile once per topology/context/revision after
    /// the topology has settled. A failure is recorded on the profile catalog.
    async fn automatic(
        &self,
        runtime: &mut Runtime,
        doc: &mut Document,
        outputs: &[Output],
        topology: &[(String, i64)],
    ) -> Result<Option<Document>> {
        let Some(context) = self.store.display_context.read().await.clone() else {
            return Ok(None);
        };
        let key = format!(
            "{:?}",
            (doc.profiles.revision, topology, &context, self.generation)
        );
        let settled = runtime
            .since
            .is_none_or(|since| self.instant.duration_since(since) >= Duration::from_secs(5));
        if doc.profiles.attempted.as_deref() == Some(&key)
            || !settled
            || self
                .store
                .read(|s| s.display_policy.docking_state == super::DockingState::Applying)
                .await
        {
            return Ok(None);
        }
        doc.profiles.attempted = Some(key);
        doc.profiles.error = None;
        save_json_atomic(self.path, &*doc).await?;
        match self.preview_profile(runtime, doc, outputs, &context).await {
            Ok(result) => Ok(result),
            Err(error) => {
                let mut failed: Document =
                    load_json_or_default(self.path, "display layout").await?;
                failed.profiles.error = Some(format!(
                    "Automatic profile failed: {error:#}. Edit the profile or toggle automatic switching to retry."
                ));
                save_json_atomic(self.path, &failed).await?;
                Err(error)
            }
        }
    }

    async fn preview_profile(
        &self,
        runtime: &mut Runtime,
        doc: &Document,
        outputs: &[Output],
        context: &super::profiles::Context,
    ) -> Result<Option<Document>> {
        let Some(profile) = doc.profiles.select(outputs, context)?.cloned() else {
            return Ok(None);
        };
        let proposed = profile.resolve(outputs)?;
        let policy = self.store.read(|s| s.display_policy.policy.clone()).await;
        let mut result = preview_at(
            self.backend,
            Preview {
                baseline: baseline(outputs, &policy, doc),
                outputs: proposed.outputs,
            },
            self.store,
            self.path,
            runtime,
        )
        .await?;
        let trial = result.trial.as_mut().context("Profile trial missing")?;
        trial.profile = Some(profile.name);
        trial.automatic = true;
        save_json_atomic(self.path, &result).await?;
        Ok(Some(result))
    }
}

pub(super) async fn profile_action<B: Backend>(
    backend: &B,
    request: super::profiles::Request,
    store: &StateStore,
) -> Result<Document> {
    profile_action_at(backend, request, store, &path(), &mut *RUNTIME.lock().await).await
}
async fn profile_action_at<B: Backend>(
    backend: &B,
    request: super::profiles::Request,
    store: &StateStore,
    path: &Path,
    runtime: &mut Runtime,
) -> Result<Document> {
    backend.eligible().await?;
    super::ensure_docking_settled(store).await?;
    need!(
        !store.read(|s| s.power_sleep.preparing_for_sleep).await,
        NotChanged::Sleep,
        "Cannot edit profiles during sleep preparation"
    );
    let mut doc: Document = load_json_or_default(path, "display layout").await?;
    need!(
        doc.trial.is_none(),
        NotChanged::OnTrial,
        "Finish the layout preview before editing profiles"
    );
    let outputs = backend.outputs().await?;
    if let super::profiles::Request::Preview { name } = request {
        let profile = doc.profiles.get(&name)?;
        let proposed = profile.resolve(&outputs)?;
        let policy = store.read(|s| s.display_policy.policy.clone()).await;
        let mut result = preview_at(
            backend,
            Preview {
                baseline: baseline(&outputs, &policy, &doc),
                outputs: proposed.outputs,
            },
            store,
            path,
            runtime,
        )
        .await?;
        result
            .trial
            .as_mut()
            .context("Profile trial missing")?
            .profile = Some(name);
        // The layout is on the screen already.
        let saved = save_json_atomic(path, &result).await;
        saved.map_err(unconfirmed)?;
        return Ok(result);
    }
    let mut current = Layout::observed(&outputs);
    // Metadata edits (especially disabling automation) remain available when
    // saved monitor identities can no longer be resolved unambiguously.
    let configured = doc.saved.connected(&outputs).unwrap_or_default();
    for setting in &mut current.outputs {
        if let Some(saved) = configured
            .outputs
            .iter()
            .find(|s| s.name == setting.name && s.observed_in(&outputs))
        {
            setting.relative.clone_from(&saved.relative);
            setting.match_connector = saved.match_connector;
            setting.identity.clone_from(&saved.identity);
        }
    }
    current.validate(&outputs, true)?;
    let capture = matches!(request, super::profiles::Request::Capture { .. });
    doc.profiles.edit(request, current.clone())?;
    if capture {
        // Capturing selects this layout as the saved manual baseline too;
        // otherwise restart or a subsequent card edit could restore the old
        // profile's geometry or discard captured advanced attributes.
        doc.saved = current;
        doc.manual_enablement = true;
    }
    save_json_atomic(path, &doc).await?;
    Ok(doc)
}

impl Runtime {
    // A saved layout gets one attempt per stable topology/resume. Failure stays
    // visible without repeatedly issuing destructive mode changes.
    async fn apply_saved<B: Backend>(
        &mut self,
        backend: &B,
        doc: &Document,
        outputs: &[Output],
        store: &StateStore,
        instant: Instant,
    ) -> Result<bool> {
        if !self.applied && !doc.saved.outputs.is_empty() {
            if self
                .since
                .is_some_and(|since| instant.duration_since(since) < Duration::from_secs(5))
            {
                return Ok(true);
            }
            self.applied = true;
            let present = match doc.restoration(outputs) {
                Ok(present) => present,
                Err(error) => {
                    self.error = Some(error.to_string());
                    return Err(error);
                }
            };
            // A saved external-only layout cannot be applied while its enabled
            // outputs are unplugged. Let reconciliation restore the laptop.
            if present.outputs.iter().any(|s| s.enabled) {
                let result = async {
                    present.validate(outputs, false)?;
                    apply(backend, &present, store).await
                }
                .await;
                self.error = result.err().map(|error| format!(
                    "Saved layout was not applied: {error:#}. Preview a corrected layout to retry."
                ));
            }
        }
        if let Some(error) = &self.error {
            bail!(error.clone())
        }
        Ok(false)
    }
}

pub(super) async fn saved_internal(name: &str) -> Result<Option<Setting>> {
    saved_internal_at(&path(), name).await
}
async fn saved_internal_at(path: &Path, name: &str) -> Result<Option<Setting>> {
    let doc: Document = load_json_or_default(path, "display layout").await?;
    Ok(doc
        .saved
        .outputs
        .into_iter()
        .find(|s| s.name == name)
        .map(|mut setting| {
            // Policy/fallback asked to enable it; retain geometry even if the
            // last manual layout saved this laptop as disabled.
            setting.enabled = true;
            setting.mirror_of.clear();
            setting
        }))
}

#[cfg(test)]
mod tests;
