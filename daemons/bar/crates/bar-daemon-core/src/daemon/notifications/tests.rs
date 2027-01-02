//! The daemon over a real socket in a folder of the test. It shows its notifications to nobody:
//! what it would tell their senders is read where it leaves the engine.
use std::{fs, os::unix::fs::PermissionsExt as _};

use bar_api::notifications::{
    NotifyUpdate, Snapshot, TogglePanel,
    active::{
        ActionRequest, ActiveNotification, Clear, ClearGroup, ContextActionRequest, Dismiss,
        GroupRequest, Incoming, InvokeAction, NotificationAction, NotificationHints,
        NotificationRequest, ReplyRequest, RunContextAction, SendReply, Snooze, SnoozeRequest,
    },
    center::{AppPage, AppsPage, CenterPage, CenterQuery, Preview, QueryCenter, Timeline, View},
    history::{
        CatalogRecord, Delete, DeleteRequest, DeleteScope, HistoryPage, HistoryQuery,
        HistoryRequest, List, Position, PrepareDelete, QueryHistory,
    },
    settings::{
        AppPolicy, DndRequest, Pause, PolicyRequest, ReadingRequest, SetAppPolicy, SetDnd,
        SetReading, SetSettings, Settings, SettingsPatch, SharingRequest, SnoozeSharing, ToggleDnd,
    },
};
use shelllist_daemon_core::{
    api::CallTo,
    field_name,
    socket::{FieldName, NotDone, Rule},
};
use tokio::{
    sync::{broadcast::error::TryRecvError, oneshot},
    task::JoinHandle,
};

use super::*;
use crate::{
    activity::notifications::{
        model::{NotificationSignal, incoming},
        rules::*,
    },
    model::{MonitorState, WorkspaceState},
};

type Peer = super::super::peer::Peer<api::NotificationDaemon>;

const LATER: u64 = 4_102_444_800_000;

struct Bench {
    folder: tempfile::TempDir,
    daemon: Arc<NotificationDaemon>,
    stop: oneshot::Sender<()>,
    serving: JoinHandle<Result<()>>,
}

impl Bench {
    async fn start(state: StateStore, notifications: Arc<NotificationService>) -> Result<Self> {
        let folder = tempfile::tempdir()?;
        fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o700))?;
        let listener = FrameListener::bind(folder.path(), api::NotificationDaemon::SOCKET).await?;
        let daemon = Arc::new(NotificationDaemon::new(state, notifications));
        let (stop, stopped) = oneshot::channel();
        let limits = FrameLimits::default();
        let serving = tokio::spawn(listener.serve(Arc::clone(&daemon), limits, async {
            let _ = stopped.await;
        }));
        Ok(Self {
            folder,
            daemon,
            stop,
            serving,
        })
    }

    async fn of(engine: Arc<NotificationEngine>, state: StateStore) -> Result<(Self, Peer)> {
        let bench = Self::start(state, NotificationService::native(engine)).await?;
        let peer = bench.peer().await?;
        Ok((bench, peer))
    }

    /// With one notification of `Example Chat`, without a store.
    async fn with_one() -> Result<(Self, Peer, ActiveNotification)> {
        let state = StateStore::default();
        let engine = NotificationEngine::new(state.clone()).await;
        let action = |key: &str, label: &str| NotificationAction {
            key: key.into(),
            label: label.into(),
        };
        let mut message = incoming("Example Chat", "Verification code 001234", "Example body");
        message.actions = vec![action("open", "Open"), action("inline-reply", "Reply")];
        ensure!(engine.notify(0, message).await? == 1);
        let one = engine.active().await.remove(0);
        let (bench, peer) = Self::of(engine, state).await?;
        Ok((bench, peer, one))
    }

    fn engine(&self) -> &Arc<NotificationEngine> {
        self.daemon.notifications.native_engine().unwrap()
    }

    async fn peer(&self) -> Result<Peer> {
        let socket = format!("{}.sock", api::NotificationDaemon::SOCKET);
        Peer::open(api::NotificationDaemon, &self.folder.path().join(socket)).await
    }

    async fn stop(self) -> Result<()> {
        let _ = self.stop.send(());
        self.serving.await??;
        self.daemon.end().await
    }
}

