use super::{apply_then_remember, device_snapshot, select_default, select_profile};
use crate::{
    audio::{self, AudioDevice, AudioEndpoint, AudioProfile},
    identity::DeviceIdentityRegistry,
    pairing::PairingBroker,
};
use bt_api::audio::{EndpointKind, EndpointState, ProfileMode};

fn device() -> AudioDevice {
    AudioDevice {
        pipewire_id: 10,
        serial: Some(100),
        address: "AA:BB:CC:DD:EE:FF".into(),
        adapter: "hci0".into(),
        name: "Headphones".into(),
        active_profile: Some(2),
        profiles: vec![AudioProfile {
            index: 2,
            name: "a2dp-sink".into(),
            description: "High Fidelity".into(),
            available: true,
            priority: 100,
            mode: ProfileMode::HighFidelity,
            codec: Some("AAC".into()),
        }],
        endpoints: vec![AudioEndpoint {
            pipewire_id: 20,
            serial: Some(200),
            name: "private-pipewire-node".into(),
            kind: EndpointKind::Sink,
            state: EndpointState::Running,
            is_default: true,
            codec: Some("aac".into()),
            priority: 100,
            internal: false,
        }],
        internal_endpoints: vec![],
    }
}

#[test]
fn snapshots_expose_only_resolvable_opaque_devices_and_endpoint_readiness() {
    let identities = DeviceIdentityRegistry::in_memory();
    let input = device();
    let key = identities.device_key(&input.adapter, input.address.parse().unwrap());
    let pairing = PairingBroker::new(identities);
    let seen = device_snapshot(&pairing, input).unwrap();
    assert_eq!(seen.device_key, key);
    let profile = audio::profile_key(&key, "a2dp-sink");
    assert_eq!(seen.active_profile_key.as_deref(), Some(&*profile));
    assert_eq!(seen.profiles[0].key, profile);
    assert_eq!(seen.profiles[0].codec.as_deref(), Some("AAC"));
    let sink = &seen.endpoints[0];
    assert!(sink.is_default && sink.state.is_ready());
    assert_eq!(sink.kind, EndpointKind::Sink);
    assert_eq!(sink.codec.as_deref(), Some("aac"));
    let shown = format!("{seen:?}");
    for private in ["AA:BB:CC:DD:EE:FF", "private-pipewire-node", "Headphones"] {
        assert!(!shown.contains(private), "{private}");
    }

    let mut other_adapter = device();
    other_adapter.adapter = "hci1".into();
    let other = device_snapshot(&pairing, other_adapter).unwrap();
    assert_ne!(other.device_key, seen.device_key);
    assert_ne!(other.endpoints[0].key, sink.key);

    assert!(select_profile(&key, &profile, device()).is_some());
    assert!(select_profile("other-device", &profile, device()).is_none());
    assert!(select_default(&key, &sink.key, device()).is_some());
    assert!(select_default("other-device", &sink.key, device()).is_none());
    assert!(select_default(&key, &profile, device()).is_none());
    // An input at the same place is another endpoint.
    let mut source = device();
    source.endpoints[0].kind = EndpointKind::Source;
    assert!(select_default(&key, &sink.key, source).is_none());

    let mut input = device();
    input.address = "not-an-address".into();
    assert!(device_snapshot(&pairing, input).is_none());
    let mut input = device();
    input.adapter.clear();
    assert!(device_snapshot(&pairing, input).is_none());
    let mut input = device();
    input.active_profile = Some(999);
    let input = device_snapshot(&pairing, input).unwrap();
    assert_eq!(input.active_profile_key, None);
}

/// What was set stays set, also if it cannot be remembered, and what was not set is not
/// remembered.
#[test]
fn applied_profiles_report_effect_and_persistence_independently() {
    for (apply_ok, persist) in [
        (false, Some(true)),
        (true, Some(false)),
        (true, Some(true)),
        (true, None),
    ] {
        let mut persisted = false;
        let remember = persist.map(|persist_ok| {
            let persisted = &mut persisted;
            move || {
                *persisted = true;
                anyhow::ensure!(persist_ok, "disk full");
                Ok(())
            }
        });
        let result = apply_then_remember(
            || {
                anyhow::ensure!(apply_ok, "unavailable");
                Ok(())
            },
            remember,
        );
        assert_eq!(persisted, apply_ok && persist.is_some());
        let expected = apply_ok.then_some(((), persist));
        assert_eq!(result.ok(), expected);
    }
}
