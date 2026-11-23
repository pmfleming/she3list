//! Genuine StatusNotifierItem; ksni owns the D-Bus menu and watcher recovery.

pub(super) struct Guard(ksni::Handle<Tray>);
impl Drop for Guard {
    fn drop(&mut self) {
        // shutdown sends immediately; awaiting it is optional. Cancellation of
        // the monitor must remove the item, not leave a detached tray service.
        self.0.shutdown();
    }
}
impl Guard {
    /// Always current, independent of whether a notification was dismissed.
    pub(super) async fn summarize(&self, summary: String) {
        self.0
            .update(|tray| {
                if tray.summary != summary {
                    tray.summary = summary;
                }
            })
            .await;
    }
}

pub(super) async fn start() -> anyhow::Result<Guard> {
    use ksni::TrayMethods;
    Ok(Guard(
        Tray {
            summary: String::new(),
        }
        .assume_sni_available(true)
        .spawn()
        .await?,
    ))
}

pub(super) struct Tray {
    summary: String,
}
/// "6 pending · most behind 128 d · reboot needed", or the plain description.
pub(super) fn description(summary: &str) -> String {
    if summary.is_empty() {
        "Review recent system and AI-tool updates".into()
    } else {
        summary.into()
    }
}
impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "shelllist-updates".into()
    }
    fn title(&self) -> String {
        "Shelllist Updates".into()
    }
    fn category(&self) -> ksni::Category {
        ksni::Category::SystemServices
    }
    fn status(&self) -> ksni::Status {
        ksni::Status::Active
    }
    fn icon_name(&self) -> String {
        "shelllist-updates".into()
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "Shelllist Updates".into(),
            description: description(&self.summary),
            ..Default::default()
        }
    }
    fn activate(&mut self, _: i32, _: i32) {
        launch();
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        vec![
            ksni::menu::StandardItem {
                label: "Open update history".into(),
                activate: Box::new(|_| launch()),
                ..Default::default()
            }
            .into(),
        ]
    }
}
fn launch() {
    let token = ksni::current_xdg_activation_token();
    tokio::spawn(async move {
        if let Err(error) = super::open("", token.as_deref()).await {
            tracing::warn!(%error, "Could not open Updates");
        }
    });
}
