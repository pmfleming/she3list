use std::time::Duration;

fn main() -> std::io::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let runtime = tokio::runtime::Runtime::new()?;
    let result = runtime.block_on(update_worker::cli::worker(&args));
    // Whoever asked has left. What is still being read ends here, with the programs that it
    // has started.
    runtime.shutdown_timeout(Duration::from_millis(100));
    update_worker::cli::exit(result)
}
