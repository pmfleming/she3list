use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use bluer::{
    Address,
    agent::{
        Agent, AuthorizeService, DisplayPasskey, DisplayPinCode, ReqError, ReqResult,
        RequestAuthorization, RequestConfirmation, RequestPasskey, RequestPinCode,
    },
};
use bt_api::{
    params::PairingAnswer,
    refusals::NoRequest,
    requests::{Asks, EndedPrompt, Prompt, PromptEnd, Prompts},
};
use shelllist_daemon_core::{
    field_name,
    socket::{Answer, Refused, Rule, Secret},
};
use tokio::sync::{oneshot, watch};

use crate::{board::forget_old, identity::DeviceIdentityRegistry};

const PROMPT_TIMEOUT: Duration = Duration::from_secs(60);

/// The number in its bytes.
type Passkey = Secret<[u8; 4]>;

/// Who in BlueZ waits for an answer.
enum Waiting {
    Pin(oneshot::Sender<ReqResult<Secret<String>>>),
    Passkey(oneshot::Sender<ReqResult<Passkey>>),
    Unit(oneshot::Sender<ReqResult<()>>),
}

/// What an answer says, once it is found to fit.
enum Reply {
    Pin(Secret<String>),
    Passkey(Passkey),
    Unit,
}

impl Waiting {
    /// What to tell BlueZ.
    ///
    /// # Errors
    /// The rule that the answer breaks.
    fn reply(&self, value: Option<&Secret<String>>) -> Result<Reply, Rule> {
        let value = || value.map(Secret::reveal_secret).ok_or(Rule::Missing);
        match self {
            Self::Pin(_) => pin_value(value()?).map(Reply::Pin),
            Self::Passkey(_) => passkey_value(value()?).map(Reply::Passkey),
            Self::Unit(_) => Ok(Reply::Unit),
        }
    }

    /// Whoever asked may be gone. Then the prompt is ended by the guard of its callback.
    fn accept(self, reply: Reply) {
        match (self, reply) {
            (Self::Pin(asked), Reply::Pin(pin)) => drop(asked.send(Ok(pin))),
            (Self::Passkey(asked), Reply::Passkey(passkey)) => drop(asked.send(Ok(passkey))),
            (Self::Unit(asked), _) => drop(asked.send(Ok(()))),
            (asked, _) => asked.refuse(ReqError::Rejected),
        }
    }

    fn refuse(self, error: ReqError) {
        match self {
            Self::Pin(asked) => drop(asked.send(Err(error))),
            Self::Passkey(asked) => drop(asked.send(Err(error))),
            Self::Unit(asked) => drop(asked.send(Err(error))),
        }
    }
}

/// BlueZ counts bytes, and takes what is before a NUL for the whole.
fn pin_value(value: &str) -> Result<Secret<String>, Rule> {
    if !(1..=16).contains(&value.len()) {
        return Err(Rule::Length { least: 1, most: 16 });
    }
    if value.contains(char::is_control) {
        return Err(Rule::Form);
    }
    Ok(Secret::new(value.to_owned()))
}

fn passkey_value(value: &str) -> Result<Passkey, Rule> {
    if !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(Rule::Form);
    }
    match value.len() {
        1..=6 => match value.parse::<u32>() {
            Ok(number) => Ok(Secret::new(number.to_ne_bytes())),
            Err(_) => Err(Rule::Form),
        },
        _ => Err(Rule::Length { least: 1, most: 6 }),
    }
}

struct RequestGuard {
    broker: Arc<PairingBroker>,
    request_id: Option<String>,
}

impl RequestGuard {
    fn disarm(&mut self) {
        self.request_id = None;
    }
}

impl Drop for RequestGuard {
    fn drop(&mut self) {
        // BlueR reports Agent1.Cancel by dropping the callback future.
        if let Some(request_id) = self.request_id.take() {
            self.broker.end(&request_id, PromptEnd::CancelledByBluez);
        }
    }
}

