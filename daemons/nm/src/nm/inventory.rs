use crate::model::{
    ActivateStatus, ActiveConnectionSelector, ActiveConnectionSummary, ActiveState, ConnectionKind,
    ConnectivityStatus, ConnectivityStatusExt, DeactivateStatus, DeviceKind, DeviceState,
    NetworkConnectionSummary, NetworkDeactivateResult, NetworkDeviceSummary, NetworkInventory,
    NetworkManagerState, NetworkStateSummary, ProfileActivationResult, ProfileSelector,
    SelectionKind, device_state_reason,
};
use std::collections::HashMap;

use anyhow::{Context, Result};
use zbus::OwnedObjectPath;

use super::{ACTIVE_CONNECTION_IFACE, DEVICE_IFACE, Nm, nonempty_string};
use crate::error::{DomainError, ErrorOperation};
use crate::variant::{setting, setting_string, setting_strings};

impl Nm {
    pub(crate) fn network_inventory(&self) -> Result<NetworkInventory> {
        let devices = self.network_devices()?;
        let active_connections = self.network_active_connections()?;
        let connections = self.network_connections_with(&devices, &active_connections)?;
        let root = self.root_proxy();
        Ok(NetworkInventory {
            networking_enabled: root.get_property("NetworkingEnabled").unwrap_or(true),
            primary_connection: object_path_property(&root, "PrimaryConnection"),
            activating_connection: object_path_property(&root, "ActivatingConnection"),
            devices,
            connections,
            active_connections,
        })
    }

    pub(crate) fn network_devices(&self) -> Result<Vec<NetworkDeviceSummary>> {
        let device_paths: Vec<OwnedObjectPath> = self
            .root_proxy()
            .call("GetDevices", &())
            .context("GetDevices for network inventory")?;
        device_paths
            .iter()
            .map(|path| self.network_device_summary(path))
            .collect()
    }

    pub(crate) fn network_connections(&self) -> Result<Vec<NetworkConnectionSummary>> {
        let devices = self.network_devices()?;
        let active_connections = self.network_active_connections()?;
        self.network_connections_with(&devices, &active_connections)
    }

    pub(crate) fn network_active_connections(&self) -> Result<Vec<ActiveConnectionSummary>> {
        let active_paths: Vec<OwnedObjectPath> = self
            .root_proxy()
            .get_property("ActiveConnections")
            .context("read the active connections")?;
        active_paths
            .iter()
            .filter_map(|path| self.active_connection_summary(path).transpose())
            .collect()
    }

    pub(crate) fn network_state(&self) -> Result<NetworkStateSummary> {
        let root = self.root_proxy();
        let state: u32 = root.get_property("State").unwrap_or(0);
        let connectivity_code: u32 = root.get_property("Connectivity").unwrap_or(0);
        let active_connections = self.network_active_connections()?;
        let by_path = active_connections
            .iter()
            .map(|active| (active.path.as_str(), active))
            .collect::<HashMap<_, _>>();
        let summary_for = |path: Option<String>| {
            path.and_then(|path| by_path.get(path.as_str()).map(|active| (*active).clone()))
        };
        let primary_connection = summary_for(object_path_property(&root, "PrimaryConnection"));
        Ok(NetworkStateSummary {
            state,
            state_name: network_state_name(state),
            networking_enabled: root.get_property("NetworkingEnabled").unwrap_or(true),
            radios: self.radio_status()?,
            connectivity: self
                .with_portal_context(ConnectivityStatus::from_nm_code(connectivity_code)),
            connectivity_check_uri: nonempty_string(&root, "ConnectivityCheckUri"),
            connectivity_check_enabled: root
                .get_property("ConnectivityCheckEnabled")
                .unwrap_or(false),
            primary_connection_type: nonempty_string(&root, "PrimaryConnectionType").or_else(
                || {
                    primary_connection
                        .as_ref()
                        .map(|active| active.connection_type.clone())
                },
            ),
            primary_connection,
            activating_connection: summary_for(object_path_property(&root, "ActivatingConnection")),
            default4: active_connections
                .iter()
                .find(|active| active.default4)
                .map(|active| active.path.clone()),
            default6: active_connections
                .iter()
                .find(|active| active.default6)
                .map(|active| active.path.clone()),
        })
    }

