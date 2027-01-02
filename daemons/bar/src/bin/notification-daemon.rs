fn main() -> anyhow::Result<()> {
    bar_daemon_core::take_notify_socket();
    start()
}

#[tokio::main]
async fn start() -> anyhow::Result<()> {
    bar_notification::main().await
}