/// Coordinates BlueZ agent prompts, bounded response deadlines and cancellation.
pub struct PairingBroker {
    sequence: AtomicU64,
    // Synchronous so a dropped callback can remove its prompt in Drop without a race.
    waiting: Mutex<Waits>,
    /// Changed only with `waiting` held.
    prompts: watch::Sender<Prompts>,
    identities: Arc<DeviceIdentityRegistry>,
    prompt_timeout: Duration,
    tasks: crate::task::TaskGroup,
}

#[derive(Default)]
struct Waits {
    /// By the open prompts that have something to answer.
    answers: HashMap<String, Waiting>,
    /// Nobody is asked any more.
    closed: bool,
}

impl PairingBroker {
    pub fn new(identities: Arc<DeviceIdentityRegistry>) -> Arc<Self> {
        Self::with_timeout(identities, PROMPT_TIMEOUT)
    }

    fn with_timeout(
        identities: Arc<DeviceIdentityRegistry>,
        prompt_timeout: Duration,
    ) -> Arc<Self> {
        Arc::new(Self {
            sequence: AtomicU64::new(1),
            waiting: Mutex::default(),
            prompts: watch::Sender::default(),
            identities,
            prompt_timeout,
            tasks: crate::task::TaskGroup::default(),
        })
    }

    fn waiting(&self) -> MutexGuard<'_, Waits> {
        self.waiting.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The prompts that are open, and how the last ones ended.
    pub fn watch(&self) -> watch::Receiver<Prompts> {
        self.prompts.subscribe()
    }

    pub fn prompts(&self) -> Prompts {
        self.prompts.borrow().clone()
    }

    pub(crate) fn cancel_all(&self, reason: PromptEnd) {
        let open = self.prompts().open;
        for prompt in open {
            self.end(&prompt.request_id, reason);
        }
    }

    /// From now on every prompt is refused.
    pub(crate) fn close(&self) {
        self.waiting().closed = true;
    }

