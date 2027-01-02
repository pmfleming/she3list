use super::*;
use crate::activity::refusal::refused;
use bar_api::status::media::MediaChanged;
use shelllist_daemon_core::{
    api::Watch as _,
    socket::{Refused, Unknown},
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Default)]
struct Activation {
    supported: AtomicBool,
    fail: AtomicBool,
    calls: AtomicUsize,
}
struct Root(Arc<Activation>);

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        self.0.supported.load(Ordering::SeqCst)
    }

    fn raise(&self) -> zbus::fdo::Result<()> {
        self.0.calls.fetch_add(1, Ordering::SeqCst);
        if self.0.fail.load(Ordering::SeqCst) {
            Err(zbus::fdo::Error::Failed("activation refused".into()))
        } else {
            Ok(())
        }
    }
}

struct Player;
#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    #[zbus(property)]
    fn can_control(&self) -> bool {
        false
    }
}

#[tokio::test]
async fn raise_uses_root_capability_without_playback_and_propagates_failure() {
    let activation = Arc::new(Activation::default());
    activation.supported.store(true, Ordering::SeqCst);
    let (_server, connection) = crate::test_support::dbus_peer(|builder| {
        builder
            .serve_at(PATH, Root(activation.clone()))
            .serve_at(PATH, Player)
    })
    .await
    .unwrap();
    let service = MediaService::default();
    *service.connection.write().await = Some(connection.clone());
    let id = "org.mpris.MediaPlayer2.browser";
    let snapshot = read_player(&connection, id).await.unwrap().player;
    assert!(snapshot.can_raise);
    assert!(!snapshot.can_control);
    let store = StateStore::default();
    let raise = async |id: &str| {
        let player_id = Some(id.into());
        let action = Action::Raise;
        let raised = service.operate(&store, Operation { player_id, action });
        raised.await.map_err(refused::<NotOperated>)
    };
    assert_eq!(raise(id).await.unwrap(), id);
    assert_eq!(activation.calls.load(Ordering::SeqCst), 1);

    activation.supported.store(false, Ordering::SeqCst);
    let read = read_player(&connection, id).await.unwrap();
    assert!(!read.player.can_raise);
    assert_eq!(raise(id).await, Err(Refused::Said(NotOperated::NotAble)));
    assert_eq!(activation.calls.load(Ordering::SeqCst), 1);

    activation.supported.store(true, Ordering::SeqCst);
    activation.fail.store(true, Ordering::SeqCst);
    assert_eq!(raise(id).await, Err(Refused::Said(NotOperated::Rejected)));
    assert_eq!(activation.calls.load(Ordering::SeqCst), 2, "no retry");
    for wrong in [
        "invalid",
        "org.mpris.MediaPlayer2.",
        "org.mpris.MediaPlayer2.a b",
    ] {
        let (field, rule) = (field_name!("player_id"), Rule::Form);
        assert_eq!(raise(wrong).await, Err(Refused::Invalid { field, rule }));
    }
    assert_eq!(activation.calls.load(Ordering::SeqCst), 2);
}

/// What somebody else owns now, and a player that never answers.
#[test]
fn a_call_that_failed_says_whether_it_can_have_been_done() {
    use zbus::fdo::Error as Said;
    let of = |error: Said| refused::<NotOperated>(failed(error.into()));
    let text = || "sentence".to_owned();
    let said = Refused::Said;
    assert_eq!(
        of(Said::ServiceUnknown(text())),
        said(NotOperated::NoPlayer)
    );
    assert_eq!(of(Said::UnknownMethod(text())), said(NotOperated::NotAble));
    assert_eq!(of(Said::AccessDenied(text())), said(NotOperated::Rejected));
    let unconfirmed = Refused::Unknown(Unknown::Unconfirmed);
    assert_eq!(of(Said::NoReply(text())), unconfirmed);
    let broken = failed(zbus::Error::InvalidReply);
    assert_eq!(refused::<NotOperated>(broken), unconfirmed);
}

/// A player moves by seconds, and nobody is asked for what no player can do.
#[tokio::test]
async fn a_player_is_moved_by_a_day_at_most_and_never_by_nothing() {
    let store = StateStore::default();
    let service = MediaService::default();
    for seconds in [0, DAY + 1, -DAY - 1, i64::MIN, i64::MAX] {
        let operation = Operation {
            player_id: Some(format!("{PREFIX}a")),
            action: Action::Seek { seconds },
        };
        let error = service.operate(&store, operation).await.unwrap_err();
        let Refused::Invalid { field, rule } = refused::<NotOperated>(error) else {
            panic!("{seconds}");
        };
        assert_eq!(field, SECONDS);
        let (least, most) = (-DAY, DAY);
        let expected = match seconds {
            0 => Rule::Form,
            _ => Rule::Range { least, most },
        };
        assert_eq!(rule, expected, "{seconds}");
    }
}

