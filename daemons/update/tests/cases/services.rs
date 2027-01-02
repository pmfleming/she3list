//! The three programs of root that answer a connection, each as a process of its own and with
//! the connection as its standard input, as systemd hands it over. They run with the made-up
//! configuration of a fixture, and root's own sockets are never touched.
use crate::common::{Fixture, journal::Running};
use shelllist_daemon_core::{
    BlockingCaller,
    api::{Call as _, Daemon},
    blocking_caller::NoAnswer,
    socket,
};
use std::{
    io::{Read, Write},
    os::{
        fd::OwnedFd,
        unix::{fs::PermissionsExt as _, net::UnixStream},
    },
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use update_api::{
    UpdateActions, UpdateObservations, UpdatePolicy,
    actions::Begin,
    building::{BuildChange, BuildSettings, Power, PowerWarning, StopWarning},
    observations::Builds,
    params::Action,
    policy::{Set, SetBuilds},
    refusals::{NotSaved, NotStarted},
};

const PATIENCE: Duration = Duration::from_secs(20);
const OPENED_AGAIN: &str = "the ledger is opened again";
const ACTIONS: &[&str] = &["admin", "action-service"];
pub(super) const POLICY: &[&str] = &["admin", "policy-service"];
const OBSERVATIONS: &[&str] = &["observation-reader"];

/// As the unit does it: the connection is the first descriptor and the second.
pub(super) fn start(f: &Fixture, program: &[&str]) -> (UnixStream, Child) {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let [first, more @ ..] = program else {
        unreachable!()
    };
    let mut command = f.worker(first);
    command.args(more);
    command.stdin(Stdio::from(OwnedFd::from(theirs.try_clone().unwrap())));
    command.stdout(Stdio::from(OwnedFd::from(theirs)));
    command.stderr(Stdio::piped());
    (ours, command.spawn().unwrap())
}

pub(super) fn over<D: Daemon>(daemon: D, stream: UnixStream) -> BlockingCaller<D> {
    BlockingCaller::over(daemon, stream, PATIENCE).unwrap()
}

/// It ends by itself, and well.
pub(super) fn ends(mut child: Child) {
    let end = Instant::now() + PATIENCE;
    while Instant::now() < end {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "{status}");
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    child.kill().unwrap();
    panic!("the program does not end");
}

const CHOSEN: BuildSettings = BuildSettings {
    in_background: false,
    on_battery: true,
};
const CHANGE: BuildChange = BuildChange {
    settings: CHOSEN,
    warning: StopWarning::NotShown,
};

#[tokio::test]
async fn whose_system_it_is_is_answered_by_all_three_and_each_ends_with_its_caller() {
    let f = Fixture::system().await;
    f.effect("systemctl", "systemctl");

    let (stream, child) = start(&f, ACTIONS);
    let mut root = over(UpdateActions, stream);
    root.call::<Begin>(&Action::CheckSystem, PATIENCE).unwrap();
    drop(root);
    ends(child);
    assert_eq!(f.calls().last().unwrap()[2], "start");

    let (stream, child) = start(&f, POLICY);
    let mut root = over(UpdatePolicy, stream);
    let saved = root.call::<SetBuilds>(&CHANGE, PATIENCE).unwrap();
    assert_eq!((saved.settings, saved.stops), (CHOSEN, false));
    drop(root);
    ends(child);

    let (stream, child) = start(&f, OBSERVATIONS);
    let mut root = over(UpdateObservations, stream);
    let read = root.call::<Builds>(&(), PATIENCE).unwrap();
    assert_eq!(read, Some(CHOSEN));
    drop(root);
    ends(child);
}

/// The group of a socket is only its first door. Whoever is through it and is not whose system
/// it is begins nothing and decides nothing, and may read what every account may read.
#[tokio::test]
async fn somebody_else_begins_nothing_decides_nothing_and_may_read() {
    let mut f = Fixture::system().await;
    f.effect("systemctl", "systemctl");
    // Whoever runs the tests is now somebody else.
    f.config.username = "nobody".into();
    let calls = f.calls().len();

    let (stream, child) = start(&f, ACTIONS);
    let mut root = over(UpdateActions, stream);
    for action in [Action::CheckSystem, Action::Recover, Action::Reboot] {
        let refused = root.call::<Begin>(&action, PATIENCE).unwrap_err();
        assert!(
            matches!(
                refused,
                NoAnswer::Refused(socket::Refused::Said(NotStarted::NotYours))
            ),
            "{action:?}: {refused}"
        );
    }
    drop(root);
    ends(child);
    assert_eq!(f.calls().len(), calls, "something was started");

    let (stream, child) = start(&f, POLICY);
    let mut root = over(UpdatePolicy, stream);
    let not_yours = |refused| {
        let NoAnswer::Refused(socket::Refused::Said(why)) = refused else {
            panic!("{refused}");
        };
        assert_eq!(why, NotSaved::NotYours);
    };
    not_yours(root.call::<SetBuilds>(&CHANGE, PATIENCE).unwrap_err());
    // Whoever it is hears nothing about the packages either: this one is not configured.
    not_yours(root.call::<Set>(&Set::example(), PATIENCE).unwrap_err());
    assert!(!f.config.packages_directory().join("policy.json").exists());
    drop(root);
    ends(child);

    let (stream, child) = start(&f, OBSERVATIONS);
    let mut root = over(UpdateObservations, stream);
    assert_eq!(root.call::<Builds>(&(), PATIENCE).unwrap(), None);
    drop(root);
    ends(child);
}

/// The programs as they are installed, and not the played worker with a made-up configuration:
/// whoever starts one of them without being root gets nothing from it, and it takes nothing
/// from the connection.
#[test]
fn the_installed_programs_answer_nobody_when_they_are_not_root() {
    if nix::unistd::geteuid().is_root() {
        return;
    }
    let worker = env!("CARGO_BIN_EXE_update-worker");
    let reader = env!("CARGO_BIN_EXE_update-observation-reader");
    for (program, args, opening, why) in [
        (
            worker,
            &["action-service"][..],
            UpdateActions::OPENING,
            "updates require root",
        ),
        (
            worker,
            &["policy-service"],
            UpdatePolicy::OPENING,
            "updates require root",
        ),
        (
            reader,
            &[],
            UpdateObservations::OPENING,
            "requires system ownership",
        ),
    ] {
        let (mut ours, theirs) = UnixStream::pair().unwrap();
        ours.write_all(&opening.encode()).unwrap();
        let child = Command::new(program)
            .args(args)
            .env_clear()
            .stdin(Stdio::from(OwnedFd::from(theirs.try_clone().unwrap())))
            .stdout(Stdio::from(OwnedFd::from(theirs)))
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let ended = child.wait_with_output().unwrap();
        assert_eq!(ended.status.code(), Some(1), "{args:?}");
        let said = String::from_utf8_lossy(&ended.stderr);
        assert!(said.contains(why), "{args:?}: {said}");
        ours.set_read_timeout(Some(PATIENCE)).unwrap();
        let mut answer = Vec::new();
        // With what was not read yet the end can be an error too.
        let _ = ours.read_to_end(&mut answer);
        assert!(answer.is_empty(), "{args:?}: {answer:?}");
    }
}

/// What a press on "Update" is answered, without a warning shown before, and what the program
/// says in the journal.
pub(super) fn press(f: &Fixture, plan: &str) -> (Result<(), NotStarted>, String) {
    let action = Action::Update {
        plan: plan.into(),
        warning: PowerWarning::NotShown,
    };
    let (stream, mut child) = start(f, ACTIONS);
    let mut root = over(UpdateActions, stream);
    let answer = root
        .call::<Begin>(&action, PATIENCE)
        .map_err(|why| match why {
            NoAnswer::Refused(socket::Refused::Said(why)) => why,
            why => panic!("it was not refused in words: {why}"),
        });
    drop(root);
    let mut journal = String::new();
    let mut said = child.stderr.take().unwrap();
    said.read_to_string(&mut journal).unwrap();
    ends(child);
    (answer, journal)
}

/// Where the ledger cannot be read nobody knows that the person builds on battery. Then they
/// are warned as if they did not, and the journal says why.
#[tokio::test]
async fn a_choice_that_cannot_be_read_is_taken_for_no_and_the_journal_says_so() {
    let (f, _upower) = super::update::on_mains().await;
    f.effect("systemctl", "systemctl");
    f.mark("on-battery");
    update_worker::building::choose(&f.config, CHOSEN).unwrap();
    let plan = super::update::plan(&f);
    let (answer, journal) = press(&f, &plan);
    answer.unwrap();
    assert!(!journal.contains("cannot be read"), "{journal}");

    // Everybody could write this file, so nobody believes it.
    let ledger = f.config.state_directory.join("updates-turso-v1.db");
    std::fs::set_permissions(&ledger, std::fs::Permissions::from_mode(0o666)).unwrap();
    let calls = f.calls().len();
    let (answer, journal) = press(&f, &plan);
    let power = Power::Battery;
    assert_eq!(answer, Err(NotStarted::NotOnMains { power }));
    assert_eq!(f.calls().len(), calls, "something was started");
    for part in ["whether to build on battery cannot be read", "Untrusted"] {
        assert!(journal.contains(part), "{journal}");
    }
}

/// A place of one of root's sockets is not held by who says nothing: when its time is over the
/// caller is told so, and the program ends by itself long before systemd would kill it.
#[tokio::test]
async fn a_program_that_is_told_to_end_says_so_to_who_says_nothing() {
    let f = Fixture::system().await;
    for (program, opening) in [
        (ACTIONS, UpdateActions::OPENING),
        (POLICY, UpdatePolicy::OPENING),
        (OBSERVATIONS, UpdateObservations::OPENING),
    ] {
        let (mut stream, child) = start(&f, program);
        stream.set_read_timeout(Some(PATIENCE)).unwrap();
        stream.write_all(&opening.encode()).unwrap();
        let mut theirs = [0; socket::OPENING_BYTES];
        stream.read_exact(&mut theirs).unwrap();
        opening.check(&theirs).unwrap();
        // It hears signals before it says who it is.
        let told = Instant::now();
        let pid = nix::unistd::Pid::from_raw(i32::try_from(child.id()).unwrap());
        nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGTERM).unwrap();
        let mut rest = Vec::new();
        stream.read_to_end(&mut rest).unwrap();
        assert!(rest.is_empty(), "nothing was asked: {rest:?}");
        ends(child);
        assert!(told.elapsed() < Duration::from_secs(2), "{program:?}");
    }
}

