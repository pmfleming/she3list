use crate::error::{DomainError, ErrorOperation, FieldName, Rule};
use shelllist_daemon_core::socket::Secret;

use crate::model::{
    NM_AP_SEC_KEY_MGMT_PSK, NM_AP_SEC_KEY_MGMT_SAE, SecurityClass, WepKeyType, security_class,
};

/// What a caller gave to connect with. It is never printed, and only the settings that go to
/// NetworkManager have a copy.
#[derive(Default)]
pub(crate) struct Credentials {
    /// Of the network, or of its login.
    pub(crate) password: Option<Secret<String>>,
    pub(crate) private_key_password: Option<Secret<String>>,
    pub(crate) pin: Option<Secret<String>>,
    pub(crate) wep_key_type: Option<WepKeyType>,
}

impl Credentials {
    pub(crate) fn password(&self) -> Option<&str> {
        revealed(&self.password)
    }

    pub(crate) fn private_key_password(&self) -> Option<&str> {
        revealed(&self.private_key_password)
    }

    pub(crate) fn pin(&self) -> Option<&str> {
        revealed(&self.pin)
    }

    pub(crate) fn wep_key_type(&self) -> WepKeyType {
        self.wep_key_type.unwrap_or(WepKeyType::Key)
    }
}

fn revealed(secret: &Option<Secret<String>>) -> Option<&str> {
    secret
        .as_ref()
        .map(|secret| secret.reveal_secret().as_str())
}

/// Native profile credentials use byte lengths; QR intake has a separate
/// compatibility contract and deliberately does not use this validator.
pub(crate) enum WifiPasswordFormat {
    WpaPsk,
    Wep(WepKeyType),
}

impl WifiPasswordFormat {
    pub(crate) fn validate(
        self,
        value: &str,
        operation: ErrorOperation,
        field: FieldName,
    ) -> anyhow::Result<()> {
        let (rule, message) = match self {
            Self::WpaPsk
                if (8..=63).contains(&value.len())
                    || (value.len() == 64 && value.bytes().all(|ch| ch.is_ascii_hexdigit())) =>
            {
                return Ok(());
            }
            Self::WpaPsk => (
                if value.len() == 64 {
                    Rule::Form
                } else {
                    Rule::Length { least: 8, most: 64 }
                },
                "WPA-PSK password must be 8-63 characters, or 64 hexadecimal characters",
            ),
            Self::Wep(WepKeyType::Key)
                if (matches!(value.len(), 5 | 13) && value.is_ascii())
                    || (matches!(value.len(), 10 | 26)
                        && value.bytes().all(|ch| ch.is_ascii_hexdigit())) =>
            {
                return Ok(());
            }
            Self::Wep(WepKeyType::Key) => (
                Rule::Form,
                "WEP key must be 5 or 13 ASCII characters, or 10 or 26 hexadecimal characters",
            ),
            Self::Wep(WepKeyType::Phrase) if (8..=64).contains(&value.len()) => return Ok(()),
            Self::Wep(WepKeyType::Phrase) => (
                Rule::Length { least: 8, most: 64 },
                "WEP passphrase must be 8-64 characters",
            ),
        };
        Err(DomainError::validation(operation, field, rule, message).into())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WifiAuthentication {
    Open,
    Owe,
    Personal,
    Wep,
    Enterprise,
    Unsupported,
}

pub(crate) fn classify(flags: u32, wpa_flags: u32, rsn_flags: u32) -> WifiAuthentication {
    match security_class(flags, wpa_flags, rsn_flags) {
        SecurityClass::Open => WifiAuthentication::Open,
        SecurityClass::EnhancedOpen => WifiAuthentication::Owe,
        SecurityClass::Personal => WifiAuthentication::Personal,
        SecurityClass::Legacy => WifiAuthentication::Wep,
        SecurityClass::Enterprise => WifiAuthentication::Enterprise,
        SecurityClass::Unknown => WifiAuthentication::Unsupported,
    }
}

/// Returns `sae` only for SAE-only APs; PSK/SAE transition networks remain `wpa-psk`.
pub(crate) fn personal_key_management(wpa_flags: u32, rsn_flags: u32) -> &'static str {
    let flags = wpa_flags | rsn_flags;
    if flags & NM_AP_SEC_KEY_MGMT_SAE != 0 && flags & NM_AP_SEC_KEY_MGMT_PSK == 0 {
        "sae"
    } else {
        "wpa-psk"
    }
}