fn no<E: std::fmt::Debug>(refused: Refused<E>) -> anyhow::Error {
    anyhow::anyhow!("refused: {refused:?}")
}

async fn done<C>(peer: &mut Peer, params: &C::Params) -> Result<C::Result>
where
    C: CallTo<api::NotificationDaemon>,
    C::Refused: std::fmt::Debug,
{
    peer.call::<C>(params).await?.map_err(no)
}

async fn refused<C>(peer: &mut Peer, params: &C::Params) -> Result<Refused<C::Refused>>
where
    C: CallTo<api::NotificationDaemon>,
{
    let answer = peer.call::<C>(params).await?;
    answer.err().context("it was not refused")
}

fn length(field: FieldName, least: u32, most: u32) -> Refused<NotHandled> {
    let rule = Rule::Length { least, most };
    Refused::Invalid { field, rule }
}

/// 76 notifications, 25 of them of one app.
fn many() -> Vec<ActiveNotification> {
    let one = |id: u32| {
        let app = match id {
            1..=25 => "Example Chat".into(),
            _ => format!("Example App {id}"),
        };
        let summary = match id {
            1 | 2 => "Repeated".into(),
            _ => format!("Message {id}"),
        };
        let mut message = incoming(&app, &summary, "Example body");
        message.expire_timeout = 0;
        message.hints = NotificationHints {
            image_path: format!("/images/{id}.png"),
            ..NotificationHints::default()
        };
        let created = 1_700_000_000_000 + u64::from(id) * 1000;
        let mut one = ActiveNotification::from_incoming(id, message, created);
        one.identity_icon = format!("/icons/{id}.svg");
        one
    };
    (1..=76).map(one).collect()
}

async fn center() -> Result<(Bench, Peer, Vec<ActiveNotification>)> {
    let engine = NotificationEngine::catalog_fixture(many(), "epoch".into(), 7).await;
    let before = engine.active().await;
    let (bench, peer) = Bench::of(engine, StateStore::default()).await?;
    Ok((bench, peer, before))
}

fn ids(previews: &[Preview]) -> Vec<u32> {
    previews.iter().map(|it| it.id).collect()
}

/// At most three on the overview and five on a page, the newest first. A preview has the
/// icon and the picture of its notification.
#[tokio::test]
async fn an_app_is_shown_in_pages_of_five_with_an_overview_of_three() -> Result<()> {
    let (bench, mut peer, before) = center().await?;
    let mut signals = bench.engine().subscribe_signals();
    let chat = before[0].app_key();
    let app = || CenterQuery::new(View::App);
    let first = CenterQuery {
        app_key: Some(chat.clone()),
        selected: Some(Position {
            created: before[24].created_unix_ms,
            id: 25,
        }),
        ..app()
    };
    let second = CenterQuery {
        app_key: Some(chat.clone()),
        page: 2,
        ..app()
    };
    // A group leads to its app.
    let of_a_group = CenterQuery {
        group_key: Some(before[0].group_key.clone()),
        ..app()
    };
    for (query, expected, chosen) in [
        (first, [25, 24, 23, 22, 21], Some(25)),
        (second, [20, 19, 18, 17, 16], None),
        (of_a_group, [25, 24, 23, 22, 21], None),
    ] {
        let CenterPage::App(page) = done::<QueryCenter>(&mut peer, &query).await? else {
            anyhow::bail!("another view");
        };
        let AppPage {
            overview, entries, ..
        } = &*page;
        assert_eq!((page.epoch.as_str(), page.revision), ("epoch", 7));
        assert_eq!((&page.app_key, page.count), (&chat, 25));
        assert_eq!((page.total_count, page.pages), (25, 5));
        assert_eq!(ids(overview), [25, 24, 23]);
        assert_eq!(ids(entries), expected);
        for preview in overview.iter().chain(entries) {
            let of = before.iter().find(|it| it.id == preview.id);
            let of = of.context("not one of them")?;
            assert_eq!(preview.identity_icon, of.identity_icon);
            assert_eq!(preview.hints.image_path, of.hints.image_path);
            assert_eq!(preview.hints.desktop_entry, of.hints.desktop_entry);
        }
        let selected = page.selected.map(|it| it.notification.id);
        assert_eq!(selected, chosen);
    }
    // To read changes nothing and tells no app anything.
    assert_eq!(bench.engine().active().await, before);
    assert_eq!(signals.try_recv(), Err(TryRecvError::Empty));
    bench.stop().await
}

