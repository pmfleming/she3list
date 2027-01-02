//! Conservative local extraction. Targets never come back from the UI and never
//! pass through a shell; sender-defined actions retain their original semantics.
use anyhow::{Context, Result, ensure};
use app_api::{
    AppDaemon,
    applications::Execute,
    model::OperationStatus,
    params::{ApplicationAction, ExecuteParams},
};
pub(super) use bar_api::notifications::active::ContextAction;
use bar_api::notifications::active::NotHandled;
use regex::Regex;
use serde_json::{Value, json};
use shelllist_daemon_core::{BlockingCaller, api::Daemon as _, socket::Event};
use shelllist_daemon_tokio::frames::say;
use std::{
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::Duration,
};

use crate::activity::refusal::Cause;

const UNKNOWN: &str = "Notification action outcome unknown; do not automatically retry";

pub(super) enum Target {
    Code(String),
    Number(String),
    Link(String),
    Join(String),
    Focus(String),
}
impl Target {
    pub(super) fn key(&self) -> &'static str {
        self.metadata().0
    }

    fn metadata(&self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Code(_) => ("copy-code", "Copy code", "content_copy"),
            Self::Number(_) => ("copy-number", "Copy number", "content_copy"),
            Self::Link(_) => ("open-link", "Open link", "open_in_new"),
            Self::Join(_) => ("join", "Join", "videocam"),
            Self::Focus(_) => ("focus", "Open application", "open_in_new"),
        }
    }

    pub(super) fn descriptor(&self) -> ContextAction {
        let (key, label, icon) = self.metadata();
        ContextAction {
            key: key.into(),
            label: label.into(),
            icon: icon.into(),
        }
    }
}
static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[0-9]{4,8}\b").unwrap());
static PHONE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\+[0-9][0-9 ()-]{6,24}[0-9]").unwrap());

// Repeated identical targets are unambiguous; stop at the first distinct one.
fn unique<T: PartialEq>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|value| value == first).then_some(first)
}

fn link(word: &str) -> Option<reqwest::Url> {
    let candidate = word.trim_end_matches(['.', ',', ';', '!', ')', ']']);
    if candidate.len() > 4096
        || !candidate.starts_with("https://") && !candidate.starts_with("http://")
    {
        return None;
    }
    let url = reqwest::Url::parse(candidate).ok()?;
    (url.host_str().is_some() && url.username().is_empty() && url.password().is_none())
        .then_some(url)
}

fn meeting(url: &reqwest::Url) -> bool {
    if url.scheme() != "https" {
        return false;
    }
    match url.host_str().unwrap_or_default() {
        "meet.google.com" | "meet.jit.si" => url.path().len() > 1,
        "teams.microsoft.com" | "teams.live.com" => url.path().starts_with("/l/meetup-join/"),
        host if host == "zoom.us" || host.ends_with(".zoom.us") => {
            url.path().starts_with("/j/") || url.path().starts_with("/my/")
        }
        _ => false,
    }
}

pub(super) fn extract(summary: &str, body: &str) -> Vec<Target> {
    let text = format!("{summary}\n{body}");
    let lower = text.to_ascii_lowercase();
    let words = text.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''));
    let mut result: Vec<_> = unique(words.filter_map(link))
        .map(|url| {
            if meeting(&url) {
                Target::Join(url.into())
            } else {
                Target::Link(url.into())
            }
        })
        .into_iter()
        .collect();
    let code_context = [
        "verification code",
        "login code",
        "security code",
        "authentication code",
        "one-time",
        "one time",
        "passcode",
        "otp",
    ]
    .iter()
    .any(|s| lower.contains(s));
    // Links/numbers in a code message are not guessed as additional clipboard targets.
    let clipboard = if !code_context {
        unique(
            PHONE
                .find_iter(&text)
                .map(|m| m.as_str())
                .filter(|s| (8..=15).contains(&s.bytes().filter(u8::is_ascii_digit).count())),
        )
        .map(|number| Target::Number(number.into()))
    } else if lower.contains("https://") || lower.contains("http://") {
        None
    } else {
        unique(CODE.find_iter(&text).map(|m| m.as_str())).map(|code| Target::Code(code.into()))
    };
    result.extend(clipboard);
    result
}

async fn daemon_call(
    name: &str,
    path: &str,
    interface: &str,
    method: &str,
    params: Value,
) -> Result<Value> {
    tokio::time::timeout(Duration::from_secs(4), async {
        let connection = zbus::Connection::session().await?;
        let proxy = zbus::Proxy::new(&connection, name, path, interface).await?;
        let response: String = proxy.call("Call", &(method, params.to_string())).await?;
        let mut value: Value = serde_json::from_str(&response)?;
        ensure!(
            value["ok"] == true,
            "{}",
            value["error"]["message"]
                .as_str()
                .unwrap_or("Notification action failed")
        );
        Ok(value["data"].take())
    })
    .await
    .unwrap_or_else(|late| Err(Cause::Unconfirmed.after(late, UNKNOWN)))
}