    pub(crate) fn activate_network_profile(
        &self,
        selector: &ProfileSelector,
    ) -> Result<ProfileActivationResult> {
        let devices = self.network_devices()?;
        let active_connections = self.network_active_connections()?;
        let connections = self.network_connections_with(&devices, &active_connections)?;
        let profile = SelectionKind::Profile.select(
            connections,
            selector.uuid.as_deref(),
            selector.path.as_deref(),
            |profile| (&profile.uuid, &profile.path),
        )?;
        let device = activation_device(&profile, &devices, selector)?;
        let profile_path = object_path(&profile.path)?;
        super::profile_policy::validate_private_ca_paths(
            &self.connection_settings(&profile_path)?,
            ErrorOperation::Connect,
        )?;
        let device_path = object_path(device.as_deref().unwrap_or("/"))?;
        let specific_object = object_path("/")?;
        tracing::info!(
            profile = %profile.path,
            uuid = %profile.uuid,
            connection_type = %profile.connection_type,
            device = device.as_deref().unwrap_or("any"),
            "activating saved NetworkManager profile"
        );
        let active_path: OwnedObjectPath = self
            .root_proxy()
            .call(
                "ActivateConnection",
                &(profile_path, device_path, specific_object),
            )
            .with_context(|| format!("ActivateConnection for profile {}", profile.id))?;
        let active = self.active_connection_summary(&active_path)?;
        let state = active.as_ref().map(|active| active.state).unwrap_or(1);
        Ok(ProfileActivationResult {
            status: if state == 2 {
                ActivateStatus::Activated
            } else {
                ActivateStatus::Activating
            },
            message: format!("Activating saved profile {}", profile.id),
            profile_path: profile.path,
            id: profile.id,
            uuid: profile.uuid,
            connection_type: profile.connection_type,
            type_name: profile.type_name,
            active_connection: Some(active_path.to_string()),
            device: active
                .and_then(|active| active.devices.into_iter().next())
                .or(device),
            state,
            state_name: active_connection_state_name(state),
        })
    }

    pub(crate) fn deactivate_network_connection(
        &self,
        selector: &ActiveConnectionSelector,
    ) -> Result<NetworkDeactivateResult> {
        let active_connections = self.network_active_connections()?;
        let active = SelectionKind::Active.select(
            active_connections,
            selector.uuid.as_deref(),
            selector.path.as_deref(),
            |active| (&active.uuid, &active.path),
        )?;
        let path = object_path(&active.path)?;
        tracing::info!(active = %active.path, id = %active.id, "deactivating NetworkManager connection");
        let ended = self
            .deactivate(&path)
            .with_context(|| format!("DeactivateConnection for {}", active.id))?;
        if !ended {
            // The same as when it is asked a moment later.
            let message = format!("{} had ended already", active.id);
            return Err(DomainError::not_found(ErrorOperation::Disconnect, message).into());
        }
        Ok(NetworkDeactivateResult {
            status: DeactivateStatus::Deactivated,
            message: format!("Deactivated {}", active.id),
            path: active.path,
            id: active.id,
            uuid: active.uuid,
            connection_type: active.connection_type,
        })
    }

    fn network_connections_with(
        &self,
        devices: &[NetworkDeviceSummary],
        active_connections: &[ActiveConnectionSummary],
    ) -> Result<Vec<NetworkConnectionSummary>> {
        let active_by_profile = active_connections
            .iter()
            .filter_map(|active| Some((active.profile_path.as_deref()?, active.path.as_str())))
            .collect::<HashMap<_, _>>();
        let available_by_profile = available_devices_by_profile(devices);
        let connection_paths: Vec<OwnedObjectPath> = self
            .settings_proxy()
            .call("ListConnections", &())
            .context("ListConnections for network inventory")?;
        connection_paths
            .iter()
            .filter_map(|path| {
                self.network_connection_summary(path, &available_by_profile, &active_by_profile)
                    .transpose()
            })
            .collect()
    }

