use super::{
    applied, chosen, default_set, device_snapshot, profile_set, select_default, select_profile,
};
use crate::{
    audio::{self, AudioDevice, AudioEndpoint, AudioProfile},
    identity::DeviceIdentityRegistry,
    pairing::PairingBroker,
};
use bt_api::{
    audio::{
        DefaultRouteOutcome, DefaultSet, EndpointKind, EndpointState, ProfileMode, ProfileSet,
    },
    refusals::NoSound,
};
use shelllist_daemon_core::socket::Refused;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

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

/// What was set stays set, also if it cannot be remembered or read again, and what was not set
/// is not remembered. Each of the three is said by itself.
#[tokio::test]
async fn what_was_set_what_is_remembered_and_what_is_read_are_told_apart() {
    for set in [true, false] {
        for remember in [None, Some(true), Some(false)] {
            for read in [true, false] {
                let persisted = Arc::new(AtomicBool::new(false));
                let saves = remember.map(|works| {
                    let persisted = Arc::clone(&persisted);
                    move || {
                        persisted.store(true, Ordering::SeqCst);
                        anyhow::ensure!(works, "disk full");
                        Ok(())
                    }
                });
                let sets = move || {
                    anyhow::ensure!(set, "the card has gone");
                    Ok(())
                };
                let done = applied(sets, saves, ()).await;
                let seen = if read {
                    Ok(vec![])
                } else {
                    Err(anyhow::anyhow!("PipeWire has gone"))
                };
                let answer = done.map(|done| profile_set(done, seen));
                assert_eq!(persisted.load(Ordering::SeqCst), set && remember.is_some());
                if set {
                    let expected = ProfileSet {
                        remembered: remember,
                        devices: read.then(Vec::new),
                    };
                    assert_eq!(answer.unwrap(), expected);
                } else {
                    let refused = answer.unwrap_err();
                    assert!(matches!(refused, Refused::<NoSound>::Failed { .. }));
                }
            }
        }
    }
}

/// The wish is stored, and the session plays elsewhere: that is no failure and no success.
#[tokio::test]
async fn a_default_without_an_effect_says_so() {
    let route = DefaultRouteOutcome {
        configured: true,
        effective: false,
    };
    let none = None::<fn() -> anyhow::Result<()>>;
    let done = applied(move || Ok(route), none, ()).await.unwrap();
    for seen in [Ok(vec![]), Err(anyhow::anyhow!("PipeWire has gone"))] {
        let devices = seen.as_ref().ok().cloned();
        assert_eq!(default_set(done, seen), DefaultSet { route, devices });
    }
}

/// What the device does not have, and what it has and cannot do now, is not there to choose.
#[test]
fn what_cannot_be_chosen_is_not_available() {
    let identities = DeviceIdentityRegistry::in_memory();
    let key = identities.device_key("hci0", device().address.parse().unwrap());
    let pairing = PairingBroker::new(identities);
    let profile = audio::profile_key(&key, "a2dp-sink");
    let asked = |device_key: &str, devices: Vec<AudioDevice>| {
        let chosen = chosen(&pairing, devices, device_key, &profile, select_profile);
        chosen.map(drop)
    };
    assert_eq!(asked(&key, vec![device()]), Ok(()));
    let not_available = Err(Refused::Said(NoSound::NotAvailable));
    let mut busy = device();
    busy.profiles[0].available = false;
    assert_eq!(asked(&key, vec![busy]), not_available);
    assert_eq!(asked("device-nobody", vec![device()]), not_available);
    assert_eq!(asked(&key, vec![]), not_available);
    let chosen = chosen(&pairing, vec![device()], &key, "nothing", select_default);
    assert_eq!(chosen.map(drop), not_available);
}
