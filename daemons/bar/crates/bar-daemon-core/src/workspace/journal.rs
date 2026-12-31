use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::{
    AtomicFilePolicy, read_bytes_bounded,
    workspace_wire::{self as wire, Create, Lease, WindowIdentity},
};
use shelllist_hyprland::workspace::{Window, Workspace};
use std::{collections::BTreeMap, path::Path};

pub(super) const MAX_RECORDS: usize = 4096;
/// How long a settled request key still deduplicates a retry or answers
/// `workspace.operation.get`. Clients retry and reconcile unknown outcomes
/// within seconds; keys are random, so only a retry can ever reuse one.
pub(super) const SETTLED_RETENTION_MS: u64 = 10 * 60 * 1_000;

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Entry {
    pub id: i64,
    pub generation: String,
    pub monitor: String,
    pub occupied: bool,
    pub landing_pad: bool,
    #[serde(default)]
    pub keep_until_closed: bool,
    pub origin: String,
    pub icon: String,
    pub cue_assigned: bool,
    /// Last observed occupancy for icon replacement, separate from ever-occupied lifetime.
    #[serde(default)]
    pub cue_empty: bool,
}

impl Entry {
    /// Apply observed ownership and decorative cues without changing retention policy.
    /// The caller selects the first mapped window in stable address order.
    pub fn observe(&mut self, workspace: Option<&Workspace>, window: Option<&Window>) -> bool {
        let mut changed = false;
        // Empty landing pads follow observed output migration without a new identity.
        if let Some(workspace) = workspace
            && self.monitor != workspace.monitor
        {
            self.monitor.clone_from(&workspace.monitor);
            changed = true;
        }
        let was_empty = std::mem::replace(&mut self.cue_empty, window.is_none());
        changed |= was_empty != self.cue_empty;
        if let Some(window) = window {
            changed |= !self.occupied;
            self.occupied = true;
            if was_empty || !self.cue_assigned {
                self.icon =
                    crate::desktop_identity::window_icon(&window.class, &window.initial_class)
                        .unwrap_or_else(|| "workspace".into());
                self.origin = origin(window);
                self.cue_assigned = true;
                changed = true;
            }
        }
        changed
    }
}

