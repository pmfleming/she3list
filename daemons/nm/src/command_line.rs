//! One command of a person: through the daemon if it runs, and in this process if not.
use std::io::{self, BufRead as _, Write as _};
use std::ops::ControlFlow;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use nm_api::NmDaemon;
use nm_api::events::{ConnectProgress, ConnectStep, HotspotProgress, ScanProgress, VpnProgress};
use nm_api::params::{
    ActivateProfileParams, ConnectTargetParams, DeactivateParams, HotspotStartParams,
    NetworksParams, OperationParams, ProfileOperationParams, ScanParams, VpnConnectParams,
    VpnSelectParams,
};
use nm_api::replies::{NetworksReply, RequestStatus, Started};
use nm_api::{network, operations, wifi};
use shelllist_daemon_core::BlockingCaller;
use shelllist_daemon_core::api::{CallThen, CallTo, Daemon as _, Watch};
use shelllist_daemon_core::blocking_caller::{CannotConnect, NoAnswer};
use shelllist_daemon_core::socket::{Ended, Event, Secret};

use crate::Config;
use crate::application::{Application, BackgroundScanScheduler, ConnectOutcome, ScanRequest};
use crate::cli::{
    Command, ConnectOptions, DebugCommand, HotspotCommand, NetworkCommand, ProfileCommand,
    VpnCommand, WifiCommand,
};
use crate::error::{DomainError, ErrorOperation, ErrorReport, Rule, field_name, operation_result};
use crate::model::{Ssid, WifiConnectTarget};
use crate::nm::Nm;
use crate::text::{NOT_KNOWN, Text, Why};

#[cfg(test)]
mod tests;

/// For the opening of the daemon, which comes at once if it works.
const GREETING: Duration = Duration::from_secs(5);
/// For an answer. NetworkManager can take long to begin or to end something.
const PATIENCE: Duration = Duration::from_secs(180);

/// Does one command, through the daemon if it runs and in this process if not.
///
/// # Panics
///
/// `Command::Daemon` is not one of them: see [`crate::run`].
pub async fn run_command(command: Command, direct: bool, config: Config) -> Result<()> {
    // It reads, writes and waits without the runtime.
    let done = tokio::task::spawn_blocking(move || {
        let daemon = match command {
            // These look at the daemon, or at what it sees.
            Command::Debug { .. } => None,
            _ if direct || std::env::var_os("NM_DAEMON_DIRECT").is_some() => None,
            _ => running_daemon(&config),
        };
        let patience = PATIENCE;
        Line {
            config,
            daemon,
            patience,
        }
        .run(command)
    })
    .await
    .context("join blocking command task")
    .and_then(|done| done);
    operation_result(ErrorOperation::Initialize, done)
}

/// Says why a command or the daemon ended.
pub fn report_error(error: &anyhow::Error) {
    eprintln!(
        "{}",
        ErrorReport::from_error(error, ErrorOperation::Initialize).message
    );
}

/// Without one nothing was asked, so the command can be done here.
fn running_daemon(config: &Config) -> Option<BlockingCaller<NmDaemon>> {
    let socket = socket(config)?;
    match BlockingCaller::connect(NmDaemon, &socket, GREETING) {
        Ok(daemon) => Some(daemon),
        Err(CannotConnect::NotRunning) => None,
        Err(why) => {
            eprintln!("note: {why}; nm-daemon does this without it");
            None
        }
    }
}

/// Where the daemon listens, if there is a place for it.
pub(crate) fn socket(config: &Config) -> Option<std::path::PathBuf> {
    let folder = config.runtime_dir.as_ref()?;
    Some(folder.join(format!("{}.sock", NmDaemon::SOCKET)))
}

struct Line {
    config: Config,
    daemon: Option<BlockingCaller<NmDaemon>>,
    /// How long it waits for an answer.
    patience: Duration,
}

/// What the stream of a method tells.
type StateOf<M> = <<M as CallThen>::Then as Watch>::State;

