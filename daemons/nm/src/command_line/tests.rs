//! A command beside a daemon that fails in the middle of it. What such a daemon did nobody
//! knows, so the command says that, and does not do the same thing again by itself. The daemon
//! is played by the test over a real socket, and NetworkManager is the made-up one on a private
//! bus, which would show whatever the command did on its own.
use std::io::{ErrorKind, Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use clap::Parser as _;
use nm_api::NmDaemon;
use nm_api::events::{Attempt, ConnectFailed, ConnectProgress, ConnectStep, VpnProgress};
use nm_api::examples;
use nm_api::model::{
    ActivateStatus, ActiveState, ConnectionKind, DeactivateStatus, DisconnectResult,
    DisconnectStatus, NetworkDeactivateResult, ProfileActivationResult, VpnActivationResult,
    VpnConnectStatus,
};
use nm_api::network::{ActivateProfile, ConnectVpn, Deactivate, Hotspot, StartHotspot, Vpn};
use nm_api::operations::Status;
use nm_api::refusals::{Failure, Problem};
use nm_api::replies::{OperationKind, ProfileReply, RequestStatus, Started};
use nm_api::wifi::{ConnectTarget, Connecting, Disconnect, Profile};
use shelllist_daemon_core::api::{Call, Daemon as _, Watch};
use shelllist_daemon_core::socket::{
    Arrived, Body, Ended, Fingerprint, FrameReader, FromCaller, NotDone, OPENING_BYTES, Opening,
    Outgoing, Refused, Unknown,
};

use super::{LOST, Line, running_daemon};
use crate::Config;
use crate::cli::Cli;
use crate::test_support::workflows::{ACTIVE, FakeNm, Outcome, PROFILE, isolated_on_bus};
use crate::text::{NOT_KNOWN, Why as _};

/// Long enough for what comes at once, and each silence is waited out.
const SHORT: Duration = Duration::from_millis(300);
/// Only reached when something is wrong.
const LONG: Duration = Duration::from_secs(30);

/// One command that changes something, and what a daemon says that did it.
struct Case {
    args: &'static [&'static str],
    method: u16,
    done: fn(u64) -> Outgoing,
    /// What is told afterwards, of work that goes on after its answer.
    end: Option<fn(u64) -> Outgoing>,
}

fn answer<C: Call>(number: u64, result: C::Result) -> Outgoing {
    Outgoing::answer(number, C::write_answer(&Ok(result)).unwrap())
}

fn begun<C: Call<Result = Started>>(number: u64) -> Outgoing {
    let request_id = "made-up-1".into();
    answer::<C>(number, Started { request_id })
}

fn told<W: Watch>(number: u64, state: &W::State) -> Outgoing {
    Outgoing::event(number, W::write_state(state).unwrap())
}

fn cases() -> [Case; 7] {
    [
        Case {
            args: &["wifi", "disconnect"],
            method: Disconnect::NUMBER,
            done: |number| {
                let (status, message) = (DisconnectStatus::Disconnected, "done".into());
                answer::<Disconnect>(number, DisconnectResult { status, message })
            },
            end: None,
        },
        Case {
            args: &["wifi", "profile", "delete", PROFILE],
            method: Profile::NUMBER,
            done: |number| {
                let message = "done".into();
                answer::<Profile>(number, ProfileReply::Done { message })
            },
            end: None,
        },
        Case {
            args: &["network", "activate", "--uuid", "example"],
            method: ActivateProfile::NUMBER,
            done: |number| {
                let activated = ProfileActivationResult {
                    status: ActivateStatus::Activated,
                    profile_path: PROFILE.into(),
                    id: "Example".into(),
                    uuid: "example".into(),
                    connection_type: "802-3-ethernet".into(),
                    type_name: ConnectionKind::Ethernet,
                    active_connection: Some(ACTIVE.into()),
                    device: None,
                    state: 2,
                    state_name: ActiveState::Activated,
                    message: "done".into(),
                };
                answer::<ActivateProfile>(number, activated)
            },
            end: None,
        },
        Case {
            args: &["network", "deactivate", "--uuid", "example"],
            method: Deactivate::NUMBER,
            done: |number| {
                let deactivated = NetworkDeactivateResult {
                    status: DeactivateStatus::Deactivated,
                    path: ACTIVE.into(),
                    id: "Example".into(),
                    uuid: "example".into(),
                    connection_type: "802-3-ethernet".into(),
                    message: "done".into(),
                };
                answer::<Deactivate>(number, deactivated)
            },
            end: None,
        },
        Case {
            args: &["wifi", "connect", "Example"],
            method: ConnectTarget::NUMBER,
            done: begun::<ConnectTarget>,
            end: Some(|number| told::<Connecting>(number, &examples::connected())),
        },
        Case {
            args: &["hotspot", "start"],
            method: StartHotspot::NUMBER,
            done: begun::<StartHotspot>,
            end: Some(|number| told::<Hotspot>(number, &examples::hotspot_started())),
        },
        Case {
            args: &["vpn", "connect", "--uuid", "example"],
            method: ConnectVpn::NUMBER,
            done: begun::<ConnectVpn>,
            end: Some(|number| {
                let connected = VpnActivationResult {
                    status: VpnConnectStatus::Connected,
                    message: "done".into(),
                    vpn: examples::vpn().active.remove(0),
                };
                told::<Vpn>(number, &VpnProgress::Connected(Box::new(connected)))
            }),
        },
    ]
}

