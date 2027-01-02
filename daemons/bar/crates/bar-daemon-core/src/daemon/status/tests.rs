//! What the callers of the daemon get, over a socket in a folder of the test. The sound, the
//! backlight and the players are made up, and no monitor runs.
use std::{
    os::unix::fs::PermissionsExt as _,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::{Result, anyhow};
use bar_api::status::{examples, theme::Colour};
use bar_native_api::{AudioProvider, AudioPublisher, AudioReply, NativeProviders};
use shelllist_daemon_core::socket::{Refused, Unknown};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::timeout,
};

use super::{super::peer::PATIENCE, *};

pub(super) type Peer = super::super::peer::Peer<api::BarDaemon>;

pub(super) struct Bench {
    _folder: tempfile::TempDir,
    socket: PathBuf,
    pub(super) state: StateStore,
    pub(super) catalogs: Catalogs,
    stop: oneshot::Sender<()>,
    serving: JoinHandle<Result<()>>,
}

impl Bench {
    pub(super) async fn start(audio: Option<Arc<dyn AudioProvider>>) -> Result<Self> {
        let private = std::fs::Permissions::from_mode(0o700);
        let folder = tempfile::Builder::new().permissions(private).tempdir()?;
        let listener = FrameListener::bind(folder.path(), api::BarDaemon::SOCKET).await?;
        let socket = listener.path().to_owned();
        let state = StateStore::with(NativeProviders {
            audio,
            ..Default::default()
        });
        let brightness = BrightnessService::with_root(state.clone(), "/nonexistent".into());
        let daemon = BarDaemon::new(state.clone(), MediaService::default(), brightness);
        let catalogs = daemon.catalogs.clone();
        let (stop, stopped) = oneshot::channel();
        let limits = FrameLimits::default();
        let serving = tokio::spawn(listener.serve(Arc::new(daemon), limits, async {
            let _ = stopped.await;
        }));
        Ok(Self {
            _folder: folder,
            socket,
            state,
            catalogs,
            stop,
            serving,
        })
    }

    pub(super) async fn peer(&self) -> Result<Peer> {
        Peer::open(api::BarDaemon, &self.socket).await
    }

    pub(super) async fn stop(self) -> Result<()> {
        let _ = self.stop.send(());
        self.serving.await?
    }
}

pub(super) fn no<E: std::fmt::Debug>(refused: Refused<E>) -> anyhow::Error {
    anyhow!("refused: {refused:?}")
}

/// It does what it is told, or fails as it is told.
#[derive(Default)]
struct Sound(Arc<Mutex<Option<AudioFailure>>>);

impl AudioProvider for Sound {
    fn control(&self, publisher: Arc<dyn AudioPublisher>) -> AudioControl {
        let (sender, mut commands) = mpsc::channel::<(_, AudioReply)>(8);
        let failure = Arc::clone(&self.0);
        tokio::spawn(async move {
            let mut state = examples::audio();
            while let Some((command, reply)) = commands.recv().await {
                let failed = failure.lock().unwrap().clone();
                let result = match failed {
                    Some(failure) => Err(failure),
                    None => {
                        match command {
                            AudioCommand::Adjust(percent) => {
                                state.volume_percent = state
                                    .volume_percent
                                    .saturating_add_signed(percent.try_into().unwrap());
                            }
                            AudioCommand::SetMuted(muted) => {
                                state.muted = muted.unwrap_or(!state.muted);
                            }
                            AudioCommand::SetInputMuted(muted) => {
                                state.input_muted = muted.unwrap_or(!state.input_muted);
                            }
                        }
                        publisher.update_audio(state.clone()).await;
                        Ok(state.clone())
                    }
                };
                if let Some(reply) = reply {
                    let _ = reply.send(result);
                }
            }
        });
        AudioControl::from_sender(sender)
    }

    fn monitor(&self, _: Arc<dyn AudioPublisher>) -> bar_native_api::Work<'static> {
        Box::pin(std::future::pending())
    }
}

