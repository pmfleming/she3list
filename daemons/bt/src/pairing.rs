use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, bail};
use bluer::{
    Address,
    agent::{
        Agent, AuthorizeService, DisplayPasskey, DisplayPinCode, ReqError, ReqResult,
        RequestAuthorization, RequestConfirmation, RequestPasskey, RequestPinCode,
    },
};
use bt_api::{
    params::PairingAnswer,
    requests::{PairingEvent, event, pairing},
};
use tokio::sync::{broadcast, oneshot};

use crate::identity::DeviceIdentityRegistry;

const PROMPT_TIMEOUT: Duration = Duration::from_secs(60);

/// The last event of a prompt. It needs no answer and holds no secret.
fn ended(prompt: PairingEvent, event: &'static str, reason: &'static str) -> PairingEvent {
    PairingEvent {
        event: event.into(),
        response_required: false,
        value: None,
        service: None,
        reason: Some(reason.into()),
        timeout_ms: 0,
        ..prompt
    }
}

enum PendingResponse {
    Pin(oneshot::Sender<ReqResult<String>>),
    Passkey(oneshot::Sender<ReqResult<u32>>),
    Unit(oneshot::Sender<ReqResult<()>>),
}

impl PendingResponse {
    fn validate(&self, value: &str) -> Result<()> {
        match self {
            Self::Pin(_) => pin_value(value).map(drop),
            Self::Passkey(_) => passkey_value(value).map(drop),
            Self::Unit(_) => Ok(()),
        }
    }

    fn finish(self, error: ReqError) {
        match self {
            Self::Pin(sender) => drop(sender.send(Err(error))),
            Self::Passkey(sender) => drop(sender.send(Err(error))),
            Self::Unit(sender) => drop(sender.send(Err(error))),
        }
    }

    fn accept(self, value: &str) -> Result<()> {
        match self {
            Self::Pin(sender) => send_response(sender, Ok(pin_value(value)?.to_owned())),
            Self::Passkey(sender) => send_response(sender, Ok(passkey_value(value)?)),
            Self::Unit(sender) => send_response(sender, Ok(())),
        }
    }
}

fn send_response<T>(sender: oneshot::Sender<ReqResult<T>>, response: ReqResult<T>) -> Result<()> {
    sender
        .send(response)
        .map_err(|_| anyhow::anyhow!("pairing request was cancelled"))
}

fn pin_value(value: &str) -> Result<&str> {
    if value.is_empty() || value.chars().count() > 16 {
        bail!("PIN must contain 1 to 16 characters");
    }
    Ok(value)
}

fn passkey_value(value: &str) -> Result<u32> {
    if value.is_empty() || value.len() > 6 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        bail!("passkey must contain 1 to 6 digits");
    }
    value.parse().context("parse pairing passkey")
}

struct PendingRequest {
    response: PendingResponse,
    event: PairingEvent,
}

struct RequestGuard {
    broker: Arc<PairingBroker>,
    request_id: Option<String>,
}

impl RequestGuard {
    fn new(broker: Arc<PairingBroker>, request_id: String) -> Self {
        Self {
            broker,
            request_id: Some(request_id),
        }
    }

    fn disarm(&mut self) {
        self.request_id = None;
    }
}

impl Drop for RequestGuard {
    fn drop(&mut self) {
        // BlueR reports Agent1.Cancel by dropping the callback future.
        if let Some(request_id) = self.request_id.take() {
            self.broker.cancel_pending(&request_id, "bluez-cancelled");
        }
    }
}

/// Coordinates BlueZ agent prompts, bounded response deadlines and cancellation.
pub struct PairingBroker {
    sequence: AtomicU64,
    // Synchronous so a dropped callback can remove its prompt in Drop without a race.
    pending: Mutex<HashMap<String, PendingRequest>>,
    displays: Mutex<HashMap<String, PairingEvent>>,
    events: broadcast::Sender<PairingEvent>,
    identities: Arc<DeviceIdentityRegistry>,
    prompt_timeout: Duration,
    tasks: crate::task::TaskGroup,
    /// Set before the prompts are cancelled, and looked at with the lock on them held.
    closed: AtomicBool,
}

