//! What the daemon works out from what NetworkManager says: networks from access points,
//! how one can connect to them, and what to ask for. The types themselves are messages and
//! come from `nm-api`.
use std::time::Duration;

use anyhow::{Result, bail};
use zbus::OwnedObjectPath;

pub(crate) use nm_api::model::*;

use crate::error::{DomainError, ErrorOperation, Rule, field_name};

pub(crate) use crate::qr::wifi_qr_payload;

mod ext;
pub(crate) mod prompts;
pub(crate) mod reason;
mod selection;
pub(crate) use ext::*;
pub(crate) use reason::{
    TypedReasonExt, active_connection_state_reason, device_state_reason, vpn_state_name,
    vpn_state_reason,
};
pub(crate) use selection::{ActiveConnectionSelector, ProfileSelector, SelectionKind, VpnSelector};

pub(crate) const NM_AP_FLAGS_PRIVACY: u32 = 0x1;
pub(crate) const NM_AP_SEC_PAIR_WEP40: u32 = 0x0000_0001;
pub(crate) const NM_AP_SEC_PAIR_WEP104: u32 = 0x0000_0002;
pub(crate) const NM_AP_SEC_PAIR_TKIP: u32 = 0x0000_0004;
pub(crate) const NM_AP_SEC_PAIR_CCMP: u32 = 0x0000_0008;
pub(crate) const NM_AP_SEC_GROUP_WEP40: u32 = 0x0000_0010;
pub(crate) const NM_AP_SEC_GROUP_WEP104: u32 = 0x0000_0020;
pub(crate) const NM_AP_SEC_GROUP_TKIP: u32 = 0x0000_0040;
pub(crate) const NM_AP_SEC_GROUP_CCMP: u32 = 0x0000_0080;
pub(crate) const NM_AP_SEC_KEY_MGMT_PSK: u32 = 0x0000_0100;
pub(crate) const NM_AP_SEC_KEY_MGMT_802_1X: u32 = 0x0000_0200;
pub(crate) const NM_AP_SEC_KEY_MGMT_SAE: u32 = 0x0000_0400;
pub(crate) const NM_AP_SEC_KEY_MGMT_OWE: u32 = 0x0000_0800;
pub(crate) const NM_AP_SEC_KEY_MGMT_OWE_TM: u32 = 0x0000_1000;
pub(crate) const NM_AP_SEC_KEY_MGMT_EAP_SUITE_B_192: u32 = 0x0000_2000;

