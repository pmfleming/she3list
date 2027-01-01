use std::path::PathBuf;

use clap::{
    ArgAction, Args, CommandFactory, Parser, Subcommand,
    builder::{PossibleValue, PossibleValuesParser, TypedValueParser},
};
use nm_api::params::LogLevel;
use serde::de::DeserializeOwned;

use crate::model::{Bssid, HotspotSecurity, InterfaceName, NmObjectPath, WepKeyType, WifiBand};

/// Reads a word of the wire, and lists the words that there are.
fn word<T: DeserializeOwned + Clone + Send + Sync + 'static>(
    words: impl IntoIterator<Item = impl Into<PossibleValue>>,
) -> impl TypedValueParser<Value = T> {
    PossibleValuesParser::new(
        words
            .into_iter()
            .map(Into::into)
            .collect::<Vec<PossibleValue>>(),
    )
    .try_map(|word| serde_json::from_value(serde_json::Value::String(word)))
}

fn hotspot_security() -> impl TypedValueParser<Value = HotspotSecurity> {
    word([
        PossibleValue::new("wpa-psk").help("WPA2-Personal; the widest-compatibility secure option"),
        PossibleValue::new("sae").help("WPA3-Personal"),
    ])
}

fn wifi_band() -> impl TypedValueParser<Value = WifiBand> {
    word(["auto", "2.4", "5", "6"])
}

fn log_level() -> impl TypedValueParser<Value = LogLevel> {
    word(["error", "warn", "info", "debug", "trace"])
}

fn wep_key_type() -> impl TypedValueParser<Value = WepKeyType> {
    word(["key", "phrase"])
}

#[derive(Parser)]
#[command(name = "nm-daemon")]
#[command(about = "NetworkManager JSON/JSONL API adapter and user D-Bus service")]
pub struct Cli {
    /// Increase stderr logging verbosity (-v info, -vv debug). Detailed logs always go to the log file.
    #[arg(short, long, global = true, action = ArgAction::Count)]
    pub verbose: u8,
    /// Write detailed logs to this file. By default the daemon stores them in its log database
    /// (see `debug logs`) and other commands use $XDG_RUNTIME_DIR/nm-daemon/nm-daemon.log.
    #[arg(long, global = true)]
    pub log_file: Option<PathBuf>,
    /// Bypass the user D-Bus service and run the command implementation in this process.
    #[arg(long, global = true)]
    pub direct: bool,
    #[command(subcommand)]
    pub command: Command,
}

impl Cli {
    /// Reads the arguments of this process, or ends it with a refusal.
    #[must_use]
    pub fn of_this_process() -> Self {
        Self::try_parse().unwrap_or_else(|error| unsaid(error).exit())
    }
}

/// The refusal names the option and the kind of fault, and nothing that was given: a password in
/// the wrong place would get into the log of whoever called. It is made anew, because the error
/// of a type, which quotes what it could not read, cannot be taken out of the old one.
fn unsaid(error: clap::Error) -> clap::Error {
    use clap::error::{ContextKind, ContextValue, ErrorKind};
    if error.context().next().is_none() {
        return error; // The help or the version.
    }
    let mut quiet = clap::Error::new(error.kind()).with_cmd(&Cli::command());
    for (kind, value) in error.context() {
        let value = match (error.kind(), kind, value) {
            (ErrorKind::UnknownArgument, ContextKind::InvalidArg, _)
            | (ErrorKind::InvalidSubcommand, ContextKind::InvalidSubcommand, _)
            // "To pass '…' as a value, use '-- …'".
            | (_, ContextKind::Suggested, _) => continue,
            // An empty one says that there was none.
            (_, ContextKind::InvalidValue, ContextValue::String(value)) if !value.is_empty() => {
                ContextValue::String("…".to_owned())
            }
            _ => value.clone(),
        };
        quiet.insert(kind, value);
    }
    quiet
}

#[derive(Subcommand)]
pub enum Command {
    /// Run the long-lived user D-Bus service.
    Daemon,
    /// Run a long-lived JSON Lines client session for graphical frontends.
    Client,
    /// Wi-Fi NetworkManager API operations.
    Wifi {
        #[command(subcommand)]
        command: WifiCommand,
    },
    /// NetworkManager-wide API operations.
    Network {
        #[command(subcommand)]
        command: NetworkCommand,
    },
    /// VPN and WireGuard operations.
    Vpn {
        #[command(subcommand)]
        command: VpnCommand,
    },
    /// Wi-Fi hotspot lifecycle operations.
    Hotspot {
        #[command(subcommand)]
        command: HotspotCommand,
    },
    /// Debug and unstable development probes.
    Debug {
        #[command(subcommand)]
        command: DebugCommand,
    },
}

