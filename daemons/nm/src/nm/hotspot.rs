use crate::model::{
    ActiveState, HotspotCapabilities, HotspotDevice, HotspotSecurity, HotspotSecurityExt,
    HotspotShare, HotspotStartResult, HotspotStartStatus, HotspotStatus, HotspotStopResult,
    HotspotStopStatus, HotspotUnavailableReason, WifiBand, WifiBandExt, WifiMode, display_ssid,
    ssid_hex, validate_ssid_bytes, wifi_qr_payload,
};
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use shelllist_daemon_core::socket::Secret;
use zbus::{OwnedObjectPath, OwnedVariant};

use super::inventory::device_state_name;
use super::{
    ACTIVE_CONNECTION_IFACE, ConnectionSettings, DEVICE_IFACE,
    NM_ACTIVE_CONNECTION_STATE_ACTIVATED, Nm, WIFI_IFACE, owned_value,
};
use crate::error::{DomainError, ErrorOperation, Problem, Rule, check_cancellation, field_name};
use crate::random::{random_passphrase, random_uuid_v4};
use crate::variant::{insert_optional_value, setting, value_list, value_map};

/// NM_WIFI_DEVICE_CAP_* bits this module depends on.
const CAP_AP: u32 = 0x40;
const CAP_FREQ_2GHZ: u32 = 0x200;
const CAP_FREQ_5GHZ: u32 = 0x400;
/// NM_802_11_MODE_AP.
const WIFI_MODE_AP: u32 = 3;
const GENERATED_PASSPHRASE_LEN: usize = 12;
const ACTIVATION_TIMEOUT: Duration = Duration::from_secs(20);
const ACTIVATION_POLL: Duration = Duration::from_millis(200);
/// So many profiles that NetworkManager did not let go are remembered.
const LEFT_HOTSPOTS: usize = 32;

/// Validated hotspot start request; secrets stay in memory and are never logged.
pub(crate) struct HotspotRequest {
    pub(crate) ssid: Option<String>,
    pub(crate) passphrase: Option<Secret<String>>,
    pub(crate) security: HotspotSecurity,
    pub(crate) band: WifiBand,
    pub(crate) channel: Option<u32>,
    pub(crate) hidden: bool,
    pub(crate) device: Option<String>,
}

struct ResolvedHotspot {
    ssid: String,
    ssid_bytes: Vec<u8>,
    passphrase: Secret<String>,
    generated_passphrase: bool,
    generated_ssid: bool,
    device: HotspotDevice,
    band: WifiBand,
    channel: Option<u32>,
}

impl Nm {
    pub(crate) fn hotspot_capabilities(&self) -> Result<HotspotCapabilities> {
        let devices = self.hotspot_devices()?;
        let wireless_enabled: bool = self
            .root_proxy()
            .get_property("WirelessEnabled")
            .unwrap_or(false);
        let recommended = devices
            .iter()
            .find(|device| available_hotspot_device(device));
        let (unsupported_reason, message) =
            hotspot_availability(&devices, wireless_enabled, recommended.is_some());
        Ok(HotspotCapabilities {
            supported: unsupported_reason.is_none(),
            unsupported_reason,
            message,
            recommended_device: recommended.map(|device| device.path.clone()),
            supported_bands: vec![WifiBand::Auto, WifiBand::Ghz2_4, WifiBand::Ghz5],
            supported_security: vec![HotspotSecurity::WpaPsk, HotspotSecurity::Sae],
            devices,
        })
    }

    pub(crate) fn hotspot_status(&self) -> Result<HotspotStatus> {
        for device in self.hotspot_devices()? {
            if let Some(status) = self.hotspot_status_for_device(device)? {
                return Ok(status);
            }
        }
        Ok(HotspotStatus::default())
    }

