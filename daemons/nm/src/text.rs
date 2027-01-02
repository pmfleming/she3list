//! What the commands print, in plain text and for people. Programs ask the socket.
use std::fmt::{self, Display, Write as _};

use nm_api::model::{
    AccessPoint, ActiveConnectionSummary, ConnectResult, ConnectivityStatus, DisconnectResult,
    HotspotCapabilities, HotspotStartResult, HotspotStatus, HotspotStopResult,
    HotspotUnavailableReason, IpStatus, NetworkConnectionSummary, NetworkDeactivateResult,
    NetworkDeviceSummary, NetworkEntry, NetworkInventory, NetworkStateSummary,
    ProfileActivationResult, SavedWifiConnection, SecurityClass, VpnActivationResult,
    VpnActiveStatus, VpnDisconnectResult, VpnProfileSummary, VpnStatus, WifiBand, WifiSharePayload,
    WifiStatus,
};
use nm_api::refusals::{Failure, NoLogs, NoOperation, Problem};
use nm_api::replies::{NetworksReply, Observed, ProfileReply};
use shelllist_daemon_core::socket::{Never, NotDone, Refused, Rule, Unknown};

/// The lines of an answer. Names come from networks and from whoever made a profile, so
/// nothing in them may move the cursor or begin a line.
#[derive(Default)]
pub(crate) struct Lines(String);

impl Lines {
    fn line(&mut self, text: impl Display) {
        let text = text.to_string();
        let safe = text
            .chars()
            .map(|it| if it.is_control() { '\u{fffd}' } else { it });
        self.0.extend(safe);
        self.0.push('\n');
    }

    fn field(&mut self, name: &str, value: impl Display) {
        self.line(format_args!("{name}: {value}"));
    }

    fn known(&mut self, name: &str, value: Option<impl Display>) {
        if let Some(value) = value {
            self.field(name, value);
        }
    }

    fn all<T: Text>(&mut self, items: &[T], none: &str) {
        for item in items {
            item.write(self);
        }
        if items.is_empty() {
            self.line(none);
        }
    }
}

/// A type that a command prints.
pub(crate) trait Text {
    fn write(&self, lines: &mut Lines);

    fn text(&self) -> String {
        let mut lines = Lines::default();
        self.write(&mut lines);
        lines.0
    }
}

const fn on(yes: bool) -> &'static str {
    if yes { "on" } else { "off" }
}

fn band(band: WifiBand) -> &'static str {
    match band {
        WifiBand::Auto => "any band",
        WifiBand::Ghz2_4 => "2.4 GHz",
        WifiBand::Ghz5 => "5 GHz",
        WifiBand::Ghz6 => "6 GHz",
    }
}

/// Words side by side, without those that are not there.
fn together(words: &[Option<String>]) -> String {
    let words: Vec<&str> = words.iter().flatten().map(String::as_str).collect();
    words.join("  ")
}

impl Text for NetworksReply {
    fn write(&self, lines: &mut Lines) {
        lines.all(&self.networks, "No networks in reach.");
        if self.snapshot.stale {
            lines.line(format_args!("Seen {} s ago.", self.snapshot.age_ms / 1000));
        }
    }
}

impl Text for NetworkEntry {
    fn write(&self, lines: &mut Lines) {
        let AccessPoint {
            ssid,
            active,
            strength,
            band,
            channel,
            security,
            bssid,
            device_iface,
            ..
        } = &self.access_point;
        let mark = if *active { '*' } else { ' ' };
        let name = if ssid.is_empty() { "(hidden)" } else { ssid };
        let security = match self.security_class {
            SecurityClass::Open => "open".to_owned(),
            _ => security.to_string(),
        };
        let more = together(&[
            self.primary_profile.as_ref().map(|_| "saved".to_owned()),
            (self.access_points.len() > 1)
                .then(|| format!("{} access points", self.access_points.len())),
        ]);
        let line = format!(
            "{mark} {name}  {strength} %  {band}, channel {channel}  {security}  {bssid}  {device_iface}  {more}"
        );
        lines.line(line.trim_end());
    }
}

impl Text for Observed {
    fn write(&self, lines: &mut Lines) {
        match self.status() {
            Some(status) => status.write(lines),
            None => lines.line("The state of Wi-Fi cannot be read."),
        }
    }
}

