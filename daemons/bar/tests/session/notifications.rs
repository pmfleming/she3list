//! `notification-daemon` as a process of its own: every method and every stream over its socket,
//! the notifications that come over the bus and what their sender hears, and its store. There is no
//! compositor and nobody shares a screen, so what needs one is refused here.
use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex},
};

use anyhow::{Context as _, Result, bail, ensure};
use bar_api::notifications::{
    self, NotificationDaemon, NotifyUpdate, Snapshot, TogglePanel, UpdateNotice,
    active::{self, *},
    center::{self, *},
    history::{self, *},
    settings::{self, *},
};
use clip_api::{
    ClipDaemon, clipboard::PublishSensitive, examples::operation, model::OperationStatus,
};
use futures::StreamExt as _;
use shelllist_daemon_core::{
    api::{Call as _, Daemon as _, Watch as _},
    socket::{Answer, Body, Ended, Never, NotDone, Opening, Refused},
};
use shelllist_daemon_tokio::frames::{
    Asker, Caller, FrameLimits, FrameListener, FrameService, ServedMethod, ServedStream, Watched,
};
use tokio::{process::Child, time::timeout};
use zbus::OwnedVariant;

use crate::support::{Session, falls_behind, no, peer::PATIENCE, terminate};

type Hints = std::collections::HashMap<String, OwnedVariant>;

const DAEMON: &str = env!("CARGO_BIN_EXE_notification-daemon");
const SERVER: &str = "org.freedesktop.Notifications";
const LATER: u64 = 4_102_444_800_000;

fn start(session: &Session) -> Result<Child> {
    session.start(Path::new(DAEMON))
}

