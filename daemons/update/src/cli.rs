//! Native entry points share immutable configuration, never caller overrides.
use crate::{
    config::Config,
    job::Job,
    manifest,
    vendor::{self, Operation},
    worker,
};
use anyhow::{Context, Result, ensure};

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
pub async fn worker(args: &[String]) -> Result<i32> {
    if let [operation, system] = args
        && operation == "rollback-generation"
    {
        privileged()?;
        let config = config()?;
        crate::rollback::activate(
            &config,
            &crate::process::Runner::new(config.runtime_path.as_str()),
            std::path::Path::new(system),
        )
        .await?;
        return Ok(0);
    }
    if args == ["retain-current"] {
        privileged()?;
        let config = config()?;
        // Checked rebuild holds the deployment lock throughout this command.
        crate::rollback::recover(
            &config,
            &crate::process::Runner::new(config.runtime_path.as_str()),
        )
        .await?;
        crate::rollback::retain_previous(
            &config,
            &crate::process::Runner::new(config.runtime_path.as_str()),
            &config.active_system,
        )
        .await?;
        return Ok(0);
    }
    if args == ["policy-service"] {
        privileged()?;
        crate::policy_service::serve(&config()?)?;
        return Ok(0);
    }
    if let [operation, params] = args
        && operation == "package-policy"
    {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Query {
            package: String,
            store_path: Option<String>,
        }
        let query: Query = serde_json::from_str(params)?;
        println!(
            "{}",
            crate::policy_service::view(&config()?, &query.package, query.store_path.as_deref())?
        );
        return Ok(0);
    }
    if let [operation, params] = args
        && operation == "generation-read"
    {
        let query = serde_json::from_str(params)?;
        println!("{}", crate::generations::read(&config()?, query).await?);
        return Ok(0);
    }
    if let [operation, system] = args
        && operation == "capture-generation"
    {
        privileged()?;
        let config = config()?;
        crate::generations::capture(
            &config,
            &crate::process::Runner::new(config.runtime_path.as_str()),
            std::path::Path::new(system),
        )
        .await?;
        return Ok(0);
    }
    if args == ["resolve-packages"] {
        let config = config()?;
        privileged()?;
        let ledger = crate::availability::discover(
            &config,
            &crate::process::Runner::new(config.runtime_path.as_str()),
        )
        .await?;
        ensure!(
            ledger.errors.is_empty(),
            "package discovery failed: {:?}",
            ledger.errors
        );
        println!(
            "{}",
            serde_json::to_string(&crate::package_plan::make(&config, crate::job::now())?)?
        );
        return Ok(0);
    }
    if let [operation, path] = args
        && operation == "verify-package-plan"
    {
        privileged()?;
        let plan =
            crate::fs::read_json(std::path::Path::new(path))?.context("package plan missing")?;
        crate::package_plan::verify(&config()?, &plan, crate::job::now())?;
        return Ok(0);
    }
    if args == ["package-status", "--json"] {
        let config = config()?;
        println!(
            "{}",
            serde_json::to_string(&crate::availability::Ledger::load(
                &config.state_directory.join("packages")
            )?)?
        );
        return Ok(0);
    }
    if args == ["check-packages"] {
        let config = config()?;
        privileged()?;
        let ledger = crate::availability::discover(
            &config,
            &crate::process::Runner::new(config.runtime_path.as_str()),
        )
        .await?;
        return Ok(if ledger.errors.is_empty() { 0 } else { 1 });
    }
    if args == ["--help"] || args.is_empty() {
        println!(
            "update-worker: generation-read JSON | package-policy JSON | check-packages | package-status --json | resolve-packages | verify-package-plan FILE | rollback-generation /nix/store/SYSTEM | retain-current | capture-generation SYSTEM | status [--json] | application-status --json | source preflight ROOT | source prepare ROOT DEST MANIFEST | source verify ROOT MANIFEST | check-delayed [manual|auto] | run-delayed | catch-up-delayed | apply-delayed | approve-current /absolute/manifest | ai-update | ai-stale | check-applications | check-runtime | export-state"
        );
        return Ok(0);
    }
    if args == ["--version"] {
        println!("update-worker {}", env!("CARGO_PKG_VERSION"));
        return Ok(0);
    }
    if args.first().is_some_and(|arg| arg == "source") {
        println!("{}", manifest::command(&config()?, &args[1..]).await?);
        return Ok(0);
    }
    if args == ["status"] || args == ["status", "--json"] {
        crate::status::print(&config()?, args.len() == 2).await?;
        return Ok(0);
    }
    if args == ["application-status", "--json"] {
        let config = config()?;
        // Metadata-only input for the user-owned application catalog. No system
        // commands, release checks, evaluation, installation or privilege needed.
        println!(
            "{}",
            serde_json::json!({"schema_version":1,
            "applications":crate::application_releases::report(&config),
            "tools":vendor::reports(&config)})
        );
        return Ok(0);
    }
    if args == ["export-state"] {
        privileged()?;
        crate::storage::export(&config()?)?;
        return Ok(0);
    }
    if args == ["check-applications"] {
        let config = config()?;
        privileged()?;
        return crate::application_releases::check(&config).await;
    }
    let job = Job::parse(args)?;
    let config = config()?;
    if job == Job::Runtime {
        worker::check_runtime(&config)?;
        println!("Update worker runtime is complete.");
        return Ok(0);
    }
    privileged()?;
    worker::execute(&config, job).await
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
            == std::path::Path::new(shelllist_update_store::public::DATABASE),
        "Unsupported observation directory"
    );
    shelllist_update_store::public::serve(
        &config.state_directory,
        std::io::stdin().lock(),
        std::io::stdout().lock(),
    )?;
    Ok(0)
}
