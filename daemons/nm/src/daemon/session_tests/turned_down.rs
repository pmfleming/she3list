//! A NetworkManager that is there and says no, and one that the bus says is not there. To a
//! person these are two things: one to do otherwise, and one to wait for.
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result, ensure};
use futures::StreamExt as _;
use nm_api::{
    NmDaemon,
    events::{BandStep, ConnectStep, HotspotProgress, ScanProgress, StatisticsStep, VpnProgress},
    model::WifiBand,
    network::{
        ActivateProfile, ConnectVpn, Connectivity, Deactivate, DisconnectVpn, HotspotStatus,
        Inventory, SetAirplaneMode, SetWwanEnabled, StartHotspot, StopHotspot, VpnList,
        WatchStatistics,
    },
    params::{
        ActivateProfileParams, BandSetParams, BandStatusParams, ConnectTargetParams,
        DeactivateParams, HotspotStartParams, NetworksParams, ProfileOperationParams as Operation,
        QrConnectParams, ScanParams, SetEnabledParams, StatisticsWatchParams, VpnConnectParams,
        VpnSelectParams,
    },
    refusals::{Failure, Problem},
    wifi::{
        BandStatus, ConnectQr, ConnectTarget, Disconnect, Networks, Profile, Saved, Scan, SetBand,
        SetEnabled,
    },
};
use shelllist_daemon_core::{
    api::{Call, CallThen, CallTo, Watch},
    socket::{Refused, Secret},
};
use zbus::{Connection, MessageStream, OwnedVariant, message::Type};

use super::{
    NETWORK_KEY, Peer, Session, session, to_open_network, with,
    work::{begin, outcome},
};
use crate::{
    nm::NM_DEST,
    test_support::workflows::{ACTIVE, PROFILE},
};

/// How everything is answered.
#[derive(Clone, Copy)]
enum Answer {
    /// The name of an error, and what it says.
    No(&'static str, &'static str),
    /// What NetworkManager says while it stops. The real one still says what its properties are.
    Stops,
    /// It is done, with something that nobody asked for.
    Unreadable,
    /// The same as the first, and NetworkManager is gone by then when it was asked for its
    /// devices. The daemon also asks for other things, whenever it likes.
    Leaves(&'static str),
}

/// Has the name of NetworkManager and answers everything in one way.
async fn turning_down(answer: Arc<Mutex<Answer>>) -> Result<Connection> {
    let bus = Connection::system().await?;
    let mut messages = MessageStream::from(&bus);
    bus.request_name(NM_DEST).await?;
    let answers = bus.clone();
    tokio::spawn(async move {
        while let Some(Ok(message)) = messages.next().await {
            let header = message.header();
            if header.message_type() == Type::MethodCall {
                let answer = *answer.lock().unwrap();
                let _ = match answer {
                    Answer::No(name, text) => answers.reply_error(&header, name, &text).await,
                    Answer::Stops => match message
                        .body()
                        .deserialize::<(String, String, OwnedVariant)>()
                    {
                        // Nobody is asked any more whether this caller may.
                        Ok((_, property, _)) => {
                            let name = "org.freedesktop.DBus.Error.AuthFailed";
                            let why = format!("Cannot authenticate setting property {property}");
                            answers.reply_error(&header, name, &why).await
                        }
                        Err(_) => {
                            let name = "org.freedesktop.DBus.Error.Failed";
                            let why = "NetworkManager is exiting";
                            answers.reply_error(&header, name, &why).await
                        }
                    },
                    Answer::Unreadable => answers.reply(&header, &(7_u8, 7_u8)).await,
                    Answer::Leaves(name) => {
                        if header.member().is_some_and(|member| member == "GetDevices") {
                            let _ = answers.release_name(NM_DEST).await;
                        }
                        answers.reply_error(&header, name, &"made up").await
                    }
                };
            }
        }
    });
    Ok(bus)
}

/// `None`: it says that it did it.
type Told = Vec<(&'static str, Option<Refused<Problem>>)>;

/// Whatever it is asked for it cannot do, at once or a moment later.
struct Asking<'a> {
    peer: &'a mut Peer,
    told: Told,
}

impl Asking<'_> {
    async fn ask<C>(&mut self, params: C::Params) -> Result<()>
    where
        C: CallTo<NmDaemon> + Call<Refused = Problem>,
    {
        let answer = self.peer.call::<C>(&params).await?;
        self.told.push((C::NAME, answer.err()));
        Ok(())
    }