/// A program that sends notifications, as the desktop has many.
struct Sender(zbus::Proxy<'static>);

impl Sender {
    async fn of(session: &Session) -> Result<Self> {
        let path = "/org/freedesktop/Notifications";
        Ok(Self(
            zbus::Proxy::new(&session.connection, SERVER, path, SERVER).await?,
        ))
    }

    async fn send(&self, summary: &str, replaces: u32) -> Result<u32> {
        self.send_with(summary, "", replaces).await
    }

    async fn send_with(&self, summary: &str, text: &str, replaces: u32) -> Result<u32> {
        let actions = ["open", "Open", "inline-reply", "Reply"];
        let hints = Hints::new();
        let body = (
            "Example Chat",
            replaces,
            "",
            summary,
            text,
            &actions[..],
            hints,
            0,
        );
        Ok(self.0.call("Notify", &body).await?)
    }

    async fn heard(&self, signal: &'static str) -> Result<zbus::proxy::SignalStream<'static>> {
        Ok(self.0.receive_signal(signal).await?)
    }
}

async fn next<T>(signals: &mut zbus::proxy::SignalStream<'static>) -> Result<T>
where
    T: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
{
    let message = timeout(PATIENCE, signals.next()).await?;
    Ok(message.context("no signal")?.body().deserialize()?)
}

/// The clip daemon, which takes what is secret and has it on the clipboard at once.
#[derive(Default)]
struct Clipboard(Mutex<Vec<String>>);

impl FrameService for Clipboard {
    const OPENING: Opening = ClipDaemon::OPENING;

    fn method(&self, method: u16) -> Option<ServedMethod> {
        (method == PublishSensitive::NUMBER)
            .then(|| ServedMethod::new(PublishSensitive::NAME, None, None))
    }
    fn stream(&self, _: u16) -> Option<ServedStream> {
        None
    }
    async fn call(&self, _: Asker, _: u16, parameters: Body) -> Body {
        let asked = PublishSensitive::read_params(&parameters).unwrap();
        let text = asked.text.reveal_secret().clone();
        self.0.lock().unwrap().push(text);
        PublishSensitive::write_answer(&Ok(operation(OperationStatus::Completed))).unwrap()
    }
    async fn watch(&self, _: &Caller, _: u16, _: &Body) -> Result<Watched, Body> {
        unreachable!("nothing is watched")
    }
    async fn gone(&self, _: &Caller) {}
}

fn notice(key: &str) -> UpdateNotice {
    let action = NotificationAction {
        key: "default".into(),
        label: "Review".into(),
    };
    UpdateNotice {
        key: key.into(),
        run_id: Some("run-1".into()),
        notification: Incoming {
            app_name: "Updates".into(),
            app_icon: String::new(),
            summary: "Staged".into(),
            body: String::new(),
            actions: vec![action],
            hints: NotificationHints::default(),
            expire_timeout: -1,
        },
    }
}

#[tokio::test]
async fn every_declared_method_and_stream_reaches_its_typed_handler() -> Result<()> {
    let session = Session::new().await?;
    let clipboard = Arc::new(Clipboard::default());
    let socket = session.socket::<ClipDaemon>();
    let folder = socket.parent().context("no folder")?;
    let listener = FrameListener::bind(folder, ClipDaemon::SOCKET).await?;
    let never = std::future::pending();
    let copying = listener.serve(Arc::clone(&clipboard), FrameLimits::default(), never);
    let copying = tokio::spawn(copying);
    let mut daemon = start(&session)?;
    let mut peer = session.peer(NotificationDaemon).await?;
    let sender = Sender::of(&session).await?;
    let mut closed = sender.heard("NotificationClosed").await?;
    let mut invoked = sender.heard("ActionInvoked").await?;
    let mut replied = sender.heard("NotificationReplied").await?;
    let mut served = Vec::new();
    macro_rules! ask {
        ($method:ty, $params:expr) => {{
            served.push(<$method>::NAME);
            peer.call::<$method>(&$params).await?
        }};
    }
    ask!(TogglePanel, ()).map_err(no)?;
    assert_eq!(ask!(ToggleDnd, ()).map_err(no)?, Some(true));
    let dnd = DndRequest {
        enabled: false,
        until_unix_ms: None,
    };
    assert!(!ask!(SetDnd, dnd).map_err(no)?.dnd);
    let policy = PolicyRequest {
        app_key: "named:another".into(),
        policy: AppPolicy::default(),
    };
    let state = ask!(SetAppPolicy, policy).map_err(no)?;
    assert!(state.app_policies.contains_key("named:another"));
    let patch = SettingsPatch {
        history_days: Some(7),
        ..SettingsPatch::default()
    };
    let state = ask!(SetSettings, patch).map_err(no)?;
    assert_eq!(state.settings.context("no settings")?.history_days, 7);
    assert_eq!((state.backend.as_str(), state.error), ("native", None));
    let pause = SharingRequest {
        generation: 1,
        pause: Pause::QuarterHour,
    };
    let refused = ask!(SnoozeSharing, pause);
    assert_eq!(refused.err(), Some(Refused::Said(NotSet::NotSharing)));
    let reading = ReadingRequest {
        monitor: "DP-1".into(),
        reading: true,
    };
    let refused = ask!(SetReading, reading);
    assert_eq!(refused.err(), Some(Refused::Said(NotSet::NoMonitor)));

    let id = sender.send("Verification code 001234", 0).await?;
    let shown = ask!(Snapshot, ()).map_err(no)?;
    assert_eq!(shown.notifications.count, 1);
    let one = shown.active.notifications[0].clone();
    assert_eq!(one.id, id);
    let copy = ContextActionRequest {
        id,
        created_unix_ms: one.created_unix_ms,
        updated_unix_ms: one.updated_unix_ms,
        key: one.context_actions[0].key.clone(),
    };
    assert!(ask!(RunContextAction, copy).map_err(no)?);
    assert_eq!(*clipboard.0.lock().unwrap(), ["001234"]);
    copying.abort();
    let reply = ReplyRequest {
        id,
        text: "On my way".into(),
    };
    ask!(SendReply, reply).map_err(no)?;
    assert_eq!(
        next::<(u32, String)>(&mut replied).await?,
        (id, String::from("On my way"))
    );
    let open = ActionRequest {
        id,
        action_key: "open".into(),
        activation_token: None,
    };
    ask!(InvokeAction, open).map_err(no)?;
    assert_eq!(
        next::<(u32, String)>(&mut invoked).await?,
        (id, String::from("open"))
    );
    assert_eq!(next::<(u32, u32)>(&mut closed).await?, (id, 2_u32));

    let id = sender.send("Another", 0).await?;
    let snooze = SnoozeRequest {
        id,
        until_unix_ms: LATER,
    };
    ask!(Snooze, snooze).map_err(no)?;
    ask!(Dismiss, NotificationRequest { id }).map_err(no)?;
    assert_eq!(next::<(u32, u32)>(&mut closed).await?, (id, 2_u32));
    sender.send("Another", 0).await?;
    let group_key = one.group_key;
    assert_eq!(ask!(ClearGroup, GroupRequest { group_key }).map_err(no)?, 1);
    ask!(NotifyUpdate, notice("updates:run:run-1")).map_err(no)?;
    assert_eq!(ask!(Clear, ()).map_err(no)?, 1);

    let all = ask!(List, HistoryRequest::default()).map_err(no)?;
    assert_eq!(all.len(), 4);
    assert!(all.iter().all(|it| it.closed_unix_ms.is_some()));
    let page = ask!(QueryHistory, HistoryQuery::default()).map_err(no)?;
    assert_eq!(page.records.len(), 4);
    let center = ask!(QueryCenter, CenterQuery::new(View::Apps)).map_err(no)?;
    let CenterPage::Apps(center) = center else {
        bail!("another view");
    };
    assert_eq!(center.total_apps, 2);
    let chat = center.apps.iter().find(|it| it.count == 3);
    let scope = DeleteScope {
        app_key: Some(chat.context("no app")?.key.clone()),
        selected: None,
    };
    let asked = ask!(PrepareDelete, scope).map_err(no)?;
    assert_eq!(asked.count, 3);
    let delete = DeleteRequest {
        token: asked.token,
        cancel: false,
    };
    assert_eq!(ask!(Delete, delete).map_err(no)?, 3);

    let tables = [
        notifications::Method::ALL
            .iter()
            .map(|it| it.name())
            .collect::<Vec<_>>(),
        active::Method::ALL.iter().map(|it| it.name()).collect(),
        settings::Method::ALL.iter().map(|it| it.name()).collect(),
        history::Method::ALL.iter().map(|it| it.name()).collect(),
        center::Method::ALL.iter().map(|it| it.name()).collect(),
    ];
    let mut declared = tables.concat();
    declared.sort_unstable();
    served.sort_unstable();
    assert_eq!(served, declared);

    let mut state = peer.watch::<NotificationsChanged>(&()).await?;
    assert_eq!(state.state().await?.count, 0);
    let mut now = peer.watch::<NotificationActiveChanged>(&()).await?;
    assert!(now.state().await?.notifications.is_empty());
    let streams = [
        active::Stream::ALL
            .iter()
            .map(|it| it.name())
            .collect::<Vec<_>>(),
        settings::Stream::ALL.iter().map(|it| it.name()).collect(),
    ];
    let names = [NotificationActiveChanged::NAME, NotificationsChanged::NAME];
    assert_eq!(streams.concat(), names);
    drop(peer);
    terminate(&mut daemon).await
}

/// Every watch begins with the whole state, what changes follows, and the end is told.
#[tokio::test]
async fn a_watch_begins_with_the_state_and_hears_what_comes_and_goes() -> Result<()> {
    let session = Session::new().await?;
    let mut daemon = start(&session)?;
    let mut panel = session.peer(NotificationDaemon).await?;
    let sender = Sender::of(&session).await?;
    let id = sender.send("First", 0).await?;
    let mut now = panel.watch::<NotificationActiveChanged>(&()).await?;
    let mut state = panel.watch::<NotificationsChanged>(&()).await?;
    let first = now.state().await?;
    assert_eq!(first.notifications[0].summary, "First");
    assert_eq!(state.state().await?.count, 1);
    assert_eq!(sender.send("Second", id).await?, id, "it takes its place");
    let told = now
        .until(|it| it.notifications[0].summary == "Second")
        .await?;
    assert_eq!(told.publication.epoch, first.publication.epoch);
    assert!(told.publication.revision > first.publication.revision);
    sender.send("Third", 0).await?;
    now.until(|it| it.notifications.len() == 2).await?;
    state.until(|it| it.count == 2).await?;
    let mut other = session.peer(NotificationDaemon).await?;
    other.call::<Clear>(&()).await?.map_err(no)?;
    now.until(|it| it.notifications.is_empty()).await?;
    state.until(|it| it.count == 0).await?;
    drop(other);
    terminate(&mut daemon).await?;
    assert_eq!(now.end().await?, Ended::Closing);
    assert_eq!(state.end().await?, Ended::Closing);
    Ok(())
}

/// What was answered is there after a crash. A notification of before is history then, and an
/// update that was told is not told again.
#[tokio::test]
async fn what_was_answered_survives_a_crash() -> Result<()> {
    let session = Session::new().await?;
    let mut daemon = start(&session)?;
    let mut peer = session.peer(NotificationDaemon).await?;
    let update = notice("updates:run:run-1");
    peer.call::<NotifyUpdate>(&update).await?.map_err(no)?;
    let before = peer.call::<Snapshot>(&()).await?.map_err(no)?;
    assert_eq!(before.notifications.count, 1);
    daemon.kill().await?;
    assert!(peer.call::<Snapshot>(&()).await.is_err());

    let mut daemon = start(&session)?;
    let mut peer = session.peer(NotificationDaemon).await?;
    peer.call::<NotifyUpdate>(&update).await?.map_err(no)?;
    let after = peer.call::<Snapshot>(&()).await?.map_err(no)?;
    assert_eq!(after.notifications.count, 0);
    let (old, new) = (&before.active.publication, &after.active.publication);
    assert_ne!(old.epoch, new.epoch);
    let all = peer.call::<List>(&HistoryRequest::default()).await?;
    let all = all.map_err(no)?;
    assert_eq!(all.len(), 1);
    assert!(all[0].closed_unix_ms.is_some());
    drop(peer);
    terminate(&mut daemon).await
}

/// A second daemon of the same session ends, and the first one notices nothing.
#[tokio::test]
async fn a_second_daemon_ends_before_it_touches_anything() -> Result<()> {
    let session = Session::new().await?;
    let mut daemon = start(&session)?;
    let mut peer = session.peer(NotificationDaemon).await?;
    peer.call::<Snapshot>(&()).await?.map_err(no)?;
    let status = timeout(PATIENCE, start(&session)?.wait()).await??;
    ensure!(!status.success());
    peer.call::<Snapshot>(&()).await?.map_err(no)?;
    drop(peer);
    terminate(&mut daemon).await
}

/// A notification that is replaced again and again, and has a lot to say.
#[tokio::test]
async fn whoever_falls_behind_hears_what_it_missed_and_then_the_whole_state() -> Result<()> {
    let session = Session::new().await?;
    let mut daemon = start(&session)?;
    drop(session.peer(NotificationDaemon).await?);
    let sender = Sender::of(&session).await?;
    let text = "x".repeat(60_000);
    let id = sender.send_with("Progress", &text, 0).await?;
    falls_behind::<_, Snapshot, NotificationActiveChanged, _>(
        &session,
        NotificationDaemon,
        async |number| {
            let summary = format!("Progress {number}");
            let same = sender.send_with(&summary, &text, id).await?;
            ensure!(same == id);
            Ok(())
        },
    )
    .await?;
    terminate(&mut daemon).await
}

/// As many as there may be, and each as long as one may be.
#[tokio::test]
async fn the_largest_answer_arrives() -> Result<()> {
    let session = Session::new().await?;
    let mut daemon = start(&session)?;
    let mut peer = session.peer(NotificationDaemon).await?;
    let sender = Sender::of(&session).await?;
    let text = "x".repeat(65_536);
    for number in 0..210 {
        sender.send_with(&number.to_string(), &text, 0).await?;
    }
    let answer = peer.call::<Snapshot>(&()).await?;
    assert!(Snapshot::write_answer(&answer)?.length() > 12 * 1024 * 1024);
    let all = answer.map_err(no)?;
    assert_eq!(all.active.notifications.len(), 200);
    assert!(all.active.notifications.iter().all(|it| it.body == text));
    drop(peer);
    terminate(&mut daemon).await
}

/// What no typed caller sends is refused, and one that does not read any more harms only itself.
#[tokio::test]
async fn nonsense_is_refused_and_a_caller_that_hangs_harms_nobody() -> Result<()> {
    let session = Session::new().await?;
    let mut daemon = start(&session)?;
    let mut peer = session.peer(NotificationDaemon).await?;
    let most = NotifyUpdate::MOST_PARAMS;
    let long = notice(&"x".repeat(most as usize));
    for (method, body, expected) in [
        (
            NotifyUpdate::NUMBER,
            Body::write(&long, u32::MAX)?,
            NotDone::TooLarge { most },
        ),
        (u16::MAX, Body::write(&(), 0)?, NotDone::NotServed),
        (
            NotifyUpdate::NUMBER,
            Body::write(&[0xff_u8; 3], 3)?,
            NotDone::Unreadable,
        ),
    ] {
        let answer: Answer<(), Never> = peer.call_raw(method, body).await?.read()?;
        assert_eq!(answer, Err(Refused::NotDone(expected)));
    }
    let mut hanging = session.peer(NotificationDaemon).await?;
    let mut states = hanging.watch::<NotificationActiveChanged>(&()).await?;
    states.state().await?;
    hanging.hang();
    for _ in 0..200 {
        hanging.ask::<Snapshot>(&()).await?;
    }
    let sender = Sender::of(&session).await?;
    sender.send("For those who read", 0).await?;
    let state = peer.call::<Snapshot>(&()).await?.map_err(no)?;
    assert_eq!(state.notifications.count, 1);
    drop(peer);
    terminate(&mut daemon).await
}

/// The server of another program.
#[derive(Clone, Default)]
struct Other(Arc<Mutex<Vec<Asked>>>);
/// A method and its arguments.
type Asked = (String, Vec<String>);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Other {
    #[expect(clippy::too_many_arguments, reason = "the protocol has as many")]
    fn notify(
        &self,
        _app: &str,
        _replaces: u32,
        _icon: &str,
        summary: &str,
        _body: &str,
        actions: Vec<String>,
        _hints: Hints,
        _expire: i32,
    ) -> u32 {
        self.0.lock().unwrap().push((summary.into(), actions));
        1
    }
}

#[tokio::test]
async fn beside_another_server_an_update_goes_there_without_its_actions() -> Result<()> {
    let session = Session::new().await?;
    let other = Other::default();
    let server = session.connection.object_server();
    server
        .at("/org/freedesktop/Notifications", other.clone())
        .await?;
    session.connection.request_name(SERVER).await?;
    let mut command = session.command(Path::new(DAEMON));
    let command = command
        .env("BAR_DAEMON_NOTIFICATION_BACKEND", "swaync")
        .arg("daemon");
    let mut daemon = command.spawn()?;
    let mut peer = session.peer(NotificationDaemon).await?;
    let update = notice("updates:run:run-1");
    peer.call::<NotifyUpdate>(&update).await?.map_err(no)?;
    let told = other.0.lock().unwrap().clone();
    assert_eq!(told, [(String::from("Staged"), vec![])]);
    let refused = peer.call::<Clear>(&()).await?;
    assert_eq!(refused.err(), Some(Refused::Said(NotHandled::External)));
    drop(peer);
    terminate(&mut daemon).await?;
    let store = session.root.path().join("state/bar-daemon");
    ensure!(!store.join("notifications-turso-v2.db").exists());
    Ok(())
}

/// A store that cannot be opened must not keep the only notification server of the desktop from
/// starting: it starts with what it has in memory, says why there is no history, and leaves the
/// store as it is for the next start.
#[tokio::test]
async fn a_store_that_cannot_be_opened_is_told_and_left_alone() -> Result<()> {
    let session = Session::new().await?;
    let store = session.root.path().join("state/bar-daemon");
    let store = store.join("notifications-turso-v2.db");
    fs::create_dir_all(&store)?;
    let mut daemon = start(&session)?;
    let mut peer = session.peer(NotificationDaemon).await?;
    let state = peer.call::<Snapshot>(&()).await?.map_err(no)?;
    let error = state.notifications.state.error.unwrap_or_default();
    ensure!(error.contains("history is unavailable"), "{error}");
    let refused = peer.call::<NotifyUpdate>(&notice("a")).await?;
    let unavailable = Refused::Said(notifications::NotTaken::Unavailable);
    assert_eq!(refused.err(), Some(unavailable));
    let sender = Sender::of(&session).await?;
    sender.send("Shown all the same", 0).await?;
    let state = peer.call::<Snapshot>(&()).await?.map_err(no)?;
    assert_eq!(state.notifications.count, 1);
    drop(peer);
    terminate(&mut daemon).await?;
    ensure!(store.is_dir());
    Ok(())
}