#[derive(Subcommand)]
pub enum WifiCommand {
    /// List visible Wi-Fi networks enriched with saved-profile matches and capabilities.
    Networks(ListOptions),
    /// Request a one-shot scan, wait for completion, then emit an nm-api JSON response.
    Scan(ScanOptions),
    /// Connect to an SSID using NetworkManager D-Bus.
    Connect(ConnectOptions),
    /// Connect to an exact JSON target request read from stdin.
    ConnectTarget(ConnectTargetOptions),
    /// List saved Wi-Fi NetworkManager profiles.
    Saved,
    /// Manage a saved Wi-Fi NetworkManager profile by D-Bus object path.
    Profile {
        #[command(subcommand)]
        command: ProfileCommand,
    },
    /// Show active Wi-Fi status and connection details.
    Status,
    /// Disconnect the active Wi-Fi connection, if any.
    Disconnect,
}

#[derive(Subcommand)]
pub enum NetworkCommand {
    /// Check NetworkManager connectivity state.
    Connectivity,
    /// Show overall NetworkManager state, radios, connectivity, and primary connection.
    Status,
    /// List every NetworkManager device with type, state, and availability.
    Devices,
    /// List saved NetworkManager profiles of every connection type.
    Connections,
    /// Show devices, saved profiles, and active connections in one snapshot.
    Inventory,
    /// Activate a saved profile of any connection type.
    Activate(ActivateOptions),
    /// Deactivate an active connection.
    Deactivate(DeactivateOptions),
}

#[derive(Clone, Args)]
pub struct ActivateOptions {
    /// Saved-profile UUID, from `nm-daemon network connections`.
    #[arg(long, required_unless_present = "path")]
    pub uuid: Option<String>,
    /// NetworkManager settings object path, from `nm-daemon network connections`.
    #[arg(long)]
    pub path: Option<NmObjectPath>,
    /// Device object path or interface name to activate the profile on.
    #[arg(long)]
    pub device: Option<String>,
}

#[derive(Clone, Args)]
pub struct DeactivateOptions {
    /// Active-connection object path, from `nm-daemon network inventory`.
    #[arg(long, required_unless_present = "uuid")]
    pub path: Option<NmObjectPath>,
    /// Profile UUID of the active connection to deactivate.
    #[arg(long)]
    pub uuid: Option<String>,
}

#[derive(Subcommand)]
pub enum VpnCommand {
    /// List saved VPN and WireGuard profiles.
    List,
    /// Show active VPN and WireGuard connections.
    Status,
    /// Activate a saved VPN or WireGuard profile.
    Connect(VpnConnectOptions),
    /// Deactivate an active VPN or WireGuard connection.
    Disconnect(VpnSelectOptions),
}

#[derive(Clone, Args)]
pub struct VpnConnectOptions {
    /// Saved-profile UUID, from `nm-daemon vpn list`.
    #[arg(long, required_unless_present = "path")]
    pub uuid: Option<String>,
    /// NetworkManager settings object path, from `nm-daemon vpn list`.
    #[arg(long)]
    pub path: Option<NmObjectPath>,
    /// Seconds to wait for the VPN plugin to report a terminal state.
    #[arg(long, default_value_t = 45)]
    pub timeout: u64,
}

#[derive(Clone, Args)]
pub struct VpnSelectOptions {
    /// Active profile UUID. Omit to disconnect the only active VPN.
    #[arg(long)]
    pub uuid: Option<String>,
    /// Active-connection or settings object path.
    #[arg(long)]
    pub path: Option<NmObjectPath>,
}

#[derive(Subcommand)]
pub enum HotspotCommand {
    /// Report whether a Wi-Fi hotspot can be started, and why not when it cannot.
    Capabilities,
    /// Report the running Wi-Fi hotspot, if any.
    Status,
    /// Start a volatile Wi-Fi hotspot.
    Start(HotspotStartOptions),
    /// Stop the running Wi-Fi hotspot.
    Stop,
}

#[derive(Clone, Args)]
pub struct HotspotStartOptions {
    /// Hotspot SSID. Defaults to a hostname-derived name.
    #[arg(long)]
    pub ssid: Option<String>,
    /// Read the hotspot passphrase from the first line of stdin. A secure random
    /// passphrase is generated when omitted.
    #[arg(long)]
    pub passphrase_stdin: bool,
    /// Hotspot security. WEP and ad-hoc fallbacks are intentionally unsupported.
    #[arg(long, default_value = "wpa-psk", value_parser = hotspot_security())]
    pub security: HotspotSecurity,
    /// Restrict the hotspot to a band.
    #[arg(long, default_value = "auto", value_parser = wifi_band())]
    pub band: WifiBand,
    /// Restrict the hotspot to a channel.
    #[arg(long)]
    pub channel: Option<u32>,
    /// Do not broadcast the SSID.
    #[arg(long)]
    pub hidden: bool,
    /// Wi-Fi device object path or interface name to host the hotspot.
    #[arg(long)]
    pub device: Option<String>,
}

#[derive(Subcommand)]
pub enum DebugCommand {
    /// Compare nm-daemon's active/cached Wi-Fi data with nmcli.
    Diagnose {
        /// Emit JSON instead of debug text.
        #[arg(long)]
        json: bool,
    },
    /// Print the combined Shelllist contract fixture.
    ContractFixture,
    /// Print per-method contract fixtures for API/schema checks.
    ContractFixtures,
    /// Print the canonical D-Bus method and stream registry.
    ProtocolRegistry,
    /// Ask the running daemon for its log, oldest record first.
    Logs(LogsOptions),
}

