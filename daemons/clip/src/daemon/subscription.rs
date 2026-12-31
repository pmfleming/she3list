use std::{sync::Arc, time::Duration};

use clip_api::{
    STREAMS,
    events::{Data, HistoryChange},
    replies::{self, ErrorCode, Reply, Subscribed, Subscription},
    stream,
};
use shelllist_daemon_core::{ApiError as EnvelopeError, wire::Gap};
use shelllist_daemon_tokio::{BroadcastEvent, EventEmitter, forward_broadcast};
use tokio::sync::broadcast::error::RecvError;

use crate::{
    actions::ApiError,
    api::{ApiService, LifecycleEvent},
};

use super::{ClipDaemon, emit_event};

/// Used only for backends that cannot signal changes (test fakes).
const HISTORY_POLL_INTERVAL: Duration = Duration::from_millis(100);
/// Safety net for a storage worker that dies without completing a write.
const HISTORY_HEARTBEAT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy)]
struct RequestedStreams {
    history: bool,
    current: bool,
    lifecycle: bool,
}

struct SubscriptionTask {
    destination: EventEmitter<'static>,
    api_service: Arc<ApiService>,
    history_events: Option<tokio::sync::broadcast::Receiver<HistoryUpdate>>,
    lifecycle_events: Option<tokio::sync::broadcast::Receiver<LifecycleEvent>>,
    id: String,
    streams: Vec<String>,
    requested: RequestedStreams,
    owner: String,
}

#[derive(Default)]
struct HistoryState {
    previous: Option<HistoryChange>,
    unavailable: bool,
}

#[derive(Clone)]
pub(super) enum HistoryUpdate {
    Changed(HistoryChange),
    Unavailable(ApiError),
}

impl RequestedStreams {
    fn parse(streams: &[String]) -> Option<Self> {
        if streams.is_empty()
            || streams
                .iter()
                .any(|requested| !STREAMS.contains(&requested.as_str()))
        {
            return None;
        }
        let wants = |target| streams.iter().any(|stream| stream == target);
        Some(Self {
            history: wants(stream::HISTORY),
            current: wants(stream::CURRENT),
            lifecycle: wants(stream::OPERATION) || wants(stream::CAPTURE) || wants(stream::SESSION),
        })
    }

    const fn watches_clipboard(self) -> bool {
        self.history || self.current
    }
}

impl SubscriptionTask {
    async fn run(mut self) {
        // Register receivers before acknowledging the subscription. Each history
        // subscriber also gets its own fresh baseline, even if polling is active.
        let history = self.history_events.take().map(|events| {
            receive_history(
                &self.destination,
                events,
                &self.api_service,
                &self.id,
                self.requested,
            )
        });
        let lifecycle_events = self.lifecycle_events.take();
        let lifecycle = lifecycle_events.map(|events| self.receive_lifecycle(events));
        for stream in &self.streams {
            emit_event(
                &self.destination,
                stream,
                "subscribed",
                &self.id,
                Data::Subscribed,
            )
            .await;
        }
        tokio::select! {
            () = await_optional(history) => {}
            () = await_optional(lifecycle) => {}
        }
        tracing::debug!(subscription_id = %self.id, "clipboard subscription ended");
    }
}

async fn await_optional<F>(task: Option<F>)
where
    F: std::future::Future<Output = ()>,
{
    match task {
        Some(task) => task.await,
        None => std::future::pending().await,
    }
}

impl HistoryState {
    fn update(&mut self, result: Result<HistoryChange, ApiError>) -> Option<HistoryUpdate> {
        match result {
            Ok(observation) =>
            // Repeated polls need no owned copy; recovery still emits even
            // when the content token matches the last healthy observation.
            {
                (std::mem::replace(&mut self.unavailable, false)
                    || self.previous.as_ref() != Some(&observation))
                .then(|| {
                    self.previous = Some(observation.clone());
                    HistoryUpdate::Changed(observation)
                })
            }
            Err(error) if !std::mem::replace(&mut self.unavailable, true) => {
                Some(HistoryUpdate::Unavailable(error))
            }
            Err(_) => None,
        }
    }
}

