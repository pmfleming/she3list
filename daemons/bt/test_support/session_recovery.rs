//! End-to-end regressions on a private bus, with no host BlueZ or PipeWire access.
use std::{
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use bt_api::{
    BtDaemon,
    bluetooth::{Changed, GetSnapshot, UpdateManagement},
    model::{Seen, Snapshot},
    params::ManagementChange,
};
use zbus::{Connection, ObjectPath, fdo};

#[allow(dead_code)]
#[path = "../../../framework/crates/shelllist-daemon-tokio/tests/support/peer.rs"]
mod peer;
#[allow(dead_code)]
#[path = "../src/test_bus.rs"]
mod test_bus;
use peer::Peer;
use test_bus::{Bus, Process};

mod profile_recovery;

struct AgentManager {
    allowed: Arc<AtomicBool>,
    attempts: Arc<AtomicUsize>,
}

#[zbus::interface(name = "org.bluez.AgentManager1")]
impl AgentManager {
    fn register_agent(&self, _path: ObjectPath<'_>, _capability: &str) -> fdo::Result<()> {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        if self.allowed.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(fdo::Error::Failed("agent not ready".into()))
        }
    }

    fn unregister_agent(&self, _path: ObjectPath<'_>) {}
}

struct ObexAgentManager(Arc<AtomicUsize>);

#[zbus::interface(name = "org.bluez.obex.AgentManager1")]
impl ObexAgentManager {
    fn register_agent(&self, _path: ObjectPath<'_>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

async fn bluez(bus: &Bus, allowed: Arc<AtomicBool>, attempts: Arc<AtomicUsize>) -> Connection {
    bus.builder()
        .serve_at("/", fdo::ObjectManager)
        .serve_at("/org/bluez", AgentManager { allowed, attempts })
        .name("org.bluez")
        .build()
        .await
        .unwrap()
}

async fn enters(socket: &Path) -> Peer<BtDaemon> {
    tokio::time::timeout(peer::PATIENCE, async {
        loop {
            if let Ok(caller) = Peer::open(BtDaemon, socket).await {
                return caller;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the daemon lets nobody in")
}

async fn until(caller: &mut Peer<BtDaemon>, expected: impl Fn(&Seen) -> bool) {
    tokio::time::timeout(peer::PATIENCE, async {
        loop {
            let now = caller.call::<GetSnapshot>(&()).await.unwrap().unwrap();
            if expected(&now.seen) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the daemon did not reach the expected state");
}

fn is_away(seen: &Seen) -> bool {
    *seen == Seen::Away
}

fn is_there(seen: &Seen) -> bool {
    matches!(seen, Seen::There(_))
}

/// As it was changed, and not as it is at first.
fn does_not_trust(seen: &Seen) -> bool {
    let trusts = |now: &Snapshot| now.management.trust_after_pair;
    matches!(seen, Seen::There(now) if !trusts(now))
}

#[tokio::test]
async fn startup_recovery_and_policy_changes_reach_existing_clients() {
    for initially_present in [false, true] {
        let state = tempfile::tempdir().unwrap();
        // The socket listener enforces the XDG runtime directory contract.
        std::fs::set_permissions(state.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let bus = Bus::new();
        let address = bus.address.as_str();
        let incoming_registrations = Arc::new(AtomicUsize::new(0));
        let _obex = bus
            .builder()
            .name("org.bluez.obex")
            .serve_at(
                "/org/bluez/obex",
                ObexAgentManager(Arc::clone(&incoming_registrations)),
            )
            .build()
            .await
            .unwrap();
        let allowed = Arc::new(AtomicBool::new(false));
        let attempts = Arc::new(AtomicUsize::new(0));
        let mut service = if initially_present {
            Some(bluez(&bus, allowed.clone(), attempts.clone()).await)
        } else {
            None
        };
        let mut daemon = Process(
            Command::new(env!("CARGO_BIN_EXE_bt-daemon"))
                .arg("daemon")
                .env("DBUS_SESSION_BUS_ADDRESS", address)
                .env("DBUS_SYSTEM_BUS_ADDRESS", address)
                .env("BT_DAEMON_STATE_DIR", state.path())
                .env_remove("BT_DAEMON_OBEX_INCOMING")
                .env("XDG_RUNTIME_DIR", state.path().canonicalize().unwrap())
                .env("PIPEWIRE_REMOTE", "bt-daemon-test-no-server")
                .env("RUST_LOG", "error")
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let socket = state.path().join("bt-daemon.sock");
        let mut caller = enters(&socket).await;
        until(&mut caller, is_away).await;
        assert!(daemon.0.try_wait().unwrap().is_none());
        let mut watched = caller.watch::<Changed>(&()).await.unwrap();
        assert_eq!(watched.state().await.unwrap().seen, Seen::Away);

        if service.is_none() {
            service = Some(bluez(&bus, allowed.clone(), attempts.clone()).await);
        }
        // Agent registration failures must keep the API available and retry even
        // if BlueZ keeps the same owner throughout startup.
        tokio::time::timeout(Duration::from_secs(10), async {
            while attempts.load(Ordering::SeqCst) == 0 {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap();
        until(&mut caller, is_away).await;
        allowed.store(true, Ordering::SeqCst);
        until(&mut caller, is_there).await;
        assert!(attempts.load(Ordering::SeqCst) >= 2);

        let change = ManagementChange {
            trust_after_pair: Some(false),
            ..ManagementChange::default()
        };
        let updated = caller.call::<UpdateManagement>(&change).await.unwrap();
        let updated = updated.unwrap().unwrap();
        assert!(!updated.management.trust_after_pair);
        // No adapter/device signals are emitted by this mock. The policy update
        // itself must trigger both the cache refresh and the event.
        let told = watched.until(|it| does_not_trust(&it.seen)).await;
        told.expect("nobody was told of the change");
        until(&mut caller, does_not_trust).await;

        let service = service.take().unwrap();
        service.release_name("org.bluez").await.unwrap();
        watched.until(|it| is_away(&it.seen)).await.unwrap();
        until(&mut caller, is_away).await;
        let _replacement = bluez(&bus, allowed.clone(), attempts.clone()).await;
        until(&mut caller, does_not_trust).await;
        // It is the same process, and whoever watches has heard all of it.
        watched.until(|it| does_not_trust(&it.seen)).await.unwrap();
        assert!(daemon.0.try_wait().unwrap().is_none());
        // Even with obexd present, default startup/recovery must not claim incoming transfers.
        assert_eq!(incoming_registrations.load(Ordering::SeqCst), 0);
    }
}
