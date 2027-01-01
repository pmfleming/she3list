use super::{
    Cell, Completion, DeviceIdentity, ProfileChange, ProfileDevice, parse_profile,
    profile_parameter,
};
use bt_api::audio::ProfileMode;
use pipewire::{
    main_loop::MainLoopRc,
    spa::{
        param::ParamType,
        pod::{Object, Pod, Property, Value, serialize::PodSerializer},
        sys,
        utils::Id,
    },
};
use std::io::Cursor;

fn parse_value(value: Value) -> Option<super::AudioProfile> {
    let (bytes, _) = PodSerializer::serialize(Cursor::new(Vec::new()), &value).unwrap();
    parse_profile(Pod::from_bytes(bytes.get_ref()).unwrap())
}

#[test]
fn profile_pods_expose_typed_metadata_and_reject_invalid_shapes() {
    for (name, mode, description, codec) in [
        (
            "a2dp-sink",
            ProfileMode::HighFidelity,
            "High Fidelity (codec AAC)",
            None,
        ),
        (
            "a2dp-sink-aac",
            ProfileMode::HighFidelity,
            "Hoge kwaliteit",
            Some("aac"),
        ),
        (
            "bap-sink-lc3",
            ProfileMode::LeAudio,
            "LE Audio",
            Some("lc3"),
        ),
        ("bap-duplex", ProfileMode::LeAudio, "LE Audio duplex", None),
        ("asha-sink", ProfileMode::HearingAid, "Hearing aid", None),
        (
            "headset-head-unit-msbc",
            ProfileMode::Headset,
            "Headset",
            Some("msbc"),
        ),
        ("headset-head-unit", ProfileMode::Headset, "Headset", None),
        ("handsfree-head-unit", ProfileMode::Headset, "codec ", None),
        ("off", ProfileMode::Off, "codec )", None),
        ("", ProfileMode::Other, "", None),
        ("a2dp", ProfileMode::Other, "Bare prefix", None),
        ("off-extra", ProfileMode::Other, "Not off", None),
        (
            "A2DP-sink",
            ProfileMode::Other,
            "Case-sensitive identifier",
            None,
        ),
    ] {
        let availability = if name == "off" {
            sys::SPA_PARAM_AVAILABILITY_no
        } else {
            sys::SPA_PARAM_AVAILABILITY_yes
        };
        let profile = parse_value(Value::Object(Object {
            type_: sys::SPA_TYPE_OBJECT_ParamProfile,
            id: sys::SPA_PARAM_EnumProfile,
            properties: vec![
                Property::new(sys::SPA_PARAM_PROFILE_index, Value::Int(7)),
                Property::new(sys::SPA_PARAM_PROFILE_name, Value::String(name.into())),
                Property::new(
                    sys::SPA_PARAM_PROFILE_description,
                    Value::String(description.into()),
                ),
                Property::new(sys::SPA_PARAM_PROFILE_priority, Value::Int(100)),
                Property::new(
                    sys::SPA_PARAM_PROFILE_available,
                    Value::Id(Id(availability)),
                ),
                Property::new(u32::MAX, Value::Int(42)),
            ],
        }))
        .unwrap();
        assert_eq!(profile.index, 7);
        assert_eq!(profile.mode, mode);
        assert_eq!(profile.codec.as_deref(), codec);
        assert_eq!(profile.priority, 100);
        assert_eq!(profile.available, name != "off");
    }
    for (object_type, properties) in [
        (
            sys::SPA_TYPE_OBJECT_Props,
            vec![Property::new(sys::SPA_PARAM_PROFILE_index, Value::Int(3))],
        ),
        (sys::SPA_TYPE_OBJECT_ParamProfile, vec![]),
        (
            sys::SPA_TYPE_OBJECT_ParamProfile,
            vec![Property::new(sys::SPA_PARAM_PROFILE_index, Value::Int(-1))],
        ),
        (
            sys::SPA_TYPE_OBJECT_ParamProfile,
            vec![Property::new(
                sys::SPA_PARAM_PROFILE_index,
                Value::String("invalid".into()),
            )],
        ),
    ] {
        assert!(
            parse_value(Value::Object(Object {
                type_: object_type,
                id: sys::SPA_PARAM_Profile,
                properties,
            }))
            .is_none()
        );
    }
    assert!(parse_value(Value::Int(3)).is_none());
}

/// A device whose profile is in the process of the session manager.
#[derive(Default)]
struct MadeUp {
    refuses: bool,
    writes: Cell<u32>,
    asked: Cell<bool>,
}

impl ProfileDevice for MadeUp {
    fn write(&self, _: &[u8]) -> anyhow::Result<()> {
        self.writes.set(self.writes.get() + 1);
        anyhow::ensure!(!self.refuses, "write unavailable");
        Ok(())
    }
    fn ask(&self) {
        self.asked.set(true);
    }
}