#[derive(Debug, Clone)]
pub(crate) struct ScanRequestOptions {
    pub(crate) timeout: Duration,
    pub(crate) ifname: Option<InterfaceName>,
    pub(crate) ssid_bytes: Vec<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub(crate) struct WifiDevice {
    pub(crate) path: OwnedObjectPath,
    pub(crate) iface: String,
}

#[cfg(test)]
pub(crate) fn example_connect_target(hidden: bool) -> WifiConnectTarget {
    WifiConnectTarget {
        ssid: Ssid::from_display("Example".to_string()).expect("valid example SSID"),
        ap_path: None,
        bssid: None,
        ifname: None,
        device_path: None,
        connection_name: None,
        private: false,
        hidden,
        security: None,
        key_mgmt: None,
        enterprise: None,
        profile: Default::default(),
    }
}

#[cfg(test)]
pub(crate) fn example_access_point() -> AccessPoint {
    AccessPoint {
        ssid: "Example".to_string(),
        ssid_bytes: b"Example".to_vec(),
        security: Security::Wpa2Or3,
        strength: 80,
        frequency: 2412,
        channel: 1,
        band: "2.4 GHz".to_string(),
        mode: "Infra".to_string(),
        ssid_hex: "4578616d706c65".to_string(),
        wpa_flags_label: "(none)".to_string(),
        rsn_flags_label: "(none)".to_string(),
        bssid: "00:11:22:33:44:55".to_string(),
        path: "/ap/1".to_string(),
        device_path: "/device/1".to_string(),
        device_iface: "wlan0".to_string(),
        ..Default::default()
    }
}

pub(crate) const SSID_LENGTH: Rule = Rule::Length { least: 1, most: 32 };

pub(crate) fn validate_ssid_bytes(ssid_bytes: &[u8]) -> Result<()> {
    if ssid_bytes.is_empty() || ssid_bytes.len() > 32 {
        bail!(
            "Wi-Fi SSID must be 1-32 bytes; got {} bytes",
            ssid_bytes.len()
        );
    }
    Ok(())
}

pub(crate) fn network_entries_with_profile_matches(
    access_points: Vec<AccessPoint>,
    profile_matches_by_ap_path: &std::collections::BTreeMap<String, Vec<SavedWifiConnection>>,
) -> Vec<NetworkEntry> {
    grouped_access_points(access_points)
        .into_iter()
        .filter_map(|group| {
            let profiles = profiles_for_access_point_group(&group, profile_matches_by_ap_path);
            network_entry_with_profiles(group, profiles)
        })
        .collect()
}

fn grouped_access_points(access_points: Vec<AccessPoint>) -> Vec<Vec<AccessPoint>> {
    // SSID alone is not a network identity. Different adapters can see unrelated
    // networks with the same name, and an open evil twin must never inherit the
    // readiness/profile state of a secured AP. Keep only roaming-compatible APs
    // on the same device in one frontend entry.
    let mut groups =
        std::collections::BTreeMap::<(Vec<u8>, SecurityClass, String), Vec<AccessPoint>>::new();
    for access_point in access_points {
        let key = (
            access_point.ssid_bytes().into_owned(),
            security_class(
                access_point.flags,
                access_point.wpa_flags,
                access_point.rsn_flags,
            ),
            access_point.device_iface.clone(),
        );
        groups.entry(key).or_default().push(access_point);
    }
    groups.into_values().collect()
}

fn network_entry_with_profiles(
    access_points: Vec<AccessPoint>,
    profiles: Vec<SavedWifiConnection>,
) -> Option<NetworkEntry> {
    let access_point = preferred_access_point(&access_points)?;
    let primary_profile = profiles.first().cloned();
    let has_profile = primary_profile.is_some();
    let share = network_share_hint_for(&access_point, primary_profile.as_ref());
    let capabilities = network_capabilities(&access_point, has_profile, &share);
    let auth = auth_capability_for(&access_point, has_profile);
    Some(NetworkEntry {
        key: network_key_for(&access_point),
        security_class: security_class(
            access_point.flags,
            access_point.wpa_flags,
            access_point.rsn_flags,
        ),
        connect_prompt: connect_prompt_for(&access_point, &auth, has_profile),
        share,
        portal_hint: portal_hint_for(&access_point),
        access_point,
        access_points,
        primary_profile,
        capabilities,
        profiles,
        auth,
        last_connection: None,
    })
}

fn network_capabilities(
    access_point: &AccessPoint,
    has_profile: bool,
    share: &NetworkShareHint,
) -> NetworkCapabilities {
    NetworkCapabilities {
        readiness: connection_readiness(access_point, has_profile),
        has_profile,
        can_share_qr: share.shareable || share.requires_profile_secret_check,
    }
}

fn connection_readiness(access_point: &AccessPoint, has_profile: bool) -> ConnectionReadiness {
    if access_point.ssid_bytes().is_empty() {
        ConnectionReadiness::Unsupported {
            reason: Some("network has no usable SSID".to_string()),
        }
    } else {
        known_identity_readiness(access_point, has_profile)
    }
}

fn known_identity_readiness(access_point: &AccessPoint, has_profile: bool) -> ConnectionReadiness {
    use crate::auth::WifiAuthentication;

    if has_profile {
        return ConnectionReadiness::Ready;
    }
    match crate::auth::classify(
        access_point.flags,
        access_point.wpa_flags,
        access_point.rsn_flags,
    ) {
        WifiAuthentication::Open | WifiAuthentication::Owe => ConnectionReadiness::Ready,
        WifiAuthentication::Personal | WifiAuthentication::Wep => {
            ConnectionReadiness::NeedsPassword
        }
        WifiAuthentication::Enterprise => ConnectionReadiness::NeedsEnterpriseCredentials,
        WifiAuthentication::Unsupported => ConnectionReadiness::Unsupported {
            reason: Some(unsupported_auth_reason(access_point)),
        },
    }
}

fn access_point_is_passwordless(access_point: &AccessPoint) -> bool {
    ap_is_passwordless(
        access_point.flags,
        access_point.wpa_flags,
        access_point.rsn_flags,
    )
}

fn preferred_access_point(access_points: &[AccessPoint]) -> Option<AccessPoint> {
    access_points
        .iter()
        .max_by(|left, right| {
            left.active
                .cmp(&right.active)
                .then_with(|| left.strength.cmp(&right.strength))
        })
        .cloned()
}

fn profiles_for_access_point_group(
    access_points: &[AccessPoint],
    profile_matches_by_ap_path: &std::collections::BTreeMap<String, Vec<SavedWifiConnection>>,
) -> Vec<SavedWifiConnection> {
    let mut seen_paths = std::collections::BTreeSet::new();
    access_points
        .iter()
        .filter(|ap| ap.active)
        .chain(access_points.iter().filter(|ap| !ap.active))
        .filter_map(|access_point| profile_matches_by_ap_path.get(&access_point.path))
        .flatten()
        .filter(|profile| seen_paths.insert(profile.path.as_str()))
        .cloned()
        .collect()
}

pub(crate) fn display_ssid(ssid_bytes: &[u8]) -> String {
    String::from_utf8_lossy(ssid_bytes).into_owned()
}

pub(crate) fn ssid_hex(ssid_bytes: &[u8]) -> String {
    ssid_bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(crate) fn frequency_channel(frequency: u32) -> u32 {
    crate::generated::WIFI_CHANNELS
        .iter()
        .find_map(|(candidate, channel)| (*candidate == frequency).then_some(*channel))
        .unwrap_or(0)
}

/// True when a NetworkManager channel number belongs to the given band.
/// The generated channel table is the authority, so this stays correct as the
/// regulatory channel list changes.
pub(crate) fn channel_is_in_band(channel: u32, band: WifiBand) -> bool {
    let label = match band {
        WifiBand::Auto => return true,
        WifiBand::Ghz2_4 => "2.4 GHz",
        WifiBand::Ghz5 => "5 GHz",
        WifiBand::Ghz6 => "6 GHz",
    };
    crate::generated::WIFI_CHANNELS
        .iter()
        .any(|(frequency, candidate)| *candidate == channel && frequency_band(*frequency) == label)
}

pub(crate) fn frequency_band(frequency: u32) -> &'static str {
    use crate::generated::{
        WIFI_BAND_2_4_MAX_MHZ, WIFI_BAND_2_4_MIN_MHZ, WIFI_BAND_5_MAX_MHZ, WIFI_BAND_5_MIN_MHZ,
        WIFI_BAND_6_MAX_MHZ, WIFI_BAND_6_MIN_MHZ,
    };

    match frequency {
        WIFI_BAND_2_4_MIN_MHZ..=WIFI_BAND_2_4_MAX_MHZ => "2.4 GHz",
        WIFI_BAND_5_MIN_MHZ..=WIFI_BAND_5_MAX_MHZ => "5 GHz",
        WIFI_BAND_6_MIN_MHZ..=WIFI_BAND_6_MAX_MHZ => "6 GHz",
        _ => "",
    }
}

pub(crate) fn wifi_mode_label(mode: u32) -> &'static str {
    match mode {
        1 => "Ad-Hoc",
        2 => "Infra",
        4 => "Mesh",
        _ => "N/A",
    }
}

