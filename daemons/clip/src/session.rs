use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use clip_api::{
    model::{Session as SessionView, SessionState},
    refusals::NoSession,
};
use serde::Deserialize;
use tokio::{process::Command, sync::Mutex, time::sleep};
use uuid::Uuid;

use crate::{
    owned::{Owned, release_owned, take_owned},
    program,
};

const SESSION_TTL: Duration = Duration::from_secs(300);
/// The window of the picker waits for it. Without an answer nothing is pasted by itself.
const ACTIVE_TARGET_TIMEOUT: Duration = Duration::from_secs(1);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(3);
const SESSION_TTL_MS: u64 = 300_000;

#[derive(Debug)]
struct Session {
    target: Option<Target>,
    owner: String,
    expires: Instant,
    paste_pending: bool,
    hidden: bool,
    paste_task: Option<tokio::task::JoinHandle<()>>,
}

impl Owned for Session {
    fn owner(&self) -> &str {
        &self.owner
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(task) = &self.paste_task {
            task.abort();
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
struct Target {
    address: String,
    #[serde(default)]
    class: String,
}

#[derive(Default)]
pub struct SessionManager {
    sessions: Mutex<HashMap<String, Session>>,
}

impl SessionManager {
    pub async fn begin(&self, owner: &str) -> SessionView {
        self.remove_expired().await;
        let id = format!("session-{}", Uuid::new_v4());
        let target = active_target().await;
        let target_available = target.is_some();
        self.sessions.lock().await.insert(
            id.clone(),
            Session {
                target,
                owner: owner.to_owned(),
                expires: Instant::now() + SESSION_TTL,
                paste_pending: false,
                hidden: false,
                paste_task: None,
            },
        );
        view(id, target_available, SessionState::Active)
    }

    async fn with_session<T>(
        &self,
        id: &str,
        owner: &str,
        use_session: impl FnOnce(&mut Session) -> T,
    ) -> Result<T, NoSession> {
        let mut sessions = self.sessions.lock().await;
        let session = sessions
            .get_mut(id)
            .filter(|session| session.owner == owner && !session.hidden)
            .ok_or(NoSession::NotKnown)?;
        if session.expires <= Instant::now() {
            sessions.remove(id);
            return Err(NoSession::NotKnown);
        }
        Ok(use_session(session))
    }

    pub async fn validate_paste(&self, id: &str, owner: &str) -> Result<bool, NoSession> {
        self.with_session(id, owner, |session| session.target.is_some())
            .await
    }

    /// Arm automatic paste only after the requested clipboard publication has
    /// succeeded. A session that disappears in the meantime degrades safely to
    /// copy-only behavior.
    pub async fn arm_paste(&self, id: &str, owner: &str) -> bool {
        self.with_session(id, owner, |session| {
            session.paste_pending = session.target.is_some();
            session.paste_pending
        })
        .await
        .unwrap_or(false)
    }

    pub async fn hidden(&self, id: &str, owner: &str) -> Result<SessionView, NoSession> {
        self.hide_with(id, owner, |target| tokio::spawn(paste_after_hidden(target)))
            .await
    }

    async fn hide_with(
        &self,
        id: &str,
        owner: &str,
        paste: impl FnOnce(Target) -> tokio::task::JoinHandle<()>,
    ) -> Result<SessionView, NoSession> {
        self.with_session(id, owner, |session| {
            // Keep the delayed task owned until it finishes or its owner releases
            // the session. Repeated hidden acknowledgements must never replay it.
            session.hidden = true;
            if session.paste_pending
                && let Some(target) = session.target.clone()
            {
                session.paste_task = Some(paste(target));
            }
            view(id.into(), session.target.is_some(), SessionState::Hidden)
        })
        .await
    }

    /// Observe dispatch completion without arming, replaying or taking ownership
    /// of the task. The caller must stay connected; end/owner loss still aborts it.
    pub async fn wait(&self, id: &str, owner: &str) -> Result<SessionView, NoSession> {
        loop {
            {
                let sessions = self.sessions.lock().await;
                let session = sessions
                    .get(id)
                    .filter(|session| session.owner == owner && session.hidden)
                    .ok_or(NoSession::NotKnown)?;
                if session.expires <= Instant::now() {
                    return Err(NoSession::NotKnown);
                }
                if session
                    .paste_task
                    .as_ref()
                    .is_none_or(|task| task.is_finished())
                {
                    return Ok(view(
                        id.into(),
                        session.target.is_some(),
                        SessionState::Finished,
                    ));
                }
            }
            sleep(Duration::from_millis(20)).await;
        }
    }

    pub async fn end(&self, id: &str, owner: &str) -> SessionView {
        let available = take_owned(&mut *self.sessions.lock().await, id, owner)
            .is_some_and(|session| session.target.is_some());
        view(id.into(), available, SessionState::Ended)
    }

    pub(crate) async fn release_owner(&self, owner: &str) {
        release_owned(&mut *self.sessions.lock().await, owner);
    }

    #[cfg(test)]
    pub(crate) async fn test_target(&self) -> String {
        self.test_target_owned("made-up").await
    }

    #[cfg(test)]
    pub(crate) async fn test_target_owned(&self, owner: &str) -> String {
        let id = format!("targeted-{}", Uuid::new_v4());
        self.sessions.lock().await.insert(
            id.clone(),
            Session {
                target: Some(Target {
                    address: "0x123".into(),
                    class: "firefox".into(),
                }),
                owner: owner.to_owned(),
                expires: Instant::now() + Duration::from_secs(30),
                paste_pending: false,
                hidden: false,
                paste_task: None,
            },
        );
        id
    }

    #[cfg(test)]
    pub(crate) async fn test_is_armed(&self, id: &str) -> bool {
        self.sessions.lock().await[id].paste_pending
    }

    async fn remove_expired(&self) {
        // Retain completed hidden sessions until expiry so a fast dispatch or
        // reopening the picker cannot race its owner's completion observation.
        self.sessions
            .lock()
            .await
            .retain(|_, session| session.expires > Instant::now());
    }
}

fn view(id: String, target_available: bool, state: SessionState) -> SessionView {
    SessionView {
        id,
        target_available,
        expires_in_ms: SESSION_TTL_MS,
        state,
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "the answers of Hyprland are JSON"
)]
async fn active_target() -> Option<Target> {
    let mut command = program::command("hyprctl");
    command.args(["-j", "activewindow"]).kill_on_drop(true);
    let output = tokio::time::timeout(ACTIVE_TARGET_TIMEOUT, command.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let mut target: Target = serde_json::from_slice(&output.stdout).ok()?;
    target.address = target.address.trim().to_owned();
    valid_window_address(&target.address).then_some(target)
}

fn valid_window_address(address: &str) -> bool {
    address.strip_prefix("0x").is_some_and(|value| {
        !value.is_empty() && value.chars().all(|character| character.is_ascii_hexdigit())
    }) && address != "0x0"
}

async fn command_output(command: &mut Command) -> std::io::Result<std::process::Output> {
    command.kill_on_drop(true);
    tokio::time::timeout(COMMAND_TIMEOUT, command.output())
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "command timed out"))?
}

async fn hyprland_dispatch(lua: &str, legacy_dispatcher: &str, legacy_argument: &str) -> bool {
    let Err(answer) = dispatched(&[lua]).await else {
        return true;
    };
    let Err(legacy_answer) = dispatched(&[legacy_dispatcher, legacy_argument]).await else {
        return true;
    };
    tracing::warn!(
        answer,
        legacy_answer,
        "Hyprland did not do {legacy_dispatcher}"
    );
    false
}

/// What Hyprland said instead of doing it.
async fn dispatched(arguments: &[&str]) -> Result<(), String> {
    let mut command = program::command("hyprctl");
    let output = command_output(command.arg("dispatch").args(arguments)).await;
    let output = output.map_err(|error| error.to_string())?;
    let answer = String::from_utf8_lossy(&output.stdout);
    match answer.trim() {
        "ok" if output.status.success() => Ok(()),
        answer => Err(answer.to_owned()),
    }
}

async fn paste_after_hidden(target: Target) {
    sleep(Duration::from_millis(600)).await;
    let selector = format!("address:{}", target.address);
    let lua_focus = format!("hl.dsp.focus({{ window = '{selector}' }})");
    let _ = hyprland_dispatch(&lua_focus, "focuswindow", &selector).await;
    let modifiers = if is_terminal(&target.class) {
        "CTRL SHIFT"
    } else {
        "CTRL"
    };
    let legacy_shortcut = format!("{modifiers},V,{selector}");
    let lua_shortcut = format!(
        "hl.dsp.send_shortcut({{ mods = '{modifiers}', key = 'V', window = '{selector}' }})"
    );
    if !hyprland_dispatch(&lua_shortcut, "sendshortcut", &legacy_shortcut).await {
        let _ = tokio::time::timeout(
            COMMAND_TIMEOUT,
            program::command("notify-send")
                .kill_on_drop(true)
                .args([
                    "-a",
                    "Clipboard",
                    "Copied; paste manually",
                    "The original target is unavailable.",
                ])
                .status(),
        )
        .await;
    }
}

fn is_terminal(class: &str) -> bool {
    matches!(
        class.to_ascii_lowercase().as_str(),
        "com.mitchellh.ghostty"
            | "ghostty"
            | "alacritty"
            | "kitty"
            | "foot"
            | "footclient"
            | "org.wezfurlong.wezterm"
            | "org.gnome.terminal"
            | "org.gnome.console"
            | "org.kde.konsole"
            | "konsole"
            | "ptyxis"
    )
}

#[cfg(test)]
mod tests {
    use super::{NoSession, SessionManager, SessionState, valid_window_address};

    async fn expired(manager: &SessionManager) -> String {
        let id = manager.test_target().await;
        assert!(manager.validate_paste(&id, "made-up").await.unwrap());
        manager.sessions.lock().await.get_mut(&id).unwrap().expires = std::time::Instant::now();
        id
    }

    // Observe cancellation of a production-owned task without invoking hardware.
    async fn hidden_pending(
        manager: &SessionManager,
        id: &str,
        owner: &str,
    ) -> tokio::sync::oneshot::Receiver<()> {
        let (cancelled, cancellation) = tokio::sync::oneshot::channel();
        manager
            .hide_with(id, owner, |_| {
                tokio::spawn(async move {
                    let _sender = cancelled;
                    std::future::pending::<()>().await;
                })
            })
            .await
            .unwrap();
        cancellation
    }

    #[tokio::test]
    async fn foreign_owners_cannot_consume_sessions_and_release_cancels_delayed_paste() {
        let manager = SessionManager::default();
        let owner = ":1.1";
        let id = manager.test_target_owned(owner).await;
        let peer = manager.test_target_owned(":1.2").await;
        for foreign in ["", ":1.2"] {
            assert!(manager.validate_paste(&id, foreign).await.is_err());
            assert!(!manager.arm_paste(&id, foreign).await);
            assert!(manager.hidden(&id, foreign).await.is_err());
            assert!(!manager.end(&id, foreign).await.target_available);
            assert!(manager.validate_paste(&id, owner).await.unwrap());
        }
        assert!(manager.arm_paste(&id, owner).await);
        let cancellation = hidden_pending(&manager, &id, owner).await;
        assert!(
            manager.hidden(&id, owner).await.is_err(),
            "hidden must be single-use"
        );
        assert!(!manager.arm_paste(&id, owner).await);
        manager.release_owner(":1.1").await;
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(2), cancellation)
                .await
                .unwrap()
                .is_err()
        );
        assert!(manager.validate_paste(&peer, ":1.2").await.unwrap());
        assert!(manager.validate_paste(&id, owner).await.is_err());
    }

