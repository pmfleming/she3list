//! `bar-daemon`: its socket, its methods, and its end.
use std::{sync::Arc, time::Duration};

use anyhow::Result;
use bar_api::status::{
    self as api, StatusSnapshot, Step,
    audio::{self, AudioState, MuteRequest, NotAdjusted},
    brightness::{self, BrightnessState, NotSet, PercentRequest},
    media::{self, Choice, MediaState, ModeRequest, NotChosen, NotOperated, Operated, Operation},
    search::{self, Catalog, Found, Name, NotKept, NotRanked, Query},
    theme::{self, ThemeRequest, ThemeRoles},
};
use bar_native_api::{AudioCommand, AudioControl, AudioFailure};
use shelllist_daemon_core::{
    api::Daemon as _,
    socket::{Answer, Never},
};
use shelllist_daemon_tokio::{
    Shutdown,
    frames::{Asker, Caller, FrameLimits, FrameListener, States, say},
};

use super::{tasks::MonitorTasks, work::Work};
use crate::{
    activity::refusal::{Cause, refused},
    brightness::BrightnessService,
    media::MediaService,
    state::StateStore,
};

mod catalogs;
#[cfg(test)]
mod tests;

use catalogs::Catalogs;

/// Longer than every wait of a method for a player, for the sound server or for a helper.
const END: Duration = Duration::from_secs(30);

/// The daemon as its callers meet it.
struct BarDaemon {
    state: StateStore,
    audio: Option<Arc<AudioControl>>,
    brightness: BrightnessService,
    media: MediaService,
    catalogs: Catalogs,
    work: Work,
}

shelllist_daemon_tokio::serve_tables! {
    service: BarDaemon;
    daemon: api::BarDaemon;
    tables: [api, api::media, api::audio, api::brightness, api::theme, api::search];
    enter: entered;
    gone: release;
}

impl BarDaemon {
    fn new(state: StateStore, media: MediaService, brightness: BrightnessService) -> Self {
        Self {
            audio: crate::audio::control(state.clone()).map(Arc::new),
            state,
            brightness,
            media,
            catalogs: Catalogs::default(),
            work: Work::default(),
        }
    }

    async fn entered(&self) -> Option<impl Sized + use<>> {
        self.work.begin()
    }

    async fn release(&self, caller: &Caller) {
        self.catalogs.forget(caller.id());
    }

    async fn sound(&self, command: AudioCommand) -> Answer<AudioState, NotAdjusted> {
        let audio = self.audio.clone();
        let change = async move {
            let why = match audio {
                Some(audio) => match audio.execute(command).await {
                    Ok(state) => return Ok(state),
                    Err(why) => why,
                },
                None => AudioFailure::Unavailable("no sound server belongs to this daemon".into()),
            };
            Err(match why {
                AudioFailure::Unavailable(sentence) => say(NotAdjusted::Unavailable, sentence),
                AudioFailure::NoDevice(sentence) => say(NotAdjusted::NoDevice, sentence),
                AudioFailure::Unconfirmed(sentence) => Cause::Unconfirmed.because(sentence),
            })
        };
        self.work.change(change).await
    }
}

impl api::Handler for BarDaemon {
    type Caller = Asker;

    async fn snapshot(&self, (): (), _: Asker) -> Answer<StatusSnapshot, Never> {
        Ok(self.state.status_snapshot().await)
    }

    async fn hardware_changed(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<States<api::HardwareChanged>, Never> {
        self.state.watch_osd_hardware().await
    }
}

impl media::Handler for BarDaemon {
    type Caller = Asker;

    async fn operate(&self, operation: Operation, _: Asker) -> Answer<Operated, NotOperated> {
        let (media, state) = (self.media.clone(), self.state.clone());
        self.work
            .change(async move {
                let player_id = media.operate(&state, operation).await?;
                Ok(Operated { player_id })
            })
            .await
    }

    async fn choose(&self, choice: Choice, _: Asker) -> Answer<MediaState, NotChosen> {
        let (media, state) = (self.media.clone(), self.state.clone());
        self.work
            .change(async move { media.choose(&state, choice).await })
            .await
    }