impl MadeUp {
    /// It says the new profile, but only if it was asked.
    fn answers(&self, change: &ProfileChange) {
        if self.asked.take() {
            change.observe(ParamType::Profile, Pod::from_bytes(&change.bytes));
        }
    }
}

#[test]
fn profile_callbacks_require_a_write_and_fail_closed_without_replaying() -> anyhow::Result<()> {
    use std::time::Duration;

    crate::audio::initialize();
    let main_loop = MainLoopRc::new(None)?;
    let valid = pipewire::properties::properties! {
        "api.bluez5.address" => "aa:bb:cc:dd:ee:ff",
        "api.bluez5.path" => "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF",
    };
    let wrong = pipewire::properties::properties! {
        "api.bluez5.address" => "aa:bb:cc:dd:ee:ff",
        "api.bluez5.path" => "/org/bluez/hci1/dev_AA_BB_CC_DD_EE_FF",
    };
    let new_change = || ProfileChange {
        target: DeviceIdentity::from(&crate::audio::tests::audio_device()),
        index: 2,
        bytes: profile_parameter(2).unwrap(),
        completion: Completion::new(&main_loop),
        written: Cell::new(false),
    };
    let change = new_change();
    let matching = Pod::from_bytes(&change.bytes).unwrap();
    let deadline = Duration::from_millis(1);
    change.observe(ParamType::Profile, Some(matching));
    assert!(
        !change.completion.wait(deadline)?,
        "pre-write observation is not confirmation"
    );
    let device = MadeUp::default();
    change.info(None, &device);
    assert_eq!(device.writes.get(), 0);
    change.info(Some(valid.dict()), &device);
    change.info(Some(valid.dict()), &device);
    assert_eq!(device.writes.get(), 1);
    change.observe(ParamType::EnumProfile, Some(matching));
    change.observe(ParamType::Profile, None);
    let other = profile_parameter(3)?;
    change.observe(ParamType::Profile, Pod::from_bytes(&other));
    assert!(!change.completion.wait(deadline)?);
    change.observe(ParamType::Profile, Some(matching));
    assert!(change.completion.wait(deadline)?);
    change.info(Some(wrong.dict()), &device);
    change.info(Some(valid.dict()), &device);
    change.observe(ParamType::Profile, Some(matching));
    assert!(
        change.completion.failed(),
        "late identity failure overrides success"
    );
    assert_eq!(device.writes.get(), 1);

    for (properties, refuses, pre_failed, expected_writes) in [
        (valid.dict(), true, false, 1),
        (wrong.dict(), false, false, 0),
        (valid.dict(), false, true, 0),
    ] {
        let failed = new_change();
        let device = MadeUp {
            refuses,
            ..MadeUp::default()
        };
        if pre_failed {
            failed
                .completion
                .fail("core disconnected or target removed");
        }
        failed.info(Some(properties), &device);
        failed.info(Some(valid.dict()), &device);
        failed.observe(ParamType::Profile, Some(matching));
        assert_eq!(device.writes.get(), expected_writes);
        assert!(!device.asked.get());
        assert!(!failed.written.get());
        assert!(failed.completion.failed());
    }
    assert!(profile_parameter(u32::MAX).is_err());
    Ok(())
}

/// A device that takes the new profile says so without its properties, for they are as
/// before. That says nothing of which device it is, only that it is time to ask.
#[test]
fn a_profile_that_was_set_is_answered_as_a_success() -> anyhow::Result<()> {
    crate::audio::initialize();
    let main_loop = MainLoopRc::new(None)?;
    let change = ProfileChange {
        target: DeviceIdentity::from(&crate::audio::tests::audio_device()),
        index: 2,
        bytes: profile_parameter(2)?,
        completion: Completion::new(&main_loop),
        written: Cell::new(false),
    };
    let whole = pipewire::properties::properties! {
        "api.bluez5.address" => "aa:bb:cc:dd:ee:ff",
        "api.bluez5.path" => "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF",
    };
    let unchanged = pipewire::properties::PropertiesBox::new();
    // Nothing is written to a device that has not said which one it is.
    let device = MadeUp::default();
    change.info(Some(unchanged.dict()), &device);
    assert!(!device.asked.get());
    change.info(Some(whole.dict()), &device);
    assert!(change.written.get());
    // What it says so soon may still be the old one.
    device.asked.set(false);

    change.info(Some(unchanged.dict()), &device);
    device.answers(&change);
    assert_eq!(device.writes.get(), 1);
    let deadline = std::time::Duration::from_secs(1);
    assert!(change.completion.wait(deadline)?);
    Ok(())
}