#[derive(Clone, Args)]
pub struct LogsOptions {
    /// Only the last this many minutes.
    #[arg(long, value_name = "MINUTES")]
    pub since: Option<u32>,
    /// This level and anything more severe.
    #[arg(long, value_parser = log_level(), default_value = "debug")]
    pub level: LogLevel,
    /// Only records whose source, message or fields contain this text, ignoring case.
    #[arg(long, value_name = "TEXT")]
    pub grep: Option<String>,
    /// At most this many of the newest matches.
    #[arg(long, default_value_t = 500)]
    pub limit: u32,
    /// Keep printing new records until interrupted. When the daemon stops, wait for it to
    /// start again and carry on from there.
    #[arg(long)]
    pub follow: bool,
    /// One JSON object per line.
    #[arg(long)]
    pub json: bool,
}

#[derive(Clone, Args)]
pub struct ListOptions {
    /// Use the latest cached live-scan snapshot if available.
    #[arg(long)]
    pub cached: bool,
    /// Refresh a missing or stale scan cache after returning available results.
    #[arg(long)]
    pub refresh_cache: bool,
    /// Background scan timeout in seconds when --refresh-cache schedules a scan.
    #[arg(long, default_value_t = 20)]
    pub refresh_timeout: u64,
}

#[derive(Clone, Args)]
pub struct ScanOptions {
    /// Scan completion timeout in seconds.
    #[arg(long, default_value_t = 20)]
    pub timeout: u64,
    /// Return an error instead of printing cached results when scan fails.
    #[arg(long)]
    pub strict: bool,
    /// Write latest snapshot/status files under $XDG_RUNTIME_DIR/nm-daemon.
    #[arg(long)]
    pub cache: bool,
    /// Suppress the access-point JSON response (intended for cache refresh timers).
    #[arg(long)]
    pub quiet: bool,
    /// Restrict scan to a Wi-Fi interface.
    #[arg(long)]
    pub ifname: Option<InterfaceName>,
    /// Request a targeted scan for an SSID. May be repeated.
    #[arg(long = "ssid")]
    pub ssids: Vec<String>,
}

#[derive(Clone, Args)]
pub struct ConnectOptions {
    /// SSID to connect to.
    pub ssid: String,
    /// Read the Wi-Fi password from the first line of stdin.
    #[arg(long)]
    pub password_stdin: bool,
    /// Restrict connection to a visible BSSID.
    #[arg(long)]
    pub bssid: Option<Bssid>,
    /// Treat the SSID as hidden and request a targeted scan before connecting.
    #[arg(long)]
    pub hidden: bool,
    /// Key-management/security hint for hidden or ambiguous targets: open, owe, wpa-psk, sae, wep, wpa-eap.
    #[arg(long)]
    pub key_mgmt: Option<String>,
    /// Interpret password as a WEP key or WEP passphrase.
    #[arg(long, value_parser = wep_key_type())]
    pub wep_key_type: Option<WepKeyType>,
}

#[derive(Clone, Args)]
pub struct ConnectTargetOptions {
    /// Interpret password as a WEP key or WEP passphrase.
    #[arg(long, value_parser = wep_key_type())]
    pub wep_key_type: Option<WepKeyType>,
}

#[derive(Subcommand)]
pub enum ProfileCommand {
    /// Delete/forget a saved Wi-Fi profile.
    Delete {
        /// NetworkManager settings object path, from `nm-daemon wifi saved`.
        path: NmObjectPath,
    },
    /// Enable or disable autoconnect for a saved Wi-Fi profile.
    Autoconnect {
        /// NetworkManager settings object path, from `nm-daemon wifi saved`.
        path: NmObjectPath,
        /// true to enable autoconnect, false to disable it.
        #[arg(action = ArgAction::Set)]
        enabled: bool,
    },
    /// Enable or disable Cast device discovery on this network.
    Casting {
        /// NetworkManager settings object path, from `nm-daemon wifi saved`.
        path: NmObjectPath,
        /// true permits resolve-only mDNS discovery, false disables mDNS on the profile.
        #[arg(action = ArgAction::Set)]
        enabled: bool,
    },
    /// Set per-profile Wi-Fi MAC privacy.
    MacRandomization {
        /// NetworkManager settings object path, from `nm-daemon wifi saved`.
        path: NmObjectPath,
        /// true uses a stable randomized MAC, false uses the device's permanent MAC.
        #[arg(action = ArgAction::Set)]
        randomized: bool,
    },
    /// Build a standard Wi-Fi QR payload for a shareable saved profile.
    Share {
        /// NetworkManager settings object path, from `nm-daemon wifi saved`.
        path: NmObjectPath,
    },
    /// Enable or disable sending this device's hostname through DHCP for a saved profile.
    SendHostname {
        /// NetworkManager settings object path, from `nm-daemon wifi saved`.
        path: NmObjectPath,
        /// true to send hostname, false to keep device name private.
        #[arg(action = ArgAction::Set)]
        enabled: bool,
    },
}
