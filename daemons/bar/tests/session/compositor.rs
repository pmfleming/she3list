//! `compositor-daemon` as a process of its own: every method and every stream over its socket,
//! the refusals, and what becomes of a change when somebody goes away. The compositor and its
//! screen are made up.
#[path = "compositor/desktop.rs"]
#[expect(
    clippy::disallowed_types,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    reason = "the answers of Hyprland are JSON"
)]
mod desktop;

use std::{path::Path, process::Stdio, sync::atomic::Ordering};

use anyhow::{Context as _, Result, ensure};
use bar_api::{
    CompositorDaemon,
    compositor::{
        self, PreferencesChanged, Snapshot, WorkAreaChanged,
        displays::{self, *},
        workspaces::{self, *},
    },
};
use shelllist_daemon_core::{
    api::Call as _,
    field_name,
    socket::{Answer, Body, Ended, Never, NotDone as NotServed, Refused, Rule, Unknown},
};
use tokio::{process::Child, time::timeout};

use crate::support::{self, Session, falls_behind, no, peer::PATIENCE, terminate, within};
use desktop::{Desktop, SIGNATURE};
use displays::{
    focus::Value,
    layout::{Layout, Preview, Setting, Token},
    profiles::Request,
};

type Peer = support::peer::Peer<CompositorDaemon>;

const DAEMON: &str = env!("CARGO_BIN_EXE_compositor-daemon");

/// It manages the displays only where it is switched on.
fn start(session: &Session, displays: bool) -> Result<Child> {
    let mut command = session.command(Path::new(DAEMON));
    command
        .arg("daemon")
        .env("HYPRLAND_INSTANCE_SIGNATURE", SIGNATURE)
        .env(
            "BAR_DAEMON_DISPLAY_CONTROL",
            if displays { "1" } else { "0" },
        )
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(command.spawn()?)
}

/// The compositor is read, which the daemon does after its socket is there.
async fn ready(session: &Session) -> Result<Peer> {
    let mut peer = session.peer(CompositorDaemon).await?;
    let mut states = peer.watch::<WorkspacesChanged>(&()).await?;
    states
        .until(|it| it.available && it.strip.available)
        .await?;
    Ok(peer)
}

/// Nothing changes by itself any more.
async fn settled(peer: &mut Peer) -> Result<DisplayPolicyState> {
    let mut states = peer.watch::<DisplaysChanged>(&()).await?;
    let settled = states.until(|it| {
        it.available
            && !it.outputs.is_empty()
            && it.focus.available
            && it.docking_state == DockingState::Settled
    });
    Ok(settled.await?.state)
}

fn here(workspace_id: i64) -> Context {
    Context {
        session: SIGNATURE.into(),
        monitor: "eDP-1".into(),
        workspace_id,
    }
}

fn launch(key: &str, workspace_id: i64) -> Create {
    Create {
        request_id: key.into(),
        context: here(workspace_id),
        purpose: Purpose::Launch,
        workspace_id: None,
        origin: "Example".into(),
        icon: "example".into(),
    }
}

fn placement(lease: &Lease, address: &str, workspace_id: i64) -> Placement {
    Placement {
        lease: lease.clone(),
        window: WindowIdentity {
            address: address.into(),
            pid: std::process::id(),
            workspace_id,
        },
        follow: false,
    }
}

/// The layout that is there, in another size.
fn larger(state: &DisplayPolicyState, scale: f64) -> Preview {
    let output = &state.outputs[0];
    Preview {
        baseline: state.baseline.clone(),
        outputs: vec![Setting {
            name: output.name.clone(),
            mode: output.current_mode.clone(),
            x: output.x,
            y: output.y,
            scale,
            transform: output.transform,
            enabled: true,
            mirror_of: String::new(),
            identity: None,
            relative: None,
            match_connector: false,
            advanced: Default::default(),
        }],
    }
}

