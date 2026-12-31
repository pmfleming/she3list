//! The methods and streams of the socket, as `nm-api` declares them, and what the daemon
//! alone knows of a method.
pub(crate) use nm_api::{
    methods::Method,
    registry::{Stream, StreamDelivery, contract_registry, markdown_reference},
};

use crate::error::ErrorOperation;

pub(crate) trait MethodExt {
    /// What the daemon is doing for it, as a refusal says.
    fn operation(self) -> ErrorOperation;
}

impl MethodExt for Method {
    fn operation(self) -> ErrorOperation {
        match self {
            Self::WifiStatus
            | Self::WifiSetEnabled
            | Self::RadioSetWwanEnabled
            | Self::RadioSetAirplaneMode
            | Self::OperationStatus => ErrorOperation::Status,
            Self::NetworkConnectivity
            | Self::NetworkPortalPrepare
            | Self::NetworkPortalClaim
            | Self::NetworkPortalComplete => ErrorOperation::Connectivity,
            Self::NetworkInventory
            | Self::NetworkDevices
            | Self::NetworkConnections
            | Self::NetworkState => ErrorOperation::Inventory,
            Self::NetworkActivateProfile | Self::WifiConnectTarget => ErrorOperation::Connect,
            Self::NetworkDeactivate | Self::WifiDisconnect => ErrorOperation::Disconnect,
            Self::NetworkStatisticsWatch => ErrorOperation::Statistics,
            Self::HotspotCapabilities
            | Self::HotspotStatus
            | Self::HotspotStart
            | Self::HotspotStop => ErrorOperation::HotspotOperation,
            Self::VpnList | Self::VpnStatus | Self::VpnConnect | Self::VpnDisconnect => {
                ErrorOperation::VpnOperation
            }
            Self::WifiQrParse | Self::WifiQrRender | Self::WifiQrConnect => {
                ErrorOperation::QrOperation
            }
            Self::WifiNetworks => ErrorOperation::Networks,
            Self::WifiBandStatus | Self::WifiBandSet => ErrorOperation::BandOperation,
            Self::WifiSaved | Self::WifiProfileOperation => ErrorOperation::ProfileOperation,
            Self::WifiScan => ErrorOperation::Scan,
            Self::WifiSecretCapabilities | Self::WifiSecretProvide => {
                ErrorOperation::SecretOperation
            }
            Self::DiscoveryServices => ErrorOperation::Discovery,
            Self::DaemonLogs => ErrorOperation::Logs,
        }
    }
}
