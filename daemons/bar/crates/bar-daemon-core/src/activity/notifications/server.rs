use std::{collections::HashMap, fmt, sync::Arc};

use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use zbus::{Connection, OwnedVariant, Signature, fdo, object_server::SignalEmitter};

use super::{
    engine::NotificationEngine,
    model::{
        IncomingNotification, NotificationAction, NotificationHints, NotificationSignal,
        close_reason,
    },
};

pub(crate) const BUS_NAME: &str = "org.freedesktop.Notifications";
pub(crate) const OBJECT_PATH: &str = "/org/freedesktop/Notifications";

pub(crate) struct NotificationServer {
    engine: Arc<NotificationEngine>,
}

impl NotificationServer {
    pub(crate) fn new(engine: Arc<NotificationEngine>) -> Self {
        Self { engine }
    }
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl NotificationServer {
    async fn get_capabilities(&self) -> Vec<String> {
        vec![
            "actions".into(),
            "action-icons".into(),
            "body".into(),
            // Shelllist renders all notification text as PlainText. Do not
            // advertise markup or invite clients to supply HTML/image tags.
            "icon-static".into(),
            "inline-reply".into(),
            "persistence".into(),
        ]
    }

    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<String>,
        hints: Hints,
        expire_timeout: i32,
    ) -> fdo::Result<u32> {
        if !actions.len().is_multiple_of(2) {
            return Err(fdo::Error::InvalidArgs(
                "notification actions must contain key/label pairs".into(),
            ));
        }
        let mut actions = actions.into_iter();
        let actions = std::iter::from_fn(|| actions.next().zip(actions.next()))
            .map(|(key, label)| NotificationAction { key, label })
            .collect::<Vec<_>>();
        self.engine
            .notify(
                replaces_id,
                IncomingNotification {
                    app_name: app_name.into(),
                    app_icon: app_icon.into(),
                    summary: summary.into(),
                    body: body.into(),
                    actions,
                    hints: normalize_hints(&hints),
                    expire_timeout,
                },
            )
            .await
            .map_err(|error| fdo::Error::Failed(error.to_string()))
    }

    async fn close_notification(&self, id: u32) -> fdo::Result<()> {
        self.engine
            .close(id, close_reason::CLOSED_BY_CALL)
            .await
            .map(|_| ())
            .map_err(|error| fdo::Error::Failed(error.to_string()))
    }

    async fn get_server_information(&self) -> (String, String, String, String) {
        (
            "bar-daemon".into(),
            "laufan".into(),
            env!("CARGO_PKG_VERSION").into(),
            "1.2".into(),
        )
    }

