//! Requirements 4 (one writer per process, fair and bounded), 5 (uncertain
//! writes), 7 (retention) and 9 (observability).
mod common;
use common::*;
use std::time::{Duration, Instant};
use store::{
    Limits, Overflow, Registration, State, TableLimit, Trouble, Why, WriteError, sql,
    testing::{Fault, TestStore},
};

fn both(first: Overflow) -> TestStore {
    let mut alpha = notes("alpha", first);
    alpha.transaction_limit = Duration::from_millis(300);
    TestStore::new(vec![alpha, notes("beta", Overflow::Refuse)])
}

fn health(test: &TestStore, name: &str) -> store::NamespaceHealth {
    let all = test.store.health().namespaces;
    all.into_iter().find(|one| one.name == name).expect(name)
}

/// One namespace keeps its queue full the whole time. Every write of the other
/// overtakes the flood.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_flood_does_not_starve_the_others() {
    let test = both(Overflow::DropOldest);
    let (alpha, beta) = (
        ready(&test.store, "alpha").await,
        ready(&test.store, "beta").await,
    );
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flood = std::thread::spawn({
        let stop = stop.clone();
        move || {
            let mut sent = 0_u64;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let body = format!("flood {sent}");
                let insert = "INSERT INTO alpha__notes(body) VALUES (?1)";
                alpha.submit(vec![sql!(insert, body)]).expect("submit");
                sent += 1;
            }
            sent
        }
    });
    until("the flood fills the queue", || {
        health(&test, "alpha").counts.dropped > 0
    })
    .await;
    for index in 0..20 {
        let before = health(&test, "alpha").counts.committed;
        add(&beta, "beta", &format!("note {index}")).await.unwrap();
        let during = health(&test, "alpha").counts.committed - before;
        // At most the one that was running, one turn, and one after it.
        assert!(during <= 3, "{during} flood writes came first");
        assert!(health(&test, "alpha").queued > 100, "the flood paused");
    }
    let state = health(&test, "alpha");
    assert_eq!(state.state, State::Degraded(Trouble::DroppingWrites));
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let sent = flood.join().unwrap();
    until("the queue drains", || health(&test, "alpha").queued == 0).await;
    until("it recovers", || health(&test, "alpha").state == State::Ok).await;
    let counts = health(&test, "alpha").counts;
    assert_eq!(counts.committed + counts.dropped, sent, "{counts:?}");
    assert_eq!(bodies(&beta, "beta").await.len(), 20);
}

/// A transaction that is begun and then forgotten holds the writer only for
/// its own time limit, and is undone.
#[tokio::test(flavor = "multi_thread")]
async fn a_stalled_transaction_loses_its_turn() {
    let test = both(Overflow::Refuse);
    let (alpha, beta) = (
        ready(&test.store, "alpha").await,
        ready(&test.store, "beta").await,
    );
    let mut stalled = alpha.transaction().await.unwrap();
    stalled
        .execute(sql!("INSERT INTO alpha__notes(body) VALUES ('half')"))
        .await
        .unwrap();
    let started = Instant::now();
    add(&beta, "beta", "through").await.unwrap();
    let waited = started.elapsed();
    assert!(waited < Duration::from_secs(2), "{waited:?}");
    assert_eq!(stalled.commit().await, Err(WriteError::TimedOut));
    assert_eq!(
        health(&test, "alpha").state,
        State::Degraded(Trouble::TransactionsTimeOut)
    );
    assert_eq!(health(&test, "alpha").counts.timed_out, 1);
    assert!(bodies(&alpha, "alpha").await.is_empty());
    add(&alpha, "alpha", "whole").await.unwrap();
    assert_eq!(health(&test, "alpha").state, State::Ok);
}