/// The answer is the state that a watch is told too, and each failure has its own word.
#[tokio::test]
async fn the_sound_is_changed_and_told_and_every_failure_has_its_word() -> Result<()> {
    let sound = Sound::default();
    let failure = Arc::clone(&sound.0);
    let bench = Bench::start(Some(Arc::new(sound))).await?;
    let mut panel = bench.peer().await?;
    let mut peer = bench.peer().await?;
    let mut states = panel.watch::<audio::AudioChanged>(&()).await?;
    assert!(!states.state().await?.available);

    let louder = peer.call::<audio::Adjust>(&Step { percent: 5 }).await?;
    let louder = louder.map_err(no)?;
    assert_eq!(louder.volume_percent, 60);
    assert_eq!(states.state().await?.state, louder);
    let around = MuteRequest { muted: None };
    let muted = peer.call::<audio::SetMuted>(&around).await?.map_err(no)?;
    assert!(!muted.muted && muted.input_muted);
    let off = MuteRequest { muted: Some(false) };
    let heard = peer.call::<audio::SetInputMuted>(&off).await?;
    assert!(!heard.map_err(no)?.input_muted);

    let sentence = || "sentence".to_owned();
    for (failed, refused) in [
        (
            AudioFailure::Unavailable(sentence()),
            Refused::Said(NotAdjusted::Unavailable),
        ),
        (
            AudioFailure::NoDevice(sentence()),
            Refused::Said(NotAdjusted::NoDevice),
        ),
        (
            AudioFailure::Unconfirmed(sentence()),
            Refused::Unknown(Unknown::Unconfirmed),
        ),
    ] {
        *failure.lock().unwrap() = Some(failed);
        let answer = peer.call::<audio::SetMuted>(&around).await?;
        assert_eq!(answer, Err(refused));
    }
    bench.stop().await?;

    let silent = Bench::start(None).await?;
    let mut peer = silent.peer().await?;
    let answer = peer.call::<audio::SetMuted>(&around).await?;
    assert_eq!(answer, Err(Refused::Said(NotAdjusted::Unavailable)));
    silent.stop().await
}

/// To look at colours changes nothing. To set them tells everybody, and only once.
#[tokio::test]
async fn colours_are_told_when_they_are_set_and_not_when_they_are_looked_at() -> Result<()> {
    let bench = Bench::start(None).await?;
    let mut panel = bench.peer().await?;
    let mut peer = bench.peer().await?;
    let mut states = panel.watch::<theme::ThemeChanged>(&()).await?;
    let first = states.state().await?;
    assert_eq!(first.state, ThemeRoles::default());
    let request = ThemeRequest {
        seed: Colour::new(0x008577),
        dark: true,
    };
    let seen = peer.call::<theme::Resolve>(&request).await?.map_err(no)?;
    assert_ne!(seen, first.state);
    let all = peer.call::<api::Snapshot>(&()).await?.map_err(no)?;
    assert_eq!(all.theme, first);
    for _ in 0..2 {
        let set = peer.call::<theme::Configure>(&request).await?;
        assert_eq!(set.map_err(no)?, seen);
    }
    let told = states.state().await?;
    assert_eq!(told.state, seen);
    assert_eq!(told.publication.revision, first.publication.revision + 1);
    let all = peer.call::<api::Snapshot>(&()).await?.map_err(no)?;
    assert_eq!(all.theme, told);
    bench.stop().await
}

/// The lights of the keyboard are only looked at while somebody watches, whether that one stops
/// or goes away, and each step of them is told.
#[tokio::test]
async fn the_keys_are_looked_at_while_somebody_watches_and_every_step_is_told() -> Result<()> {
    let bench = Bench::start(None).await?;
    let mut wanted = bench.state.osd_hardware_demand();
    let mut reach = async |count| -> Result<()> {
        timeout(PATIENCE, wanted.wait_for(|it| *it == count)).await??;
        Ok(())
    };
    let mut panel = bench.peer().await?;
    let mut other = bench.peer().await?;
    let mut media = panel.watch::<media::MediaChanged>(&()).await?;
    media.state().await?;
    reach(0).await?;
    let mut states = panel.watch::<api::HardwareChanged>(&()).await?;
    states.state().await?;
    other.watch::<api::HardwareChanged>(&()).await?;
    reach(2).await?;
    let step = async |percent| {
        let state = api::OsdHardwareState {
            keyboard_backlight_percent: Some(percent),
            ..examples::osd_hardware()
        };
        bench.state.update_osd_hardware(state).await;
    };
    for percent in 1..=12 {
        step(percent).await;
    }
    for percent in 1..=12 {
        let told = states.state().await?;
        assert_eq!(told.keyboard_backlight_percent, Some(percent));
    }
    // More at once than a connection keeps: that caller gets the newest state.
    for percent in 13..=100 {
        step(percent).await;
    }
    states
        .until(|told| told.keyboard_backlight_percent == Some(100))
        .await?;
    panel.stop(states).await?;
    reach(1).await?;
    drop(other);
    reach(0).await?;
    bench.stop().await
}
