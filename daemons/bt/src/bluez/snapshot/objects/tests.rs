use std::collections::HashMap;

use bluer::{Address, Uuid};
use zbus::{ObjectPath, fdo::ManagedObjects, wire::Variant};

use super::{decode, device_connection};
use crate::{
    bluez::snapshot::{ResolvedPresentation, assembly},
    management::DevicePolicy,
};

type Properties = Vec<(&'static str, Variant<'static>)>;

const HCI0: &str = "/org/bluez/hci0";
const HEADPHONES: &str = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_01";
const FAST_PAIR: &str = "0000fe2c-0000-1000-8000-00805f9b34fb";

/// Encodes objects as a real `GetManagedObjects` reply body and decodes it the
/// way `fetch` does, so nested variants keep their wire shape.
fn managed(objects: Vec<(&str, Vec<(&str, Properties)>)>) -> ManagedObjects {
    let body = objects
        .into_iter()
        .map(|(path, interfaces)| {
            let interfaces = interfaces
                .into_iter()
                .map(|(name, properties)| (name, properties.into_iter().collect::<HashMap<_, _>>()))
                .collect::<HashMap<_, _>>();
            (ObjectPath::try_from(path).unwrap(), interfaces)
        })
        .collect::<HashMap<_, _>>();
    zbus::Message::method_call("/", "GetManagedObjects")
        .build(&body)
        .unwrap()
        .body()
        .deserialize::<ManagedObjects>()
        .unwrap()
}

fn adapter(address: &'static str, discovering: bool) -> Properties {
    vec![
        ("Address", address.into()),
        ("AddressType", "public".into()),
        ("Name", "laptop".into()),
        ("Alias", "Laptop".into()),
        ("Class", Variant::from(0x6c010c_u32)),
        ("Powered", true.into()),
        ("Discoverable", false.into()),
        ("DiscoverableTimeout", Variant::from(180_u32)),
        ("Pairable", true.into()),
        ("PairableTimeout", Variant::from(0_u32)),
        ("Discovering", discovering.into()),
        ("Modalias", "usb:v1D6Bp0246d0548".into()),
        ("UUIDs", vec!["0000110e-0000-1000-8000-00805f9b34fb"].into()),
    ]
}

fn device(alias: &'static str, connected: bool) -> Properties {
    let service_data = HashMap::from([
        (FAST_PAIR, Variant::from(vec![0x2c_u8, 0x1a, 0x7f])),
        // Not a byte array: dropped like bluer's cast did.
        ("0000180f-0000-1000-8000-00805f9b34fb", Variant::from(7_u32)),
    ]);
    vec![
        ("Address", "AA:BB:CC:DD:EE:01".into()),
        ("AddressType", "public".into()),
        ("Name", "WH-1000XM5".into()),
        ("Alias", alias.into()),
        ("Icon", "audio-headset".into()),
        ("Paired", true.into()),
        ("Bonded", true.into()),
        ("Trusted", true.into()),
        ("Blocked", false.into()),
        ("LegacyPairing", false.into()),
        ("Connected", connected.into()),
        ("ServicesResolved", connected.into()),
        ("WakeAllowed", false.into()),
        ("Modalias", "bluetooth:v054Cp0DF0d0123".into()),
        ("RSSI", Variant::from(-58_i16)),
        (
            "UUIDs",
            vec![
                "0000110B-0000-1000-8000-00805F9B34FB",
                FAST_PAIR,
                "0000110b-0000-1000-8000-00805f9b34fb",
                "00001108-0000-1000-8000-00805f9b34fb",
            ]
            .into(),
        ),
        ("ServiceData", service_data.into()),
        ("Adapter", ObjectPath::try_from(HCI0).unwrap().into()),
    ]
}

fn headphones() -> Address {
    "AA:BB:CC:DD:EE:01".parse().unwrap()
}