    /// The same for what goes on after its answer. `over` has why it failed, if it has.
    async fn begin<C>(
        &mut self,
        params: C::Params,
        over: fn(<C::Then as Watch>::State) -> Option<Failure>,
    ) -> Result<()>
    where
        C: CallTo<NmDaemon> + CallThen + Call<Refused = Problem>,
        <C::Then as Watch>::Refused: std::fmt::Debug,
    {
        let mut asked = self.peer.ask::<C>(&params).await?;
        if let Err(why) = asked.answer().await? {
            self.told.push((C::NAME, Some(why)));
            return Ok(());
        }
        let mut steps = asked.then();
        let why = loop {
            let state = steps.state().await.context(C::NAME)?;
            if let Some(failure) = over(state) {
                break failure.why;
            }
        };
        self.told.push((C::NAME, Some(why)));
        Ok(())
    }
}

/// At least one of every kind of operation.
async fn ask_everything(peer: &mut Peer) -> Result<Told> {
    let told = Told::new();
    let mut asking = Asking { peer, told };
    let on = || SetEnabledParams { enabled: true };
    let (path, uuid) = (|| PROFILE.parse(), None);
    asking.ask::<Connectivity>(()).await?;
    asking.ask::<Inventory>(()).await?;
    asking.ask::<Networks>(NetworksParams::default()).await?;
    asking.ask::<Saved>(()).await?;
    asking.ask::<SetEnabled>(on()).await?;
    asking.ask::<SetAirplaneMode>(on()).await?;
    asking.ask::<Disconnect>(()).await?;
    asking.ask::<HotspotStatus>(()).await?;
    asking.ask::<StopHotspot>(()).await?;
    asking.ask::<VpnList>(()).await?;
    let any = VpnSelectParams::default();
    asking.ask::<DisconnectVpn>(any).await?;
    asking
        .ask::<Profile>(Operation::Delete { path: path()? })
        .await?;
    asking
        .ask::<BandStatus>(BandStatusParams { path: path()? })
        .await?;
    let params = ActivateProfileParams {
        path: Some(PROFILE.into()),
        ..ActivateProfileParams::default()
    };
    asking.ask::<ActivateProfile>(params).await?;
    let path_of = Some(ACTIVE.into());
    asking
        .ask::<Deactivate>(DeactivateParams {
            path: path_of,
            uuid,
        })
        .await?;

    let (band, path) = (WifiBand::Ghz5, path()?);
    asking
        .begin::<SetBand>(BandSetParams { path, band }, |now| match now.step {
            BandStep::Failed(why) => Some(why),
            _ => None,
        })
        .await?;
    let strict = ScanParams {
        strict: true,
        ..ScanParams::default()
    };
    asking
        .begin::<Scan>(strict, |now| match now {
            ScanProgress::Failed(why) => Some(why),
            _ => None,
        })
        .await?;
    asking
        .begin::<ConnectTarget>(to_open_network(), |now| match now.step {
            ConnectStep::Failed(failed) => Some(failed.failure),
            _ => None,
        })
        .await?;
    let code = QrConnectParams {
        payload: Secret::new("WIFI:T:nopass;S:Other;;".to_owned()),
        remember: None,
        ifname: None,
    };
    asking
        .begin::<ConnectQr>(code, |now| match now.step {
            ConnectStep::Failed(failed) => Some(failed.failure),
            _ => None,
        })
        .await?;
    asking
        .begin::<StartHotspot>(HotspotStartParams::default(), |now| match now {
            HotspotProgress::Failed(why) => Some(why),
            _ => None,
        })
        .await?;
    let vpn = VpnConnectParams {
        uuid: Some("test-vpn".into()),
        ..VpnConnectParams::default()
    };
    asking
        .begin::<ConnectVpn>(vpn, |now| match now {
            VpnProgress::Failed(why) => Some(why),
            _ => None,
        })
        .await?;
    asking
        .begin::<WatchStatistics>(StatisticsWatchParams::default(), |now| match now.step {
            StatisticsStep::Failed(why) => Some(why),
            _ => None,
        })
        .await?;
    Ok(asking.told)
}