    fn network_device_summary(&self, path: &OwnedObjectPath) -> Result<NetworkDeviceSummary> {
        let device = self.proxy_path(path, DEVICE_IFACE)?;
        let device_type = device.get_property("DeviceType").unwrap_or(0);
        let state = device.get_property("State").unwrap_or(0);
        let state_reason: (u32, u32) = device.get_property("StateReason").unwrap_or((state, 0));
        Ok(NetworkDeviceSummary {
            path: path.to_string(),
            interface: device.get_property("Interface").unwrap_or_default(),
            ip_interface: nonempty_string(&device, "IpInterface"),
            device_type,
            type_name: device_type_name(device_type),
            state,
            state_name: device_state_name(state),
            state_reason: device_state_reason(state_reason.1),
            managed: device.get_property("Managed").unwrap_or(false),
            autoconnect: device.get_property("Autoconnect").unwrap_or(false),
            driver: nonempty_string(&device, "Driver"),
            firmware_version: nonempty_string(&device, "FirmwareVersion"),
            hw_address: nonempty_string(&device, "HwAddress"),
            mtu: device.get_property("Mtu").ok().filter(|mtu| *mtu > 0),
            carrier: self.device_carrier(path, device_type),
            speed_mbps: self.device_speed_mbps(path, device_type),
            active_connection: object_path_property(&device, "ActiveConnection"),
            available_connections: object_path_list_property(&device, "AvailableConnections"),
        })
    }

    /// Wired-style link presence, read from the device's typed sub-interface.
    fn device_carrier(&self, path: &OwnedObjectPath, device_type: u32) -> Option<bool> {
        let interface = wired_interface(device_type)?;
        self.proxy(path.as_str(), interface)
            .ok()?
            .get_property("Carrier")
            .ok()
    }

    fn device_speed_mbps(&self, path: &OwnedObjectPath, device_type: u32) -> Option<u32> {
        let interface = wired_interface(device_type)?;
        self.proxy(path.as_str(), interface)
            .ok()?
            .get_property::<u32>("Speed")
            .ok()
            .filter(|speed| *speed > 0)
    }

    pub(super) fn active_connection_summary(
        &self,
        path: &OwnedObjectPath,
    ) -> Result<Option<ActiveConnectionSummary>> {
        if path.as_str() == "/" {
            return Ok(None);
        }
        let active = self.proxy_path(path, ACTIVE_CONNECTION_IFACE)?;
        let id = active.get_property::<String>("Id").unwrap_or_default();
        let uuid = active.get_property::<String>("Uuid").unwrap_or_default();
        if id.is_empty() && uuid.is_empty() {
            return Ok(None);
        }
        let state = active.get_property("State").unwrap_or(0);
        Ok(Some(ActiveConnectionSummary {
            path: path.to_string(),
            id,
            uuid,
            connection_type: active.get_property("Type").unwrap_or_default(),
            state,
            state_name: active_connection_state_name(state),
            state_flags: active.get_property("StateFlags").unwrap_or(0),
            vpn: active.get_property("Vpn").unwrap_or(false),
            default4: active.get_property("Default").unwrap_or(false),
            default6: active.get_property("Default6").unwrap_or(false),
            profile_path: object_path_property(&active, "Connection"),
            specific_object: object_path_property(&active, "SpecificObject"),
            devices: object_path_list_property(&active, "Devices"),
        }))
    }