    pub(crate) fn start_hotspot(
        &self,
        request: &HotspotRequest,
        cancellation: Option<&AtomicBool>,
    ) -> Result<HotspotStartResult> {
        let _transaction = self.begin_profile_transaction();
        if let Some(active) = self.hotspot_status()?.ssid {
            return Err(DomainError::impossible(
                ErrorOperation::HotspotOperation,
                Problem::NoHotspot(HotspotUnavailableReason::DeviceBusy),
                format!("a hotspot is already running for {active}"),
            )
            .into());
        }
        let resolved = self.resolve_hotspot(request)?;
        check_cancellation(
            cancellation,
            ErrorOperation::HotspotOperation,
            "hotspot start was cancelled",
        )?;
        let settings = hotspot_connection_settings(&resolved, request)?;
        tracing::info!(
            ssid = %resolved.ssid,
            iface = %resolved.device.interface,
            band = ?resolved.band,
            security = ?request.security,
            hidden = request.hidden,
            "starting NetworkManager Wi-Fi hotspot"
        );
        let (profile_path, active_path) = self.add_and_activate_hotspot(&resolved, settings)?;
        match self.await_hotspot_activation(&active_path, cancellation) {
            Ok(()) => Ok(Self::started_hotspot_result(
                request,
                resolved,
                profile_path,
                active_path,
            )),
            Err(error) => {
                self.roll_back_hotspot(&profile_path, &active_path);
                Err(error)
            }
        }
    }

    pub(crate) fn stop_hotspot(&self) -> Result<HotspotStopResult> {
        let status = self.hotspot_status()?;
        let (Some(active_connection), Some(profile), Some(ssid)) =
            (status.active_connection, status.profile_path, status.ssid)
        else {
            self.remove_left_hotspots()?;
            return Ok(HotspotStopResult {
                status: HotspotStopStatus::Noop,
                message: "No hotspot is running".to_string(),
                ssid: None,
                device_iface: None,
            });
        };
        let active_path =
            OwnedObjectPath::try_from(active_connection.as_str()).context("parse hotspot path")?;
        tracing::info!(ssid = %ssid, "stopping NetworkManager Wi-Fi hotspot");
        let ended = self
            .deactivate(&active_path)
            .context("DeactivateConnection for hotspot")?;
        let profile = OwnedObjectPath::try_from(profile.as_str()).context("parse profile path")?;
        let is_saved = !self.remove_own_hotspot(&profile)?;
        let (done, what) = if ended {
            (HotspotStopStatus::Stopped, "stopped")
        } else {
            (HotspotStopStatus::Noop, "had ended already")
        };
        let stays = if is_saved { ", and stays saved" } else { "" };
        Ok(HotspotStopResult {
            status: done,
            message: format!("Hotspot {ssid} {what}{stays}"),
            ssid: Some(ssid),
            device_iface: status.device_iface,
        })
    }

    fn hotspot_devices(&self) -> Result<Vec<HotspotDevice>> {
        self.wifi_devices()?
            .into_iter()
            .map(|device| {
                let device_proxy = self.proxy_path(&device.path, DEVICE_IFACE)?;
                let state: u32 = device_proxy.get_property("State").unwrap_or(0);
                let active_connection: OwnedObjectPath = device_proxy
                    .get_property("ActiveConnection")
                    .unwrap_or_default();
                drop(device_proxy);
                let wifi = self.proxy_path(&device.path, WIFI_IFACE)?;
                let capabilities: u32 = wifi.get_property("WirelessCapabilities").unwrap_or(0);
                let mode: u32 = wifi.get_property("Mode").unwrap_or(0);
                Ok(HotspotDevice {
                    path: device.path.to_string(),
                    interface: device.iface,
                    ap_capable: capabilities & CAP_AP != 0,
                    in_use: active_connection.as_str() != "/",
                    state,
                    state_name: device_state_name(state),
                    mode: wifi_mode_name(mode),
                    bands: capability_bands(capabilities),
                })
            })
            .collect()
    }