    async fn set_mode(&self, request: ModeRequest, _: Asker) -> Answer<MediaState, NotChosen> {
        let (media, state) = (self.media.clone(), self.state.clone());
        self.work
            .change(async move { media.set_mode(&state, request).await })
            .await
    }

    async fn media_changed(&self, (): (), _: Asker) -> Answer<States<media::MediaChanged>, Never> {
        self.state.watch().await
    }
}

impl audio::Handler for BarDaemon {
    type Caller = Asker;

    async fn adjust(&self, step: Step, _: Asker) -> Answer<AudioState, NotAdjusted> {
        self.sound(AudioCommand::Adjust(step.percent)).await
    }

    async fn set_muted(&self, request: MuteRequest, _: Asker) -> Answer<AudioState, NotAdjusted> {
        self.sound(AudioCommand::SetMuted(request.muted)).await
    }

    async fn set_input_muted(
        &self,
        request: MuteRequest,
        _: Asker,
    ) -> Answer<AudioState, NotAdjusted> {
        self.sound(AudioCommand::SetInputMuted(request.muted)).await
    }

    async fn audio_changed(&self, (): (), _: Asker) -> Answer<States<audio::AudioChanged>, Never> {
        self.state.watch().await
    }
}

impl brightness::Handler for BarDaemon {
    type Caller = Asker;

    async fn adjust(&self, step: Step, _: Asker) -> Answer<BrightnessState, NotSet> {
        let brightness = self.brightness.clone();
        self.work
            .change(async move { brightness.adjust(step.percent).await })
            .await
    }

    async fn set(&self, request: PercentRequest, _: Asker) -> Answer<BrightnessState, NotSet> {
        let brightness = self.brightness.clone();
        self.work
            .change(async move { brightness.set(request.percent).await })
            .await
    }

    async fn brightness_changed(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<States<brightness::BrightnessChanged>, Never> {
        self.state.watch().await
    }
}

impl theme::Handler for BarDaemon {
    type Caller = Asker;

    async fn configure(&self, request: ThemeRequest, _: Asker) -> Answer<ThemeRoles, Never> {
        let state = self.state.clone();
        self.work
            .change(async move {
                let roles = crate::theme::resolve(request);
                state.update_theme(roles.clone()).await;
                Ok(roles)
            })
            .await
    }

    async fn resolve(&self, request: ThemeRequest, _: Asker) -> Answer<ThemeRoles, Never> {
        Ok(crate::theme::resolve(request))
    }

    async fn theme_changed(&self, (): (), _: Asker) -> Answer<States<theme::ThemeChanged>, Never> {
        self.state.watch().await
    }
}

impl search::Handler for BarDaemon {
    type Caller = Asker;

    async fn keep(&self, catalog: Catalog, asker: Asker) -> Answer<(), NotKept> {
        let kept = self.catalogs.keep(asker.caller(), catalog).await;
        kept.map_err(refused)
    }

    async fn rank(&self, query: Query, asker: Asker) -> Answer<Found, NotRanked> {
        let found = self.catalogs.rank(asker.caller().id(), query).await;
        found.map_err(refused)
    }

    async fn release(&self, name: Name, asker: Asker) -> Answer<(), Never> {
        self.catalogs.release(asker.caller().id(), name.owner);
        Ok(())
    }
}

pub(crate) async fn run(native: bar_native_api::NativeProviders) -> Result<()> {
    let shutdown = Shutdown::register()?;
    // First of all: a second daemon ends here, before it has touched anything.
    let listener =
        FrameListener::bind(&crate::paths::runtime_dir()?, api::BarDaemon::SOCKET).await?;
    let state = StateStore::with(native);
    let media = MediaService::default();
    let brightness = BrightnessService::new(state.clone());
    let tasks = MonitorTasks::bar(state.clone(), media.clone(), brightness.clone());
    let daemon = Arc::new(BarDaemon::new(state, media, brightness));
    tracing::info!(socket = %listener.path().display(), "bar-daemon started");
    let mut failure = None;
    let stop = async {
        tokio::select! {
            () = shutdown.wait() => {}
            error = tasks.failure() => failure = Some(error),
        }
    };
    let served = listener
        .serve(daemon.clone(), FrameLimits::default(), stop)
        .await;
    daemon.work.finish(END).await;
    tasks.shutdown().await;
    failure.map_or(served, Err)
}