#[tokio::test]
async fn every_declared_method_and_stream_reaches_its_typed_handler() -> Result<()> {
    let session = Session::new().await?;
    let desktop = Desktop::serve(&session).await?;
    let mut daemon = start(&session, true)?;
    let mut peer = ready(&session).await?;
    let mut served = Vec::new();
    macro_rules! ask {
        ($method:ty, $params:expr) => {{
            served.push(<$method>::NAME);
            peer.call::<$method>(&$params).await?
        }};
    }

    let ask = FocusRequest {
        workspace_id: 3,
        on_current_monitor: false,
    };
    ask!(Focus, ask).map_err(no)?;
    let context = ask!(ReadContext, None).map_err(no)?;
    assert_eq!(context.context, here(3));
    let back = Command {
        step: Step::Focus(Which::Position(1)),
        monitor: None,
        request_id: None,
    };
    let went = ask!(Run, back).map_err(no)?;
    assert_eq!(went, Done::Focused { workspace_id: 1 });

    desktop.open_window("0x1a");
    let reserved = ask!(CreateWorkspace, launch("launch", 1)).map_err(no)?;
    assert_eq!(reserved.status, ReservationStatus::Reserved);
    let lease = reserved.lease.clone();
    ask!(Place, placement(&lease, "0x1a", 1)).map_err(no)?;
    ask!(ReleaseLease, lease).map_err(no)?;
    let which = Lookup {
        session: SIGNATURE.into(),
        request_id: "launch".into(),
    };
    let recorded = ask!(ReadOperation, which).map_err(no)?;
    let Recorded::Reservation(recorded) = recorded else {
        anyhow::bail!("{recorded:?}");
    };
    assert!(recorded.placed && recorded.released);

    desktop.open_window("0x1b");
    let close = Close {
        request_id: "close".into(),
        context: here(1),
    };
    let closing = ask!(CloseWorkspace, close).map_err(no)?;
    assert_eq!(closing.targets.len(), 1);
    within(async || Ok((desktop.windows() == 1).then_some(()))).await?;

    settled(&mut peer).await?;
    let policy = DisplayPolicy {
        prefer_external: false,
    };
    let state = ask!(SetPolicy, policy).map_err(no)?;
    assert!(!state.policy.prefer_external);
    settled(&mut peer).await?;
    let follow = ("input:follow_mouse".to_string(), Value::Whole(2));
    let state = ask!(SetFocus, [follow.clone()].into()).map_err(no)?;
    assert_eq!(state.focus.saved, [follow.clone()].into());
    assert_eq!(state.focus.values[&follow.0], follow.1);
    let state = ask!(ResetFocus, ()).map_err(no)?;
    assert_eq!(state.focus.values[&follow.0], Value::Whole(1));
    assert!(state.focus.saved.is_empty());

    let state = ask!(PreviewLayout, larger(&state, 1.5)).map_err(no)?;
    let token = |state: &DisplayPolicyState| -> Result<Token> {
        let trial = state.layout.trial.as_ref().context("no trial")?;
        Ok(Token {
            id: trial.id.clone(),
        })
    };
    assert_eq!(desktop.scale(), 1.5);
    let state = ask!(RevertLayout, token(&state)?).map_err(no)?;
    assert_eq!(desktop.scale(), 1.25);
    let tried = larger(&state, 2.0);
    let state = peer.call::<PreviewLayout>(&tried).await?.map_err(no)?;
    let state = ask!(ConfirmLayout, token(&state)?).map_err(no)?;
    assert_eq!(state.layout.saved.outputs[0].scale, 2.0);
    let capture = Request::Capture {
        name: "Home".into(),
    };
    let state = ask!(EditProfiles, capture).map_err(no)?;
    assert_eq!(state.layout.profiles.active.as_deref(), Some("Home"));
    assert_eq!(state.profile_bindings["eDP-1"], "eDP-1");

    let all = ask!(Snapshot, ()).map_err(no)?;
    assert_eq!(all.displays.outputs, state.outputs);
    assert_eq!(all.preferences.animations_enabled, Some(true));

    let tables = [
        compositor::Method::ALL
            .iter()
            .map(|it| it.name())
            .collect::<Vec<_>>(),
        workspaces::Method::ALL.iter().map(|it| it.name()).collect(),
        displays::Method::ALL.iter().map(|it| it.name()).collect(),
    ];
    let mut declared = tables.concat();
    declared.sort_unstable();
    served.sort_unstable();
    assert_eq!(served, declared);

    peer.watch::<WorkspacesChanged>(&()).await?.state().await?;
    peer.watch::<PreferencesChanged>(&()).await?.state().await?;
    peer.watch::<DisplaysChanged>(&()).await?.state().await?;
    // It is only looked for while somebody watches.
    assert!(!all.work_area.available);
    let mut states = peer.watch::<WorkAreaChanged>(&()).await?;
    let area = states.until(|it| it.available).await?;
    assert_eq!(area.monitors["eDP-1"].top, 45.0);
    let streams =
        compositor::Stream::ALL.len() + workspaces::Stream::ALL.len() + displays::Stream::ALL.len();
    assert_eq!(streams, 4);
    drop(peer);
    terminate(&mut daemon).await
}