    fn hotspot_status_for_device(&self, device: HotspotDevice) -> Result<Option<HotspotStatus>> {
        let wifi = self.proxy(&device.path, WIFI_IFACE)?;
        let mode: Option<u32> = if_there(wifi.get_property("Mode")).context("read the mode")?;
        drop(wifi);
        if mode != Some(WIFI_MODE_AP) {
            return Ok(None);
        }
        // It can have ended since the device was asked: then there is no active connection, or none
        // to name its profile, or no profile.
        let device_proxy = self.proxy(&device.path, DEVICE_IFACE)?;
        let active_path = named_if_there(device_proxy.get_property("ActiveConnection"))
            .context("read the active connection")?;
        drop(device_proxy);
        let Some(active_path) = active_path else {
            return Ok(None);
        };
        let active = self.proxy(active_path.as_str(), ACTIVE_CONNECTION_IFACE)?;
        let state: u32 = active.get_property("State").unwrap_or(0);
        let profile_path = named_if_there(active.get_property("Connection"))
            .context("read the profile of the active connection")?;
        drop(active);
        let Some(profile_path) = profile_path else {
            return Ok(None);
        };
        let Some(settings) = self.connection_settings_if_present(&profile_path)? else {
            return Ok(None);
        };
        // The device was an access point a moment ago, and can have gone on to a network.
        if !is_hotspot(&settings) {
            return Ok(None);
        }
        Ok(Some(HotspotStatus {
            active: true,
            device_path: Some(device.path),
            device_iface: Some(device.interface),
            profile_path: Some(profile_path.to_string()),
            active_connection: Some(active_path.to_string()),
            state: Some(state),
            state_name: Some(super::inventory::active_connection_state_name(state)),
            ..hotspot_profile_status(&settings)
        }))
    }

    fn resolve_hotspot(&self, request: &HotspotRequest) -> Result<ResolvedHotspot> {
        let capabilities = self.hotspot_capabilities()?;
        if let Some(reason) = capabilities.unsupported_reason {
            return Err(DomainError::impossible(
                ErrorOperation::HotspotOperation,
                Problem::NoHotspot(reason),
                capabilities.message,
            )
            .into());
        }
        let device = select_hotspot_device(capabilities.devices, request.device.as_deref())?;
        let generated_ssid = request.ssid.is_none();
        let ssid = match &request.ssid {
            Some(ssid) => ssid.clone(),
            None => default_hotspot_ssid(),
        };
        let ssid_bytes = ssid.as_bytes().to_vec();
        validate_ssid_bytes(&ssid_bytes).map_err(|error| {
            DomainError::validation(
                ErrorOperation::HotspotOperation,
                field_name!("ssid"),
                crate::model::SSID_LENGTH,
                error,
            )
        })?;
        let generated_passphrase = request.passphrase.is_none();
        let passphrase = match &request.passphrase {
            Some(passphrase) => {
                let passphrase = passphrase.reveal_secret();
                validate_passphrase(passphrase, request.security)?;
                Secret::new(passphrase.clone())
            }
            None => Secret::new(
                random_passphrase(GENERATED_PASSPHRASE_LEN)
                    .context("generate hotspot passphrase")?,
            ),
        };
        let band = resolve_band(request.band, &device)?;
        Ok(ResolvedHotspot {
            ssid,
            ssid_bytes,
            passphrase,
            generated_passphrase,
            generated_ssid,
            device,
            band,
            channel: request.channel,
        })
    }

    fn add_and_activate_hotspot(
        &self,
        resolved: &ResolvedHotspot,
        settings: ConnectionSettings,
    ) -> Result<(OwnedObjectPath, OwnedObjectPath)> {
        let device_path = OwnedObjectPath::try_from(resolved.device.path.as_str())
            .context("parse hotspot device path")?;
        let specific_object = OwnedObjectPath::default();
        // "volatile" keeps the generated profile — and its passphrase — out of
        // persistent NetworkManager storage once the hotspot goes away.
        let options =
            HashMap::from([("persist".to_string(), owned_value("volatile".to_string())?)]);
        let (profile_path, active_path, _result): (
            OwnedObjectPath,
            OwnedObjectPath,
            HashMap<String, OwnedVariant>,
        ) = self
            .root_proxy()
            .call(
                "AddAndActivateConnection2",
                &(settings, device_path, specific_object, options),
            )
            .with_context(|| format!("AddAndActivateConnection2 for hotspot {}", resolved.ssid))?;
        Ok((profile_path, active_path))
    }