    /// Tells BlueZ that nobody will answer, and forgets the deadlines of the prompts. Those
    /// that still come are refused.
    pub(crate) async fn shutdown(&self) {
        self.close();
        self.cancel_all(PromptEnd::BluezAway);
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
    pub fn respond(&self, answer: &PairingAnswer) -> Answer<(), NoRequest> {
        let PairingAnswer {
            request_id,
            accept,
            value,
        } = answer;
        let mut waits = self.waiting();
        let waiting = waits.answers.get(request_id);
        let waiting = waiting.ok_or(Refused::Said(NoRequest::NotKnown))?;
        let reply = accept.then(|| waiting.reply(value.as_ref())).transpose();
        let reply = reply.map_err(|rule| Refused::Invalid {
            field: field_name!("value"),
            rule,
        })?;
        tracing::info!(%request_id, accept, "pairing response received");
        let waiting = waits.answers.remove(request_id);
        let waiting = waiting.ok_or(Refused::Said(NoRequest::NotKnown))?;
        match reply {
            Some(reply) => {
                waiting.accept(reply);
                self.put_away(request_id, PromptEnd::Accepted);
            }
            None => {
                waiting.refuse(ReqError::Rejected);
                self.put_away(request_id, PromptEnd::Rejected);
            }
        }
        Ok(())
    }

    async fn ask<T>(
        self: &Arc<Self>,
        adapter: String,
        device: Address,
        asks: Asks,
        waiting: impl FnOnce(oneshot::Sender<ReqResult<T>>) -> Waiting,
    ) -> ReqResult<T> {
        let (sender, answer) = oneshot::channel();
        let id = self.open(&adapter, device, asks, Some(waiting(sender)));
        self.answer(id.ok_or(ReqError::Canceled)?, answer).await
    }

    /// Nothing if nobody would answer any more.
    fn open(
        self: &Arc<Self>,
        adapter: &str,
        device: Address,
        asks: Asks,
        waiting: Option<Waiting>,
    ) -> Option<String> {
        let number = self.sequence.fetch_add(1, Ordering::Relaxed);
        let request_id = format!("pairing-{number}");
        let device_key = self.identities.device_key(adapter, device);
        let (kind, shows) = (asks.kind(), waiting.is_none());
        let limit = u64::try_from(self.prompt_timeout.as_millis()).unwrap_or(u64::MAX);
        let prompt = Arc::new(Prompt {
            request_id: request_id.clone(),
            device_key,
            asks,
            timeout_ms: (!shows).then_some(limit),
        });
        let mut waits = self.waiting();
        if waits.closed {
            return None;
        }
        tracing::info!(%request_id, ?kind, device_key = %prompt.device_key, "pairing prompt opened");
        if let Some(waiting) = waiting {
            waits.answers.insert(request_id.clone(), waiting);
        }
        self.prompts.send_modify(|prompts| {
            // The next number takes the place of the one that was shown before.
            let old = prompts.open.iter().position(|old| {
                shows && old.device_key == prompt.device_key && old.asks.kind() == kind
            });
            if let Some(old) = old {
                end_at(prompts, old, PromptEnd::NotNeeded);
            }
            prompts.open.push(prompt);
        });
        drop(waits);
        if !shows {
            self.schedule_timeout(request_id.clone());
        }
        Some(request_id)
    }

    fn answer<T>(
        self: &Arc<Self>,
        request_id: String,
        answer: oneshot::Receiver<ReqResult<T>>,
    ) -> impl Future<Output = ReqResult<T>> + use<T> {
        let mut guard = RequestGuard {
            broker: Arc::clone(self),
            request_id: Some(request_id),
        };
        async move {
            let result = answer.await.unwrap_or(Err(ReqError::Canceled));
            guard.disarm();
            result
        }
    }

    /// Ends a prompt, unless it is over already. BlueZ hears that nobody answered.
    fn end(&self, request_id: &str, reason: PromptEnd) {
        let mut waits = self.waiting();
        if let Some(waiting) = waits.answers.remove(request_id) {
            waiting.refuse(ReqError::Canceled);
        }
        self.put_away(request_id, reason);
    }

    /// With `waiting` held.
    fn put_away(&self, request_id: &str, reason: PromptEnd) {
        self.prompts.send_if_modified(|prompts| {
            let place = prompts
                .open
                .iter()
                .position(|it| it.request_id == request_id);
            if let Some(place) = place {
                tracing::info!(%request_id, ?reason, "pairing prompt ended");
                end_at(prompts, place, reason);
            }
            place.is_some()
        });
    }

    fn schedule_timeout(self: &Arc<Self>, request_id: String) {
        let broker = Arc::clone(self);
        self.tasks.spawn("pairing-timeout", async move {
            tokio::time::sleep(broker.prompt_timeout).await;
            broker.end(&request_id, PromptEnd::TimedOut);
        });
    }

    /// Shows something until BlueZ says that it is not needed any more.
    fn show(
        self: &Arc<Self>,
        adapter: &str,
        device: Address,
        asks: Asks,
        cancel: oneshot::Receiver<()>,
    ) -> ReqResult<()> {
        let id = self.open(adapter, device, asks, None);
        let id = id.ok_or(ReqError::Canceled)?;
        let broker = Arc::clone(self);
        self.tasks.spawn("pairing-display", async move {
            let _ = cancel.await;
            broker.end(&id, PromptEnd::NotNeeded);
        });
        Ok(())
    }
}

/// Nothing of what it asked or showed is kept.
fn end_at(prompts: &mut Prompts, place: usize, reason: PromptEnd) {
    let prompt = prompts.open.remove(place);
    prompts.ended.push(EndedPrompt {
        request_id: prompt.request_id.clone(),
        device_key: prompt.device_key.clone(),
        kind: prompt.asks.kind(),
        reason,
    });
    forget_old(&mut prompts.ended, |_| true);
}

/// As it is shown on both sides.
fn six_digits(passkey: u32) -> Secret<String> {
    Secret::new(format!("{passkey:06}"))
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
        broker.ask(request.adapter, request.device, Asks::PinCode, Waiting::Pin).await
            .map(|pin| pin.reveal_secret().clone());
    callback_passkey(RequestPasskey) -> bluer::agent::RequestPasskeyFn |broker, request|
        broker.ask(request.adapter, request.device, Asks::Passkey, Waiting::Passkey).await
            .map(|passkey| u32::from_ne_bytes(*passkey.reveal_secret()));
    callback_confirmation(RequestConfirmation) -> bluer::agent::RequestConfirmationFn |broker, request|
        broker.ask(request.adapter, request.device,
            Asks::Confirmation { number: six_digits(request.passkey) }, Waiting::Unit).await;
    callback_authorization(RequestAuthorization) -> bluer::agent::RequestAuthorizationFn |broker, request|
        broker.ask(request.adapter, request.device, Asks::Authorization, Waiting::Unit).await;
    callback_service(AuthorizeService) -> bluer::agent::AuthorizeServiceFn |broker, request|
        broker.ask(request.adapter, request.device,
            Asks::ServiceAuthorization { service: request.service.to_string() }, Waiting::Unit).await;
    callback_display_pin(DisplayPinCode) -> bluer::agent::DisplayPinCodeFn |broker, request|
        broker.show(&request.adapter, request.device,
            Asks::DisplayPin { pin: Secret::new(request.pincode) }, request.cancel);
    callback_display_passkey(DisplayPasskey) -> bluer::agent::DisplayPasskeyFn |broker, request|
        broker.show(&request.adapter, request.device,
            Asks::DisplayPasskey { passkey: six_digits(request.passkey), entered: request.entered },
            request.cancel);
}

#[cfg(test)]
mod tests {
    use bt_api::requests::PromptKind;
    use tokio::task::JoinHandle;