#[tokio::test]
async fn the_apps_come_in_pages_of_one_revision() -> Result<()> {
    let (bench, mut peer, before) = center().await?;
    let chat = before[0].app_key();
    let all = || CenterQuery::new(View::Apps);
    let next = || CenterQuery {
        offset: 50,
        epoch: Some("epoch".into()),
        revision: Some(7),
        ..all()
    };
    let mut apps = async |query| -> Result<AppsPage> {
        match done::<QueryCenter>(&mut peer, &query).await? {
            CenterPage::Apps(page) => Ok(page),
            other => anyhow::bail!("{other:?}"),
        }
    };
    let first = apps(all()).await?;
    assert_eq!((first.apps.len(), first.total_apps), (50, 52));
    assert_eq!(first.next_offset, Some(50));
    assert_eq!(first.apps[0].latest.id, 76, "the newest first");
    let rest = apps(next()).await?;
    assert_eq!((rest.apps.len(), rest.next_offset), (2, None));
    let last = &rest.apps[1];
    assert_eq!((&last.key, last.count, last.total_count), (&chat, 25, 25));
    assert_eq!(last.latest.id, 25);

    // The caller can go on until it finds the app that it showed before.
    for (mut query, reached) in [(all(), false), (next(), true)] {
        query.app_anchor = Some(chat.clone());
        assert_eq!(apps(query).await?.anchor_reached, reached);
    }
    let named = |query: &str| CenterQuery {
        query: query.into(),
        ..all()
    };
    let found = apps(named("  REPEATED  ")).await?;
    assert_eq!((found.total_apps, found.query.as_str()), (1, "repeated"));
    assert_eq!((found.apps[0].count, found.apps[0].total_count), (2, 25));
    assert!(apps(named("no-match")).await?.apps.is_empty());

    let changed = Refused::Said(NotRead::Changed);
    let old = CenterQuery {
        epoch: Some("old".into()),
        ..next()
    };
    for query in [
        old,
        CenterQuery {
            revision: None,
            ..next()
        },
    ] {
        assert_eq!(refused::<QueryCenter>(&mut peer, &query).await?, changed);
    }
    let wrong = CenterQuery { page: 0, ..all() };
    let (field, rule) = (
        field_name!("page"),
        Rule::Range {
            least: 1,
            most: 1040,
        },
    );
    let invalid = Refused::Invalid { field, rule };
    assert_eq!(refused::<QueryCenter>(&mut peer, &wrong).await?, invalid);
    bench.stop().await
}

