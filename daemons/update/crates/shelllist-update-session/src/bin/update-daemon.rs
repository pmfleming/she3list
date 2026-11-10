#[tokio::main]
async fn main() -> anyhow::Result<()> {
    shelllist_update_session::service::serve().await
}
