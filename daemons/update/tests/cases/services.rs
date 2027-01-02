//! The three programs of root that answer a connection, each as a process of its own and with
//! the connection as its standard input, as systemd hands it over. They run with the made-up
//! configuration of a fixture, and root's own sockets are never touched.
use crate::common::Fixture;
use shelllist_daemon_core::{BlockingCaller, api::Daemon, blocking_caller::NoAnswer, socket};
use std::{
    io::{Read, Write},
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Child, Stdio},
    time::{Duration, Instant},
};
use update_api::{
    UpdateActions, UpdateObservations, UpdatePolicy,
    actions::Begin,
    building::BuildSettings,
    observations::Builds,
    params::Action,
    policy::SetBuilds,
    refusals::{NotSaved, NotStarted},
};

const PATIENCE: Duration = Duration::from_secs(20);
const ACTIONS: &[&str] = &["admin", "action-service"];
const POLICY: &[&str] = &["admin", "policy-service"];
const OBSERVATIONS: &[&str] = &["observation-reader"];

/// As the unit does it: the connection is the first descriptor and the second.
fn start(f: &Fixture, program: &[&str]) -> (UnixStream, Child) {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let [first, more @ ..] = program else {
        unreachable!()
    };
    let mut command = f.worker(first);
    command.args(more);
    command.stdin(Stdio::from(OwnedFd::from(theirs.try_clone().unwrap())));
    command.stdout(Stdio::from(OwnedFd::from(theirs)));
    (ours, command.spawn().unwrap())
}

fn over<D: Daemon>(daemon: D, stream: UnixStream) -> BlockingCaller<D> {
    BlockingCaller::over(daemon, stream, PATIENCE).unwrap()
}

/// It ends by itself, and well.
fn ends(mut child: Child) {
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
    let saved = root.call::<SetBuilds>(&CHOSEN, PATIENCE).unwrap();
    assert_eq!(saved, CHOSEN);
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
    let refused = root.call::<SetBuilds>(&CHOSEN, PATIENCE).unwrap_err();
    assert!(
        matches!(
            refused,
            NoAnswer::Refused(socket::Refused::Said(NotSaved::NotYours))
        ),
        "{refused}"
    );
    drop(root);
    ends(child);

    let (stream, child) = start(&f, OBSERVATIONS);
    let mut root = over(UpdateObservations, stream);
    assert_eq!(root.call::<Builds>(&(), PATIENCE).unwrap(), None);
    drop(root);
    ends(child);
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