    fn await_hotspot_activation(
        &self,
        active_path: &OwnedObjectPath,
        cancellation: Option<&AtomicBool>,
    ) -> Result<()> {
        let deadline = Instant::now() + ACTIVATION_TIMEOUT;
        loop {
            check_cancellation(
                cancellation,
                ErrorOperation::HotspotOperation,
                "hotspot start was cancelled",
            )?;
            let state: u32 = self
                .proxy(active_path.as_str(), ACTIVE_CONNECTION_IFACE)
                .and_then(|proxy| {
                    proxy
                        .get_property("State")
                        .context("read hotspot activation state")
                })
                .unwrap_or(0);
            if state == NM_ACTIVE_CONNECTION_STATE_ACTIVATED {
                return Ok(());
            }
            if state >= 3 {
                return Err(DomainError::new(
                    crate::error::ErrorCode::ActivationFailed,
                    ErrorOperation::HotspotOperation,
                    crate::error::ErrorSource::NetworkManager,
                    "NetworkManager deactivated the hotspot during activation",
                )
                .into());
            }
            if Instant::now() >= deadline {
                return Err(DomainError::timeout(
                    ErrorOperation::HotspotOperation,
                    "timed out waiting for the hotspot to activate",
                )
                .into());
            }
            std::thread::sleep(ACTIVATION_POLL);
        }
    }

    fn started_hotspot_result(
        request: &HotspotRequest,
        resolved: ResolvedHotspot,
        profile_path: OwnedObjectPath,
        active_path: OwnedObjectPath,
    ) -> HotspotStartResult {
        let share = HotspotShare {
            ssid: resolved.ssid.clone(),
            auth_type: request.security.qr_auth_type().into(),
            hidden: request.hidden,
            qr_payload: Secret::new(wifi_qr_payload(
                request.security.qr_auth_type(),
                &resolved.ssid,
                Some(resolved.passphrase.reveal_secret()),
                request.hidden,
            )),
        };
        HotspotStartResult {
            status: HotspotStartStatus::Started,
            message: format!("Hotspot {} is running", resolved.ssid),
            generated_passphrase: resolved.generated_passphrase,
            generated_ssid: resolved.generated_ssid,
            passphrase: resolved.passphrase,
            hotspot: HotspotStatus {
                active: true,
                device_path: Some(resolved.device.path),
                device_iface: Some(resolved.device.interface),
                ssid: Some(resolved.ssid),
                ssid_hex: Some(ssid_hex(&resolved.ssid_bytes)),
                band: Some(resolved.band),
                channel: resolved.channel,
                security: Some(request.security),
                hidden: request.hidden,
                profile_path: Some(profile_path.to_string()),
                active_connection: Some(active_path.to_string()),
                state: Some(NM_ACTIVE_CONNECTION_STATE_ACTIVATED),
                state_name: Some(ActiveState::Activated),
                share: Some(share),
            },
        }
    }

    /// Takes back a hotspot that `start_hotspot` has started. It asks nobody which one is active:
    /// this one can have ended by itself, and its profile is still there.
    pub(crate) fn give_up_hotspot(&self, hotspot: &HotspotStatus) {
        let path = |path: &Option<String>| {
            let path = path.as_deref()?;
            OwnedObjectPath::try_from(path).ok()
        };
        if let (Some(profile), Some(active)) = (
            path(&hotspot.profile_path),
            path(&hotspot.active_connection),
        ) {
            self.roll_back_hotspot(&profile, &active);
        }
    }

