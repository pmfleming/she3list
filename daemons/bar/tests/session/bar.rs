//! `bar-daemon` as a process of its own: every method and every stream over its socket, the
//! refusals, and what becomes of a change when somebody goes away. The players, the backlight and
//! the keyboard are made up, and nobody answers for the sound: what it does is in the tests of
//! the crates inside.
#[path = "bar/desktop.rs"]
mod desktop;

use std::{path::Path, time::Duration};

use anyhow::{Context as _, Result};
use bar_api::{
    published::Published,
    status::{
        self, BarDaemon, HardwareChanged, Snapshot, Step,
        audio::{self, AudioChanged, MuteRequest, NotAdjusted},
        brightness::{self, BrightnessChanged, NotSet, PercentRequest},
        media::{
            self, Action, Choice, Choose, MOST_ART, MOST_PLAYERS, MediaChanged, MediaControlMode,
            MediaState, ModeRequest, NotChosen, NotOperated, Operate, Operated, Operation,
            PlaybackStatus, SetMode,
        },
        search::{self, Catalog, Item, Keep, MOST_BYTES, MOST_ITEMS, Name, NotRanked, Query, Rank},
        theme::{self, Colour, ThemeChanged, ThemeRequest},
    },
};
use shelllist_daemon_core::{
    api::Call as _,
    field_name,
    socket::{Answer, Body, Ended, Never, NotDone, Refused, Rule, Unknown},
};
use tokio::{process::Child, time::timeout};

use crate::support::{self, Session, falls_behind, no, peer::PATIENCE, terminate, within};
use desktop::{Desktop, FIRST, SECOND};

type Peer = support::peer::Peer<BarDaemon>;

const LOUDER: Step = Step { percent: 5 };
const AROUND: MuteRequest = MuteRequest { muted: None };
const TEAL: ThemeRequest = ThemeRequest {
    seed: Colour::new(0x008577),
    dark: true,
};

fn start(session: &Session) -> Result<Child> {
    session.start(Path::new(env!("CARGO_BIN_EXE_bar-daemon")))
}

/// Both players and the backlight are known, and it is known that nobody plays them: the daemon
/// looks for all that after its socket is there.
async fn ready(session: &Session) -> Result<Peer> {
    let mut peer = session.peer(BarDaemon).await?;
    let mut states = peer.watch::<MediaChanged>(&()).await?;
    states.until(|it| it.players.len() == 2).await?;
    peer.stop(states).await?;
    let mut states = peer.watch::<BrightnessChanged>(&()).await?;
    states.until(|it| it.available).await?;
    peer.stop(states).await?;
    let mut states = peer.watch::<AudioChanged>(&()).await?;
    states.until(|it| it.error.is_some()).await?;
    peer.stop(states).await?;
    Ok(peer)
}

fn operation(player: &str, action: Action) -> Operation {
    Operation {
        player_id: Some(player.into()),
        action,
    }
}

fn catalog(items: Vec<Item>) -> Catalog {
    Catalog {
        owner: "launcher".into(),
        revision: 1,
        items,
    }
}

fn query(text: &str) -> Query {
    Query {
        owner: "launcher".into(),
        revision: 1,
        text: text.into(),
    }
}

