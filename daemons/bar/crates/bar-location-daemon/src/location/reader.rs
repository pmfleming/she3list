//! Private reads and narrow controls restricted to the actual active local caller.
use super::{
    Control,
    control::{self, Command, Request},
    storage::Storage,
};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use zbus::{Connection, message::Header};

pub(super) struct Reader {
    pub storage: Storage,
    pub commands: mpsc::Sender<Command>,
    pub changes: watch::Sender<Control>,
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
        let state = self
            .storage
            .load()
            .map_err(|_| zbus::fdo::Error::Failed("Location state unavailable".into()))?;
        serde_json::to_string(&state.accepted)
            .map_err(|_| zbus::fdo::Error::Failed("Location encoding failed".into()))
    }
    async fn get_control(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> zbus::fdo::Result<String> {
        authorize(&header, connection, "org.laufan.location-timezone.read").await?;
        let state = self
            .storage
            .load()
            .map_err(|_| zbus::fdo::Error::Failed("Location state unavailable".into()))?;
        Ok(control::status(&state).to_string())
    }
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
