//! An api on the socket, as types.
//!
//! [`declare_api!`](crate::declare_api) with `on: socket;` at its head makes one table of
//! methods and streams from one declaration. Nothing in it is JSON, and nothing is a
//! `serde_json::Value` on the way.
//!
//! # What a table has
//!
//! All of it is plain items in the module of the declaration. A daemon writes the `Handler`,
//! and names its tables to the listener with `serve_tables!` of `shelllist-daemon-tokio`:
//!
//! | Item | What it is |
//! |---|---|
//! | `TABLE` | the number of the table, the high byte of every number in it |
//! | `Method`, `Stream` | one variant each, with `ALL`, `name`, `parse`, `number`, `from_number`, and the limits |
//! | `most_from_caller` | the limit for [`FrameReader::feed`](crate::socket::FrameReader::feed) in a daemon |
//! | `Method::most_from_daemon`, `Stream::most_from_daemon` | the same in a caller, for what it opened the number with |
//! | `Request`, `Watched` | parameters, or the part that is watched, read out of a [`Body`] |
//! | `Handler` | what the daemon does for each method and gives for each stream; without one of them it does not compile |
//! | `Request::answer` | calls it and writes its [`Answer`] |
//! | `Watched::begin` | the same for a stream, for the listener that the `Caller` belongs to, see [`Asks`] |
//! | a unit struct for each | its types, as [`Call`] or [`Watch`] |
//! | tests | see below |
//!
//! # Numbers
//!
//! A number is the table and the place in it, counted from zero. Nobody negotiates them and
//! nobody keeps them: two builds with the same fingerprint have the same table. Move and
//! insert methods as you like.
//!
//! # Limits
//!
//! They come from the [`MethodPolicy`] and the [`StreamPolicy`], and without one from
//! `MethodPolicy::new` and [`StreamPolicy::DEFAULT`]. An answer may always have
//! [`LEAST_ANSWER`] bytes, so that every refusal of the framework fits. An end may have
//! [`MOST_ENDED`].
//!
//! # Tests
//!
//! The declaration writes them into the crate that has it:
//!
//! - every example is written within its limit, read, and written again as the same bytes;
//! - values are made up for every type: everything empty, and then each `Option`, list and
//!   variant with something in it. Each must be written as just what was read. This finds
//!   `skip_serializing_if`, `flatten`, `untagged`, `tag`, a `Value`, a list of things that take
//!   no bytes, and a type that contains itself;
//! - every number leads back to its method or stream.
//!
//! # A type that contains itself
//!
//! does not cross the socket. The reader goes as deep as the bytes say, and three thousand of
//! them end an unoptimised program. Send a list whose entries name their parent.
use std::{collections::BTreeSet, fmt::Debug};

use serde::{Serialize, de::DeserializeOwned};

use crate::{
    ExecutionMode, MethodPolicy, Sensitivity, made_up,
    socket::{
        Answer, Body, CannotRead, CannotWrite, Ended, Event, Never, Opening, Refused, Unknown,
        texts,
    },
};

/// What may be in a body.
pub trait Message: Serialize + DeserializeOwned + Send + 'static {}
impl<T: Serialize + DeserializeOwned + Send + 'static> Message for T {}

/// A daemon that speaks the socket, as a type. A connection knows by it whom it leads to,
/// and takes no methods of another.
pub trait Daemon: Debug + Copy + Send + Sync + 'static {
    /// Of the crate that declares its messages.
    const OPENING: Opening;
    /// It listens at `<SOCKET>.sock` in `$XDG_RUNTIME_DIR`.
    const SOCKET: &'static str;
}

