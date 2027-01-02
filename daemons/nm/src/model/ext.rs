//! What the daemon does with the types of its messages. The types are in `nm-api`, which
//! describes and does not calculate.
use anyhow::Result;
use shelllist_daemon_core::socket::Secret;

use super::*;

/// The names of a connect in its events.
pub(crate) trait ConnectTargetIdentityExt: Sized {
    fn from_target(target: &WifiConnectTarget, network_key: Option<&str>) -> Self;
}

impl ConnectTargetIdentityExt for ConnectTargetIdentity {
    fn from_target(target: &WifiConnectTarget, network_key: Option<&str>) -> Self {
        Self {
            network_key: network_key.map(ToString::to_string),
            ssid: target.ssid.to_string(),
            ssid_bytes: target.ssid_bytes().to_vec(),
            ssid_hex: ssid_hex(target.ssid_bytes()),
            device_iface: target
                .ifname
                .as_ref()
                .map(|value| value.as_str().to_string()),
            device_path: target
                .device_path
                .as_ref()
                .map(|value| value.as_str().to_string()),
            access_point_path: target
                .ap_path
                .as_ref()
                .map(|value| value.as_str().to_string()),
            bssid: target
                .bssid
                .as_ref()
                .map(|value| value.as_str().to_string()),
        }
    }
}

/// Networks that were just read.
pub(crate) trait NetworkSnapshotMetadataExt: Sized {
    fn live(source: NetworkSnapshotSource) -> Self;
}

impl NetworkSnapshotMetadataExt for NetworkSnapshotMetadata {
    fn live(source: NetworkSnapshotSource) -> Self {
        Self {
            source,
            updated_at_ms: crate::cache::now_ms(),
            age_ms: 0,
            stale: false,
            scanning: false,
            refresh_requested: false,
        }
    }
}

/// The two ways a connect can end.
pub(crate) trait ConnectResultExt: Sized {
    fn connected(
        ssid: impl Into<String>,
        message: impl Into<String>,
        path: ConnectEnginePath,
        connectivity: Option<ConnectivityStatus>,
    ) -> Self;
    fn failed(
        ssid: impl Into<String>,
        reason: ConnectFailureReason,
        message: impl Into<String>,
    ) -> Self;
}

impl ConnectResultExt for ConnectResult {
    fn connected(
        ssid: impl Into<String>,
        message: impl Into<String>,
        path: ConnectEnginePath,
        connectivity: Option<ConnectivityStatus>,
    ) -> Self {
        let suggest_open_portal = connectivity
            .as_ref()
            .is_some_and(|status| status.captive_portal);
        Self {
            status: ConnectStatus::Connected,
            recovery_prompt: None,
            reason: None,
            path: Some(path),
            ssid: ssid.into(),
            message: message.into(),
            connectivity,
            active_connection: None,
            suggest_open_portal,
            attempts: Vec::new(),
            fallback_used: false,
        }
    }

    fn failed(
        ssid: impl Into<String>,
        reason: ConnectFailureReason,
        message: impl Into<String>,
    ) -> Self {
        Self {
            status: ConnectStatus::Error,
            recovery_prompt: prompts::recovery(reason),
            reason: Some(reason),
            path: None,
            ssid: ssid.into(),
            message: message.into(),
            connectivity: None,
            active_connection: None,
            suggest_open_portal: false,
            attempts: Vec::new(),
            fallback_used: false,
        }
    }
}

/// Wi-Fi without a connection.
pub(crate) trait WifiStatusExt: Sized {
    fn inactive(
        enabled: bool,
        radios: RadioStatus,
        device_iface: Option<String>,
        connectivity: Option<ConnectivityStatus>,
    ) -> Self;
}

impl WifiStatusExt for WifiStatus {
    fn inactive(
        enabled: bool,
        radios: RadioStatus,
        device_iface: Option<String>,
        connectivity: Option<ConnectivityStatus>,
    ) -> Self {
        Self {
            hidden_prompt: prompts::hidden(),
            enabled,
            radios,
            active: false,
            device_iface,
            device_path: None,
            active_connection_path: None,
            access_point: None,
            network: None,
            profile: None,
            connectivity,
            ip4: None,
            ip6: None,
            wireless: None,
            metered: None,
            active_since_ms: None,
            link: None,
        }
    }
}

/// NetworkManager's number, in words.
pub(crate) trait MeteredStatusExt: Sized {
    fn from_nm_code(code: u32) -> Self;
}

impl MeteredStatusExt for MeteredStatus {
    fn from_nm_code(code: u32) -> Self {
        let (state, metered, guessed) = match code {
            1 => ("yes", Some(true), false),
            2 => ("no", Some(false), false),
            3 => ("guess-yes", Some(true), true),
            4 => ("guess-no", Some(false), true),
            _ => ("unknown", None, false),
        };
        Self {
            code,
            state: state.to_string(),
            metered,
            guessed,
        }
    }
}

/// NetworkManager's number of it.
pub(crate) trait WepKeyTypeExt: Sized {
    fn nm_value(self) -> u32;
}

impl WepKeyTypeExt for WepKeyType {
    fn nm_value(self) -> u32 {
        match self {
            Self::Key => 1,
            Self::Phrase => 2,
        }
    }
}

/// What a phone scans to join.
pub(crate) trait WifiSharePayloadExt: Sized {
    fn shareable(
        profile: &SavedWifiConnection,
        auth_type: &str,
        password: Option<&str>,
        hidden: bool,
    ) -> Self;
}