pub(crate) fn security_flags_label(flags: u32) -> String {
    let labels = [
        (NM_AP_SEC_PAIR_WEP40, "pair_wep40"),
        (NM_AP_SEC_PAIR_WEP104, "pair_wep104"),
        (NM_AP_SEC_PAIR_TKIP, "pair_tkip"),
        (NM_AP_SEC_PAIR_CCMP, "pair_ccmp"),
        (NM_AP_SEC_GROUP_WEP40, "group_wep40"),
        (NM_AP_SEC_GROUP_WEP104, "group_wep104"),
        (NM_AP_SEC_GROUP_TKIP, "group_tkip"),
        (NM_AP_SEC_GROUP_CCMP, "group_ccmp"),
        (NM_AP_SEC_KEY_MGMT_PSK, "psk"),
        (NM_AP_SEC_KEY_MGMT_802_1X, "802.1X"),
        (NM_AP_SEC_KEY_MGMT_SAE, "sae"),
        (NM_AP_SEC_KEY_MGMT_OWE, "owe"),
        (NM_AP_SEC_KEY_MGMT_OWE_TM, "owe-tm"),
        (NM_AP_SEC_KEY_MGMT_EAP_SUITE_B_192, "wpa-eap-suite-b-192"),
    ];
    let value = labels
        .into_iter()
        .filter_map(|(bit, label)| (flags & bit != 0).then_some(label))
        .collect::<Vec<_>>()
        .join(" ");
    if value.is_empty() {
        "(none)".to_string()
    } else {
        value
    }
}