/// The lines of the log of this level that have this in them.
fn logged(session: &Session<'_>, level: &str, what: &str) -> usize {
    let log = session.log.0.lock().unwrap().clone();
    let log = String::from_utf8_lossy(&log);
    // Without the colours, which stand between a name and its value.
    let mut parts = log.split("\x1b[");
    let first = parts.next().unwrap_or_default().to_owned();
    let log = parts.fold(first, |log, part| {
        log + part.split_once('m').map_or("", |(_, text)| text)
    });
    let lines = log.lines();
    lines
        .filter(|line| line.contains(level) && line.contains(what))
        .count()
}

/// It says so in an answer, and with a name that it has for anything else as well.
#[test]
fn a_networkmanager_that_is_stopping_is_not_there() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_networkmanager_that_is_stopping_is_not_there"
        ),
        with([]),
        async |session| {
            let mut peer = session.peer().await?;
            let fake = session.fake.peer.server.inner();
            fake.release_name(NM_DEST).await?;
            let _bus = turning_down(Arc::new(Mutex::new(Answer::Stops))).await?;
            let mut told = ask_everything(&mut peer).await?;
            told.retain(|(_, why)| *why != Some(Refused::Said(Problem::NoNetworkManager)));
            ensure!(told.is_empty(), "{told:#?}");
            Ok(())
        },
    )
}

/// While it stops, its first no is to a change of a property, and it says nothing of stopping.
/// Only what it says to a method tells that from a NetworkManager that stays.
#[test]
fn a_switch_is_not_there_when_networkmanager_stops() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_switch_is_not_there_when_networkmanager_stops"
        ),
        with([]),
        async |session| {
            let mut peer = session.peer().await?;
            session.state().no_sets = true;
            for stopping in [true, false] {
                session.state().stopping = stopping;
                let mut asking = Asking {
                    peer: &mut peer,
                    told: Told::new(),
                };
                let off = || SetEnabledParams { enabled: false };
                asking.ask::<SetEnabled>(off()).await?;
                let on = || SetEnabledParams { enabled: true };
                asking.ask::<SetWwanEnabled>(on()).await?;
                asking.ask::<SetAirplaneMode>(on()).await?;
                let mut told = asking.told;
                told.retain(|(_, why)| match why {
                    Some(Refused::Said(Problem::NoNetworkManager)) => !stopping,
                    Some(Refused::Failed { .. }) => stopping,
                    _ => true,
                });
                ensure!(told.is_empty(), "stopping: {stopping}: {told:#?}");
            }
            Ok(())
        },
    )
}

/// What it says with the same name of anything else is no sign that it stops.
#[test]
fn only_these_words_say_that_networkmanager_is_stopping() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::only_these_words_say_that_networkmanager_is_stopping"
        ),
        with([]),
        async |session| {
            let mut peer = session.peer().await?;
            let fake = session.fake.peer.server.inner();
            fake.release_name(NM_DEST).await?;
            let says = |text| Answer::No("org.freedesktop.DBus.Error.Failed", text);
            let answer = Arc::new(Mutex::new(says("")));
            let _bus = turning_down(Arc::clone(&answer)).await?;
            for text in [
                "NetworkManager is exiting now",
                "NetworkManager is waiting",
                "networkmanager is exiting",
            ] {
                *answer.lock().unwrap() = says(text);
                let mut told = ask_everything(&mut peer).await?;
                told.retain(|(_, why)| !matches!(why, Some(Refused::Failed { .. })));
                ensure!(told.is_empty(), "{text}: {told:#?}");
            }
            Ok(())
        },
    )
}

/// NetworkManager is there, and to wait for it would not help.
#[test]
fn an_answer_that_cannot_be_read_is_a_failure() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::an_answer_that_cannot_be_read_is_a_failure"
        ),
        with([]),
        async |session| {
            let mut peer = session.peer().await?;
            let fake = session.fake.peer.server.inner();
            fake.release_name(NM_DEST).await?;
            let _bus = turning_down(Arc::new(Mutex::new(Answer::Unreadable))).await?;
            let mut told = ask_everything(&mut peer).await?;
            told.retain(|(_, why)| !matches!(why, Some(Refused::Failed { .. })));
            ensure!(told.is_empty(), "{told:#?}");
            Ok(())
        },
    )
}