impl WifiSharePayloadExt for WifiSharePayload {
    fn shareable(
        profile: &SavedWifiConnection,
        auth_type: &str,
        password: Option<&str>,
        hidden: bool,
    ) -> Self {
        let payload = wifi_qr_payload(auth_type, &profile.ssid, password, hidden);
        let svg = crate::qr::render_share(&payload).ok();
        Self {
            status: ShareStatus::Ok,
            shareable: svg.is_some(),
            reason: svg
                .is_none()
                .then(|| "QR image could not be generated".into()),
            path: profile.path.clone(),
            id: profile.id.clone(),
            ssid: profile.ssid.clone(),
            auth_type: Some(auth_type.to_string()),
            qr_payload: svg.as_ref().map(|_| Secret::new(payload)),
            password: svg
                .as_ref()
                .and(password.map(|it| Secret::new(it.to_owned()))),
            qr_svg: svg.map(Secret::new),
            version: None,
        }
    }
}

/// A band as NetworkManager and as the scan write it.
pub(crate) trait WifiBandExt: Sized {
    fn nm_value(self) -> Option<&'static str>;
    fn from_nm_value(value: &str) -> Self;
    fn from_frequency_label(value: &str) -> Option<Self>;
}

impl WifiBandExt for WifiBand {
    fn nm_value(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Ghz2_4 => Some("bg"),
            Self::Ghz5 => Some("a"),
            Self::Ghz6 => Some("6GHz"),
        }
    }

    fn from_nm_value(value: &str) -> Self {
        match value {
            "bg" => Self::Ghz2_4,
            "a" => Self::Ghz5,
            "6GHz" => Self::Ghz6,
            _ => Self::Auto,
        }
    }

    fn from_frequency_label(value: &str) -> Option<Self> {
        match value {
            "2.4 GHz" => Some(Self::Ghz2_4),
            "5 GHz" => Some(Self::Ghz5),
            "6 GHz" => Some(Self::Ghz6),
            _ => None,
        }
    }
}

/// NetworkManager's number, in words.
pub(crate) trait SecretFlagsExt: Sized {
    fn from_code(code: u32) -> Self;
}

impl SecretFlagsExt for SecretFlags {
    fn from_code(code: u32) -> Self {
        Self {
            code,
            agent_owned: code & 0x1 != 0,
            not_saved: code & 0x2 != 0,
            not_required: code & 0x4 != 0,
        }
    }
}

/// What the target says and whether it makes sense.
pub(crate) trait WifiConnectTargetExt: Sized {
    fn ssid_bytes(&self) -> &[u8];
    fn has_specific_ap(&self) -> bool;
    fn validate(&self, operation: ErrorOperation) -> Result<()>;
}

impl WifiConnectTargetExt for WifiConnectTarget {
    fn ssid_bytes(&self) -> &[u8] {
        self.ssid.as_bytes()
    }

    fn has_specific_ap(&self) -> bool {
        self.ap_path.is_some() || self.bssid.is_some()
    }

    fn validate(&self, operation: ErrorOperation) -> Result<()> {
        if self.hidden && self.bssid.is_none() && Bssid::fits(self.ssid.as_str()) {
            return Err(DomainError::validation(
                operation,
                field_name!("target.ssid"),
                Rule::Form,
                format!(
                    "hidden Wi-Fi target must be an SSID, but '{}' looks like a BSSID",
                    self.ssid
                ),
            )
            .into());
        }
        Ok(())
    }
}

/// What the kind of security needs.
pub(crate) trait HotspotSecurityExt: Sized {
    fn key_management(self) -> &'static str;
    /// Wi-Fi QR authentication token for this security type.
    fn qr_auth_type(self) -> &'static str;
    fn minimum_passphrase_len(self) -> usize;
}

impl HotspotSecurityExt for HotspotSecurity {
    fn key_management(self) -> &'static str {
        match self {
            Self::WpaPsk => "wpa-psk",
            Self::Sae => "sae",
        }
    }

    fn qr_auth_type(self) -> &'static str {
        match self {
            Self::WpaPsk => "WPA",
            Self::Sae => "SAE",
        }
    }

    fn minimum_passphrase_len(self) -> usize {
        match self {
            Self::WpaPsk | Self::Sae => 8,
        }
    }
}

/// NetworkManager's number, in words.
pub(crate) trait ConnectivityStatusExt: Sized {
    fn from_nm_code(code: u32) -> Self;
    /// Attaches the portal context a frontend needs to act on this verdict.
    fn with_portal_context(
        self,
        check_uri: Option<String>,
        check_enabled: bool,
        check_available: bool,
        primary_connection: Option<PrimaryConnectionIdentity>,
    ) -> Self;
}

impl ConnectivityStatusExt for ConnectivityStatus {
    fn from_nm_code(code: u32) -> Self {
        let state = match code {
            1 => ConnectivityState::None,
            2 => ConnectivityState::Portal,
            3 => ConnectivityState::Limited,
            4 => ConnectivityState::Full,
            _ => ConnectivityState::Unknown,
        };
        Self {
            code,
            state,
            captive_portal: code == 2,
            full: code == 4,
            check_uri: None,
            check_enabled: false,
            check_available: false,
            primary_connection: None,
        }
    }

    fn with_portal_context(
        mut self,
        check_uri: Option<String>,
        check_enabled: bool,
        check_available: bool,
        primary_connection: Option<PrimaryConnectionIdentity>,
    ) -> Self {
        self.check_uri = check_uri.filter(|uri| !uri.is_empty());
        self.check_enabled = check_enabled;
        self.check_available = check_available;
        self.primary_connection = primary_connection.map(Box::new);
        self
    }
}

#[cfg(test)]
#[test]
fn the_words_for_connectivity_are_the_frozen_ones() {
    crate::test_support::same_codes("codes ConnectivityState", |code| {
        ConnectivityStatus::from_nm_code(code).state.to_string()
    });
}