pub(super) async fn start(
    daemon: &ClipDaemon,
    streams: Vec<String>,
    owner: String,
    destination: EventEmitter<'static>,
    stop: impl std::future::Future<Output = ()> + Send + 'static,
) -> String {
    let Some(requested) = RequestedStreams::parse(&streams) else {
        return replies::error(
            ErrorCode::UnsupportedStream,
            "Subscription contains no supported clip-api streams",
        )
        .to_string();
    };
    let id = daemon.subscriptions.next_id("subscription");
    let response = replies::success(Reply::Subscribed(Subscribed {
        subscription: Subscription {
            id: id.clone(),
            streams: streams.clone(),
        },
    }));
    let task = SubscriptionTask {
        destination,
        api_service: Arc::clone(&daemon.api),
        // Establish receivers before spawning or acknowledging; pre-ack events
        // remain bounded and correlated by the shared output actor.
        history_events: requested
            .watches_clipboard()
            .then(|| daemon.history_events.subscribe()),
        lifecycle_events: requested.lifecycle.then(|| daemon.api.lifecycle_events()),
        id: id.clone(),
        streams,
        requested,
        owner: owner.to_string(),
    };
    if let Err(error) = daemon
        .subscriptions
        .spawn_until(id.clone(), Some(owner), stop, task.run())
    {
        return replies::error(ErrorCode::SubscriptionUnavailable, error.to_string()).to_string();
    }
    tracing::debug!(subscription_id = %id, "clipboard subscription started");
    response.to_string()
}

pub(super) async fn observe_history(
    api_service: Arc<ApiService>,
    events: tokio::sync::broadcast::Sender<HistoryUpdate>,
) {
    let mut state = HistoryState::default();
    // The daemon is the only writer, so storage tells us when the revision may
    // have changed; an idle history costs no queries.
    let mut changes = api_service.history_changes();
    let mut open = true;
    loop {
        match changes.as_mut() {
            Some(changes) if open => {
                let changed = tokio::time::timeout(HISTORY_HEARTBEAT, changes.changed()).await;
                open = !matches!(changed, Ok(Err(_)));
            }
            Some(_) => tokio::time::sleep(HISTORY_HEARTBEAT).await,
            None => tokio::time::sleep(HISTORY_POLL_INTERVAL).await,
        }
        observe_history_tick(&api_service, &events, &mut state).await;
    }
}

async fn observe_history_tick(
    api_service: &ApiService,
    events: &tokio::sync::broadcast::Sender<HistoryUpdate>,
    state: &mut HistoryState,
) {
    if events.receiver_count() == 0 {
        *state = HistoryState::default();
        return;
    }
    let Some(update) = state.update(api_service.history_observation().await) else {
        return;
    };
    let _ = events.send(update);
}

async fn receive_history(
    emitter: &EventEmitter<'_>,
    mut events: tokio::sync::broadcast::Receiver<HistoryUpdate>,
    api_service: &ApiService,
    subscription_id: &str,
    requested: RequestedStreams,
) {
    let initial = match api_service.history_observation().await {
        Ok(mut observation) => {
            observation.reason = Some("initial".into());
            HistoryUpdate::Changed(observation)
        }
        Err(error) => HistoryUpdate::Unavailable(error),
    };
    emit_update(emitter, subscription_id, requested, initial).await;
    loop {
        match events.recv().await {
            Ok(update) => emit_update(emitter, subscription_id, requested, update).await,
            Err(RecvError::Lagged(skipped)) => {
                tracing::warn!(%subscription_id, skipped, "clipboard history events lagged");
                emit_update(
                    emitter,
                    subscription_id,
                    requested,
                    HistoryUpdate::Changed(HistoryChange::lagged(skipped)),
                )
                .await;
            }
            Err(RecvError::Closed) => return,
        }
    }
}

