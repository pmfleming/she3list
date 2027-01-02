//! A notification on its way to whoever shows it. What is worth one is decided in
//! `updates::desktop`.
use std::{future::Future, pin::Pin, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotificationAction {
    pub key: String,
    pub label: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IncomingNotification {
    pub app_name: String,
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    pub actions: Vec<NotificationAction>,
    pub hints: NotificationHints,
    pub expire_timeout: i32,
}

type Delivery = Pin<Box<dyn Future<Output = Result<()>> + Send>>;
type Deliver = dyn Fn(String, String, IncomingNotification) -> Delivery + Send + Sync;

/// Takes a notification with the key that makes it the same one, and with the run that a
/// click on it shows.
#[derive(Clone)]
pub struct NotificationService(Arc<Deliver>);

impl NotificationService {
    pub fn new(
        deliver: impl Fn(String, String, IncomingNotification) -> Delivery + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(deliver))
    }

    /// The daemon of the bar, which remembers the keys that it has shown.
    pub fn desktop() -> Self {
        Self::new(|key, run, notification| Box::pin(to_the_bar(key, run, notification)))
    }

    pub async fn notify_once(
        &self,
        key: String,
        run: String,
        notification: IncomingNotification,
    ) -> Result<()> {
        (self.0)(key, run, notification).await
    }
}

async fn to_the_bar(key: String, run: String, notification: IncomingNotification) -> Result<()> {
    let notification = serde_json::to_string(&notification)?;
    let deliver = async {
        let connection = zbus::Connection::session().await?;
        let proxy = zbus::Proxy::new(
            &connection,
            "org.laufan.BarNotificationDaemon",
            "/org/laufan/BarDaemon",
            "org.laufan.BarNotificationInternal1",
        )
        .await?;
        let params = (key, run, notification);
        proxy
            .call::<_, _, ()>("NotifyUpdateOnce", &params)
            .await
            .context("The bar does not take the notification")
    };
    tokio::time::timeout(Duration::from_secs(3), deliver)
        .await
        .context("Notification delivery timed out")?
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{IncomingNotification, NotificationService};
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };

    /// Shows each key once, as the bar does, also after this daemon was started again.
    #[derive(Clone, Default)]
    pub struct Shown(Arc<Mutex<BTreeMap<String, IncomingNotification>>>);

    impl Shown {
        pub fn service(&self) -> NotificationService {
            let shown = Arc::clone(&self.0);
            NotificationService::new(move |key, _, notification| {
                shown.lock().unwrap().entry(key).or_insert(notification);
                Box::pin(async { Ok(()) })
            })
        }
        pub fn all(&self) -> Vec<IncomingNotification> {
            self.0.lock().unwrap().values().cloned().collect()
        }
    }
}
