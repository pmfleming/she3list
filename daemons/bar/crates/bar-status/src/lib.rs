//! Static status service assembly. Native bindings belong only to this owner's providers.
/// Run the resident owner.
pub async fn run() -> anyhow::Result<()> {
    bar_daemon_core::run_daemon(bar_daemon_core::NativeProviders {
        audio: Some(std::sync::Arc::new(bar_audio_native::Provider)),
        ..Default::default()
    })
    .await
}