    #[zbus(signal)]
    pub(crate) async fn notification_closed(
        emitter: &SignalEmitter<'_>,
        id: u32,
        reason: u32,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    pub(crate) async fn action_invoked(
        emitter: &SignalEmitter<'_>,
        id: u32,
        action_key: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    pub(crate) async fn notification_replied(
        emitter: &SignalEmitter<'_>,
        id: u32,
        text: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    pub(crate) async fn activation_token(
        emitter: &SignalEmitter<'_>,
        id: u32,
        activation_token: &str,
    ) -> zbus::Result<()>;
}

pub(crate) async fn forward_signals(engine: Arc<NotificationEngine>, connection: Connection) {
    let mut signals = engine.subscribe_signals();
    loop {
        let signal = match signals.recv().await {
            Ok(signal) => signal,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(count)) => {
                tracing::warn!(count, "notification D-Bus signal dispatcher lagged");
                continue;
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
        };
        if let Err(error) = emit_signal(&connection, signal).await {
            tracing::warn!(%error, "notification D-Bus signal could not be emitted");
        }
    }
}

async fn emit_signal(connection: &Connection, signal: NotificationSignal) -> zbus::Result<()> {
    let emitter = SignalEmitter::new(connection, OBJECT_PATH)?;
    match signal {
        NotificationSignal::Closed { id, reason } => {
            NotificationServer::notification_closed(&emitter, id, reason).await
        }
        NotificationSignal::ActionInvoked { id, action_key } => {
            NotificationServer::action_invoked(&emitter, id, &action_key).await
        }
        NotificationSignal::ActivationToken { id, token } => {
            NotificationServer::activation_token(&emitter, id, &token).await
        }
        NotificationSignal::Replied { id, text } => {
            NotificationServer::notification_replied(&emitter, id, &text).await
        }
    }
}

fn normalize_hints(hints: &Hints) -> NotificationHints {
    NotificationHints {
        urgency: hints.byte("urgency").unwrap_or(1).min(2),
        category: hints.string("category"),
        desktop_entry: hints
            .string("desktop-entry")
            .or_else_empty(|| hints.string("desktop_entry")),
        image_path: hints
            .string("image-path")
            .or_else_empty(|| hints.string("image_path")),
        sound_name: hints.string("sound-name"),
        sound_file: hints.string("sound-file"),
        resident: hints.flag("resident"),
        transient: hints.flag("transient"),
        suppress_sound: hints.flag("suppress-sound"),
        image_data_present: hints.contains("image-data") || hints.contains("image_data"),
    }
}

trait EmptyStringFallback {
    fn or_else_empty(self, fallback: impl FnOnce() -> String) -> String;
}

impl EmptyStringFallback for String {
    fn or_else_empty(self, fallback: impl FnOnce() -> String) -> String {
        if self.is_empty() { fallback() } else { self }
    }
}

/// Notify's `a{sv}` hints, keeping only the value types the daemon reads.
///
/// zbus decodes an `OwnedVariant` array element by element, so an `image-data`
/// hint (`(iiibiiay)`, any size up to the 128 MiB message limit) used to become
/// one heap `Variant` per pixel byte before anything could look at it. Here
/// every other value, image data included, is walked with `IgnoredAny` and
/// dropped while the message is parsed: only its presence is recorded.
#[derive(Debug, Default)]
pub(crate) struct Hints(HashMap<String, Hint>);

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Hint {
    Str(String),
    Bool(bool),
    Byte(u8),
    Other,
}

impl Hints {
    fn string(&self, key: &str) -> String {
        match self.0.get(key) {
            Some(Hint::Str(value)) => value.clone(),
            _ => String::new(),
        }
    }

    fn flag(&self, key: &str) -> bool {
        matches!(self.0.get(key), Some(Hint::Bool(true)))
    }

    fn byte(&self, key: &str) -> Option<u8> {
        match self.0.get(key) {
            Some(Hint::Byte(value)) => Some(*value),
            _ => None,
        }
    }

    fn contains(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }
}

impl zbus::Type for Hints {
    const SIGNATURE: &'static Signature = <HashMap<String, OwnedVariant> as zbus::Type>::SIGNATURE;
}

impl<'de> Deserialize<'de> for Hints {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct HintsVisitor;
        impl<'de> Visitor<'de> for HintsVisitor {
            type Value = Hints;
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("notification hints")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Hints, M::Error> {
                let mut hints = HashMap::new();
                while let Some(key) = map.next_key::<String>()? {
                    let value = map.next_value::<Hint>()?;
                    hints.insert(key, value);
                }
                Ok(Hints(hints))
            }
        }
        deserializer.deserialize_map(HintsVisitor)
    }
}

impl<'de> Deserialize<'de> for Hint {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct HintVisitor;
        impl<'de> Visitor<'de> for HintVisitor {
            type Value = Hint;
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a notification hint variant")
            }
            // A D-Bus variant arrives as (signature, value).
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Hint, A::Error> {
                use serde::de::Error;
                let signature = seq
                    .next_element::<Signature>()?
                    .ok_or_else(|| A::Error::invalid_length(0, &self))?;
                let missing = || A::Error::invalid_length(1, &HintVisitor);
                Ok(match signature {
                    Signature::Str => Hint::Str(seq.next_element()?.ok_or_else(missing)?),
                    Signature::Bool => Hint::Bool(seq.next_element()?.ok_or_else(missing)?),
                    Signature::U8 => Hint::Byte(seq.next_element()?.ok_or_else(missing)?),
                    _ => {
                        seq.next_element::<IgnoredAny>()?.ok_or_else(missing)?;
                        Hint::Other
                    }
                })
            }
        }
        deserializer.deserialize_any(HintVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;
    use tokio::time::{Duration, timeout};

    type NotifyBody = (String, u32, String, String, String, Vec<String>, Hints, i32);

    fn decode_notify(hints: HashMap<&str, zbus::Variant<'_>>) -> Hints {
        let message = zbus::Message::method_call(OBJECT_PATH, "Notify")
            .build(&(
                "app",
                0_u32,
                "",
                "Summary",
                "",
                Vec::<String>::new(),
                hints,
                -1_i32,
            ))
            .unwrap();
        message.body().deserialize::<NotifyBody>().unwrap().6
    }

    #[test]
    fn hints_keep_what_the_daemon_reads_and_drop_image_data_while_parsing() {
        let pixels = vec![7_u8; 256 * 256 * 4];
        let image = zbus::Variant::from((256_i32, 256_i32, 1024_i32, true, 8_i32, 4_i32, pixels));
        let hints = decode_notify(HashMap::from([
            ("urgency", zbus::Variant::from(2_u8)),
            ("category", zbus::Variant::from("email.arrived")),
            ("desktop_entry", zbus::Variant::from("org.example.Mail")),
            ("resident", zbus::Variant::from(true)),
            ("transient", zbus::Variant::from(false)),
            ("image-data", image),
            ("x-kde-origin-name", zbus::Variant::from(42_u32)),
        ]));
        assert_eq!(hints.0.get("image-data"), Some(&Hint::Other));
        assert_eq!(hints.0.get("x-kde-origin-name"), Some(&Hint::Other));
        let normalized = normalize_hints(&hints);
        assert_eq!(normalized.urgency, 2);
        assert_eq!(normalized.category, "email.arrived");
        assert_eq!(normalized.desktop_entry, "org.example.Mail");
        assert!(normalized.resident && !normalized.transient);
        assert!(normalized.image_data_present);
    }

    #[test]
    fn hints_of_an_unexpected_type_fall_back_like_missing_ones() {
        let hints = decode_notify(HashMap::from([
            ("urgency", zbus::Variant::from(9_u32)),
            ("category", zbus::Variant::from(3_i32)),
            ("resident", zbus::Variant::from("yes")),
        ]));
        let normalized = normalize_hints(&hints);
        assert_eq!(normalized.urgency, 1);
        assert_eq!(normalized.category, "");
        assert!(!normalized.resident && !normalized.image_data_present);
        // A known byte above the spec's range is clamped, as before.
        let clamped = decode_notify(HashMap::from([("urgency", zbus::Variant::from(9_u8))]));
        assert_eq!(normalize_hints(&clamped).urgency, 2);
    }

    // A private peer connection exercises real D-Bus serialization/dispatch,
    // without owning the user's session-bus name or touching their notifications.
    #[tokio::test]
    async fn client_receives_actions_tokens_replies_and_closure() {
        let engine = NotificationEngine::new(crate::state::StateStore::default()).await;
        let (server, client) = crate::test_support::dbus_peer(|builder| {
            builder.serve_at(OBJECT_PATH, NotificationServer::new(Arc::clone(&engine)))
        })
        .await
        .unwrap();
        let forwarder = tokio::spawn(forward_signals(Arc::clone(&engine), server.clone()));
        let proxy = zbus::Proxy::new(
            &client,
            BUS_NAME,
            OBJECT_PATH,
            "org.freedesktop.Notifications",
        )
        .await
        .unwrap();
        let mut invoked = proxy.receive_signal("ActionInvoked").await.unwrap();
        let mut tokens = proxy.receive_signal("ActivationToken").await.unwrap();
        let mut replies = proxy.receive_signal("NotificationReplied").await.unwrap();
        let mut closed = proxy.receive_signal("NotificationClosed").await.unwrap();
        let no_reply = engine
            .notify(0, super::super::model::incoming("test", "No reply", ""))
            .await
            .unwrap();
        assert!(
            engine
                .reply(no_reply, "Not supported".into())
                .await
                .is_err()
        );
        let hints = HashMap::from([("resident", OwnedVariant::from(true))]);
        let id: u32 = proxy
            .call(
                "Notify",
                &(
                    "test",
                    0_u32,
                    "",
                    "Message",
                    "Body",
                    vec![
                        "default",
                        "Open",
                        "mail-reply-sender",
                        "Reply in app",
                        "inline-reply",
                        "Reply here",
                    ],
                    hints,
                    -1_i32,
                ),
            )
            .await
            .unwrap();
        for key in ["default", "mail-reply-sender"] {
            engine
                .invoke_action(id, key, Some("test-token".into()))
                .await
                .unwrap();
            let signal = timeout(Duration::from_secs(1), tokens.next())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                signal.body().deserialize::<(u32, String)>().unwrap(),
                (id, "test-token".into())
            );
            let signal = timeout(Duration::from_secs(1), invoked.next())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                signal.body().deserialize::<(u32, String)>().unwrap(),
                (id, key.into())
            );
        }
        assert!(engine.reply(id, "  ".into()).await.is_err());
        engine.reply(id, "Hello".into()).await.unwrap();
        let signal = timeout(Duration::from_secs(1), replies.next())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            signal.body().deserialize::<(u32, String)>().unwrap(),
            (id, "Hello".into())
        );
        proxy
            .call::<_, _, ()>("CloseNotification", &(id,))
            .await
            .unwrap();
        let signal = timeout(Duration::from_secs(1), closed.next())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            signal.body().deserialize::<(u32, u32)>().unwrap(),
            (id, close_reason::CLOSED_BY_CALL)
        );
        assert!(engine.invoke_action(id, "default", None).await.is_err());
        assert!(engine.reply(id, "No longer live".into()).await.is_err());
        forwarder.abort();
    }
}
