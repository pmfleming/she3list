use std::{collections::HashMap, sync::Arc};

use anyhow::{Context, Result};
use bar_api::notifications::UpdateNotice;
use zbus::OwnedVariant;

use super::{
    engine::NotificationEngine,
    model::{IncomingNotification, NotificationHints},
    swaync,
};

pub(crate) struct NotificationService {
    backend: NotificationBackend,
}

enum NotificationBackend {
    Native(Arc<NotificationEngine>),
    SwayNc,
    Remote,
}

impl NotificationService {
    pub(crate) fn native(engine: Arc<NotificationEngine>) -> Arc<Self> {
        Arc::new(Self {
            backend: NotificationBackend::Native(engine),
        })
    }

    pub(crate) fn remote() -> Arc<Self> {
        Arc::new(Self {
            backend: NotificationBackend::Remote,
        })
    }

    pub(crate) fn swaync() -> Arc<Self> {
        Arc::new(Self {
            backend: NotificationBackend::SwayNc,
        })
    }

    // The backend owns its lifetime: cancelling this future stops both native
    // expiry and signal delivery, or the fallback subscription.
    pub(crate) async fn monitor(
        self: Arc<Self>,
        state: crate::state::StateStore,
        connection: zbus::Connection,
    ) {
        match &self.backend {
            NotificationBackend::Native(engine) => {
                let sharing = state
                    .native
                    .sharing
                    .map(|observe| observe())
                    .unwrap_or_else(|| tokio::sync::watch::channel(None).1);
                tokio::join!(
                    Arc::clone(engine).run_expiry(),
                    Arc::clone(engine).run_routes(),
                    super::server::forward_signals(Arc::clone(engine), connection),
                    super::sharing::monitor(Arc::clone(engine), sharing)
                );
            }
            NotificationBackend::SwayNc => swaync::monitor(state).await,
            NotificationBackend::Remote => std::future::pending().await,
        }
    }

    pub(crate) fn native_engine(&self) -> Option<&Arc<NotificationEngine>> {
        match &self.backend {
            NotificationBackend::Native(engine) => Some(engine),
            NotificationBackend::SwayNc | NotificationBackend::Remote => None,
        }
    }

    pub(crate) fn sink(&self) -> NotificationSink {
        match &self.backend {
            NotificationBackend::Native(engine) => NotificationSink {
                backend: SinkBackend::Native(Arc::clone(engine)),
            },
            NotificationBackend::SwayNc | NotificationBackend::Remote => NotificationSink {
                backend: SinkBackend::Freedesktop,
            },
        }
    }

    /// Whether they are quiet now, which SwayNC does not say.
    pub(crate) async fn toggle_dnd(&self) -> Result<Option<bool>> {
        match &self.backend {
            NotificationBackend::Native(engine) => engine.toggle_dnd().await.map(Some),
            NotificationBackend::SwayNc | NotificationBackend::Remote => {
                swaync::toggle_dnd().await?;
                Ok(None)
            }
        }
    }

    /// Done once for each key of this daemon's own notifications. An external server keeps no
    /// keys, and its actions would lead nowhere.
    pub(crate) async fn notify_update(&self, notice: UpdateNotice) -> Result<()> {
        let UpdateNotice {
            key,
            run_id,
            mut notification,
        } = notice;
        if let Some(engine) = self.native_engine() {
            return engine.notify_update_once(key, run_id, notification).await;
        }
        notification.actions.clear();
        self.sink().send(notification).await.map(drop)
    }

    pub(crate) async fn toggle_panel(&self) -> Result<()> {
        match &self.backend {
            NotificationBackend::Native(_) => Ok(()),
            NotificationBackend::SwayNc | NotificationBackend::Remote => {
                swaync::toggle_panel().await
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct NotificationSink {
    backend: SinkBackend,
}

#[derive(Clone)]
enum SinkBackend {
    Native(Arc<NotificationEngine>),
    Freedesktop,
}

impl NotificationSink {
    pub(crate) async fn send(&self, notification: IncomingNotification) -> Result<u32> {
        match &self.backend {
            SinkBackend::Native(engine) => engine.notify(0, notification).await,
            SinkBackend::Freedesktop => send_freedesktop(notification).await,
        }
    }
}

async fn send_freedesktop(notification: IncomingNotification) -> Result<u32> {
    let connection = crate::bus::session()
        .await
        .context("connect to notification session bus")?;
    send_freedesktop_on(&connection, notification).await
}

pub(crate) async fn send_freedesktop_on(
    connection: &zbus::Connection,
    notification: IncomingNotification,
) -> Result<u32> {
    let proxy = zbus::Proxy::new(
        connection,
        super::server::BUS_NAME,
        super::server::OBJECT_PATH,
        super::server::BUS_NAME,
    )
    .await
    .context("connect to notification server")?;
    let actions = notification
        .actions
        .iter()
        .flat_map(|action| [action.key.as_str(), action.label.as_str()])
        .collect::<Vec<_>>();
    let mut hints = HashMap::<String, OwnedVariant>::new();
    hints.insert(
        "urgency".into(),
        OwnedVariant::from(notification.hints.urgency),
    );
    if !notification.hints.desktop_entry.is_empty() {
        hints.insert(
            "desktop-entry".into(),
            OwnedVariant::try_from(zbus::Variant::new(
                notification.hints.desktop_entry.as_str(),
            ))
            .context("encode notification desktop identity")?,
        );
    }
    hints.insert(
        "suppress-sound".into(),
        OwnedVariant::from(notification.hints.suppress_sound),
    );
    if !notification.hints.category.is_empty() {
        hints.insert(
            "category".into(),
            OwnedVariant::try_from(zbus::Variant::new(notification.hints.category.as_str()))
                .context("encode notification category")?,
        );
    }
    proxy
        .call(
            "Notify",
            &(
                notification.app_name.as_str(),
                0u32,
                notification.app_icon.as_str(),
                notification.summary.as_str(),
                notification.body.as_str(),
                actions,
                hints,
                notification.expire_timeout,
            ),
        )
        .await
        .context("send notification")
}

pub(crate) fn internal_notification(
    icon: &str,
    summary: &str,
    body: &str,
    urgency: u8,
) -> IncomingNotification {
    IncomingNotification {
        app_name: "bar-daemon".into(),
        app_icon: icon.into(),
        summary: summary.into(),
        body: body.into(),
        actions: Vec::new(),
        hints: NotificationHints {
            urgency: urgency.min(2),
            category: "device".into(),
            ..NotificationHints::default()
        },
        expire_timeout: -1,
    }
}