/// Every watch begins with the whole state, and what changes follows, with the next number.
#[tokio::test]
async fn a_watch_begins_with_the_state_and_hears_what_changes() -> Result<()> {
    let session = Session::new().await?;
    let desktop = Desktop::serve(&session).await?;
    let mut daemon = start(&session, true)?;
    let mut peer = ready(&session).await?;
    let mut panel = session.peer(CompositorDaemon).await?;
    let mut workspaces = panel.watch::<WorkspacesChanged>(&()).await?;
    let first = workspaces.state().await?;
    let active = |state: &WorkspaceState| state.monitors[0].active_workspace_id;
    assert_eq!(active(&first), Some(1));

    desktop.go(4);
    let told = workspaces.until(|it| active(it) == Some(4)).await?;
    assert_eq!(told.publication.epoch, first.publication.epoch);
    assert!(told.publication.revision > first.publication.revision);
    let items = &told.strip.monitors["eDP-1"];
    assert!(items.iter().any(|it| it.id == 4), "{items:?}");

    let state = settled(&mut peer).await?;
    let mut states = panel.watch::<DisplaysChanged>(&()).await?;
    states.state().await?;
    let tried = peer.call::<PreviewLayout>(&larger(&state, 1.5)).await?;
    let told = states.until(|it| it.layout.trial.is_some()).await?;
    assert_eq!(told.layout.trial, tried.map_err(no)?.layout.trial);
    terminate(&mut daemon).await?;
    assert_eq!(states.end().await?, Ended::Closing);
    assert_eq!(workspaces.end().await?, Ended::Closing);
    Ok(())
}

