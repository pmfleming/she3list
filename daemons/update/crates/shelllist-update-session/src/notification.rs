//! Notification payload and generic delivery port. Update policy lives in updates::desktop.
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{future::Future, path::PathBuf, pin::Pin, sync::Arc};
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationAction {
    pub key: String,
    pub label: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationHints {
    pub urgency: u8,
    pub category: String,
    pub desktop_entry: String,
    pub image_path: String,
    pub sound_name: String,
    pub sound_file: String,
    pub resident: bool,
    pub transient: bool,
    pub suppress_sound: bool,
    pub image_data_present: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncomingNotification {
    pub app_name: String,
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    pub actions: Vec<NotificationAction>,
    pub hints: NotificationHints,
    pub expire_timeout: i32,
}

type DeliveryFuture = Pin<Box<dyn Future<Output = Result<()>> + Send>>;
type Deliver = dyn Fn(String, String, IncomingNotification) -> DeliveryFuture + Send + Sync;
pub struct NotificationService {
    durable: bool,
    deliver: Arc<Deliver>,
}
impl NotificationService {
    pub fn new(
        durable: bool,
        deliver: impl Fn(String, String, IncomingNotification) -> DeliveryFuture + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            durable,
            deliver: Arc::new(deliver),
        })
    }
    pub fn durable_updates(&self) -> bool {
        self.durable
    }
    pub async fn notify_update_once(
        &self,
        key: String,
        run: String,
        incoming: IncomingNotification,
    ) -> Result<()> {
        (self.deliver)(key, run, incoming).await
    }
    #[cfg(test)]
    pub fn swaync() -> Arc<Self> {
        Self::new(false, |_, _, _| Box::pin(async { Ok(()) }))
    }
    #[cfg(test)]
    pub fn native(engine: Arc<tests::NotificationEngine>) -> Arc<Self> {
        Self::new(true, move |key, _, incoming| {
            let engine = engine.clone();
            Box::pin(async move { engine.deliver(key, incoming).await })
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
    use super::{Arc, IncomingNotification, PathBuf, Result};
    use std::collections::BTreeMap;
    pub struct NotificationEngine {
        path: PathBuf,
        delivered: tokio::sync::Mutex<BTreeMap<String, IncomingNotification>>,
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
        pub async fn deliver(&self, key: String, incoming: IncomingNotification) -> Result<()> {
            let mut delivered = self.delivered.lock().await;
            delivered.entry(key).or_insert(incoming);
            shelllist_daemon_core::write_bytes_atomic(
                &self.path,
                &serde_json::to_vec(&*delivered)?,
                shelllist_daemon_core::AtomicFilePolicy::PRIVATE,
            )?;
            Ok(())
        }
        pub async fn active(&self) -> Vec<IncomingNotification> {
            self.delivered.lock().await.values().cloned().collect()
        }
    }
}
