#[tokio::main(flavor = "current_thread")]
async fn main() {
    update_worker::cli::exit(update_worker::cli::observation_reader().await)
}
