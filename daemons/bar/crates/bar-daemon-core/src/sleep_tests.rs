//! In-process logind substitute. Tests never connect to the real system bus.
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

use bar_api::power::{MOST_TEXT, sleep::PowerSleepChanged};
use shelllist_daemon_core::api::Watch as _;
use shelllist_daemon_tokio::frames::refusal;
use tokio::{sync::Notify, time::timeout};
use zbus::Connection;

use super::*;

#[tokio::test]
async fn authorization_and_inhibition_fail_before_locking() {
    for capability in [
        "challenge",
        "inhibited",
        "inhibitor-blocked",
        "challenge-inhibitor-blocked",
        "unknown",
    ] {
        let state = Arc::new(SessionState {
            capability: Some(capability),
            ..Default::default()
        });
        let (_server, client) = fake_logind(state.clone()).await;
        for action in ["suspend", "hibernate", "suspend-then-hibernate"] {
            assert!(
                perform_connected(&client, action, Duration::from_secs(1))
                    .await
                    .is_err()
            );
        }
        assert_eq!(state.lock_calls.load(Ordering::SeqCst), 0);
        assert_eq!(state.sleep_calls.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn trigger_validation_cannot_hide_a_concurrent_unlock_or_session_switch() {
    for change in ["ended", "unlocked", "switched"] {
        let state = Arc::new(SessionState::default());
        state.locked.store(true, Ordering::SeqCst);
        let (_server, client) = fake_logind(state.clone()).await;
        let changed = state.clone();
        let setup_calls = &AtomicUsize::new(0);
        let result = perform_connected_with_validation(
            &client,
            "suspend",
            Duration::from_secs(1),
            false,
            || async {
                setup_calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
            move || {
                assert_eq!(setup_calls.load(Ordering::SeqCst), 1);
                if change == "ended" {
                    return std::future::ready(Err(anyhow::anyhow!("idle episode ended")));
                }
                if change == "switched" {
                    changed.inactive.store(true, Ordering::SeqCst);
                } else {
                    changed.locked.store(false, Ordering::SeqCst);
                }
                std::future::ready(Ok(()))
            },
            &outcome::Tracker::default(),
        )
        .await;
        let error = result.unwrap_err();
        if change == "ended" {
            assert!(error.to_string().contains("idle episode ended"));
        }
        assert_eq!(state.sleep_calls.load(Ordering::SeqCst), 0);
    }
}

#[derive(Default)]
pub(super) struct SessionState {
    locked: AtomicBool,
    pub(super) preparing: AtomicBool,
    pub(super) inhibit_calls: AtomicUsize,
    pub(super) inhibit_fails: AtomicBool,
    pub(super) inhibitor_peer: std::sync::Mutex<Option<std::os::unix::net::UnixStream>>,
    pub(super) keep_awake: AtomicBool,
    pub(super) telemetry_fails: AtomicBool,
    pub(super) telemetry_stalled: AtomicBool,
    pub(super) telemetry_started: Notify,
    pub(super) telemetry_release: Notify,
    pub(super) telemetry_queries: AtomicUsize,
    /// The name of the error with which logind says no to sleep and to stay awake.
    no: Option<&'static str>,
    of_others: Vec<RawInhibitor>,
    capability: Option<&'static str>,
    lock_calls: AtomicUsize,
    requested: Notify,
    sleep_calls: AtomicUsize,
    lock_fails: bool,
    hint_fails: bool,
    inactive: AtomicBool,
    pub(super) preparing_fails: AtomicBool,
    telemetry_fails_after_sleep: bool,
}

impl SessionState {
    pub(super) fn saying_no(name: &'static str) -> Self {
        Self {
            no: Some(name),
            ..Self::default()
        }
    }
}

/// An error of the bus with any name.
#[derive(Debug)]
pub(super) struct Named(&'static str);

impl std::fmt::Display for Named {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.0)
    }
}
impl std::error::Error for Named {}
impl From<zbus::fdo::Error> for Named {
    fn from(_: zbus::fdo::Error) -> Self {
        Self("org.freedesktop.DBus.Error.Failed")
    }
}
impl zbus::DBusError for Named {
    fn create_reply(&self, call: &zbus::message::Header<'_>) -> zbus::Result<zbus::Message> {
        zbus::Message::error(call, self.name()).build(&("detail",))
    }
    fn name(&self) -> zbus::names::ErrorName<'_> {
        self.0.try_into().unwrap()
    }
    fn description(&self) -> Option<&str> {
        Some("detail")
    }
}

/// What logind says no with, and the word for it.
pub(super) const WORDS: [(&str, NotBegun); 5] = [
    (
        "org.freedesktop.login1.OperationInProgress",
        NotBegun::UnderWay,
    ),
    (
        "org.freedesktop.login1.BlockedByInhibitorLock",
        NotBegun::Inhibited,
    ),
    (
        "org.freedesktop.DBus.Error.AccessDenied",
        NotBegun::NotAllowed,
    ),
    (
        "org.freedesktop.DBus.Error.InteractiveAuthorizationRequired",
        NotBegun::NotAllowed,
    ),
    (
        "org.freedesktop.login1.SleepVerbNotSupported",
        NotBegun::NotSupported,
    ),
];

struct FakeAutoSession;

// Only identity resolution is allowed on the moving 'auto' alias. All locking
// and subsequent checks must use the concrete session object.
#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl FakeAutoSession {
    #[zbus(property)]
    fn id(&self) -> &str {
        "test"
    }
}

struct FakeSession(Arc<SessionState>);

#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl FakeSession {
    #[zbus(property)]
    fn id(&self) -> &str {
        "test"
    }

    #[zbus(property)]
    fn active(&self) -> bool {
        !self.0.inactive.load(Ordering::SeqCst)
    }

    fn lock(&self) -> zbus::fdo::Result<()> {
        self.0.lock_calls.fetch_add(1, Ordering::SeqCst);
        self.0.requested.notify_one();
        if self.0.lock_fails {
            return Err(zbus::fdo::Error::Failed("locker failed".into()));
        }
        Ok(())
    }

    #[zbus(property)]
    fn locked_hint(&self) -> zbus::fdo::Result<bool> {
        if self.0.hint_fails {
            return Err(zbus::fdo::Error::Failed("no lock confirmation".into()));
        }
        Ok(self.0.locked.load(Ordering::SeqCst))
    }
}