/// The window's class, or initial class, when it is a displayable label.
fn origin(window: &Window) -> String {
    let origin = if window.class.is_empty() {
        &window.initial_class
    } else {
        &window.class
    };
    if origin.is_empty() || origin.len() > 256 || origin.chars().any(char::is_control) {
        "Workspace".into()
    } else {
        origin.into()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub(super) struct Reservation {
    pub request: Create,
    pub lease: Lease,
    pub writer: String,
    pub released: bool,
    pub placed: bool,
    pub placement: Option<wire::Placement>,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub(super) struct Target {
    pub window: WindowIdentity,
    pub token: String,
    pub attempted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub(super) struct CloseRecord {
    pub request: wire::Close,
    pub targets: Vec<Target>,
    pub status: String,
    pub error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Journal {
    pub version: u32,
    pub session: String,
    pub high: i64,
    pub entries: BTreeMap<i64, Entry>,
    pub reservations: BTreeMap<String, Reservation>,
    pub closes: BTreeMap<String, CloseRecord>,
    pub history: BTreeMap<String, Vec<i64>>,
    #[serde(default)]
    pub handoffs: BTreeMap<String, super::handoff::Handoff>,
    /// Admission wall time (Unix ms) of each reservation and close key.
    #[serde(default)]
    pub admitted: BTreeMap<String, u64>,
}

impl Journal {
    pub fn empty(session: String) -> Self {
        Self {
            version: wire::VERSION,
            session,
            high: 5,
            entries: BTreeMap::new(),
            reservations: BTreeMap::new(),
            closes: BTreeMap::new(),
            history: BTreeMap::new(),
            handoffs: BTreeMap::new(),
            admitted: BTreeMap::new(),
        }
    }

    pub fn load(path: &Path, session: &str) -> Result<Self> {
        let bytes = match read_bytes_bounded(path, 16 * 1024 * 1024) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Ok(Self::empty(session.into())),
            Err(error) => return Err(error.into()),
        };
        let mut journal: Self = serde_json::from_slice(&bytes)?;
        journal.validate(session)?;
        journal.fence_restart();
        // Keys from journals that predate admission times get a full
        // retention window from now; the fencing above has settled them.
        let now = crate::time::unix_ms();
        for key in journal.reservations.keys().chain(journal.closes.keys()) {
            journal.admitted.entry(key.clone()).or_insert(now);
        }
        journal.prune(now);
        Ok(journal)
    }

    fn validate(&self, session: &str) -> Result<()> {
        ensure!(
            self.version == wire::VERSION && self.session == session,
            "workspace journal session/version mismatch"
        );
        ensure!(
            (5..=wire::MAX_WORKSPACE_ID).contains(&self.high),
            "invalid workspace high watermark"
        );
        ensure!(
            self.reservations.len() + self.closes.len() <= MAX_RECORDS,
            "workspace journal exceeds admission limit"
        );
        ensure!(
            self.entries
                .iter()
                .all(|(id, entry)| *id > 5 && *id <= self.high && entry.id == *id),
            "invalid workspace entries"
        );
        ensure!(
            self.reservations
                .iter()
                .all(|(key, r)| wire::valid_request_id(key)
                    && key == &r.request.request_id
                    && key == &r.lease.request_id
                    && r.lease.session == session
                    && r.request.context.session == session
                    && (1..=wire::MAX_WORKSPACE_ID).contains(&r.lease.workspace_id)),
            "invalid reservation identity"
        );
        ensure!(self.handoffs.len() <= 128, "too many launch handoffs");
        for (key, handoff) in &self.handoffs {
            let reservation = self
                .reservations
                .get(key)
                .context("orphan launch handoff")?;
            ensure!(
                handoff.window.workspace_id == reservation.lease.workspace_id
                    && handoff.excluded.len() <= 512
                    && wire::valid_request_id(&handoff.token),
                "invalid launch handoff"
            );
        }
        Ok(())
    }

    /// A restarted owner fences every old placement writer, pending close and
    /// replacement observer. No old effect is resumed, even when its last
    /// durable receipt precedes compositor dispatch.
    fn fence_restart(&mut self) {
        // Older journals already identify manual creates by their reservation.
        // Preserve those still-owned entries, but never undo an admitted close.
        for entry in self.entries.values_mut() {
            if !self
                .closes
                .values()
                .any(|close| close.request.context.workspace_id == entry.id)
                && self.reservations.values().any(|reservation| {
                    reservation.request.purpose == wire::Purpose::LandingPad
                        && reservation.request.workspace_id.is_none()
                        && reservation.lease.workspace_id == entry.id
                        && reservation.lease.generation == entry.generation
                })
            {
                entry.keep_until_closed = true;
            }
        }
        for reservation in self.reservations.values_mut() {
            if !reservation.released {
                reservation.released = true;
                reservation.status = "unknown".into();
            }
        }
        for close in self.closes.values_mut() {
            if matches!(close.status.as_str(), "dispatching" | "waiting") {
                close.status = "unknown".into();
            }
        }
        // A replacement is never replayed or re-adopted after restart.
        for handoff in self.handoffs.values_mut() {
            handoff.watching = false;
        }
    }

    /// Forget settled tombstones once their retention window has passed.
    ///
    /// A record stays while anything still depends on it:
    /// - an unreleased reservation is a live placement lease, and a pending
    ///   (`dispatching`/`waiting`) close is what `closing` and close dedupe read;
    /// - a launch handoff is keyed by, and validated against, its reservation;
    /// - while a workspace entry exists, its close records mark it explicitly
    ///   closed (no empty grace, and `load` must never re-adopt it as manual),
    ///   and a landing-pad reservation of the same generation is what `load`
    ///   uses to recognize an older manual workspace.
    ///
    /// Forgetting a released lease still fences its writer: placement and
    /// release then fail as an unknown lease instead of as fenced. Restart
    /// fencing in `load` does not depend on tombstones at all.
    pub fn prune(&mut self, now_ms: u64) {
        let expired = |admitted: &BTreeMap<String, u64>, key: &String| {
            admitted
                .get(key)
                .is_some_and(|at| now_ms.saturating_sub(*at) >= SETTLED_RETENTION_MS)
        };
        let entries = &self.entries;
        let handoffs = &self.handoffs;
        let admitted = &self.admitted;
        self.reservations.retain(|key, r| {
            let identifies_manual_entry = r.request.purpose == wire::Purpose::LandingPad
                && r.request.workspace_id.is_none()
                && entries
                    .get(&r.lease.workspace_id)
                    .is_some_and(|entry| entry.generation == r.lease.generation);
            !r.released
                || handoffs.contains_key(key)
                || identifies_manual_entry
                || !expired(admitted, key)
        });
        self.closes.retain(|key, close| {
            matches!(close.status.as_str(), "dispatching" | "waiting")
                || entries.contains_key(&close.request.context.workspace_id)
                || !expired(admitted, key)
        });
        let (reservations, closes) = (&self.reservations, &self.closes);
        self.admitted
            .retain(|key, _| reservations.contains_key(key) || closes.contains_key(key));
    }

    pub async fn save(&self, path: &Path) -> Result<()> {
        let bytes = serde_json::to_vec(self)?;
        ensure!(
            bytes.len() <= 16 * 1024 * 1024,
            "workspace journal exceeds byte limit"
        );
        shelllist_daemon_tokio::write_bytes_atomic_async(
            path.to_owned(),
            bytes,
            AtomicFilePolicy::PRIVATE,
        )
        .await?;
        Ok(())
    }

    /// Admit a new request key, first forgetting expired settled tombstones.
    /// The caller records the reservation or close under the same lock.
    pub fn admit(&mut self, key: &str, now_ms: u64) -> Result<()> {
        ensure!(wire::valid_request_id(key), "invalid request key");
        self.prune(now_ms);
        // Never forget a key that is live or still inside its retention
        // window: at the bound reject admission instead of risking replay.
        ensure!(
            self.reservations.len() + self.closes.len() < MAX_RECORDS,
            "workspace session request limit reached"
        );
        ensure!(
            !self.reservations.contains_key(key) && !self.closes.contains_key(key),
            "request key already used"
        );
        self.admitted.insert(key.into(), now_ms);
        Ok(())
    }

    pub fn allocate(&mut self, live_ids: impl Iterator<Item = i64>) -> Result<i64> {
        let highest = live_ids.max().unwrap_or(5).max(self.high).max(5);
        ensure!(
            highest < wire::MAX_WORKSPACE_ID,
            "workspace ID space exhausted"
        );
        self.high = highest + 1;
        Ok(self.high)
    }

    pub fn closing(&self, id: i64) -> bool {
        self.closes.values().any(|r| {
            r.request.context.workspace_id == id
                && matches!(r.status.as_str(), "dispatching" | "waiting")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(workspace_id: i64) -> wire::Context {
        wire::Context {
            session: "s".into(),
            monitor: "DP-1".into(),
            workspace_id,
        }
    }

    fn reservation(key: &str, purpose: wire::Purpose, id: i64, released: bool) -> Reservation {
        Reservation {
            request: Create {
                request_id: key.into(),
                context: context(1),
                purpose,
                workspace_id: None,
                origin: "Workspace".into(),
                icon: "workspace".into(),
            },
            lease: Lease {
                session: "s".into(),
                request_id: key.into(),
                workspace_id: id,
                generation: format!("generation-{id}"),
            },
            writer: "writer".into(),
            released,
            placed: false,
            placement: None,
            status: if released { "released" } else { "reserved" }.into(),
        }
    }

    fn close(key: &str, id: i64, status: &str) -> CloseRecord {
        CloseRecord {
            request: wire::Close {
                request_id: key.into(),
                context: context(id),
            },
            targets: Vec::new(),
            status: status.into(),
            error: None,
        }
    }

    fn entry(id: i64) -> Entry {
        Entry {
            id,
            generation: format!("generation-{id}"),
            monitor: "DP-1".into(),
            occupied: false,
            landing_pad: true,
            keep_until_closed: true,
            origin: "Workspace".into(),
            icon: "workspace".into(),
            cue_assigned: false,
            cue_empty: true,
        }
    }

    #[test]
    fn settled_tombstones_expire_but_live_and_referenced_records_stay() {
        use wire::Purpose::{LandingPad, Launch};
        let mut journal = Journal::empty("s".into());
        let records = [
            (
                "launch-settled",
                reservation("launch-settled", Launch, 6, true),
            ),
            ("launch-live", reservation("launch-live", Launch, 6, false)),
            (
                "launch-handoff",
                reservation("launch-handoff", Launch, 7, true),
            ),
            (
                "manual-live",
                reservation("manual-live", LandingPad, 8, true),
            ),
            (
                "manual-retired",
                reservation("manual-retired", LandingPad, 9, true),
            ),
        ];
        for (key, record) in records {
            journal.admit(key, 0).unwrap();
            journal.reservations.insert(key.into(), record);
        }
        journal
            .handoffs
            .insert("launch-handoff".into(), serde_json::from_value(serde_json::json!({
                "window": {"address":"0x1","pid":1,"workspace_id":7},
                "token": "token", "process_start": 1, "excluded": [], "replacements": 0, "watching": false
            })).unwrap());
        journal.entries.insert(8, entry(8));
        journal.entries.insert(10, entry(10));
        for (key, id, status) in [
            ("close-done", 3, "closed"),
            ("close-waiting", 4, "waiting"),
            ("close-entry", 10, "still-open"),
        ] {
            journal.admit(key, 0).unwrap();
            journal.closes.insert(key.into(), close(key, id, status));
        }
        journal.prune(SETTLED_RETENTION_MS - 1);
        assert_eq!(
            journal.reservations.len() + journal.closes.len(),
            8,
            "within retention"
        );

        journal.prune(SETTLED_RETENTION_MS);
        assert_eq!(
            journal
                .reservations
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["launch-handoff", "launch-live", "manual-live"]
        );
        assert_eq!(
            journal
                .closes
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["close-entry", "close-waiting"]
        );
        assert_eq!(
            journal.admitted.len(),
            5,
            "admission times are forgotten with their records"
        );
    }

    #[tokio::test]
    async fn the_request_limit_only_counts_unexpired_or_live_records() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("journal.json");
        let mut journal = Journal::empty("s".into());
        for index in 0..MAX_RECORDS {
            let key = format!("settled-{index}");
            journal.admit(&key, 0).unwrap();
            journal.closes.insert(key.clone(), close(&key, 1, "closed"));
        }
        assert!(journal.admit("next", 1).is_err(), "still deduplicating");
        journal.admit("next", SETTLED_RETENTION_MS).unwrap();
        assert!(journal.closes.is_empty());

        // Older journals without admission times keep a full window on load.
        journal
            .closes
            .insert("legacy".into(), close("legacy", 1, "closed"));
        journal.admitted.clear();
        journal.save(&path).await.unwrap();
        let mut restored = Journal::load(&path, "s").unwrap();
        assert!(restored.closes.contains_key("legacy"));
        assert!(restored.admit("legacy", crate::time::unix_ms()).is_err());
        restored.prune(crate::time::unix_ms() + SETTLED_RETENTION_MS);
        assert!(restored.closes.is_empty());
    }
    #[tokio::test]
    async fn allocation_is_monotonic_durable_bounded_and_corruption_is_not_empty() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("journal.json");
        let mut journal = Journal::load(&path, "s").unwrap();
        assert_eq!(journal.allocate([1, 9, -99].into_iter()).unwrap(), 10);
        journal.save(&path).await.unwrap();
        let mut restored = Journal::load(&path, "s").unwrap();
        assert_eq!(restored.allocate([1, 6].into_iter()).unwrap(), 11);
        assert!(Journal::load(&path, "different").is_err());
        restored.high = wire::MAX_WORKSPACE_ID;
        assert!(restored.allocate([].into_iter()).is_err());
        std::fs::write(path.clone(), b"broken").unwrap();
        assert!(Journal::load(&path, "s").is_err());
    }
}
