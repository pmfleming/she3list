use super::{
    DEADLINE, Ledger, Memo, ask, background, build_rows, choose_builds, is_other_build,
    keep_background, remote, serve,
};
use crate::{FILE_NAME, Store};
use anyhow::Result;
use shelllist_daemon_core::api::CallTo;
use shelllist_daemon_tokio::frames::FrameLimits;
use shelllist_update_status::{Lane, Phase, RunRecord, Stored};
use std::{
    fs,
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        net::{UnixListener, UnixStream},
        process::CommandExt,
    },
    path::Path,
    process::Command,
    time::{Duration, Instant},
};
use update_api::{
    UpdateObservations,
    building::{BackgroundBuild, BuildSettings, BuildState},
    examples,
    generations::JobSeen,
    observations::{Background, Builds, History, Jobs, Releases, Unreadable},
};

/// Asks a reader of its own, as systemd starts one for each connection.
fn request<M>(directory: &Path) -> Result<M::Result>
where
    M: CallTo<UpdateObservations, Params = (), Refused = Unreadable>,
{
    let (ours, theirs) = UnixStream::pair().unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| answer(directory, theirs));
        ask::<M>(ours, Instant::now() + DEADLINE)
    })
}
fn answer(directory: &Path, stream: UnixStream) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        stream.set_nonblocking(true).unwrap();
        let stream = tokio::net::UnixStream::from_std(stream).unwrap();
        let never = std::future::pending();
        serve(directory, stream, FrameLimits::default(), never)
            .await
            .unwrap();
    });
}
const CHOSEN: BuildSettings = BuildSettings {
    in_background: true,
    on_battery: false,
};
fn record() -> RunRecord {
    let mut run = update_api::examples::run();
    (run.lane, run.components) = (Lane::System, Vec::new());
    (run.job.id, run.job.phase, run.job.error) = ("committed".into(), Phase::Staged, None);
    (run.job.started_at, run.job.finished_at) = (1, Some(2));
    run
}

#[test]
fn nothing_written_nothing_in_it_and_not_readable_are_three_things() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(request::<History>(root.path()).unwrap(), None);
    assert_eq!(request::<Jobs>(root.path()).unwrap(), None);
    assert_eq!(request::<Releases>(root.path()).unwrap(), None);
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);

    let database = root.path().join(FILE_NAME);
    let store = Store::open(&database, true, true).unwrap();
    store.replace("jobs", &[]).unwrap();
    store.replace("releases", &[]).unwrap();
    let jobs = request::<Jobs>(root.path()).unwrap().unwrap();
    assert_eq!(jobs.len(), Lane::ALL.len());
    assert!(jobs.iter().all(|it| it.job == JobSeen::NotRecorded));
    assert_eq!(request::<Releases>(root.path()).unwrap(), Some(vec![]));

    store.publish(&record()).unwrap();
    assert_eq!(
        request::<History>(root.path()).unwrap(),
        Some(vec![record()])
    );
    let jobs = request::<Jobs>(root.path()).unwrap().unwrap();
    assert_eq!(jobs[0].lane, Lane::System);
    assert_eq!(jobs[0].job, JobSeen::Recorded(Box::new(record().job)));

    drop(store);
    fs::write(database, b"corrupt authoritative database").unwrap();
    assert!(request::<History>(root.path()).is_err());
    assert!(request::<Jobs>(root.path()).is_err());
    assert!(request::<Releases>(root.path()).is_err());
}

#[test]
fn a_broken_job_does_not_hide_the_others_and_a_broken_release_is_an_error() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(&root.path().join(FILE_NAME), true, true).unwrap();
    let job = String::from_utf8(record().job.encode().unwrap()).unwrap();
    let rows = [("system".into(), "broken".into()), ("ai-tools".into(), job)];
    store.replace("jobs", &rows).unwrap();
    let jobs = request::<Jobs>(root.path()).unwrap().unwrap();
    assert!(matches!(jobs[0].job, JobSeen::Unreadable { .. }));
    assert!(matches!(jobs[1].job, JobSeen::Recorded(_)));
    assert_eq!(jobs[2].job, JobSeen::NotRecorded);
    store
        .replace("releases", &[("one".into(), "broken".into())])
        .unwrap();
    assert!(request::<Releases>(root.path()).is_err());
}