impl PairingBroker {
    pub fn new(identities: Arc<DeviceIdentityRegistry>) -> Arc<Self> {
        Self::with_timeout(identities, PROMPT_TIMEOUT)
    }

    fn with_timeout(
        identities: Arc<DeviceIdentityRegistry>,
        prompt_timeout: Duration,
    ) -> Arc<Self> {
        let (events, _) = broadcast::channel(32);
        Arc::new(Self {
            sequence: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            displays: Mutex::new(HashMap::new()),
            events,
            identities,
            prompt_timeout,
            tasks: crate::task::TaskGroup::default(),
            closed: AtomicBool::new(false),
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<PairingEvent> {
        self.events.subscribe()
    }

    pub fn pending_events(&self) -> Vec<PairingEvent> {
        let mut events: Vec<_> = self
            .pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .values()
            .map(|request| request.event.clone())
            .collect();
        events.extend(
            self.displays
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .values()
                .cloned(),
        );
        events.sort_by(|a, b| a.request_id.cmp(&b.request_id));
        events
    }

    pub(crate) fn cancel_all(&self, reason: &'static str) {
        let requests = std::mem::take(&mut *self.pending.lock().unwrap_or_else(|p| p.into_inner()));
        let displays =
            std::mem::take(&mut *self.displays.lock().unwrap_or_else(|p| p.into_inner()));
        for request in requests.into_values() {
            request.response.finish(ReqError::Canceled);
            self.emit(ended(request.event, event::CANCELLED, reason));
        }
        for display in displays.into_values() {
            self.emit(ended(display, event::CANCELLED, reason));
        }
    }

    /// From now on every prompt is refused.
    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    /// Tells BlueZ that nobody will answer, and forgets the deadlines of the prompts. Those
    /// that still come are refused.
    pub(crate) async fn shutdown(&self) {
        self.close();
        self.cancel_all("bluez-unavailable");
        self.tasks.shutdown().await;
    }

    pub fn device_key(&self, adapter: &str, address: Address) -> String {
        self.identities.device_key(adapter, address)
    }

    pub fn agent(self: &Arc<Self>) -> Agent {
        Agent {
            request_default: false,
            request_pin_code: Some(callback_pin(Arc::clone(self))),
            display_pin_code: Some(callback_display_pin(Arc::clone(self))),
            request_passkey: Some(callback_passkey(Arc::clone(self))),
            display_passkey: Some(callback_display_passkey(Arc::clone(self))),
            request_confirmation: Some(callback_confirmation(Arc::clone(self))),
            request_authorization: Some(callback_authorization(Arc::clone(self))),
            authorize_service: Some(callback_service(Arc::clone(self))),
            ..Default::default()
        }
    }

    /// # Errors
    /// Why the answer was not taken. Then the prompt still waits, if it was there.
    pub fn respond(&self, answer: &PairingAnswer) -> Result<bool> {
        let PairingAnswer {
            request_id, accept, ..
        } = answer;
        let (accept, value) = (*accept, answer.value.as_deref().unwrap_or_default());
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let request = pending
            .get(request_id)
            .context("pairing request is no longer pending")?;
        if accept {
            request.response.validate(value)?;
        }
        tracing::info!(%request_id, accept, kind = %request.event.kind, device_key = %request.event.device_key, "pairing response received");
        let request = pending
            .remove(request_id)
            .context("pairing request is no longer pending")?;
        drop(pending);
        if accept {
            request.response.accept(value)?;
        } else {
            request.response.finish(ReqError::Rejected);
        }
        let reason = if accept { "accepted" } else { "rejected" };
        self.emit(ended(request.event, event::ANSWERED, reason));
        Ok(accept)
    }

    async fn request_input<T>(
        self: &Arc<Self>,
        kind: &'static str,
        adapter: String,
        device: Address,
        pending: impl FnOnce(oneshot::Sender<ReqResult<T>>) -> PendingResponse,
    ) -> ReqResult<T> {
        self.request_value(kind, adapter, device, None, None, pending)
            .await
    }

    async fn request_value<T>(
        self: &Arc<Self>,
        kind: &'static str,
        adapter: String,
        device: Address,
        value: Option<String>,
        service: Option<String>,
        pending: impl FnOnce(oneshot::Sender<ReqResult<T>>) -> PendingResponse,
    ) -> ReqResult<T> {
        let (sender, receiver) = oneshot::channel();
        let id = self.insert_request(kind, &adapter, device, pending(sender), value, service);
        self.wait_for_response(id.ok_or(ReqError::Canceled)?, receiver)
            .await
    }

    /// Nothing if nobody would answer any more.
    fn insert_request(
        self: &Arc<Self>,
        kind: &'static str,
        adapter: &str,
        device: Address,
        pending: PendingResponse,
        value: Option<String>,
        service: Option<String>,
    ) -> Option<String> {
        let id = format!("pairing-{}", self.sequence.fetch_add(1, Ordering::Relaxed));
        let event = PairingEvent {
            event: event::REQUESTED.into(),
            request_id: id.clone(),
            kind: kind.into(),
            device_key: self.identities.device_key(adapter, device),
            response_required: true,
            value,
            entered: None,
            service,
            reason: None,
            timeout_ms: self.prompt_timeout.as_millis() as u64,
        };
        tracing::info!(request_id = %id, %kind, device_key = %event.device_key, timeout_ms = event.timeout_ms, "pairing request started");
        let request = PendingRequest {
            response: pending,
            event: event.clone(),
        };
        {
            let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
            if self.closed.load(Ordering::SeqCst) {
                return None;
            }
            pending.insert(id.clone(), request);
        }
        self.emit(event);
        self.schedule_timeout(id.clone());
        Some(id)
    }

    /// A passkey question nobody answers; dropping the future takes it back.
    #[cfg(test)]
    pub(crate) fn pretend_asked(self: &Arc<Self>) -> impl Future<Output = ReqResult<u32>> {
        let (sender, receiver) = oneshot::channel();
        let pending = PendingResponse::Passkey(sender);
        let id = self.insert_request("passkey", "hci0", Address::any(), pending, None, None);
        self.wait_for_response(id.unwrap(), receiver)
    }

    async fn wait_for_response<T>(
        self: &Arc<Self>,
        request_id: String,
        receiver: oneshot::Receiver<ReqResult<T>>,
    ) -> ReqResult<T> {
        let mut guard = RequestGuard::new(Arc::clone(self), request_id);
        let result = match receiver.await {
            Ok(result) => result,
            Err(_) => Err(ReqError::Canceled),
        };
        guard.disarm();
        result
    }

    fn cancel_pending(&self, request_id: &str, reason: &'static str) {
        let request = self
            .pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(request_id);
        if let Some(request) = request {
            tracing::warn!(%request_id, kind = %request.event.kind, device_key = %request.event.device_key, %reason, "pairing request cancelled");
            request.response.finish(ReqError::Canceled);
            self.emit(ended(request.event, event::CANCELLED, reason));
        }
    }

    fn schedule_timeout(self: &Arc<Self>, request_id: String) {
        let broker = Arc::clone(self);
        self.tasks.spawn("pairing-timeout", async move {
            tokio::time::sleep(broker.prompt_timeout).await;
            broker.cancel_pending(&request_id, "timeout");
        });
    }

    fn display(
        &self,
        kind: &'static str,
        adapter: &str,
        device: Address,
        value: String,
        entered: Option<u16>,
    ) -> Option<String> {
        let id = format!(
            "pairing-display-{}",
            self.sequence.fetch_add(1, Ordering::Relaxed)
        );
        let device_key = self.identities.device_key(adapter, device);
        tracing::info!(request_id = %id, %kind, %device_key, "pairing display started");
        let event = PairingEvent {
            event: event::DISPLAY.into(),
            request_id: id.clone(),
            kind: kind.into(),
            device_key,
            response_required: false,
            value: Some(value),
            entered,
            service: None,
            reason: None,
            timeout_ms: 0,
        };
        let mut displays = self.displays.lock().unwrap_or_else(|p| p.into_inner());
        if self.closed.load(Ordering::SeqCst) {
            return None;
        }
        displays.retain(|_, old| old.device_key != event.device_key || old.kind != event.kind);
        displays.insert(id.clone(), event.clone());
        drop(displays);
        self.emit(event);
        Some(id)
    }

    fn cancelled(
        &self,
        request_id: String,
        kind: &'static str,
        adapter: &str,
        device: Address,
        reason: &'static str,
    ) {
        self.displays
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&request_id);
        tracing::warn!(%request_id, %kind, %reason, "pairing interaction cancelled");
        self.emit(PairingEvent {
            event: event::CANCELLED.into(),
            request_id,
            kind: kind.into(),
            device_key: self.identities.device_key(adapter, device),
            response_required: false,
            value: None,
            entered: None,
            service: None,
            reason: Some(reason.into()),
            timeout_ms: 0,
        });
    }

    fn emit(&self, event: PairingEvent) {
        let _ = self.events.send(event);
    }
}

macro_rules! pairing_callbacks {
    ($($name:ident($request_type:ty) -> $callback_type:ty |$broker:ident, $request:ident| $body:expr;)*) => {
        $(fn $name($broker: Arc<PairingBroker>) -> $callback_type {
            Box::new(move |$request: $request_type| {
                let $broker = Arc::clone(&$broker);
                Box::pin(async move { $body })
            })
        })*
    };
}

pairing_callbacks! {
    callback_pin(RequestPinCode) -> bluer::agent::RequestPinCodeFn |broker, request|
        broker.request_input(pairing::PIN_CODE, request.adapter, request.device, PendingResponse::Pin).await;
    callback_passkey(RequestPasskey) -> bluer::agent::RequestPasskeyFn |broker, request|
        broker.request_input(pairing::PASSKEY, request.adapter, request.device, PendingResponse::Passkey).await;
    callback_confirmation(RequestConfirmation) -> bluer::agent::RequestConfirmationFn |broker, request|
        broker.request_value(pairing::CONFIRMATION, request.adapter, request.device,
            Some(format!("{:06}", request.passkey)), None, PendingResponse::Unit).await;
    callback_authorization(RequestAuthorization) -> bluer::agent::RequestAuthorizationFn |broker, request|
        broker.request_value(pairing::AUTHORIZATION, request.adapter, request.device,
            None, None, PendingResponse::Unit).await;
    callback_service(AuthorizeService) -> bluer::agent::AuthorizeServiceFn |broker, request|
        broker.request_value(pairing::SERVICE_AUTHORIZATION, request.adapter, request.device,
            None, Some(request.service.to_string()), PendingResponse::Unit).await;
    callback_display_pin(DisplayPinCode) -> bluer::agent::DisplayPinCodeFn |broker, request|
        begin_display(broker, pairing::DISPLAY_PIN, request.adapter, request.device,
            (request.pincode, None), request.cancel);
    callback_display_passkey(DisplayPasskey) -> bluer::agent::DisplayPasskeyFn |broker, request|
        begin_display(broker, pairing::DISPLAY_PASSKEY, request.adapter, request.device,
            (format!("{:06}", request.passkey), Some(request.entered)), request.cancel);
}

fn begin_display(
    broker: Arc<PairingBroker>,
    kind: &'static str,
    adapter: String,
    device: Address,
    value: (String, Option<u16>),
    cancel: oneshot::Receiver<()>,
) -> ReqResult<()> {
    let id = broker
        .display(kind, &adapter, device, value.0, value.1)
        .ok_or(ReqError::Canceled)?;
    let ended = Arc::clone(&broker);
    broker.tasks.spawn("pairing-display", async move {
        let _ = cancel.await;
        ended.cancelled(id, kind, &adapter, device, "cancelled");
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use bt_api::params::PairingAnswer;

    use crate::identity::DeviceIdentityRegistry;

    use std::{sync::Arc, time::Duration};

    use bluer::agent::{ReqError, ReqResult};
    use tokio::{sync::broadcast, task::JoinHandle};

    use super::{PairingBroker, PairingEvent, PendingResponse};

    fn yes(event: &PairingEvent, value: Option<&str>) -> PairingAnswer {
        PairingAnswer {
            request_id: event.request_id.clone(),
            accept: true,
            value: value.map(str::to_owned),
        }
    }

    fn confirmation_request(
        broker: &Arc<PairingBroker>,
        value: Option<String>,
    ) -> (broadcast::Receiver<PairingEvent>, JoinHandle<ReqResult<()>>) {
        let events = broker.subscribe();
        let request_broker = Arc::clone(broker);
        let address = "AA:BB:CC:DD:EE:FF".parse().unwrap();
        let request = tokio::spawn(async move {
            request_broker
                .request_value(
                    "confirmation",
                    "hci0".into(),
                    address,
                    value,
                    None,
                    PendingResponse::Unit,
                )
                .await
        });
        (events, request)
    }

    #[tokio::test]
    async fn display_progress_replaces_old_prompts_and_cancellation_clears_secrets() {
        for (kind, progress) in [
            ("display-pin", [None, None]),
            ("display-passkey", [Some(1), Some(2)]),
        ] {
            let broker = PairingBroker::new(DeviceIdentityRegistry::in_memory());
            let mut events = broker.subscribe();
            let mut cancellations = Vec::new();
            for entered in progress {
                let (cancel, cancelled) = tokio::sync::oneshot::channel();
                super::begin_display(
                    Arc::clone(&broker),
                    kind,
                    "hci0".into(),
                    bluer::Address::default(),
                    ("000123".into(), entered),
                    cancelled,
                )
                .unwrap();
                let display = events.recv().await.unwrap();
                assert_eq!(display.kind, kind);
                assert_eq!(display.value.as_deref(), Some("000123"));
                assert_eq!(display.entered, entered);
                assert!(!display.response_required);
                cancellations.push((cancel, display.request_id));
            }
            let current = broker.pending_events();
            assert_eq!(current.len(), 1);
            assert_eq!(current[0].request_id, cancellations[1].1);
            assert_eq!(current[0].entered, progress[1]);
            for (index, (cancel, id)) in cancellations.into_iter().enumerate() {
                cancel.send(()).unwrap();
                let terminal = tokio::time::timeout(Duration::from_secs(1), events.recv())
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(terminal.event, "cancelled");
                assert_eq!(terminal.request_id, id);
                assert!(terminal.value.is_none() && terminal.entered.is_none());
                assert_eq!(broker.pending_events().len(), 1 - index);
            }
        }
    }

    #[tokio::test]
    async fn prompt_responses_preserve_identity_validate_passkeys_and_answer_bluez() {
        for invalid in [String::new(), "1".repeat(17)] {
            assert!(super::pin_value(&invalid).is_err());
        }
        let unicode = "é".repeat(16);
        assert_eq!(super::pin_value(&unicode).unwrap(), unicode);
        let identities = DeviceIdentityRegistry::in_memory();
        let expected_key = identities.device_key("hci0", "AA:BB:CC:DD:EE:FF".parse().unwrap());
        let broker = PairingBroker::new(identities);
        let (mut events, request) = confirmation_request(&broker, Some("123456".into()));
        let event = events.recv().await.unwrap();
        assert_eq!(event.kind, "confirmation");
        assert_eq!(event.value.as_deref(), Some("123456"));
        assert_eq!(event.device_key, expected_key);
        assert!(!event.device_key.contains("AA:BB"));
        broker.respond(&yes(&event, None)).unwrap();
        assert_eq!(request.await.unwrap(), Ok(()));
        let mut events = broker.subscribe();
        let request_broker = broker.clone();
        let address = "AA:BB:CC:DD:EE:FF".parse().unwrap();
        let request = tokio::spawn(async move {
            request_broker
                .request_input("passkey", "hci0".into(), address, PendingResponse::Passkey)
                .await
        });
        let event = events.recv().await.unwrap();
        let result = broker.respond(&yes(&event, Some("12x")));
        assert!(result.is_err());
        assert!(!request.is_finished());
        assert_eq!(broker.pending_events()[0].request_id, event.request_id);
        broker.respond(&yes(&event, Some("000123"))).unwrap();
        assert_eq!(request.await.unwrap(), Ok(123));
    }

    /// BlueZ knows the agent for a moment longer than somebody would answer.
    #[tokio::test]
    async fn a_prompt_after_the_shutdown_is_refused_at_once() {
        let broker = PairingBroker::new(DeviceIdentityRegistry::in_memory());
        broker.shutdown().await;
        let (mut events, request) = confirmation_request(&broker, Some("123456".into()));
        let answer = tokio::time::timeout(Duration::from_secs(5), request).await;
        assert_eq!(answer.unwrap().unwrap(), Err(ReqError::Canceled));
        let shown = super::begin_display(
            Arc::clone(&broker),
            "display-pin",
            "hci0".into(),
            bluer::Address::default(),
            ("000123".into(), None),
            tokio::sync::oneshot::channel().1,
        );
        assert_eq!(shown, Err(ReqError::Canceled));
        assert!(broker.pending_events().is_empty());
        assert!(events.try_recv().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn interrupted_pairing_clears_secrets_emits_once_and_rejects_late_answers() {
        for reason in ["bluez-cancelled", "timeout", "bluez-unavailable"] {
            let broker = PairingBroker::with_timeout(
                DeviceIdentityRegistry::in_memory(),
                Duration::from_millis(10),
            );
            let (mut events, request) = confirmation_request(&broker, Some("123456".into()));
            let requested = events.recv().await.unwrap();
            let mut expected = vec![requested.request_id.clone()];
            if reason == "bluez-unavailable" {
                let display = broker.display(
                    "display-pin",
                    "hci0",
                    "AA:BB:CC:DD:EE:FF".parse().unwrap(),
                    "secret".into(),
                    None,
                );
                expected.push(display.unwrap());
                assert_eq!(events.recv().await.unwrap().event, "display");
                broker.cancel_all(reason);
            }
            if reason == "bluez-cancelled" {
                request.abort();
            }
            let mut terminal_ids = Vec::new();
            for _ in 0..expected.len() {
                let cancelled = tokio::time::timeout(Duration::from_secs(1), events.recv())
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(cancelled.event, "cancelled");
                assert_eq!(cancelled.reason.as_deref(), Some(reason));
                assert!(!cancelled.response_required);
                assert!(cancelled.value.is_none() && cancelled.entered.is_none());
                terminal_ids.push(cancelled.request_id);
            }
            expected.sort();
            terminal_ids.sort();
            assert_eq!(terminal_ids, expected);
            if reason == "bluez-cancelled" {
                assert!(request.await.unwrap_err().is_cancelled());
            } else {
                assert_eq!(request.await.unwrap(), Err(ReqError::Canceled));
            }
            assert!(broker.pending_events().is_empty());
            assert!(broker.respond(&yes(&requested, None)).is_err());
            broker.cancel_all("again");
            tokio::time::advance(Duration::from_secs(61)).await;
            tokio::task::yield_now().await;
            assert!(events.try_recv().is_err());
        }
    }
}
