//! What all who watch the same thing share: one reading of NetworkManager at a time, and only
//! of what somebody watches.
use std::sync::{Arc, Weak};
use std::time::Duration;

use nm_api::replies::{NetworksReply, Observed};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

use super::DaemonRuntime;
use crate::daemon_status::{SharedPayloads, refresh_payloads};
use crate::error::{ErrorOperation, err_chain};
use crate::model::{ConnectivityStatus, NetworkInventory};

const NETWORK_CHANGE_DEBOUNCE: Duration = Duration::from_millis(75);

/// What was read last. A receiver of one of these is somebody who watches it.
#[derive(Default)]
pub(crate) struct Shared {
    /// The last one that could be observed; `None` is before the first.
    pub(crate) status: watch::Sender<Option<Observed>>,
    /// `None` when it cannot be read now, as for the other two.
    pub(crate) connectivity: watch::Sender<Option<ConnectivityStatus>>,
    pub(crate) inventory: watch::Sender<Option<NetworkInventory>>,
    pub(crate) networks: watch::Sender<Option<Arc<NetworksReply>>>,
}

impl Shared {
    fn watched(&self) -> SharedPayloadDemand {
        SharedPayloadDemand {
            status: self.status.receiver_count() > 0,
            connectivity: self.connectivity.receiver_count() > 0,
            inventory: self.inventory.receiver_count() > 0,
            networks: self.networks.receiver_count() > 0,
        }
    }

    fn tell(&self, read: SharedPayloads, asked: SharedPayloadDemand) {
        // A status that changed while it was read is read again with the next change.
        if read.status.is_some() {
            news(&self.status, read.status);
        }
        if asked.connectivity {
            let state = |status: &Option<ConnectivityStatus>| {
                let state = status.as_ref().map(|status| status.state);
                state.map_or("unavailable", |state| state.as_str())
            };
            let (previous, now) = (
                state(&self.connectivity.borrow()),
                state(&read.connectivity),
            );
            let (code, captive_portal) = read
                .connectivity
                .as_ref()
                .map_or((None, false), |it| (Some(it.code), it.captive_portal));
            if news(&self.connectivity, read.connectivity) {
                tracing::info!(
                    previous_state = previous,
                    connectivity_state = now,
                    connectivity_code = code,
                    captive_portal,
                    "NetworkManager connectivity changed"
                );
            }
        }
        if asked.inventory {
            news(&self.inventory, read.inventory);
        }
        if asked.networks {
            news(&self.networks, read.networks.map(Arc::new));
        }
    }
}

/// Tells it, if it is not what was told last.
fn news<T: PartialEq>(to: &watch::Sender<T>, now: T) -> bool {
    to.send_if_modified(|last| {
        let other = *last != now;
        if other {
            *last = now;
        }
        other
    })
}

pub(super) enum Control {
    /// Read what is watched, and say when that is done: a watch begins.
    Refresh(oneshot::Sender<()>),
    /// Which of it a change in NetworkManager may have altered.
    NetworkChanged(SharedPayloadDemand),
    Refreshed(Box<SharedPayloads>, SharedPayloadDemand),
    Shutdown(oneshot::Sender<()>),
}

/// Runs until [`Control::Shutdown`], or until the runtime is gone.
pub(super) async fn run(runtime: Weak<DaemonRuntime>, mut receiver: mpsc::Receiver<Control>) {
    let mut refresh = Refresh::default();
    loop {
        let control = tokio::select! {
            control = receiver.recv() => control,
            () = refresh.due() => {
                let Some(runtime) = runtime.upgrade() else { return };
                refresh.start(&runtime);
                continue;
            }
        };
        match control {
            None => return,
            Some(Control::Shutdown(reply)) => {
                let _ = reply.send(());
                return;
            }
            // One deadline for a burst, not one reading for each signal.
            Some(Control::NetworkChanged(scope)) => refresh.later(scope),
            Some(Control::Refresh(reply)) => {
                refresh.waiting.push(reply);
                let Some(runtime) = runtime.upgrade() else {
                    return;
                };
                refresh.now(&runtime, SharedPayloadDemand::ALL);
            }
            Some(Control::Refreshed(read, asked)) => {
                let Some(runtime) = runtime.upgrade() else {
                    return;
                };
                runtime.shared.tell(*read, asked);
                refresh.done(&runtime);
            }
        }
    }
}

