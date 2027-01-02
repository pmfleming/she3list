//! Who comes in.
use super::{super::room::Room, *};
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

fn soon() -> FrameLimits {
    FrameLimits {
        opening: SOON,
        ..FrameLimits::default()
    }
}

#[tokio::test]
async fn a_caller_that_speaks_lines_of_json_is_cut_off_at_the_deadline() {
    let (logs, _capture) = Logs::start();
    let door = Door::open(Service::new(), soon()).await;
    let begun = Instant::now();
    let mut stream = door.stream().await;
    let line = b"{\"kind\":\"call\",\"id\":\"hunter2\",\"method\":\"a\"}\n";
    assert!(line.len() < OPENING_BYTES);
    stream.write_all(line).await.unwrap();
    assert_eq!(
        all(&mut stream).await,
        OURS.encode(),
        "only the opening came"
    );
    assert!((SOON..LONG).contains(&begun.elapsed()));
    assert_eq!(logs.matching(&["WARN", "lines of JSON"]).len(), 1);
    assert!(logs.matching(&["hunter2"]).is_empty());
    door.closed().await;
}

#[tokio::test]
async fn each_mismatch_closes_the_connection_and_the_journal_says_which_it_was() {
    let mut line = br#"{"kind":"call","id":"hunter2"}"#.to_vec();
    line.resize(OPENING_BYTES, b' ');
    let cases = [
        (line, Mismatch::NotOurs, "theirs=\"none\"".to_owned()),
        (
            super::opening("other-api", 1).encode().to_vec(),
            Mismatch::OtherApi,
            format!("theirs=\"{}\"", "01".repeat(32)),
        ),
        (
            super::opening("test-api", 2).encode().to_vec(),
            Mismatch::OtherBuild,
            format!("theirs=\"{}\"", "02".repeat(32)),
        ),
    ];
    for (theirs, mismatch, fingerprint) in cases {
        let (logs, _capture) = Logs::start();
        let door = Door::usual().await;
        let mut stream = door.stream().await;
        // What follows would be a call of this api, and is not read.
        let sent = [theirs, bytes(&Outgoing::call(1, WORK, body(&Work::Finish)))].concat();
        stream.write_all(&sent).await.unwrap();
        assert_eq!(all(&mut stream).await, OURS.encode(), "{mismatch}");
        let service = door.closed().await;
        assert_eq!(service.begun.load(Ordering::SeqCst), 0, "{mismatch}");
        assert!(service.gone.lock().unwrap().is_empty(), "nobody was there");
        let lines = logs.matching(&["turned away by its opening"]);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains(&mismatch.to_string()), "{lines:?}");
        assert!(lines[0].contains(&format!("ours={}", "01".repeat(32))));
        assert!(lines[0].contains(&fingerprint), "{lines:?}");
        assert!(logs.matching(&["hunter2"]).is_empty());
        assert!(logs.matching(&["other-api"]).is_empty());
    }
}

#[tokio::test]
async fn another_user_is_turned_away_before_anything_is_said() {
    let (logs, _capture) = Logs::start();
    let door = Door::open_for(Service::new(), FrameLimits::default(), |it| it.0.uid += 1).await;
    let mut stream = door.stream().await;
    assert_eq!(all(&mut stream).await, b"", "not even the opening");
    assert_eq!(logs.matching(&["WARN", "another user"]).len(), 1);
}

