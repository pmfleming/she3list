use anyhow::{Context, Result};

use crate::Config;
use crate::actions;
use crate::application::Application;
use crate::cli::{Command, DebugCommand, HotspotCommand, NetworkCommand, VpnCommand, WifiCommand};
use crate::error::{ErrorOperation, operation_result};
use crate::nm::Nm;
use crate::protocol::Method;

/// Does one command, through the daemon if it runs and in this process if not.
///
/// # Panics
///
/// `Command::Daemon` is not one of them: see [`crate::run`].
pub async fn run_command(command: Command, direct: bool, config: Config) -> Result<()> {
    let done = async {
        if matches!(command, Command::Client) {
            return crate::client::run().await;
        }
        run_blocking(move || {
            if try_forward(&command, direct, &config)? {
                return Ok(());
            }
            run_here(command, &config)
        })
        .await
    };
    operation_result(ErrorOperation::Initialize, done.await)
}

async fn run_blocking<T>(task: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T>
where
    T: Send + 'static,
{
    tokio::task::spawn_blocking(task)
        .await
        .context("join blocking command task")?
}

fn try_forward(command: &Command, direct: bool, config: &Config) -> Result<bool> {
    if direct || std::env::var_os("NM_DAEMON_DIRECT").is_some() {
        return Ok(false);
    }
    // This runs on the blocking command thread: stdin is read and stdout
    // written synchronously while the session connection runs on the runtime.
    let forwarded = tokio::runtime::Handle::current()
        .block_on(crate::daemon_forward::try_forward_command(command));
    match forwarded? {
        crate::daemon_forward::ForwardOutcome::Handled => Ok(true),
        crate::daemon_forward::ForwardOutcome::DirectConnect(request) => {
            with_nm(config, |nm| actions::print_connect_attempt(nm, *request))?;
            Ok(true)
        }
        crate::daemon_forward::ForwardOutcome::NotForwardable
        | crate::daemon_forward::ForwardOutcome::Unavailable => Ok(false),
    }
}

fn run_here(command: Command, config: &Config) -> Result<()> {
    match command {
        Command::Daemon | Command::Client => {
            unreachable!("daemon and client commands are dispatched asynchronously")
        }
        Command::Wifi { command } => run_wifi_command(command, config),
        Command::Network { command } => run_network_command(command, config),
        Command::Hotspot { command } => run_hotspot_command(command, config),
        Command::Vpn { command } => run_vpn_command(command, config),
        Command::Debug { command } => run_debug_command(command, config),
    }
}

fn run_network_command(command: NetworkCommand, config: &Config) -> Result<()> {
    match command {
        NetworkCommand::Connectivity => with_nm(config, actions::print_connectivity_state),
        NetworkCommand::Status => {
            print_query(config, Method::NetworkState, |app| app.network_state())
        }
        NetworkCommand::Devices => {
            print_query(config, Method::NetworkDevices, |app| app.network_devices())
        }
        NetworkCommand::Connections => print_query(config, Method::NetworkConnections, |app| {
            app.network_connections()
        }),
        NetworkCommand::Inventory => print_query(config, Method::NetworkInventory, |app| {
            app.network_inventory()
        }),
        NetworkCommand::Activate(options) => {
            with_nm(config, |nm| actions::activate_network_profile(nm, &options))
        }
        NetworkCommand::Deactivate(options) => with_nm(config, |nm| {
            actions::deactivate_network_connection(nm, &options)
        }),
    }
}

fn run_vpn_command(command: VpnCommand, config: &Config) -> Result<()> {
    match command {
        VpnCommand::List => print_query(config, Method::VpnList, |app| app.vpn_profiles()),
        VpnCommand::Status => print_query(config, Method::VpnStatus, |app| app.vpn_status()),
        VpnCommand::Connect(options) => with_nm(config, |nm| actions::connect_vpn(nm, &options)),
        VpnCommand::Disconnect(options) => {
            with_nm(config, |nm| actions::disconnect_vpn(nm, &options))
        }
    }
}

fn run_hotspot_command(command: HotspotCommand, config: &Config) -> Result<()> {
    match command {
        HotspotCommand::Capabilities => print_query(config, Method::HotspotCapabilities, |app| {
            app.hotspot_capabilities()
        }),
        HotspotCommand::Status => {
            print_query(config, Method::HotspotStatus, |app| app.hotspot_status())
        }
        HotspotCommand::Start(options) => {
            with_nm(config, |nm| actions::start_hotspot(nm, &options))
        }
        HotspotCommand::Stop => print_query(config, Method::HotspotStop, |app| app.stop_hotspot()),
    }
}

fn run_wifi_command(command: WifiCommand, config: &Config) -> Result<()> {
    match command {
        WifiCommand::Networks(options) => {
            with_nm(config, |nm| actions::print_networks(nm, options))
        }
        WifiCommand::Scan(options) => with_nm(config, |nm| actions::run_scan(nm, options)),
        WifiCommand::Connect(options) => with_nm(config, |nm| actions::connect_ssid(nm, options)),
        WifiCommand::ConnectTarget(options) => {
            with_nm(config, |nm| actions::connect_target(nm, options))
        }
        WifiCommand::Saved => with_nm(config, actions::print_saved_profiles),
        WifiCommand::Profile { command } => {
            with_nm(config, |nm| actions::run_profile_command(nm, command))
        }
        WifiCommand::Status => with_nm(config, actions::print_status),
        WifiCommand::Disconnect => with_nm(config, actions::disconnect),
    }
}

fn run_debug_command(command: DebugCommand, config: &Config) -> Result<()> {
    match command {
        DebugCommand::Logs(options) => crate::logs_command::print(
            config,
            &options,
            &mut std::io::stdout().lock(),
            &mut std::io::stderr(),
        ),
        DebugCommand::Diagnose { json } => {
            with_nm(config, |nm| crate::diagnose::print_diagnosis(nm, json))
        }
        DebugCommand::ContractFixture => crate::contract::print_shelllist_contract_fixture(),
        DebugCommand::ContractFixtures => crate::contract::print_method_contract_fixtures(),
        DebugCommand::ProtocolRegistry => crate::output::print_api_data(
            "protocol",
            &crate::protocol::contract_registry(),
            "serialize protocol registry",
        ),
    }
}

/// Prints it as the reply that the daemon would give, unless that is done already.
pub fn report_error(err: &anyhow::Error) {
    if crate::output::is_reported_error(err) {
        return;
    }

    let report = crate::error::ErrorReport::from_error(err, ErrorOperation::Initialize);
    if let Err(report_err) = crate::output::print_error_report(&report) {
        eprintln!("Error: {err:#}");
        eprintln!("Also failed to serialize API error response: {report_err:#}");
    }
}

fn print_query<T: serde::Serialize>(
    config: &Config,
    method: Method,
    query: impl FnOnce(&Application<'_>) -> Result<T>,
) -> Result<()> {
    with_nm(config, |nm| actions::print_query(nm, method, query))
}

fn with_nm<T>(config: &Config, f: impl FnOnce(&Nm) -> Result<T>) -> Result<T> {
    let nm = Nm::new(config.clone())?.scoped()?;
    let result = f(&nm)?;
    nm.ensure_current_owner()?;
    Ok(result)
}
