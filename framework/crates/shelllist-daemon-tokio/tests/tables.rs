//! What `serve_tables!` makes of the parts that a daemon can leave out: who is let in, until
//! when, and who hears that a caller has gone.
use std::{
    fs::DirBuilder,
    os::unix::fs::DirBuilderExt as _,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use sample_api::{
    SampleDaemon,
    lamp::{self, Lamp},
};
use shelllist_daemon_core::{
    BlockingCaller, NoAnswer,
    api::Daemon as _,
    socket::{Answer, Ended, Never, NotDone, Refused},
};
use shelllist_daemon_tokio::frames::{
    Asker, Caller, FrameLimits, FrameListener, States, serve_connection,
};
use tokio::sync::{Notify, RwLock, RwLockReadGuard, mpsc};

const LONG: Duration = Duration::from_secs(10);

/// It has the lamp and no safe.
struct Half {
    /// Held by every method until it has ended.
    gate: RwLock<()>,
    ending: AtomicBool,
    begun: Notify,
    go: Notify,
    gone: mpsc::UnboundedSender<String>,
}

impl Half {
    async fn entered(&self) -> Option<RwLockReadGuard<'_, ()>> {
        let held = self.gate.read().await;
        (!self.ending.load(Ordering::SeqCst)).then_some(held)
    }

    async fn left(&self, caller: &Caller) {
        let _ = self.gone.send(caller.id().to_owned());
    }
}

impl lamp::Handler for Half {
    type Caller = Asker;

    async fn get(&self, (): (), asker: Asker) -> Answer<Lamp, Never> {
        let _ = self.gone.send(format!("asked by {}", asker.caller().id()));
        Err(Refused::NotDone(NotDone::Busy))
    }

    async fn set(&self, _: Lamp, _: Asker) -> Answer<(), Never> {
        self.begun.notify_one();
        self.go.notified().await;
        Ok(())
    }

    async fn changed(&self, (): (), _: Asker) -> Answer<States<lamp::Changed>, Never> {
        Err(Refused::NotDone(NotDone::Busy))
    }
}

shelllist_daemon_tokio::serve_tables! {
    service: Half;
    daemon: SampleDaemon;
    tables: [lamp];
    enter: entered;
    gone: left;
}

#[tokio::test]
async fn work_is_held_to_its_end_and_a_daemon_that_ends_lets_nobody_in() {
    let folder = std::path::Path::new("/tmp").join(format!("tables-{}", std::process::id()));
    DirBuilder::new().mode(0o700).create(&folder).unwrap();
    let listener = FrameListener::bind(&folder, SampleDaemon::SOCKET)
        .await
        .unwrap();
    let socket = listener.path().to_owned();
    let (gone, mut heard) = mpsc::unbounded_channel();
    let service = Arc::new(Half {
        gate: RwLock::new(()),
        ending: AtomicBool::new(false),
        begun: Notify::new(),
        go: Notify::new(),
        gone,
    });
    // What its tables declare is seen at the start.
    let too_small = FrameLimits {
        unsent_bytes: 1024 * 1024,
        ..FrameLimits::default()
    };
    let other = FrameListener::bind(&folder, "other").await.unwrap();
    let refused = other.serve(service.clone(), too_small.clone(), std::future::pending());
    let said = refused.await.unwrap_err().to_string();
    assert!(
        said.contains("declares a state of 16777216 bytes"),
        "{said}"
    );
    let (_ours, theirs) = tokio::net::UnixStream::pair().unwrap();
    let alone = serve_connection(theirs, service.clone(), too_small, std::future::pending());
    assert_eq!(
        alone.await.unwrap_err().to_string(),
        said,
        "for one caller too"
    );
    let limits = FrameLimits::default();
    let serving = tokio::spawn(listener.serve(service.clone(), limits, std::future::pending()));

    let connect = move || BlockingCaller::connect(SampleDaemon, &socket, LONG).unwrap();
    let on = Lamp {
        on: true,
        percent: 1,
        seconds_left: None,
    };
    let again = connect.clone();
    // Nobody waits for the answer of this one.
    let left = tokio::task::spawn_blocking(move || {
        let mut caller = again();
        let busy = Err(NoAnswer::Refused(Refused::NotDone(NotDone::Busy)));
        assert_eq!(caller.call::<lamp::Get>(&(), LONG), busy);
        let late = caller.call::<lamp::Set>(&on, Duration::from_millis(100));
        assert!(!late.unwrap_err().nothing_happened());
    });
    service.begun.notified().await;
    left.await.unwrap();
    let asked = heard.recv().await.unwrap();
    let left = heard.recv().await.unwrap();
    assert_eq!(asked, format!("asked by {left}"));
    assert!(service.gate.try_write().is_err(), "the work still runs");
    service.go.notify_one();
    drop(service.gate.write().await);
    assert_eq!(heard.recv().await, Some(left), "once more after the work");

    service.ending.store(true, Ordering::SeqCst);
    tokio::task::spawn_blocking(move || {
        let mut caller = connect();
        let refused = |why| NoAnswer::Refused(Refused::NotDone(why));
        let ending = caller.call::<lamp::Get>(&(), LONG);
        assert_eq!(ending, Err(refused(NotDone::Stopping)));
        // A table that is not named is not served.
        let end = caller.watch::<sample_api::safe::Turns>(&1, LONG, |_| panic!("an event"));
        assert_eq!(
            end,
            Ok(Ended::Refused(Refused::NotDone(NotDone::NotServed)))
        );
    })
    .await
    .unwrap();
    serving.abort();
    std::fs::remove_dir_all(&folder).unwrap();
}