impl Line {
    fn run(&mut self, command: Command) -> Result<()> {
        match command {
            Command::Daemon => unreachable!("the daemon is no command of a person"),
            Command::Wifi { command } => self.wifi(command),
            Command::Network { command } => self.network(command),
            Command::Hotspot { command } => self.hotspot(command),
            Command::Vpn { command } => self.vpn(command),
            Command::Debug { command } => self.debug(&command),
        }
    }

    fn wifi(&mut self, command: WifiCommand) -> Result<()> {
        match command {
            WifiCommand::Networks(options) => {
                let params = NetworksParams {
                    cached: options.cached,
                    refresh_cache: options.refresh_cache,
                    refresh_timeout: Some(options.refresh_timeout),
                };
                self.ask::<wifi::Networks, _>(params, |app, params| app.networks(&params))
            }
            WifiCommand::Scan(options) => {
                let params = ScanParams {
                    timeout: Some(options.timeout),
                    strict: options.strict,
                    cache: options.cache,
                    ifname: options.ifname,
                    ssids: options.ssids,
                };
                let seen = self.scan(params)?;
                if options.quiet {
                    return Ok(());
                }
                print(&seen)
            }
            WifiCommand::Connect(options) => self.connect(options),
            WifiCommand::Saved => self.ask::<wifi::Saved, _>((), |app, ()| app.saved_profiles()),
            WifiCommand::Profile { command } => {
                let params = profile_params(command);
                self.ask::<wifi::Profile, _>(params, |app, params| app.profile_operation(params))
            }
            WifiCommand::Status => self.ask::<wifi::Status, _>((), |app, ()| app.status()),
            WifiCommand::Disconnect => {
                self.ask::<wifi::Disconnect, _>((), |app, ()| app.disconnect())
            }
        }
    }

    fn network(&mut self, command: NetworkCommand) -> Result<()> {
        match command {
            NetworkCommand::Connectivity => {
                self.ask::<network::Connectivity, _>((), |app, ()| app.connectivity())
            }
            NetworkCommand::Status => {
                self.ask::<network::State, _>((), |app, ()| app.network_state())
            }
            NetworkCommand::Devices => {
                self.ask::<network::Devices, _>((), |app, ()| app.network_devices())
            }
            NetworkCommand::Connections => {
                self.ask::<network::Connections, _>((), |app, ()| app.network_connections())
            }
            NetworkCommand::Inventory => {
                self.ask::<network::Inventory, _>((), |app, ()| app.network_inventory())
            }
            NetworkCommand::Activate(options) => {
                let params = ActivateProfileParams {
                    uuid: options.uuid,
                    path: options.path.map(|path| path.as_str().to_owned()),
                    device: options.device,
                };
                self.ask::<network::ActivateProfile, _>(params, |app, params| {
                    app.activate_network_profile(&crate::daemon_methods::profile_selector(params)?)
                })
            }
            NetworkCommand::Deactivate(options) => {
                let params = DeactivateParams {
                    path: options.path.map(|path| path.as_str().to_owned()),
                    uuid: options.uuid,
                };
                self.ask::<network::Deactivate, _>(params, |app, params| {
                    let selector = crate::daemon_methods::active_selector(params)?;
                    app.deactivate_network_connection(&selector)
                })
            }
        }
    }