pub(crate) fn security_label(flags: u32, wpa_flags: u32, rsn_flags: u32) -> Security {
    if ap_is_passwordless(flags, wpa_flags, rsn_flags) {
        return passwordless_security(wpa_flags, rsn_flags);
    }
    secured_network_label(wpa_flags, rsn_flags)
}

pub(crate) fn security_class(flags: u32, wpa_flags: u32, rsn_flags: u32) -> SecurityClass {
    match security_label(flags, wpa_flags, rsn_flags) {
        Security::Open | Security::OweTransition => SecurityClass::Open,
        Security::Owe => SecurityClass::EnhancedOpen,
        Security::Wep => SecurityClass::Legacy,
        Security::Wpa | Security::Wpa2Or3 if ap_supports_enterprise(wpa_flags, rsn_flags) => {
            SecurityClass::Enterprise
        }
        Security::Wpa | Security::Wpa2Or3 if ap_supports_psk(wpa_flags, rsn_flags) => {
            SecurityClass::Personal
        }
        Security::Enterprise => SecurityClass::Enterprise,
        Security::Wpa | Security::Wpa2Or3 | Security::Other(_) => SecurityClass::Unknown,
    }
}

fn passwordless_security(wpa_flags: u32, rsn_flags: u32) -> Security {
    let flags = wpa_flags | rsn_flags;
    if flags & NM_AP_SEC_KEY_MGMT_OWE != 0 {
        Security::Owe
    } else if flags & NM_AP_SEC_KEY_MGMT_OWE_TM != 0 {
        Security::OweTransition
    } else {
        Security::Open
    }
}

fn secured_network_label(wpa_flags: u32, rsn_flags: u32) -> Security {
    match (rsn_flags != 0, wpa_flags != 0) {
        (true, _) => Security::Wpa2Or3,
        (false, true) => Security::Wpa,
        (false, false) => Security::Wep,
    }
}

pub(crate) fn ap_is_passwordless(flags: u32, wpa_flags: u32, rsn_flags: u32) -> bool {
    let privacy = flags & NM_AP_FLAGS_PRIVACY != 0;
    ap_uses_owe(wpa_flags, rsn_flags)
        || (!privacy && flags_are_passwordless(wpa_flags) && flags_are_passwordless(rsn_flags))
}

