//! Made-up apis on the socket, as a daemon and a caller use them.
use std::{
    future::Future,
    task::{Context, Poll, Waker},
};

use serde::{Deserialize, Serialize};
use shelllist_daemon_core::{
    ExecutionMode, MethodPolicy, Sensitivity,
    api::{self, Call, CallThen, CallTo, Daemon, StreamPolicy, Watch, WatchOf},
    declare_api, field_name,
    socket::{
        Answer, ApiName, Arrived, Body, CannotWrite, Ended, Event, Fingerprint, FrameReader,
        FromCaller, FromDaemon, Header, Never, NotDone, Opening, Refused, Rule, Secret, Unknown,
    },
};

const OPENING: Opening = Opening {
    name: ApiName::new("made-up-api"),
    fingerprint: Fingerprint::from_bytes([7; 32]),
};

#[derive(Debug, Clone, Copy)]
pub struct Keeper;
impl Daemon for Keeper {
    const OPENING: Opening = OPENING;
    const SOCKET: &'static str = "keeper";
}
#[derive(Debug, Clone, Copy)]
pub struct Painter;
impl Daemon for Painter {
    const OPENING: Opening = OPENING;
    const SOCKET: &'static str = "painter";
}

/// A secret, refusals of its own, work that goes on, and a stream with parts.
mod keys {
    use super::*;

    #[derive(Debug, Serialize, Deserialize)]
    pub struct Unlocking {
        pub store: String,
        pub passphrase: Secret<String>,
        pub hint: Option<String>,
    }
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    pub enum NotUnlocked {
        Wrong { left: u8 },
        Locked(Option<u32>),
    }
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    pub struct Progress {
        pub done: u8,
        pub error: Option<String>,
    }

    declare_api! {
        on: socket;
        daemons: [Keeper];
        table: 3;
        methods {
            Names {
                name: "keys.names", params: (), result: Vec<String>, handler: names, example: (),
            }
            /// Says at once whether the passphrase is right, and opens after that.
            Unlock {
                name: "keys.unlock", params: Unlocking, result: u32, refuses: NotUnlocked,
                then: Opened, handler: unlock,
                policy: MethodPolicy {
                    request_bytes: 64,
                    result_bytes: 10,
                    ..MethodPolicy::new(ExecutionMode::Operation, Sensitivity::Effect, "keys")
                },
                example: Unlocking {
                    store: "first".into(), passphrase: Secret::new("made up".into()),
                    hint: Some("none".into()),
                },
                result_example: 5,
            }
        }
        streams {
            Opened {
                name: "keys.opened", part: String, part_example: "first".into(), state: Progress,
                refuses: NotUnlocked, handler: opened,
                policy: StreamPolicy { part_bytes: 20, ..StreamPolicy::DEFAULT },
                example: Progress { done: 50, error: None },
            }
        }
    }
}

/// Of two daemons, and only streams.
mod colours {
    use super::*;
    declare_api! {
        on: socket;
        daemons: [Keeper, Painter,];
        table: 0;
        methods {}
        streams {
            Accent { name: "colours.accent", state: [u8; 3], handler: accent, example: [1, 2, 3], }
            Dark { name: "colours.dark", state: bool, handler: dark, example: true, }
        }
    }
}

/// Only methods.
mod paint {
    use super::*;
    declare_api! {
        on: socket;
        daemons: [Painter];
        table: 1;
        methods {
            Paint { name: "paint", params: u8, result: (), handler: paint, example: 1, }
        }
    }
}

struct Keys;

/// The process that asks. Whoever watches gets the state and nothing after it.
struct Process(u32);
impl api::Asks for Process {
    type Watched<W: Watch> = W::State;
    type Begun = Body;
    fn begin<W: Watch>(state: W::State) -> Body {
        W::write_state(&state).unwrap()
    }
}

impl keys::Handler for Keys {
    type Caller = Process;
    async fn names(&self, (): (), Process(caller): Process) -> Answer<Vec<String>, Never> {
        Ok(vec![format!("of {caller}"); caller as usize])
    }
    async fn unlock(&self, asked: keys::Unlocking, _: Process) -> Answer<u32, keys::NotUnlocked> {
        if asked.store.is_empty() {
            let field = field_name!("store");
            let rule = Rule::Empty;
            return Err(Refused::Invalid { field, rule });
        }
        if asked.passphrase.reveal_secret() == "made up" {
            Ok(1)
        } else {
            Err(Refused::Said(keys::NotUnlocked::Wrong { left: 2 }))
        }
    }
    async fn opened(
        &self,
        store: String,
        Process(caller): Process,
    ) -> Answer<keys::Progress, keys::NotUnlocked> {
        if store.is_empty() {
            return Err(Refused::Said(keys::NotUnlocked::Locked(Some(caller))));
        }
        let (done, error) = (100, Some(store));
        Ok(keys::Progress { done, error })
    }
}
fn now<T>(work: impl Future<Output = T>) -> T {
    let mut work = std::pin::pin!(work);
    match work.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("nothing to wait for"),
    }
}