impl SubscriptionTask {
    async fn receive_lifecycle(&self, events: tokio::sync::broadcast::Receiver<LifecycleEvent>) {
        forward_broadcast(events, move |update| async move {
            match update {
                BroadcastEvent::Item(update) => self.emit(update).await,
                BroadcastEvent::Lagged(skipped) => self.emit_lag(skipped).await,
            }
        })
        .await;
    }

    async fn emit(&self, update: LifecycleEvent) {
        if !update.visible_to(Some(&self.owner))
            || !self.streams.iter().any(|stream| stream == update.stream)
        {
            return;
        }
        emit_event(
            &self.destination,
            update.stream,
            &update.event,
            &self.id,
            update.data,
        )
        .await;
    }

    async fn emit_lag(&self, skipped: u64) {
        tracing::warn!(subscription_id = %self.id, skipped, "clipboard lifecycle events lagged");
        for (stream, event) in self.streams.iter().filter_map(|stream| lag_event(stream)) {
            emit_event(
                &self.destination,
                stream,
                event,
                &self.id,
                Data::Gap(Gap::lagged(skipped)),
            )
            .await;
        }
    }
}

fn lag_event(stream: &str) -> Option<(&str, &'static str)> {
    matches!(
        stream,
        stream::OPERATION | stream::CAPTURE | stream::SESSION
    )
    .then_some((stream, "gap"))
}

async fn emit_update(
    emitter: &EventEmitter<'_>,
    subscription_id: &str,
    requested: RequestedStreams,
    update: HistoryUpdate,
) {
    let (events, data) = match update {
        HistoryUpdate::Changed(data) => (("reset", "changed"), Data::History(data)),
        HistoryUpdate::Unavailable(error) => {
            let error = EnvelopeError::new(error.code.as_str(), error.message);
            (("unavailable", "unavailable"), Data::Unavailable(error))
        }
    };
    emit_requested(emitter, subscription_id, requested, events, data).await;
}

async fn emit_requested(
    emitter: &EventEmitter<'_>,
    subscription_id: &str,
    requested: RequestedStreams,
    events: (&str, &str),
    data: Data,
) {
    for (enabled, stream, event) in [
        (requested.history, stream::HISTORY, events.0),
        (requested.current, stream::CURRENT, events.1),
    ] {
        if enabled {
            emit_event(emitter, stream, event, subscription_id, data.clone()).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{HistoryState, HistoryUpdate};
    use crate::actions::ApiError;
    use clip_api::{events::HistoryChange, model::Seal, replies::ErrorCode};

    #[test]
    fn history_state_emits_initial_changes_outages_and_recovery_once() {
        let mut state = HistoryState::default();
        for (token, expected) in [
            (Some(1), "changed:1"),
            (Some(1), "quiet"),
            (None, "backend-unavailable"),
            (None, "quiet"),
            (Some(1), "changed:1"),
            (Some(1), "quiet"),
            (Some(2), "changed:2"),
            (None, "backend-unavailable"),
            (None, "quiet"),
            (Some(2), "changed:2"),
            (Some(2), "quiet"),
        ] {
            let input = token
                .map(|token: u64| {
                    HistoryChange::observed(
                        token.to_string(),
                        Seal {
                            epoch: "epoch".into(),
                            revision: token,
                        },
                    )
                })
                .ok_or_else(|| ApiError::new(ErrorCode::BackendUnavailable, "History unavailable"));
            let actual = state.update(input).map(|update| match update {
                HistoryUpdate::Changed(change) => {
                    format!("changed:{}", change.history_revision.unwrap())
                }
                HistoryUpdate::Unavailable(error) => error.code.as_str().into(),
            });
            assert_eq!(actual.as_deref().unwrap_or("quiet"), expected);
        }
    }
}
