//! Services of the local network, as systemd-resolved finds them by DNS-SD.
use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::params::AddressFamily;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscoverySnapshot {
    /// Always `systemd-resolved`.
    pub source: Cow<'static, str>,
    pub service_type: String,
    /// Always `local`.
    pub domain: Cow<'static, str>,
    pub instance: Option<String>,
    pub interface_index: i32,
    pub family: AddressFamily,
    pub response_flags: u64,
    pub services: Vec<DiscoveredService>,
    /// Instances that were listed and could not be resolved, in words.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscoveredService {
    pub instance: String,
    pub service_type: String,
    pub domain: String,
    pub hostname: String,
    pub canonical_hostname: String,
    pub port: u16,
    pub priority: u16,
    pub weight: u16,
    pub addresses: Vec<DiscoveryAddress>,
    pub txt: Vec<DiscoveryTxtRecord>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscoveryAddress {
    pub interface_index: i32,
    /// `ipv4`, `ipv6` or `unknown`.
    pub family: Cow<'static, str>,
    pub address: String,
    pub raw_hex: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscoveryTxtRecord {
    pub key: Option<String>,
    pub value: Option<String>,
    pub raw_hex: String,
}