fn unlocking(store: &str, passphrase: &str) -> keys::Unlocking {
    keys::Unlocking {
        store: store.into(),
        passphrase: Secret::new(passphrase.into()),
        hint: None,
    }
}

#[test]
fn a_number_is_the_table_and_the_place() {
    assert_eq!(keys::Names::NUMBER, 0x300);
    assert_eq!(keys::Unlock::NUMBER, 0x301);
    assert_eq!(keys::Opened::NUMBER, 0x300, "streams are counted alone");
    assert_eq!(colours::Dark::NUMBER, 1);
    for number in 0..=u16::MAX {
        let keys = keys::Method::from_number(number).map(keys::Method::number);
        assert_eq!(keys, (0x300..=0x301).contains(&number).then_some(number));
        assert_eq!(colours::Method::from_number(number), None);
        let colours = colours::Stream::from_number(number).map(colours::Stream::number);
        assert_eq!(colours, (number < 2).then_some(number));
    }
    assert_eq!(
        keys::Method::parse("keys.unlock"),
        Some(keys::Method::Unlock)
    );
    assert_eq!(keys::Method::parse("keys.opened"), None);
}

/// All that a listener needs to know of an api, and how few lines it takes. A daemon with
/// more tables asks one after the other.
trait Served {
    fn most(header: &FromCaller) -> Option<u32>;
    async fn answer(&self, method: u16, body: &Body, caller: u32) -> Body;
}
impl Served for Keys {
    fn most(header: &FromCaller) -> Option<u32> {
        keys::most_from_caller(header).or_else(|| colours::most_from_caller(header))
    }
    async fn answer(&self, method: u16, body: &Body, caller: u32) -> Body {
        let Some(method) = keys::Method::from_number(method) else {
            return api::refusal(&Refused::NotDone(NotDone::NotServed));
        };
        match keys::Request::read(method, body) {
            Ok(request) => request
                .answer(self, Process(caller))
                .await
                .unwrap_or_else(api::lost),
            Err(_) => api::refusal(&Refused::NotDone(NotDone::Unreadable)),
        }
    }
}

/// From the caller's types to the daemon's and back, in frames.
fn called<C: CallTo<Keeper>>(params: &C::Params, caller: u32) -> Answer<C::Result, C::Refused> {
    let sent = C::write_params(params).unwrap();
    let header = FromCaller::Call {
        number: 9,
        method: C::NUMBER,
    };
    let frame = [&header.encode(sent.length()).unwrap(), sent.bytes()].concat();
    let arrived = FrameReader::new().feed(&mut frame.as_slice(), Keys::most);
    let Ok(Some(Arrived::Frame {
        header: FromCaller::Call { method, .. },
        body,
    })) = arrived
    else {
        panic!("one call, not {arrived:?}");
    };
    C::read_answer(&now(Keys.answer(method, &body, caller))).unwrap()
}

#[test]
fn a_call_goes_through_as_types() {
    assert_eq!(called::<keys::Names>(&(), 1), Ok(vec!["of 1".to_owned()]));
    let unlocked = |passphrase| called::<keys::Unlock>(&unlocking("first", passphrase), 1);
    assert_eq!(unlocked("made up"), Ok(1));
    let wrong = Refused::Said(keys::NotUnlocked::Wrong { left: 2 });
    assert_eq!(unlocked("other"), Err(wrong));
    let nothing = called::<keys::Unlock>(&unlocking("", "made up"), 1);
    assert!(nothing.is_err_and(|refused| refused.nothing_happened()));
}

#[test]
fn what_the_daemon_cannot_take_or_give_is_a_refusal() {
    let answer = |method, body: &Body| {
        keys::Unlock::read_answer(&now(Keys.answer(method, body, 1))).unwrap()
    };
    let nothing = Body::default();
    let not_served = Err(Refused::NotDone(NotDone::NotServed));
    assert_eq!(answer(colours::Accent::NUMBER, &nothing), not_served);
    let unreadable = Err(Refused::NotDone(NotDone::Unreadable));
    assert_eq!(answer(keys::Unlock::NUMBER, &nothing), unreadable);
    // More than an answer may have.
    let most = keys::Names::MOST_ANSWER;
    let names = Ok(vec!["a".repeat(1024 * 1024); 16]);
    let error = keys::Names::write_answer(&names).unwrap_err();
    assert_eq!((error, most), (CannotWrite::TooLarge, 16 * 1024 * 1024));
    let lost = keys::Names::read_answer(&api::lost(error)).unwrap();
    assert_eq!(lost, Err(Refused::Unknown(Unknown::TooLarge)));
}

