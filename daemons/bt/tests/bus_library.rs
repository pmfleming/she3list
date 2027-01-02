//! The library by which BlueR talks to the bus. `vendor/README.md` says what is changed in it.
use std::{sync::Arc, time::Duration};

use dbus::{
    channel::Channel,
    nonblock::{Proxy, SyncConnection},
};
use tokio::task::yield_now;

#[allow(dead_code)]
#[path = "../src/test_bus.rs"]
mod test_bus;

/// More than goes to the bus at once.
const MOST: usize = 64;

/// What is sent while the task that writes is about to run is sent, and nobody is told
/// otherwise.
#[tokio::test]
async fn a_message_that_waits_to_be_written_was_not_refused() {
    let bus = test_bus::Bus::new();
    let mut channel = Channel::open_private(&bus.address).unwrap();
    channel.register().unwrap();
    let (writes, connection) = dbus_tokio::connection::from_channel(channel).unwrap();
    let connection: Arc<SyncConnection> = connection;

    let long = "x".repeat(64 * 1024);
    let asked: Vec<_> = (0..MOST)
        .map(|_| {
            let limit = Duration::from_secs(20);
            let bus = Proxy::new("org.freedesktop.DBus", "/", limit, Arc::clone(&connection));
            bus.method_call::<(bool,), _, _, _>(
                "org.freedesktop.DBus",
                "NameHasOwner",
                (long.clone(),),
            )
        })
        .collect();
    let writes = tokio::spawn(writes);
    yield_now().await;
    for asked in asked {
        assert_eq!(asked.await.unwrap(), (false,));
    }
    writes.abort();
}
