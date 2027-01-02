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
const HELP: &str = "update-worker: read | check-packages | resolve-packages | verify-package-plan FILE | rollback-generation /nix/store/SYSTEM | retain-current | capture-generation SYSTEM | status | source preflight ROOT | source prepare ROOT DEST MANIFEST | source verify ROOT MANIFEST | source archive ROOT DEST [REVISION] | host-name | check | check-all [daily] | build-pending | update PLAN | recover | reboot | approve-current /absolute/manifest [/absolute/deployed.lock] | ai-update | ai-stale | check-applications | check-runtime";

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
        [] | ["--help"] => print(HELP),
        ["--version"] => print(concat!("update-worker ", env!("CARGO_PKG_VERSION"))),
        ["read"] => read(config()?).await,
        ["source", ..] => print(manifest::command(&config()?, &args[1..]).await?),
        // The flake attribute a rebuild builds: configuration, never caller input.
        ["host-name"] => print(config()?.host_name),
        ["status"] => {
            log_to_stderr();
            crate::status::print(&config()?).await.map(|()| 0)
        }
        _ => return Ok(None),
    };
    code.map(Some)
}

/// For the program that started it, over the connection on its standard input.
pub async fn read(config: Config) -> Result<i32> {
    log_to_stderr();
    crate::reader::serve(config, crate::connection::accepted()?).await?;
    Ok(0)
}

/// What is worth a warning and ends nothing goes to the journal, or to the terminal of who
/// started this. The standard output may be a connection. Each way into the worker calls it, and
/// some of them lead into another one.
pub(crate) fn log_to_stderr() {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_max_level(tracing::Level::WARN)
        // It is there already then.
        .try_init()
        .ok();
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
            "check-applications" | "reboot" | "action-service" | "recover-deployment"
            | "build-pending",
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
    log_to_stderr();
    let runner = config.runner();
    match command {
        ["action-service"] => {
            return answer(&runner, async |runner, stream| {
                crate::actions::serve(config, runner, stream).await
            })
            .await;
        }
        ["policy-service"] => {
            return answer(&runner, async |runner, stream| {
                crate::policy_service::serve(config, runner, stream).await
            })
            .await;
        }
        _ => {}
    }
    let result = runner.supervise(admit(config, &runner, command)).await?;
    if runner.cancelled.load(std::sync::atomic::Ordering::SeqCst) {
        if let Err(error) = result {
            eprintln!("Update worker failed: {error:#}");
        }
        return Ok(143);
    }
    result
}

/// A program of root that answers one connection. A signal only tells it to end: whoever is
/// connected hears that from it, a call that is under way is answered, and that is an end
/// like any other. A caller that is stalled cannot make it stay, see [`limits`].
///
/// [`limits`]: crate::connection::limits
async fn answer(
    runner: &crate::process::Runner,
    serve: impl AsyncFnOnce(&crate::process::Runner, tokio::net::UnixStream) -> Result<()>,
) -> Result<i32> {
    let serving = async { serve(runner, crate::connection::accepted()?).await };
    runner.supervise(serving).await??;
    Ok(0)
}

async fn admit(config: &Config, runner: &crate::process::Runner, command: &[&str]) -> Result<i32> {
    let done = |result: Result<()>| result.map(|()| 0);
    match command {
        ["rollback-generation", system] => {
            done(crate::rollback::activate(config, runner, Path::new(system)).await)
        }
        ["capture-generation", system] => {
            done(crate::generations::capture(config, runner, Path::new(system)).await)
        }
        ["verify-package-plan", path] => done(verify_package_plan(config, Path::new(path))),
        ["retain-current"] => {
            // Checked rebuild holds the deployment lock throughout this command.
            crate::rollback::recover(config, runner).await?;
            done(crate::rollback::retain_previous(config, runner, &config.active_system).await)
        }
        ["build-pending"] => done(crate::background::build(config, runner).await),
        ["recover-deployment"] => {
            // The interactive rebuild holds the deployment lock, before it
            // captures sources or resolves a new plan.
            crate::rollback::recover(config, runner).await?;
            done(crate::transaction::recover(config, runner).await)
        }
        ["resolve-packages"] => resolve_packages(config, runner).await,
        ["check-packages"] => {
            let ledger = crate::availability::discover(config, runner).await?;
            let inputs = observe_inputs(config, runner).await;
            Ok(i32::from(!ledger.errors.is_empty() || !inputs))
        }
        ["reboot"] => done(crate::update::reboot(config, runner).await),
        ["check-applications"] => crate::application_releases::check(config).await,
        _ => anyhow::bail!("unsupported administrative command"),
    }
}

fn verify_package_plan(config: &Config, path: &Path) -> Result<()> {
    let plan = crate::fs::read_json(path)?.context("package plan missing")?;
    crate::package_plan::verify(config, &plan, crate::job::now())
}

async fn resolve_packages(config: &Config, runner: &crate::process::Runner) -> Result<i32> {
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
    print(serde_json::to_string(&plan)?)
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
    log_to_stderr();
    if args == ["--help"] || args.is_empty() {
        println!(
            "ai-tools: update|check [claude|codex|antigravity|pi|t3|all] | rollback TOOL | resume TOOL | retry TOOL | stale | status"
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
    if operation == Operation::Status {
        print_status(&config);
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
fn print_status(config: &Config) {
    for state in vendor::reports(config) {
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
}
pub fn exit(result: Result<i32>) -> ! {
    let code = result.unwrap_or_else(|error| {
        eprintln!("Update worker failed: {error:#}");
        1
    });
    std::process::exit(code)
}

/// Dedicated socket-activated reader: no worker dispatch or caller configuration.
pub async fn observation_reader() -> Result<i32> {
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
    observe(&config).await
}

/// What the reader does once it knows that it is root and where the ledger is.
pub async fn observe(config: &Config) -> Result<i32> {
    use crate::connection::{Door, limits, may_ask, told_to_end};
    log_to_stderr();
    answer(&config.runner(), async |runner, stream| {
        let door = Door::Reads;
        ensure!(may_ask(config, door, &stream)?, "This caller may not read");
        let directory = &config.state_directory;
        let stop = told_to_end(runner);
        shelllist_update_store::public::serve(directory, stream, limits(door), stop).await
    })
    .await
}