    fn network_connection_summary(
        &self,
        path: &OwnedObjectPath,
        available_by_profile: &HashMap<&str, Vec<&str>>,
        active_by_profile: &HashMap<&str, &str>,
    ) -> Result<Option<NetworkConnectionSummary>> {
        let Some(settings) = self.connection_settings_if_present(path)? else {
            return Ok(None);
        };
        let Some(connection) = settings.get("connection") else {
            return Ok(None);
        };
        let id = setting_string(connection, "id").unwrap_or_default();
        let uuid = setting_string(connection, "uuid").unwrap_or_default();
        let connection_type = setting_string(connection, "type").unwrap_or_default();
        if id.is_empty() || uuid.is_empty() || connection_type.is_empty() {
            return Ok(None);
        }
        Ok(Some(NetworkConnectionSummary {
            path: path.to_string(),
            id,
            uuid,
            type_name: connection_type_name(&connection_type),
            connection_type,
            autoconnect: setting(connection, "autoconnect").unwrap_or(true),
            autoconnect_priority: setting(connection, "autoconnect-priority").unwrap_or(0),
            timestamp_ms: setting::<u64>(connection, "timestamp")
                .map(|seconds| seconds.saturating_mul(1000)),
            interface_name: setting_string(connection, "interface-name").filter(|v| !v.is_empty()),
            permissions: setting_strings(connection, "permissions"),
            available_devices: available_by_profile
                .get(path.as_str())
                .into_iter()
                .flatten()
                .map(|path| (*path).to_string())
                .collect(),
            active_connection: active_by_profile
                .get(path.as_str())
                .map(|value| (*value).to_string()),
        }))
    }
}

fn activation_device(
    profile: &NetworkConnectionSummary,
    devices: &[NetworkDeviceSummary],
    selector: &ProfileSelector,
) -> Result<Option<String>> {
    let Some(requested) = selector.device.as_deref() else {
        return Ok(profile.available_devices.first().cloned());
    };
    devices
        .iter()
        .find(|device| device.path == requested || device.interface == requested)
        .map(|device| Some(device.path.clone()))
        .ok_or_else(|| {
            DomainError::not_found(ErrorOperation::Connect, "requested device does not exist")
                .with_detail("device", requested)
                .into()
        })
}

fn object_path(value: &str) -> Result<OwnedObjectPath> {
    OwnedObjectPath::try_from(value.to_string())
        .with_context(|| format!("parse NetworkManager object path {value}"))
}

fn available_devices_by_profile(devices: &[NetworkDeviceSummary]) -> HashMap<&str, Vec<&str>> {
    let mut result = HashMap::<&str, Vec<&str>>::new();
    for device in devices {
        for profile in &device.available_connections {
            result
                .entry(profile.as_str())
                .or_default()
                .push(device.path.as_str());
        }
    }
    result
}

fn object_path_property(proxy: &crate::sync_dbus::Proxy<'_>, name: &str) -> Option<String> {
    proxy
        .get_property::<OwnedObjectPath>(name)
        .ok()
        .filter(|path| path.as_str() != "/")
        .map(|path| path.to_string())
}

fn object_path_list_property(proxy: &crate::sync_dbus::Proxy<'_>, name: &str) -> Vec<String> {
    proxy
        .get_property::<Vec<OwnedObjectPath>>(name)
        .unwrap_or_default()
        .into_iter()
        .filter(|path| path.as_str() != "/")
        .map(|path| path.to_string())
        .collect()
}

/// NetworkManager exposes carrier/speed on the type-specific device interface.
fn wired_interface(device_type: u32) -> Option<&'static str> {
    match device_type {
        1 => Some("org.freedesktop.NetworkManager.Device.Wired"),
        13 => Some("org.freedesktop.NetworkManager.Device.Bridge"),
        10 => Some("org.freedesktop.NetworkManager.Device.Bond"),
        15 => Some("org.freedesktop.NetworkManager.Device.Team"),
        11 => Some("org.freedesktop.NetworkManager.Device.Vlan"),
        _ => None,
    }
}