pub(super) async fn execute(target: Target, seconds: u16) -> Result<bool> {
    let seconds = if matches!(&target, Target::Number(_)) {
        0
    } else {
        seconds
    };
    match target {
        Target::Focus(desktop) => {
            focus(&desktop).await?;
            Ok(false)
        }
        Target::Code(text) | Target::Number(text) => {
            // Numbers also use the memory-only publisher, with no automatic expiry.
            let value = daemon_call(
                "org.laufan.ClipDaemon",
                "/org/laufan/ClipDaemon",
                "org.laufan.ClipDaemon2",
                "clipboard.selection.publishSensitive",
                json!({"text": text, "expiry_seconds": seconds}),
            )
            .await?;
            if value["operation"]["status"] != "completed" {
                return Err(Cause::Unconfirmed.because("Clipboard ownership not confirmed"));
            }
            Ok(true)
        }
        Target::Link(url) | Target::Join(url) => {
            // Portal owns user consent and launch. Request admission is not a
            // claim that the remote meeting has connected.
            let connection = zbus::Connection::session().await?;
            let proxy = zbus::Proxy::new(
                &connection,
                "org.freedesktop.portal.Desktop",
                "/org/freedesktop/portal/desktop",
                "org.freedesktop.portal.OpenURI",
            )
            .await?;
            let options = std::collections::HashMap::<String, zbus::OwnedVariant>::new();
            let _: zbus::OwnedObjectPath = tokio::time::timeout(
                Duration::from_secs(3),
                proxy.call("OpenURI", &("", url, options)),
            )
            .await
            .map_err(|late| Cause::Unconfirmed.after(late, "Link handoff timed out"))??;
            Ok(false)
        }
    }
}

async fn focus(desktop: &str) -> Result<()> {
    let trusted = !desktop.is_empty()
        && desktop.len() <= 1024
        && !desktop.contains(['/', '\\'])
        && !desktop.chars().any(char::is_control);
    if !trusted {
        return Err(say(NotHandled::NoAction, "No trusted application identity"));
    }
    let target = format!("{}.desktop", desktop.trim_end_matches(".desktop"));
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is required")?;
    let socket = Path::new(&runtime).join(format!("{}.sock", AppDaemon::SOCKET));
    activate(socket, target).await
}

/// `app-daemon` checks that it is installed, and then focuses or launches it. This is done
/// when that has begun. The connection stays until it is over, because what it began would be
/// cancelled with it.
async fn activate(socket: PathBuf, target: String) -> Result<()> {
    let (begun, answer) = tokio::sync::oneshot::channel();
    // Not a thread of the runtime: the end of this daemon does not wait for it.
    std::thread::Builder::new()
        .name("activate".into())
        .spawn(move || follow(&socket, &target, begun))?;
    answer.await.context("Notification action failed")?
}