/// One method as types. [`declare_api!`](crate::declare_api) implements it.
pub trait Call: Debug + Copy + Send + Sync + 'static {
    const NAME: &'static str;
    const NUMBER: u16;
    /// The most bytes of the parameters.
    const MOST_PARAMS: u32;
    /// The most bytes of the answer.
    const MOST_ANSWER: u32;
    type Params: Message;
    type Result: Message;
    /// What only this method refuses. [`Never`]: nothing of its own.
    type Refused: Message;

    /// Parameters that the daemon can read.
    fn example() -> Self::Params;
    /// A result, for a type that does not take every text or number.
    #[must_use]
    fn result_example() -> Option<Self::Result> {
        None
    }

    fn write_params(params: &Self::Params) -> Result<Body, CannotWrite> {
        Body::write(params, Self::MOST_PARAMS)
    }
    fn read_params(body: &Body) -> Result<Self::Params, CannotRead> {
        body.read()
    }
    /// When it cannot be written, send [`lost`] instead.
    fn write_answer(answer: &Answer<Self::Result, Self::Refused>) -> Result<Body, CannotWrite> {
        Body::write(answer, Self::MOST_ANSWER)
    }
    fn read_answer(body: &Body) -> Result<Answer<Self::Result, Self::Refused>, CannotRead> {
        body.read()
    }
}

/// One stream as types. [`declare_api!`](crate::declare_api) implements it.
pub trait Watch: Debug + Copy + Send + Sync + 'static {
    const NAME: &'static str;
    const NUMBER: u16;
    /// The most bytes of what says which part is watched.
    const MOST_PART: u32;
    /// The most bytes of one event.
    const MOST_EVENT: u32;
    /// The most bytes of the end.
    const MOST_ENDED: u32 = MOST_ENDED;
    /// Which part is watched. `()` where there is only one.
    type Part: Message;
    /// What an [`Event::State`] has.
    type State: Message;
    /// What only this stream refuses. [`Never`]: nothing of its own.
    type Refused: Message;

    fn part_example() -> Self::Part;
    fn example() -> Self::State;

    fn write_part(part: &Self::Part) -> Result<Body, CannotWrite> {
        Body::write(part, Self::MOST_PART)
    }
    fn read_part(body: &Body) -> Result<Self::Part, CannotRead> {
        body.read()
    }
    /// One body for all who watch the same part. See [`missed`] for the other event.
    fn write_state(state: &Self::State) -> Result<Body, CannotWrite> {
        Body::write(&Event::State(state), Self::MOST_EVENT)
    }
    fn read_event(body: &Body) -> Result<Event<Self::State>, CannotRead> {
        body.read()
    }
    fn write_ended(ended: &Ended<Self::Refused>) -> Result<Body, CannotWrite> {
        Body::write(ended, Self::MOST_ENDED)
    }
    fn read_ended(body: &Body) -> Result<Ended<Self::Refused>, CannotRead> {
        body.read()
    }
}

/// Who asks a daemon, as the listener knows it from the connection, and what the listener takes
/// for a watch. The listener has the one type that implements this, and a daemon names it as
/// the `Caller` of its `Handler`.
pub trait Asks: Send {
    /// What a daemon gives to whoever watches `W`: the state now, and what comes after it.
    type Watched<W: Watch>;
    /// The same as the listener sends it.
    type Begun;

    fn begin<W: Watch>(watched: Self::Watched<W>) -> Self::Begun;
}

/// A method that the daemon `D` answers.
#[diagnostic::on_unimplemented(
    message = "`{D}` does not answer the method `{Self}`",
    label = "a method of another daemon"
)]
pub trait CallTo<D: Daemon>: Call {}

/// A stream that the daemon `D` has.
#[diagnostic::on_unimplemented(
    message = "`{D}` does not have the stream `{Self}`",
    label = "a stream of another daemon"
)]
pub trait WatchOf<D: Daemon>: Watch {}

/// A method whose work goes on after its answer. The events of `Then` and its end follow
/// under the number of the call.
pub trait CallThen: Call {
    type Then: Watch;
}

/// The limits of a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamPolicy {
    /// What says which part is watched.
    pub part_bytes: u32,
    pub event_bytes: u32,
}

