//! Job orchestration; only the CLI loads configuration and checks privileges.
use crate::{
    config::Config,
    job::{Job, Outcome, Status},
    process::Runner,
    system::System,
    vendor::{self, Operation, discovery::Http},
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
        "systemctl",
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
    status.notification_owner = config.notification_owner;
    let mut runner = config.runner();
    runner.timeout = job.timeout();
    // Register before any effect starts; cancellation is shared with subprocesses.
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    let result = {
        let operation = dispatch(config, &job, &runner, &mut status, metadata);
        tokio::pin!(operation);
        let cancelled = async {
            tokio::select! {
                _ = term.recv() => runner.cancelled.store(true, Ordering::SeqCst),
                _ = interrupt.recv() => runner.cancelled.store(true, Ordering::SeqCst),
                _ = tokio::time::sleep(runner.timeout) => runner.timed_out.store(true, Ordering::SeqCst),
            }
        };
        // Both futures are scoped to this job; dropping execute leaves no listener.
        tokio::select! { result = &mut operation => result, _ = cancelled => operation.await }
    };
    let mut outcome = match result {
        Ok(outcome) => outcome,
        Err(error) => {
            eprintln!("Update operation failed: {error:#}");
            Outcome {
                exit_code: 1,
                status_code: 1,
                error: Some(format!("{error:#}").chars().take(6000).collect()),
            }
        }
    };
    if runner.cancelled.load(Ordering::SeqCst) {
        outcome = Outcome::code(143);
    } else if runner.timed_out.load(Ordering::SeqCst) {
        outcome.exit_code = 1;
        outcome.status_code = 1;
        outcome
            .error
            .get_or_insert_with(|| "Update job timed out".into());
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
    if *job == Job::CheckOnly {
        // Observation never takes the deployment lock: a rebuild records its
        // own check while it still holds that lock.
        return Ok(Outcome::code(crate::pending::run(config, status)?));
    }
    let Job::Vendor(operation) = job else {
        return Ok(Outcome::code(
            System {
                config,
                runner,
                status,
            }
            .execute(job)
            .await?,
        ));
    };
    if let Some(metadata) = metadata {
        return vendor::batch(config, runner, status, operation, Some(metadata)).await;
    }
    let client = if matches!(operation, Operation::Update(..)) {
        Some(Http::new(&config.vendor.ca_bundle, runner)?)
    } else {
        None
    };
    vendor::batch(config, runner, status, operation, client.as_ref()).await
}
