//! Native entry points share immutable configuration, never caller overrides.
use crate::{
    config::Config,
    job::Job,
    manifest,
    vendor::{self, Operation},
    worker,
};
use anyhow::{Context, Result, ensure};
use std::path::Path;

fn config() -> Result<Config> {
    let config: Config =
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/config.json")))?;
    config.validate()?;
    Ok(config)
}
fn privileged() -> Result<()> {
    ensure!(
        nix::unistd::geteuid().is_root(),
        "updates require root (use the systemd service or sudo)"
    );
    nix::sys::stat::umask(nix::sys::stat::Mode::from_bits_truncate(0o022));
    Ok(())
}
/// Root only, after the umask is fixed; configuration is never caller supplied.
fn privileged_config() -> Result<Config> {
    privileged()?;
    config()
}
fn print(value: impl std::fmt::Display) -> Result<i32> {
    println!("{value}");
    Ok(0)
}
const HELP: &str = "update-worker: generation-read JSON | package-policy JSON | check-packages | package-status --json | resolve-packages | verify-package-plan FILE | rollback-generation /nix/store/SYSTEM | retain-current | capture-generation SYSTEM | status [--json] | application-status --json | source preflight ROOT | source prepare ROOT DEST MANIFEST | source verify ROOT MANIFEST | source archive ROOT DEST [REVISION] | host-name | check | check-all [daily] | update PLAN | recover | reboot | approve-current /absolute/manifest [/absolute/deployed.lock] | ai-update | ai-stale | check-applications | check-runtime | export-state";

pub async fn worker(args: &[String]) -> Result<i32> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    if let Some(code) = inspect(&words, args).await? {
        return Ok(code);
    }
    if let Some(code) = administer(&words).await? {
        return Ok(code);
    }
    let job = Job::parse(args)?;
    let config = config()?;
    if job == Job::Runtime {
        worker::check_runtime(&config)?;
        return print("Update worker runtime is complete.");
    }
    privileged()?;
    worker::execute(&config, job).await
}

/// Read-only commands: never privileged, never mutating.
async fn inspect(words: &[&str], args: &[String]) -> Result<Option<i32>> {
    let code = match words {
        [] | ["--help"] => print(HELP)?,
        ["--version"] => print(concat!("update-worker ", env!("CARGO_PKG_VERSION")))?,
        ["package-policy", params] => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Query {
                package: String,
                store_path: Option<String>,
            }
            let query: Query = serde_json::from_str(params)?;
            let config = config()?;
            let view =
                crate::policy_service::view(&config, &query.package, query.store_path.as_deref())?;
            print(view)?
        }
        ["generation-read", params] => {
            let query = serde_json::from_str(params)?;
            print(crate::generations::read(&config()?, query).await?)?
        }
        ["package-status", "--json"] => {
            let config = config()?;
            let ledger = crate::availability::Ledger::load(&config.packages_directory())?;
            print(serde_json::to_string(&ledger)?)?
        }
        ["source", ..] => print(manifest::command(&config()?, &args[1..]).await?)?,
        // The flake attribute a rebuild builds: configuration, never caller input.
        ["host-name"] => print(config()?.host_name)?,
        ["status"] | ["status", "--json"] => {
            crate::status::print(&config()?, args.len() == 2).await?;
            0
        }
        ["application-status", "--json"] => {
            let config = config()?;
            // Metadata-only input for the user-owned application catalog. No system
            // commands, release checks, evaluation, installation or privilege needed.
            print(serde_json::json!({"schema_version":1,
                "applications":crate::application_releases::report(&config),
                "tools":vendor::reports(&config)}))?
        }
        _ => return Ok(None),
    };
    Ok(Some(code))
}

/// Root commands outside the job lanes. Each owns its own locks.
async fn administer(words: &[&str]) -> Result<Option<i32>> {
    let command = match words {
        [
            "rollback-generation" | "capture-generation" | "verify-package-plan",
            _,
        ]
        | ["retain-current" | "policy-service" | "resolve-packages" | "check-packages"]
        | [
            "export-state" | "check-applications" | "reboot" | "action-service"
            | "recover-deployment",
        ] => words,
        _ => return Ok(None),
    };
    let config = privileged_config()?;
    administer_as(&config, command).await.map(Some)
}

/// An admitted root command with the installed configuration. Like the job
/// lanes, SIGTERM/SIGINT only mark the runner cancelled: the command finishes
/// its own cleanup (an activation, a recovery journal, process groups) and
/// releases its locks before the worker exits with 143.
pub async fn administer_as(config: &Config, command: &[&str]) -> Result<i32> {
    if command == ["policy-service"] {
        // Synchronous and subprocess-free; every write is an atomic replacement
        // under locks the kernel releases. Default signal death is a clean
        // stop, and a stalled client must not be able to defer it.
        crate::policy_service::serve(config)?;
        return Ok(0);
    }
    let runner = config.runner();
    let result = runner.supervise(admit(config, &runner, command)).await?;
    if runner.cancelled.load(std::sync::atomic::Ordering::SeqCst) {
        if let Err(error) = result {
            eprintln!("Update worker failed: {error:#}");
        }
        return Ok(143);
    }
    result
}

