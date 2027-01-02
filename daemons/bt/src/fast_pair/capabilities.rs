//! Pure presentation of trusted provisioning evidence and runtime capabilities.
use super::RuntimeReport;
use crate::keyring::Kept;
use bt_api::model::{FastPairFeatures, Keyring, Provisioning};

pub(super) fn describe(
    runtime: RuntimeReport,
    kept: Option<&Kept>,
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
        provisioning: provisioning(kept, keyring, trusted_model_name.is_some(), recent),
        trusted_model_name: trusted_model_name.map(str::to_owned),
        multipoint: runtime.multipoint,
        noise_control: runtime.noise_control,
        last_switch: runtime.last_switch,
        audio_switch_seeker_supported: false,
    }
}

fn provisioning(
    kept: Option<&Kept>,
    keyring: Keyring,
    trusted_model: bool,
    recent_pairing: bool,
) -> Provisioning {
    match kept {
        Some(Kept::Key(_)) => return Provisioning::Done,
        Some(Kept::Several) => return Provisioning::SeveralKeys,
        Some(Kept::Locked) => return Provisioning::KeyLocked,
        None => {}
    }
    match (keyring, trusted_model, recent_pairing) {
        (Keyring::Away, ..) => Provisioning::KeyringAway,
        (Keyring::Locked, ..) => Provisioning::KeyringLocked,
        (Keyring::Open, false, _) => Provisioning::NoMetadata,
        (Keyring::Open, true, false) => Provisioning::NotJustPaired,
        (Keyring::Open, true, true) => Provisioning::Possible,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use shelllist_daemon_core::socket::Secret;

    use super::*;

    #[test]
    fn a_key_can_be_given_only_if_nothing_is_in_the_way() {
        let has = || Some(Kept::Key(Arc::new(Secret::new([4; 16]))));
        for (kept, keyring, trusted, recent, expected) in [
            (has(), Keyring::Open, false, false, Provisioning::Done),
            (has(), Keyring::Open, true, true, Provisioning::Done),
            (
                Some(Kept::Several),
                Keyring::Open,
                true,
                true,
                Provisioning::SeveralKeys,
            ),
            (
                Some(Kept::Locked),
                Keyring::Open,
                true,
                true,
                Provisioning::KeyLocked,
            ),
            (None, Keyring::Away, true, true, Provisioning::KeyringAway),
            (None, Keyring::Away, false, false, Provisioning::KeyringAway),
            (
                None,
                Keyring::Locked,
                true,
                true,
                Provisioning::KeyringLocked,
            ),
            (
                None,
                Keyring::Locked,
                false,
                true,
                Provisioning::KeyringLocked,
            ),
            (None, Keyring::Open, false, true, Provisioning::NoMetadata),
            (None, Keyring::Open, false, false, Provisioning::NoMetadata),
            (
                None,
                Keyring::Open,
                true,
                false,
                Provisioning::NotJustPaired,
            ),
            (None, Keyring::Open, true, true, Provisioning::Possible),
        ] {
            let runtime = RuntimeReport {
                model_id: Some([0xaa, 0xbb, 0xcc]),
                ..RuntimeReport::default()
            };
            let name = trusted.then_some("Trusted buds");
            let features = describe(runtime, kept.as_ref(), keyring, name, recent);
            assert_eq!(features.model_id.as_deref(), Some("aabbcc"));
            assert_eq!(features.trusted_model_name.as_deref(), name);
            assert!(!features.authenticated_controls);
            assert_eq!(
                features.provisioning, expected,
                "{keyring:?}, trusted={trusted}, recent={recent}"
            );
        }
    }
}