fn names<M: Copy>(all: &[M], name: impl Fn(M) -> &'static str) -> Vec<&'static str> {
    all.iter().map(|method| name(*method)).collect()
}

#[tokio::test]
async fn every_declared_method_and_stream_reaches_its_typed_handler() -> Result<()> {
    let session = Session::new().await?;
    let desktop = Desktop::serve(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let mut served = Vec::new();
    macro_rules! ask {
        ($method:ty, $params:expr) => {{
            served.push(<$method>::NAME);
            peer.call::<$method>(&$params).await?
        }};
    }
    let all = ask!(Snapshot, ()).map_err(no)?;
    assert_eq!(all.media.active_player.as_deref(), Some(FIRST));
    assert_eq!(all.brightness.percent, 50);
    assert!(!all.audio.available && !all.osd_hardware.available);

    let back = Operation {
        player_id: None,
        action: Action::Seek { seconds: -10 },
    };
    let player_id = FIRST.to_owned();
    let did = ask!(Operate, back);
    assert_eq!(did.map_err(no)?, Operated { player_id });
    assert_eq!(desktop.done(), ["seek -10000000"]);
    let chosen = ask!(Choose, Choice::Next).map_err(no)?;
    assert_eq!(chosen.active_player.as_deref(), Some(SECOND));
    let seek = ModeRequest {
        player_id: SECOND.into(),
        mode: MediaControlMode::Seek,
    };
    let state = ask!(SetMode, seek).map_err(no)?;
    assert_eq!(state.players[1].control_mode, MediaControlMode::Seek);
    assert_eq!(state.pinned_player.as_deref(), Some(SECOND));

    let nobody = Refused::Said(NotAdjusted::Unavailable);
    assert_eq!(ask!(audio::Adjust, LOUDER), Err(nobody.clone()));
    assert_eq!(ask!(audio::SetMuted, AROUND), Err(nobody.clone()));
    assert_eq!(ask!(audio::SetInputMuted, AROUND), Err(nobody));

    let brighter = ask!(brightness::Adjust, LOUDER).map_err(no)?;
    assert_eq!((brighter.percent, brighter.brightness), (55, 550));
    let half = PercentRequest { percent: 30 };
    let state = ask!(brightness::Set, half).map_err(no)?;
    assert_eq!(state.percent, 30);
    assert_eq!(desktop.brightness()?, "300");

    let seen = ask!(theme::Resolve, TEAL).map_err(no)?;
    assert_eq!(ask!(theme::Configure, TEAL).map_err(no)?, seen);

    let item = |key: &str, title: &str| Item {
        key: key.into(),
        title: title.into(),
        ..Item::default()
    };
    let list = catalog(vec![item("a", "Café"), item("b", "Beta")]);
    ask!(Keep, list).map_err(no)?;
    let found = ask!(Rank, query("cafe")).map_err(no)?;
    assert_eq!(found.keys, ["a"]);
    let name = Name {
        owner: "launcher".into(),
    };
    ask!(search::Release, name).map_err(no)?;
    let none = Err(Refused::Said(NotRanked::NoCatalog));
    assert_eq!(peer.call::<Rank>(&query("cafe")).await?, none);

    let mut declared = [
        names(status::Method::ALL, status::Method::name),
        names(media::Method::ALL, media::Method::name),
        names(audio::Method::ALL, audio::Method::name),
        names(brightness::Method::ALL, brightness::Method::name),
        names(theme::Method::ALL, theme::Method::name),
        names(search::Method::ALL, search::Method::name),
    ]
    .concat();
    declared.sort_unstable();
    served.sort_unstable();
    assert_eq!(served, declared);

    peer.watch::<MediaChanged>(&()).await?.state().await?;
    peer.watch::<AudioChanged>(&()).await?.state().await?;
    let mut states = peer.watch::<BrightnessChanged>(&()).await?;
    assert_eq!(states.state().await?.percent, 30);
    let mut states = peer.watch::<ThemeChanged>(&()).await?;
    assert_eq!(states.state().await?.state, seen);
    // It is only looked for while somebody watches.
    let mut states = peer.watch::<HardwareChanged>(&()).await?;
    let keys = states.until(|it| it.available).await?;
    assert!(!keys.caps_lock);
    let streams = status::Stream::ALL.len()
        + media::Stream::ALL.len()
        + audio::Stream::ALL.len()
        + brightness::Stream::ALL.len()
        + theme::Stream::ALL.len()
        + search::Stream::ALL.len();
    assert_eq!(streams, 5);
    drop(peer);
    terminate(&mut daemon).await
}

/// Every watch begins with the whole state, and what changes follows, with the next number.
#[tokio::test]
async fn a_watch_begins_with_the_state_and_hears_what_changes() -> Result<()> {
    let session = Session::new().await?;
    let mut desktop = Desktop::serve(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let mut panel = session.peer(BarDaemon).await?;
    let mut media = panel.watch::<MediaChanged>(&()).await?;
    let first = media.state().await?;
    assert_eq!(first.players[0].playback_status, PlaybackStatus::Playing);
    let pause = operation(FIRST, Action::PlayPause);
    peer.call::<Operate>(&pause).await?.map_err(no)?;
    let told = media
        .until(|it| it.players[0].playback_status == PlaybackStatus::Paused)
        .await?;
    assert_eq!(told.publication.epoch, first.publication.epoch);
    assert!(told.publication.revision > first.publication.revision);
    desktop.close_player();
    media.until(|it| it.players.len() == 1).await?;

    let mut keys = panel.watch::<HardwareChanged>(&()).await?;
    keys.until(|it| it.available && !it.caps_lock).await?;
    desktop.caps_lock(true)?;
    keys.until(|it| it.caps_lock).await?;

    let mut light = panel.watch::<BrightnessChanged>(&()).await?;
    light.state().await?;
    let state = peer.call::<brightness::Adjust>(&LOUDER).await?;
    assert_eq!(light.state().await?.state, state.map_err(no)?);
    terminate(&mut daemon).await?;
    assert_eq!(media.end().await?, Ended::Closing);
    assert_eq!(light.end().await?, Ended::Closing);
    Ok(())
}

/// Each says what is wrong, and none of them has done anything.
#[tokio::test]
async fn a_refusal_says_why_and_nothing_was_done() -> Result<()> {
    let session = Session::new().await?;
    let mut desktop = Desktop::serve(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let mut operate = async |player: &str, action| {
        let answer = peer.call::<Operate>(&operation(player, action)).await?;
        answer.err().context("it was not refused")
    };
    let (field, rule) = (field_name!("player_id"), Rule::Form);
    let wrong = operate("com.example.Player", Action::Play).await?;
    assert_eq!(wrong, Refused::Invalid { field, rule });
    let said = Refused::Said;
    let gone = operate("org.mpris.MediaPlayer2.gone", Action::Play).await?;
    assert_eq!(gone, said(NotOperated::NoPlayer));
    let hidden = operate(SECOND, Action::Raise).await?;
    assert_eq!(hidden, said(NotOperated::NotAble));
    let missing = operate(FIRST, Action::Pause).await?;
    assert_eq!(missing, said(NotOperated::NotAble), "it has no such method");
    let last = operate(FIRST, Action::Next).await?;
    assert_eq!(last, said(NotOperated::Rejected));
    assert!(desktop.done().is_empty());
    let slow = operate(FIRST, Action::Previous).await?;
    assert_eq!(slow, Refused::Unknown(Unknown::Unconfirmed));
    assert_eq!(desktop.done(), ["previous"], "once");

    desktop.close_player();
    let mut states = peer.watch::<MediaChanged>(&()).await?;
    states.until(|it| it.players.len() == 1).await?;
    let answer = peer.call::<Choose>(&Choice::Next).await?;
    assert_eq!(answer.err(), Some(Refused::Said(NotChosen::NoOther)));
    let answer = peer.call::<Choose>(&Choice::Player(SECOND.into())).await?;
    assert_eq!(answer.err(), Some(Refused::Said(NotChosen::NoPlayer)));

    let nothing = PercentRequest { percent: 0 };
    let answer = peer.call::<brightness::Set>(&nothing).await?;
    let (least, most) = (1, 100);
    let (field, rule) = (field_name!("percent"), Rule::Range { least, most });
    assert_eq!(answer.err(), Some(Refused::Invalid { field, rule }));
    assert_eq!(desktop.brightness()?, "500");
    desktop.no_backlight()?;
    let answer = peer.call::<brightness::Adjust>(&LOUDER).await?;
    assert_eq!(answer.err(), Some(Refused::Said(NotSet::NoBacklight)));
    terminate(&mut daemon).await
}

/// What was begun is done, whether its caller waits for it or not, and the daemon that goes away
/// waits for it too.
#[tokio::test]
async fn a_change_goes_on_when_its_caller_or_the_daemon_goes_away() -> Result<()> {
    let session = Session::new().await?;
    let desktop = Desktop::serve(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let stop = operation(FIRST, Action::Stop);
    let mut caller = session.peer(BarDaemon).await?;
    caller.ask::<Operate>(&stop).await?;
    desktop.does(&["stopping"]).await?;
    drop(caller);
    desktop.does(&["stop"]).await?;

    let mut states = peer.watch::<MediaChanged>(&()).await?;
    states.state().await?;
    let mut asked = peer.ask::<Operate>(&stop).await?;
    desktop.does(&["stopping"]).await?;
    terminate(&mut daemon).await?;
    assert_eq!(states.end().await?, Ended::Closing);
    let player_id = FIRST.to_owned();
    assert_eq!(asked.answer().await?, Ok(Operated { player_id }));
    assert_eq!(desktop.done(), ["stop"]);
    assert!(!session.socket::<BarDaemon>().exists());
    Ok(())
}

/// A second daemon of the same session ends, and the first one notices nothing.
#[tokio::test]
async fn a_second_daemon_ends_before_it_touches_anything() -> Result<()> {
    let session = Session::new().await?;
    let mut daemon = start(&session)?;
    let mut peer = session.peer(BarDaemon).await?;
    let mut second = start(&session)?;
    let status = timeout(PATIENCE, second.wait()).await??;
    assert!(!status.success());
    peer.call::<Snapshot>(&()).await?.map_err(no)?;
    terminate(&mut daemon).await
}

/// The largest list that a caller may give goes through, and every one of its entries comes back.
#[tokio::test]
async fn the_largest_list_is_kept_and_ranked() -> Result<()> {
    let session = Session::new().await?;
    let mut daemon = start(&session)?;
    let mut peer = session.peer(BarDaemon).await?;
    let most = MOST_ITEMS as usize;
    let text = MOST_BYTES / most - size_of::<Item>() - 8;
    let items = (0..most).map(|number| Item {
        key: format!("{number:08}"),
        title: "é".repeat(text / 2),
        ..Item::default()
    });
    let list = catalog(items.collect());
    assert!(Keep::write_params(&list)?.length() > 1024 * 1024);
    peer.call::<Keep>(&list).await?.map_err(no)?;
    let mut keys = peer.call::<Rank>(&query("")).await?.map_err(no)?.keys;
    keys.sort_unstable();
    assert!(keys.iter().eq(list.items.iter().map(|item| &item.key)));
    terminate(&mut daemon).await
}

/// Two callers use the same name for a list. Each finds only what is in its own.
#[tokio::test]
async fn a_list_belongs_to_the_caller_that_gave_it() -> Result<()> {
    let session = Session::new().await?;
    let mut daemon = start(&session)?;
    let mut one = session.peer(BarDaemon).await?;
    let mut other = session.peer(BarDaemon).await?;
    let list = |key: &str| {
        catalog(vec![Item {
            key: key.into(),
            title: "Café".into(),
            ..Item::default()
        }])
    };
    one.call::<Keep>(&list("one")).await?.map_err(no)?;
    let none = Err(Refused::Said(NotRanked::NoCatalog));
    assert_eq!(other.call::<Rank>(&query("cafe")).await?, none);
    other.call::<Keep>(&list("other")).await?.map_err(no)?;
    let found = one.call::<Rank>(&query("cafe")).await?.map_err(no)?;
    assert_eq!(found.keys, ["one"]);
    drop(one);
    let found = other.call::<Rank>(&query("cafe")).await?.map_err(no)?;
    assert_eq!(found.keys, ["other"]);
    drop(other);
    terminate(&mut daemon).await
}

/// The colours change while somebody looks for the best ones, and something plays.
#[tokio::test]
async fn whoever_falls_behind_hears_what_it_missed_and_then_the_whole_state() -> Result<()> {
    let session = Session::new().await?;
    let mut desktop = Desktop::serve(&session).await?;
    let picture = "x".repeat(32 * 1024);
    desktop.open_players(&session, 2, &picture).await?;
    let mut daemon = start(&session)?;
    let mut peer = session.peer(BarDaemon).await?;
    let mut states = peer.watch::<MediaChanged>(&()).await?;
    states.until(|it| it.players.len() == 4).await?;
    falls_behind::<_, Snapshot, ThemeChanged, _>(&session, BarDaemon, async |number| {
        let seed = Colour::new(number as u32 * 20_011 % 0x00ff_ffff);
        let theme = ThemeRequest { seed, ..TEAL };
        peer.call::<theme::Configure>(&theme).await?.map_err(no)?;
        Ok(())
    })
    .await?;
    drop(peer);
    terminate(&mut daemon).await
}

/// More players than it tells of, each with the largest picture.
#[tokio::test]
async fn the_largest_answer_arrives() -> Result<()> {
    let session = Session::new().await?;
    let mut desktop = Desktop::serve(&session).await?;
    let picture = "x".repeat(MOST_ART as usize);
    let most = MOST_PLAYERS as usize;
    desktop.open_players(&session, most + 1, &picture).await?;
    let mut daemon = start(&session)?;
    let mut peer = session.peer(BarDaemon).await?;
    let mut states = peer.watch::<MediaChanged>(&()).await?;
    // The last ones push out the one that has no picture.
    let all_are_there = |it: &Published<MediaState>| {
        it.active_player.as_deref() == Some(FIRST)
            && it.players.len() == most
            && it.players.last().is_some_and(|it| it.art_url == picture)
    };
    within(async || {
        let told = states.state();
        if let Ok(told) = timeout(Duration::from_secs(5), told).await {
            return Ok(Some(told?).filter(all_are_there));
        }
        let heard = peer.call::<Snapshot>(&()).await?.map_err(no)?.media;
        let is_heard = |bus: &str| heard.players.iter().any(|it| it.id == bus);
        desktop.speak_up(is_heard).await?;
        Ok(None)
    })
    .await?;
    let answer = peer.call::<Snapshot>(&()).await?;
    assert!(Snapshot::write_answer(&answer)?.length() > 30 * MOST_ART);
    let players = answer.map_err(no)?.media.state.players;
    assert_eq!(players.last().unwrap().art_url, picture);
    drop(peer);
    terminate(&mut daemon).await
}

/// What no typed caller sends is refused, and one that does not read any more harms only itself.
#[tokio::test]
async fn nonsense_is_refused_and_a_caller_that_hangs_harms_nobody() -> Result<()> {
    let session = Session::new().await?;
    let desktop = Desktop::serve(&session).await?;
    let mut daemon = start(&session)?;
    let mut peer = ready(&session).await?;
    let most = Operate::MOST_PARAMS;
    let named = operation(&"x".repeat(most as usize), Action::Play);
    for (method, body, expected) in [
        (
            Operate::NUMBER,
            Body::write(&named, u32::MAX)?,
            NotDone::TooLarge { most },
        ),
        (u16::MAX, Body::write(&(), 0)?, NotDone::NotServed),
        (
            Operate::NUMBER,
            Body::write(&[0xff_u8; 3], 3)?,
            NotDone::Unreadable,
        ),
    ] {
        let answer: Answer<(), Never> = peer.call_raw(method, body).await?.read()?;
        assert_eq!(answer, Err(Refused::NotDone(expected)));
    }

    let mut hanging = session.peer(BarDaemon).await?;
    let mut states = hanging.watch::<HardwareChanged>(&()).await?;
    states.state().await?;
    hanging.hang();
    for _ in 0..200 {
        hanging.ask::<Snapshot>(&()).await?;
    }
    let states = peer.watch::<MediaChanged>(&()).await?;
    let state = peer.call::<brightness::Adjust>(&LOUDER).await?;
    assert_eq!(state.map_err(no)?.percent, 55);
    peer.stop(states).await?;
    assert!(desktop.done().is_empty());
    drop(peer);
    terminate(&mut daemon).await
}
