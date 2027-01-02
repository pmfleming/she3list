//! A notification on its way to whoever shows it. What is worth one is decided in
//! `updates::desktop`.
use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result};
use bar_api::notifications::{NotificationDaemon, NotifyUpdate};
pub use bar_api::notifications::{
    UpdateNotice,
    active::{Incoming, NotificationAction, NotificationHints},
};
use shelllist_daemon_core::{BlockingCaller, api::Daemon as _};

type Delivery = Pin<Box<dyn Future<Output = Result<()>> + Send>>;
type Deliver = dyn Fn(UpdateNotice) -> Delivery + Send + Sync;

/// Takes a notification with the key that makes it the same one, and with the run that a
/// click on it shows.
#[derive(Clone)]
pub struct NotificationService(Arc<Deliver>);

impl NotificationService {
    pub fn new(deliver: impl Fn(UpdateNotice) -> Delivery + Send + Sync + 'static) -> Self {
        Self(Arc::new(deliver))
    }

    /// The notification daemon of the bar, which remembers the keys that it has shown. Its socket
    /// is in `runtime_dir`.
    pub fn desktop(runtime_dir: &Path) -> Self {
        let socket = runtime_dir.join(format!("{}.sock", NotificationDaemon::SOCKET));
        Self::new(move |notice| Box::pin(to_the_bar(socket.clone(), notice)))
    }

    pub async fn notify_once(&self, notice: UpdateNotice) -> Result<()> {
        (self.0)(notice).await
    }
}

/// Once the bar has answered, it has the key on its disk. Without an answer the same can be sent
/// again: it is shown once.
async fn to_the_bar(socket: PathBuf, notice: UpdateNotice) -> Result<()> {
    const PATIENCE: Duration = Duration::from_secs(3);
    let deliver = move || {
        let mut bar = BlockingCaller::connect(NotificationDaemon, &socket, PATIENCE)?;
        anyhow::Ok(bar.call::<NotifyUpdate>(&notice, PATIENCE)?)
    };
    let delivered = tokio::task::spawn_blocking(deliver).await?;
    delivered.context("The bar does not take the notification")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{Incoming, NotificationService};
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };

    /// Shows each key once, as the bar does, also after this daemon was started again.
    #[derive(Clone, Default)]
    pub struct Shown(Arc<Mutex<BTreeMap<String, Incoming>>>);

    impl Shown {
        pub fn service(&self) -> NotificationService {
            let shown = Arc::clone(&self.0);
            NotificationService::new(move |notice| {
                let mut shown = shown.lock().unwrap();
                shown.entry(notice.key).or_insert(notice.notification);
                Box::pin(async { Ok(()) })
            })
        }
        pub fn all(&self) -> Vec<Incoming> {
            self.0.lock().unwrap().values().cloned().collect()
        }
    }
}