#[tokio::test]
async fn a_timeline_goes_on_from_the_day_it_began_on() -> Result<()> {
    let (bench, mut peer, before) = center().await?;
    let mut timeline = async |query: &CenterQuery| -> Result<Timeline> {
        match done::<QueryCenter>(&mut peer, query).await? {
            CenterPage::Timeline(page) => Ok(page),
            other => anyhow::bail!("{other:?}"),
        }
    };
    let mut query = CenterQuery {
        app_key: Some(before[0].app_key()),
        date: Some("older".into()),
        period_groups: true,
        ..CenterQuery::new(View::Timeline)
    };
    let first = timeline(&query).await?;
    let today = chrono::Local::now().date_naive().to_string();
    assert_eq!(first.period_day, Some(today));
    // The newest three stand apart. Two that say the same are one row.
    assert_eq!(ids(first.recent.as_deref().context("none")?), [25, 24, 23]);
    assert_eq!((first.count, first.total_rows), (22, 21));
    assert_eq!((first.entries.len(), first.next_offset), (20, Some(20)));
    query.offset = 20;
    query.epoch = Some(first.epoch);
    query.revision = Some(first.revision);
    query.period_day = first.period_day;
    let rest = timeline(&query).await?;
    assert_eq!((rest.entries.len(), rest.next_offset), (1, None));
    assert_eq!(rest.entries[0].members.len(), 2);

    // At midnight the periods are other ones.
    query.period_day = Some("2020-01-01".into());
    let refusal = refused::<QueryCenter>(&mut peer, &query).await?;
    assert_eq!(refusal, Refused::Said(NotRead::Changed));
    bench.stop().await
}

#[tokio::test]
async fn the_history_goes_on_from_its_cursor() -> Result<()> {
    let (bench, mut peer, _) = center().await?;
    let mut query = HistoryQuery {
        query: "chat".into(),
        limit: 2,
        ..HistoryQuery::default()
    };
    for expected in [[25, 24], [23, 22]] {
        let page: HistoryPage = done::<QueryHistory>(&mut peer, &query).await?;
        let of = |it: &CatalogRecord| it.notification.id;
        assert_eq!(page.records.iter().map(of).collect::<Vec<_>>(), expected);
        assert_eq!((page.epoch.as_str(), page.revision), ("epoch", 7));
        assert_eq!(page.scope_limit, 5_000);
        for record in &page.records {
            // They are not in the history yet, and the page says nothing of popups.
            assert_eq!(record.history_id, None);
            assert!(!record.notification.toast_visible);
            assert!(!record.notification.dnd_bypass);
        }
        query.cursor = page.next_cursor;
        assert!(query.cursor.is_some());
    }
    query.query = "another".into();
    let refusal = refused::<QueryHistory>(&mut peer, &query).await?;
    assert_eq!(refusal, Refused::Said(NotRead::Changed));
    let all = HistoryQuery {
        limit: 100,
        ..HistoryQuery::default()
    };
    let all = done::<QueryHistory>(&mut peer, &all).await?;
    assert!(all.anchor_reached && all.next_cursor.is_none());
    assert_eq!(all.records.len(), 76);

    assert!(
        done::<List>(&mut peer, &HistoryRequest::default())
            .await?
            .is_empty()
    );
    for (request, field) in [
        ((Some(0), 50), field_name!("before_history_id")),
        ((None, 0), field_name!("limit")),
        ((None, 201), field_name!("limit")),
    ] {
        let (before_history_id, limit) = request;
        let request = HistoryRequest {
            before_history_id,
            limit,
        };
        let refusal = refused::<List>(&mut peer, &request).await?;
        let wrong = matches!(&refusal, Refused::Invalid { field: it, .. } if *it == field);
        assert!(wrong, "{refusal:?}");
    }
    bench.stop().await
}

