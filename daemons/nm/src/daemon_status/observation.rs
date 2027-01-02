//! One authoritative Wi-Fi status observation owner, shared by reads and watches.
//! Capture is serialized; invalidations never wait for a blocking NM read. A read
//! invalidated in flight cannot acquire a newer publication identity on completion;
//! it is read again once before the caller is told to retry.
use std::sync::Mutex;

use anyhow::Result;
use nm_api::clock::Revision;
use nm_api::replies::{Observed, Publication, StatusReading};

use crate::error::{DomainError, ErrorOperation, recover_lock};
use crate::model::WifiStatus;

const MAX_READ_ATTEMPTS: u32 = 2;

#[derive(Default)]
pub(crate) struct StatusObservations {
    capture: Mutex<()>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    generation: u64,
    latest: Option<Latest>,
}

/// The latest answer: no status, or this one.
struct Latest {
    at: Publication,
    value: Option<Box<WifiStatus>>,
}

impl StatusObservations {
    pub(crate) fn invalidate(&self) {
        let mut state = recover_lock(&self.state, "status observation");
        state.generation = state
            .generation
            .checked_add(1)
            .expect("status generation exhausted");
    }

    #[cfg(test)]
    pub(crate) fn generation(&self) -> u64 {
        recover_lock(&self.state, "status observation").generation
    }

    /// Whether the latest published status shows this access point.
    pub(crate) fn shows_access_point(&self, path: &str) -> bool {
        recover_lock(&self.state, "status observation")
            .latest
            .as_ref()
            .and_then(|latest| latest.value.as_ref()?.access_point.as_ref())
            .is_some_and(|shown| shown.path == path)
    }

    pub(crate) fn observe(&self, mut read: impl FnMut() -> Result<WifiStatus>) -> Result<Observed> {
        let _capture = recover_lock(&self.capture, "status capture");
        for _ in 0..MAX_READ_ATTEMPTS {
            let generation = recover_lock(&self.state, "status observation").generation;
            let value = read_status(&mut read);
            let mut state = recover_lock(&self.state, "status observation");
            if generation == state.generation {
                return Ok(state.publish(value));
            }
            // A change landed during the read: read once more, still under the
            // capture lock, before asking the caller to.
        }
        Err(DomainError::conflict(
            ErrorOperation::Status,
            "Wi-Fi status changed during observation; read current state again",
        )
        .into())
    }
}

fn read_status(read: &mut impl FnMut() -> Result<WifiStatus>) -> Option<Box<WifiStatus>> {
    match read() {
        Ok(status) => Some(Box::new(status)),
        Err(error) => {
            tracing::warn!(error = %crate::error::err_chain(&error), "Wi-Fi status unavailable");
            None
        }
    }
}

impl State {
    /// Stamp `value` with its publication identity, advancing the revision
    /// (and rolling the epoch at its limit) only when it changed.
    fn publish(&mut self, value: Option<Box<WifiStatus>>) -> Observed {
        let at = match &self.latest {
            Some(latest) if latest.value == value => latest.at.clone(),
            latest => {
                let at = after(latest.as_ref().map(|latest| &latest.at));
                self.latest = Some(Latest {
                    at: at.clone(),
                    value: value.clone(),
                });
                at
            }
        };
        let what = value.map_or(StatusReading::Unavailable, StatusReading::Available);
        Observed { at, what }
    }
}