fn follow(socket: &Path, target: &str, begun: tokio::sync::oneshot::Sender<Result<()>>) {
    const PATIENCE: Duration = Duration::from_secs(4);
    let mut app = match BlockingCaller::connect(AppDaemon, socket, PATIENCE) {
        Ok(app) => app,
        Err(error) => {
            let _ = begun.send(Err(error.into()));
            return;
        }
    };
    let params = ExecuteParams::of(target, ApplicationAction::Activate);
    let rest = match app.call_then::<Execute>(&params, PATIENCE) {
        Ok((_, rest)) => rest,
        Err(why) => {
            let nothing_happened = why.nothing_happened();
            let why = anyhow::Error::new(why);
            let _ = begun.send(Err(if nothing_happened {
                why.context("Application was not opened")
            } else {
                Cause::Unconfirmed.after(why, UNKNOWN)
            }));
            return;
        }
    };
    let _ = begun.send(Ok(()));
    let mut last = None;
    let ended = rest.watch(|event| {
        if let Event::State(now) = event {
            last = Some(now.status);
        }
        ControlFlow::Continue(())
    });
    if last != Some(OperationStatus::Completed) {
        tracing::warn!(
            ?last,
            ?ended,
            "an application was not opened from its notification"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{Target, activate, extract};
    use app_api::{
        AppDaemon,
        applications::{Execute, Operation},
        examples,
        model::OperationStatus,
        params::ApplicationAction,
    };
    use futures::StreamExt as _;
    use shelllist_daemon_core::{
        CannotConnect,
        api::{Call as _, Daemon as _, Watch as _},
        socket::{Body, Opening},
    };
    use shelllist_daemon_tokio::frames::{
        Asker, Caller, Change, FrameLimits, FrameListener, FrameService, ServedMethod,
        ServedStream, Watched,
    };
    use std::{sync::Arc, time::Duration};
    use tokio::sync::Semaphore;

    /// An app daemon that only opens, and is done when it is told to.
    struct App {
        finish: Arc<Semaphore>,
        gone: Semaphore,
    }

    impl FrameService for App {
        const OPENING: Opening = AppDaemon::OPENING;

        fn method(&self, method: u16) -> Option<ServedMethod> {
            let then = Some(Operation::NUMBER);
            (method == Execute::NUMBER).then(|| ServedMethod::new(Execute::NAME, None, then))
        }

        fn stream(&self, _: u16) -> Option<ServedStream> {
            let (name, part) = (Operation::NAME, Operation::MOST_PART);
            Some(ServedStream { name, part })
        }

        async fn call(&self, asker: Asker, _: u16, parameters: Body) -> Body {
            let asked = Execute::read_params(&parameters).unwrap();
            assert_eq!(asked.target_id, "editor.desktop");
            assert_eq!(asked.action, ApplicationAction::Activate);
            asker.follow::<Execute>(&"one".into());
            let accepted = examples::operation(OperationStatus::Accepted);
            Execute::write_answer(&Ok(accepted)).unwrap()
        }

        async fn watch(&self, _: &Caller, _: u16, _: &Body) -> Result<Watched, Body> {
            let state = |status| Operation::write_state(&examples::operation(status)).unwrap();
            let finish = Arc::clone(&self.finish);
            let last = futures::stream::once(async move {
                finish.acquire().await.unwrap().forget();
                Change::Event(Arc::new(state(OperationStatus::Completed)))
            });
            Ok(Watched::new(state(OperationStatus::Running), last.boxed()))
        }

        async fn gone(&self, _: &Caller) {
            self.gone.add_permits(1);
        }
    }

    #[tokio::test]
    async fn an_application_is_opened_on_a_connection_that_stays_until_it_is_done() {
        // Not in `TMPDIR`: the path of a socket may have 107 bytes only.
        let runtime = tempfile::Builder::new()
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir_in("/tmp")
            .unwrap();
        let missing = activate(
            runtime.path().join("app-daemon.sock"),
            "editor.desktop".into(),
        );
        let error = missing.await.unwrap_err();
        assert_eq!(error.downcast_ref(), Some(&CannotConnect::NotRunning));

        let listener = FrameListener::bind(runtime.path(), AppDaemon::SOCKET);
        let listener = listener.await.unwrap();
        let socket = listener.path().to_owned();
        let app = Arc::new(App {
            finish: Arc::new(Semaphore::new(0)),
            gone: Semaphore::new(0),
        });
        let serving = listener.serve(
            Arc::clone(&app),
            FrameLimits::default(),
            std::future::pending(),
        );
        let serving = tokio::spawn(serving);
        activate(socket, "editor.desktop".into()).await.unwrap();
        let soon = tokio::time::timeout(Duration::from_millis(300), app.gone.acquire());
        assert!(soon.await.is_err(), "it would have been cancelled");
        app.finish.add_permits(1);
        let later = tokio::time::timeout(Duration::from_secs(20), app.gone.acquire());
        later.await.unwrap().unwrap().forget();
        serving.abort();
    }

    #[test]
    fn extracts_only_unambiguous_targets_and_exact_meeting_hosts() {
        for (body, expected) in [
            ("Your verification code is 001234", &["copy-code"][..]),
            ("OTP 001234 repeated 001234", &["copy-code"]),
            ("Verification code 123456 or 654321", &[]),
            ("Order 123456", &[]),
            ("Call +31 20 123 4567", &["copy-number"]),
            ("+31 20 123 4567 or +31 20 765 4321", &[]),
            ("+1234567890123456", &[]),
            ("https://meet.google.com/abc-defg-hij", &["join"]),
            ("https://meet.google.com.evil.test/abc", &["open-link"]),
            ("http://meet.google.com/abc", &["open-link"]),
            ("https://meet.google.com/", &["open-link"]),
            ("https://us02.zoom.us/j/123", &["join"]),
            ("https://zoom.us/my/room", &["join"]),
            ("https://notzoom.us/j/123", &["open-link"]),
            ("https://teams.live.com/l/meetup-join/123", &["join"]),
            ("https://meet.jit.si/room", &["join"]),
            ("https://user:pass@example.com", &[]),
            ("javascript:alert(1) file:///etc/passwd", &[]),
            ("https://one.test https://two.test", &[]),
            ("<https://ONE.test> https://one.test/", &["open-link"]),
            ("OTP 123456 https://example.com", &["open-link"]),
            ("OTP 123456 HTTPS://example.com", &[]),
            (
                "https://one.test +31 20 123 4567",
                &["open-link", "copy-number"],
            ),
        ] {
            let actions = extract("", body);
            assert_eq!(
                actions.iter().map(Target::key).collect::<Vec<_>>(),
                expected,
                "{body}"
            );
            assert!(actions.iter().all(|t| t.descriptor().key == t.key()));
        }
        assert!(extract("", &format!("https://example.com/{}", "a".repeat(4096))).is_empty());
        assert!(
            matches!(extract("Verification code", "001234").as_slice(), [Target::Code(code)] if code == "001234")
        );
    }
}