    use super::*;

    fn address() -> Address {
        "AA:BB:CC:DD:EE:FF".parse().unwrap()
    }

    fn yes(prompt: &Prompt, value: Option<&str>) -> PairingAnswer {
        PairingAnswer {
            request_id: prompt.request_id.clone(),
            accept: true,
            value: value.map(|value| Secret::new(value.to_owned())),
        }
    }

    fn number() -> Asks {
        Asks::Confirmation {
            number: Secret::new("123456".into()),
        }
    }

    /// A question of BlueZ that waits, and the prompt of it.
    async fn asked<T: Send + 'static>(
        broker: &Arc<PairingBroker>,
        asks: Asks,
        waiting: fn(oneshot::Sender<ReqResult<T>>) -> Waiting,
    ) -> (Arc<Prompt>, JoinHandle<ReqResult<T>>) {
        let mut prompts = broker.watch();
        let asking = Arc::clone(broker);
        let asking =
            tokio::spawn(async move { asking.ask("hci0".into(), address(), asks, waiting).await });
        let open = prompts.wait_for(|prompts| !prompts.open.is_empty()).await;
        let prompt = Arc::clone(open.unwrap().open.last().unwrap());
        (prompt, asking)
    }

    fn display(passkey: bool, entered: u16) -> Asks {
        let shown = Secret::new("000123".to_owned());
        if passkey {
            Asks::DisplayPasskey {
                passkey: shown,
                entered,
            }
        } else {
            Asks::DisplayPin { pin: shown }
        }
    }