    #[tokio::test]
    async fn wait_observes_hidden_dispatch_without_replaying_or_detaching_it() {
        let manager = SessionManager::default();
        let owner = ":1.1";
        let id = manager.test_target_owned(owner).await;
        assert!(manager.wait(&id, owner).await.is_err());
        assert!(manager.arm_paste(&id, owner).await);
        let (finish, pending) = tokio::sync::oneshot::channel::<()>();
        manager
            .hide_with(&id, owner, |_| {
                tokio::spawn(async move {
                    let _ = pending.await;
                })
            })
            .await
            .unwrap();
        assert!(manager.wait(&id, ":1.2").await.is_err());
        assert!(manager.wait(&id, "").await.is_err());
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(40),
                manager.wait(&id, owner)
            )
            .await
            .is_err()
        );
        finish.send(()).unwrap();
        let completed =
            tokio::time::timeout(std::time::Duration::from_secs(2), manager.wait(&id, owner))
                .await
                .unwrap()
                .unwrap();
        assert_eq!(completed.state, SessionState::Finished);
        manager.remove_expired().await;
        assert_eq!(
            manager.wait(&id, owner).await.unwrap().state,
            SessionState::Finished
        );
        assert!(manager.hidden(&id, owner).await.is_err());
        assert!(!manager.arm_paste(&id, owner).await);

        let id = manager.test_target_owned(owner).await;
        assert!(manager.arm_paste(&id, owner).await);
        let cancellation = hidden_pending(&manager, &id, owner).await;
        let (waited, ()) = tokio::join!(manager.wait(&id, owner), async {
            tokio::task::yield_now().await;
            manager.release_owner(":1.1").await;
        });
        assert!(waited.is_err());
        assert!(
            cancellation.await.is_err(),
            "waiting must not detach the task from its owner"
        );
    }

    #[tokio::test]
    async fn invalid_targets_and_expired_or_ended_sessions_cannot_trigger_paste() {
        assert!(!valid_window_address("0x0"));
        assert!(!valid_window_address("0x123'; os.execute('false')"));
        let manager = SessionManager::default();
        let id = expired(&manager).await;
        assert!(manager.hidden(&id, "made-up").await.is_err());
        assert!(!manager.arm_paste(&id, "made-up").await);
        let id = manager.test_target().await;
        assert!(manager.end(&id, "made-up").await.target_available);
        assert!(!manager.arm_paste(&id, "made-up").await);
        assert!(manager.hidden(&id, "made-up").await.is_err());
        let id = expired(&manager).await;
        assert!(!manager.arm_paste(&id, "made-up").await);
        assert!(manager.validate_paste(&id, "made-up").await.is_err());
        let id = expired(&manager).await;
        let error = manager.validate_paste(&id, "made-up").await.unwrap_err();
        assert_eq!(error, NoSession::NotKnown);
    }
}
