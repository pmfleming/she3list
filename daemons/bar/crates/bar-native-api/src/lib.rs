//! Pure interfaces for native providers. No hardware or native library dependency.
pub use bar_api::status::audio::AudioState;
use std::{future::Future, pin::Pin, sync::Arc};
use tokio::sync::{mpsc, oneshot, watch};
#[derive(Clone, Copy)]
pub enum AudioCommand {
    Adjust(i16),
    SetMuted(Option<bool>),
    SetInputMuted(Option<bool>),
}
/// Why a change of the sound has no result. Each has a sentence for the journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioFailure {
    /// Nobody answered before anything was changed.
    Unavailable(String),
    /// There is nothing to change.
    NoDevice(String),
    /// It was sent, and nobody knows what became of it.
    Unconfirmed(String),
}
impl std::fmt::Display for AudioFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Unavailable(sentence) | Self::NoDevice(sentence) | Self::Unconfirmed(sentence)) =
            self;
        formatter.write_str(sentence)
    }
}
impl std::error::Error for AudioFailure {}
pub type AudioReply = Option<oneshot::Sender<Result<AudioState, AudioFailure>>>;
pub type Work<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;
pub trait AudioPublisher: Send + Sync {
    fn update_audio(&self, value: AudioState) -> Work<'_>;
}
pub trait AudioProvider: Send + Sync {
    fn control(&self, publisher: Arc<dyn AudioPublisher>) -> AudioControl;
    fn monitor(&self, publisher: Arc<dyn AudioPublisher>) -> Work<'static>;
}
pub struct AudioControl {
    sender: mpsc::Sender<(AudioCommand, AudioReply)>,
}
impl AudioControl {
    pub fn from_sender(sender: mpsc::Sender<(AudioCommand, AudioReply)>) -> Self {
        Self { sender }
    }
    pub async fn execute(&self, command: AudioCommand) -> Result<AudioState, AudioFailure> {
        let (reply, response) = oneshot::channel();
        self.sender
            .send((command, Some(reply)))
            .await
            .map_err(|_| AudioFailure::Unavailable("audio controller stopped".into()))?;
        let stopped = "audio controller stopped before replying";
        response
            .await
            .map_err(|_| AudioFailure::Unconfirmed(stopped.into()))?
    }
}
#[derive(Default, Clone)]
pub struct NativeProviders {
    pub audio: Option<Arc<dyn AudioProvider>>,
    pub sharing: Option<fn() -> watch::Receiver<Option<bool>>>,
    pub power_events: Option<fn() -> mpsc::Receiver<()>>,
}
