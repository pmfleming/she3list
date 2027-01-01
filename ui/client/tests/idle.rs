//! What a client costs while nothing happens, measured over the whole process.

use std::os::unix::net::UnixListener;
use std::time::{Duration, Instant};

use client::{Client, Limits, Options};
use futures_lite::future::block_on;
use lines::{CHANGES, Event, LinesDaemon};

#[expect(dead_code, reason = "nothing is asked here")]
#[path = "support/lines.rs"]
mod lines;

/// Nanoseconds on a processor, and how often a thread was put on one.
fn used() -> (u64, u64) {
    let tasks = std::fs::read_dir("/proc/self/task").unwrap();
    let numbers = tasks.filter_map(|it| {
        let text = std::fs::read_to_string(it.ok()?.path().join("schedstat")).ok()?;
        let mut words = text.split_whitespace().map(|it| it.parse::<u64>().unwrap());
        Some((words.next()?, words.nth(1)?))
    });
    numbers.fold((0, 0), |sum, it| (sum.0 + it.0, sum.1 + it.1))
}

/// A desktop has eight daemons. All are missing, and somebody waits for each.
#[test]
fn missing_and_silent_daemons_cost_next_to_nothing() {
    let folder = tempfile::tempdir_in("/tmp").unwrap();
    let missing = folder.path().join("missing.sock");
    let start = |path: &std::path::Path, limits| {
        let (client, work) = Client::new(Options::new(LinesDaemon, path).limits(limits));
        std::thread::spawn(move || block_on(work));
        let mut changes = client.subscribe(&[CHANGES], Event::parse);
        let first = block_on(changes.next());
        std::thread::spawn(move || block_on(async { while changes.next().await.is_some() {} }));
        (client, first)
    };
    // As after the first quarter of a minute: the pause has reached its limit.
    let long_gone = Limits {
        first_pause: 10_000,
        ..Limits::default()
    };
    let missing: Vec<_> = (0..8).map(|_| start(&missing, long_gone.clone())).collect();
    std::thread::sleep(Duration::from_millis(500));

    let begun = (Instant::now(), used());
    std::thread::sleep(Duration::from_secs(11));
    let (time, runs) = used();
    let (time, runs) = (time - begun.1.0, runs - begun.1.1);
    let passed = begun.0.elapsed();
    println!(
        "8 missing daemons, {:.0} s: {} µs of processor time, {runs} wake-ups",
        passed.as_secs_f32(),
        time / 1_000,
    );
    // A five-hundredth of one core. It was a tenth of that, unoptimised.
    assert!(u128::from(time) < passed.as_nanos() / 500);
    assert!(runs < 200, "{runs} wake-ups");

    // A daemon that is there and has nothing to say: no timer at all.
    let quiet = folder.path().join("quiet.sock");
    let listener = UnixListener::bind(&quiet).unwrap();
    let (client, work) = Client::new(Options::new(LinesDaemon, &quiet));
    std::thread::spawn(move || block_on(work));
    let _peer = listener.accept().unwrap();
    drop(missing);
    std::thread::sleep(Duration::from_millis(500));
    let begun = used();
    std::thread::sleep(Duration::from_secs(3));
    let runs = used().1 - begun.1;
    println!("a quiet daemon, 3 s: {runs} wake-ups");
    assert!(runs <= 5, "{runs} wake-ups");
    drop(client);
}