/// What the daemon says after it has done what it was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reply {
    Silence,
    Closes,
    /// A whole frame with a body that is no answer.
    Nonsense,
    /// Bytes that are no frame.
    NoFrame,
    Lost,
    NotAllowed,
    Busy,
    Done,
}

impl Reply {
    const ALL: [Self; 8] = [
        Self::Silence,
        Self::Closes,
        Self::Nonsense,
        Self::NoFrame,
        Self::Lost,
        Self::NotAllowed,
        Self::Busy,
        Self::Done,
    ];

    /// What the command says then. `None`: it is content.
    fn said(self) -> Option<String> {
        match self {
            Self::Silence | Self::Closes | Self::Nonsense | Self::NoFrame | Self::Lost => {
                Some(NOT_KNOWN.to_owned())
            }
            Self::NotAllowed => Some(Problem::NotAllowed.why()),
            Self::Busy => Some(Refused::<Problem>::NotDone(NotDone::Busy).why()),
            Self::Done => None,
        }
    }
}

/// A daemon that takes one connection at a time and is asked nothing twice.
struct Played {
    listener: UnixListener,
    /// What it says of what it began, when it is asked for that.
    status: Mutex<Option<RequestStatus>>,
}

/// All that the daemon was asked on one connection.
type Asked = Vec<FromCaller>;

impl Played {
    fn new(config: &Config) -> Result<Self> {
        let path = super::socket(config).context("no place for a socket")?;
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        let listener = UnixListener::bind(path)?;
        let status = Mutex::default();
        Ok(Self { listener, status })
    }

    /// Runs the command against a daemon that answers its one call with `reply`, and the
    /// work that follows with `then`.
    fn run(&self, config: &Config, case: &Case, [reply, then]: [Reply; 2]) -> Result<Asked> {
        let (said, asked) = self.hear(config, case, [reply, then])?;
        let expected = if reply == Reply::Done { then } else { reply }.said();
        let at = (case.args, reply, then);
        ensure!(said == expected, "{at:?}: {said:?}");
        Ok(asked)
    }

    /// The same, and gives what the command says.
    fn hear(
        &self,
        config: &Config,
        case: &Case,
        [reply, then]: [Reply; 2],
    ) -> Result<(Option<String>, Asked)> {
        std::thread::scope(|scope| {
            let asked = scope.spawn(|| {
                let (stream, _) = self.listener.accept()?;
                serve(stream, case, [reply, then], &self.status)
            });
            let said = command(config, case.args).err().map(|why| why.to_string());
            let asked = asked.join().expect("the played daemon")?;
            let at = (case.args, reply, then);
            // It has not come again to ask for more.
            self.listener.set_nonblocking(true)?;
            let again = self.listener.accept().err().map(|why| why.kind());
            self.listener.set_nonblocking(false)?;
            ensure!(again == Some(ErrorKind::WouldBlock), "{at:?}: {again:?}");
            Ok((said, asked))
        })
    }
}

/// As a person types it, with less patience.
fn command(config: &Config, args: &[&str]) -> Result<()> {
    let args = ["nm-daemon"].iter().chain(args);
    let command = Cli::try_parse_from(args)?.command;
    let mut line = Line {
        config: config.clone(),
        daemon: running_daemon(config),
        patience: SHORT,
    };
    line.run(command)
}

fn open(stream: &mut UnixStream, opening: &Opening) -> Result<[u8; OPENING_BYTES]> {
    stream.set_read_timeout(Some(LONG))?;
    stream.write_all(&opening.encode())?;
    let mut theirs = [0; OPENING_BYTES];
    stream.read_exact(&mut theirs)?;
    Ok(theirs)
}