/// One player after the other, one that somebody has chosen, and what each of them does with its
/// buttons. None of it asks a player.
#[tokio::test]
async fn a_choice_stays_as_long_as_its_player_is_there() {
    let store = StateStore::default();
    let service = MediaService::default();
    let player = |name: &str| MediaPlayer {
        id: format!("{PREFIX}{name}"),
        ..MediaPlayer::default()
    };
    let choose = async |choice| service.choose(&store, choice).await;
    let no_other = Refused::Said(NotChosen::NoOther);
    service.publish(&store, vec![player("a")]).await;
    let refusal = choose(Choice::Next).await.unwrap_err();
    assert_eq!(refused::<NotChosen>(refusal), no_other);

    service
        .publish(&store, vec![player("a"), player("b")])
        .await;
    let state = choose(Choice::Next).await.unwrap();
    assert_eq!(state.pinned_player, Some(player("b").id));
    assert_eq!(state.active_player, state.pinned_player);
    assert_eq!(store.snapshot().await.media, state);
    let state = choose(Choice::Next).await.unwrap();
    assert_eq!(state.active_player, Some(player("a").id), "round and round");
    let state = choose(Choice::Player(player("b").id)).await.unwrap();
    assert_eq!(state.active_player, Some(player("b").id));
    let request = |name: &str, mode| ModeRequest {
        player_id: player(name).id,
        mode,
    };
    let seek = request("b", MediaControlMode::Seek);
    let state = service.set_mode(&store, seek).await.unwrap();
    assert_eq!(state.players[1].control_mode, MediaControlMode::Seek);

    service.publish(&store, vec![player("a")]).await;
    let state = store.snapshot().await.media;
    assert_eq!((state.pinned_player, state.players.len()), (None, 1));
    let gone = Refused::Said(NotChosen::NoPlayer);
    let refusal = choose(Choice::Player(player("b").id)).await.unwrap_err();
    assert_eq!(refused::<NotChosen>(refusal), gone);
    let tracks = request("b", MediaControlMode::Tracks);
    let refusal = service.set_mode(&store, tracks).await.unwrap_err();
    assert_eq!(refused::<NotChosen>(refusal), gone);
    let state = choose(Choice::Automatic).await.unwrap();
    assert_eq!(state.active_player, Some(player("a").id));
}

#[tokio::test]
async fn missing_raise_capability_fails_closed() {
    let (_server, connection) =
        crate::test_support::dbus_peer(|builder| builder.serve_at(PATH, Player))
            .await
            .unwrap();
    let id = "org.mpris.MediaPlayer2.legacy";
    let read = read_player(&connection, id).await.unwrap();
    assert!(!read.player.can_raise);
    assert!(raise_player(&connection, id).await.is_err());
}

#[test]
fn change_bursts_coalesce_per_player_and_all_wins() {
    let (tx, mut rx) = mpsc::channel(8);
    for name in ["b", "a", "b"] {
        tx.try_send(Change::Player(name.into())).unwrap();
    }
    let first = rx.try_recv().unwrap();
    let dirty = drain_changes(first, &mut rx).unwrap();
    assert_eq!(dirty.into_iter().collect::<Vec<_>>(), ["a", "b"]);
    tx.try_send(Change::Player("a".into())).unwrap();
    tx.try_send(Change::All).unwrap();
    let first = rx.try_recv().unwrap();
    assert!(
        drain_changes(first, &mut rx).is_none(),
        "a full refresh covers every player"
    );
}

struct CountingPlayer(Arc<AtomicUsize>);
#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl CountingPlayer {
    #[zbus(property)]
    fn playback_status(&self) -> String {
        self.0.fetch_add(1, Ordering::SeqCst);
        "Playing".into()
    }
}