/// One reading at a time. What changes during it is read after it.
#[derive(Default)]
struct Refresh {
    reading: bool,
    /// What is to be read after the reading, or at `due`.
    pending: Option<SharedPayloadDemand>,
    due: Option<Instant>,
    /// Who waits for the next reading, and who for the one that runs.
    waiting: Vec<oneshot::Sender<()>>,
    served: Vec<oneshot::Sender<()>>,
}

impl Refresh {
    async fn due(&self) {
        match self.due {
            Some(due) => tokio::time::sleep_until(due).await,
            None => std::future::pending().await,
        }
    }

    fn add(&mut self, scope: SharedPayloadDemand) {
        self.pending = Some(self.pending.map_or(scope, |pending| pending.union(scope)));
    }

    fn later(&mut self, scope: SharedPayloadDemand) {
        self.add(scope);
        let due = Instant::now() + NETWORK_CHANGE_DEBOUNCE;
        self.due.get_or_insert(due);
    }

    fn now(&mut self, runtime: &Arc<DaemonRuntime>, scope: SharedPayloadDemand) {
        self.add(scope);
        self.start(runtime);
    }

    fn start(&mut self, runtime: &Arc<DaemonRuntime>) {
        self.due = None;
        if self.reading {
            return;
        }
        let Some(scope) = self.pending.take() else {
            return;
        };
        let asked = runtime.shared.watched().intersect(scope);
        if !asked.any() {
            answer(&mut self.waiting);
        } else if submit(runtime, asked) {
            self.reading = true;
            self.served = std::mem::take(&mut self.waiting);
        } else {
            self.later(scope);
        }
    }

    fn done(&mut self, runtime: &Arc<DaemonRuntime>) {
        self.reading = false;
        answer(&mut self.served);
        // What is due later stays so, unless somebody waits for it.
        if self.due.is_none() || !self.waiting.is_empty() {
            self.start(runtime);
        }
    }
}

fn answer(waiting: &mut Vec<oneshot::Sender<()>>) {
    for reply in waiting.drain(..) {
        let _ = reply.send(());
    }
}

fn submit(runtime: &Arc<DaemonRuntime>, asked: SharedPayloadDemand) -> bool {
    let control = runtime.control.clone();
    let reader = Arc::clone(runtime);
    // Also when NetworkManager is absent: that is news for whoever watches the status.
    let queued = runtime.fast_work.try_submit(
        ErrorOperation::Status,
        Box::new(move || {
            let mut read = reader
                .nm
                .scoped()
                .map(|nm| refresh_payloads(&nm, asked))
                .unwrap_or_default();
            if asked.status {
                read.status = reader.observe_status().ok();
            }
            let _ = control.blocking_send(Control::Refreshed(Box::new(read), asked));
        }),
    );
    if let Err(error) = &queued {
        tracing::warn!(error = %err_chain(error), "could not queue shared status refresh");
    }
    queued.is_ok()
}

/// What a refresh reads, or a change may have altered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SharedPayloadDemand {
    pub(crate) status: bool,
    pub(crate) connectivity: bool,
    pub(crate) inventory: bool,
    pub(crate) networks: bool,
}

impl SharedPayloadDemand {
    pub(crate) const ALL: Self = Self {
        status: true,
        connectivity: true,
        inventory: true,
        networks: true,
    };

    pub(super) const NETWORKS: Self = Self {
        status: false,
        connectivity: false,
        inventory: false,
        networks: true,
    };

    fn any(self) -> bool {
        self.status || self.connectivity || self.inventory || self.networks
    }

    fn union(self, other: Self) -> Self {
        Self {
            status: self.status || other.status,
            connectivity: self.connectivity || other.connectivity,
            inventory: self.inventory || other.inventory,
            networks: self.networks || other.networks,
        }
    }

    fn intersect(self, other: Self) -> Self {
        Self {
            status: self.status && other.status,
            connectivity: self.connectivity && other.connectivity,
            inventory: self.inventory && other.inventory,
            networks: self.networks && other.networks,
        }
    }
}