    #[tokio::test]
    async fn the_next_number_takes_the_place_of_the_last_and_goes_when_it_is_not_needed() {
        for passkey in [false, true] {
            let broker = PairingBroker::new(DeviceIdentityRegistry::in_memory());
            let mut prompts = broker.watch();
            let mut cancels = Vec::new();
            for entered in [1, 2] {
                let (cancel, cancelled) = oneshot::channel();
                let shown = broker.show("hci0", address(), display(passkey, entered), cancelled);
                shown.unwrap();
                cancels.push(cancel);
            }
            let now = broker.prompts();
            let [prompt] = &now.open[..] else {
                panic!("one is open: {now:?}");
            };
            assert_eq!(prompt.timeout_ms, None);
            match &prompt.asks {
                Asks::DisplayPin { pin } if !passkey => assert_eq!(pin.reveal_secret(), "000123"),
                Asks::DisplayPasskey {
                    passkey: shown,
                    entered: 2,
                } if passkey => assert_eq!(shown.reveal_secret(), "000123"),
                other => panic!("{other:?}"),
            }
            let [first] = &now.ended[..] else {
                panic!("the first one is over: {now:?}");
            };
            assert_eq!(first.reason, PromptEnd::NotNeeded);
            // There is nothing to answer.
            let answer = broker.respond(&yes(prompt, None));
            assert_eq!(answer, Err(Refused::Said(NoRequest::NotKnown)));

            // That of the first one is over already, and ends nothing else.
            for cancel in cancels {
                cancel.send(()).unwrap();
            }
            let now = prompts.wait_for(|now| now.open.is_empty()).await.unwrap();
            let ended: Vec<_> = now.ended.iter().map(|it| (it.kind, it.reason)).collect();
            let kind = if passkey {
                PromptKind::DisplayPasskey
            } else {
                PromptKind::DisplayPin
            };
            assert_eq!(ended, [(kind, PromptEnd::NotNeeded); 2]);
            assert_eq!(now.ended[1].request_id, prompt.request_id);
        }
    }

    #[test]
    fn a_pin_and_a_passkey_follow_their_rules() {
        let pin_value = |pin: &str| pin_value(pin).map(|pin| pin.reveal_secret().clone());
        let passkey_value =
            |it: &str| passkey_value(it).map(|it| u32::from_ne_bytes(*it.reveal_secret()));
        let sixteen = "é".repeat(8);
        assert_eq!(pin_value(&sixteen), Ok(sixteen));
        for wrong in [String::new(), "1".repeat(17), "é".repeat(9)] {
            assert_eq!(pin_value(&wrong), Err(Rule::Length { least: 1, most: 16 }));
        }
        for wrong in ["12\x0034", "\0", "12\n", "\u{85}1"] {
            assert_eq!(pin_value(wrong), Err(Rule::Form));
        }
        assert_eq!(passkey_value("000123"), Ok(123));
        for wrong in ["", "0000123"] {
            assert_eq!(
                passkey_value(wrong),
                Err(Rule::Length { least: 1, most: 6 })
            );
        }
        for wrong in ["12x", "+12", "-1", "１２"] {
            assert_eq!(passkey_value(wrong), Err(Rule::Form));
        }
    }