/// A call that is under way when its program is told to end is answered.
#[tokio::test]
async fn what_was_asked_before_the_end_is_answered() {
    let f = Fixture::system().await;
    f.effect("systemctl", "systemctl");
    f.mark("hold-systemctl");
    let (stream, child) = start(&f, ACTIONS);
    let asked = std::thread::spawn(move || {
        let mut root = over(UpdateActions, stream);
        root.call::<Begin>(&Action::CheckSystem, PATIENCE)
    });
    crate::common::wait_for(&f.root().join("started")).await;
    let pid = nix::unistd::Pid::from_raw(i32::try_from(child.id()).unwrap());
    nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGTERM).unwrap();
    let answer = asked.join().unwrap().unwrap_err();
    assert!(
        matches!(
            answer,
            NoAnswer::Refused(socket::Refused::Unknown(socket::Unknown::Unconfirmed))
        ),
        "{answer}"
    );
    ends(child);
}

/// Somebody else is at the ledger for a moment when it is begun: the run waits for it, and the
/// journal says that it was so, of a job as of the other commands.
#[tokio::test]
async fn a_ledger_that_is_opened_again_is_said_by_a_job_and_by_a_command() {
    let f = Fixture::system().await;
    let ledger = f.config.state_directory.join("updates-turso-v1.db");
    let other = turso::Builder::new_local(ledger.to_str().unwrap())
        .with_io(turso::IoBackend::Syscall)
        .experimental_multiprocess_wal(true)
        .build()
        .await
        .unwrap();
    let holding = other.connect().unwrap();
    holding.execute("BEGIN IMMEDIATE", ()).await.unwrap();
    let mut job = Running::start(&f, &["check"]);
    job.says(OPENED_AGAIN).await;
    holding.execute("ROLLBACK", ()).await.unwrap();
    drop((holding, other));
    job.ends().await;
    assert!(ledger.exists());

    // Nobody has begun this one, and who only reads does not begin it.
    for file in std::fs::read_dir(&f.config.state_directory).unwrap() {
        let file = file.unwrap().path();
        let name = file.file_name().unwrap().to_str().unwrap();
        if name.starts_with("updates-turso") {
            std::fs::remove_file(file).unwrap();
        }
    }
    std::fs::write(&ledger, "").unwrap();
    let mut command = Running::build_pending(&f);
    command.says(OPENED_AGAIN).await;
    assert!(!command.child.wait().unwrap().success());
}