#[test]
fn what_was_chosen_for_the_builds_comes_back_and_a_broken_word_is_no_choice() {
    let root = tempfile::tempdir().unwrap();
    let database = root.path().join(FILE_NAME);
    let ledger = Ledger::of(root.path());
    assert_eq!(request::<Builds>(root.path()).unwrap(), None);
    for (in_background, on_battery) in [(true, false), (false, true), (true, true)] {
        let chosen = BuildSettings {
            in_background,
            on_battery,
        };
        choose_builds(&ledger, chosen).unwrap();
        assert_eq!(request::<Builds>(root.path()).unwrap(), Some(chosen));
    }
    let store = Store::open(&database, true, true).unwrap();
    for rows in [
        vec![("in-background".into(), "on".into())],
        vec![
            ("in-background".into(), "on".into()),
            ("on-battery".into(), "1".into()),
        ],
    ] {
        store.replace("builds", &rows).unwrap();
        assert!(request::<Builds>(root.path()).is_err(), "{rows:?}");
    }
}

#[test]
fn what_became_of_a_build_by_itself_comes_back_in_the_same_words() {
    let root = tempfile::tempdir().unwrap();
    let ledger = Ledger::of(root.path());
    assert_eq!(request::<Background>(root.path()).unwrap(), None);
    let why = "two lines\nand a \"quote\"".to_owned();
    for state in [
        BuildState::Begun,
        BuildState::Built,
        BuildState::Failed { why },
        BuildState::BatteryLow,
        BuildState::Stopped,
    ] {
        let build = BackgroundBuild {
            plan: "0123456789abcdef".into(),
            state,
            since: 7,
        };
        keep_background(&ledger, Some(&build)).unwrap();
        assert_eq!(background(&ledger).unwrap(), Some(build.clone()));
        assert_eq!(request::<Background>(root.path()).unwrap(), Some(build));
    }
    keep_background(&ledger, None).unwrap();
    assert_eq!(background(&ledger).unwrap(), None);
    let store = Store::open(&root.path().join(FILE_NAME), true, true).unwrap();
    let row = ("state".into(), "begun".into());
    store.replace("background-build", &[row]).unwrap();
    assert!(request::<Background>(root.path()).is_err());
}

/// Whoever reads for the session says it, so that nobody takes it for a broken history.
#[test]
fn a_reader_of_another_build_is_told_from_one_that_fails() {
    use shelllist_daemon_core::{
        api::Daemon as _,
        socket::{Fingerprint, Opening},
    };
    use std::io::Write as _;
    let root = tempfile::tempdir().unwrap();
    let socket = root.path().join("reader.sock");
    let owner = rustix::process::geteuid().as_raw();
    let ledger = Ledger::asked_at(root.path(), &socket, owner);
    assert!(!is_other_build(&background(&ledger).unwrap_err()));
    let listener = UnixListener::bind(&socket).unwrap();
    let other = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let opening = Opening {
            fingerprint: Fingerprint::from_bytes([0; 32]),
            ..UpdateObservations::OPENING
        };
        stream.write_all(&opening.encode()).unwrap();
    });
    assert!(is_other_build(&background(&ledger).unwrap_err()));
    other.join().unwrap();
}

#[test]
fn stalled_reader_has_a_deadline() {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let start = Instant::now();
    assert!(ask::<History>(ours, start + DEADLINE).is_err());
    assert!(start.elapsed() < Duration::from_secs(3));
    drop(theirs);
}

// Invoked by cross_uid_reader below after dropping supplementary groups and UID.
#[test]
fn unprivileged_subprocess() {
    let Some(root) = std::env::var_os("OBSERVATION_TEST_DIRECTORY") else {
        return;
    };
    assert!(!rustix::process::geteuid().is_root());
    let root = Path::new(&root);
    let database = root.join(FILE_NAME);
    assert_eq!(fs::metadata(&database).unwrap().uid(), 0);
    // Reproduces the real bug, including read-only DB and owner-only writable tshm.
    assert!(Store::open(&database, false, true).is_err());
    let socket = root.join("reader.sock");
    assert_eq!(remote::<History>(&socket, 0).unwrap(), Some(vec![record()]));
    let jobs = remote::<Jobs>(&socket, 0).unwrap().unwrap();
    assert_eq!(jobs[0].job, JobSeen::Recorded(Box::new(record().job)));
    assert_eq!(
        remote::<Releases>(&socket, 0).unwrap(),
        Some(examples::releases())
    );
    assert_eq!(remote::<Builds>(&socket, 0).unwrap(), Some(CHOSEN));
    assert!(
        std::fs::OpenOptions::new()
            .write(true)
            .open(database)
            .is_err()
    );
}

