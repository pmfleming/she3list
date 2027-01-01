use std::{borrow::Cow, sync::Arc};

use bt_api::{
    ApiError,
    audio::Device,
    events::{self, AudioData, Data, Event, StateData},
    model::Snapshot,
    replies::{
        AudioReply, ErrorCode, Refusal, StateReply, Subscribed, Subscription, answer, refused,
    },
    requests::{ObexEvent, OperationEvent, PairingEvent, ScanEvent},
    stream,
};
use serde_json::{Value, json};
use shelllist_daemon_core::wire::Gap;
use shelllist_daemon_tokio::{BroadcastEvent, WatchPhase, forward_broadcast, forward_watch};
use tokio::{
    sync::{broadcast, watch},
    task::JoinSet,
};
use zbus::{names::UniqueName, object_server::SignalEmitter};

use super::{BluetoothDaemon, operation::Update, published::Published};
use crate::api::Answer;

/// One captured state feeds both request responses and subscription events.
#[derive(Clone, PartialEq)]
pub(super) enum SharedSnapshot {
    Loading,
    Available(Arc<Snapshot>),
    Unavailable(Arc<String>),
}

/// The sound of the devices, or why nobody knows it now.
pub(super) type SharedAudio = Result<Vec<Device>, ApiError>;

impl From<anyhow::Result<Snapshot>> for SharedSnapshot {
    fn from(result: anyhow::Result<Snapshot>) -> Self {
        match result {
            Ok(snapshot) => Self::Available(Arc::new(snapshot)),
            Err(error) => Self::Unavailable(Arc::new(format!("{error:#}"))),
        }
    }
}

pub(super) fn audio_loading() -> SharedAudio {
    Err(ErrorCode::SnapshotLoading.error("Bluetooth audio snapshot is loading"))
}

impl Published<SharedSnapshot> {
    pub(super) fn answer(&self) -> Answer<StateReply> {
        let state = self.watermark.clone();
        let error = match &self.value {
            SharedSnapshot::Available(snapshot) => {
                return Ok(StateReply {
                    snapshot: Arc::clone(snapshot),
                    state,
                });
            }
            SharedSnapshot::Loading => {
                ErrorCode::SnapshotLoading.error("Bluetooth snapshot is loading")
            }
            SharedSnapshot::Unavailable(error) => ErrorCode::BluezUnavailable.error(error.as_str()),
        };
        Err(Refusal {
            error,
            state: Some(Box::new(state)),
        })
    }
}

impl Published<SharedAudio> {
    pub(super) fn answer(&self) -> Answer<AudioReply> {
        let state = self.watermark.clone();
        match self.value.clone() {
            Ok(audio_devices) => Ok(AudioReply {
                audio_devices,
                state,
            }),
            Err(error) => Err(Refusal {
                error,
                state: Some(Box::new(state)),
            }),
        }
    }
}