/// A single statement that never ends is stopped inside the engine.
#[tokio::test(flavor = "multi_thread")]
async fn a_runaway_statement_is_interrupted() {
    let test = both(Overflow::Refuse);
    let (alpha, beta) = (
        ready(&test.store, "alpha").await,
        ready(&test.store, "beta").await,
    );
    let endless = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n) ";
    let runaway = alpha.write(vec![
        sql!("INSERT INTO alpha__notes(body) VALUES ('first')"),
        sql!(format!(
            "{endless} INSERT INTO alpha__notes(body) SELECT i FROM n"
        )),
    ]);
    let started = Instant::now();
    let (runaway, beside) = tokio::join!(runaway, add(&beta, "beta", "through"));
    assert_eq!(runaway, Err(WriteError::TimedOut));
    beside.unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
    assert!(bodies(&alpha, "alpha").await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_queue_does_what_was_declared() {
    let mut alpha = notes("alpha", Overflow::DropOldest);
    alpha.queue = Limits {
        jobs: 3,
        bytes: 1 << 20,
    };
    alpha.transaction_limit = Duration::from_secs(2);
    let mut beta = notes("beta", Overflow::Refuse);
    beta.queue = Limits {
        jobs: 3,
        bytes: 1 << 20,
    };
    let test = TestStore::new(vec![alpha, beta]);
    let (alpha, beta) = (
        ready(&test.store, "alpha").await,
        ready(&test.store, "beta").await,
    );
    // The writer is kept busy, so everything below stays queued.
    let hold = alpha.transaction().await.unwrap();
    let insert = |name: &str, index: i64| {
        vec![sql!(
            format!("INSERT INTO {name}__notes(body) VALUES (?1)"),
            format!("n{index}")
        )]
    };
    let mut refused = 0;
    for index in 0..5 {
        alpha.submit(insert("alpha", index)).unwrap();
        refused += u32::from(beta.submit(insert("beta", index)) == Err(WriteError::QueueFull));
    }
    assert_eq!((refused, health(&test, "beta").counts.refused), (2, 2));
    assert_eq!(health(&test, "beta").queued, 3);
    assert_eq!(health(&test, "alpha").counts.dropped, 2);
    assert_eq!(
        health(&test, "beta").state,
        State::Degraded(Trouble::RefusingWrites)
    );
    hold.rollback().await.unwrap();
    until("both drain", || {
        health(&test, "alpha").queued + health(&test, "beta").queued == 0
            && health(&test, "alpha").state == State::Ok
            && health(&test, "beta").state == State::Ok
    })
    .await;
    assert_eq!(bodies(&alpha, "alpha").await, ["n2", "n3", "n4"]);
    assert_eq!(bodies(&beta, "beta").await, ["n0", "n1", "n2"]);
    // A caller that waits hears that its write was dropped.
    let hold = alpha.transaction().await.unwrap();
    let waiting = tokio::spawn({
        let alpha = alpha.clone();
        async move { add(&alpha, "alpha", "dropped").await }
    });
    until("it is queued", || health(&test, "alpha").queued == 1).await;
    for index in 10..13 {
        alpha.submit(insert("alpha", index)).unwrap();
    }
    assert_eq!(waiting.await.unwrap(), Err(WriteError::Dropped));
    drop(hold);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_batch_is_stored_whole_or_not_at_all() {
    let test = both(Overflow::Refuse);
    let alpha = ready(&test.store, "alpha").await;
    let insert = |body: &str| sql!("INSERT INTO alpha__notes(body) VALUES (?1)", body);
    let clash = alpha
        .write(vec![insert("a"), insert("b"), insert("a")])
        .await;
    assert!(matches!(clash, Err(WriteError::Constraint(_))), "{clash:?}");
    assert!(bodies(&alpha, "alpha").await.is_empty());
    assert_eq!(
        alpha
            .write(vec![insert("a"), insert("b")])
            .await
            .unwrap()
            .rows_changed,
        2
    );
    for sql in [
        "COMMIT",
        "PRAGMA synchronous=OFF",
        "DELETE FROM beta__notes",
        "DROP TABLE alpha__notes",
    ] {
        let refused = alpha.write(vec![sql!(sql)]).await;
        assert!(
            matches!(refused, Err(WriteError::NotAllowed(_))),
            "{sql}: {refused:?}"
        );
    }
    // Inside a transaction a refused statement does not end it.
    let mut open = alpha.transaction().await.unwrap();
    let count = open
        .query(sql!("SELECT count(*) FROM alpha__notes"))
        .await
        .unwrap();
    assert_eq!(count[0].integer(0), Some(2));
    assert!(open.execute(sql!("COMMIT")).await.is_err());
    assert!(open.execute(insert("a")).await.is_err());
    open.execute(insert("c")).await.unwrap();
    assert_eq!(open.commit().await.unwrap().rows_changed, 1);
    // Dropping one undoes it.
    let mut dropped = alpha.transaction().await.unwrap();
    dropped.execute(insert("d")).await.unwrap();
    drop(dropped);
    assert_eq!(bodies(&alpha, "alpha").await, ["a", "b", "c"]);
}

/// Whether the commit really happened or not, it is never called a success,
/// and only the namespace it concerns has to act.
#[tokio::test(flavor = "multi_thread")]
async fn an_uncertain_write_fences_its_namespace() {
    for (fault, stored) in [(Fault::CommitUnheard, true), (Fault::CommitLost, false)] {
        let test = both(Overflow::Refuse);
        let (alpha, beta) = (
            ready(&test.store, "alpha").await,
            ready(&test.store, "beta").await,
        );
        add(&alpha, "alpha", "before").await.unwrap();
        test.faults.once(fault);
        let error = add(&alpha, "alpha", "perhaps").await.unwrap_err();
        assert!(matches!(error, WriteError::Uncertain(_)) && !error.nothing_stored());
        // Reopening the file does not lift the fence, and an old handle does
        // not get around it.
        ready(&test.store, "beta").await;
        add(&beta, "beta", "goes on").await.unwrap();
        let fenced = test.store.namespace("alpha");
        assert_eq!(
            fenced.ready().err().map(|error| error.why),
            Some(Why::Fenced)
        );
        assert!(matches!(
            add(&alpha, "alpha", "again").await,
            Err(WriteError::Unavailable(_))
        ));
        fenced.reopen();
        let alpha = ready(&test.store, "alpha").await;
        let expected: &[&str] = if stored {
            &["before", "perhaps"]
        } else {
            &["before"]
        };
        assert_eq!(bodies(&alpha, "alpha").await, expected, "{fault:?}");
        assert_eq!(health(&test, "alpha").counts.uncertain, 1);
    }
    // A rollback that fails is no better.
    let test = both(Overflow::Refuse);
    let alpha = ready(&test.store, "alpha").await;
    test.faults.once(Fault::Write);
    test.faults.once(Fault::Rollback);
    assert!(matches!(
        add(&alpha, "alpha", "x").await,
        Err(WriteError::Uncertain(_))
    ));
    test.store.namespace("alpha").reopen();
    assert!(
        bodies(&ready(&test.store, "alpha").await, "alpha")
            .await
            .is_empty()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn tables_stay_within_their_limits() {
    let logs = Registration::new("logs", "logs", Overflow::DropOldest)
        .migration(
            "CREATE TABLE logs__rows(id INTEGER PRIMARY KEY, at_ms INTEGER NOT NULL, body TEXT) STRICT;
             CREATE INDEX logs__rows_at ON logs__rows(at_ms);",
        )
        .limit(TableLimit::KeepNewest {
            table: "logs__rows",
            order_by: "at_ms",
            max_rows: 100,
            max_age: Some(Duration::from_secs(3600)),
        });
    let kept = Registration::new("kept", "kept", Overflow::Refuse)
        .migration("CREATE TABLE kept__rows(id INTEGER PRIMARY KEY) STRICT;")
        .limit(TableLimit::RefuseBeyond {
            table: "kept__rows",
            max_rows: 3,
        });
    let test = TestStore::new(vec![logs, kept]);
    let logs = ready(&test.store, "logs").await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let row = |at: i64| sql!("INSERT INTO logs__rows(at_ms, body) VALUES (?1, 'x')", at);
    // Older than an hour: gone, although there is room.
    logs.write((0..20).map(|index| row(now - 7_200_000 + index)).collect())
        .await
        .unwrap();
    let count = async |sql| logs.query(sql!(sql)).await.unwrap()[0].integer(0).unwrap();
    let deadline = Instant::now() + SOON;
    while count("SELECT count(*) FROM logs__rows").await > 0 {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Far more than the limit, in one write and in many.
    logs.write((0..5000).map(|index| row(now + index)).collect())
        .await
        .unwrap();
    for index in 0..150 {
        logs.write(vec![row(now + 10_000 + index)]).await.unwrap();
        assert!(count("SELECT count(*) FROM logs__rows").await <= 5000 + 111);
    }
    let left = count("SELECT count(*) FROM logs__rows").await;
    assert!((100..=111).contains(&left), "{left}");
    assert_eq!(
        count("SELECT max(at_ms) FROM logs__rows").await,
        now + 10_149
    );

    let kept = ready(&test.store, "kept").await;
    let add = |many: usize| vec![sql!("INSERT INTO kept__rows DEFAULT VALUES"); many];
    kept.write(add(3)).await.unwrap();
    let full = kept.write(add(1)).await.unwrap_err();
    assert_eq!(
        full,
        WriteError::TableFull {
            table: "kept__rows".into(),
            limit: 3
        }
    );
    kept.write(vec![sql!("DELETE FROM kept__rows WHERE id=1")])
        .await
        .unwrap();
    kept.write(add(1)).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn oversized_writes_are_refused_before_they_are_queued() {
    let mut alpha = notes("alpha", Overflow::Refuse);
    alpha.max_transaction_bytes = 1000;
    let test = TestStore::new(vec![alpha]);
    let alpha = ready(&test.store, "alpha").await;
    assert_eq!(
        add(&alpha, "alpha", &"x".repeat(1001)).await,
        Err(WriteError::TooLarge)
    );
    let mut open = alpha.transaction().await.unwrap();
    let insert = |body: String| sql!("INSERT INTO alpha__notes(body) VALUES (?1)", body);
    open.execute(insert("a".repeat(600))).await.unwrap();
    assert_eq!(
        open.execute(insert("b".repeat(600))).await,
        Err(WriteError::TooLarge)
    );
    assert_eq!(open.commit().await, Err(WriteError::TooLarge));
    assert!(bodies(&alpha, "alpha").await.is_empty());
}

/// Even a bug in the writer itself is met: the callers hear that the outcome
/// is unknown, and the store comes back.
#[tokio::test(flavor = "multi_thread")]
async fn a_panic_in_the_writer_is_survived() {
    let test = both(Overflow::Refuse);
    let (alpha, beta) = (
        ready(&test.store, "alpha").await,
        ready(&test.store, "beta").await,
    );
    add(&beta, "beta", "before").await.unwrap();
    test.faults.once(Fault::Panic);
    assert!(matches!(
        add(&alpha, "alpha", "x").await,
        Err(WriteError::Uncertain(_))
    ));
    until("it is fenced", || {
        test.store
            .namespace("alpha")
            .ready()
            .err()
            .map(|error| error.why)
            == Some(Why::Fenced)
    })
    .await;
    let beta = ready(&test.store, "beta").await;
    add(&beta, "beta", "after").await.unwrap();
    assert_eq!(bodies(&beta, "beta").await, ["before", "after"]);
    test.store.namespace("alpha").reopen();
    assert!(
        bodies(&ready(&test.store, "alpha").await, "alpha")
            .await
            .is_empty()
    );

    // The same inside a transaction the caller holds.
    let alpha = ready(&test.store, "alpha").await;
    let open = alpha.transaction().await.unwrap();
    test.faults.once(Fault::Panic);
    assert!(matches!(open.commit().await, Err(WriteError::Uncertain(_))));
}