#[test]
#[ignore = "run in a user namespace with UID mappings, or as root"]
fn cross_uid_reader() {
    assert!(rustix::process::geteuid().is_root());
    // A dev shell can put TMPDIR beneath a private parent directory.
    let root = tempfile::tempdir_in("/tmp").unwrap();
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let database = root.path().join(FILE_NAME);
    let writer = Store::open(&database, true, true).unwrap();
    writer.publish(&record()).unwrap();
    let release = serde_json::to_string(&examples::releases()[0]).unwrap();
    writer
        .replace("releases", &[("fixture".into(), release)])
        .unwrap();
    // The rows that `choose_builds` writes, with the one writer there may be in a process.
    writer.replace("builds", &build_rows(CHOSEN)).unwrap();
    let before = writer.runs().unwrap()[0].encode().unwrap();
    let socket = root.path().join("reader.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    fs::set_permissions(socket, fs::Permissions::from_mode(0o666)).unwrap();
    // The checkout can live in a private home; execute the child from this
    // public fixture directory after dropping privileges.
    let executable_directory = tempfile::tempdir_in("/tmp").unwrap();
    fs::set_permissions(
        executable_directory.path(),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let executable = executable_directory.path().join("reader-test");
    fs::copy(std::env::current_exe().unwrap(), &executable).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
    let mounts = ReadOnlyFixture::optional(root.path());
    let mut child = Command::new(&executable)
        .args([
            "--exact",
            "public::tests::unprivileged_subprocess",
            "--nocapture",
        ])
        .env("OBSERVATION_TEST_DIRECTORY", root.path())
        .uid(65534)
        .gid(65534)
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    let mut served = 0;
    loop {
        if let Ok((stream, _)) = listener.accept() {
            stream.set_read_timeout(Some(DEADLINE)).unwrap();
            stream.set_write_timeout(Some(DEADLINE)).unwrap();
            // A fresh process must open Turso under the read-only mount policy;
            // sharing the writer's in-process engine registry would mask bugs.
            let status = Command::new(&executable)
                .args(["--exact", "public::tests::service_subprocess"])
                .env("OBSERVATION_TEST_DIRECTORY", root.path())
                .stdin(std::process::Stdio::from(std::os::fd::OwnedFd::from(
                    stream,
                )))
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success());
            served += 1;
        }
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        if Instant::now() >= end {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("Cross-UID reader timed out");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(mounts);
    assert_eq!(served, 4);
    assert_eq!(writer.runs().unwrap()[0].encode().unwrap(), before);
    for suffix in ["", "-wal", "-tshm"] {
        let metadata = fs::metadata(format!("{}{suffix}", database.display())).unwrap();
        assert_eq!(metadata.uid(), 0);
        assert_eq!(metadata.mode() & 0o777, 0o644);
    }
}

#[test]
fn missing_or_non_root_reader_is_an_error() {
    let root = tempfile::tempdir().unwrap();
    let socket = root.path().join("reader.sock");
    assert!(remote::<History>(&socket, 0).is_err());
    if !rustix::process::geteuid().is_root() {
        let _listener = UnixListener::bind(&socket).unwrap();
        assert_eq!(
            format!("{:#}", remote::<History>(&socket, 0).err().unwrap()),
            format!(
                "Connect to system observation reader: Somebody else listens at {}",
                socket.display()
            )
        );
    }
}

// Exercise the service's mount boundary without installing anything on the host.
struct ReadOnlyFixture(std::path::PathBuf);
impl ReadOnlyFixture {
    fn optional(root: &Path) -> Option<Self> {
        std::env::var_os("OBSERVATION_TEST_READONLY")?;
        for namespace in ["user", "mnt"] {
            assert_ne!(
                fs::read_link(format!("/proc/self/ns/{namespace}")).unwrap(),
                std::path::PathBuf::from(
                    std::env::var(format!(
                        "OBSERVATION_TEST_PARENT_{}",
                        namespace.to_uppercase()
                    ))
                    .expect("Capture parent namespace identities before unshare")
                ),
                "Run inside unshare --user --map-auto --map-root-user --mount"
            );
        }
        let run = |args: &[&std::ffi::OsStr]| {
            assert!(Command::new("mount").args(args).status().unwrap().success());
        };
        let sidecar = root.join(format!("{FILE_NAME}-tshm"));
        run(&["--bind".as_ref(), root.as_os_str(), root.as_os_str()]);
        run(&["--bind".as_ref(), sidecar.as_os_str(), sidecar.as_os_str()]);
        run(&["-o".as_ref(), "remount,bind,ro".as_ref(), root.as_os_str()]);
        for suffix in ["", "-wal"] {
            assert!(
                fs::OpenOptions::new()
                    .write(true)
                    .open(root.join(format!("{FILE_NAME}{suffix}")))
                    .is_err()
            );
        }
        assert!(fs::OpenOptions::new().write(true).open(sidecar).is_ok());
        Some(Self(root.into()))
    }
}
impl Drop for ReadOnlyFixture {
    fn drop(&mut self) {
        for path in [self.0.join(format!("{FILE_NAME}-tshm")), self.0.clone()] {
            assert!(Command::new("umount").arg(path).status().unwrap().success());
        }
    }
}

#[test]
fn service_subprocess() {
    let Some(root) = std::env::var_os("OBSERVATION_TEST_DIRECTORY") else {
        return;
    };
    assert!(rustix::process::geteuid().is_root());
    let stream = UnixStream::from(rustix::io::dup(std::io::stdin()).unwrap());
    answer(Path::new(&root), stream);
}

#[test]
fn unchanged_settled_store_is_answered_without_another_root_reader() {
    use super::{Clock, MEMO_AGE};
    use std::{cell::Cell, time::SystemTime};
    let root = tempfile::tempdir().unwrap();
    let database = root.path().join(FILE_NAME);
    fs::write(&database, b"one").unwrap();
    let memo = Memo::new();
    let fetches = Cell::new(0);
    let read = |clock: Clock| {
        memo.read(&database, clock, || {
            fetches.set(fetches.get() + 1);
            Ok(())
        })
        .is_ok()
    };
    // Every stamp is ten seconds old from this observer's point of view.
    let settled = |age: Duration| Clock {
        wall: SystemTime::now() + Duration::from_secs(10),
        monotonic: Instant::now() + age,
    };
    // Just written: same-tick writes could share a timestamp, so always read.
    assert!(read(Clock::now()) && read(Clock::now()));
    assert_eq!(fetches.get(), 2);
    assert!(read(settled(Duration::ZERO)) && read(settled(Duration::ZERO)));
    assert_eq!(fetches.get(), 3, "settled and unchanged: no second reader");
    fs::write(&database, b"changed").unwrap();
    assert!(read(settled(Duration::ZERO)) && read(settled(Duration::ZERO)));
    assert_eq!(fetches.get(), 4, "a database write is a new revision");
    fs::write(root.path().join(format!("{FILE_NAME}-wal")), b"frame").unwrap();
    assert!(read(settled(Duration::ZERO)));
    assert_eq!(fetches.get(), 5, "a WAL commit is a new revision");
    assert!(read(settled(MEMO_AGE)));
    assert_eq!(
        fetches.get(),
        6,
        "an old reply is refreshed even when unchanged"
    );
    // What was asked for before somebody said "forget" is an answer, and it is not remembered.
    let asked = Cell::new(0);
    for (forgets, times) in [(true, 1), (false, 2), (false, 2)] {
        let long = settled(MEMO_AGE * 2);
        let answer = memo.read(&database, long, || {
            asked.set(asked.get() + 1);
            forgets.then(super::forget);
            Ok(())
        });
        assert!(answer.is_ok());
        assert_eq!(asked.get(), times);
    }
    // Failures are never remembered and retire the previous reply.
    assert!(
        memo.read(&database, settled(MEMO_AGE * 4), || anyhow::bail!("down"))
            .is_err()
    );
    assert!(read(settled(MEMO_AGE * 2)));
    assert_eq!(fetches.get(), 7);
}

#[test]
fn routine_reader_activations_do_not_reach_the_journal() {
    let module = include_str!("../../../../nix/system-updates.nix");
    let reader = module
        .split("\"nixos-update-observations@\" = {")
        .nth(1)
        .and_then(|unit| unit.split("\n      };").next())
        .unwrap();
    assert!(reader.contains("update-observation-reader"));
    // Errors are written to stderr; they must stay above the unit's filter.
    assert!(reader.contains("LogLevelMax = \"notice\""));
    assert!(reader.contains("SyslogLevel = \"warning\""));
}