type Object<'a> = (&'a str, Vec<(&'static str, Properties)>);

fn adapter_at(path: &'static str, address: &'static str) -> Object<'static> {
    (path, vec![("org.bluez.Adapter1", adapter(address, false))])
}

fn hci0() -> Object<'static> {
    adapter_at(HCI0, "00:1A:7D:DA:71:13")
}

fn device_at(path: &str, properties: Properties) -> Object<'_> {
    (path, vec![("org.bluez.Device1", properties)])
}

fn battery(percentage: u8) -> (&'static str, Properties) {
    (
        "org.bluez.Battery1",
        vec![("Percentage", percentage.into())],
    )
}

/// `properties` with `name` dropped, or replaced by `value`.
fn replaced(
    mut properties: Properties,
    name: &'static str,
    value: Option<Variant<'static>>,
) -> Properties {
    properties.retain(|(candidate, _)| *candidate != name);
    properties.extend(value.map(|value| (name, value)));
    properties
}

#[test]
fn managed_objects_decode_to_the_values_per_property_getters_returned() {
    let objects = managed(vec![
        ("/org/bluez", vec![("org.bluez.AgentManager1", vec![])]),
        (
            HCI0,
            vec![("org.bluez.Adapter1", adapter("00:1a:7d:da:71:13", true))],
        ),
        (
            HEADPHONES,
            vec![
                ("org.bluez.Device1", device("Headphones", true)),
                battery(80),
                ("org.bluez.MediaControl1", vec![("Connected", true.into())]),
            ],
        ),
        // Child objects of a device are not devices.
        (
            "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_01/fd0",
            vec![("org.bluez.MediaTransport1", vec![])],
        ),
    ]);
    let decoded = decode(&objects).unwrap();
    assert_eq!(decoded.len(), 1);
    let adapter = &decoded[0].adapter;
    assert_eq!(adapter.name, "hci0");
    // bluer parsed and re-rendered the address, so the published form is uppercase.
    assert_eq!(adapter.address, "00:1A:7D:DA:71:13");
    assert_eq!(adapter.alias, "Laptop");
    assert_eq!(adapter.address_type, "public");
    assert!(adapter.powered && adapter.discovering && adapter.pairable && !adapter.discoverable);
    assert_eq!(
        (adapter.discoverable_timeout, adapter.pairable_timeout),
        (180, 0)
    );
    assert_eq!(adapter.modalias.as_deref(), Some("usb:v1D6Bp0246d0548"));

    let [device] = decoded[0].devices.as_slice() else {
        panic!("expected exactly one device");
    };
    assert_eq!(device.address, headphones());
    let state = &device.state;
    assert!(state.paired && state.connected && state.trusted && !state.blocked);
    assert_eq!(state.wake_allowed, Some(false));
    let metadata = &device.metadata;
    assert_eq!(metadata.alias, "Headphones");
    assert_eq!(metadata.remote_name.as_deref(), Some("WH-1000XM5"));
    assert_eq!(metadata.address_type, "public");
    assert_eq!(metadata.icon.as_deref(), Some("audio-headset"));
    assert!(metadata.services_resolved && !metadata.legacy_pairing);
    assert_eq!(
        metadata.modalias.as_deref(),
        Some("bluetooth:v054Cp0DF0d0123")
    );
    // Parsed as UUIDs (normalized, deduplicated), then sorted as strings.
    assert_eq!(
        metadata.uuids,
        [
            "00001108-0000-1000-8000-00805f9b34fb",
            "0000110b-0000-1000-8000-00805f9b34fb",
            FAST_PAIR,
        ]
    );
    assert_eq!(device.bonded, Some(true));
    assert_eq!(device.battery_percentage, Some(80));
    let fast_pair = Uuid::parse_str(FAST_PAIR).unwrap();
    assert_eq!(
        device.service_data,
        Some(HashMap::from([(fast_pair, vec![0x2c, 0x1a, 0x7f])]))
    );
}