impl Text for WifiStatus {
    fn write(&self, lines: &mut Lines) {
        lines.field("Wi-Fi", on(self.enabled));
        if self.radios.airplane_mode {
            lines.field("Airplane mode", "on");
        }
        lines.known("Device", self.device_iface.as_ref());
        if !self.active {
            lines.line("Not connected.");
            return;
        }
        if let Some(point) = &self.access_point {
            lines.field("Network", &point.ssid);
            lines.field("Access point", &point.bssid);
            lines.field(
                "Signal",
                format_args!(
                    "{} %, {}, channel {}",
                    point.strength, point.band, point.channel
                ),
            );
            lines.field("Security", &point.security);
        }
        if let Some(profile) = &self.profile {
            lines.field("Profile", format_args!("{}  {}", profile.id, profile.path));
        }
        if let Some(reach) = &self.connectivity {
            lines.field("Internet", reach.state);
        }
        for (name, ip) in [("IPv4", &self.ip4), ("IPv6", &self.ip6)] {
            if let Some(ip) = ip {
                address(lines, name, ip);
            }
        }
    }
}

fn address(lines: &mut Lines, name: &str, ip: &IpStatus) {
    let addresses: Vec<_> = ip.addresses.iter().collect();
    for entry in addresses {
        lines.field(name, format_args!("{}/{}", entry.address, entry.prefix));
    }
    lines.known(&format!("{name} gateway"), ip.gateway.as_ref());
    if !ip.dns.is_empty() {
        lines.field(&format!("{name} DNS"), ip.dns.join(", "));
    }
}

impl Text for SavedWifiConnection {
    fn write(&self, lines: &mut Lines) {
        let more = together(&[
            (!self.autoconnect).then(|| "does not connect by itself".to_owned()),
            self.casting_enabled.then(|| "casting".to_owned()),
            self.privacy
                .randomized_mac
                .then(|| "random address".to_owned()),
            (!self.privacy.send_hostname).then(|| "host name not sent".to_owned()),
        ]);
        let line = format!("{}  {}  {}  {more}", self.ssid, self.id, self.path);
        lines.line(line.trim_end());
    }
}

impl Text for Vec<SavedWifiConnection> {
    fn write(&self, lines: &mut Lines) {
        lines.all(self, "No saved networks.");
    }
}

impl Text for ProfileReply {
    fn write(&self, lines: &mut Lines) {
        match self {
            Self::Share(payload) => payload.write(lines),
            Self::Done { message } => lines.line(message),
            Self::Forgotten(result) => lines.line(&result.message),
            // No command asks for these.
            Self::Details(details) => lines.line(&details.id),
            Self::Secret(secret) => lines.line(&secret.path),
        }
    }
}

impl Text for WifiSharePayload {
    /// With the password: it was asked for, to be given to somebody.
    fn write(&self, lines: &mut Lines) {
        lines.field("Network", &self.ssid);
        if let Some(payload) = &self.qr_payload {
            lines.field("QR text", payload.reveal_secret());
        }
        if let Some(password) = &self.password {
            lines.field("Password", password.reveal_secret());
        }
        lines.known("Cannot be shared", self.reason.as_ref());
    }
}

impl Text for ConnectResult {
    fn write(&self, lines: &mut Lines) {
        lines.line(&self.message);
        if self.suggest_open_portal {
            lines.line("The network wants a sign-in on its page first.");
        }
    }
}

impl Text for DisconnectResult {
    fn write(&self, lines: &mut Lines) {
        lines.line(&self.message);
    }
}

impl Text for ConnectivityStatus {
    fn write(&self, lines: &mut Lines) {
        lines.field("Internet", self.state);
        if !self.check_enabled {
            lines.line("NetworkManager does not check it.");
        }
        if let Some(primary) = &self.primary_connection {
            lines.field("Through", format_args!("{}  {}", primary.id, primary.uuid));
        }
    }
}

impl Text for NetworkStateSummary {
    fn write(&self, lines: &mut Lines) {
        lines.field("NetworkManager", self.state_name);
        lines.field("Networking", on(self.networking_enabled));
        lines.field("Wi-Fi", on(self.radios.wireless_enabled));
        lines.field("Mobile data", on(self.radios.wwan_enabled));
        lines.field("Airplane mode", on(self.radios.airplane_mode));
        self.connectivity.write(lines);
        let begun = self.activating_connection.as_ref();
        lines.known(
            "Connecting",
            begun.map(|it| format!("{}  {}", it.id, it.uuid)),
        );
    }
}

impl Text for NetworkDeviceSummary {
    fn write(&self, lines: &mut Lines) {
        let more = together(&[
            self.hw_address.clone(),
            self.speed_mbps.map(|speed| format!("{speed} Mbit/s")),
            (!self.managed).then(|| "not managed".to_owned()),
        ]);
        let line = format!(
            "{}  {}  {}  {}  {more}",
            self.interface, self.type_name, self.state_name, self.path
        );
        lines.line(line.trim_end());
    }
}

