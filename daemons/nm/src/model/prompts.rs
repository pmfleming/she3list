//! Producer-owned hidden-network and credential-recovery descriptors. Labels,
//! focus and unsaved field transactions remain consumer presentation concerns.
use super::{
    ConnectFailureReason, HiddenPrompt, NetworkConnectPrompt, PromptKind, Security, WepKeyType,
};
use nm_api::model::prompts::{Field, SecurityChoice};

pub(crate) fn hidden() -> HiddenPrompt {
    let fields = [
        ("ssid", true, false, ""),
        ("security", true, false, "wpa-psk"),
        ("password", false, true, ""),
        ("enterprise.eap", false, false, "peap"),
        ("enterprise.identity", false, false, ""),
        ("enterprise.anonymous_identity", false, false, ""),
        ("enterprise.phase2_auth", false, false, "mschapv2"),
        ("enterprise.ca_cert", false, false, ""),
    ]
    .into_iter()
    .map(|(key, required, password, value)| Field {
        key: key.into(),
        required,
        password,
        value: value.into(),
    })
    .collect();
    let security_modes = [
        ("open", Security::Open, "open", None),
        ("owe", Security::Owe, "owe", None),
        ("wpa-psk", Security::Wpa2Or3, "wpa-psk", None),
        ("sae", Security::Wpa2Or3, "sae", None),
        ("wep-key", Security::Wep, "wep", Some(WepKeyType::Key)),
        ("wep-phrase", Security::Wep, "wep", Some(WepKeyType::Phrase)),
        ("wpa-eap", Security::Enterprise, "wpa-eap", None),
    ]
    .into_iter()
    .map(|(id, security, key_mgmt, wep_key_type)| SecurityChoice {
        id: id.into(),
        security,
        key_mgmt: key_mgmt.into(),
        wep_key_type,
        enterprise: id == "wpa-eap",
        required_fields: match id {
            "open" | "owe" => vec![],
            "wpa-eap" => vec!["enterprise.identity".into(), "enterprise.eap".into()],
            _ => vec!["password".into()],
        },
    })
    .collect();
    HiddenPrompt {
        fields,
        security_modes,
    }
}

pub(crate) fn recovery(reason: ConnectFailureReason) -> Option<NetworkConnectPrompt> {
    let message = match reason {
        ConnectFailureReason::WrongPassword => "Wrong password. Enter a new Wi-Fi password.",
        ConnectFailureReason::PasswordUnavailable | ConnectFailureReason::SecretRequired => {
            "NetworkManager could not obtain credentials. Connect again or explicitly update the saved credentials."
        }
        _ => return None,
    };
    Some(NetworkConnectPrompt {
        kind: PromptKind::Password,
        required_fields: vec!["password".into()],
        optional_fields: vec![],
        message: Some(message.into()),
        enterprise_defaults: None,
    })
}
