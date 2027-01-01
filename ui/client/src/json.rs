//! Lines of JSON on a connection: what a request and an answer look like there, and who is
//! behind the ids in them. The other transport is `framed`.

use std::borrow::Cow;
use std::io;
use std::os::unix::net::UnixStream;
use std::sync::Arc;

use async_io::Async;
use futures::AsyncWriteExt as _;
use serde::Deserialize;
use serde_json::value::RawValue;
use shelllist_daemon_core::{
    ApiIdentity, ClientMessage, ClientRequest, ServerMessage, WireError, read_body,
};

use crate::Limits;
use crate::error::{Error, Failed, NotSent, Why, describe};
use crate::inbox::{Inbox, Post};
use crate::lines::Lines;
use crate::machine::{CallId, ControlId, Presence, Request};
use crate::shared::{Listener, Pending, Shared, State, Wire};

/// A daemon that speaks lines of JSON.
pub(crate) struct Json {
    pub(crate) api: ApiIdentity,
}

/// The daemon's envelope as text, for whoever knows its type.
pub(crate) type Reply = Result<Box<RawValue>, Error>;

pub(crate) struct Line {
    /// Until it is written.
    pub(crate) text: String,
    pub(crate) done: Box<dyn FnOnce(Reply) + Send>,
}

impl Pending for Line {
    fn fail(self, failed: Failed) {
        (self.done)(Err(match failed {
            Failed::NotSent(why) => Error::NotSent(why),
            Failed::Unknown(why) => Error::Unknown(why),
        }));
    }
}

/// The reader of a subscription, whatever type its events have.
pub(crate) trait Reader: Listener {
    fn began(&self);
    fn refused(&self, error: Error);
    fn event(&self, text: &str);
}

/// What every reply and event of a daemon says of itself.
#[derive(Deserialize)]
struct Envelope<'a> {
    #[serde(borrow)]
    protocol: Cow<'a, str>,
    version: u32,
    subscription_id: Option<Cow<'a, str>>,
}

impl Wire for Json {
    type Wanted = Vec<String>;
    type Name = String;
    type Pending = Line;
    type Reader = dyn Reader;
    type Open = ();
    type Reading = Lines;
    type Sending = String;

    fn name(&self) -> &str {
        self.api.protocol
    }

    /// Nobody says who he is before the first answer.
    async fn open(&self, _: &Limits, _: &Async<UnixStream>) -> Result<(), Why> {
        Ok(())
    }

    fn reading(limits: &Limits) -> Lines {
        Lines::new(limits.line_bytes)
    }

    fn read(shared: &Shared<Self>, lines: &mut Lines, bytes: &[u8]) -> Result<(), Why> {
        lines.push(bytes);
        while let Some(line) = lines
            .next()
            .map_err(|error| Why::Broken(error.to_string()))?
        {
            shared.line(line)?;
        }
        Ok(())
    }

    /// The next line with its end.
    fn next(state: &mut State<Self>, now: u64) -> Option<String> {
        loop {
            let request = match state.machine.next_request(now)? {
                Request::Call(id) => match state.calls.get_mut(&id) {
                    Some(pending) => return Some(std::mem::take(&mut pending.text)),
                    None => continue,
                },
                Request::Subscribe(id, streams) => ClientRequest::Subscribe {
                    id: id.to_wire(),
                    streams,
                },
                Request::Cancel(id, name) => ClientRequest::Cancel {
                    id: id.to_wire(),
                    request_id: name,
                },
            };
            let request = ClientMessage {
                request,
                route: None,
            };
            if let Ok(line) = to_line(&request) {
                return Some(line);
            }
        }
    }

    async fn send(mut stream: &Async<UnixStream>, line: String) -> io::Result<()> {
        stream.write_all(line.as_bytes()).await
    }
}

impl Shared<Json> {
    /// A line from the daemon. An error ends the connection.
    fn line(&self, line: &str) -> Result<(), Why> {
        if line.trim().is_empty() {
            return Ok(());
        }
        let message = ServerMessage::parse(line)
            .map_err(|error| Why::Broken(format!("not a message: {}", describe(&error))))?;
        match message {
            ServerMessage::Response { id, result, .. } => {
                let reply = match result {
                    Ok(reply) => match self.is_ours(reply.get()) {
                        Ok(_) => Ok(reply),
                        Err(Some(why)) => {
                            self.foreign(why);
                            return Ok(());
                        }
                        // Whoever asked is told that it cannot be read.
                        Err(None) => Ok(reply),
                    },
                    Err(refusal) => Err(refusal.into()),
                };
                if let Some(id) = CallId::from_wire(&id) {
                    self.answered(id, reply);
                } else if let Some(id) = ControlId::from_wire(&id) {
                    self.controlled(id, reply);
                }
            }
            ServerMessage::Event { stream, event, .. } => {
                let name = match self.is_ours(event.get()) {
                    Ok(envelope) => envelope.subscription_id,
                    Err(Some(why)) => {
                        self.foreign(why);
                        return Ok(());
                    }
                    // Those who listen there are told that they missed something.
                    Err(None) => None,
                };
                let state = self.lock();
                let ids = state.machine.event(name.as_deref(), &stream);
                let readers = ids.iter().filter_map(|id| state.readers.get(id).cloned());
                let readers: Vec<_> = readers.collect();
                drop(state);
                for reader in readers {
                    reader.event(event.get());
                }
            }
            // It does not say which request it could not read, so somebody would wait
            // for nothing.
            ServerMessage::ProtocolError(error) => {
                return Err(Why::Broken(format!("it could not read a request: {error}")));
            }
            ServerMessage::TransportError(error) => return Err(Why::Broken(error)),
            ServerMessage::Other(kind) => {
                log::debug!("{} sent a line of kind {kind}", self.wire.api.protocol);
            }
        }
        Ok(())
    }