impl Text for Vec<NetworkDeviceSummary> {
    fn write(&self, lines: &mut Lines) {
        lines.all(self, "No devices.");
    }
}

impl Text for NetworkConnectionSummary {
    fn write(&self, lines: &mut Lines) {
        let mark = if self.active_connection.is_some() {
            '*'
        } else {
            ' '
        };
        lines.line(format_args!(
            "{mark} {}  {}  {}  {}",
            self.id, self.type_name, self.uuid, self.path
        ));
    }
}

impl Text for Vec<NetworkConnectionSummary> {
    fn write(&self, lines: &mut Lines) {
        lines.all(self, "No saved connections.");
    }
}

impl Text for ActiveConnectionSummary {
    fn write(&self, lines: &mut Lines) {
        lines.line(format_args!(
            "{}  {}  {}  {}",
            self.id, self.state_name, self.uuid, self.path
        ));
    }
}

impl Text for NetworkInventory {
    fn write(&self, lines: &mut Lines) {
        lines.field("Networking", on(self.networking_enabled));
        lines.line("Devices:");
        self.devices.write(lines);
        lines.line("Saved connections:");
        self.connections.write(lines);
        lines.line("Active connections:");
        lines.all(&self.active_connections, "No active connections.");
    }
}

impl Text for ProfileActivationResult {
    fn write(&self, lines: &mut Lines) {
        lines.line(&self.message);
        lines.known("Active connection", self.active_connection.as_ref());
    }
}

impl Text for NetworkDeactivateResult {
    fn write(&self, lines: &mut Lines) {
        lines.line(&self.message);
    }
}

impl Text for VpnProfileSummary {
    fn write(&self, lines: &mut Lines) {
        let mark = if self.active_connection.is_some() {
            '*'
        } else {
            ' '
        };
        let kind = self.plugin.as_deref().unwrap_or(self.type_name.as_str());
        lines.line(format_args!(
            "{mark} {}  {kind}  {}  {}",
            self.id, self.uuid, self.path
        ));
    }
}

impl Text for Vec<VpnProfileSummary> {
    fn write(&self, lines: &mut Lines) {
        lines.all(self, "No saved VPNs.");
    }
}

impl Text for VpnActiveStatus {
    fn write(&self, lines: &mut Lines) {
        let state = self
            .vpn_state_name
            .map_or(self.active_state_name.as_str(), |state| state.as_str());
        let time = self.duration_ms.map(|it| format!("  {} min", it / 60_000));
        lines.line(format_args!(
            "{}  {state}  {}  {}{}",
            self.id,
            self.uuid,
            self.path,
            time.unwrap_or_default()
        ));
        lines.known("  It says", self.banner.as_ref());
    }
}

impl Text for VpnStatus {
    fn write(&self, lines: &mut Lines) {
        lines.all(&self.active, "No VPN is connected.");
    }
}

impl Text for VpnActivationResult {
    fn write(&self, lines: &mut Lines) {
        lines.line(&self.message);
    }
}

impl Text for VpnDisconnectResult {
    fn write(&self, lines: &mut Lines) {
        lines.line(&self.message);
    }
}

impl Text for HotspotCapabilities {
    fn write(&self, lines: &mut Lines) {
        lines.line(&self.message);
        for device in &self.devices {
            let bands: Vec<_> = device.bands.iter().map(|it| band(*it)).collect();
            let more = together(&[
                (!device.ap_capable).then(|| "cannot be a hotspot".to_owned()),
                device.in_use.then(|| "in use".to_owned()),
            ]);
            let line = format!("{}  {}  {more}", device.interface, bands.join(", "));
            lines.line(line.trim_end());
        }
    }
}

impl Text for HotspotStatus {
    fn write(&self, lines: &mut Lines) {
        if !self.active {
            lines.line("No hotspot runs.");
            return;
        }
        lines.known("Hotspot", self.ssid.as_ref());
        lines.known("Device", self.device_iface.as_ref());
        lines.known("Band", self.band.map(band));
        lines.known("Channel", self.channel);
        lines.known("Security", self.security);
        if self.hidden {
            lines.line("Its name is not broadcast.");
        }
        if let Some(share) = &self.share {
            lines.field("QR text", share.qr_payload.reveal_secret());
        }
    }
}

impl Text for HotspotStartResult {
    /// With the passphrase: nobody could join otherwise, as it may just have been made.
    fn write(&self, lines: &mut Lines) {
        lines.line(&self.message);
        self.hotspot.write(lines);
        lines.field("Passphrase", self.passphrase.reveal_secret());
    }
}

