use super::{DEADLINE, MAX_REPLY, Namespace, Payload, Reply, Request, exchange, remote, serve};
use crate::{FILE_NAME, Store};
use shelllist_update_status::RunRecord;
use std::io::{Read, Write};
use std::{
    fs,
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        net::UnixListener,
        process::CommandExt,
    },
    process::Command,
};
use std::{
    os::unix::net::UnixStream,
    path::Path,
    time::{Duration, Instant},
};

fn request(directory: &Path, input: &[u8]) -> Reply {
    let mut output = Vec::new();
    serve(directory, input, &mut output).unwrap();
    let length = u32::from_be_bytes(output[..4].try_into().unwrap()) as usize;
    assert_eq!(length, output.len() - 4);
    serde_json::from_slice(&output[4..]).unwrap()
}
fn record() -> RunRecord {
    serde_json::from_value(serde_json::json!({
        "schema_version":1,"lane":"system","notification_owner":"desktop","components":[],
        "job":{"schema_version":1,"id":"committed","operation":"run-delayed","status":"completed","phase":"staged",
        "started_at":1,"updated_at":2,"finished_at":2,"pid":1,"boot_id":"boot","process_start":"1","exit_code":0,"error":null}
    })).unwrap()
}

#[test]
fn fixed_api_preserves_absent_empty_and_authoritative_failure() {
    let root = tempfile::tempdir().unwrap();
    for opcode in [b"1H", b"1J", b"1R"] {
        assert!(request(root.path(), opcode).result.is_ok());
    }
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    for invalid in [
        b"".as_slice(),
        b"1",
        b"2H",
        b"1Hmore",
        b"/etc/shadow",
        b"SELECT",
        b"1M",
    ] {
        assert!(request(root.path(), invalid).result.is_err());
    }
    let database = root.path().join(FILE_NAME);
    let store = Store::open(&database, true, true).unwrap();
    store.replace("jobs", &[]).unwrap();
    assert!(
        matches!(request(root.path(), b"1J").result.unwrap(), Payload::Jobs(Some(rows)) if rows.is_empty())
    );
    store.publish(&record()).unwrap();
    let Payload::History(Some(history)) = request(root.path(), b"1H").result.unwrap() else {
        panic!("missing history")
    };
    assert_eq!(history.runs[0].job.id, "committed");
    assert!(history.errors.is_empty());
    drop(store);
    fs::write(database, b"corrupt authoritative database").unwrap();
    assert!(request(root.path(), b"1H").result.is_err());
    assert!(request(root.path(), b"1J").result.is_err());
    assert!(request(root.path(), b"1R").result.is_err());
}

#[test]
fn rejects_oversized_truncated_wrong_version_and_error_replies() {
    for response in [
        ((MAX_REPLY + 1) as u32).to_be_bytes().to_vec(),
        vec![0, 0, 0, 10, b'{'],
        framed(br#"{"version":2,"result":{"Ok":{"jobs":null}}}"#),
        framed(br#"{"version":1,"result":{"Err":"database unavailable"}}"#),
    ] {
        let (mut client, mut server) = UnixStream::pair().unwrap();
        let thread = std::thread::spawn(move || {
            let mut request = Vec::new();
            server.read_to_end(&mut request).unwrap();
            assert_eq!(request, b"1J");
            let _ = server.write_all(&response);
        });
        assert!(exchange(&mut client, Request::Namespace(Namespace::Jobs)).is_err());
        thread.join().unwrap();
    }
}
fn framed(body: &[u8]) -> Vec<u8> {
    [(body.len() as u32).to_be_bytes().as_slice(), body].concat()
}

#[test]
fn stalled_reader_has_a_deadline() {
    let (mut client, server) = UnixStream::pair().unwrap();
    let start = Instant::now();
    assert!(exchange(&mut client, Request::History).is_err());
    assert!(start.elapsed() < Duration::from_secs(3));
    drop(server);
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
    for request in [
        Request::History,
        Request::Namespace(Namespace::Jobs),
        Request::Namespace(Namespace::Releases),
    ] {
        match remote(&root.join("reader.sock"), request).unwrap() {
            Payload::History(Some(history)) => assert_eq!(history.runs[0].job.id, "committed"),
            Payload::Jobs(Some(rows)) => assert_eq!(rows[0].0, "system"),
            Payload::Releases(Some(rows)) => {
                assert_eq!(rows, [("fixture".into(), "current".into())])
            }
            _ => panic!("missing committed observation"),
        }
    }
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
    writer
        .replace("releases", &[("fixture".into(), "current".into())])
        .unwrap();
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
    assert_eq!(served, 3);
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
    assert!(remote(&socket, Request::History).is_err());
    if !rustix::process::geteuid().is_root() {
        let _listener = UnixListener::bind(&socket).unwrap();
        assert_eq!(
            remote(&socket, Request::History).err().unwrap().to_string(),
            "Untrusted observation reader"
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
    serve(Path::new(&root), &stream, &stream).unwrap();
}

#[test]
fn unchanged_settled_store_is_answered_without_another_root_reader() {
    use super::{Clock, MEMO_AGE, Memo};
    use std::{cell::Cell, sync::Mutex, time::SystemTime};
    let root = tempfile::tempdir().unwrap();
    let database = root.path().join(FILE_NAME);
    fs::write(&database, b"one").unwrap();
    let memo = Memo(Mutex::new(Vec::new()));
    let fetches = Cell::new(0);
    let read = |clock: Clock, request: Request| {
        memo.read(&database, request, clock, || {
            fetches.set(fetches.get() + 1);
            Ok(Payload::Jobs(Some(Vec::new())))
        })
        .is_ok()
    };
    // Every stamp is ten seconds old from this observer's point of view.
    let settled = |age: Duration| Clock {
        wall: SystemTime::now() + Duration::from_secs(10),
        monotonic: Instant::now() + age,
    };
    let jobs = Request::Namespace(Namespace::Jobs);
    // Just written: same-tick writes could share a timestamp, so always read.
    assert!(read(Clock::now(), jobs) && read(Clock::now(), jobs));
    assert_eq!(fetches.get(), 2);
    assert!(read(settled(Duration::ZERO), jobs) && read(settled(Duration::ZERO), jobs));
    assert_eq!(fetches.get(), 3, "settled and unchanged: no second reader");
    assert!(read(settled(Duration::ZERO), Request::History));
    assert_eq!(fetches.get(), 4, "requests are remembered separately");
    fs::write(&database, b"changed").unwrap();
    assert!(read(settled(Duration::ZERO), jobs) && read(settled(Duration::ZERO), jobs));
    assert_eq!(fetches.get(), 5, "a database write is a new revision");
    fs::write(root.path().join(format!("{FILE_NAME}-wal")), b"frame").unwrap();
    assert!(read(settled(Duration::ZERO), jobs));
    assert_eq!(fetches.get(), 6, "a WAL commit is a new revision");
    assert!(read(settled(MEMO_AGE), jobs));
    assert_eq!(
        fetches.get(),
        7,
        "an old reply is refreshed even when unchanged"
    );
    // Failures are never remembered and retire the previous reply.
    assert!(
        memo.read(&database, jobs, settled(MEMO_AGE * 2), || anyhow::bail!(
            "down"
        ))
        .is_err()
    );
    assert!(read(settled(MEMO_AGE * 2), jobs));
    assert_eq!(fetches.get(), 8);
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