/// They are written without the types of any method, and every method can read them.
#[test]
fn what_the_framework_says_fits_every_method_and_stream() {
    let longest = "a".repeat(64);
    // `field_name!` takes only literals, so the longest name is read instead.
    let name = Body::write(&longest, 100).unwrap().read().unwrap();
    let other = Body::write(&longest, 100).unwrap().read().unwrap();
    let rule = Rule::Against { other };
    let refusals = [
        Refused::Invalid { field: name, rule },
        Refused::NotDone(NotDone::TooLarge { most: u32::MAX }),
        Refused::NotDone(NotDone::Busy),
        Refused::Unknown(Unknown::Broke { ticket: u64::MAX }),
        Refused::Unknown(CannotWrite::Type.into()),
        Refused::Failed { ticket: u64::MAX },
    ];
    for refused in refusals {
        let body = api::refusal(&refused);
        assert!(body.length() <= keys::Unlock::MOST_ANSWER);
        let as_keys = keys::Unlock::read_answer(&body).unwrap().unwrap_err();
        assert_eq!(format!("{as_keys:?}"), format!("{refused:?}"));
        let ended = Ended::Refused(refused);
        let read = keys::Opened::read_ended(&api::ended(&ended)).unwrap();
        assert_eq!(format!("{read:?}"), format!("{ended:?}"));
    }
    let missed = api::missed(u64::MAX);
    let read = keys::Opened::read_event(&missed).unwrap();
    assert_eq!(read, Event::Missed(u64::MAX));
}

#[test]
fn every_header_has_its_limit() {
    let call = |method| FromCaller::Call { number: 1, method };
    let watch = |stream| FromCaller::Watch { number: 1, stream };
    let most = keys::most_from_caller;
    assert_eq!(
        most(&call(keys::Names::NUMBER)),
        Some(1024 * 1024),
        "not said"
    );
    assert_eq!(most(&call(keys::Unlock::NUMBER)), Some(64));
    assert_eq!(most(&call(0x302)), None);
    assert_eq!(most(&call(1)), None, "another table");
    assert_eq!(most(&watch(keys::Opened::NUMBER)), Some(20));
    assert_eq!(most(&watch(0x301)), None, "a method is no stream");
    assert_eq!(most(&FromCaller::Stop { number: 1 }), Some(0));

    let (answer, event, ended) = (
        FromDaemon::Answer { number: 1 },
        FromDaemon::Event { number: 1 },
        FromDaemon::Ended { number: 1 },
    );
    let most = |method: keys::Method| [answer, event, ended].map(|it| method.most_from_daemon(&it));
    assert_eq!(
        most(keys::Method::Names),
        [Some(16 * 1024 * 1024), None, None]
    );
    // 10 bytes are too few for some refusals.
    let after = [Some(256), Some(16 * 1024 * 1024), Some(64 * 1024)];
    assert_eq!(most(keys::Method::Unlock), after);
    let most = |stream: colours::Stream| stream.most_from_daemon(&answer);
    assert_eq!(most(colours::Stream::Dark), None);
}

#[test]
fn a_stream_goes_through_as_types() {
    let part = keys::Opened::write_part(&"first".into()).unwrap();
    let watched = keys::Watched::read(keys::Stream::Opened, &part).unwrap();
    assert_eq!(format!("{watched:?}"), "Opened(..)");
    let keys::Watched::Opened(part) = watched;
    assert_eq!(part, "first");
    let state = || keys::Progress {
        done: 100,
        error: None,
    };
    let event = keys::Opened::write_state(&state()).unwrap();
    let read = keys::Opened::read_event(&event).unwrap();
    assert_eq!(read, Event::State(state()));
    let why = || Ended::Refused(Refused::Said(keys::NotUnlocked::Locked(None)));
    let ended = keys::Opened::write_ended(&why()).unwrap();
    assert_eq!(keys::Opened::read_ended(&ended), Ok(why()));
}

#[test]
fn a_watch_is_begun_by_the_daemon_as_types() {
    let begun = |store: &str| {
        let part = keys::Opened::write_part(&store.into()).unwrap();
        let watched = keys::Watched::read(keys::Stream::Opened, &part).unwrap();
        now(watched.begin(&Keys, Process(7)))
    };
    let event = keys::Opened::read_event(&begun("first").unwrap()).unwrap();
    let (done, error) = (100, Some("first".into()));
    assert_eq!(event, Event::State(keys::Progress { done, error }));
    let ended = keys::Opened::read_ended(&begun("").unwrap_err());
    let locked = keys::NotUnlocked::Locked(Some(7));
    assert_eq!(ended, Ok(Ended::Refused(Refused::Said(locked))));
}