/// Each says what is wrong, and none of them has done anything.
#[tokio::test]
async fn a_refusal_says_why_and_nothing_was_done() -> Result<()> {
    let session = Session::new().await?;
    let desktop = Desktop::serve(&session).await?;
    let mut daemon = start(&session, true)?;
    let mut peer = ready(&session).await?;
    let state = settled(&mut peer).await?;
    macro_rules! refused {
        ($method:ty, $params:expr) => {
            peer.call::<$method>(&$params)
                .await?
                .err()
                .context("it was not refused")?
        };
    }

    let nowhere = Command {
        step: Step::Move(Which::Id(9)),
        monitor: None,
        request_id: None,
    };
    let no_workspace = Refused::Said(NotDone::NoWorkspace);
    assert_eq!(refused!(Run, nowhere), no_workspace);
    assert_eq!(refused!(ReadContext, Some("DP-9".into())), no_workspace);
    let stale = Close {
        request_id: "close".into(),
        context: here(4),
    };
    let changed = Refused::Said(NotDone::Changed);
    assert_eq!(refused!(CloseWorkspace, stale), changed);
    let unknown = Lookup {
        session: SIGNATURE.into(),
        request_id: "never".into(),
    };
    let no_request = Refused::Said(NotDone::NoRequest);
    assert_eq!(refused!(ReadOperation, unknown), no_request);
    let wrong = FocusRequest {
        workspace_id: 0,
        on_current_monitor: false,
    };
    let (least, most) = (1, i32::MAX.into());
    let (field, rule) = (field_name!("workspace_id"), Rule::Range { least, most });
    assert_eq!(refused!(Focus, wrong), Refused::Invalid { field, rule });

    let mut old = larger(&state, 1.5);
    old.baseline = "old".into();
    let changed = Refused::Said(NotChanged::Changed);
    assert_eq!(refused!(PreviewLayout, old), changed);
    let mut off = larger(&state, 1.5);
    off.outputs[0].enabled = false;
    let all_off = Refused::Said(NotChanged::Impossible(Problem::AllOff));
    assert_eq!(refused!(PreviewLayout, off), all_off);
    let mut mode = larger(&state, 1.5);
    mode.outputs[0].mode = "800x600@60".into();
    let no_mode = Refused::Said(NotChanged::Impossible(Problem::Mode));
    assert_eq!(refused!(PreviewLayout, mode), no_mode);
    let none = Token { id: "1".into() };
    let no_trial = Refused::Said(NotChanged::NoTrial);
    assert_eq!(refused!(ConfirmLayout, none), no_trial);
    let missing = Request::Remove {
        name: "Nowhere".into(),
    };
    let no_profile = Refused::Said(NotChanged::NoProfile);
    assert_eq!(refused!(EditProfiles, missing), no_profile);
    let option = ("exec".to_string(), Value::Whole(1));
    let wrong = refused!(SetFocus, [option].into());
    assert!(matches!(wrong, Refused::Invalid { .. }), "{wrong:?}");
    desktop.inactive.store(true, Ordering::SeqCst);
    let not_active = Refused::Said(NotChanged::NotActive);
    assert_eq!(refused!(ResetFocus, ()), not_active);
    desktop.inactive.store(false, Ordering::SeqCst);
    assert_eq!(desktop.changes.load(Ordering::SeqCst), 0);

    desktop.refuses.store(true, Ordering::SeqCst);
    let follow = ("input:follow_mouse".to_string(), Value::Whole(2));
    let unconfirmed = Refused::Unknown(Unknown::Unconfirmed);
    // Neither this nor to put back what was there went through.
    assert_eq!(refused!(SetFocus, [follow].into()), unconfirmed);
    let ask = FocusRequest {
        workspace_id: 2,
        on_current_monitor: false,
    };
    let no_compositor = Refused::Said(NotDone::NoCompositor);
    assert_eq!(refused!(Focus, ask), no_compositor);
    desktop.refuses.store(false, Ordering::SeqCst);

    let tried = larger(&state, 1.5);
    peer.call::<PreviewLayout>(&tried).await?.map_err(no)?;
    let on_trial = Refused::Said(NotChanged::OnTrial);
    assert_eq!(refused!(SetPolicy, DisplayPolicy::default()), on_trial);
    assert_eq!(refused!(ConfirmLayout, Token { id: "1".into() }), no_trial);

    desktop.leave();
    let gone = refused!(ReadContext, None);
    assert_eq!(gone, no_compositor);
    terminate(&mut daemon).await
}

/// Without the displays everything else works, and they are refused before anything is read.
#[tokio::test]
async fn displays_that_are_not_managed_are_left_alone() -> Result<()> {
    let session = Session::new().await?;
    let desktop = Desktop::serve(&session).await?;
    let mut daemon = start(&session, false)?;
    let mut peer = ready(&session).await?;
    let mut states = peer.watch::<DisplaysChanged>(&()).await?;
    let state = states.until(|it| it.status == "disabled").await?;
    assert!(!state.available && state.error.is_some());
    let not_managed = Some(Refused::Said(NotChanged::NotManaged));
    let refused = peer.call::<SetPolicy>(&DisplayPolicy::default()).await?;
    assert_eq!(refused.err(), not_managed);
    let refused = peer.call::<ResetFocus>(&()).await?;
    assert_eq!(refused.err(), not_managed);
    let nothing = Preview {
        baseline: String::new(),
        outputs: Vec::new(),
    };
    let refused = peer.call::<PreviewLayout>(&nothing).await?;
    assert_eq!(refused.err(), not_managed);
    assert_eq!(desktop.changes.load(Ordering::SeqCst), 0);
    terminate(&mut daemon).await
}

