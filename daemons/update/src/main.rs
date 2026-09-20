use anyhow::{Result, ensure};
use update_worker::{config::Config, job::Job, worker};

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
        worker::check_runtime(&config)?;
        println!("Update worker runtime is complete.");
        return Ok(0);
    }
    ensure!(
        nix::unistd::geteuid().is_root(),
        "updates must run through the privileged systemd service"
    );
    nix::sys::stat::umask(nix::sys::stat::Mode::from_bits_truncate(0o022));
    worker::execute(&config, job).await
}
