//! Job orchestration; only the CLI loads configuration and checks privileges.
use crate::{
    ai::Ai,
    config::Config,
    job::{Job, Status},
    process::Runner,
    system::System,
};
use anyhow::{Result, ensure};
use std::sync::atomic::Ordering;

pub fn check_runtime(config: &Config) -> Result<()> {
    for program in [
        "git",
        "nix",
        "nix-env",
        "nix-store",
        "python3",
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
    let Some((_family, mut status)) = Status::start(&config.state_directory, &job)? else {
        return Ok(job.collision_code());
    };
    let mut runner = Runner::new(config.runtime_path.as_str());
    runner.timeout = job.timeout();
    // Register before any effect starts; cancellation is shared with subprocesses.
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    let result = {
        let operation = dispatch(config, &job, &runner, &mut status);
        tokio::pin!(operation);
        let cancelled = async {
            tokio::select! { _ = term.recv() => {}, _ = interrupt.recv() => {}, _ = tokio::time::sleep(runner.timeout) => {} }
            runner.cancelled.store(true, Ordering::SeqCst);
        };
        // Both futures are scoped to this job; dropping execute leaves no listener.
        tokio::select! { result = &mut operation => result, _ = cancelled => operation.await }
    };
    let code = match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("Update operation failed: {error:#}");
            if runner.cancelled.load(Ordering::SeqCst) {
                143
            } else {
                1
            }
        }
    };
    status.finish(code)?;
    Ok(code)
}

async fn dispatch(config: &Config, job: &Job, runner: &Runner, status: &mut Status) -> Result<i32> {
    let mut ai = Ai {
        config,
        runner,
        status,
    };
    match job {
        Job::AiUpdate => ai.update().await?,
        Job::AiStale => ai.stale().await?,
        _ => {
            return System {
                config,
                runner,
                status,
            }
            .execute(job)
            .await;
        }
    }
    Ok(0)
}
