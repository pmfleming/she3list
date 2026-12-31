//! Bugs that are known and left, because to mend them changes what callers see. Each
//! test shows one as it is, and says what would be right. Whoever mends it turns it round.
use super::*;
use crate::{
    daemon::BluetoothDaemon,
    obex::{failed, outgoing},
};
use bt_api::{replies::ErrorCode, requests::ObexEvent};
use futures::StreamExt;

impl Rig {
    async fn publish(&self, event: ObexEvent) {
        let objects = self.connection.object_server();
        let daemon = objects.interface::<_, BluetoothDaemon>(bt_api::OBJECT_PATH);
        let daemon = daemon.await.unwrap();
        let _ = daemon.get().await.obex.outgoing.events.send(event);
    }
}

async fn watch_transfers(client: &mut BufReader<UnixStream>) -> anyhow::Result<()> {
    let subscribe = json!({"op":"subscribe", "id":"sub", "streams":[stream::OBEX]});
    send(client, subscribe).await?;
    assert_eq!(next(client).await?["response"]["ok"], true);
    Ok(())
}

/// The events of transfers as D-Bus gives them.
async fn on_the_bus(
    proxy: &zbus::Proxy<'static>,
) -> anyhow::Result<impl futures::Stream<Item = Value> + Unpin> {
    let events = proxy.receive_signal("Event").await?;
    let subscribed = bus_rpc(proxy, "Subscribe", &(vec![stream::OBEX],)).await?;
    assert_eq!(subscribed["ok"], true);
    Ok(events.map(|event| {
        let (_, text): (String, String) = event.body().deserialize().unwrap();
        serde_json::from_str(&text).unwrap()
    }))
}

/// A device offers a file. Right would be: every subscriber hears of it, as on D-Bus.
/// The socket passes on only what belongs to a request of the same connection, and an
/// incoming file belongs to none.
#[tokio::test]
async fn bug_an_offered_file_is_not_announced_on_the_socket() -> anyhow::Result<()> {
    let mut rig = Rig::new().await;
    let proxy = rig.proxy().await?;
    let mut bus = on_the_bus(&proxy).await?;
    let mut client = rig.client().await;
    watch_transfers(&mut client).await?;
    let offer = ObexEvent {
        event: "authorization-requested".into(),
        direction: "incoming".into(),
        ..outgoing("obex-incoming-1", "device-opaque", "star.txt", 7)
    };
    rig.publish(offer).await;
    let event = tokio::time::timeout(Duration::from_secs(5), bus.next()).await?;
    assert_eq!(event.unwrap()["data"]["request_id"], "obex-incoming-1");
    // Time enough for the event, if it came.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let reply = call(&mut client, "bluetooth.requests.snapshot", json!({})).await?;
    assert_eq!(reply["ok"], true, "an event came before the reply");
    rig.stop().await;
    Ok(())
}

/// A transfer fails: obexd says so first, without a reason, and the daemon then says why.
/// Right would be one event with the reason. After the first event that ends a request the
/// socket drops the rest, so that its callers never learn the reason.
#[tokio::test]
async fn bug_the_reason_of_a_failed_transfer_is_lost_on_the_socket() -> anyhow::Result<()> {
    let mut rig = Rig::new().await;
    let proxy = rig.proxy().await?;
    let mut bus = on_the_bus(&proxy).await?;
    let mut client = rig.client().await;
    watch_transfers(&mut client).await?;
    // There is no obexd here. The socket only asks whether the connection was given the
    // identity, so that of an operation does as well.
    let started = connect(&mut client, "device-opaque").await?;
    let id = request_id(&started);
    let sent = outgoing(id, "device-opaque", "star.txt", 7);
    let ended = ObexEvent {
        event: "failed".into(),
        status: "error".into(),
        ..sent.clone()
    };
    rig.publish(ended).await;
    let why = ErrorCode::ObexTransferFailed.error("the other side went away");
    rig.publish(failed(sent, why)).await;
    for reason in [Value::Null, "the other side went away".into()] {
        let event = tokio::time::timeout(Duration::from_secs(5), bus.next()).await?;
        assert_eq!(event.unwrap()["data"]["error"]["message"], reason);
    }
    let event = next(&mut client).await?;
    assert_eq!(event["event"]["event"], "failed", "{event}");
    assert!(event["event"]["data"]["error"].is_null());
    tokio::time::sleep(Duration::from_millis(200)).await;
    let reply = call(&mut client, "bluetooth.requests.snapshot", json!({})).await?;
    assert_eq!(reply["ok"], true, "the reason came before the reply");
    rig.stop().await;
    Ok(())
}

/// Right would be: whoever may accept a file may also stop it while it comes. The daemon
/// lets only a caller without a name do that, and both the socket and D-Bus give a name.
#[tokio::test]
async fn bug_nobody_can_cancel_a_file_that_is_coming_in() -> anyhow::Result<()> {
    let mut rig = Rig::new().await;
    let objects = rig.connection.object_server();
    let daemon = objects.interface::<_, BluetoothDaemon>(bt_api::OBJECT_PATH);
    let obex = Arc::clone(&daemon.await?.get().await.obex);
    obex.incoming.pretend_active("obex-incoming-1").await;
    let mut client = rig.client().await;
    let proxy = rig.proxy().await?;
    for reply in [
        cancel(&mut client, "obex-incoming-1").await?,
        bus_rpc(&proxy, "Cancel", &("obex-incoming-1",)).await?,
    ] {
        assert_eq!(reply["error"]["code"], "request-not-found");
    }
    rig.stop().await;
    Ok(())
}