pub(crate) fn ap_uses_owe(wpa_flags: u32, rsn_flags: u32) -> bool {
    (wpa_flags | rsn_flags) & NM_AP_SEC_KEY_MGMT_OWE != 0
}

pub(crate) fn ap_supports_psk(wpa_flags: u32, rsn_flags: u32) -> bool {
    let flags = wpa_flags | rsn_flags;
    flags & (NM_AP_SEC_KEY_MGMT_PSK | NM_AP_SEC_KEY_MGMT_SAE) != 0
}

pub(crate) fn ap_supports_enterprise(wpa_flags: u32, rsn_flags: u32) -> bool {
    let flags = wpa_flags | rsn_flags;
    flags & (NM_AP_SEC_KEY_MGMT_802_1X | NM_AP_SEC_KEY_MGMT_EAP_SUITE_B_192) != 0
}

pub(crate) fn enterprise_key_mgmt(wpa_flags: u32, rsn_flags: u32) -> &'static str {
    let flags = wpa_flags | rsn_flags;
    if flags & NM_AP_SEC_KEY_MGMT_EAP_SUITE_B_192 != 0 {
        "wpa-eap-suite-b-192"
    } else {
        "wpa-eap"
    }
}

fn unsupported_auth_reason(access_point: &AccessPoint) -> String {
    format!(
        "unsupported authentication flags for '{}': flags={}, wpa='{}', rsn='{}'; supported profile creation covers open/OWE, WEP, WPA/SAE-Personal, WPA-Enterprise, and saved profiles",
        access_point.ssid,
        access_point.flags,
        access_point.wpa_flags_label,
        access_point.rsn_flags_label,
    )
}

fn network_key_for(access_point: &AccessPoint) -> String {
    let class = security_class(
        access_point.flags,
        access_point.wpa_flags,
        access_point.rsn_flags,
    );
    format!(
        "ssid-hex:{}|security:{}|ifname:{}",
        ssid_hex(access_point.ssid_bytes().as_ref()),
        security_class_key(class),
        ssid_hex(access_point.device_iface.as_bytes()),
    )
}

fn security_class_key(class: SecurityClass) -> &'static str {
    match class {
        SecurityClass::Open => "open",
        SecurityClass::EnhancedOpen => "enhanced-open",
        SecurityClass::Legacy => "legacy",
        SecurityClass::Personal => "personal",
        SecurityClass::Enterprise => "enterprise",
        SecurityClass::Unknown => "unknown",
    }
}

/// The network that `key` names. `operation` is for the refusal of a key that names none.
pub(crate) fn ssid_for_network_key(operation: ErrorOperation, key: &str) -> Result<Ssid> {
    ssid_in_key(key).map_err(|error| {
        DomainError::validation(operation, field_name!("key"), Rule::Form, &error)
            .with_cause(error)
            .into()
    })
}

