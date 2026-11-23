//! Job orchestration; only the CLI loads configuration and checks privileges.
use crate::{
    config::Config,
    job::{Job, Outcome, Status},
    process::Runner,
    system::System,
    vendor::{self, Operation, discovery::Http},
};
use anyhow::{Context, Result, ensure};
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
    let _check = if let Job::CheckAll { daily } = job {
        let Some(held) = crate::pending::begin_check(config, daily)? else {
            return Ok(0);
        };
        Some(held)
    } else {
        None
    };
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
    if matches!(job, Job::CheckAll { .. }) {
        return check_all(config, runner, status, metadata).await;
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

async fn check_all<M: vendor::discovery::Metadata>(
    config: &Config,
    runner: &Runner,
    status: &mut Status,
    metadata: Option<&M>,
) -> Result<Outcome> {
    use crate::job::Phase;
    status.phase(Phase::Checking)?;
    let mut errors = Vec::new();
    let mut report = |source: &str, result: Result<()>| {
        if let Err(error) = result {
            let detail: String = format!("{error:#}")
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(200)
                .collect();
            errors.push(format!("{source}: {detail}"));
        }
    };
    report(
        "Package versions",
        crate::availability::discover(config, runner)
            .await
            .and_then(|ledger| {
                ensure!(
                    ledger.errors.is_empty(),
                    "one or more package sources failed"
                );
                Ok(())
            }),
    );
    if runner.check_cancelled().is_ok() {
        report(
            "Base inputs",
            crate::upstream::observe(config, runner)
                .await
                .and_then(|ledger| {
                    ensure!(
                        ledger.inputs.values().all(|record| record.error.is_none()),
                        "one or more inputs failed"
                    );
                    Ok(())
                }),
        );
    }
    if runner.check_cancelled().is_ok() {
        report(
            "Application releases",
            crate::application_releases::check(config)
                .await
                .and_then(|code| {
                    ensure!(code == 0, "release check finished with status {code}");
                    Ok(())
                }),
        );
    }
    if runner.check_cancelled().is_ok() {
        let tools = match metadata {
            Some(metadata) => check_tools(config, runner, metadata).await,
            None => match Http::new(&config.vendor.ca_bundle, runner) {
                Ok(client) => check_tools(config, runner, &client).await,
                Err(error) => Err(error),
            },
        };
        report("AI tools", tools);
    }
    report("Check", runner.check_cancelled());
    let error = (!errors.is_empty()).then(|| errors.join("; "));
    crate::pending::finish(config, status, errors)?;
    let exit_code = i32::from(error.is_some());
    Ok(Outcome {
        exit_code,
        status_code: exit_code,
        error,
    })
}

pub(crate) async fn check_tools(
    config: &Config,
    runner: &Runner,
    metadata: &impl vendor::discovery::Metadata,
) -> Result<()> {
    let operation = Operation::Update(vendor::Tool::ALL.to_vec(), true);
    let Some((_family, mut status)) =
        Status::start(&config.state_directory, &Job::Vendor(operation.clone()))?
    else {
        anyhow::bail!("AI tool check is busy");
    };
    status.notification_owner = config.notification_owner;
    let outcome = vendor::batch(config, runner, &mut status, &operation, Some(metadata)).await;
    let outcome = outcome.unwrap_or_else(|error| Outcome {
        exit_code: 1,
        status_code: 1,
        error: Some(format!("{error:#}")),
    });
    let failure = (outcome.exit_code != 0).then(|| {
        outcome
            .error
            .clone()
            .unwrap_or_else(|| "release check failed".into())
    });
    status
        .finish_report(outcome)
        .context("record AI-tool check")?;
    if let Some(failure) = failure {
        anyhow::bail!("{failure}");
    }
    Ok(())
}