#[derive(Clone)]
enum Target {
    Bus(SignalEmitter<'static>),
    Socket(shelllist_daemon_tokio::SocketSession),
}

pub(super) async fn start(
    daemon: &BluetoothDaemon,
    streams: Vec<String>,
    owner: UniqueName<'static>,
    emitter: SignalEmitter<'_>,
) -> String {
    let monitor = daemon.subscriptions.owner_monitor(emitter.connection());
    let watched = owner.to_string();
    let target = Target::Bus(emitter.set_destination(owner.clone().into()).to_owned());
    start_target(daemon, streams, owner.to_string(), target, async move {
        if let Err(error) = monitor.wait(&watched).await {
            tracing::warn!(%error, "subscription owner monitor failed");
        }
    })
    .await
}

pub(super) async fn start_socket(
    daemon: &BluetoothDaemon,
    streams: Vec<String>,
    session: &shelllist_daemon_tokio::SocketSession,
) -> String {
    let lifetime = session.clone();
    start_target(
        daemon,
        streams,
        session.owner().to_owned(),
        Target::Socket(session.clone()),
        async move { lifetime.closed().await },
    )
    .await
}

async fn start_target(
    daemon: &BluetoothDaemon,
    streams: Vec<String>,
    owner: String,
    signal_emitter: Target,
    stop: impl std::future::Future<Output = ()> + Send + 'static,
) -> String {
    let known = |stream: &String| bt_api::STREAMS.contains(&stream.as_str());
    if streams.is_empty() || !streams.iter().all(known) {
        tracing::warn!(
            ?streams,
            "subscription rejected because it contains unsupported streams"
        );
        return refused(Refusal::new(
            ErrorCode::UnsupportedStream,
            "Subscriptions require bluetooth.changed, pairing.request, bluetooth.operation, bluetooth.scan, bluetooth.audio.changed, and/or bluetooth.obex.transfer",
        ))
        .to_string();
    }

    let id = daemon.subscriptions.next_id("subscription");
    let subscription_id = id.clone();
    let snapshots = daemon.snapshots.subscribe();
    let audio_snapshots = daemon.audio_snapshots.subscribe();
    let pairing_events = daemon.pairing.subscribe();
    let operation_events = daemon.operations.subscribe();
    let scan_events = daemon.scans.subscribe();
    let obex_events = daemon.obex.subscribe();

    tracing::info!(%subscription_id, %owner, ?streams, "subscription started");
    let reply = Subscribed {
        subscription: Subscription {
            id: id.clone(),
            streams: streams.clone(),
        },
    };
    let operation_owner = owner.clone();
    let events = async move {
        let wants = |target| streams.iter().any(|stream| stream == target);
        let mut forwarders = JoinSet::new();
        macro_rules! forward {
            ($stream:expr, $forward:ident($receiver:expr, $($read:expr),+)) => {
                if wants($stream) {
                    let subscriber = Subscriber {
                        target: signal_emitter.clone(),
                        id: subscription_id.clone(),
                        stream: $stream,
                    };
                    forwarders.spawn($forward(subscriber, $receiver, $($read),+));
                }
            };
        }
        forward!(stream::CHANGED, forward_state(snapshots, snapshot_event));
        forward!(stream::AUDIO, forward_state(audio_snapshots, audio_event));
        forward!(
            stream::PAIRING,
            forward_events(pairing_events, |event| Some(pairing_event(event)))
        );
        forward!(
            stream::OPERATION,
            forward_events(operation_events, move |update: Update| {
                let own = update.visible_to(Some(&operation_owner));
                own.then(|| operation_event(update.event))
            })
        );
        forward!(
            stream::SCAN,
            forward_events(scan_events, |event| Some(scan_event(event)))
        );
        forward!(
            stream::OBEX,
            forward_events(obex_events, |event| Some(obex_event(event)))
        );
        if let Some(Err(error)) = forwarders.join_next().await {
            tracing::error!(%subscription_id, %error, "subscription forwarder task failed");
        }
        forwarders.abort_all();
        tracing::info!(%subscription_id, "subscription ended");
    };
    let started = daemon
        .subscriptions
        .spawn_until(id, Some(owner), stop, events);
    let unavailable = |error: shelllist_daemon_tokio::TaskAdmissionError| {
        Refusal::new(ErrorCode::SubscriptionUnavailable, error.to_string())
    };
    answer(started.map(|()| reply.into()).map_err(unavailable)).to_string()
}

/// The name of an event, and what it carries.
pub(super) type Named = (Cow<'static, str>, Data);

// An event about a request also has its name in the record of the request.
pub(super) fn pairing_event(event: PairingEvent) -> Named {
    (event.event.clone(), Data::Pairing(event))
}

pub(super) fn operation_event(event: OperationEvent) -> Named {
    (event.event.clone(), Data::Operation(event))
}

pub(super) fn scan_event(event: ScanEvent) -> Named {
    (event.event.clone(), Data::Scan(event))
}

pub(super) fn obex_event(event: ObexEvent) -> Named {
    (event.event.clone(), Data::Obex(event))
}

/// `name` is `subscribed` or `changed`; a state that is none has a name of its own.
pub(super) fn snapshot_event(state: Published<SharedSnapshot>, name: &'static str) -> Named {
    if let SharedSnapshot::Loading = state.value {
        return (events::LOADING.into(), Data::Loading(state.watermark));
    }
    match state.answer() {
        Ok(StateReply { snapshot, state }) => {
            (name.into(), Data::Snapshot(StateData { snapshot, state }))
        }
        Err(refusal) => (
            events::UNAVAILABLE.into(),
            Data::Unavailable(state.watermark, refusal.error),
        ),
    }
}

pub(super) fn audio_event(state: Published<SharedAudio>, name: &'static str) -> Named {
    let watermark = state.watermark;
    match state.value {
        Ok(audio_devices) => {
            let data = AudioData {
                audio_devices,
                state: watermark,
            };
            (name.into(), Data::Audio(data))
        }
        Err(error) => (
            events::UNAVAILABLE.into(),
            Data::Unavailable(watermark, error),
        ),
    }
}

/// `None` is an event that this subscriber is not told.
pub(super) fn broadcast_event<T>(
    update: BroadcastEvent<T>,
    read: impl Fn(T) -> Option<Named>,
) -> Option<Named> {
    match update {
        BroadcastEvent::Item(event) => read(event),
        // Explicit loss, not a sequence after owner filtering.
        BroadcastEvent::Lagged(skipped) => {
            Some((events::GAP.into(), Data::Gap(Gap::lagged(skipped))))
        }
    }
}

async fn forward_events<T: Clone>(
    subscriber: Subscriber,
    receiver: broadcast::Receiver<T>,
    read: impl Fn(T) -> Option<Named>,
) {
    let (read, to) = (&read, &subscriber);
    forward_broadcast(receiver, move |update| async move {
        if let BroadcastEvent::Lagged(skipped) = &update {
            tracing::warn!(subscription_id = %to.id, stream = to.stream, skipped, "subscription events were dropped");
        }
        if let Some(event) = broadcast_event(update, read) {
            to.tell(event).await;
        }
    })
    .await;
    tracing::warn!(subscription_id = %subscriber.id, stream = subscriber.stream, "subscription event source closed");
}

async fn forward_state<T: Clone>(
    subscriber: Subscriber,
    receiver: watch::Receiver<T>,
    read: fn(T, &'static str) -> Named,
) {
    forward_watch(receiver, |state, phase| {
        let name = match phase {
            WatchPhase::Initial => events::SUBSCRIBED,
            WatchPhase::Changed => events::CHANGED,
        };
        subscriber.tell(read(state, name))
    })
    .await;
}

/// One stream of one subscription.
struct Subscriber {
    target: Target,
    id: String,
    stream: &'static str,
}

impl Subscriber {
    async fn tell(&self, (name, data): Named) {
        let event = Event::new(self.stream, &name, &self.id, data);
        let result: anyhow::Result<()> = match &self.target {
            Target::Bus(emitter) => {
                BluetoothDaemon::event(emitter, self.stream, &event.into_bus_text())
                    .await
                    .map_err(Into::into)
            }
            Target::Socket(session) => session.emit(self.stream, event.into_value()).await,
        };
        if let Err(error) = result {
            tracing::warn!(%error, stream = self.stream, subscription_id = %self.id, "could not emit subscription event");
        }
    }
}

/// Offline witnesses use the same captured state and serializers as both ingress paths.
/// Only generated epoch identities are normalized; no alternate fixture wire model.
pub(super) fn snapshot_ordering_fixture() -> Value {
    fn event(stream: &str, (name, data): Named) -> Value {
        Event::new(stream, &name, "ordering-subscription", data).into_value()
    }
    let (sender, _) = watch::channel(Published::new(SharedSnapshot::Loading));
    let mut records = serde_json::Map::new();
    let mut capture = |name: &str, read: &str| {
        let mut state = sender.borrow().clone();
        state.watermark.epoch = "fixture-radio".into();
        records.insert(read.into(), answer(state.answer().map(Into::into)));
        let told = event(stream::CHANGED, snapshot_event(state, events::CHANGED));
        records.insert(name.into(), told);
    };
    capture("loading", "loading_read");
    Published::update(
        &sender,
        SharedSnapshot::Available(Arc::new(Snapshot::default())),
    );
    capture("baseline", "old_read");
    let mut next = Snapshot::default();
    next.radio.powered = true;
    Published::update(&sender, SharedSnapshot::Available(Arc::new(next)));
    capture("changed", "latest_read");
    Published::update(
        &sender,
        SharedSnapshot::Unavailable(Arc::new("Unavailable".into())),
    );
    capture("unavailable", "unavailable_read");
    let mut audio: Published<SharedAudio> = Published::new(Ok(Vec::new()));
    audio.watermark.epoch = "fixture-audio".into();
    records.insert("audio_read".into(), answer(audio.answer().map(Into::into)));
    records.insert(
        "audio_event".into(),
        event(stream::AUDIO, audio_event(audio, events::SUBSCRIBED)),
    );
    json!(records)
}
