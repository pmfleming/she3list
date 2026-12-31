//! Private reads and narrow controls restricted to the actual active local caller.
use super::{
    Control,
    control::{self, Command, Request},
    storage::{Published, State},
};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use zbus::{Connection, message::Header, object_server::SignalEmitter};

pub(super) const PATH: &str = "/org/laufan/LocationTimezone";

pub(super) struct Reader {
    pub published: watch::Receiver<Published>,
    pub commands: mpsc::Sender<Command>,
    pub changes: watch::Sender<Control>,
}
impl Reader {
    fn state(&self) -> zbus::fdo::Result<State> {
        self.published
            .borrow()
            .state
            .clone()
            .ok_or_else(|| zbus::fdo::Error::Failed("Location state unavailable".into()))
    }
}
fn encode(value: &impl serde::Serialize) -> zbus::fdo::Result<String> {
    serde_json::to_string(value)
        .map_err(|_| zbus::fdo::Error::Failed("Location encoding failed".into()))
}
/// One `GetState` reply: accepted location, control and status from a single
/// published snapshot, so readers never combine two revisions.
pub(super) fn state_json(published: &Published) -> Option<serde_json::Value> {
    let state = published.state.as_ref()?;
    Some(serde_json::json!({
        "accepted": state.accepted,
        "control": control::status(state),
        "status": {"message": published.message, "accepted_revision": published.status_revision},
    }))
}
/// Announce every saved state or status change. The signal carries only the
/// revision; coordinates still need an authorized read.
pub(super) async fn signal_changes(
    connection: Connection,
    mut published: watch::Receiver<Published>,
) {
    let Ok(emitter) = SignalEmitter::new(&connection, PATH) else {
        return;
    };
    while published.changed().await.is_ok() {
        let revision = published.borrow_and_update().revision();
        if let Err(error) = Reader::changed(&emitter, revision).await {
            tracing::warn!(%error, "location change signal failed");
        }
    }
}
async fn authorize(
    header: &Header<'_>,
    connection: &Connection,
    action: &str,
) -> zbus::fdo::Result<u32> {
    let sender = header
        .sender()
        .ok_or_else(|| zbus::fdo::Error::AccessDenied("Missing caller identity".into()))?;
    let authorized = tokio::time::timeout(Duration::from_secs(6), async {
        shelllist_daemon_tokio::authorize_polkit(
            connection,
            sender,
            action,
            Duration::from_secs(3),
            false,
        )
        .await?;
        zbus::fdo::DBusProxy::new(connection)
            .await?
            .get_connection_unix_user(sender.clone().into())
            .await
            .map_err(zbus::Error::from)
    })
    .await;
    match authorized {
        Ok(Ok(uid)) => return Ok(uid),
        // An ordinary refusal is the caller's business; a check that could not
        // run is a deployment fault the caller's generic denial would hide.
        Ok(Err(zbus::Error::FDO(error))) if matches!(*error, zbus::fdo::Error::AccessDenied(_)) => {
        }
        Ok(Err(error)) => tracing::warn!(%error, action, "polkit authorization check failed"),
        Err(_) => tracing::warn!(action, "polkit authorization check timed out"),
    }
    Err(zbus::fdo::Error::AccessDenied(
        "Location access requires an active local session".into(),
    ))
}

#[cfg(test)]
mod tests {
    // polkit only lets root or an action's declared owner check another user's
    // subject. The authority runs as the D-Bus name owner, so both must agree.
    #[test]
    fn shipped_policy_lets_the_service_account_check_every_action() {
        let policy =
            include_str!("../../../../packaging/polkit/org.laufan.location-timezone.policy");
        let bus = include_str!("../../../../packaging/dbus/org.laufan.LocationTimezone.conf");
        let user = bus
            .split_once("<policy user=\"")
            .and_then(|(_, rest)| rest.split_once('"'))
            .map(|(user, _)| user)
            .expect("bus name owner");
        let owner = format!(
            "<annotate key=\"org.freedesktop.policykit.owner\">unix-user:{user}</annotate>"
        );
        let actions: Vec<_> = policy.split("<action id=\"").skip(1).collect();
        assert_eq!(actions.len(), 2);
        for action in actions {
            assert!(action.contains(&owner), "action lacks owner: {action}");
        }
    }
}
#[zbus::interface(name = "org.laufan.LocationTimezone")]
impl Reader {
    async fn get_accepted(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> zbus::fdo::Result<String> {
        authorize(&header, connection, "org.laufan.location-timezone.read").await?;
        encode(&self.state()?.accepted)
    }
    async fn get_control(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> zbus::fdo::Result<String> {
        authorize(&header, connection, "org.laufan.location-timezone.read").await?;
        Ok(control::status(&self.state()?).to_string())
    }
    /// Accepted location, control and status in one consistent reply.
    async fn get_state(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> zbus::fdo::Result<String> {
        authorize(&header, connection, "org.laufan.location-timezone.read").await?;
        let published = self.published.borrow().clone();
        encode(
            &state_json(&published)
                .ok_or_else(|| zbus::fdo::Error::Failed("Location state unavailable".into()))?,
        )
    }
    /// Emitted with the revision whenever saved state or status changes.
    #[zbus(signal)]
    async fn changed(emitter: &SignalEmitter<'_>, revision: u64) -> zbus::Result<()>;
    async fn set_location_policy(
        &self,
        json: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> zbus::fdo::Result<String> {
        let uid = authorize(&header, connection, "org.laufan.location-timezone.control").await?;
        if json.len() > 4096 {
            return Err(zbus::fdo::Error::InvalidArgs(
                "Location request too large".into(),
            ));
        }
        let request: Request = serde_json::from_str(json)
            .map_err(|_| zbus::fdo::Error::InvalidArgs("Invalid location request".into()))?;
        let (reply, received) = oneshot::channel();
        let permit = self
            .commands
            .try_reserve()
            .map_err(|_| zbus::fdo::Error::Failed("Location control busy or unavailable".into()))?;
        // Publish queue membership and its epoch under the same watch lock:
        // the worker cannot start a command before its cancellation fence exists.
        self.changes.send_modify(|state| {
            state.epoch = state.epoch.wrapping_add(1);
            permit.send(Command {
                uid,
                request,
                reply,
            });
        });
        match tokio::time::timeout(Duration::from_secs(25), received).await {
            Ok(Ok(Ok(result))) => Ok(result),
            Ok(Ok(Err(message))) => Err(zbus::fdo::Error::Failed(message)),
            _ => Err(zbus::fdo::Error::Failed(
                "Location outcome unknown; read status without replaying".into(),
            )),
        }
    }
}