fn device_type_name(value: u32) -> DeviceKind {
    match value {
        1 => DeviceKind::Ethernet,
        2 => DeviceKind::Wifi,
        5 => DeviceKind::Bluetooth,
        8 => DeviceKind::Modem,
        10 => DeviceKind::Bond,
        11 => DeviceKind::Vlan,
        13 => DeviceKind::Bridge,
        14 => DeviceKind::Generic,
        15 => DeviceKind::Team,
        16 => DeviceKind::Tun,
        17 => DeviceKind::IpTunnel,
        18 => DeviceKind::Macvlan,
        19 => DeviceKind::Vxlan,
        20 => DeviceKind::Veth,
        21 => DeviceKind::Macsec,
        22 => DeviceKind::Dummy,
        23 => DeviceKind::Ppp,
        24 => DeviceKind::OvsInterface,
        25 => DeviceKind::OvsPort,
        26 => DeviceKind::OvsBridge,
        27 => DeviceKind::Wpan,
        28 => DeviceKind::SixLowpan,
        29 => DeviceKind::Wireguard,
        30 => DeviceKind::WifiP2p,
        31 => DeviceKind::Vrf,
        32 => DeviceKind::Loopback,
        33 => DeviceKind::Hsr,
        34 => DeviceKind::Ipvlan,
        35 => DeviceKind::Geneve,
        _ => DeviceKind::Unknown,
    }
}

fn connection_type_name(value: &str) -> ConnectionKind {
    match value {
        "802-3-ethernet" => ConnectionKind::Ethernet,
        "802-11-wireless" => ConnectionKind::Wifi,
        "bluetooth" => ConnectionKind::Bluetooth,
        "gsm" | "cdma" => ConnectionKind::Cellular,
        "vpn" => ConnectionKind::Vpn,
        "wireguard" => ConnectionKind::Wireguard,
        "bond" => ConnectionKind::Bond,
        "bridge" => ConnectionKind::Bridge,
        "vlan" => ConnectionKind::Vlan,
        "team" => ConnectionKind::Team,
        "tun" => ConnectionKind::Tun,
        "loopback" => ConnectionKind::Loopback,
        _ => ConnectionKind::Other,
    }
}

fn network_state_name(value: u32) -> NetworkManagerState {
    match value {
        10 => NetworkManagerState::Asleep,
        20 => NetworkManagerState::Disconnected,
        30 => NetworkManagerState::Disconnecting,
        40 => NetworkManagerState::Connecting,
        50 => NetworkManagerState::ConnectedLocal,
        60 => NetworkManagerState::ConnectedSite,
        70 => NetworkManagerState::ConnectedGlobal,
        _ => NetworkManagerState::Unknown,
    }
}

pub(super) fn device_state_name(value: u32) -> DeviceState {
    match value {
        10 => DeviceState::Unmanaged,
        20 => DeviceState::Unavailable,
        30 => DeviceState::Disconnected,
        40 => DeviceState::Prepare,
        50 => DeviceState::Config,
        60 => DeviceState::NeedAuth,
        70 => DeviceState::IpConfig,
        80 => DeviceState::IpCheck,
        90 => DeviceState::Secondaries,
        100 => DeviceState::Activated,
        110 => DeviceState::Deactivating,
        120 => DeviceState::Failed,
        _ => DeviceState::Unknown,
    }
}

pub(super) fn active_connection_state_name(value: u32) -> ActiveState {
    match value {
        1 => ActiveState::Activating,
        2 => ActiveState::Activated,
        3 => ActiveState::Deactivating,
        4 => ActiveState::Deactivated,
        _ => ActiveState::Unknown,
    }
}

#[cfg(test)]
#[test]
fn the_words_for_the_numbers_of_networkmanager_are_the_frozen_ones() {
    use crate::test_support::same_codes;
    same_codes("codes NetworkManagerState", |it| {
        network_state_name(it).to_string()
    });
    same_codes("codes DeviceState", |it| device_state_name(it).to_string());
    same_codes("codes ActiveState", |it| {
        active_connection_state_name(it).to_string()
    });
    same_codes("codes DeviceKind", |it| device_type_name(it).to_string());
    let mut kinds = 0;
    for (name, kind) in crate::test_support::known_words("codes ConnectionKind") {
        assert_eq!(connection_type_name(name).as_str(), kind, "{name}");
        kinds += 1;
    }
    assert!(kinds > 10);
}