#[tokio::test]
async fn a_player_signal_re_reads_only_that_player() {
    let reads = Arc::new(AtomicUsize::new(0));
    let (_server, connection) = crate::test_support::dbus_peer(|builder| {
        builder.serve_at(PATH, CountingPlayer(reads.clone()))
    })
    .await
    .unwrap();
    let store = StateStore::default();
    let service = MediaService::default();
    let mut enrichment = enrichment::Enrichment::default();
    let names = vec![format!("{PREFIX}a"), format!("{PREFIX}b")];
    let mut cache = BTreeMap::new();
    refresh_players(
        &connection,
        &store,
        &service,
        &names,
        &mut cache,
        None,
        &mut enrichment,
        None,
    )
    .await;
    let full = reads.load(Ordering::SeqCst);
    assert!(full > 0);
    assert_eq!(cache.len(), 2);
    let dirty = BTreeSet::from([names[0].clone()]);
    refresh_players(
        &connection,
        &store,
        &service,
        &names,
        &mut cache,
        Some(&dirty),
        &mut enrichment,
        None,
    )
    .await;
    assert_eq!(
        (reads.load(Ordering::SeqCst) - full) * 2,
        full,
        "one of two players re-read"
    );
    assert_eq!(
        store.snapshot().await.media.players.len(),
        2,
        "the other is published from cache"
    );
    refresh_players(
        &connection,
        &store,
        &service,
        &names[..1],
        &mut cache,
        Some(&BTreeSet::new()),
        &mut enrichment,
        None,
    )
    .await;
    assert_eq!(cache.len(), 1, "players that left are dropped");
}

struct FrozenPlayer;
#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl FrozenPlayer {
    #[zbus(property)]
    async fn playback_status(&self) -> String {
        std::future::pending().await
    }
}

#[tokio::test(start_paused = true)]
async fn a_frozen_player_is_bounded_and_dropped() {
    let (_server, connection) =
        crate::test_support::dbus_peer(|builder| builder.serve_at(PATH, FrozenPlayer))
            .await
            .unwrap();
    let store = StateStore::default();
    let service = MediaService::default();
    let mut enrichment = enrichment::Enrichment::default();
    let names = vec![format!("{PREFIX}frozen")];
    let mut cache = BTreeMap::new();
    tokio::time::timeout(
        PLAYER_READ_TIMEOUT * 2,
        refresh_players(
            &connection,
            &store,
            &service,
            &names,
            &mut cache,
            None,
            &mut enrichment,
            None,
        ),
    )
    .await
    .expect("a refresh never waits on a frozen player beyond its read budget");
    assert!(cache.is_empty());
}

/// Says more than is told of one, as any program on the bus may.
struct LoudPlayer;
#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl LoudPlayer {
    #[zbus(property)]
    fn playback_status(&self) -> String {
        "Playing".into()
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedVariant> {
        let long =
            |bytes: usize| OwnedVariant::try_from(zbus::Variant::from("é".repeat(bytes / 2)));
        HashMap::from([
            ("xesam:title".into(), long(2 * MOST_TEXT as usize).unwrap()),
            ("xesam:album".into(), long(2 * MOST_TEXT as usize).unwrap()),
            ("mpris:artUrl".into(), long(MOST_ART as usize + 2).unwrap()),
        ])
    }
}

#[tokio::test]
async fn what_players_say_always_fits_an_event() {
    let (_server, connection) =
        crate::test_support::dbus_peer(|builder| builder.serve_at(PATH, LoudPlayer))
            .await
            .unwrap();
    let store = StateStore::default();
    let service = MediaService::default();
    let mut enrichment = enrichment::Enrichment::default();
    let names: Vec<_> = (0..MOST_PLAYERS + 2)
        .map(|n| format!("{PREFIX}loud{n}"))
        .collect();
    refresh_players(
        &connection,
        &store,
        &service,
        &names,
        &mut BTreeMap::new(),
        None,
        &mut enrichment,
        None,
    )
    .await;
    let media = store.published::<MediaChanged>().await;
    MediaChanged::write_state(&media).unwrap();
    let players = media.state.players;
    assert_eq!(players.len(), MOST_PLAYERS as usize);
    assert_eq!(players[0].title.len(), MOST_TEXT as usize);
    assert_eq!(players[0].art_url, "", "half an address leads nowhere");
}

#[test]
fn a_player_that_plays_is_never_the_one_too_many() {
    let found = |n: u32, playback_status| Found {
        owner: String::new(),
        player: MediaPlayer {
            id: n.to_string(),
            playback_status,
            ..MediaPlayer::default()
        },
    };
    let mut players: Vec<_> = (0..MOST_PLAYERS + 2)
        .map(|n| found(n, PlaybackStatus::Paused))
        .collect();
    players.push(found(99, PlaybackStatus::Playing));
    keep_most(&mut players);
    assert_eq!(players.len(), MOST_PLAYERS as usize);
    assert_eq!(players.last().unwrap().player.id, "99");
    assert_eq!(players[0].player.id, "0");
}