struct FakeManager(Arc<SessionState>);

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl FakeManager {
    fn get_session(&self, id: &str) -> zbus::OwnedObjectPath {
        assert_eq!(id, "test");
        zbus::OwnedObjectPath::try_from("/org/freedesktop/login1/session/test").unwrap()
    }

    async fn can_suspend(&self) -> &str {
        self.0.telemetry_queries.fetch_add(1, Ordering::SeqCst);
        if self.0.telemetry_stalled.load(Ordering::SeqCst) {
            self.0.telemetry_started.notify_one();
            self.0.telemetry_release.notified().await;
        }
        self.0.capability.unwrap_or("yes")
    }
    fn can_hibernate(&self) -> &str {
        self.0.capability.unwrap_or("yes")
    }
    fn can_suspend_then_hibernate(&self) -> &str {
        self.0.capability.unwrap_or("yes")
    }
    fn suspend_then_hibernate(&self, _interactive: bool) {
        self.0.sleep_calls.fetch_add(1, Ordering::SeqCst);
        self.0.preparing.store(true, Ordering::SeqCst);
    }
    fn inhibit(
        &self,
        what: &str,
        who: &str,
        why: &str,
        mode: &str,
    ) -> Result<zbus::OwnedFd, Named> {
        assert_eq!(what, "sleep:handle-lid-switch");
        assert_eq!(who, "Shelllist Keep awake");
        assert!(!why.is_empty());
        assert_eq!(mode, "block");
        if self.0.inhibit_fails.load(Ordering::SeqCst) {
            return Err(Named("org.freedesktop.DBus.Error.AccessDenied"));
        }
        if let Some(name) = self.0.no {
            return Err(Named(name));
        }
        self.0.inhibit_calls.fetch_add(1, Ordering::SeqCst);
        self.0.keep_awake.store(true, Ordering::SeqCst);
        let (peer, fd) = std::os::unix::net::UnixStream::pair().unwrap();
        *self.0.inhibitor_peer.lock().unwrap() = Some(peer);
        Ok(std::os::fd::OwnedFd::from(fd).into())
    }
    fn list_inhibitors(&self) -> zbus::fdo::Result<Vec<RawInhibitor>> {
        if self.0.telemetry_fails.load(Ordering::SeqCst)
            || (self.0.telemetry_fails_after_sleep && self.0.sleep_calls.load(Ordering::SeqCst) > 0)
        {
            return Err(zbus::fdo::Error::Failed("telemetry disconnected".into()));
        }
        if self.0.keep_awake.load(Ordering::SeqCst) {
            return Ok(vec![(
                "sleep:handle-lid-switch".into(),
                "Shelllist Keep awake".into(),
                "test".into(),
                "block".into(),
                1000,
                std::process::id(),
            )]
            .into_iter()
            .chain(self.0.of_others.clone())
            .collect());
        }
        Ok(self.0.of_others.clone())
    }
    #[zbus(property)]
    fn preparing_for_sleep(&self) -> zbus::fdo::Result<bool> {
        if self.0.preparing_fails.load(Ordering::SeqCst) {
            return Err(zbus::fdo::Error::Failed(
                "preparation state unavailable".into(),
            ));
        }
        Ok(self.0.preparing.load(Ordering::SeqCst))
    }
    fn suspend(&self, _interactive: bool) -> Result<(), Named> {
        self.0.sleep_calls.fetch_add(1, Ordering::SeqCst);
        if let Some(name) = self.0.no {
            return Err(Named(name));
        }
        self.0.preparing.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn hibernate(&self, _interactive: bool) {
        self.0.sleep_calls.fetch_add(1, Ordering::SeqCst);
        self.0.preparing.store(true, Ordering::SeqCst);
    }
}

pub(super) async fn fake_logind(state: Arc<SessionState>) -> (Connection, Connection) {
    crate::test_support::dbus_peer(|builder| {
        builder
            .serve_at(SESSION_PATH, FakeAutoSession)
            .serve_at(
                "/org/freedesktop/login1/session/test",
                FakeSession(Arc::clone(&state)),
            )
            .serve_at(MANAGER_PATH, FakeManager(state))
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn sleep_waits_for_lock_confirmation_not_just_the_method_reply() {
    for action in ["suspend", "hibernate", "suspend-then-hibernate"] {
        let state = Arc::new(SessionState::default());
        let (_server, client) = fake_logind(Arc::clone(&state)).await;
        let mut operation = tokio::spawn(async move {
            perform_connected(&client, action, Duration::from_secs(2)).await
        });
        timeout(Duration::from_secs(1), state.requested.notified())
            .await
            .unwrap();
        assert!(
            timeout(Duration::from_millis(30), &mut operation)
                .await
                .is_err()
        );
        assert_eq!(state.sleep_calls.load(Ordering::SeqCst), 0);
        state.locked.store(true, Ordering::SeqCst);
        timeout(Duration::from_secs(1), operation)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(state.sleep_calls.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn missing_or_failed_lock_confirmation_never_sleeps() {
    for action in ["suspend", "hibernate", "suspend-then-hibernate"] {
        for (lock_fails, hint_fails) in [(false, false), (true, false), (false, true)] {
            let state = Arc::new(SessionState {
                lock_fails,
                hint_fails,
                ..Default::default()
            });
            let (_server, client) = fake_logind(Arc::clone(&state)).await;
            let result = timeout(
                Duration::from_secs(1),
                perform_connected_with_setup(
                    &client,
                    action,
                    Duration::from_millis(100),
                    false,
                    || async { panic!("unconfirmed lock must not change hibernate settings") },
                ),
            )
            .await
            .unwrap();
            assert!(result.is_err());
            assert_eq!(state.sleep_calls.load(Ordering::SeqCst), 0);
        }
    }
}

#[tokio::test]
async fn changes_during_setup_are_rechecked_before_sleep() {
    for change in [
        "unlocked",
        "inactive",
        "preparing",
        "preparing-unreadable",
        "setup-failed",
        "keep-awake",
    ] {
        let state = Arc::new(SessionState::default());
        state.locked.store(true, Ordering::SeqCst);
        let (_server, client) = fake_logind(Arc::clone(&state)).await;
        let result = perform_connected_with_setup(
            &client,
            "suspend-then-hibernate",
            Duration::from_secs(1),
            false,
            || async {
                assert!(
                    state.locked.load(Ordering::SeqCst),
                    "setup must follow confirmed locking"
                );
                match change {
                    "unlocked" => state.locked.store(false, Ordering::SeqCst),
                    "inactive" => state.inactive.store(true, Ordering::SeqCst),
                    "preparing" => state.preparing.store(true, Ordering::SeqCst),
                    "keep-awake" => state.keep_awake.store(true, Ordering::SeqCst),
                    "preparing-unreadable" => state.preparing_fails.store(true, Ordering::SeqCst),
                    _ => bail!("helper rejected settings"),
                }
                Ok(())
            },
        )
        .await;
        assert!(result.is_err(), "{change}");
        assert_eq!(state.sleep_calls.load(Ordering::SeqCst), 0, "{change}");
    }
}

#[tokio::test]
async fn accepted_action_is_not_reported_failed_when_telemetry_breaks() {
    for broken in [false, true] {
        let state = Arc::new(SessionState {
            telemetry_fails_after_sleep: broken,
            ..Default::default()
        });
        state.locked.store(true, Ordering::SeqCst);
        let (_server, client) = fake_logind(Arc::clone(&state)).await;
        let result = perform_connected(&client, "suspend", Duration::from_secs(1))
            .await
            .unwrap();
        assert_eq!(result.available, !broken);
        assert!(result.preparing_for_sleep);
        if broken {
            assert!(
                result
                    .error
                    .unwrap()
                    .contains("accepted, but status refresh failed")
            );
        } else {
            assert!(result.error.is_none());
        }
        assert_eq!(state.sleep_calls.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn keep_awake_blocks_every_sleep_path_before_lock_or_setup_but_allows_lock() {
    let state = Arc::new(SessionState::default());
    state.keep_awake.store(true, Ordering::SeqCst);
    let (_server, client) = fake_logind(Arc::clone(&state)).await;
    for action in ["suspend", "hibernate", "suspend-then-hibernate"] {
        let error = perform_connected_with_setup(
            &client,
            action,
            Duration::from_secs(1),
            false,
            || async { panic!("blocked sleep must not change hibernate settings") },
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("Keep awake"));
    }
    assert_eq!(state.lock_calls.load(Ordering::SeqCst), 0);
    assert_eq!(state.sleep_calls.load(Ordering::SeqCst), 0);
    state.locked.store(true, Ordering::SeqCst);
    assert!(
        perform_connected(&client, "lock", Duration::from_secs(1))
            .await
            .is_ok()
    );
}

/// The person is told why, and nothing of an answer that was lost.
#[tokio::test]
async fn a_clear_no_of_logind_is_said_in_a_word() {
    for (name, word) in WORDS {
        let state = Arc::new(SessionState::saying_no(name));
        state.locked.store(true, Ordering::SeqCst);
        let (_server, client) = fake_logind(Arc::clone(&state)).await;
        let asked = perform_connected(&client, "suspend", Duration::from_secs(1)).await;
        let error = asked.unwrap_err();
        assert!(!format!("{error:#}").contains("lost"), "{error:#}");
        assert_eq!(refusal(error), Refused::Said(word), "{name}");
        assert_eq!(state.sleep_calls.load(Ordering::SeqCst), 1);
    }
    let lost = SessionState::saying_no("org.freedesktop.DBus.Error.NoReply");
    let state = Arc::new(lost);
    state.locked.store(true, Ordering::SeqCst);
    let (_server, client) = fake_logind(Arc::clone(&state)).await;
    let asked = perform_connected(&client, "suspend", Duration::from_secs(1)).await;
    let error = asked.unwrap_err();
    assert!(format!("{error:#}").contains("a lost reply may mean acceptance"));
    let unconfirmed = Refused::<NotBegun>::Unknown(Unknown::Unconfirmed);
    assert_eq!(refusal(error), unconfirmed);
}

/// Every program may keep the computer awake and say anything about it.
#[tokio::test]
async fn what_programs_say_of_themselves_always_fits_an_event() {
    let long = "é".repeat(1024 * 1024);
    let other = (
        "sleep".into(),
        long.clone(),
        long.clone(),
        "block".into(),
        1000,
        1,
    );
    let state = Arc::new(SessionState {
        of_others: vec![other; 20],
        ..Default::default()
    });
    state.keep_awake.store(true, Ordering::SeqCst);
    let (_server, client) = fake_logind(state).await;
    let read = read_state(&client, false).await.unwrap();
    assert!(read.keep_awake);
    assert_eq!(read.inhibitors.len(), 21);
    assert_eq!(read.inhibitors[1].why.len(), MOST_TEXT as usize);
    let store = crate::state::StateStore::default();
    store.update_power_sleep(read).await;
    let told = store.published::<PowerSleepChanged>().await;
    PowerSleepChanged::write_state(&told).unwrap();
}

#[test]
fn only_lost_replies_make_a_failed_sleep_request_ambiguous() {
    let call = zbus::Message::method_call(MANAGER_PATH, "Suspend")
        .build(&(false,))
        .unwrap();
    let reply = |name: &str| {
        zbus::Error::from(
            zbus::Message::error(&call.header(), name)
                .build(&("detail",))
                .unwrap(),
        )
    };
    for name in ["NoReply", "Timeout", "Disconnected"] {
        let error = reply(&format!("org.freedesktop.DBus.Error.{name}"));
        assert!(matches!(error, zbus::Error::FDO(_)), "{name}: {error:?}");
        assert!(reply_may_be_lost(&error), "{name}");
    }
    for name in [
        "org.freedesktop.DBus.Error.AccessDenied",
        "org.freedesktop.DBus.Error.InteractiveAuthorizationRequired",
        "org.freedesktop.login1.OperationInProgress",
    ] {
        assert!(!reply_may_be_lost(&reply(name)), "{name}");
    }
    assert!(reply_may_be_lost(&zbus::Error::InputOutput(
        std::io::Error::from(std::io::ErrorKind::BrokenPipe).into()
    )));
}