    /// `Some` if it is another protocol, `None` if it is not readable at all.
    fn is_ours<'a>(&self, text: &'a str) -> Result<Envelope<'a>, Option<Why>> {
        let envelope: Envelope<'_> = serde_json::from_str(text).map_err(|_| None)?;
        if envelope.protocol == self.wire.api.protocol && envelope.version == self.wire.api.version
        {
            return Ok(envelope);
        }
        Err(Some(Why::OtherApi {
            protocol: envelope.protocol.into_owned(),
            version: envelope.version,
        }))
    }

    fn foreign(&self, why: Why) {
        if self.presence() == Presence::Away(why.clone()) {
            return;
        }
        log::error!(
            "{} {} is expected, and {why}",
            self.wire.api.protocol,
            self.wire.api.version
        );
        let now = self.now();
        self.change(|machine, words| machine.foreign(now, why, words));
    }

    fn answered(&self, id: CallId, reply: Reply) {
        let mut state = self.lock();
        let waits = state.machine.answered(id);
        let pending = state.calls.remove(&id).filter(|_| waits);
        drop(state);
        // Reads the result into its type, here and not on the thread that draws.
        if let Some(pending) = pending {
            (pending.done)(reply);
        }
    }

    fn controlled(&self, id: ControlId, reply: Reply) {
        #[derive(Deserialize)]
        struct Subscribed {
            subscription: Subscription,
        }
        #[derive(Deserialize)]
        struct Subscription {
            id: String,
        }
        let name = reply.and_then(|reply| {
            let body: Result<Subscribed, WireError> = read_body(self.wire.api, reply.get());
            Ok(body?.subscription.id)
        });
        let now = self.now();
        let mut state = self.lock();
        // The end of a subscription has another answer, or none; nobody is told of it.
        let (sub, error) = match name {
            Ok(name) => (state.machine.accepted(id, name), None),
            Err(error) => (state.machine.refused(now, id), Some(error)),
        };
        let reader = sub.and_then(|it| state.readers.get(&it).cloned());
        drop(state);
        match (reader, error) {
            (Some(reader), None) => reader.began(),
            (Some(reader), Some(error)) => {
                log::warn!("{} refused a subscription: {error}", self.wire.api.protocol);
                reader.refused(error);
            }
            (None, _) => {}
        }
    }
}

/// How the numbers are written in the messages.
trait Numbered: Sized {
    const PREFIX: &'static str;
    fn number(&self) -> u64;
    fn from_number(number: u64) -> Self;

    fn to_wire(&self) -> String {
        format!("{}{}", Self::PREFIX, self.number())
    }

    fn from_wire(id: &str) -> Option<Self> {
        let number = id.strip_prefix(Self::PREFIX)?.parse().ok()?;
        Some(Self::from_number(number))
    }
}

impl Numbered for CallId {
    const PREFIX: &'static str = "call-";
    fn number(&self) -> u64 {
        self.0
    }
    fn from_number(number: u64) -> Self {
        Self(number)
    }
}

impl Numbered for ControlId {
    const PREFIX: &'static str = "control-";
    fn number(&self) -> u64 {
        self.0
    }
    fn from_number(number: u64) -> Self {
        Self(number)
    }
}

/// The text of a call with its end, or why there is none.
pub(crate) fn call_line<C: shelllist_daemon_core::Call>(
    id: CallId,
    params: &C::Params,
    longest: usize,
) -> Result<String, NotSent>
where
    C::Params: serde::Serialize,
{
    let message = ClientMessage::call::<C>(id.to_wire(), params, None);
    let line = message.and_then(|it| to_line(&it));
    let line = line.map_err(|_| NotSent::Unwritable)?;
    // The daemon does not count the line feed.
    if line.len() > longest + 1 {
        return Err(NotSent::TooLarge);
    }
    Ok(line)
}

fn to_line(message: &ClientMessage) -> serde_json::Result<String> {
    let mut line = serde_json::to_string(message)?;
    line.push('\n');
    Ok(line)
}

/// Reads events of one type into an inbox.
pub(crate) struct Typed<E, F> {
    pub(crate) post: Arc<Post<Inbox<E>>>,
    pub(crate) read: F,
}

impl<E, F> Listener for Typed<E, F>
where
    E: Send + 'static,
    F: Send + Sync + 'static,
{
    fn away(&self, why: Why) {
        self.post.put(|it| it.away(why));
    }

    fn close(&self) {
        self.post.close();
    }
}

impl<E, F> Reader for Typed<E, F>
where
    E: Send + 'static,
    F: Fn(&str) -> Result<Option<E>, WireError> + Send + Sync + 'static,
{
    fn began(&self) {
        self.post.put(Inbox::began);
    }

    fn refused(&self, error: Error) {
        self.post.put(|it| it.refused(error));
    }

    fn event(&self, text: &str) {
        match (self.read)(text) {
            Ok(Some(event)) => self.post.put(|it| it.event(event, text.len())),
            // Of a newer daemon, to be passed over.
            Ok(None) => {}
            Err(error) => {
                log::warn!("an event cannot be read: {}", describe(&error));
                self.post.put(|it| it.missed(1));
            }
        }
    }
}