#[tokio::test]
async fn a_method_answers_with_what_it_did() -> Result<()> {
    let (bench, mut peer, one) = Bench::with_one().await?;
    let mut watched = bench.peer().await?;
    let mut states = watched
        .watch::<api::settings::NotificationsChanged>(&())
        .await?;
    assert_eq!(states.state().await?.count, 1);
    done::<TogglePanel>(&mut peer, &()).await?;
    assert_eq!(done::<ToggleDnd>(&mut peer, &()).await?, Some(true));
    states.until(|it| it.dnd).await?;
    let dnd = |enabled, until_unix_ms| DndRequest {
        enabled,
        until_unix_ms,
    };
    assert!(!done::<SetDnd>(&mut peer, &dnd(false, None)).await?.dnd);
    let state = done::<SetDnd>(&mut peer, &dnd(true, Some(LATER))).await?;
    assert_eq!(state.dnd_until_unix_ms, Some(LATER));
    let policy = PolicyRequest {
        app_key: "named:example chat".into(),
        policy: AppPolicy {
            silent: true,
            ..AppPolicy::default()
        },
    };
    let state = done::<SetAppPolicy>(&mut peer, &policy).await?;
    assert_eq!(state.app_policies[&policy.app_key], policy.policy);
    assert_eq!((state.count, state.history_revision), (1, 2));
    let patch = SettingsPatch {
        code_expiry_seconds: Some(60),
        ..SettingsPatch::default()
    };
    let settings = Settings {
        code_expiry_seconds: 60,
        ..Settings::default()
    };
    let state = done::<SetSettings>(&mut peer, &patch).await?;
    assert_eq!(state.settings, Some(settings));

    let snooze = SnoozeRequest {
        id: 1,
        until_unix_ms: LATER,
    };
    done::<Snooze>(&mut peer, &snooze).await?;
    let all = done::<Snapshot>(&mut peer, &()).await?;
    assert!(all.active.notifications.is_empty(), "it sleeps");
    assert_eq!(all.notifications.count, 0);
    done::<Dismiss>(&mut peer, &NotificationRequest { id: 1 }).await?;
    bench.stop().await?;

    let (bench, mut peer, _) = Bench::with_one().await?;
    assert_eq!(done::<Clear>(&mut peer, &()).await?, 1);
    assert_eq!(done::<Clear>(&mut peer, &()).await?, 0);
    bench.stop().await?;
    let (bench, mut peer, _) = Bench::with_one().await?;
    let group = GroupRequest {
        group_key: one.group_key,
    };
    assert_eq!(done::<ClearGroup>(&mut peer, &group).await?, 1);
    bench.stop().await
}

#[tokio::test]
async fn to_delete_needs_the_token_of_what_would_be_deleted() -> Result<()> {
    let (bench, mut peer, _) = Bench::with_one().await?;
    let mut prepare = async || -> Result<String> {
        let asked = done::<PrepareDelete>(&mut peer, &DeleteScope::default()).await?;
        assert_eq!((asked.count, &asked.app_key), (1, &None));
        assert_eq!(asked.selected, None);
        assert!(!asked.token.is_empty() && asked.expires_unix_ms > 0);
        Ok(asked.token)
    };
    let cancelled = DeleteRequest {
        token: prepare().await?,
        cancel: true,
    };
    let request = DeleteRequest {
        token: prepare().await?,
        cancel: false,
    };
    assert_eq!(done::<Delete>(&mut peer, &cancelled).await?, 0);
    assert_eq!(bench.engine().active().await.len(), 1);
    let expired = Refused::Said(NotDeleted::Expired);
    let late = DeleteRequest {
        cancel: false,
        ..cancelled
    };
    assert_eq!(refused::<Delete>(&mut peer, &late).await?, expired);
    assert_eq!(done::<Delete>(&mut peer, &request).await?, 1);
    assert!(bench.engine().active().await.is_empty());
    assert_eq!(refused::<Delete>(&mut peer, &request).await?, expired);

    let all = DeleteScope::default();
    let nothing = Refused::Said(NotDeleted::Nothing);
    assert_eq!(refused::<PrepareDelete>(&mut peer, &all).await?, nothing);
    bench
        .engine()
        .notify(0, incoming("Example", "Another", ""))
        .await?;
    for _ in 0..8 {
        done::<PrepareDelete>(&mut peer, &all).await?;
    }
    let busy = Refused::NotDone(NotDone::Busy);
    assert_eq!(refused::<PrepareDelete>(&mut peer, &all).await?, busy);
    bench.stop().await
}