    fn vpn(&mut self, command: VpnCommand) -> Result<()> {
        match command {
            VpnCommand::List => self.ask::<network::VpnList, _>((), |app, ()| app.vpn_profiles()),
            VpnCommand::Status => self.ask::<network::VpnStatus, _>((), |app, ()| app.vpn_status()),
            VpnCommand::Connect(options) => {
                let params = VpnConnectParams {
                    uuid: options.uuid,
                    path: options.path.map(|path| path.as_str().to_owned()),
                    timeout: Some(options.timeout),
                };
                let connected = self.follow::<network::ConnectVpn, _>(
                    params,
                    |app, params| {
                        let (vpn, timeout) = crate::daemon_vpn::selector_and_timeout(params)?;
                        app.connect_vpn(&vpn, timeout, None)
                    },
                    |step| match step {
                        VpnProgress::Preparing | VpnProgress::Activating => None,
                        VpnProgress::Connected(result) => Some(Ok(*result)),
                        VpnProgress::Failed(failure) => Some(Err(failure.why())),
                        VpnProgress::Cancelled => Some(Err(CANCELLED.to_owned())),
                    },
                    None,
                )?;
                print(&connected)
            }
            VpnCommand::Disconnect(options) => {
                let params = VpnSelectParams {
                    uuid: options.uuid,
                    path: options.path.map(|path| path.as_str().to_owned()),
                };
                self.ask::<network::DisconnectVpn, _>(params, |app, params| {
                    app.disconnect_vpn(&crate::daemon_vpn::selector(params))
                })
            }
        }
    }

    fn hotspot(&mut self, command: HotspotCommand) -> Result<()> {
        match command {
            HotspotCommand::Capabilities => self
                .ask::<network::HotspotCapabilities, _>((), |app, ()| app.hotspot_capabilities()),
            HotspotCommand::Status => {
                self.ask::<network::HotspotStatus, _>((), |app, ()| app.hotspot_status())
            }
            HotspotCommand::Start(options) => {
                let params = HotspotStartParams {
                    ssid: options.ssid,
                    passphrase: read_password(options.passphrase_stdin)?,
                    security: Some(options.security),
                    band: Some(options.band),
                    channel: options.channel,
                    hidden: options.hidden,
                    device: options.device,
                };
                let started = self.follow::<network::StartHotspot, _>(
                    params,
                    |app, params| {
                        app.start_hotspot(&crate::daemon_hotspot::hotspot_request(params), None)
                    },
                    |step| match step {
                        HotspotProgress::Preparing | HotspotProgress::Activating => None,
                        HotspotProgress::Started(result) => Some(Ok(*result)),
                        HotspotProgress::Failed(failure) => Some(Err(failure.why())),
                        HotspotProgress::Cancelled => Some(Err(CANCELLED.to_owned())),
                    },
                    None,
                )?;
                print(&started)
            }
            HotspotCommand::Stop => {
                self.ask::<network::StopHotspot, _>((), |app, ()| app.stop_hotspot())
            }
        }
    }

    fn debug(&self, command: &DebugCommand) -> Result<()> {
        match command {
            DebugCommand::Logs(options) => crate::logs_command::print(
                &self.config,
                options,
                &mut io::stdout().lock(),
                &mut io::stderr(),
            ),
            DebugCommand::Diagnose => self.here(crate::diagnose::print_diagnosis),
        }
    }

    fn scan(&mut self, params: ScanParams) -> Result<NetworksReply> {
        let mut warned = false;
        self.follow::<wifi::Scan, _>(
            params,
            |app, params| {
                let seen = app.scan(crate::daemon_scan::scan_request(params), None, |why| {
                    warn_of_old_results(&why.message);
                })?;
                app.network_snapshot(seen)
            },
            |step| match step {
                ScanProgress::Scanning { warning } => {
                    if let Some(failure) = warning.filter(|_| !warned) {
                        warned = true;
                        warn_of_old_results(&failure.why());
                    }
                    None
                }
                ScanProgress::Complete {
                    networks,
                    snapshot,
                    warning,
                    ..
                } => {
                    if let Some(failure) = warning.filter(|_| !warned) {
                        warn_of_old_results(&failure.why());
                    }
                    Some(Ok(NetworksReply { networks, snapshot }))
                }
                ScanProgress::Failed(failure) => Some(Err(failure.why())),
                ScanProgress::Cancelled => Some(Err(CANCELLED.to_owned())),
            },
            None,
        )
    }