/// What was begun is done, whether its caller waits for it or not, and the daemon that goes away
/// waits for it too.
#[tokio::test]
async fn a_change_goes_on_when_its_caller_or_the_daemon_goes_away() -> Result<()> {
    let session = Session::new().await?;
    let desktop = Desktop::serve(&session).await?;
    let mut daemon = start(&session, true)?;
    let mut peer = ready(&session).await?;
    let state = settled(&mut peer).await?;
    let mut states = peer.watch::<DisplaysChanged>(&()).await?;
    let changes = async |count| {
        let reached = async || Ok((desktop.changes.load(Ordering::SeqCst) == count).then_some(()));
        within(reached).await
    };
    let release = || {
        desktop.hold.store(false, Ordering::SeqCst);
        desktop.released.notify_waiters();
    };

    desktop.hold.store(true, Ordering::SeqCst);
    let mut caller = session.peer(CompositorDaemon).await?;
    let tried = larger(&state, 1.5);
    caller.ask::<PreviewLayout>(&tried).await?;
    changes(1).await?;
    drop(caller);
    release();
    let told = states.until(|it| it.layout.trial.is_some()).await?;
    assert_eq!(desktop.scale(), 1.5);

    desktop.hold.store(true, Ordering::SeqCst);
    let trial = told.state.layout.trial.context("no trial")?;
    let mut caller = session.peer(CompositorDaemon).await?;
    let token = Token { id: trial.id };
    let mut asked = caller.ask::<RevertLayout>(&token).await?;
    changes(2).await?;
    let ending = terminate(&mut daemon);
    let answering = async {
        assert_eq!(states.end().await?, Ended::Closing);
        release();
        asked.answer().await?.map_err(no)
    };
    let (ended, state) = tokio::join!(ending, answering);
    ended?;
    assert!(state?.layout.trial.is_none());
    assert_eq!(desktop.scale(), 1.25);
    let file = session
        .root
        .path()
        .join("config/bar-daemon/display-layout.json");
    let file = std::fs::read_to_string(file)?;
    assert!(file.contains("\"trial\": null") || file.contains("\"trial\":null"));
    assert!(!session.socket::<CompositorDaemon>().exists());
    Ok(())
}

/// The daemon is killed while a layout is being tried. The next one goes back to what was there.
#[tokio::test]
async fn a_layout_that_nobody_confirmed_does_not_outlive_a_crash() -> Result<()> {
    let session = Session::new().await?;
    let desktop = Desktop::serve(&session).await?;
    let mut daemon = start(&session, true)?;
    let mut peer = ready(&session).await?;
    let state = settled(&mut peer).await?;
    let tried = larger(&state, 1.5);
    let state = peer.call::<PreviewLayout>(&tried).await?.map_err(no)?;
    let trial = state.layout.trial.context("no trial")?;
    daemon.kill().await?;
    assert!(peer.call::<Snapshot>(&()).await.is_err());

    let mut daemon = start(&session, true)?;
    let mut peer = ready(&session).await?;
    within(async || Ok((desktop.scale() == 1.25).then_some(()))).await?;
    let state = settled(&mut peer).await?;
    assert_eq!(state.layout.saved, Layout::default());
    let late = peer.call::<ConfirmLayout>(&Token { id: trial.id }).await?;
    assert_eq!(late.err(), Some(Refused::Said(NotChanged::NoTrial)));
    terminate(&mut daemon).await
}

/// A second daemon of the same session ends, and the first one notices nothing.
#[tokio::test]
async fn a_second_daemon_ends_before_it_touches_anything() -> Result<()> {
    let session = Session::new().await?;
    let _desktop = Desktop::serve(&session).await?;
    let mut daemon = start(&session, false)?;
    let mut peer = ready(&session).await?;
    let mut second = start(&session, false)?;
    let status = timeout(PATIENCE, second.wait()).await??;
    assert!(!status.success());
    peer.call::<Snapshot>(&()).await?.map_err(no)?;
    terminate(&mut daemon).await
}

