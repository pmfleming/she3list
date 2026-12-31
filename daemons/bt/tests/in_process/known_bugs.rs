//! Bugs that are known and left, because to mend them changes what callers see. Each
//! test shows one as it is, and says what would be right. Whoever mends it turns it round.
//! Those that need no obexd are in `src/daemon/tests/socket/known_bugs.rs`.
use std::collections::HashMap;

use bt_api::{methods::SendFile, stream};
use serde_json::{Value, json};
use tokio::time::timeout;

use crate::{
    obexd,
    world::{Daemon, SOON, alone, ask, line, tell},
};

/// A transfer fails: obexd says so first, without a reason, and the daemon then says why.
/// Right would be one event with the reason. After the first event that ends a request the
/// socket drops the rest, so that its callers never learn the reason.
#[test]
fn bug_the_reason_of_a_failed_transfer_is_lost_on_the_socket() {
    alone(
        "known_bugs::bug_the_reason_of_a_failed_transfer_is_lost_on_the_socket",
        async |world| {
            let mut daemon = Daemon::start(&world).await;
            let mut bus = world.events_on_the_bus(stream::OBEX).await;
            let file = daemon.a_file(&world);
            let caller = &mut daemon.caller;
            let subscribe = json!({"op": "subscribe", "id": "sub", "streams": [stream::OBEX]});
            tell(caller, &subscribe).await;
            assert_eq!(line(caller).await["ok"], true);

            // One transfer for the socket, and one for the bus.
            ask::<SendFile>(caller, &file).await.unwrap();
            let sent = world.ask_on_the_bus::<SendFile>(&file).await.unwrap();
            assert!(sent.unwrap().contains(r#""ok":true"#));
            for transfer in [1, 2] {
                obexd::advance(&world.obexd, transfer, "error", 3).await;
            }

            // Both transfers fail side by side: only each one's own events have an order.
            let mut reasons = HashMap::<String, Vec<Value>>::new();
            while reasons.values().map(Vec::len).sum::<usize>() < 4 {
                let event = timeout(SOON, bus.recv()).await.unwrap().unwrap();
                if event["event"] == "failed" {
                    let id = event["data"]["request_id"].as_str().unwrap().to_owned();
                    let reason = event["data"]["error"]["message"].clone();
                    reasons.entry(id).or_default().push(reason);
                }
            }
            let expected = [Value::Null, "OBEX transfer failed".into()];
            assert_eq!(reasons.len(), 2);
            assert!(reasons.values().all(|it| *it == expected), "{reasons:?}");
            let failed = loop {
                let event = timeout(SOON, line(caller)).await.unwrap();
                if event["event"]["event"] == "failed" {
                    break event;
                }
            };
            assert!(failed["event"]["data"]["error"].is_null(), "{failed}");
            // The bus has both, so the reason is there, and would come before the reply.
            tell(
                caller,
                &json!({"op": "call", "id": "last",
                "method": "bluetooth.requests.snapshot", "params": {}}),
            )
            .await;
            let reply = line(caller).await;
            assert_eq!(reply["kind"], "response", "{reply}");
            daemon.stop(&world).await;
        },
    );
}