    #[tokio::test]
    async fn an_answer_reaches_bluez_and_a_wrong_one_leaves_the_prompt_open() {
        let identities = DeviceIdentityRegistry::in_memory();
        let device_key = identities.device_key("hci0", address());
        let broker = PairingBroker::new(identities);

        let (prompt, asking) = asked(&broker, number(), Waiting::Unit).await;
        let Asks::Confirmation { number } = &prompt.asks else {
            panic!("{prompt:?}");
        };
        assert_eq!(number.reveal_secret(), "123456");
        assert_eq!(prompt.device_key, device_key);
        assert!(!prompt.device_key.contains("AA:BB"));
        assert_eq!(prompt.timeout_ms, Some(60_000));
        broker.respond(&yes(&prompt, None)).unwrap();
        assert_eq!(asking.await.unwrap(), Ok(()));
        let again = broker.respond(&yes(&prompt, None));
        assert_eq!(again, Err(Refused::Said(NoRequest::NotKnown)));

        let (prompt, asking) = asked(&broker, Asks::Passkey, Waiting::Passkey).await;
        for (value, rule) in [(Some("12x"), Rule::Form), (None, Rule::Missing)] {
            let field = field_name!("value");
            let wrong = broker.respond(&yes(&prompt, value));
            assert_eq!(wrong, Err(Refused::Invalid { field, rule }));
            assert_eq!(broker.prompts().open[0].request_id, prompt.request_id);
        }
        assert!(!asking.is_finished());
        broker.respond(&yes(&prompt, Some("000123"))).unwrap();
        let heard = asking.await.unwrap().unwrap();
        assert_eq!(u32::from_ne_bytes(*heard.reveal_secret()), 123);

        let (prompt, asking) = asked(&broker, Asks::PinCode, Waiting::Pin).await;
        // A no needs no value.
        let no = PairingAnswer {
            accept: false,
            ..yes(&prompt, None)
        };
        broker.respond(&no).unwrap();
        assert_eq!(asking.await.unwrap().unwrap_err(), ReqError::Rejected);
        let ended: Vec<_> = broker.prompts().ended;
        let reasons: Vec<_> = ended.iter().map(|it| it.reason).collect();
        use PromptEnd::{Accepted, Rejected};
        assert_eq!(reasons, [Accepted, Accepted, Rejected]);
    }

    /// BlueZ knows the agent for a moment longer than somebody would answer.
    #[tokio::test]
    async fn a_prompt_after_the_shutdown_is_refused_at_once() {
        let broker = PairingBroker::new(DeviceIdentityRegistry::in_memory());
        broker.shutdown().await;
        let asking = broker.ask("hci0".into(), address(), number(), Waiting::Unit);
        let answer = tokio::time::timeout(Duration::from_secs(5), asking).await;
        assert_eq!(answer.unwrap(), Err(ReqError::Canceled));
        let shown = broker.show("hci0", address(), display(false, 0), oneshot::channel().1);
        assert_eq!(shown, Err(ReqError::Canceled));
        let now = broker.prompts();
        assert!(now.open.is_empty() && now.ended.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_prompt_that_is_interrupted_ends_once_and_takes_no_late_answer() {
        for reason in [
            PromptEnd::CancelledByBluez,
            PromptEnd::TimedOut,
            PromptEnd::BluezAway,
        ] {
            let broker = PairingBroker::with_timeout(
                DeviceIdentityRegistry::in_memory(),
                Duration::from_millis(10),
            );
            let mut prompts = broker.watch();
            let (prompt, asking) = asked(&broker, number(), Waiting::Unit).await;
            let mut expected = vec![prompt.request_id.clone()];
            match reason {
                PromptEnd::BluezAway => {
                    let (_cancel, cancelled) = oneshot::channel();
                    broker
                        .show("hci0", address(), display(false, 0), cancelled)
                        .unwrap();
                    expected.push(broker.prompts().open[1].request_id.clone());
                    broker.cancel_all(reason);
                }
                PromptEnd::CancelledByBluez => asking.abort(),
                _ => {}
            }
            let now = prompts.wait_for(|now| now.open.is_empty()).await.unwrap();
            let ended: Vec<_> = now.ended.iter().map(|it| it.request_id.clone()).collect();
            assert!(now.ended.iter().all(|it| it.reason == reason), "{now:?}");
            drop(now);
            assert_eq!(ended, expected);
            if reason == PromptEnd::CancelledByBluez {
                assert!(asking.await.unwrap_err().is_cancelled());
            } else {
                assert_eq!(asking.await.unwrap(), Err(ReqError::Canceled));
            }
            let late = broker.respond(&yes(&prompt, None));
            assert_eq!(late, Err(Refused::Said(NoRequest::NotKnown)));
            prompts.borrow_and_update();
            broker.cancel_all(PromptEnd::NotNeeded);
            tokio::time::advance(Duration::from_secs(61)).await;
            tokio::task::yield_now().await;
            assert!(!prompts.has_changed().unwrap());
        }
    }
}