/// What a connect found does not count when it was lost by then, so it has no ticket: nobody
/// would be told of it.
#[test]
fn a_connect_that_is_lost_leaves_no_ticket() -> Result<()> {
    session(
        concat!(module_path!(), "::a_connect_that_is_lost_leaves_no_ticket"),
        with([]),
        async |session| {
            let mut peer = session.peer().await?;
            let fake = session.fake.peer.server.inner();
            fake.release_name(NM_DEST).await?;
            let name = "org.freedesktop.DBus.Error.InvalidArgs";
            let answer = Arc::new(Mutex::new(Answer::No(name, "made up")));
            let _bus = turning_down(Arc::clone(&answer)).await?;
            // It fails before it comes to an access point.
            let to_listed = ConnectTargetParams {
                key: Some(NETWORK_KEY.into()),
                ..ConnectTargetParams::default()
            };
            let (_, mut steps) = begin(&mut peer, &to_listed).await?;
            let last = outcome(&mut steps).await?.step;
            ensure!(matches!(last, ConnectStep::Failed(_)), "{last:?}");
            let with_ticket = || logged(session, "ERROR", "operation=connect ");
            assert_eq!(with_ticket(), 1);
            *answer.lock().unwrap() = Answer::Leaves(name);
            let (_, mut steps) = begin(&mut peer, &to_listed).await?;
            assert_eq!(outcome(&mut steps).await?.step, ConnectStep::Lost);
            assert_eq!(with_ticket(), 1);
            Ok(())
        },
    )
}

#[test]
fn no_is_another_answer_than_not_there() -> Result<()> {
    session(
        concat!(module_path!(), "::no_is_another_answer_than_not_there"),
        with([]),
        async |session| {
            let mut peer = session.peer().await?;
            let no = |name| Answer::No(name, "made up");
            let answer = Arc::new(Mutex::new(no("org.freedesktop.DBus.Error.ServiceUnknown")));
            let fake = session.fake.peer.server.inner();
            fake.release_name(NM_DEST).await?;
            let _bus = turning_down(Arc::clone(&answer)).await?;
            let mut wrong = Vec::new();
            // It is not there, was there a moment ago, or cannot be started.
            for not_there in [
                "org.freedesktop.DBus.Error.ServiceUnknown",
                "org.freedesktop.DBus.Error.NameHasNoOwner",
                "org.freedesktop.DBus.Error.NoReply",
                "org.freedesktop.DBus.Error.Disconnected",
                "org.freedesktop.DBus.Error.TimedOut",
                "org.freedesktop.systemd1.NoSuchUnit",
            ] {
                *answer.lock().unwrap() = no(not_there);
                for (method, why) in ask_everything(&mut peer).await? {
                    if why != Some(Refused::Said(Problem::NoNetworkManager)) {
                        wrong.push(format!("{not_there}: {method}: {why:?}"));
                    }
                }
            }
            // It is there. What it named is not, or the daemon asked for what it does not do.
            for (name, not_found) in [
                ("org.freedesktop.DBus.Error.InvalidArgs", false),
                ("org.freedesktop.DBus.Error.NotSupported", false),
                ("org.freedesktop.DBus.Error.Failed", false),
                (
                    "org.freedesktop.NetworkManager.Settings.InvalidConnection",
                    false,
                ),
                ("org.freedesktop.DBus.Error.UnknownObject", true),
                ("org.freedesktop.DBus.Error.UnknownMethod", true),
                ("org.freedesktop.DBus.Error.UnknownInterface", true),
            ] {
                *answer.lock().unwrap() = no(name);
                for (method, why) in ask_everything(&mut peer).await? {
                    let fits = match &why {
                        Some(Refused::Failed { .. }) => !not_found,
                        Some(Refused::Said(Problem::NotFound)) => not_found,
                        _ => false,
                    };
                    if !fits {
                        wrong.push(format!("{name}: {method}: {why:?}"));
                    }
                }
            }
            ensure!(wrong.is_empty(), "{wrong:#?}");
            // A ticket leads to the name.
            ensure!(logged(session, "ERROR", "Error.InvalidArgs") > 0);
            // A method or an interface that NetworkManager does not have sounds like an object
            // that has gone. The third name is only ever an object.
            for (name, warns) in [
                ("UnknownMethod", true),
                ("UnknownInterface", true),
                ("UnknownObject", false),
            ] {
                let details =
                    format!(r#"("dbus_error_name", "org.freedesktop.DBus.Error.{name}")"#);
                let lines = ["WARN", "DEBUG"].map(|level| logged(session, level, &details) > 0);
                assert_eq!(lines, [warns, !warns], "{name}");
            }
            Ok(())
        },
    )
}