#[test]
fn each_daemon_has_its_methods_and_streams() {
    fn follows<C: CallThen<Then = keys::Opened>>() -> Option<keys::Stream> {
        keys::Method::from_number(C::NUMBER)?.then()
    }
    fn of<D: Daemon, W: WatchOf<D>>() -> (&'static str, &'static str) {
        (D::SOCKET, W::NAME)
    }
    assert_eq!(follows::<keys::Unlock>(), Some(keys::Stream::Opened));
    assert_eq!(keys::Method::Names.then(), None);
    assert_eq!(
        of::<Keeper, colours::Accent>(),
        ("keeper", "colours.accent")
    );
    assert_eq!(of::<Painter, colours::Dark>(), ("painter", "colours.dark"));
    assert_eq!(paint::Stream::ALL, []);
}

#[test]
fn a_request_does_not_show_its_parameters() {
    let body = keys::Method::Unlock.example().unwrap();
    let request = keys::Request::read(keys::Method::Unlock, &body).unwrap();
    assert_eq!(format!("{request:?}"), "Unlock(..)");
}

/// What the tests that the declaration writes say of types that do not belong there.
#[expect(clippy::disallowed_types, reason = "to see that it is found")]
mod faulty {
    use super::*;
    use api::of_the_macro::{
        examples_of_call, examples_of_watch, no_faults, types_of_call, types_of_watch,
    };

    #[derive(Serialize, Deserialize)]
    pub struct Left {
        #[serde(skip_serializing_if = "Option::is_none")]
        pub out: Option<u8>,
        pub number: u8,
    }
    #[derive(Serialize, Deserialize)]
    pub struct Node {
        name: String,
        children: Vec<Node>,
    }

    macro_rules! bad {
        ($name:ident: $params:ty = $example:expr, $result:ty, $refused:ty) => {
            #[derive(Debug, Clone, Copy)]
            struct $name;
            impl Call for $name {
                const NAME: &'static str = stringify!($name);
                const NUMBER: u16 = 0;
                const MOST_PARAMS: u32 = 8;
                const MOST_ANSWER: u32 = 8;
                type Params = $params;
                type Result = $result;
                type Refused = $refused;
                fn example() -> $params {
                    $example
                }
            }
            impl Watch for $name {
                const NAME: &'static str = stringify!($name);
                const NUMBER: u16 = 0;
                const MOST_PART: u32 = 8;
                const MOST_EVENT: u32 = 8;
                type Part = $params;
                type State = $params;
                type Refused = $refused;
                fn part_example() -> $params {
                    $example
                }
                fn example() -> $params {
                    $example
                }
            }
        };
    }
    bad!(InParams: Left = Left { out: Some(1), number: 2 }, (), ());
    bad!(InResult: () = (), Option<serde_json::Value>, ());
    bad!(InRefusal: () = (), (), Vec<Node>);
    bad!(Large: String = "more than it takes".into(), (), ());

    #[test]
    fn an_example_with_a_value_shows_nothing_and_the_made_up_ones_do() {
        assert!(examples_of_call::<InParams>().is_empty());
        let faults = types_of_call::<InParams>();
        assert!(faults[0].starts_with("the parameters of `InParams`: "));
        assert!(
            faults[0].contains("otherwise than it is read"),
            "{faults:?}"
        );
        assert!(examples_of_watch::<InParams>().is_empty());
        let faults = types_of_watch::<InParams>();
        assert!(faults[0].starts_with("the part of `InParams`: "));
        assert!(faults[1].starts_with("the state of `InParams`: "));
    }

    #[test]
    fn the_result_and_the_refusals_are_looked_at_too() {
        let faults = types_of_call::<InResult>();
        assert!(faults[0].starts_with("the result of `InResult`: "));
        let faults = types_of_call::<InRefusal>();
        assert!(faults[0].starts_with("the refusals of `InRefusal`: "));
        assert!(faults[0].contains("Node>` contains itself"), "{faults:?}");
        assert!(types_of_watch::<InRefusal>()[0].starts_with("the refusals of `InRefusal`: "));
    }

    #[test]
    #[should_panic = "the example of `Large`: the value is larger than the limit"]
    fn an_example_over_the_limit_is_a_fault() {
        no_faults([examples_of_call::<Large>()]);
    }
}

/// A listener gives each call to a task of its own, whoever the daemon and the caller are.
#[test]
fn an_answer_can_be_waited_for_on_any_thread() {
    fn sends<T: Send>(work: T) -> T {
        work
    }
    fn answer<H: keys::Handler>(handler: &H, caller: H::Caller) -> impl Future {
        let body = keys::Method::Names.example().unwrap();
        let request = keys::Request::read(keys::Method::Names, &body).unwrap();
        sends(request.answer(handler, caller))
    }
    now(answer(&Keys, Process(1)));
}