fn serve(
    mut stream: UnixStream,
    case: &Case,
    [reply, then]: [Reply; 2],
    status: &Mutex<Option<RequestStatus>>,
) -> Result<Asked> {
    let theirs = open(&mut stream, &NmDaemon::OPENING)?;
    NmDaemon::OPENING.check(&theirs)?;
    let (mut frames, mut asked) = (FrameReader::<FromCaller>::new(), Asked::new());
    let mut bytes = [0; 4096];
    loop {
        // It hears everything until the command has gone.
        let count = match stream.read(&mut bytes) {
            Ok(0) => return Ok(asked),
            Err(error) if error.kind() == ErrorKind::ConnectionReset => return Ok(asked),
            count => count?,
        };
        let mut bytes = &bytes[..count];
        while let Some(arrived) = frames.feed(&mut bytes, |_| Some(u32::MAX))? {
            let Arrived::Frame { header, .. } = arrived else {
                anyhow::bail!("{arrived:?}");
            };
            asked.push(header);
            let FromCaller::Call { number, method, .. } = header else {
                continue;
            };
            if method == Status::NUMBER {
                if let Some(status) = status.lock().unwrap().take() {
                    send(&mut stream, answer::<Status>(number, status))?;
                }
                continue;
            }
            let mut replies = vec![(reply, Some(case.done))];
            if reply == Reply::Done && case.end.is_some() {
                replies.push((then, case.end));
            }
            for (at, (reply, done)) in replies.into_iter().enumerate() {
                let frame = |body| match at {
                    0 => Outgoing::answer(number, body),
                    _ => Outgoing::event(number, body),
                };
                let refused = |why: Refused<Problem>| match at {
                    0 => Outgoing::answer(number, Body::write(&Err::<(), _>(why), 1024).unwrap()),
                    _ => Outgoing::ended(number, Body::write(&Ended::Refused(why), 1024).unwrap()),
                };
                let frame = match reply {
                    Reply::Silence => continue,
                    Reply::Closes => return Ok(asked),
                    Reply::Nonsense => frame(Body::write(&[0xff_u8; 9], 64)?),
                    Reply::NoFrame => {
                        stream.write_all(&[0xff; 15])?;
                        continue;
                    }
                    Reply::Lost => refused(Refused::Unknown(Unknown::Late)),
                    Reply::NotAllowed => refused(Refused::Said(Problem::NotAllowed)),
                    Reply::Busy => refused(Refused::NotDone(NotDone::Busy)),
                    Reply::Done => done.context("nothing follows")?(number),
                };
                send(&mut stream, frame)?;
            }
        }
    }
}

fn send(stream: &mut UnixStream, mut frame: Outgoing) -> Result<()> {
    while !frame.is_done() {
        let part = frame.parts().concat();
        stream.write_all(&part)?;
        frame.advance(part.len());
    }
    Ok(())
}

fn calls(asked: &[FromCaller]) -> Vec<u16> {
    let call = |it: &FromCaller| match *it {
        FromCaller::Call { method, .. } => Some(method),
        _ => None,
    };
    asked.iter().filter_map(call).collect()
}

/// Nothing was done beside the daemon.
fn untouched(fake: &FakeNm) -> Result<()> {
    let state = fake.state.lock().unwrap();
    ensure!(state.activations.is_empty(), "{:?}", state.activations);
    ensure!(state.deactivated.is_empty(), "{:?}", state.deactivated);
    ensure!((state.deleted, state.added, state.updates) == (0, 0, 0));
    Ok(())
}

#[test]
fn what_the_daemon_may_have_done_is_not_done_again() -> Result<()> {
    let name = concat!(
        module_path!(),
        "::what_the_daemon_may_have_done_is_not_done_again"
    );
    isolated_on_bus(name, |bus| {
        // It would take each of these commands, had one come to it.
        let fake = FakeNm::on_bus(bus, [])?;
        fake.state.lock().unwrap().current = Some(Outcome::Connected);
        let config = Config::from_environment();
        let daemon = Played::new(&config)?;
        for case in &cases() {
            for reply in Reply::ALL {
                let asked = daemon.run(&config, case, [reply, Reply::Done])?;
                assert_eq!(calls(&asked), [case.method], "{:?}, {reply:?}", case.args);
                untouched(&fake)?;
            }
        }
        Ok(())
    })
}

/// It said that it has begun, and then it fails. The end is not guessed from anything else, and
/// it is asked for only on the same connection: an operation belongs to the one that began it,
/// and ends with that one.
#[test]
fn work_that_was_begun_and_not_ended_is_not_begun_again() -> Result<()> {
    let name = concat!(
        module_path!(),
        "::work_that_was_begun_and_not_ended_is_not_begun_again"
    );
    isolated_on_bus(name, |bus| {
        let fake = FakeNm::on_bus(bus, [])?;
        let config = Config::from_environment();
        let daemon = Played::new(&config)?;
        for case in cases().iter().filter(|case| case.end.is_some()) {
            for then in [
                Reply::Silence,
                Reply::Closes,
                Reply::Nonsense,
                Reply::NoFrame,
                Reply::Lost,
            ] {
                let asked = daemon.run(&config, case, [Reply::Done, then])?;
                // It keeps the end of a connect, and can be asked for it on this connection.
                let stands = !matches!(then, Reply::Closes | Reply::NoFrame);
                let expected = if stands && case.method == ConnectTarget::NUMBER {
                    vec![case.method, Status::NUMBER]
                } else {
                    vec![case.method]
                };
                assert_eq!(calls(&asked), expected, "{:?}, {then:?}", case.args);
                untouched(&fake)?;
            }
        }
        Ok(())
    })
}