    /// Best-effort cleanup after a cancelled or failed hotspot activation. Whoever asked for it
    /// hears nothing of this, so the journal does.
    fn roll_back_hotspot(&self, profile_path: &OwnedObjectPath, active_path: &OwnedObjectPath) {
        if let Err(error) = self.deactivate(active_path) {
            tracing::warn!(
                active = %active_path,
                %error,
                "a hotspot that was given up could not be ended"
            );
        }
        // Volatile profiles usually disappear on deactivation; delete explicitly so
        // a generated passphrase can never survive a partial start.
        if let Err(error) = self.remove_own_hotspot(profile_path) {
            tracing::warn!(
                profile = %profile_path,
                error = %crate::error::err_chain(&error),
                "the profile of a hotspot that was given up could not be taken away"
            );
        }
    }
}

impl Nm {
    /// Takes the profile of a hotspot away, with its passphrase, if it is one that
    /// `start_hotspot` made. `false`: a person saved it, and it stays. NetworkManager has often
    /// taken the daemon's own away by now. One that could not be taken away is remembered.
    fn remove_own_hotspot(&self, path: &OwnedObjectPath) -> Result<bool> {
        let removed = self.try_remove_own_hotspot(path);
        if removed.is_err() {
            self.remember_left_hotspot(path);
        }
        removed
    }

    /// When there is no room for it, those that have gone by themselves are forgotten, and when
    /// all are still there, the oldest: its passphrase is in the memory of NetworkManager only,
    /// and the journal has its path. To refuse a new hotspot instead would take away none.
    fn remember_left_hotspot(&self, path: &OwnedObjectPath) {
        let mut gone = self.left_hotspots().clone();
        if gone.len() < LEFT_HOTSPOTS || gone.contains(path) {
            gone.clear();
        } else {
            // It is asked while nobody has to wait for the list.
            let there = self.saved_connections();
            gone.retain(|left| there.as_ref().is_ok_and(|there| !there.contains(left)));
        }
        let mut left = self.left_hotspots();
        left.retain(|left| !gone.contains(left));
        if left.contains(path) {
            return;
        }
        let oldest = (left.len() >= LEFT_HOTSPOTS).then(|| left.remove(0));
        left.push(path.clone());
        drop(left);
        if let Some(oldest) = oldest {
            tracing::warn!(
                profile = %oldest,
                "too many profiles of hotspots could not be taken away, and this one is not tried again"
            );
        }
    }

    /// Tries those again that could not be taken away, and forgets what is gone or saved by now.
    /// Only these paths: among all profiles there can be a hotspot that is just starting. The list
    /// is free while NetworkManager is asked, and has each one until it is known to be gone.
    fn remove_left_hotspots(&self) -> Result<()> {
        let mut tried = Ok(());
        let paths = self.left_hotspots().clone();
        for path in &paths {
            match self.try_remove_own_hotspot(path) {
                Ok(_) => self.left_hotspots().retain(|left| left != path),
                Err(error) => tried = Err(error),
            }
        }
        tried
    }

    fn try_remove_own_hotspot(&self, path: &OwnedObjectPath) -> Result<bool> {
        match self.is_own_hotspot(path) {
            Ok(false) => Ok(false),
            Ok(true) => self.ensure_connection_deleted(path.as_str()).map(|()| true),
            Err(error) if self.has_connection(path)? => Err(error),
            Err(_) => Ok(true),
        }
    }

    /// Every hotspot that the daemon starts is volatile. NetworkManager takes the mark away when
    /// somebody saves the profile, and then it is theirs.
    fn is_own_hotspot(&self, path: &OwnedObjectPath) -> Result<bool> {
        Ok(is_hotspot(&self.connection_settings(path)?) && self.is_volatile(path)?)
    }
}

