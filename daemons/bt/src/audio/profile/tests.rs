use super::parse_profile;
use pipewire::spa::{
    pod::{Object, Pod, Property, Value, serialize::PodSerializer},
    sys,
    utils::Id,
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
            "high-fidelity",
            "High Fidelity (codec AAC)",
            None,
        ),
        (
            "a2dp-sink-aac",
            "high-fidelity",
            "Hoge kwaliteit",
            Some("aac"),
        ),
        ("bap-sink-lc3", "le-audio", "LE Audio", Some("lc3")),
        ("bap-duplex", "le-audio", "LE Audio duplex", None),
        ("asha-sink", "hearing-aid", "Hearing aid", None),
        ("headset-head-unit-msbc", "headset", "Headset", Some("msbc")),
        ("headset-head-unit", "headset", "Headset", None),
        ("handsfree-head-unit", "headset", "codec ", None),
        ("off", "off", "codec )", None),
        ("", "other", "", None),
        ("a2dp", "other", "Bare prefix", None),
        ("off-extra", "other", "Not off", None),
        ("A2DP-sink", "other", "Case-sensitive identifier", None),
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

#[test]
fn profile_callbacks_require_a_write_and_fail_closed_without_replaying() -> anyhow::Result<()> {
    use super::{Cell, Completion, DeviceIdentity, ProfileChange, profile_parameter};
    use pipewire::{
        main_loop::MainLoopRc,
        spa::{param::ParamType, pod::Pod},
    };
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
    let writes = Cell::new(0);
    let write = || {
        writes.set(writes.get() + 1);
        Ok(())
    };
    change.info(None, write);
    assert_eq!(writes.get(), 0);
    change.info(Some(valid.dict()), write);
    change.info(Some(valid.dict()), write);
    assert_eq!(writes.get(), 1);
    change.observe(ParamType::EnumProfile, Some(matching));
    change.observe(ParamType::Profile, None);
    let other = profile_parameter(3)?;
    change.observe(ParamType::Profile, Pod::from_bytes(&other));
    assert!(!change.completion.wait(deadline)?);
    change.observe(ParamType::Profile, Some(matching));
    assert!(change.completion.wait(deadline)?);
    change.info(Some(wrong.dict()), write);
    change.info(Some(valid.dict()), write);
    change.observe(ParamType::Profile, Some(matching));
    assert!(
        change.completion.failed(),
        "late identity failure overrides success"
    );
    assert_eq!(writes.get(), 1);

    for (properties, write_ok, pre_failed, expected_writes) in [
        (valid.dict(), false, false, 1),
        (wrong.dict(), true, false, 0),
        (valid.dict(), true, true, 0),
    ] {
        let failed = new_change();
        let attempts = Cell::new(0);
        if pre_failed {
            failed
                .completion
                .fail("core disconnected or target removed");
        }
        failed.info(Some(properties), || {
            attempts.set(attempts.get() + 1);
            anyhow::ensure!(write_ok, "write unavailable");
            Ok(())
        });
        failed.info(Some(valid.dict()), || {
            attempts.set(attempts.get() + 1);
            Ok(())
        });
        failed.observe(ParamType::Profile, Some(matching));
        assert_eq!(attempts.get(), expected_writes);
        assert!(!failed.written.get());
        assert!(failed.completion.failed());
    }
    assert!(profile_parameter(u32::MAX).is_err());
    Ok(())
}

/// Known and left, because to mend it changes what callers see; whoever mends it turns this
/// round. A device that takes the new profile tells so without its properties, for they are
/// as before. That is taken for another device: `bluetooth.audio.setProfile` has done its
/// work, answers `audio-operation-failed`, and does not remember the choice.
/// Right would be to look only at properties that came.
#[test]
fn bug_a_profile_that_was_set_is_answered_as_a_failure() -> anyhow::Result<()> {
    use super::{Cell, Completion, DeviceIdentity, ProfileChange, profile_parameter};
    use pipewire::{main_loop::MainLoopRc, spa::param::ParamType};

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
    change.info(Some(whole.dict()), || Ok(()));
    assert!(change.written.get());

    let unchanged = pipewire::properties::PropertiesBox::new();
    change.info(Some(unchanged.dict()), || unreachable!());
    change.observe(ParamType::Profile, Pod::from_bytes(&change.bytes));
    let error = change.completion.wait(std::time::Duration::from_secs(1));
    assert_eq!(
        error.unwrap_err().to_string(),
        "PipeWire Bluetooth device changed identity"
    );
    Ok(())
}