impl StreamPolicy {
    /// A part is a name or an id. An event is the same state that a method gives, so it has
    /// the limit of a result.
    pub const DEFAULT: Self = Self {
        part_bytes: 64 * 1024,
        event_bytes: 16 * 1024 * 1024,
    };
}

/// What every answer may have, whatever its policy says.
pub const LEAST_ANSWER: u32 = 256;
/// The most bytes of an end: a reason, and at most what a stream refuses.
pub const MOST_ENDED: u32 = 64 * 1024;

/// The body of an answer that the framework gives for any method: `Busy`, `Late`, `Failed`.
///
/// # Panics
/// Never: a test writes each of them.
#[must_use]
pub fn refusal(refused: &Refused<Never>) -> Body {
    // No byte of it depends on what the method gives or refuses.
    sure(&Err::<(), _>(refused))
}

/// The answer in place of one that could not be written. The work was done.
#[must_use]
pub fn lost(error: CannotWrite) -> Body {
    refusal(&Refused::Unknown(error.into()))
}

/// The body of an end that the framework gives for any stream.
#[must_use]
pub fn ended(ended: &Ended<Never>) -> Body {
    sure(ended)
}

/// The body of the event that says how many were not sent, for any stream.
#[must_use]
pub fn missed(events: u64) -> Body {
    sure(&Event::<()>::Missed(events))
}

fn sure(value: &impl Serialize) -> Body {
    Body::write(value, LEAST_ANSWER).expect("it is small, and none of its types is refused")
}

impl From<CannotWrite> for Unknown {
    fn from(error: CannotWrite) -> Self {
        match error {
            CannotWrite::TooLarge => Self::TooLarge,
            CannotWrite::Type => Self::Unwritable,
        }
    }
}

/// For [`declare_api!`](crate::declare_api) alone.
#[doc(hidden)]
pub mod of_the_macro {
    use super::{
        Answer, BTreeSet, Body, Call, CannotRead, CannotWrite, Ended, ExecutionMode, LEAST_ANSWER,
        Message, MethodPolicy, Refused, Sensitivity, Watch, made_up, texts,
    };

    /// How many methods, and how many streams, a table can have.
    pub const MOST: usize = 256;

    #[must_use]
    pub const fn number(table: u8, place: usize) -> u16 {
        assert!(
            place < MOST,
            "a table has at most 256 methods and 256 streams"
        );
        u16::from_be_bytes([table, place.to_le_bytes()[0]])
    }

    /// The place of a number in its table, perhaps one that the table does not have.
    #[must_use]
    pub const fn place(table: u8, number: u16) -> Option<usize> {
        let [of, place] = number.to_be_bytes();
        if of == table {
            Some(place as usize)
        } else {
            None
        }
    }

    /// From what a daemon gives for a watch to what the listener sends.
    pub fn begun<W: Watch, A: super::Asks>(
        watched: Answer<A::Watched<W>, W::Refused>,
    ) -> Result<A::Begun, Body> {
        watched.map(A::begin::<W>).map_err(|refused| {
            W::write_ended(&Ended::Refused(refused)).unwrap_or_else(|error| {
                super::ended(&Ended::Refused(Refused::Unknown(error.into())))
            })
        })
    }

    /// Stops the build when two tables of a crate have the same number.
    pub const fn one_number_each(tables: &[u8]) {
        let mut at = 0;
        while at < tables.len() {
            let mut other = at + 1;
            while other < tables.len() {
                assert!(
                    tables[at] != tables[other],
                    "two tables have the same number"
                );
                other += 1;
            }
            at += 1;
        }
    }

    /// What holds for a method that says nothing.
    const DEFAULT: MethodPolicy =
        MethodPolicy::new(ExecutionMode::Read, Sensitivity::SensitiveRead, "");

    const fn bytes(bytes: usize) -> u32 {
        assert!(bytes as u64 <= u32::MAX as u64, "a body has at most 4 GiB");
        bytes as u32
    }

