use anyhow::{Result, ensure};
use std::{sync::atomic::Ordering, time::Duration};
use update_worker::{
    ai::Ai,
    config::Config,
    fs::{lock, private_directory},
    job::{Job, Status},
    process::Runner,
    system::System,
};

#[tokio::main]
async fn main() {
    let result = run().await;
    let code = match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("Update worker failed: {error:#}");
            1
        }
    };
    std::process::exit(code);
}
async fn run() -> Result<i32> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments == ["--help"] || arguments.is_empty() {
        println!(
            "update-worker: check-delayed [manual|auto] | run-delayed | catch-up-delayed | apply-delayed | approve-current /absolute/manifest | ai-update | ai-stale | check-runtime"
        );
        return Ok(0);
    }
    if arguments == ["--version"] {
        println!("update-worker {}", env!("CARGO_PKG_VERSION"));
        return Ok(0);
    }
    let job = Job::parse(&arguments)?;
    let config: Config =
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/config.json")))?;
    config.validate()?;
    if job == Job::Runtime {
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
        println!("Update worker runtime is complete.");
        return Ok(0);
    }
    ensure!(
        nix::unistd::geteuid().is_root(),
        "updates must run through the privileged systemd service"
    );
    nix::sys::stat::umask(nix::sys::stat::Mode::from_bits_truncate(0o022));
    private_directory(&config.state_directory)?;
    let jobs = config.state_directory.join("jobs");
    private_directory(&jobs)?;
    let Some(_family) = lock(&jobs.join(format!("{}.lock", job.family())), true)? else {
        return Ok(if matches!(job, Job::Approve(_)) {
            75
        } else {
            0
        });
    };
    let mut status = Status::new(jobs.join(format!("{}.json", job.lane())), &job)?;
    status.save()?;
    let mut runner = Runner::new(config.runtime_path.clone());
    let duration = if job.family() == "ai-tools" {
        7200
    } else {
        21600
    };
    runner.timeout = Duration::from_secs(duration);
    // Install handlers before any effect can start; no spawn-to-handler window.
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    let flag = runner.cancelled.clone();
    let listener = tokio::spawn(async move {
        tokio::select! { _ = term.recv() => {}, _ = interrupt.recv() => {}, _ = tokio::time::sleep(Duration::from_secs(duration)) => {} }
        flag.store(true, Ordering::SeqCst);
    });
    let result: Result<i32> = async {
        if job.family() == "ai-tools" {
            let mut ai = Ai {
                config: &config,
                runner: &runner,
                status: &mut status,
            };
            if job == Job::AiUpdate {
                ai.update().await?;
            } else {
                ai.stale().await?;
            }
        } else {
            // Interactive rebuild already holds the deployment lock when approving.
            let _deployment = if matches!(job, Job::Approve(_)) {
                None
            } else {
                match lock(&config.deployment_lock, false)? {
                    Some(lock) => Some(lock),
                    None => {
                        status.phase(update_worker::job::Phase::Skipped)?;
                        return Ok(0);
                    }
                }
            };
            let Some(_legacy) = lock(&config.state_directory.join("update.lock"), true)? else {
                status.phase(update_worker::job::Phase::Skipped)?;
                return Ok(if matches!(job, Job::Approve(_)) {
                    75
                } else {
                    0
                });
            };
            System {
                config: &config,
                runner: &runner,
                status: &mut status,
            }
            .execute(&job)
            .await?;
        }
        Ok(0)
    }
    .await;
    listener.abort();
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