/// The name of a state that is another one than that of `before`.
fn after(before: Option<&Publication>) -> Publication {
    let next = before.and_then(|before| Some((before, before.revision.next()?)));
    match next {
        Some((before, revision)) => Publication {
            revision,
            ..before.clone()
        },
        None => Publication {
            epoch: super::new_epoch(),
            revision: Revision::FIRST,
            previous_epoch: before.map(|before| before.epoch.clone()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{Observed, Result, Revision, StatusObservations, WifiStatus};
    use crate::test_support::messages::{wifi_status, wifi_status_at};

    /// Whether Wi-Fi is active; `None` when that cannot be observed.
    fn active(observed: &Observed) -> Option<bool> {
        observed.status().map(|status| status.active)
    }

    #[test]
    fn unchanged_reads_share_watch_identity_and_unavailable_is_ordered() {
        let observations = StatusObservations::default();
        let a = observations.observe(|| Ok(wifi_status(true))).unwrap();
        assert_eq!(a, observations.observe(|| Ok(wifi_status(true))).unwrap());
        let unavailable = observations
            .observe(|| anyhow::bail!("synthetic unavailable"))
            .unwrap();
        assert_eq!(active(&unavailable), None);
        assert_eq!(unavailable.at.revision.get(), 2);
        let restored = observations.observe(|| Ok(wifi_status(true))).unwrap();
        assert_eq!(restored.at.revision.get(), 3);
        assert_eq!(a.at.epoch, restored.at.epoch);
    }

    #[test]
    fn invalidation_during_capture_does_not_publish_or_consume_revision() {
        let observations = StatusObservations::default();
        let a = observations.observe(|| Ok(wifi_status(false))).unwrap();
        // A signal/owner change during every read: the retry is invalidated too.
        let mut reads = 0;
        let stale = observations.observe(|| {
            reads += 1;
            observations.invalidate();
            Ok(wifi_status(true))
        });
        assert!(stale.is_err());
        assert_eq!(reads, 2);
        assert_eq!(a, observations.observe(|| Ok(wifi_status(false))).unwrap());
    }

    #[test]
    fn a_read_invalidated_once_is_read_again_before_publishing() {
        let observations = StatusObservations::default();
        let mut reads = 0;
        let value = observations
            .observe(|| {
                reads += 1;
                if reads == 1 {
                    observations.invalidate(); // an unrelated signal landed mid-read
                    return Ok(wifi_status(true));
                }
                Ok(wifi_status(false))
            })
            .unwrap();
        assert_eq!(reads, 2);
        assert_eq!(active(&value), Some(false));
        assert_eq!(value.at.revision, Revision::FIRST);
    }

    #[test]
    fn the_published_access_point_is_known() {
        let observations = StatusObservations::default();
        assert!(!observations.shows_access_point("/ap/1"));
        observations
            .observe(|| Ok(wifi_status_at("/ap/1")))
            .unwrap();
        assert!(observations.shows_access_point("/ap/1"));
        assert!(!observations.shows_access_point("/ap/2"));
        observations
            .observe(|| {
                Ok(WifiStatus {
                    access_point: None,
                    ..wifi_status(false)
                })
            })
            .unwrap();
        assert!(!observations.shows_access_point("/ap/1"));
    }

    #[test]
    fn concurrent_read_invalidated_by_signal_cannot_overtake_fresh_capture() {
        use std::{
            sync::{Arc, mpsc},
            time::Duration,
        };
        let observations = Arc::new(StatusObservations::default());
        let (entered, started) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let old = Arc::clone(&observations);
        let stale = std::thread::spawn(move || {
            let mut reads = 0;
            old.observe(|| {
                reads += 1;
                if reads > 1 {
                    // The retry reads the state after the invalidating change.
                    return Ok(wifi_status(false));
                }
                entered.send(()).unwrap();
                wait.recv_timeout(Duration::from_secs(3)).unwrap();
                Ok(wifi_status(true))
            })
        });
        started.recv_timeout(Duration::from_secs(3)).unwrap();
        observations.invalidate();
        let fresh = Arc::clone(&observations);
        let current = std::thread::spawn(move || fresh.observe(|| Ok(wifi_status(false))));
        release.send(()).unwrap();
        // The invalidated value is never published; the retried one is, and the
        // capture after it shares its identity.
        let stale = stale.join().unwrap().unwrap();
        assert_eq!(active(&stale), Some(false));
        let current = current.join().unwrap().unwrap();
        assert_eq!(active(&current), Some(false));
        assert_eq!(current.at.revision, Revision::FIRST);
        assert_eq!(stale.at, current.at);
    }

    #[test]
    fn real_nm_owner_replacement_retires_old_scope_and_orders_unavailability() -> Result<()> {
        use crate::test_support::{
            bus::TestBus,
            workflows::{FakeNm, Outcome, isolated},
        };
        isolated(
            concat!(
                module_path!(),
                "::real_nm_owner_replacement_retires_old_scope_and_orders_unavailability"
            ),
            || {
                let bus = TestBus::new()?;
                let first = FakeNm::on_bus(&bus, [])?;
                let retired_scope = first.nm.scoped()?;
                let runtime = crate::daemon_runtime::DaemonRuntime::start(
                    first.nm,
                    tokio::runtime::Handle::current(),
                )?;
                let initial = runtime.call_status()?;
                assert!(initial.status().is_some());
                first.peer.server.release_name(crate::nm::NM_DEST)?;
                runtime.network_manager_owner_changed(None);
                let unavailable = runtime.call_status()?;
                assert_eq!(active(&unavailable), None);
                assert_eq!(unavailable.at.revision.get(), 2);
                // Keep the old unique endpoint alive: availability must follow the
                // authoritative name owner, not whichever retired peer still replies.
                let replacement = FakeNm::on_bus(&bus, [])?;
                replacement.state.lock().unwrap().current = Some(Outcome::Connected);
                runtime.network_manager_owner_changed(
                    replacement
                        .peer
                        .server
                        .unique_name()
                        .map(|name| name.as_str()),
                );
                assert!(retired_scope.ensure_current_owner().is_err());
                let restored = runtime.call_status()?;
                assert_eq!(active(&restored), Some(true));
                assert_eq!(restored.at.revision.get(), 3);
                assert_eq!(restored.at.epoch, initial.at.epoch);
                assert!(first.state.lock().unwrap().activations.is_empty());
                assert!(replacement.state.lock().unwrap().activations.is_empty());
                tokio::runtime::Handle::current().block_on(runtime.shutdown());
                Ok(())
            },
        )
    }

    #[test]
    fn rollover_lineage_survives_coalescing() {
        let observations = StatusObservations::default();
        observations.observe(|| Ok(wifi_status(false))).unwrap();
        let old_epoch = {
            let mut state = observations.state.lock().unwrap();
            let at = &mut state.latest.as_mut().unwrap().at;
            at.revision = Revision::MAX;
            at.epoch.clone()
        };
        let rolled = observations.observe(|| Ok(wifi_status(true))).unwrap();
        let next = observations.observe(|| Ok(wifi_status(false))).unwrap();
        assert_eq!(rolled.at.revision, Revision::FIRST);
        assert_eq!(next.at.revision.get(), 2);
        assert_eq!(next.at.previous_epoch.as_ref(), Some(&old_epoch));
        assert_ne!(next.at.epoch, old_epoch);
        assert_eq!(next.at.epoch, rolled.at.epoch);
    }
}
