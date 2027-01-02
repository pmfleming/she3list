//! Asks the daemon over its socket, for the tests in virtual machines.
//!
//! Those are scripts, and this is how they get at what the command line does not do. A command
//! is a line of words, in the arguments or, without any, one after the other on the input.
//! Each is answered with a line that begins with `ok` or with `no`, and what the daemon tells
//! in between comes as lines that begin with `event`. Every secret in such a machine is made up.
use std::{collections::BTreeMap, env, path::PathBuf, process::ExitCode};

use anyhow::{Context as _, Result, bail};
use nm_api::{
    NmDaemon,
    events::{BandStep, ConnectStep, SecretEvent},
    model::{
        EnterpriseAuth, InterfaceName, NmObjectPath, Ssid, TargetIpAddress, TargetIpSettings,
        TargetProfileSettings, WifiBand, WifiConnectTarget, WifiProfileAdvancedUpdate,
        WifiProfileUpdate,
    },
    network::{ActivateProfile, Deactivate},
    params::{
        ActivateProfileParams, BandSetParams, ConnectTargetParams, DeactivateParams,
        ProfileOperationParams, SecretProvideParams,
    },
    wifi::{CanAskSecrets, ConnectTarget, Profile, ProvideSecret, Secrets, SetBand, Status},
};
use peer::{Peer, Watching};
use shelllist_daemon_core::{
    api::{CallTo, Daemon as _, Watch},
    socket::Secret,
};
use tokio::{
    io::{AsyncBufReadExt as _, BufReader},
    time::error::Elapsed,
};

#[allow(dead_code, reason = "the tests of the daemons use the rest")]
#[path = "../../../../framework/crates/shelllist-daemon-tokio/tests/support/peer.rs"]
mod peer;