    fn connect(&mut self, options: ConnectOptions) -> Result<()> {
        let connected = self.follow::<wifi::ConnectTarget, _>(
            connect_params(options)?,
            |app, params| match app.connect(
                &crate::daemon_connect::connect_request(params, app)?,
                None,
                |_| (),
            )? {
                ConnectOutcome::Succeeded(result) => Ok(result),
                ConnectOutcome::Failed { error, .. } => Err(anyhow!(error.message)),
                ConnectOutcome::Cancelled { .. } => Err(anyhow!(CANCELLED)),
            },
            |ConnectProgress { step, .. }| match step {
                ConnectStep::Accepted | ConnectStep::Connecting { .. } => None,
                ConnectStep::Connected(result) => Some(Ok(*result)),
                ConnectStep::Failed(failed) => Some(Err(failed.failure.why())),
                ConnectStep::Cancelled { timed_out: true } => {
                    Some(Err("It took too long and was cancelled.".to_owned()))
                }
                ConnectStep::Cancelled { timed_out: false } => Some(Err(CANCELLED.to_owned())),
                ConnectStep::Lost => Some(Err(LOST.to_owned())),
            },
            Some(std::convert::identity),
        )?;
        print(&connected)
    }

    /// Prints what a method answers, or `here` without a daemon.
    fn ask<M, T>(
        &mut self,
        params: M::Params,
        here: impl FnOnce(&Application<'_>, M::Params) -> Result<T>,
    ) -> Result<()>
    where
        M: CallTo<NmDaemon, Result: Text, Refused: Why>,
        T: Text,
    {
        match &mut self.daemon {
            Some(daemon) => {
                let answer = daemon.call::<M>(&params, self.patience);
                print(&answer.map_err(|why| unanswered(&why))?)
            }
            None => print(&self.here(|nm| here(&application(nm, &Inline(nm)), params))?),
        }
    }

    /// Waits for the end of what a method begins. `end` gives it for the last state. Of a connect
    /// the daemon keeps the end, and `kept` makes a state of that: when the end was not heard and
    /// the connection still stands, the daemon is asked for it, once.
    fn follow<M, T>(
        &mut self,
        params: M::Params,
        here: impl FnOnce(&Application<'_>, M::Params) -> Result<T>,
        mut end: impl FnMut(StateOf<M>) -> Option<std::result::Result<T, String>>,
        kept: Option<fn(ConnectProgress) -> StateOf<M>>,
    ) -> Result<T>
    where
        M: CallTo<NmDaemon, Result = Started, Refused: Why> + CallThen<Then: Watch<Refused: Why>>,
    {
        let Some(daemon) = &mut self.daemon else {
            return self.here(|nm| here(&application(nm, &Inline(nm)), params));
        };
        let begun = daemon.call_then::<M>(&params, self.patience);
        let (Started { request_id }, rest) = begun.map_err(|why| unanswered(&why))?;
        let mut done = None;
        let ended = rest.watch(|event| {
            if let Event::State(state) = event {
                done = end(state);
            }
            match done {
                Some(_) => ControlFlow::Break(()),
                None => ControlFlow::Continue(()),
            }
        });
        if done.is_none()
            && let Some(kept) = kept
        {
            // It only reads what it has, so it answers soon if it does at all.
            let (which, soon) = (OperationParams { request_id }, self.patience.min(GREETING));
            if let Ok(RequestStatus::Finished { outcome, .. }) =
                daemon.call::<operations::Status>(&which, soon)
            {
                done = end(kept(*outcome));
            }
        }
        match (done, ended) {
            (Some(done), _) => done.map_err(|why| anyhow!(why)),
            (None, Ok(Ended::Refused(why))) => Err(anyhow!(why.why())),
            (None, Err(why)) => Err(unanswered(&why)),
            // It went away, and what it had begun ends with it.
            (None, Ok(_)) => Err(anyhow!(NOT_KNOWN)),
        }
    }

    fn here<T>(&self, work: impl FnOnce(&Nm) -> Result<T>) -> Result<T> {
        let nm = Nm::new(self.config.clone())?.scoped()?;
        let result = work(&nm)?;
        nm.ensure_current_owner()?;
        Ok(result)
    }
}

const CANCELLED: &str = "It was cancelled.";
const LOST: &str = "NetworkManager went away before it was done. Look at the state of the network.";

/// A wait without an answer does not say that nothing happened, so it is never begun again.
fn unanswered<E: Why>(why: &NoAnswer<E>) -> anyhow::Error {
    match why {
        NoAnswer::Refused(why) => anyhow!(why.why()),
        NoAnswer::Unwritable(_) => anyhow!("This is more than nm-daemon takes."),
        NoAnswer::Late
        | NoAnswer::Closed
        | NoAnswer::BadFrame(_)
        | NoAnswer::Unreadable(_)
        | NoAnswer::Failed(_) => anyhow!(NOT_KNOWN),
    }
}

fn print(answer: &impl Text) -> Result<()> {
    let mut output = io::stdout().lock();
    let written = output
        .write_all(answer.text().as_bytes())
        .and_then(|()| output.flush());
    match written {
        // The other end of the pipe, such as `head`, has seen enough.
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        written => written.context("write the answer"),
    }
}

fn warn_of_old_results(why: &str) {
    eprintln!("warning: the scan failed, so this is what was seen before: {why}");
}

fn connect_params(options: ConnectOptions) -> Result<ConnectTargetParams> {
    let ssid = Ssid::from_display(options.ssid).map_err(|error| {
        let (operation, rule) = (ErrorOperation::Connect, Rule::Form);
        DomainError::validation(
            operation,
            field_name!("target.ssid"),
            rule,
            error.to_string(),
        )
    })?;
    Ok(ConnectTargetParams {
        target: Some(WifiConnectTarget {
            ssid,
            ap_path: None,
            bssid: options.bssid,
            ifname: options.ifname,
            device_path: None,
            connection_name: None,
            private: false,
            hidden: options.hidden,
            security: None,
            key_mgmt: options.key_mgmt,
            enterprise: None,
            profile: Default::default(),
        }),
        password: read_password(options.password_stdin)?,
        wep_key_type: options.wep_key_type,
        ..Default::default()
    })
}

fn read_password(from_stdin: bool) -> Result<Option<Secret<String>>> {
    if !from_stdin {
        return Ok(None);
    }
    let mut value = String::new();
    let read = io::stdin().lock().read_line(&mut value);
    read.context("read the password from standard input")?;
    value.truncate(value.trim_end_matches(['\n', '\r']).len());
    Ok(Some(Secret::new(value)))
}

fn profile_params(command: ProfileCommand) -> ProfileOperationParams {
    match command {
        ProfileCommand::Delete { path } => ProfileOperationParams::Delete { path },
        ProfileCommand::Autoconnect { path, enabled } => {
            ProfileOperationParams::SetAutoconnect { path, enabled }
        }
        ProfileCommand::Casting { path, enabled } => {
            ProfileOperationParams::SetCasting { path, enabled }
        }
        ProfileCommand::MacRandomization { path, randomized } => {
            ProfileOperationParams::SetMacRandomization { path, randomized }
        }
        ProfileCommand::Share { path } => ProfileOperationParams::Share { path },
        ProfileCommand::SendHostname { path, enabled } => {
            ProfileOperationParams::SetSendHostname { path, enabled }
        }
    }
}

fn application<'a>(nm: &'a Nm, scans: &'a Inline<'a>) -> Application<'a> {
    Application::new(nm).with_background_scans(scans)
}

/// Nobody is there to scan later, so it is done at once.
struct Inline<'a>(&'a Nm);

impl BackgroundScanScheduler for Inline<'_> {
    fn schedule_scan(&self, timeout: Duration) {
        let request = ScanRequest {
            timeout,
            strict: false,
            cache: true,
            ifname: None,
            ssids: Vec::new(),
        };
        if let Err(error) = Application::new(self.0).scan(request, None, |_| ()) {
            let error = crate::error::err_chain(&error);
            tracing::warn!(%error, "direct-mode cache refresh failed");
        }
    }
}
