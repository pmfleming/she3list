//! Notification payload and generic delivery port. Update policy lives in updates::desktop.
use anyhow::Result;
pub use bar_api::notifications::{
    UpdateNotice,
    active::{Incoming, NotificationAction, NotificationHints},
};
use std::{future::Future, path::PathBuf, pin::Pin, sync::Arc};

type DeliveryFuture = Pin<Box<dyn Future<Output = Result<()>> + Send>>;
type Deliver = dyn Fn(UpdateNotice) -> DeliveryFuture + Send + Sync;
pub struct NotificationService {
    durable: bool,
    deliver: Arc<Deliver>,
}
impl NotificationService {
    pub fn new(
        durable: bool,
        deliver: impl Fn(UpdateNotice) -> DeliveryFuture + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            durable,
            deliver: Arc::new(deliver),
        })
    }
    pub fn durable_updates(&self) -> bool {
        self.durable
    }
    pub async fn notify_update_once(&self, notice: UpdateNotice) -> Result<()> {
        (self.deliver)(notice).await
    }
    #[cfg(test)]
    pub fn swaync() -> Arc<Self> {
        Self::new(false, |_| Box::pin(async { Ok(()) }))
    }
    #[cfg(test)]
    pub fn native(engine: Arc<tests::NotificationEngine>) -> Arc<Self> {
        Self::new(true, move |notice| {
            let engine = engine.clone();
            Box::pin(async move { engine.deliver(notice.key, notice.notification).await })
        })
    }
}
pub fn legacy_database_path() -> PathBuf {
    if let Some(path) = std::env::var_os("BAR_DAEMON_NOTIFICATION_DATABASE") {
        return path.into();
    }
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state")
        });
    state.join("bar-daemon/notifications.sqlite3")
}
#[cfg(test)]
pub(crate) mod tests {
    use super::{Arc, Incoming, PathBuf, Result};
    use std::collections::BTreeMap;
    pub struct NotificationEngine {
        path: PathBuf,
        delivered: tokio::sync::Mutex<BTreeMap<String, Incoming>>,
    }
    impl NotificationEngine {
        pub async fn persistent(path: PathBuf) -> Result<Arc<Self>> {
            let delivered = match std::fs::read(&path) {
                Ok(bytes) => serde_json::from_slice(&bytes)?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
                Err(e) => return Err(e.into()),
            };
            Ok(Arc::new(Self {
                path,
                delivered: tokio::sync::Mutex::new(delivered),
            }))
        }
        pub async fn deliver(&self, key: String, incoming: Incoming) -> Result<()> {
            let mut delivered = self.delivered.lock().await;
            delivered.entry(key).or_insert(incoming);
            shelllist_daemon_core::write_bytes_atomic(
                &self.path,
                &serde_json::to_vec(&*delivered)?,
                shelllist_daemon_core::AtomicFilePolicy::PRIVATE,
            )?;
            Ok(())
        }
        pub async fn active(&self) -> Vec<Incoming> {
            self.delivered.lock().await.values().cloned().collect()
        }
    }
}