async fn admit(config: &Config, runner: &crate::process::Runner, command: &[&str]) -> Result<i32> {
    let code = match command {
        ["rollback-generation", system] => {
            crate::rollback::activate(config, runner, Path::new(system)).await?;
            0
        }
        ["capture-generation", system] => {
            crate::generations::capture(config, runner, Path::new(system)).await?;
            0
        }
        ["verify-package-plan", path] => {
            let plan = crate::fs::read_json(Path::new(path))?.context("package plan missing")?;
            crate::package_plan::verify(config, &plan, crate::job::now())?;
            0
        }
        ["retain-current"] => {
            // Checked rebuild holds the deployment lock throughout this command.
            crate::rollback::recover(config, runner).await?;
            crate::rollback::retain_previous(config, runner, &config.active_system).await?;
            0
        }
        ["recover-deployment"] => {
            // The interactive rebuild holds the deployment lock, before it
            // captures sources or resolves a new plan.
            crate::rollback::recover(config, runner).await?;
            crate::transaction::recover(config, runner).await?;
            0
        }
        ["resolve-packages"] => {
            let _check = crate::pending::begin_check(config, false)?;
            let ledger = crate::availability::discover(config, runner).await?;
            ensure!(
                ledger.errors.is_empty(),
                "package discovery failed: {:?}",
                ledger.errors
            );
            observe_inputs(config, runner).await;
            if let Err(error) = check_rebuild_releases(config, runner).await {
                eprintln!("Rebuild release check failed: {error:#}");
            }
            let plan = crate::package_plan::make(config, crate::job::now())?;
            print(serde_json::to_string(&plan)?)?
        }
        ["check-packages"] => {
            let ledger = crate::availability::discover(config, runner).await?;
            let inputs = observe_inputs(config, runner).await;
            i32::from(!ledger.errors.is_empty() || !inputs)
        }
        ["export-state"] => {
            crate::storage::export(config)?;
            0
        }
        ["reboot"] => {
            crate::update::reboot(config, runner).await?;
            0
        }
        ["action-service"] => {
            crate::actions::serve(config, runner).await?;
            0
        }
        ["check-applications"] => crate::application_releases::check(config).await?,
        _ => anyhow::bail!("unsupported administrative command"),
    };
    Ok(code)
}

async fn check_rebuild_releases(config: &Config, runner: &crate::process::Runner) -> Result<()> {
    let application = crate::application_releases::check(config).await;
    let client = vendor::discovery::Http::new(&config.vendor.ca_bundle, runner)?;
    let tools = worker::check_tools(config, runner, &client).await;
    let code = application.context("application releases")?;
    ensure!(
        code == 0,
        "application release check finished with status {code}"
    );
    tools.context("AI tool releases")
}
/// Base-input day counts are display evidence: a failed observation is recorded
/// per input and never fails package resolution. True when every input was read.
async fn observe_inputs(config: &Config, runner: &crate::process::Runner) -> bool {
    match crate::upstream::observe(config, runner).await {
        Ok(ledger) => ledger.inputs.values().all(|record| record.error.is_none()),
        Err(error) => {
            eprintln!("Base input observation unavailable: {error:#}");
            false
        }
    }
}
pub async fn ai(args: &[String]) -> Result<i32> {
    if args == ["--help"] || args.is_empty() {
        println!(
            "ai-tools: update|check [claude|codex|antigravity|pi|t3|all] | rollback TOOL | resume TOOL | retry TOOL | stale | status [--json]"
        );
        return Ok(if args.is_empty() { 2 } else { 0 });
    }
    if args == ["--version"] {
        println!("ai-tools {}", env!("CARGO_PKG_VERSION"));
        return Ok(0);
    }
    let operation = match Operation::parse(args) {
        Ok(operation) => operation,
        Err(error) => {
            eprintln!("ai-tools: {error}");
            return Ok(2);
        }
    };
    let config = config()?;
    if let Operation::Status(json) = operation {
        print_status(&config, json)?;
        return Ok(0);
    }
    privileged()?;
    if let Operation::Retry(tool) = operation {
        vendor::control(&config, &operation)?;
        return worker::execute(&config, Job::Vendor(Operation::Update(vec![tool], false))).await;
    }
    if matches!(operation, Operation::Rollback(_) | Operation::Resume(_)) {
        vendor::control(&config, &operation)?;
        return Ok(0);
    }
    worker::execute(&config, Job::Vendor(operation)).await
}
fn print_status(config: &Config, json: bool) -> Result<()> {
    let states = vendor::reports(config);
    if json {
        println!("{}", serde_json::to_string_pretty(&states)?);
        return Ok(());
    }
    for state in states {
        let stamp = |value: Option<u64>| value.map_or("never".into(), |v| v.to_string());
        println!(
            "{:7} installed={} latest={} phase={}{}\n        checked={} activated={} (Unix seconds)",
            state.tool.name(),
            state
                .installed_version
                .as_deref()
                .unwrap_or("bootstrap fallback"),
            state.latest_version.as_deref().unwrap_or("unknown"),
            state.phase.as_str(),
            if state.stale { " (stale check)" } else { "" },
            stamp(state.last_successful_check),
            stamp(state.last_activation)
        );
        if let Some(error) = state.error {
            println!("        {error}");
        }
    }
    Ok(())
}
pub fn exit(result: Result<i32>) -> ! {
    let code = result.unwrap_or_else(|error| {
        eprintln!("Update worker failed: {error:#}");
        1
    });
    std::process::exit(code)
}

/// Dedicated socket-activated reader: no worker dispatch or caller configuration.
pub fn observation_reader() -> Result<i32> {
    ensure!(
        std::env::args_os().len() == 1,
        "Observation reader takes no arguments"
    );
    ensure!(
        nix::unistd::geteuid().is_root(),
        "Observation reader requires system ownership"
    );
    let config = config()?;
    ensure!(
        config
            .state_directory
            .join(shelllist_update_store::FILE_NAME)
            == Path::new(shelllist_update_store::public::DATABASE),
        "Unsupported observation directory"
    );
    shelllist_update_store::public::serve(
        &config.state_directory,
        std::io::stdin().lock(),
        std::io::stdout().lock(),
    )?;
    Ok(0)
}
