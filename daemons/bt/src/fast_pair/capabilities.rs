//! Pure presentation of trusted provisioning evidence and runtime capabilities.
use super::RuntimeReport;
use bt_api::model::{FastPairFeatures, Keyring, Provisioning};

pub(super) fn describe(
    runtime: RuntimeReport,
    has_key: bool,
    keyring: Keyring,
    trusted_model_name: Option<&str>,
    recent: bool,
) -> FastPairFeatures {
    FastPairFeatures {
        model_id: runtime.model_id.map(hex::encode),
        advertised_capabilities: None,
        ble_address: runtime.ble_address.map(|address| address.to_string()),
        // The caller revalidates connection, nonce, credentials and operator policy.
        controls_available: false,
        authenticated_controls: false,
        provisioning: provisioning(has_key, keyring, trusted_model_name.is_some(), recent),
        trusted_model_name: trusted_model_name.map(str::to_owned),
        multipoint: runtime.multipoint,
        noise_control: runtime.noise_control,
        last_switch: runtime.last_switch,
        audio_switch_seeker_supported: false,
    }
}

fn provisioning(
    has_key: bool,
    keyring: Keyring,
    trusted_model: bool,
    recent_pairing: bool,
) -> Provisioning {
    match (keyring, trusted_model, recent_pairing) {
        _ if has_key => Provisioning::Done,
        (Keyring::Away, ..) => Provisioning::KeyringAway,
        (Keyring::Locked, ..) => Provisioning::KeyringLocked,
        (Keyring::Open, false, _) => Provisioning::NoMetadata,
        (Keyring::Open, true, false) => Provisioning::NotJustPaired,
        (Keyring::Open, true, true) => Provisioning::Possible,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_can_be_given_only_if_nothing_is_in_the_way() {
        for (key, keyring, trusted, recent, expected) in [
            (true, Keyring::Open, false, false, Provisioning::Done),
            (true, Keyring::Open, true, true, Provisioning::Done),
            (false, Keyring::Away, true, true, Provisioning::KeyringAway),
            (
                false,
                Keyring::Away,
                false,
                false,
                Provisioning::KeyringAway,
            ),
            (
                false,
                Keyring::Locked,
                true,
                true,
                Provisioning::KeyringLocked,
            ),
            (
                false,
                Keyring::Locked,
                false,
                true,
                Provisioning::KeyringLocked,
            ),
            (false, Keyring::Open, false, true, Provisioning::NoMetadata),
            (false, Keyring::Open, false, false, Provisioning::NoMetadata),
            (
                false,
                Keyring::Open,
                true,
                false,
                Provisioning::NotJustPaired,
            ),
            (false, Keyring::Open, true, true, Provisioning::Possible),
        ] {
            let runtime = RuntimeReport {
                model_id: Some([0xaa, 0xbb, 0xcc]),
                ..RuntimeReport::default()
            };
            let name = trusted.then_some("Trusted buds");
            let features = describe(runtime, key, keyring, name, recent);
            assert_eq!(features.model_id.as_deref(), Some("aabbcc"));
            assert_eq!(features.trusted_model_name.as_deref(), name);
            assert!(!features.authenticated_controls);
            assert_eq!(
                features.provisioning, expected,
                "key={key}, {keyring:?}, trusted={trusted}, recent={recent}"
            );
        }
    }
}