/// `None` when what was asked has gone. What cannot be read for another reason is an error, for it
/// can be a hotspot that runs.
fn if_there<T>(read: zbus::Result<T>) -> Result<Option<T>> {
    match read {
        Ok(value) => Ok(Some(value)),
        Err(error) if crate::error::is_gone(&error) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// NetworkManager names `/` when there is none.
fn named_if_there(read: zbus::Result<OwnedObjectPath>) -> Result<Option<OwnedObjectPath>> {
    Ok(if_there(read)?.filter(|named| named.as_str() != "/"))
}

/// A profile that does not say what it is is one for a network.
fn is_hotspot(settings: &ConnectionSettings) -> bool {
    settings
        .get("802-11-wireless")
        .and_then(|wireless| setting(wireless, "mode"))
        == Some("ap")
}

/// Decode saved profile fields independently of active-device identity.
fn hotspot_profile_status(settings: &ConnectionSettings) -> HotspotStatus {
    let empty = HashMap::new();
    let wireless = settings.get("802-11-wireless").unwrap_or(&empty);
    let ssid_bytes = wireless
        .get("ssid")
        .and_then(|value| value_list(value))
        .unwrap_or_default();
    HotspotStatus {
        ssid: Some(display_ssid(&ssid_bytes)),
        ssid_hex: Some(ssid_hex(&ssid_bytes)),
        band: setting::<&str>(wireless, "band").map(WifiBand::from_nm_value),
        channel: setting::<u32>(wireless, "channel").filter(|channel| *channel > 0),
        security: match settings
            .get("802-11-wireless-security")
            .and_then(|section| setting(section, "key-mgmt"))
        {
            Some("sae") => Some(HotspotSecurity::Sae),
            Some("wpa-psk") => Some(HotspotSecurity::WpaPsk),
            _ => None,
        },
        hidden: setting(wireless, "hidden").unwrap_or(false),
        ..HotspotStatus::default()
    }
}

fn hotspot_connection_settings(
    resolved: &ResolvedHotspot,
    request: &HotspotRequest,
) -> Result<ConnectionSettings> {
    let connection = value_map([
        ("id", resolved.ssid.as_str().into()),
        (
            "uuid",
            random_uuid_v4()
                .context("generate hotspot profile uuid")?
                .into(),
        ),
        ("type", "802-11-wireless".into()),
        ("autoconnect", false.into()),
        ("interface-name", resolved.device.interface.as_str().into()),
    ])?;
    let mut wireless = value_map([
        ("ssid", resolved.ssid_bytes.as_slice().into()),
        ("mode", "ap".into()),
        ("hidden", request.hidden.into()),
    ])?;
    insert_optional_value(&mut wireless, "band", resolved.band.nm_value())?;
    insert_optional_value(&mut wireless, "channel", resolved.channel)?;
    let security = value_map([
        ("key-mgmt", request.security.key_management().into()),
        ("psk", resolved.passphrase.reveal_secret().as_str().into()),
        ("proto", vec!["rsn"].into()),
        ("pairwise", vec!["ccmp"].into()),
        ("group", vec!["ccmp"].into()),
    ])?;

    Ok(ConnectionSettings::from([
        ("connection".to_string(), connection),
        ("802-11-wireless".to_string(), wireless),
        ("802-11-wireless-security".to_string(), security),
        (
            "ipv4".to_string(),
            value_map([("method", "shared".into())])?,
        ),
        (
            "ipv6".to_string(),
            value_map([("method", "ignore".into())])?,
        ),
    ]))
}

fn hotspot_availability(
    devices: &[HotspotDevice],
    wireless_enabled: bool,
    has_preferred: bool,
) -> (Option<HotspotUnavailableReason>, String) {
    if devices.is_empty() {
        return (
            Some(HotspotUnavailableReason::NoWifiDevice),
            "NetworkManager reports no Wi-Fi device".to_string(),
        );
    }
    if !devices.iter().any(|device| device.ap_capable) {
        return (
            Some(HotspotUnavailableReason::ApModeUnsupported),
            "No Wi-Fi device advertises access-point mode".to_string(),
        );
    }
    if !wireless_enabled {
        return (
            Some(HotspotUnavailableReason::WifiDisabled),
            "The Wi-Fi radio is turned off".to_string(),
        );
    }
    if !has_preferred {
        return (
            Some(HotspotUnavailableReason::DeviceBusy),
            "Every access-point-capable Wi-Fi device is already in use".to_string(),
        );
    }
    (None, "A Wi-Fi hotspot can be started".to_string())
}

fn available_hotspot_device(device: &HotspotDevice) -> bool {
    device.ap_capable && !device.in_use
}

fn select_hotspot_device(
    devices: Vec<HotspotDevice>,
    requested: Option<&str>,
) -> Result<HotspotDevice> {
    let Some(requested) = requested else {
        return devices
            .into_iter()
            .find(available_hotspot_device)
            .ok_or_else(|| {
                DomainError::not_found(
                    ErrorOperation::HotspotOperation,
                    "no unused access-point-capable Wi-Fi device is available",
                )
                .into()
            });
    };
    let device = devices
        .into_iter()
        .find(|device| device.path == requested || device.interface == requested)
        .ok_or_else(|| {
            DomainError::not_found(
                ErrorOperation::HotspotOperation,
                "requested Wi-Fi device does not exist",
            )
            .with_detail("device", requested)
        })?;
    if !device.ap_capable {
        return Err(DomainError::impossible(
            ErrorOperation::HotspotOperation,
            Problem::NoHotspot(HotspotUnavailableReason::ApModeUnsupported),
            format!("{} does not support access-point mode", device.interface),
        )
        .into());
    }
    Ok(device)
}

fn resolve_band(requested: WifiBand, device: &HotspotDevice) -> Result<WifiBand> {
    if requested == WifiBand::Auto {
        return Ok(WifiBand::Auto);
    }
    if device.bands.contains(&requested) {
        return Ok(requested);
    }
    Err(DomainError::impossible(
        ErrorOperation::HotspotOperation,
        Problem::NoSuchBand {
            requested,
            available: device.bands.clone(),
        },
        format!(
            "{} cannot host a hotspot on the requested band",
            device.interface
        ),
    )
    .into())
}

fn validate_passphrase(passphrase: &str, security: HotspotSecurity) -> Result<()> {
    let minimum = security.minimum_passphrase_len();
    let length = passphrase.chars().count();
    if length < minimum || length > 63 {
        return Err(DomainError::validation(
            ErrorOperation::HotspotOperation,
            field_name!("passphrase"),
            Rule::Length {
                least: minimum as u32,
                most: 63,
            },
            format!("hotspot passphrase must be {minimum}-63 characters"),
        )
        .into());
    }
    Ok(())
}

fn default_hotspot_ssid() -> String {
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|host| host.trim().to_string())
        .filter(|host| !host.is_empty() && host.len() <= 24);
    match host {
        Some(host) => format!("{host}-hotspot"),
        None => "nm-daemon-hotspot".to_string(),
    }
}

fn capability_bands(capabilities: u32) -> Vec<WifiBand> {
    let mut bands = Vec::new();
    if capabilities & CAP_FREQ_2GHZ != 0 {
        bands.push(WifiBand::Ghz2_4);
    }
    if capabilities & CAP_FREQ_5GHZ != 0 {
        bands.push(WifiBand::Ghz5);
    }
    bands
}

fn wifi_mode_name(mode: u32) -> WifiMode {
    match mode {
        1 => WifiMode::Adhoc,
        2 => WifiMode::Infrastructure,
        3 => WifiMode::AccessPoint,
        4 => WifiMode::Mesh,
        _ => WifiMode::Unknown,
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[test]
fn the_words_for_the_modes_are_the_frozen_ones() {
    crate::test_support::same_codes("codes WifiMode", |it| wifi_mode_name(it).to_string());
}
