//! Kernel/socket lifetime and D-Bus name lifetime are distinct authorities.
use shelllist_daemon_tokio::{OwnerLossMonitor, SocketSession};

#[derive(Clone)]
pub(super) enum Owner {
    Bus {
        name: String,
        monitor: OwnerLossMonitor,
    },
    Socket(SocketSession),
}
impl Owner {
    pub(super) const fn bus(name: String, monitor: OwnerLossMonitor) -> Self {
        Self::Bus { name, monitor }
    }
    pub(super) fn name(&self) -> &str {
        match self {
            Self::Bus { name, .. } => name,
            Self::Socket(session) => session.owner(),
        }
    }
    pub(super) async fn exists(&self) -> bool {
        match self {
            Self::Bus { monitor, name, .. } => matches!(monitor.has_owner(name).await, Ok(true)),
            Self::Socket(session) => !session.is_closed(),
        }
    }
    pub(super) async fn closed(&self) {
        match self {
            Self::Bus { monitor, name, .. } => {
                let _ = monitor.wait(name).await;
            }
            Self::Socket(session) => session.closed().await,
        }
    }
}