/// What the keys of the keyboard run.
#[tokio::test]
async fn the_command_for_a_key_asks_the_daemon() -> Result<()> {
    let session = Session::new().await?;
    let desktop = Desktop::serve(&session).await?;
    let run = async |args: &[&str]| -> Result<std::process::Output> {
        let mut command = session.command(Path::new(env!("CARGO_BIN_EXE_bar-daemon")));
        command.arg("workspace").args(args);
        Ok(timeout(PATIENCE, command.output()).await??)
    };
    let nobody = run(&["next"]).await?;
    assert!(!nobody.status.success());
    let mut daemon = start(&session, false)?;
    let _peer = ready(&session).await?;
    let went = run(&["focus", "2", "--position"]).await?;
    let error = String::from_utf8_lossy(&went.stderr).into_owned();
    ensure!(went.status.success(), "{error}");
    assert_eq!(String::from_utf8(went.stdout)?, "workspace 2\n");
    assert_eq!(desktop.changes.load(Ordering::SeqCst), 1);
    let nowhere = run(&["move", "9"]).await?;
    assert!(!nowhere.status.success());
    let error = String::from_utf8(nowhere.stderr)?;
    assert!(error.contains("workspace command failed"), "{error}");
    terminate(&mut daemon).await
}

/// A window with a long title that changes all the time, as one of a browser does.
#[tokio::test]
async fn whoever_falls_behind_hears_what_it_missed_and_then_the_whole_state() -> Result<()> {
    let session = Session::new().await?;
    let desktop = Desktop::serve(&session).await?;
    let title = "x".repeat(200_000);
    desktop.rename(&title);
    let mut daemon = start(&session, false)?;
    let peer = ready(&session).await?;
    falls_behind::<_, Snapshot, WorkspacesChanged, _>(&session, CompositorDaemon, async |number| {
        desktop.rename(&format!("{number} {title}"));
        Ok(())
    })
    .await?;
    drop(peer);
    terminate(&mut daemon).await
}

/// As much as the compositor says at once, which is more than all other states together.
#[tokio::test]
async fn the_largest_answer_arrives() -> Result<()> {
    let session = Session::new().await?;
    let desktop = Desktop::serve(&session).await?;
    let title = "x".repeat(9 * 1024 * 1024);
    desktop.rename(&title);
    let mut daemon = start(&session, false)?;
    let mut peer = ready(&session).await?;
    // The compositor has 2 seconds for an answer. So much may take longer on a busy machine:
    // then the workspaces are away until they are read again.
    let all = within(async || {
        let all = peer.call::<Snapshot>(&()).await?.map_err(no)?;
        Ok(all.workspaces.available.then_some(all))
    })
    .await?;
    assert_eq!(all.workspaces.workspaces[0].last_window_title, title);
    let length = Snapshot::write_answer(&Ok(all))?.length();
    assert!(length > 9 * 1024 * 1024);
    drop(peer);
    terminate(&mut daemon).await
}

/// What no typed caller sends is refused, and one that does not read any more harms only itself.
#[tokio::test]
async fn nonsense_is_refused_and_a_caller_that_hangs_harms_nobody() -> Result<()> {
    let session = Session::new().await?;
    let desktop = Desktop::serve(&session).await?;
    let mut daemon = start(&session, false)?;
    let mut peer = ready(&session).await?;
    let most = CreateWorkspace::MOST_PARAMS;
    let mut named = launch("launch", 1);
    named.origin = "x".repeat(most as usize);
    for (method, body, expected) in [
        (
            CreateWorkspace::NUMBER,
            Body::write(&named, u32::MAX)?,
            NotServed::TooLarge { most },
        ),
        (u16::MAX, Body::write(&(), 0)?, NotServed::NotServed),
        (
            CreateWorkspace::NUMBER,
            Body::write(&[0xff_u8; 3], 3)?,
            NotServed::Unreadable,
        ),
    ] {
        let answer: Answer<(), Never> = peer.call_raw(method, body).await?.read()?;
        assert_eq!(answer, Err(Refused::NotDone(expected)));
    }

    let mut hanging = session.peer(CompositorDaemon).await?;
    let mut states = hanging.watch::<WorkspacesChanged>(&()).await?;
    states.state().await?;
    hanging.hang();
    for _ in 0..200 {
        hanging.ask::<Snapshot>(&()).await?;
    }
    let states = peer.watch::<DisplaysChanged>(&()).await?;
    peer.call::<Snapshot>(&()).await?.map_err(no)?;
    peer.stop(states).await?;
    assert_eq!(desktop.changes.load(Ordering::SeqCst), 0);
    drop(peer);
    terminate(&mut daemon).await
}