const CONNECT: &str = "connect personal|enterprise";
const COMMANDS: &[&str] = &[
    CONNECT,
    "registered",
    "dns",
    "activate <uuid> <interface>",
    "deactivate <active connection>",
    "provide <prompt> save|once <psk>",
    "band <profile> 2.4|5|6",
    "priority <profile> <number>",
    "password <profile> <password>",
];

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<ExitCode> {
    let folder = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").context("no runtime folder")?);
    let socket = folder.join(format!("{}.sock", NmDaemon::SOCKET));
    let mut peer = Peer::open(NmDaemon, &socket).await?;
    let words: Vec<String> = env::args().skip(1).collect();
    if !words.is_empty() {
        let done = say(run(&mut peer, &words.join(" ")).await);
        return Ok(if done {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }

    let mut asked = peer.watch::<Secrets>(&()).await?;
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    loop {
        tokio::select! {
            line = lines.next_line() => match line? {
                Some(line) => {
                    say(run(&mut peer, &line).await);
                }
                None => return Ok(ExitCode::SUCCESS),
            },
            event = patient(&mut asked) => tell(event?),
        }
    }
}

fn say(done: Result<String>) -> bool {
    match &done {
        Ok(what) => println!("ok {what}"),
        Err(error) => println!("no {error:#}"),
    }
    done.is_ok()
}

fn tell(event: SecretEvent) {
    match event {
        SecretEvent::Watching { .. } => println!("event watching"),
        SecretEvent::Requested(prompt) => println!(
            "event requested {} {} save-required={} save-supported={} migration-required={}",
            prompt.request_id,
            prompt.connection_path,
            prompt.save_required,
            prompt.save_supported,
            prompt.migration_required,
        ),
        SecretEvent::Cancelled { request_id, .. } => println!("event cancelled {request_id}"),
        SecretEvent::Delivered { request_id } => println!("event delivered {request_id}"),
        SecretEvent::Persistence {
            request_id, stored, ..
        } => println!("event persistence {request_id} stored={stored}"),
    }
}

/// The next state, however long it takes: the script knows when it is too long.
async fn patient<W: Watch<Refused: std::fmt::Debug>>(
    watching: &mut Watching<W>,
) -> Result<W::State> {
    loop {
        match watching.state().await {
            Err(error) if error.is::<Elapsed>() => {}
            other => return other,
        }
    }
}

async fn call<C>(peer: &mut Peer<NmDaemon>, params: &C::Params) -> Result<C::Result>
where
    C: CallTo<NmDaemon, Refused: std::fmt::Debug>,
{
    match peer.call::<C>(params).await? {
        Ok(result) => Ok(result),
        Err(refused) => bail!("{refused:?}"),
    }
}

async fn run(peer: &mut Peer<NmDaemon>, line: &str) -> Result<String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    match *words {
        ["connect", network] => connect(peer, network).await,
        ["registered"] => {
            let now = call::<CanAskSecrets>(peer, &()).await?;
            let (storage, registered) = (now.storage, now.registered);
            let (provider, kept) = (storage.provider, storage.persistence_supported);
            Ok(format!(
                "registered={registered} provider={provider} keeps={kept}"
            ))
        }
        ["dns"] => {
            let observed = call::<Status>(peer, &()).await?;
            let status = observed.status().context("no status")?;
            let of = |ip: &Option<nm_api::model::IpStatus>| {
                ip.as_ref().map_or_else(String::new, |ip| ip.dns.join(","))
            };
            let (ip4, ip6) = (of(&status.ip4), of(&status.ip6));
            Ok(format!("active={} ip4={ip4} ip6={ip6}", status.active))
        }
        ["activate", uuid, device] => {
            let params = ActivateProfileParams {
                uuid: Some(uuid.into()),
                path: None,
                device: Some(device.into()),
            };
            let begun = call::<ActivateProfile>(peer, &params).await?;
            begun.active_connection.context("it did not begin")
        }
        ["deactivate", active] => {
            let params = DeactivateParams {
                path: Some(active.into()),
                uuid: None,
            };
            call::<Deactivate>(peer, &params).await?;
            Ok("deactivated".into())
        }
        ["provide", prompt, save @ ("save" | "once"), psk] => {
            let params = SecretProvideParams {
                request_id: prompt.into(),
                save: save == "save",
                password: None,
                values: BTreeMap::from([("psk".into(), Secret::new(psk.into()))]),
                cancel: false,
            };
            let provided = call::<ProvideSecret>(peer, &params).await?;
            Ok(format!("accepted={}", provided.accepted))
        }
        ["band", profile, band] => set_band(peer, profile, band).await,
        ["priority", profile, number] => {
            let settings = WifiProfileUpdate {
                ipv4: address("192.0.2.2", 24, &DNS4),
                ipv6: address("2001:db8:1::2", 64, &DNS6),
                advanced: WifiProfileAdvancedUpdate {
                    autoconnect_priority: Some(number.parse()?),
                    ..WifiProfileAdvancedUpdate::default()
                },
                ..plain_update()
            };
            update(peer, profile, settings).await
        }
        ["password", profile, password] => {
            let settings = WifiProfileUpdate {
                password: Some(Secret::new(password.into())),
                ..plain_update()
            };
            update(peer, profile, settings).await
        }
        _ => bail!("no such command; there are: {}", COMMANDS.join(", ")),
    }
}

async fn connect(peer: &mut Peer<NmDaemon>, network: &str) -> Result<String> {
    let params = match network {
        "personal" => personal()?,
        "enterprise" => enterprise()?,
        _ => bail!("{CONNECT}"),
    };
    let mut asked = peer.ask::<ConnectTarget>(&params).await?;
    if let Err(refused) = asked.answer().await? {
        bail!("{refused:?}");
    }
    let mut steps = asked.then();
    loop {
        match patient(&mut steps).await?.step {
            ConnectStep::Connected(_) => return Ok("connected".into()),
            over if over.is_over() => bail!("{over:?}"),
            _ => {}
        }
    }
}

async fn set_band(peer: &mut Peer<NmDaemon>, profile: &str, band: &str) -> Result<String> {
    let params = BandSetParams {
        path: path(profile)?,
        band: match band {
            "2.4" => WifiBand::Ghz2_4,
            "5" => WifiBand::Ghz5,
            "6" => WifiBand::Ghz6,
            _ => bail!("no such band"),
        },
    };
    let mut asked = peer.ask::<SetBand>(&params).await?;
    if let Err(refused) = asked.answer().await? {
        bail!("{refused:?}");
    }
    let mut steps = asked.then();
    loop {
        match patient(&mut steps).await?.step {
            BandStep::Preparing | BandStep::Applying => {}
            BandStep::Selected(_) => return Ok("selected".into()),
            over => bail!("{over:?}"),
        }
    }
}

async fn update(
    peer: &mut Peer<NmDaemon>,
    profile: &str,
    settings: WifiProfileUpdate,
) -> Result<String> {
    let params = ProfileOperationParams::Update {
        path: path(profile)?,
        settings: Box::new(settings),
    };
    call::<Profile>(peer, &params).await?;
    Ok("saved".into())
}

fn path(path: &str) -> Result<NmObjectPath> {
    path.parse().ok().context("no path of NetworkManager")
}

fn plain_update() -> WifiProfileUpdate {
    let method = |method: &str| TargetIpSettings {
        method: Some(method.into()),
        ..TargetIpSettings::default()
    };
    WifiProfileUpdate {
        metered: "auto".into(),
        mac_address_policy: "default".into(),
        send_hostname: true,
        ipv4: method("auto"),
        ipv6: method("disabled"),
        ..WifiProfileUpdate::default()
    }
}

const DNS4: [&str; 1] = ["192.0.2.53"];
const DNS6: [&str; 2] = ["2001:db8:1::53", "2001:db8:1::54"];

fn address(address: &str, prefix: u32, dns: &[&str]) -> TargetIpSettings {
    TargetIpSettings {
        method: Some("manual".into()),
        addresses: vec![TargetIpAddress {
            address: address.into(),
            prefix,
        }],
        dns: dns.iter().map(ToString::to_string).collect(),
        ignore_auto_dns: Some(!dns.is_empty()),
        ..TargetIpSettings::default()
    }
}

fn target(ssid: &str, name: &str, key_mgmt: &str) -> Result<WifiConnectTarget> {
    Ok(WifiConnectTarget {
        ssid: Ssid::from_display(ssid.into()).ok().context("no name")?,
        ap_path: None,
        bssid: None,
        ifname: Some(
            "wlan0"
                .parse::<InterfaceName>()
                .ok()
                .context("no interface")?,
        ),
        device_path: None,
        connection_name: Some(name.into()),
        private: false,
        hidden: false,
        security: None,
        key_mgmt: Some(key_mgmt.into()),
        enterprise: None,
        profile: TargetProfileSettings {
            autoconnect: Some(false),
            ..TargetProfileSettings::default()
        },
    })
}

/// The access point of `compatibility.nix`.
fn personal() -> Result<ConnectTargetParams> {
    let mut target = target("CAFE", "compatibility-test", "wpa-psk")?;
    target.profile.ipv4 = Some(address("192.0.2.2", 24, &DNS4));
    target.profile.ipv6 = Some(address("2001:db8:1::2", 64, &DNS6));
    Ok(ConnectTargetParams {
        target: Some(target),
        password: Some(Secret::new("ABCD1234".into())),
        ..ConnectTargetParams::default()
    })
}

/// The one of `enterprise.nix`.
fn enterprise() -> Result<ConnectTargetParams> {
    let mut target = target("EnterpriseTest", "peap-zero", "wpa-eap")?;
    target.private = true;
    target.enterprise = Some(EnterpriseAuth {
        eap: vec!["peap".into()],
        identity: Some("test".into()),
        phase2_auth: Some("mschapv2".into()),
        phase1_peaplabel: Some("0".into()),
        ca_cert: Some("file:///run/nm-test/ca.pem".into()),
        domain_suffix_match: Some("radius.example".into()),
        ..EnterpriseAuth::default()
    });
    target.profile.ipv4 = Some(address("192.0.2.2", 24, &[]));
    target.profile.ipv6 = Some(TargetIpSettings {
        method: Some("disabled".into()),
        ..TargetIpSettings::default()
    });
    Ok(ConnectTargetParams {
        target: Some(target),
        password: Some(Secret::new("test-password".into())),
        ..ConnectTargetParams::default()
    })
}