#[test]
fn optional_properties_stay_unknown_when_bluez_omits_them() {
    let mut properties = device("Mouse", false);
    properties.retain(|(name, _)| {
        !matches!(
            *name,
            "Name" | "Icon" | "WakeAllowed" | "Modalias" | "UUIDs" | "Bonded" | "ServiceData"
        )
    });
    let adapter = replaced(adapter("00:1A:7D:DA:71:13", false), "Modalias", None);
    let objects = managed(vec![
        (HCI0, vec![("org.bluez.Adapter1", adapter)]),
        device_at(HEADPHONES, properties),
    ]);
    let decoded = decode(&objects).unwrap();
    assert_eq!(decoded[0].adapter.modalias, None);
    let device = &decoded[0].devices[0];
    assert_eq!(device.state.wake_allowed, None);
    assert_eq!(device.metadata.remote_name, None);
    assert_eq!(device.metadata.icon, None);
    assert_eq!(device.metadata.modalias, None);
    assert!(device.metadata.uuids.is_empty());
    assert_eq!(device.bonded, None);
    assert_eq!(device.battery_percentage, None);
    assert_eq!(device.service_data, None);
}

#[test]
fn malformed_devices_are_skipped_but_a_malformed_adapter_fails_the_view() {
    let broken: [(_, _, _, Option<Variant<'static>>); 5] = [
        ("dev_AA_BB_CC_DD_EE_02", "Missing paired", "Paired", None),
        (
            "dev_AA_BB_CC_DD_EE_03",
            "Mistyped",
            "Connected",
            Some("yes".into()),
        ),
        (
            "dev_AA_BB_CC_DD_EE_04",
            "Bad UUID",
            "UUIDs",
            Some(vec!["x"].into()),
        ),
        (
            "dev_AA_BB_CC_DD_EE_07",
            "Bad modalias",
            "Modalias",
            Some("x".into()),
        ),
        // The Bonded compatibility read never failed a device; it stays unknown.
        (
            "dev_AA_BB_CC_DD_EE_05",
            "Odd bonded",
            "Bonded",
            Some("yes".into()),
        ),
    ];
    let paths = broken.each_ref().map(|(dev, ..)| format!("{HCI0}/{dev}"));
    let mut objects = vec![
        hci0(),
        device_at(HEADPHONES, device("Headphones", true)),
        // A device whose adapter is not exported is not listed, as before.
        device_at(
            "/org/bluez/hci1/dev_AA_BB_CC_DD_EE_06",
            device("Orphan", false),
        ),
    ];
    for (path, (_, alias, name, value)) in paths.iter().zip(broken) {
        objects.push(device_at(path, replaced(device(alias, false), name, value)));
    }
    let devices = decode(&managed(objects)).unwrap()[0]
        .devices
        .iter()
        .map(|device| (device.metadata.alias.clone(), device.bonded))
        .collect::<Vec<_>>();
    assert_eq!(
        devices,
        [
            ("Headphones".into(), Some(true)),
            ("Odd bonded".into(), None)
        ]
    );

    for (name, replacement, expected) in [
        ("Powered", None, "missing property Powered"),
        (
            "AddressType",
            Some("bogus".into()),
            "unknown address type bogus",
        ),
    ] {
        let properties = replaced(adapter("00:1A:7D:DA:71:13", false), name, replacement);
        let objects = managed(vec![(HCI0, vec![("org.bluez.Adapter1", properties)])]);
        let error = decode(&objects).err().expect("malformed adapter");
        assert!(format!("{error:#}").contains(expected), "{error:#}");
    }
}

#[test]
fn adapters_and_devices_follow_object_path_order() {
    let objects = managed(vec![
        device_at(
            "/org/bluez/hci1/dev_AA_BB_CC_DD_EE_09",
            device("Second adapter", false),
        ),
        adapter_at("/org/bluez/hci1", "00:1A:7D:DA:71:14"),
        device_at("/org/bluez/hci0/dev_AA_BB_CC_DD_EE_03", device("C", false)),
        hci0(),
        device_at("/org/bluez/hci0/dev_AA_BB_CC_DD_EE_02", device("B", false)),
    ]);
    let listed = decode(&objects)
        .unwrap()
        .iter()
        .map(|entry| {
            let addresses = entry
                .devices
                .iter()
                .map(|device| device.address.to_string());
            (entry.adapter.name.clone(), addresses.collect::<Vec<_>>())
        })
        .collect::<Vec<_>>();
    assert_eq!(
        listed,
        [
            (
                "hci0".to_string(),
                vec!["AA:BB:CC:DD:EE:02".to_string(), "AA:BB:CC:DD:EE:03".into()]
            ),
            ("hci1".into(), vec!["AA:BB:CC:DD:EE:09".into()]),
        ]
    );
}

#[test]
fn device_connection_distinguishes_removed_devices_from_lost_interfaces() {
    let listing = |connected: Option<bool>| {
        let device =
            connected.map(|connected| device_at(HEADPHONES, device("Headphones", connected)));
        managed([hci0()].into_iter().chain(device).collect())
    };
    let connected = listing(Some(true));
    assert_eq!(
        device_connection(&connected, "hci0", headphones()),
        Some(true)
    );
    assert_eq!(device_connection(&connected, "hci1", headphones()), None);
    // Battery1 dropped at disconnect: the device remains, now disconnected.
    assert_eq!(
        device_connection(&listing(Some(false)), "hci0", headphones()),
        Some(false)
    );
    assert_eq!(
        device_connection(&listing(None), "hci0", headphones()),
        None
    );
}

#[test]
fn decoded_device_assembles_into_the_published_device() {
    let objects = managed(vec![
        hci0(),
        (
            HEADPHONES,
            vec![
                ("org.bluez.Device1", device("Headphones", true)),
                battery(80),
            ],
        ),
    ]);
    let mut decoded = decode(&objects).unwrap();
    let device = decoded[0].devices.remove(0);
    let published = assembly::build(
        assembly::Context {
            key: "device-key".into(),
            adapter_key: "adapter-key".into(),
            address: device.address.to_string(),
            policy: DevicePolicy {
                reconnect_on_resume: false,
                trust_after_pair: false,
                power_on_connect: false,
                wait_for_services: false,
                fast_pair_controls_enabled: false,
                audio_route_on_connect: String::new(),
                preferred_audio_profile_key: None,
            },
        },
        assembly::Reading {
            state: device.state,
            metadata: device.metadata,
            bonded: device.bonded,
            features: None,
            vendor_noise_control: None,
            last_disconnect: None,
        },
        ResolvedPresentation {
            icon: Some("audio-headset".into()),
            device_type: "headphones".into(),
            model_id: None,
            components: Vec::new(),
            battery: Vec::new(),
            battery_live: false,
            battery_last_known: false,
        },
        assembly::Signal::resolve(None, None, false),
    );
    let identity = &published.identity;
    assert_eq!(identity.name, "Headphones");
    assert_eq!(identity.alias, "Headphones");
    assert_eq!(identity.remote_name.as_deref(), Some("WH-1000XM5"));
    assert_eq!(identity.address, "AA:BB:CC:DD:EE:01");
    assert_eq!(identity.address_type, "public");
    assert_eq!(
        identity.modalias.as_deref(),
        Some("bluetooth:v054Cp0DF0d0123")
    );
    let state = &published.state;
    assert!(state.paired && state.connected && state.trusted && !state.blocked);
    assert_eq!(state.bonded, Some(true));
    assert_eq!(state.wake_allowed, Some(false));
    assert!(published.services.services_resolved);
    let labels = published
        .services
        .services
        .iter()
        .map(|service| service.label.as_str())
        .collect::<Vec<_>>();
    assert_eq!(labels, ["Headset", "Audio Sink", "Fast Pair Service"]);
    assert!(published.capabilities.can_disconnect && published.capabilities.can_wake);
    assert!(published.presentation.present);
}