    #[must_use]
    pub const fn most_params(policy: Option<MethodPolicy>) -> u32 {
        match policy {
            Some(policy) => bytes(policy.request_bytes),
            None => bytes(DEFAULT.request_bytes),
        }
    }

    #[must_use]
    pub const fn most_answer(policy: Option<MethodPolicy>) -> u32 {
        let most = match policy {
            Some(policy) => bytes(policy.result_bytes),
            None => bytes(DEFAULT.result_bytes),
        };
        if most < LEAST_ANSWER {
            LEAST_ANSWER
        } else {
            most
        }
    }

    /// Written, read, and written again. Values are compared as bytes, because not every
    /// type has `==`.
    fn there_and_back<T: Message>(
        what: &str,
        written: Result<Body, CannotWrite>,
        read: impl Fn(&Body) -> Result<T, CannotRead>,
        write: impl Fn(&T) -> Result<Body, CannotWrite>,
    ) -> Option<String> {
        let body = match written {
            Ok(body) => body,
            Err(error) => return Some(format!("{what}: {error}")),
        };
        let again = match read(&body) {
            Ok(value) => write(&value),
            Err(error) => return Some(format!("{what}: {error}")),
        };
        (!again.is_ok_and(|again| again.bytes() == body.bytes()))
            .then(|| format!("{what}: it is read as another value"))
    }

    #[must_use]
    pub fn examples_of_call<C: Call>() -> Vec<String> {
        let name = C::NAME;
        let params = there_and_back(
            &format!("the example of `{name}`"),
            C::write_params(&C::example()),
            C::read_params,
            C::write_params,
        );
        let result = C::result_example().and_then(|result| {
            there_and_back(
                &format!("the example of a result of `{name}`"),
                C::write_answer(&Ok(result)),
                C::read_answer,
                C::write_answer,
            )
        });
        params.into_iter().chain(result).collect()
    }

    #[must_use]
    pub fn examples_of_watch<W: Watch>() -> Vec<String> {
        let name = W::NAME;
        let part = there_and_back(
            &format!("the example of a part of `{name}`"),
            W::write_part(&W::part_example()),
            W::read_part,
            W::write_part,
        );
        let event = there_and_back(
            &format!("the example of an event of `{name}`"),
            W::write_state(&W::example()),
            W::read_event,
            |event| match event {
                crate::socket::Event::State(state) => W::write_state(state),
                crate::socket::Event::Missed(events) => Ok(super::missed(*events)),
            },
        );
        part.into_iter().chain(event).collect()
    }

    fn named(name: &str, part: &str, faults: BTreeSet<String>) -> impl Iterator<Item = String> {
        let name = format!("{part} of `{name}`");
        faults
            .into_iter()
            .map(move |fault| format!("{name}: {fault}"))
    }

    #[must_use]
    pub fn types_of_call<C: Call>() -> Vec<String> {
        let mut known = texts(&C::example());
        known.extend(C::result_example().iter().flat_map(texts));
        let params = made_up::faults::<C::Params>(&known);
        let result = made_up::faults::<C::Result>(&known);
        let refused = made_up::faults::<C::Refused>(&known);
        named(C::NAME, "the parameters", params)
            .chain(named(C::NAME, "the result", result))
            .chain(named(C::NAME, "the refusals", refused))
            .collect()
    }

    #[must_use]
    pub fn types_of_watch<W: Watch>() -> Vec<String> {
        let mut known = texts(&W::part_example());
        known.extend(texts(&W::example()));
        let part = made_up::faults::<W::Part>(&known);
        let state = made_up::faults::<W::State>(&known);
        let refused = made_up::faults::<W::Refused>(&known);
        named(W::NAME, "the part", part)
            .chain(named(W::NAME, "the state", state))
            .chain(named(W::NAME, "the refusals", refused))
            .collect()
    }

