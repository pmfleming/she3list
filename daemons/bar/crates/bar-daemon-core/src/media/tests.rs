use super::*;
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
    let snapshot = read_player(&connection, id).await.unwrap();
    assert!(snapshot.can_raise);
    assert!(!snapshot.can_control);
    assert_eq!(service.operation(Some(id), "raise").await.unwrap(), id);
    assert_eq!(activation.calls.load(Ordering::SeqCst), 1);

    activation.supported.store(false, Ordering::SeqCst);
    assert!(!read_player(&connection, id).await.unwrap().can_raise);
    assert!(service.operation(Some(id), "raise").await.is_err());
    assert_eq!(activation.calls.load(Ordering::SeqCst), 1);

    activation.supported.store(true, Ordering::SeqCst);
    activation.fail.store(true, Ordering::SeqCst);
    assert!(service.operation(Some(id), "raise").await.is_err());
    assert_eq!(activation.calls.load(Ordering::SeqCst), 2, "no retry");
    assert!(service.operation(Some("invalid"), "raise").await.is_err());
    assert_eq!(activation.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn missing_raise_capability_fails_closed() {
    let (_server, connection) =
        crate::test_support::dbus_peer(|builder| builder.serve_at(PATH, Player))
            .await
            .unwrap();
    let id = "org.mpris.MediaPlayer2.legacy";
    assert!(!read_player(&connection, id).await.unwrap().can_raise);
    assert!(raise_player(&connection, id).await.is_err());
    let mut old_snapshot = serde_json::to_value(MediaPlayer::default()).unwrap();
    old_snapshot.as_object_mut().unwrap().remove("can_raise");
    assert!(
        !serde_json::from_value::<MediaPlayer>(old_snapshot)
            .unwrap()
            .can_raise
    );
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