/// The end of a connect was not heard, and the connection to the daemon still stands. Then the
/// daemon is asked for it, once, and what it says counts only if it is an end.
#[test]
fn the_end_of_a_connect_that_was_not_heard_is_asked_for_once() -> Result<()> {
    let name = concat!(
        module_path!(),
        "::the_end_of_a_connect_that_was_not_heard_is_asked_for_once"
    );
    isolated_on_bus(name, |bus| {
        let fake = FakeNm::on_bus(bus, [])?;
        let config = Config::from_environment();
        let daemon = Played::new(&config)?;
        let cases = cases();
        let case = cases.iter().find(|it| it.method == ConnectTarget::NUMBER);
        let case = case.context("the connect")?;
        let finished = |step| {
            let outcome = Box::new(ConnectProgress {
                step,
                ..examples::connected()
            });
            let revision = outcome.revision;
            RequestStatus::Finished { revision, outcome }
        };
        let running = |last| RequestStatus::Running {
            kind: OperationKind::Connect,
            elapsed_ms: 1,
            revision: examples::connected().revision,
            last,
            cancellation_requested: false,
            timed_out: false,
        };
        let not_known = || Some(NOT_KNOWN.to_owned());
        let failed = ConnectStep::Failed(Box::new(ConnectFailed {
            reason: None,
            failure: Failure {
                why: Refused::Said(Problem::WrongPassword),
                reason: None,
            },
            attempt: Attempt::NotTried {
                recovery_prompt: None,
            },
        }));
        let replies = [
            (finished(examples::connected().step), None),
            (finished(failed), Some(Problem::WrongPassword.why())),
            (
                finished(ConnectStep::Cancelled { timed_out: false }),
                Some(Problem::Cancelled.why()),
            ),
            (finished(ConnectStep::Lost), Some(LOST.to_owned())),
            // None of these is an end.
            (finished(ConnectStep::Accepted), not_known()),
            (running(None), not_known()),
            (running(Some(Box::new(examples::connected()))), not_known()),
            (RequestStatus::Unknown, not_known()),
        ];
        for then in [Reply::Silence, Reply::Nonsense, Reply::Lost] {
            for (status, expected) in &replies {
                *daemon.status.lock().unwrap() = Some(status.clone());
                let (said, asked) = daemon.hear(&config, case, [Reply::Done, then])?;
                assert_eq!(said, *expected, "{then:?}, {status:?}");
                assert_eq!(calls(&asked), [case.method, Status::NUMBER]);
                untouched(&fake)?;
            }
        }
        Ok(())
    })
}

/// Nobody was asked, so nothing can have happened, and the command does it here. Once.
#[test]
fn without_a_daemon_the_command_does_it_itself() -> Result<()> {
    let name = concat!(
        module_path!(),
        "::without_a_daemon_the_command_does_it_itself"
    );
    isolated_on_bus(name, |bus| {
        let fake = FakeNm::on_bus(bus, [Outcome::Connected])?;
        let config = Config::from_environment();
        let disconnects = |why: &str| {
            fake.state.lock().unwrap().current = Some(Outcome::Connected);
            command(&config, &["wifi", "disconnect"]).with_context(|| why.to_owned())?;
            let done = std::mem::take(&mut fake.state.lock().unwrap().deactivated);
            ensure!(done == [ACTIVE], "{why}: {done:?}");
            Ok(())
        };
        disconnects("no socket")?;
        drop(Played::new(&config)?);
        disconnects("the socket of one that has gone")?;

        // Another build is asked nothing, not even what both would know.
        let daemon = Played::new(&config)?;
        std::thread::scope(|scope| {
            let heard = scope.spawn(|| -> Result<usize> {
                let (mut stream, _) = daemon.listener.accept()?;
                let other = Opening {
                    fingerprint: Fingerprint::from_bytes([7; 32]),
                    ..NmDaemon::OPENING
                };
                open(&mut stream, &other)?;
                let mut more = Vec::new();
                Ok(stream.read_to_end(&mut more)?)
            });
            disconnects("another build")?;
            ensure!(heard.join().expect("the other build")? == 0);
            Ok(())
        })?;
        drop(daemon);

        // One that goes on for a while, too.
        fake.state.lock().unwrap().current = None;
        command(&config, &["wifi", "connect", "Example"])?;
        assert_eq!(fake.state.lock().unwrap().activations.len(), 1);
        Ok(())
    })
}