    /// # Panics
    /// When there is a fault.
    #[track_caller]
    pub fn no_faults(faults: impl IntoIterator<Item = Vec<String>>) {
        let faults: Vec<String> = faults.into_iter().flatten().collect();
        assert!(faults.is_empty(), "\n{}\n", faults.join("\n"));
    }
}

/// `$type`, or the other one when nothing is said. Not for direct use.
#[doc(hidden)]
#[macro_export]
macro_rules! said_or {
    ([] $other:ty) => {
        $other
    };
    ([$said:ty] $other:ty) => {
        $said
    };
}

/// Who answers a method or has a stream. Not for direct use.
#[doc(hidden)]
#[macro_export]
macro_rules! socket_daemons {
    ($trait:ident $name:ident [$($daemon:ty),+ $(,)?]) => {
        $(impl $crate::api::$trait<$daemon> for $name {})+
    };
}

/// The form of [`declare_api!`](crate::declare_api) with `on: socket;`. Not for direct use.
#[doc(hidden)]
#[macro_export]
macro_rules! declare_socket_api {
    (
        daemons: $daemons:tt;
        table: $table:literal;
        methods {$(
            $(#[$about:meta])*
            $method:ident {
                name: $name:literal,
                params: $params:ty,
                result: $result:ty,
                $(refuses: $refused:ty,)?
                $(then: $then:ident,)?
                handler: $handler:ident,
                $(policy: $policy:expr,)?
                example: $example:expr,
                $(result_example: $result_example:expr,)?
            }
        )*}
        $(streams {$(
            $(#[$stream_about:meta])*
            $stream:ident {
                name: $stream_name:literal,
                $(part: $part:ty, part_example: $part_example:expr,)?
                state: $state:ty,
                $(refuses: $stream_refused:ty,)?
                handler: $watched_by:ident,
                $(policy: $stream_policy:expr,)?
                example: $state_example:expr,
            }
        )*})?
    ) => {
        /// The high byte of every number here.
        pub const TABLE: u8 = $table;

        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Method { $($method),* }
        impl Method {
            pub const ALL: &[Self] = &[$(Self::$method),*];
            pub const fn name(self) -> &'static str {
                match self { $(Self::$method => $name),* }
            }
            #[deny(unreachable_patterns)]
            pub fn parse(name: &str) -> Option<Self> {
                match name { $($name => Some(Self::$method),)* _ => None }
            }
            pub const fn number(self) -> u16 {
                match self { $(Self::$method => <$method as $crate::api::Call>::NUMBER),* }
            }
            /// `None`: this table has no such method.
            pub const fn from_number(number: u16) -> Option<Self> {
                match $crate::api::of_the_macro::place(TABLE, number) {
                    Some(place) if place < Self::ALL.len() => Some(Self::ALL[place]),
                    _ => None,
                }
            }
            /// `None`: the daemon sets no deadline of its own for this method.
            pub const fn policy(self) -> Option<$crate::MethodPolicy> {
                match self { $(Self::$method => $crate::declared!($($policy)?)),* }
            }
            /// The most bytes of the parameters.
            pub const fn most_params(self) -> u32 {
                match self { $(Self::$method => <$method as $crate::api::Call>::MOST_PARAMS),* }
            }
            /// The most bytes of the answer.
            pub const fn most_answer(self) -> u32 {
                match self { $(Self::$method => <$method as $crate::api::Call>::MOST_ANSWER),* }
            }
            /// The stream whose events follow the answer, when the work goes on after it.
            pub const fn then(self) -> Option<Stream> {
                match self { $(Self::$method => $crate::declared!($(Stream::$then)?)),* }
            }
            /// In a caller: the most bytes of what comes for a number that it called this
            /// method with.
            pub const fn most_from_daemon(
                self,
                header: &$crate::socket::FromDaemon,
            ) -> Option<u32> {
                match (header, self.then()) {
                    ($crate::socket::FromDaemon::Answer { .. }, _) => Some(self.most_answer()),
                    (_, Some(stream)) => stream.most_from_daemon(header),
                    (_, None) => None,
                }
            }
            /// Parameters that the daemon can read, written.
            pub fn example(self) -> Result<$crate::socket::Body, $crate::socket::CannotWrite> {
                match self { $(Self::$method => {
                    <$method as $crate::api::Call>::write_params(&<$method as $crate::api::Call>::example())
                }),* }
            }
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Stream { $($($stream),*)? }
        impl Stream {
            pub const ALL: &[Self] = &[$($(Self::$stream),*)?];
            pub const fn name(self) -> &'static str {
                match self { $($(Self::$stream => $stream_name),*)? }
            }
            #[deny(unreachable_patterns)]
            pub fn parse(name: &str) -> Option<Self> {
                match name { $($($stream_name => Some(Self::$stream),)*)? _ => None }
            }
            pub const fn number(self) -> u16 {
                match self { $($(Self::$stream => <$stream as $crate::api::Watch>::NUMBER),*)? }
            }
            /// `None`: this table has no such stream.
            pub const fn from_number(number: u16) -> Option<Self> {
                match $crate::api::of_the_macro::place(TABLE, number) {
                    Some(place) if place < Self::ALL.len() => Some(Self::ALL[place]),
                    _ => None,
                }
            }
            /// The most bytes of what says which part is watched.
            pub const fn most_part(self) -> u32 {
                match self { $($(Self::$stream => <$stream as $crate::api::Watch>::MOST_PART),*)? }
            }
            /// The most bytes of one event.
            pub const fn most_event(self) -> u32 {
                match self { $($(Self::$stream => <$stream as $crate::api::Watch>::MOST_EVENT),*)? }
            }
            /// The most bytes of the end.
            pub const fn most_ended(self) -> u32 {
                match self { $($(Self::$stream => <$stream as $crate::api::Watch>::MOST_ENDED),*)? }
            }
            /// In a caller: the most bytes of what comes for a number that it watches this
            /// stream with.
            pub const fn most_from_daemon(
                self,
                header: &$crate::socket::FromDaemon,
            ) -> Option<u32> {
                match header {
                    $crate::socket::FromDaemon::Answer { .. } => None,
                    $crate::socket::FromDaemon::Event { .. } => Some(self.most_event()),
                    $crate::socket::FromDaemon::Ended { .. } => Some(self.most_ended()),
                }
            }
        }

        /// In a daemon: the most bytes of the body behind a header. `None`: this table has
        /// no such method or stream.
        pub const fn most_from_caller(header: &$crate::socket::FromCaller) -> Option<u32> {
            match *header {
                $crate::socket::FromCaller::Call { method, .. } => {
                    match Method::from_number(method) {
                        Some(method) => Some(method.most_params()),
                        None => None,
                    }
                }
                $crate::socket::FromCaller::Watch { stream, .. } => {
                    match Stream::from_number(stream) {
                        Some(stream) => Some(stream.most_part()),
                        None => None,
                    }
                }
                $crate::socket::FromCaller::Stop { .. } => Some(0),
            }
        }

        /// A call that was read: the method and its parameters.
        pub enum Request { $($method(<$method as $crate::api::Call>::Params)),* }
        /// Names the method only.
        impl ::core::fmt::Debug for Request {
            #[allow(unreachable_code, reason = "a table can have none of them")]
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.write_str(match *self {
                    $(Self::$method(_) => concat!(stringify!($method), "(..)")),*
                })
            }
        }
        impl Request {
            pub fn read(
                method: Method,
                body: &$crate::socket::Body,
            ) -> Result<Self, $crate::socket::CannotRead> {
                let _ = body;
                match method { $(Method::$method => {
                    <$method as $crate::api::Call>::read_params(body).map(Self::$method)
                }),* }
            }
            /// Lets the daemon do it, and writes what it says. After an error the work was
            /// done all the same: send [`lost`]($crate::api::lost).
            pub async fn answer<H: Handler>(
                self,
                handler: &H,
                caller: H::Caller,
            ) -> Result<$crate::socket::Body, $crate::socket::CannotWrite> {
                let _ = (handler, &caller);
                match self { $(Self::$method(params) => {
                    let answer = handler.$handler(params, caller).await;
                    <$method as $crate::api::Call>::write_answer(&answer)
                }),* }
            }
        }

        /// What the daemon does for each method, and what it gives to whoever watches a stream.
        pub trait Handler: Sync {
            /// Who asks, as the listener knows it from the connection. Never read from a
            /// message.
            type Caller: $crate::api::Asks;
            $(fn $handler(
                &self,
                params: $params,
                caller: Self::Caller,
            ) -> impl ::core::future::Future<
                Output = $crate::socket::Answer<
                    <$method as $crate::api::Call>::Result,
                    <$method as $crate::api::Call>::Refused,
                >,
            > + Send;)*
            $($(
                /// Begins to watch it, anew also for a reader that has missed something.
                fn $watched_by(
                    &self,
                    part: <$stream as $crate::api::Watch>::Part,
                    caller: Self::Caller,
                ) -> impl ::core::future::Future<
                    Output = $crate::socket::Answer<
                        <Self::Caller as $crate::api::Asks>::Watched<$stream>,
                        <$stream as $crate::api::Watch>::Refused,
                    >,
                > + Send;
            )*)?
        }

        /// What a caller wants to watch: the stream and the part of it.
        pub enum Watched { $($($stream(<$stream as $crate::api::Watch>::Part)),*)? }
        /// Names the stream only.
        impl ::core::fmt::Debug for Watched {
            #[allow(unreachable_code, reason = "a table can have none of them")]
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.write_str(match *self {
                    $($(Self::$stream(_) => concat!(stringify!($stream), "(..)")),*)?
                })
            }
        }
        impl Watched {
            pub fn read(
                stream: Stream,
                body: &$crate::socket::Body,
            ) -> Result<Self, $crate::socket::CannotRead> {
                let _ = body;
                match stream { $($(Stream::$stream => {
                    <$stream as $crate::api::Watch>::read_part(body).map(Self::$stream)
                }),*)? }
            }
            /// Lets the daemon begin, and gives the listener what it has to send. The error is the
            /// body of the end.
            pub async fn begin<H: Handler>(
                self,
                handler: &H,
                caller: H::Caller,
            ) -> Result<<H::Caller as $crate::api::Asks>::Begun, $crate::socket::Body> {
                let _ = (handler, &caller);
                match self { $($(Self::$stream(part) => {
                    let watched = handler.$watched_by(part, caller).await;
                    $crate::api::of_the_macro::begun::<$stream, H::Caller>(watched)
                }),*)? }
            }
        }

        $(
            $(#[$about])*
            #[derive(Debug, Clone, Copy)]
            pub struct $method;
            impl $crate::api::Call for $method {
                const NAME: &'static str = $name;
                const NUMBER: u16 =
                    $crate::api::of_the_macro::number(TABLE, Method::$method as usize);
                const MOST_PARAMS: u32 =
                    $crate::api::of_the_macro::most_params(Method::$method.policy());
                const MOST_ANSWER: u32 =
                    $crate::api::of_the_macro::most_answer(Method::$method.policy());
                type Params = $params;
                type Result = $result;
                type Refused = $crate::said_or!([$($refused)?] $crate::socket::Never);
                fn example() -> Self::Params { $example }
                $(fn result_example() -> Option<Self::Result> { Some($result_example) })?
            }
            $(impl $crate::api::CallThen for $method { type Then = $then; })?
            $crate::socket_daemons!(CallTo $method $daemons);
        )*

        $($(
            $(#[$stream_about])*
            #[derive(Debug, Clone, Copy)]
            pub struct $stream;
            impl $crate::api::Watch for $stream {
                const NAME: &'static str = $stream_name;
                const NUMBER: u16 =
                    $crate::api::of_the_macro::number(TABLE, Stream::$stream as usize);
                const MOST_PART: u32 =
                    $crate::socket_policy!($($stream_policy)?).part_bytes;
                const MOST_EVENT: u32 =
                    $crate::socket_policy!($($stream_policy)?).event_bytes;
                type Part = $crate::said_or!([$($part)?] ());
                type State = $state;
                type Refused = $crate::said_or!([$($stream_refused)?] $crate::socket::Never);
                fn part_example() -> Self::Part { $($part_example)? }
                fn example() -> Self::State { $state_example }
            }
            $crate::socket_daemons!(WatchOf $stream $daemons);
        )*)?

        #[cfg(test)]
        mod crosses_the_socket {
            use $crate::api::of_the_macro as check;
            #[test]
            fn every_example_is_read_as_it_was_written() {
                check::no_faults([
                    $(check::examples_of_call::<super::$method>(),)*
                    $($(check::examples_of_watch::<super::$stream>(),)*)?
                ]);
            }
            /// With every `Option` empty, and with every variant.
            #[test]
            fn every_type_is_written_as_it_is_read() {
                check::no_faults([
                    $(check::types_of_call::<super::$method>(),)*
                    $($(check::types_of_watch::<super::$stream>(),)*)?
                ]);
            }
            #[test]
            fn every_number_leads_back() {
                for method in super::Method::ALL {
                    assert_eq!(super::Method::from_number(method.number()), Some(*method));
                    assert_eq!(super::Method::parse(method.name()), Some(*method));
                }
                for stream in super::Stream::ALL {
                    assert_eq!(super::Stream::from_number(stream.number()), Some(*stream));
                    assert_eq!(super::Stream::parse(stream.name()), Some(*stream));
                }
            }
        }
    };
}

/// Not for direct use.
#[doc(hidden)]
#[macro_export]
macro_rules! socket_policy {
    () => {
        $crate::api::StreamPolicy::DEFAULT
    };
    ($policy:expr) => {
        $policy
    };
}

/// Says that a crate is on the socket. Once, at the top of an api crate:
///
/// ```ignore
/// shelllist_daemon_core::on_socket! {
///     tables: [methods, power::battery];
///     sources: ["src"];
/// }
/// ```
///
/// It makes `OPENING`, for the [`Daemon`](crate::api::Daemon)s of the crate: its name, and its
/// fingerprint from the build script, which is one line, see
/// [`build_script`](crate::socket::build_script).
///
/// `tables` names the module of every table. Two with the same number do not compile, so that
/// a daemon that answers both can tell their methods apart.
///
/// `sources` are the files and folders of the crate that are on the socket already. A test
/// that this writes holds them to the rules of `src/rules.rs`, for which the crate has this among
/// its `dev-dependencies`, with the right path:
///
/// ```toml
/// shelllist-daemon-core = { path = "…", features = ["rules"] }
/// ```
#[macro_export]
macro_rules! on_socket {
    (
        tables: [$($($table:ident)::+),+ $(,)?];
        sources: [$($source:literal),+ $(,)?];
    ) => {
        /// This api as this build has it. Both ends of a connection must have the same.
        pub const OPENING: $crate::socket::Opening = $crate::socket::Opening::of(
            env!("CARGO_PKG_NAME"),
            env!(
                "API_FINGERPRINT",
                "build.rs calls `shelllist_daemon_core::socket::build_script()`",
            ),
        );
        const _: () = $crate::api::of_the_macro::one_number_each(&[$($($table)::+::TABLE),+]);
        #[cfg(test)]
        mod is_on_the_socket {
            #[test]
            fn the_sources_keep_the_rules() {
                $crate::rules::assert_kept(env!("CARGO_MANIFEST_DIR"), &[$($source),+]);
            }
        }
    };
}
