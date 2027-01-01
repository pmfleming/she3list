//! A table with a state to watch, and nothing that can be refused.
use serde::{Deserialize, Serialize};

/// The whole state. Every event has all of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lamp {
    pub on: bool,
    pub percent: u8,
    /// Until it goes off by itself.
    pub seconds_left: Option<u32>,
}

fn lamp() -> Lamp {
    Lamp {
        on: true,
        percent: 80,
        seconds_left: Some(600),
    }
}

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [crate::SampleDaemon];
    table: 0;
    methods {
        Get { name: "lamp.get", params: (), result: Lamp, handler: get, example: (), }
        Set { name: "lamp.set", params: Lamp, result: (), handler: set, example: lamp(), }
    }
    streams {
        Changed { name: "lamp.changed", state: Lamp, handler: changed, example: lamp(), }
    }
}