impl Text for HotspotStopResult {
    fn write(&self, lines: &mut Lines) {
        lines.line(&self.message);
    }
}

/// Why a command did not do what was asked, as a sentence.
pub(crate) trait Why {
    fn why(&self) -> String;
}

impl Why for Never {
    fn why(&self) -> String {
        match *self {}
    }
}

impl Why for Problem {
    fn why(&self) -> String {
        let words = match self {
            Self::NoNetworkManager => "NetworkManager does not answer.",
            Self::NoResolver => {
                "systemd-resolved does not run, and nothing else looks for services."
            }
            Self::NotAllowed => "NetworkManager does not allow it.",
            Self::NotFound => "It is not there.",
            Self::TimedOut => "It took too long.",
            Self::Changed => "It has changed meanwhile. Look at it again.",
            Self::Cancelled => "It was cancelled.",
            Self::SecretRequired => "The network needs a password, and none is saved.",
            Self::WrongPassword => "The network did not take the password.",
            Self::SecretUnavailable => "NetworkManager got no password for the network.",
            Self::AuthNotSupported => "The security of the network is not supported.",
            Self::NoAddress => "The network gave no address.",
            Self::NotActivated => "The connection did not come up.",
            Self::AlreadyConnecting => "A connect to this network runs already.",
            Self::RetryLater { after_ms } => {
                return format!(
                    "The password before was wrong. Try again in {} s.",
                    after_ms.div_ceil(1000)
                );
            }
            Self::NoHotspot(reason) => match reason {
                HotspotUnavailableReason::NoWifiDevice => "There is no Wi-Fi device.",
                HotspotUnavailableReason::ApModeUnsupported => "No Wi-Fi device can be a hotspot.",
                HotspotUnavailableReason::WifiDisabled => "Wi-Fi is off.",
                HotspotUnavailableReason::DeviceBusy => "The Wi-Fi device is in use.",
            },
            Self::NoSuchBand { requested, .. } => {
                return format!("The network is not there on {}.", band(*requested));
            }
            Self::WifiUnavailable => "The Wi-Fi device is not available.",
            Self::SavedNotApplied => {
                "It is saved, and the connection that is active goes on without it."
            }
        };
        words.to_owned()
    }
}

impl Why for NoOperation {
    fn why(&self) -> String {
        match self {
            Self::NotKnown => NOT_KNOWN.to_owned(),
        }
    }
}

impl Why for NoLogs {
    fn why(&self) -> String {
        match self {
            Self::InFile(file) => format!("This daemon writes its log to {file}"),
            Self::NotKept => "This daemon keeps no log".to_owned(),
        }
    }
}

/// Not done, or not known to be done.
pub(crate) const NOT_KNOWN: &str = "It is not known what became of it, and it was not tried \
    again. Look at the state of the network first.";

impl<E: Why> Why for Refused<E> {
    fn why(&self) -> String {
        match self {
            Self::Said(why) => why.why(),
            Self::Invalid { field, rule } => format!("`{}` {}", field.as_str(), Broken(rule)),
            Self::NotDone(NotDone::Stopping) => "nm-daemon is ending.".to_owned(),
            Self::NotDone(NotDone::Busy) => "nm-daemon is busy. Try again.".to_owned(),
            Self::NotDone(why) => format!("nm-daemon did not take it: {why:?}."),
            Self::Unknown(Unknown::Broke { ticket }) => {
                format!("{NOT_KNOWN} The log has more at ticket {ticket}.")
            }
            Self::Unknown(_) => NOT_KNOWN.to_owned(),
            Self::Failed { ticket } => {
                format!("It failed. The log has more at ticket {ticket}.")
            }
        }
    }
}

impl Why for Failure {
    fn why(&self) -> String {
        let mut text = self.why.why();
        if let Some(reason) = &self.reason {
            let _ = write!(text, " NetworkManager says: {}.", reason.name);
        }
        text
    }
}

struct Broken<'a>(&'a Rule);

impl Display for Broken<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Rule::Missing => f.write_str("is missing."),
            Rule::Empty => f.write_str("must not be empty."),
            Rule::Length { least, most } => {
                write!(f, "must have a length of {least} to {most}.")
            }
            Rule::Range { least, most } => write!(f, "must be between {least} and {most}."),
            Rule::Form => f.write_str("has not the right form."),
            Rule::Repeated => f.write_str("has something twice."),
            Rule::Against { other } => write!(f, "does not go with `{}`.", other.as_str()),
        }
    }
}
