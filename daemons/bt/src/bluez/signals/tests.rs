use std::{collections::HashMap, time::Duration};

use futures::{StreamExt, stream::BoxStream};
use zbus::{Connection, ObjectPath, Variant};

use super::{Change, DEVICE_INTERFACE, Event, bluez, listen, properties};
use crate::test_bus::Bus;
use bt_api::model::DisconnectReason;

const DEVICE: &str = "/org/bluez/hci1/dev_AA_BB_CC_DD_EE_FF";
const MANAGER: &str = "org.freedesktop.DBus.ObjectManager";

async fn disconnects(from: &Connection, to: Option<&str>, path: &str, reason: &str, text: &str) {
    let body = (format!("org.bluez.Reason.{reason}"), text);
    let said = from.emit_signal(to, path, DEVICE_INTERFACE, "Disconnected", &body);
    said.await.unwrap();
}

async fn next(events: &mut BoxStream<'static, anyhow::Result<Event>>) -> Event {
    let next = tokio::time::timeout(Duration::from_secs(5), events.next());
    next.await.unwrap().unwrap().unwrap()
}

/// Somebody else says it to everybody, and to the daemon alone. The bus passes on the second.
#[tokio::test]
async fn only_bluez_is_heard() {
    let bus = Bus::new();
    let first = bus.builder().name("org.bluez").build().await.unwrap();
    let (forger, daemon) = (bus.connection().await, bus.connection().await);
    let to = daemon.unique_name().unwrap().to_string();
    let owner = bluez(&daemon).await.unwrap();
    let mut events = listen(&daemon, &owner).await.unwrap();
    let object = ObjectPath::try_from(DEVICE).unwrap();
    for to in [None, Some(to.as_str())] {
        disconnects(&forger, to, DEVICE, "Local", "forged").await;
        let removed = (&object, vec![DEVICE_INTERFACE]);
        let said = forger.emit_signal(to, "/", MANAGER, "InterfacesRemoved", &removed);
        said.await.unwrap();
    }
    // What is of BlueZ and makes no sense is passed over.
    disconnects(&first, None, "/org/bluez/hci1", "Local", "no device").await;
    let wrong = first.emit_signal(
        None::<&str>,
        DEVICE,
        DEVICE_INTERFACE,
        "Disconnected",
        &(42_u32,),
    );
    wrong.await.unwrap();
    let long = "é".repeat(300);
    for (text, expected) in [
        ("\n\u{202e}link timeout\u{2066}", "link timeout"),
        (&long, &long[..512]),
    ] {
        disconnects(&first, None, DEVICE, "Timeout", text).await;
        let Event::Disconnected((adapter, address, report)) = next(&mut events).await else {
            panic!("something else came first");
        };
        assert_eq!(adapter, "hci1");
        assert_eq!(address.to_string(), "AA:BB:CC:DD:EE:FF");
        assert_eq!(report.reason, DisconnectReason::Timeout);
        assert_eq!(report.message, expected);
    }

    // The next one is another one, and the first one is not BlueZ any more.
    drop(events);
    first.release_name("org.bluez").await.unwrap();
    let second = bus.builder().name("org.bluez").build().await.unwrap();
    let owner = bluez(&daemon).await.unwrap();
    let mut events = listen(&daemon, &owner).await.unwrap();
    disconnects(&first, Some(&to), DEVICE, "Local", "not any more").await;
    disconnects(&second, None, DEVICE, "Suspend", "now").await;
    let Event::Disconnected((_, _, report)) = next(&mut events).await else {
        panic!("something else came first");
    };
    assert_eq!(report.reason, DisconnectReason::Suspend);
}

/// A device goes only with its own interface: its battery goes when it disconnects.
#[tokio::test]
async fn what_comes_and_goes_is_told_apart() {
    let bus = Bus::new();
    let bluez = bus.builder().name("org.bluez").build().await.unwrap();
    let daemon = bus.connection().await;
    let owner = super::bluez(&daemon).await.unwrap();
    let mut events = listen(&daemon, &owner).await.unwrap();
    let none = None::<&str>;
    for (path, interface) in [
        ("/org/bluez/hci1", "org.bluez.Adapter1"),
        (DEVICE, DEVICE_INTERFACE),
        (DEVICE, "org.bluez.Battery1"),
        // The daemon does not show these.
        (DEVICE, "org.bluez.MediaControl1"),
        (
            "/org/bluez/hci1/dev_AA_BB_CC_DD_EE_FF/sep1",
            "org.bluez.MediaEndpoint1",
        ),
    ] {
        let object = ObjectPath::try_from(path).unwrap();
        let added = HashMap::from([(interface, HashMap::<&str, Variant<'_>>::new())]);
        let added = (&object, added);
        let said = bluez.emit_signal(none, "/", MANAGER, "InterfacesAdded", &added);
        said.await.unwrap();
        let removed = (&object, vec![interface]);
        let said = bluez.emit_signal(none, "/", MANAGER, "InterfacesRemoved", &removed);
        said.await.unwrap();
    }
    disconnects(&bluez, None, DEVICE, "Local", "the end").await;
    let mut told = Vec::new();
    loop {
        told.push(match next(&mut events).await {
            Event::AdapterAdded => "an adapter comes".into(),
            Event::AdapterRemoved(name) => format!("{name} goes"),
            Event::DeviceAdded(name, _) => format!("a device of {name} comes"),
            Event::DeviceRemoved(name, _) => format!("a device of {name} goes"),
            Event::Other => "other".into(),
            Event::Disconnected(_) => break,
            Event::Device(..) => panic!("no property has changed"),
        });
    }
    let expected = [
        "an adapter comes",
        "hci1 goes",
        "a device of hci1 comes",
        "a device of hci1 goes",
        "other",
        "other",
    ];
    assert_eq!(told, expected);
}

#[test]
fn a_change_of_a_device_says_what_it_is_about() {
    let told = |interface, name, value: Variant<'_>| {
        let changed = HashMap::from([(name, value)]);
        let mut events = properties(DEVICE, interface, &changed);
        assert!(events.len() < 2);
        events.pop()
    };
    macro_rules! tells {
        ($name:literal, $value:expr, $change:pat) => {
            let told = told(DEVICE_INTERFACE, $name, $value.into());
            assert!(
                matches!(told, Some(Event::Device(_, _, $change))),
                "{told:?}"
            );
        };
    }
    tells!("RSSI", -60_i16, Change::Rssi(-60));
    tells!("TxPower", 4_i16, Change::Advertisement);
    tells!("ServiceData", "anything", Change::Advertisement);
    tells!("Paired", true, Change::Paired(true));
    tells!("Connected", false, Change::Connected(false));
    tells!("Alias", "Headphones", Change::Other);
    // BlueZ says something else than it should, and a snapshot will tell.
    tells!("Paired", "yes", Change::Other);
    assert!(matches!(
        told("org.bluez.Battery1", "Percentage", 50_u8.into()),
        Some(Event::Other)
    ));
    assert!(told("org.bluez.MediaControl1", "Connected", true.into()).is_none());
}
