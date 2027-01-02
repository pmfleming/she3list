//! Optional BlueZ Device1 diagnostics. No reconnection decisions or durable state.
use std::collections::HashMap;

use bluer::Address;

use bt_api::model::{DeviceDisconnect, DisconnectReason};

pub(super) type Report = (String, Address, DeviceDisconnect);
const MAX_HISTORY: usize = 256;

#[derive(Default)]
pub(super) struct History(HashMap<(String, Address), DeviceDisconnect>);

impl History {
    pub fn record(&mut self, adapter: String, address: Address, report: DeviceDisconnect) {
        let key = (adapter, address);
        if !self.0.contains_key(&key) && self.0.len() >= MAX_HISTORY {
            let oldest = self
                .0
                .iter()
                .min_by_key(|(_, report)| report.observed_at_ms)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                self.0.remove(&oldest);
            }
        }
        self.0.insert(key, report);
    }

    pub fn get(&self, adapter: &str, address: Address) -> Option<DeviceDisconnect> {
        self.0.get(&(adapter.to_owned(), address)).cloned()
    }

    pub fn remove(&mut self, adapter: &str, address: Option<Address>) {
        self.0.retain(|(name, peer), _| {
            name != adapter || address.is_some_and(|address| address != *peer)
        });
    }
}

pub(super) fn report(reason: &str, message: &str) -> DeviceDisconnect {
    let reason = match reason {
        "org.bluez.Reason.Timeout" => DisconnectReason::Timeout,
        "org.bluez.Reason.Local" => DisconnectReason::Local,
        "org.bluez.Reason.Remote" => DisconnectReason::Remote,
        "org.bluez.Reason.Authentication" => DisconnectReason::Authentication,
        "org.bluez.Reason.Suspend" => DisconnectReason::Suspend,
        _ => DisconnectReason::Unknown,
    };
    DeviceDisconnect {
        reason,
        message: crate::presentation::remote_text(message, 256),
        observed_at_ms: crate::time::unix_time_ms(),
    }
}