fn ssid_in_key(key: &str) -> Result<Ssid> {
    // What follows the SSID tells apart networks of one name. A key without it is good.
    let encoded = key
        .strip_prefix("ssid-hex:")
        .and_then(|value| value.split('|').next())
        .ok_or_else(|| anyhow::anyhow!("invalid Wi-Fi network key"))?;
    let (pairs, odd_digit) = encoded.as_bytes().as_chunks::<2>();
    if !odd_digit.is_empty() {
        bail!("invalid Wi-Fi network key");
    }
    let bytes = pairs
        .iter()
        .map(|pair| {
            let octet = std::str::from_utf8(pair)
                .map_err(|_| anyhow::anyhow!("invalid Wi-Fi network key"))?;
            u8::from_str_radix(octet, 16).map_err(|_| anyhow::anyhow!("invalid Wi-Fi network key"))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Ssid::from_bytes(bytes)?)
}

pub(crate) fn connect_target_for_network(
    network: &NetworkEntry,
    enterprise_identity: Option<String>,
) -> Result<WifiConnectTarget> {
    connect_target_for_network_access_point(network, &network.access_point, enterprise_identity)
}

pub(crate) fn connect_target_for_network_access_point(
    network: &NetworkEntry,
    access_point: &AccessPoint,
    enterprise_identity: Option<String>,
) -> Result<WifiConnectTarget> {
    let mut target =
        connect_target_for_ssid(Ssid::from_bytes(access_point.ssid_bytes().into_owned())?);
    target.ap_path = (!access_point.path.is_empty())
        .then(|| NmObjectPath::parse(access_point.path.clone()))
        .transpose()?;
    target.bssid = (!access_point.bssid.is_empty())
        .then(|| Bssid::parse(access_point.bssid.clone()))
        .transpose()?;
    target.ifname = (!access_point.device_iface.is_empty())
        .then(|| InterfaceName::parse(access_point.device_iface.clone()))
        .transpose()?;
    target.device_path = (!access_point.device_path.is_empty())
        .then(|| NmObjectPath::parse(access_point.device_path.clone()))
        .transpose()?;
    target.security = Some(access_point.security.clone());
    target.key_mgmt = network.auth.key_management.first().cloned();
    target.enterprise = enterprise_auth_for_network(network, enterprise_identity);
    Ok(target)
}

pub(crate) fn connect_target_for_network_key(
    operation: ErrorOperation,
    key: &str,
    enterprise_identity: Option<String>,
) -> Result<WifiConnectTarget> {
    let mut target = connect_target_for_ssid(ssid_for_network_key(operation, key)?);
    if let Some(identity) = enterprise_identity {
        target.enterprise = Some(default_enterprise_auth(identity));
    }
    Ok(target)
}

fn connect_target_for_ssid(ssid: Ssid) -> WifiConnectTarget {
    WifiConnectTarget {
        ssid,
        ap_path: None,
        bssid: None,
        ifname: None,
        device_path: None,
        connection_name: None,
        private: false,
        hidden: false,
        security: None,
        key_mgmt: None,
        enterprise: None,
        profile: TargetProfileSettings::default(),
    }
}

fn enterprise_auth_for_network(
    network: &NetworkEntry,
    identity: Option<String>,
) -> Option<EnterpriseAuth> {
    identity.map(|identity| {
        let mut enterprise = network
            .connect_prompt
            .enterprise_defaults
            .clone()
            .unwrap_or_else(|| default_enterprise_auth(identity.clone()));
        enterprise.identity = Some(identity);
        enterprise
    })
}

fn default_enterprise_auth(identity: String) -> EnterpriseAuth {
    EnterpriseAuth {
        eap: vec!["peap".to_string()],
        identity: Some(identity),
        phase2_auth: Some("mschapv2".to_string()),
        ..EnterpriseAuth::default()
    }
}

fn auth_capability_for(access_point: &AccessPoint, has_profile: bool) -> NetworkAuth {
    if has_profile {
        return saved_profile_auth();
    }
    unsaved_auth_capability(access_point)
}

fn unsaved_auth_capability(access_point: &AccessPoint) -> NetworkAuth {
    use crate::auth::WifiAuthentication;

    match crate::auth::classify(
        access_point.flags,
        access_point.wpa_flags,
        access_point.rsn_flags,
    ) {
        WifiAuthentication::Open => passwordless_auth(AuthKind::Open),
        WifiAuthentication::Owe => passwordless_auth(AuthKind::Owe),
        WifiAuthentication::Personal => personal_auth(access_point),
        WifiAuthentication::Wep => wep_auth(),
        WifiAuthentication::Enterprise => enterprise_auth_capability(access_point),
        WifiAuthentication::Unsupported => unsupported_auth(),
    }
}

fn saved_profile_auth() -> NetworkAuth {
    NetworkAuth::new(
        AuthKind::SavedProfile,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Some("A compatible saved NetworkManager profile can be activated without collecting new credentials".to_string()),
    )
}

fn passwordless_auth(kind: AuthKind) -> NetworkAuth {
    NetworkAuth::new(kind, Vec::new(), Vec::new(), Vec::new(), None)
}

fn personal_auth(access_point: &AccessPoint) -> NetworkAuth {
    NetworkAuth::new(
        AuthKind::WpaPersonal,
        vec![
            crate::auth::personal_key_management(access_point.wpa_flags, access_point.rsn_flags)
                .to_string(),
        ],
        vec!["password".to_string()],
        Vec::new(),
        None,
    )
}

fn wep_auth() -> NetworkAuth {
    NetworkAuth::new(
        AuthKind::Wep,
        vec!["none".to_string()],
        vec!["password".to_string()],
        vec!["wep_key_type".to_string()],
        None,
    )
}

fn enterprise_auth_capability(access_point: &AccessPoint) -> NetworkAuth {
    NetworkAuth::new(
        AuthKind::WpaEnterprise,
        vec![enterprise_key_mgmt(access_point.wpa_flags, access_point.rsn_flags).to_string()],
        enterprise_required_fields(),
        enterprise_optional_fields(),
        Some("Provide an enterprise credential object to connect-target; password may be supplied with --password-stdin".to_string()),
    )
}

fn enterprise_required_fields() -> Vec<String> {
    ["enterprise.eap", "enterprise.identity"]
        .map(str::to_string)
        .to_vec()
}

fn enterprise_optional_fields() -> Vec<String> {
    [
        "password",
        "enterprise.anonymous_identity",
        "enterprise.phase2_auth",
        "enterprise.ca_cert",
        "enterprise.domain_suffix_match",
        "enterprise.client_cert",
        "enterprise.private_key",
        "private_key_password",
    ]
    .map(str::to_string)
    .to_vec()
}

fn unsupported_auth() -> NetworkAuth {
    NetworkAuth::new(
        AuthKind::Unsupported,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Some("No nm-daemon creation path is known for this visible network yet".to_string()),
    )
}

fn connect_prompt_for(
    access_point: &AccessPoint,
    auth: &NetworkAuth,
    has_profile: bool,
) -> NetworkConnectPrompt {
    if has_profile || auth.required_fields.is_empty() {
        return no_credentials_prompt(auth);
    }
    if requires_enterprise_fields(auth) {
        return enterprise_prompt(access_point, auth);
    }
    if requires_password(auth) {
        return password_prompt(auth);
    }
    prompt_from_auth(PromptKind::Unsupported, auth, auth.note.clone(), None)
}

fn prompt_from_auth(
    kind: PromptKind,
    auth: &NetworkAuth,
    message: Option<String>,
    enterprise_defaults: Option<EnterpriseAuth>,
) -> NetworkConnectPrompt {
    NetworkConnectPrompt {
        kind,
        required_fields: if kind == PromptKind::None {
            Vec::new()
        } else {
            auth.required_fields.clone()
        },
        optional_fields: auth.optional_fields.clone(),
        message,
        enterprise_defaults,
    }
}

fn no_credentials_prompt(auth: &NetworkAuth) -> NetworkConnectPrompt {
    let kind = if auth.supported() {
        PromptKind::None
    } else {
        PromptKind::Unsupported
    };
    prompt_from_auth(kind, auth, auth.note.clone(), None)
}

fn requires_enterprise_fields(auth: &NetworkAuth) -> bool {
    auth.required_fields
        .iter()
        .any(|field| field.starts_with("enterprise."))
}

fn enterprise_prompt(access_point: &AccessPoint, auth: &NetworkAuth) -> NetworkConnectPrompt {
    let message = auth
        .note
        .clone()
        .or_else(|| Some("Enter enterprise Wi-Fi credentials.".to_string()));
    let defaults = EnterpriseAuth {
        eap: vec!["peap".to_string()],
        phase2_auth: Some("mschapv2".to_string()),
        key_mgmt: Some(
            enterprise_key_mgmt(access_point.wpa_flags, access_point.rsn_flags).to_string(),
        ),
        ..Default::default()
    };
    prompt_from_auth(PromptKind::Enterprise, auth, message, Some(defaults))
}

fn requires_password(auth: &NetworkAuth) -> bool {
    auth.required_fields.iter().any(|field| field == "password")
}

fn password_prompt(auth: &NetworkAuth) -> NetworkConnectPrompt {
    let message = auth
        .note
        .clone()
        .or_else(|| Some("Enter the Wi-Fi password, then press Enter.".to_string()));
    prompt_from_auth(PromptKind::Password, auth, message, None)
}

fn network_share_hint_for(
    access_point: &AccessPoint,
    primary_profile: Option<&SavedWifiConnection>,
) -> NetworkShareHint {
    if is_shareable_passwordless_network(access_point) {
        return passwordless_network_share_hint(access_point);
    }
    if let Some(profile) = primary_profile {
        return profile_share_hint(profile);
    }
    unshareable_hint(
        "Wi-Fi QR sharing requires an open network or a saved profile with a readable password.",
    )
}

fn is_shareable_passwordless_network(access_point: &AccessPoint) -> bool {
    !access_point.ssid_bytes().is_empty() && access_point_is_passwordless(access_point)
}

fn passwordless_network_share_hint(access_point: &AccessPoint) -> NetworkShareHint {
    NetworkShareHint {
        shareable: true,
        reason: None,
        requires_profile_secret_check: false,
        profile_path: None,
        qr_payload: Some(wifi_qr_payload("nopass", &access_point.ssid, None, false)),
    }
}

fn unshareable_hint(reason: &str) -> NetworkShareHint {
    NetworkShareHint {
        shareable: false,
        reason: Some(reason.to_string()),
        requires_profile_secret_check: false,
        profile_path: None,
        qr_payload: None,
    }
}

fn profile_share_hint(profile: &SavedWifiConnection) -> NetworkShareHint {
    NetworkShareHint {
        shareable: false,
        reason: Some(
            "Saved profile password availability must be checked before sharing".to_string(),
        ),
        requires_profile_secret_check: true,
        profile_path: Some(profile.path.clone()),
        qr_payload: None,
    }
}

fn portal_hint_for(access_point: &AccessPoint) -> NetworkPortalHint {
    let auto_open_on_connect = ap_is_passwordless(
        access_point.flags,
        access_point.wpa_flags,
        access_point.rsn_flags,
    ) && !ap_uses_owe(access_point.wpa_flags, access_point.rsn_flags);
    NetworkPortalHint {
        auto_open_on_connect,
        reason: auto_open_on_connect
            .then(|| "open network may require captive-portal sign-in".to_string()),
    }
}

pub(crate) fn ap_uses_wep(flags: u32, wpa_flags: u32, rsn_flags: u32) -> bool {
    flags & NM_AP_FLAGS_PRIVACY != 0 && wpa_flags == 0 && rsn_flags == 0
}

fn flags_are_passwordless(flags: u32) -> bool {
    let secret_key_mgmt = NM_AP_SEC_KEY_MGMT_PSK
        | NM_AP_SEC_KEY_MGMT_802_1X
        | NM_AP_SEC_KEY_MGMT_SAE
        | NM_AP_SEC_KEY_MGMT_EAP_SUITE_B_192;
    flags & secret_key_mgmt == 0 && (flags == 0 || has_owe(flags))
}

fn has_owe(flags: u32) -> bool {
    flags & (NM_AP_SEC_KEY_MGMT_OWE | NM_AP_SEC_KEY_MGMT_OWE_TM) != 0
}

#[cfg(test)]
#[path = "../test_support/model_unit.rs"]
mod tests;