/// Nobody else can use a token or take away the room for one, and it goes with who asked.
#[tokio::test]
async fn a_token_belongs_to_the_connection_that_asked_for_it() -> Result<()> {
    let (bench, mut peer, _) = Bench::with_one().await?;
    let mut other = bench.peer().await?;
    let all = DeleteScope::default();
    let token = done::<PrepareDelete>(&mut peer, &all).await?.token;
    for _ in 1..8 {
        done::<PrepareDelete>(&mut peer, &all).await?;
    }
    let busy = Refused::NotDone(NotDone::Busy);
    assert_eq!(refused::<PrepareDelete>(&mut peer, &all).await?, busy);
    let own = done::<PrepareDelete>(&mut other, &all).await?.token;
    assert_eq!(bench.engine().open_tickets(), 9);

    let expired = Refused::Said(NotDeleted::Expired);
    for cancel in [true, false] {
        for token in [token.clone(), "never given".into()] {
            let request = DeleteRequest { token, cancel };
            assert_eq!(refused::<Delete>(&mut other, &request).await?, expired);
        }
    }
    drop(peer);
    tokio::time::timeout(Duration::from_secs(20), async {
        while bench.engine().open_tickets() > 1 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?;
    let request = DeleteRequest {
        token: own,
        cancel: false,
    };
    assert_eq!(done::<Delete>(&mut other, &request).await?, 1);
    bench.stop().await
}

/// The app hears once of an action and of a reply, and nothing of what comes too late.
#[tokio::test]
async fn an_app_hears_once_of_what_was_done_and_never_of_what_is_gone() -> Result<()> {
    let (bench, mut peer, _) = Bench::with_one().await?;
    let mut signals = bench.engine().subscribe_signals();
    let id = 1;
    let reply = |text: &str| ReplyRequest {
        id,
        text: text.into(),
    };
    done::<SendReply>(&mut peer, &reply("Hello")).await?;
    let text = String::from("Hello");
    assert_eq!(
        signals.try_recv()?,
        NotificationSignal::Replied { id, text }
    );
    assert_eq!(signals.try_recv(), Err(TryRecvError::Empty), "once");
    let (field, rule) = (field_name!("text"), Rule::Empty);
    let empty = Refused::Invalid { field, rule };
    assert_eq!(refused::<SendReply>(&mut peer, &reply(" ")).await?, empty);
    let long = length(field_name!("text"), 1, 4096);
    let text = "x".repeat(4097);
    assert_eq!(refused::<SendReply>(&mut peer, &reply(&text)).await?, long);

    let action = |key: &str| ActionRequest {
        id,
        action_key: key.into(),
        activation_token: None,
    };
    let no_action = Refused::Said(NotHandled::NoAction);
    let refusal = refused::<InvokeAction>(&mut peer, &action("unknown")).await?;
    assert_eq!(refusal, no_action);
    done::<InvokeAction>(&mut peer, &action("open")).await?;
    let action_key = String::from("open");
    let invoked = NotificationSignal::ActionInvoked { id, action_key };
    assert_eq!(signals.try_recv()?, invoked);
    let closed = NotificationSignal::Closed { id, reason: 2 };
    assert_eq!(signals.try_recv()?, closed);
    assert_eq!(signals.try_recv(), Err(TryRecvError::Empty), "once");

    let gone = Refused::Said(NotHandled::NotFound);
    let late = refused::<InvokeAction>(&mut peer, &action("open")).await?;
    assert_eq!(late, gone);
    assert_eq!(
        refused::<SendReply>(&mut peer, &reply("Hello")).await?,
        gone
    );
    let one = NotificationRequest { id };
    assert_eq!(refused::<Dismiss>(&mut peer, &one).await?, gone);
    let snooze = |until_unix_ms| SnoozeRequest { id, until_unix_ms };
    assert_eq!(refused::<Snooze>(&mut peer, &snooze(LATER)).await?, gone);
    for never in [1, u64::MAX] {
        let refusal = refused::<Snooze>(&mut peer, &snooze(never)).await?;
        assert!(matches!(refusal, Refused::Invalid { .. }), "{refusal:?}");
    }
    assert_eq!(signals.try_recv(), Err(TryRecvError::Empty));
    bench.stop().await
}

#[tokio::test]
async fn an_action_of_the_text_is_only_for_what_the_user_saw() -> Result<()> {
    let (bench, mut peer, one) = Bench::with_one().await?;
    assert_eq!(one.context_actions[0].key, "copy-code");
    let seen = ContextActionRequest {
        id: one.id,
        created_unix_ms: one.created_unix_ms,
        updated_unix_ms: one.updated_unix_ms,
        key: "copy-code".into(),
    };
    for (request, expected) in [
        (
            ContextActionRequest {
                id: 9,
                ..seen.clone()
            },
            NotHandled::NotFound,
        ),
        (
            ContextActionRequest {
                updated_unix_ms: one.updated_unix_ms + 1,
                ..seen.clone()
            },
            NotHandled::Changed,
        ),
        (
            ContextActionRequest {
                key: "open-link".into(),
                ..seen.clone()
            },
            NotHandled::NoAction,
        ),
        // Nobody knows which application sent it.
        (
            ContextActionRequest {
                key: "focus".into(),
                ..seen
            },
            NotHandled::NoAction,
        ),
    ] {
        let refusal = refused::<RunContextAction>(&mut peer, &request).await?;
        assert_eq!(refusal, Refused::Said(expected), "{request:?}");
    }
    bench.stop().await
}

#[tokio::test]
async fn a_setting_is_refused_with_its_reason() -> Result<()> {
    let (bench, mut peer, _) = Bench::with_one().await?;
    let reading = |monitor: &str| ReadingRequest {
        monitor: monitor.into(),
        reading: true,
    };
    let refusal = refused::<SetReading>(&mut peer, &reading("DP-9")).await?;
    assert_eq!(refusal, Refused::Said(NotSet::NoMonitor));
    let monitor = MonitorState {
        id: 1,
        name: "DP-9".into(),
        focused: true,
        active_workspace_id: None,
        active_workspace_address: None,
    };
    let workspaces = WorkspaceState {
        monitors: vec![monitor],
        ..WorkspaceState::default()
    };
    // The routes of the daemon are of its own store.
    let engine = bench.engine();
    engine.know_workspaces(workspaces).await;
    done::<SetReading>(&mut peer, &reading("DP-9")).await?;

    let pause = |generation| SharingRequest {
        generation,
        pause: Pause::WhileSharing,
    };
    let refusal = refused::<SnoozeSharing>(&mut peer, &pause(1)).await?;
    assert_eq!(refusal, Refused::Said(NotSet::NotSharing));
    engine.observe_sharing(Some(true)).await;
    let state = done::<SnoozeSharing>(&mut peer, &pause(1)).await?;
    assert!(state.sharing.context("not known")?.until_sharing_ends);

    let policy = |number: usize| PolicyRequest {
        app_key: format!("named:{number}"),
        policy: AppPolicy::default(),
    };
    for number in 0..256 {
        engine
            .set_app_policy(format!("named:{number}"), AppPolicy::default())
            .await?;
    }
    done::<SetAppPolicy>(&mut peer, &policy(7)).await?;
    let refusal = refused::<SetAppPolicy>(&mut peer, &policy(256)).await?;
    assert_eq!(refusal, Refused::Said(NotSet::TooMany));
    let other = PolicyRequest {
        app_key: "chat".into(),
        ..policy(0)
    };
    let (field, rule) = (field_name!("app_key"), Rule::Form);
    let refusal = refused::<SetAppPolicy>(&mut peer, &other).await?;
    assert_eq!(refusal, Refused::Invalid { field, rule });
    bench.stop().await
}

fn notice(key: &str, notification: Incoming) -> UpdateNotice {
    UpdateNotice {
        key: key.into(),
        run_id: Some("run-1".into()),
        notification,
    }
}

#[tokio::test]
async fn an_update_is_told_once_for_its_name_and_not_without_a_store() -> Result<()> {
    let (_folder, _, engine) = NotificationEngine::persistent_fixture().await;
    let (bench, mut peer) = Bench::of(engine, StateStore::default()).await?;
    let update = || incoming("Updates", "Staged", "");
    for _ in 0..2 {
        done::<NotifyUpdate>(&mut peer, &notice("updates:run:1", update())).await?;
    }
    assert_eq!(bench.engine().active().await.len(), 1);
    let mut long = update();
    long.summary = "x".repeat(4097);
    for (wrong, field) in [
        (notice("", update()), field_name!("key")),
        (
            UpdateNotice {
                run_id: Some("../other".into()),
                ..notice("a", update())
            },
            field_name!("run_id"),
        ),
        (notice("a", long), field_name!("notification.summary")),
    ] {
        let refusal = refused::<NotifyUpdate>(&mut peer, &wrong).await?;
        let named = matches!(&refusal, Refused::Invalid { field: it, .. } if *it == field);
        assert!(named, "{refusal:?}");
    }
    bench.stop().await?;

    let (bench, mut peer, _) = Bench::with_one().await?;
    let refusal = refused::<NotifyUpdate>(&mut peer, &notice("a", update())).await?;
    assert_eq!(refusal, Refused::Said(NotTaken::Unavailable));
    bench.stop().await
}

/// Who began it may be gone. The daemon does not go away before it is saved.
#[tokio::test]
async fn a_deletion_is_finished_also_when_its_caller_is_gone() -> Result<()> {
    let (_folder, path, engine) = NotificationEngine::persistent_fixture().await;
    engine.notify(0, incoming("Example", "Old", "")).await?;
    let ticket = engine.prepare_delete("test", None, None).await?;
    let (bench, peer) = Bench::of(engine, StateStore::default()).await?;
    let delete = bench
        .daemon
        .change::<_, NotDeleted, _>(|engine| async move {
            engine.delete_confirmed("test", &ticket.token).await
        });
    {
        let mut waiting = std::pin::pin!(delete);
        assert!(futures::poll!(waiting.as_mut()).is_pending());
        // It is dropped before its task has run even once.
    }
    drop(peer);
    bench.stop().await?;
    let engine = NotificationEngine::persistent(StateStore::default(), path).await?;
    assert!(engine.history(None, 100).await?.is_empty());
    engine.shutdown().await
}

#[tokio::test]
async fn beside_another_program_everything_else_is_refused() -> Result<()> {
    let service = NotificationService::swaync();
    let bench = Bench::start(StateStore::default(), service).await?;
    let mut peer = bench.peer().await?;
    macro_rules! external {
        ($($method:ty: $params:expr => $refusal:ident),+ $(,)?) => {$({
            let refusal = refused::<$method>(&mut peer, &$params).await?;
            assert_eq!(refusal, Refused::Said($refusal::External), stringify!($method));
        })+};
    }
    let id = 1;
    external!(
        Dismiss: NotificationRequest { id } => NotHandled,
        Clear: () => NotHandled,
        SetDnd: DndRequest { enabled: true, until_unix_ms: None } => NotSet,
        SetSettings: SettingsPatch::default() => NotSet,
        List: HistoryRequest::default() => NotRead,
        QueryHistory: HistoryQuery::default() => NotRead,
        QueryCenter: CenterQuery::new(View::Apps) => NotRead,
        PrepareDelete: DeleteScope::default() => NotDeleted,
        Delete: DeleteRequest { token: "x".into(), cancel: true } => NotDeleted,
    );
    let state = done::<Snapshot>(&mut peer, &()).await?;
    assert_eq!(
        state.notifications.state,
        api::settings::NotificationState::default()
    );
    bench.stop().await
}

#[tokio::test]
async fn a_failed_start_still_closes_the_store() -> Result<()> {
    let root = tempfile::tempdir()?;
    let history = root.path().join("history.db");
    let open = || NotificationEngine::persistent(StateStore::default(), history.clone());
    let engine = open().await?;
    close_store(Some(&engine)).await?;
    // Its lock is free while the old handle still exists.
    open().await?.shutdown().await?;

    // The worker of this one has ended, so the next request to it fails.
    let error = close_store(Some(&engine)).await.err().context("closed")?;
    assert_eq!(error.to_string(), "drain notification store on shutdown");
    Ok(())
}