#[tokio::test]
async fn there_are_so_many_connections_and_one_that_ends_makes_room() {
    let limits = FrameLimits {
        connections: 2,
        ..FrameLimits::default()
    };
    let door = Door::open(Service::new(), limits).await;
    let mut first = door.caller().await;
    // One that has not said who it is counts too.
    let second = door.stream().await;
    let mut third = door.stream().await;
    assert_eq!(all(&mut third).await, b"");
    first.is_heard(1).await;
    drop(second);
    let end = Instant::now() + LONG;
    loop {
        let mut stream = door.stream().await;
        let mut byte = [0];
        if stream.read(&mut byte).await.is_ok_and(|count| count == 1) {
            break;
        }
        assert!(Instant::now() < end, "no room again");
        sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn the_journal_is_told_once_each_time_there_are_many_connections() {
    let (logs, _capture) = Logs::start();
    let limits = FrameLimits {
        connections: 5,
        many_connections: 3,
        ..FrameLimits::default()
    };
    let door = Door::open(Service::new(), limits).await;
    let warnings = || logs.matching(&["WARN", "many connections are open", "open=3"]);
    let mut callers = vec![door.caller().await, door.caller().await];
    assert!(warnings().is_empty());
    callers.push(door.caller().await);
    assert_eq!(warnings().len(), 1);
    callers.push(door.caller().await);
    callers.push(door.caller().await);
    assert_eq!(warnings().len(), 1, "told above it");
    assert_eq!(all(&mut door.stream().await).await, b"");
    // Two stay. The others leave their places a little later.
    callers.truncate(2);
    let end = Instant::now() + LONG;
    while warnings().len() == 1 {
        assert!(Instant::now() < end, "not told again");
        drop(door.caller_if_there_is_room().await);
        sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(warnings().len(), 2);
    assert_eq!(logs.matching(&["many connections are open"]).len(), 2);
}

#[test]
fn only_a_rise_to_the_number_is_told() {
    let (logs, _capture) = Logs::start();
    let room = Room::new(&FrameLimits {
        connections: 4,
        many_connections: 3,
        ..FrameLimits::default()
    });
    let told = || logs.matching(&["many connections are open"]).len();
    let mut inside: Vec<_> = (0..4).map(|_| room.enter().unwrap()).collect();
    assert_eq!(told(), 1);
    assert!(room.enter().is_none());
    // Down to the number and up again: it was never below.
    inside.pop();
    inside.push(room.enter().unwrap());
    assert_eq!(told(), 1);
    inside.truncate(2);
    assert_eq!(told(), 1);
    inside.push(room.enter().unwrap());
    assert_eq!(told(), 2);
}

/// With real connections: each has both of its ends in this process.
#[tokio::test]
async fn five_hundred_and_twelve_callers_come_in_and_no_more() {
    let (logs, _capture) = Logs::start();
    let files = getrlimit(Resource::Nofile);
    let enough = Rlimit {
        current: files.maximum,
        ..files
    };
    setrlimit(Resource::Nofile, enough).unwrap();
    let door = Door::usual().await;
    let warnings = || logs.matching(&["many connections are open"]);
    let mut callers = Vec::new();
    for count in 1..=512 {
        callers.push(door.caller().await);
        assert_eq!(warnings().len(), usize::from(count >= 64), "{count}");
    }
    assert!(warnings()[0].contains("open=64"), "{:?}", warnings());
    assert!(logs.matching(&["turned away"]).is_empty());
    assert_eq!(all(&mut door.stream().await).await, b"");
    assert_eq!(logs.matching(&["turned away", "limit=512"]).len(), 1);
    for caller in [0, 511] {
        callers[caller].is_heard(1).await;
    }
}

#[tokio::test]
async fn an_opening_may_come_in_pieces_and_with_the_first_frame() {
    let door = Door::usual().await;
    let mut peer = Peer {
        stream: door.stream().await,
        frames: FrameReader::new(),
        unread: Vec::new(),
    };
    let sent = [&OURS.encode()[..], &bytes(&unlock(1, PASSPHRASE))].concat();
    for part in sent.chunks(29) {
        peer.stream.write_all(part).await.unwrap();
        sleep(Duration::from_millis(2)).await;
    }
    let mut theirs = [0; OPENING_BYTES];
    peer.stream.read_exact(&mut theirs).await.unwrap();
    assert_eq!(peer.answer::<(), NotUnlocked>(1).await, Ok(()));
}

/// The other door and this one are never open together.
#[tokio::test]
async fn a_daemon_has_one_door() {
    let folder = Directory::new();
    let lines = JsonlListener::bind(&folder.0, "test").await.unwrap();
    assert!(FrameListener::bind(&folder.0, "test").await.is_err());
    drop(lines);
    let frames = FrameListener::bind(&folder.0, "test").await.unwrap();
    assert!(JsonlListener::bind(&folder.0, "test").await.is_err());
    assert_eq!(frames.path(), folder.0.join("test.sock"));
}

/// The blocking caller of the framework is the other side here.
#[tokio::test]
async fn the_two_sides_of_the_framework_understand_each_other() {
    use test_api::{Count, Start as Started, Unlock as Unlocked};
    #[derive(Debug, Clone, Copy)]
    struct AnotherBuild;
    impl Api for AnotherBuild {
        const OPENING: Opening = super::opening("test-api", 2);
        const SOCKET: &'static str = "test";
    }
    let mut door = Door::usual().await;
    let path = door.path.clone();
    let service = door.service.clone();
    let calling = tokio::task::spawn_blocking(move || {
        let other = BlockingCaller::connect(AnotherBuild, &path, LONG);
        assert_eq!(
            other.err(),
            Some(CannotConnect::Mismatch(Mismatch::OtherBuild))
        );

        let mut daemon = BlockingCaller::connect(TestDaemon, &path, LONG).unwrap();
        let unlock = |passphrase: &str| Unlock {
            passphrase: Secret::new(passphrase.to_owned()),
        };
        assert_eq!(daemon.call::<Unlocked>(&unlock(PASSPHRASE), LONG), Ok(()));
        let wrong = NoAnswer::Refused(Refused::Said(NotUnlocked::Wrong));
        assert_eq!(daemon.call::<Unlocked>(&unlock("x"), LONG), Err(wrong));
        let refused = daemon.watch::<Count>(&Part::Refuse, LONG, |_| ControlFlow::Break(()));
        let said = Refused::Said(NotWatched::NoSuchPart);
        assert_eq!(refused, Ok(Ended::Refused(said)));

        let (result, rest) = daemon
            .call_then::<Started>(&Start::Go(Part::Done), LONG)
            .unwrap();
        let mut events = 0;
        let end = rest.watch(|_| {
            events += 1;
            ControlFlow::Continue(())
        });
        assert_eq!((result, end, events), (5, Ok(Ended::Finished), 2));

        let mut seen = Vec::new();
        let mut watch = |enough: usize| {
            daemon.watch::<Count>(&Part::Numbers, LONG, |event| {
                let Event::State((count, _)) = event else {
                    panic!("{event:?}");
                };
                seen.push(count);
                service.count(0);
                if seen.len() == enough {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            })
        };
        assert_eq!(watch(3), Ok(Ended::Stopped));
        // The second one ends with the daemon.
        let ended = watch(usize::MAX);
        (seen, ended)
    });
    until(|| door.service.number.load(Ordering::SeqCst) > 10).await;
    door.stop();
    let (seen, ended) = timeout(LONG, calling).await.unwrap().unwrap();
    assert_eq!(seen[..3], [0, 1, 2]);
    assert_eq!(ended, Ok(Ended::Closing));
    door.closed().await;
}

/// A file where somebody has written what the caller of a test says.
#[tokio::test]
async fn whoever_only_looks_whether_a_daemon_is_there_is_no_trouble() {
    let (logs, _capture) = Logs::start();
    let door = Door::usual().await;
    drop(door.stream().await);
    let mut stream = std::os::unix::net::UnixStream::connect(&door.path).unwrap();
    stream.write_all(&OURS.encode()[..10]).unwrap();
    drop(stream);
    until(|| logs.matching(&["left before its opening"]).len() == 2).await;
    door.caller().await.is_heard(1).await;
    assert!(logs.matching(&["WARN"]).is_empty());
}
