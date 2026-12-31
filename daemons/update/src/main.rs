#[tokio::main]
async fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    update_worker::cli::exit(update_worker::cli::worker(&args).await)
}
