//! Job orchestration; only the CLI loads configuration and checks privileges.
use crate::{
    config::Config,
    job::{Job, Outcome, Status},
    process::Runner,
    system::System,
    vendor::{self, Operation, Tool, discovery::Http},
};
use anyhow::{Result, ensure};
use std::sync::atomic::Ordering;

pub fn check_runtime(config: &Config) -> Result<()> {
    for program in [
        "git",
        "nix",
        "nix-env",
        "nix-store",
        "nix-build",
        "runuser",
        "notify-send",
    ] {
        ensure!(
            config
                .runtime_path
                .split(':')
                .any(|p| std::path::Path::new(p).join(program).is_file()),
            "missing runtime executable: {program}"
        );
    }
    Ok(())
}

pub async fn execute(config: &Config, job: Job) -> Result<i32> {
    execute_with_metadata::<Http>(config, job, None).await
}

/// Library injection for offline fixtures; the installed CLI always uses Http.
pub async fn execute_with_metadata<M: vendor::discovery::Metadata>(
    config: &Config,
    job: Job,
    metadata: Option<&M>,
) -> Result<i32> {
    let Some((_family, mut status)) = Status::start(&config.state_directory, &job)? else {
        eprintln!("Another {} update operation is running", job.family());
        return Ok(job.collision_code());
    };
    let mut runner = Runner::new(config.runtime_path.as_str());
    runner.timeout = job.timeout();
    // Register before any effect starts; cancellation is shared with subprocesses.
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    let result = {
        let operation = dispatch(config, &job, &runner, &mut status, metadata);
        tokio::pin!(operation);
        let cancelled = async {
            tokio::select! { _ = term.recv() => {}, _ = interrupt.recv() => {}, _ = tokio::time::sleep(runner.timeout) => {} }
            runner.cancelled.store(true, Ordering::SeqCst);
        };
        // Both futures are scoped to this job; dropping execute leaves no listener.
        tokio::select! { result = &mut operation => result, _ = cancelled => operation.await }
    };
    let mut outcome = match result {
        Ok(outcome) => outcome,
        Err(error) => {
            eprintln!("Update operation failed: {error:#}");
            Outcome::code(1)
        }
    };
    if runner.cancelled.load(Ordering::SeqCst) {
        outcome = Outcome::code(143);
    }
    let code = outcome.exit_code;
    status.finish_report(outcome)?;
    Ok(code)
}

async fn dispatch<M: vendor::discovery::Metadata>(
    config: &Config,
    job: &Job,
    runner: &Runner,
    status: &mut Status,
    metadata: Option<&M>,
) -> Result<Outcome> {
    let operation = match job {
        Job::AiUpdate => Operation::Update(Tool::ALL.to_vec(), false),
        Job::AiStale => Operation::Stale,
        Job::Vendor(operation) => operation.clone(),
        _ => {
            return Ok(Outcome::code(
                System {
                    config,
                    runner,
                    status,
                }
                .execute(job)
                .await?,
            ));
        }
    };
    if let Some(metadata) = metadata {
        return vendor::batch(config, runner, status, &operation, Some(metadata)).await;
    }
    let client = if matches!(operation, Operation::Update(..)) {
        Some(Http::new(&config.vendor.ca_bundle, runner)?)
    } else {
        None
    };
    vendor::batch(config, runner, status, &operation, client.as_ref()).await
}
