//! What the five session daemons have in common when they start.
pub use bar_api::Component;

/// Default diagnostics for owned implementation/provider crates only.
pub fn default_log_filter() -> &'static str {
    "bar_daemon=info,bar_daemon_core=info,bar_audio_native=info,bar_power_events=info,bar_sharing_native=info,shelllist_daemon_tokio=info,shelllist_hyprland=info"
}

/// Entrypoint shared by the component executables. Each has its own endpoint.
pub async fn main<F>(component: Component, run: fn() -> F) -> anyhow::Result<()>
where
    F: std::future::Future<Output = anyhow::Result<()>>,
{
    use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
    #[derive(Parser)]
    #[command(version)]
    struct Args {
        #[command(subcommand)]
        command: Command,
    }
    #[derive(Subcommand)]
    enum Command {
        Daemon,
        Client,
    }
    write_journal();
    let args = Args::from_arg_matches(&Args::command().name(component.name()).get_matches())?;
    match args.command {
        Command::Daemon => run().await,
        Command::Client => crate::client::run_component(component).await,
    }
}

/// The command line of a daemon that speaks no lines any more: it only runs.
pub async fn serve<F>(component: Component, run: fn() -> F) -> anyhow::Result<()>
where
    F: std::future::Future<Output = anyhow::Result<()>>,
{
    use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
    #[derive(Parser)]
    #[command(version)]
    struct Args {
        #[command(subcommand)]
        command: Command,
    }
    #[derive(Subcommand)]
    enum Command {
        /// Run the daemon of this session.
        Daemon,
    }
    write_journal();
    let args = Args::from_arg_matches(&Args::command().name(component.name()).get_matches())?;
    match args.command {
        Command::Daemon => run().await,
    }
}

fn write_journal() {
    use std::io::IsTerminal;
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| default_log_filter().into()),
        )
        .init();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn streams_have_one_process_owner() {
        assert_eq!(Component::stream_owner("new-domain.changed"), None);
        assert!(!Component::Bar.owns_stream("new-domain.changed"));
        for stream in crate::protocol::STREAMS {
            assert_eq!(
                [
                    Component::Bar,
                    Component::Notifications,
                    Component::Power,
                    Component::Compositor,
                    Component::Activity
                ]
                .iter()
                .filter(|c| c.owns_stream(stream))
                .count(),
                1,
                "{stream}"
            );
        }
        for method in crate::protocol::METHODS
            .iter()
            .filter(|m| **m != "bar.snapshot")
        {
            assert_eq!(
                [
                    Component::Bar,
                    Component::Notifications,
                    Component::Power,
                    Component::Compositor,
                    Component::Activity
                ]
                .iter()
                .filter(|c| c.owns_method(method))
                .count(),
                1,
                "{method}"
            );
        }
        assert!(!Component::Bar.owns_method("notifications.invoke"));
        assert!(!Component::Notifications.owns_method("media.operation"));
    }
    #[tokio::test]
    async fn component_snapshots_and_calls_reject_foreign_domains() {
        for component in [
            Component::Bar,
            Component::Notifications,
            Component::Power,
            Component::Compositor,
            Component::Activity,
        ] {
            let state = crate::state::StateStore::for_component(component);
            let api = crate::api::ApiService::new(
                state.clone(),
                None,
                crate::activity::notifications::service::NotificationService::remote(),
                crate::media::MediaService::default(),
                crate::brightness::BrightnessService::new(state.clone()),
            );
            let value = api.dispatch("bar.snapshot", serde_json::json!({})).await;
            let keys = value["data"]["snapshot"].as_object().unwrap();
            assert_eq!(keys.len(), component.streams().len());
            assert_eq!(
                keys.contains_key("notifications"),
                component == Component::Notifications
            );
            let foreign = if component == Component::Notifications {
                "audio.changed"
            } else {
                "notifications.changed"
            };
            assert_eq!(
                api.dispatch("bar.snapshot", serde_json::json!({"streams":[foreign]}))
                    .await["ok"],
                false
            );
        }
    }
}
