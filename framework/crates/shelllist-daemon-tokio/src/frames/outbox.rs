//! What one connection still has to send, and which of its numbers are open.
//!
//! Everything about the order of frames is decided here, under one lock: a number has one
//! last frame and nothing after it, whoever comes first. It reads and writes no socket.
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use shelllist_daemon_core::socket::{
    Answer, Body, Ended, Event, Never, NotDone, Outgoing, Refused,
};
use tokio::sync::{Notify, oneshot};

use super::{FrameLimits, places::Place};

/// Room for what the listener says itself, which has no content of a service in it.
const OWN_WORDS: u32 = 64;

/// What the listener answers itself. `E` and the result are not in it, so these bytes are
/// right for every method.
pub(super) fn refusal(refused: Refused<Never>) -> Body {
    let answer: Answer<(), Never> = Err(refused);
    Body::write(&answer, OWN_WORDS).expect("a refusal of the listener is a few bytes")
}

/// The end that the listener says itself, for every stream.
pub(super) fn end(ended: &Ended<Never>) -> Body {
    Body::write(ended, OWN_WORDS).expect("an end of the listener is a few bytes")
}

/// A caller that does not keep to the numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Misused {
    /// Not above all earlier ones.
    Number,
    /// `Stop` for a number that was never used.
    Stop,
}

/// Resolves when the number has had its last frame.
pub(super) type Over = oneshot::Receiver<()>;

struct Watching {
    /// Events in the queue, without the state.
    unsent: usize,
    bytes: usize,
    /// How many events were left out, while it is behind.
    missed: Option<u64>,
    /// Told when everything from before the gap is written, and `Missed` comes next.
    caught_up: Arc<Notify>,
}

struct Open {
    /// Dropped with this, and that tells the one who works for the number.
    _over: oneshot::Sender<()>,
    watching: Option<Watching>,
}

enum Waiting {
    /// The last frame of a number.
    Last(Outgoing, Option<Arc<Place>>),
    /// The whole state. It is never left out: what a watch begins with must come.
    State(Outgoing),
    Event {
        number: u64,
        frame: Outgoing,
        bytes: usize,
    },
    /// Here events of this number were left out.
    Gap(u64),
}

#[derive(Default)]
struct State {
    queue: VecDeque<Waiting>,
    open: HashMap<u64, Open>,
    /// The highest number that the caller has used.
    used: Option<u64>,
    watches: usize,
    /// How many last frames are in the queue.
    lasts: usize,
    closing: bool,
}

/// What the writer does next.
enum Next {
    Write(Leaving),
    Wait,
    /// The daemon is going away, and everybody has had their last frame.
    Done,
}

/// A frame on its way out. Its place is free when it is written.
pub(super) struct Leaving {
    pub(super) frame: Outgoing,
    _place: Option<Arc<Place>>,
}

pub(super) struct Outbox {
    most_watches: usize,
    most_events: usize,
    most_bytes: usize,
    most_lasts: usize,
    state: Mutex<State>,
    /// For the writer: there is something.
    filled: Notify,
    /// For the reader: there is room again for what its frames lead to.
    emptied: Notify,
}

impl State {
    fn watching(&mut self, number: u64) -> Option<&mut Watching> {
        self.open.get_mut(&number)?.watching.as_mut()
    }

    fn last(&mut self, frame: Outgoing, place: Option<Arc<Place>>) {
        self.queue.push_back(Waiting::Last(frame, place));
        self.lasts += 1;
    }

    /// Whether it was open. Its worker is told.
    fn close(&mut self, number: u64) -> Option<Open> {
        let open = self.open.remove(&number)?;
        self.watches -= usize::from(open.watching.is_some());
        Some(open)
    }

    /// Leaves out all events of a number that wait, and remembers how many.
    fn fall_behind(&mut self, number: u64, more: u64) {
        let Some(watching) = self.watching(number) else {
            return;
        };
        if let Some(missed) = &mut watching.missed {
            *missed = missed.saturating_add(more);
            return;
        }
        watching.missed = Some(more.saturating_add(watching.unsent as u64));
        watching.unsent = 0;
        watching.bytes = 0;
        self.queue
            .retain(|it| !matches!(it, Waiting::Event { number: of, .. } if *of == number));
        self.queue.push_back(Waiting::Gap(number));
    }
}

impl Outbox {
    pub(super) fn new(limits: &FrameLimits) -> Self {
        Self {
            most_watches: limits.watches,
            most_events: limits.unsent_events,
            most_bytes: limits.unsent_event_bytes,
            most_lasts: limits.unsent_ends,
            state: Mutex::default(),
            filled: Notify::new(),
            emptied: Notify::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // For the reader.

    /// The caller uses a number for the first time.
    pub(super) fn begin(&self, number: u64) -> Result<(), Misused> {
        let mut state = self.lock();
        if state.used.is_some_and(|used| number <= used) {
            return Err(Misused::Number);
        }
        state.used = Some(number);
        Ok(())
    }

    fn open(state: &mut State, number: u64, watching: Option<Watching>) -> Over {
        let (sender, over) = oneshot::channel();
        state.watches += usize::from(watching.is_some());
        let open = Open {
            _over: sender,
            watching,
        };
        state.open.insert(number, open);
        over
    }

    pub(super) fn open_call(&self, number: u64) -> Over {
        Self::open(&mut self.lock(), number, None)
    }

    /// `None` when there are too many. The other part is told after every gap.
    pub(super) fn open_watch(&self, number: u64) -> Option<(Over, Arc<Notify>)> {
        let mut state = self.lock();
        if state.watches >= self.most_watches {
            return None;
        }
        let caught_up = Arc::new(Notify::new());
        let watching = Watching {
            unsent: 0,
            bytes: 0,
            missed: None,
            caught_up: caught_up.clone(),
        };
        Some((Self::open(&mut state, number, Some(watching)), caught_up))
    }

    /// What was turned away gets its last frame without ever being open.
    pub(super) fn turn_away_call(&self, number: u64, why: NotDone) {
        let frame = Outgoing::answer(number, refusal(Refused::NotDone(why)));
        self.lock().last(frame, None);
        self.filled.notify_one();
    }

    pub(super) fn turn_away_watch(&self, number: u64, why: NotDone) {
        let ended = match why {
            NotDone::Stopping => Ended::Closing,
            why => Ended::Refused(Refused::NotDone(why)),
        };
        let frame = Outgoing::ended(number, end(&ended));
        self.lock().last(frame, None);
        self.filled.notify_one();
    }

    /// `Stop` for a number that is over crossed with its last frame, and means nothing.
    pub(super) fn stop(&self, number: u64) -> Result<(), Misused> {
        let mut state = self.lock();
        if state.used.is_none_or(|used| number > used) {
            return Err(Misused::Stop);
        }
        if state.close(number).is_some() {
            let frame = Outgoing::ended(number, end(&Ended::Stopped));
            state.last(frame, None);
            drop(state);
            self.filled.notify_one();
        }
        Ok(())
    }

    /// Waits while the caller has too many last frames to read.
    pub(super) async fn room(&self) {
        while self.lock().lasts >= self.most_lasts {
            self.emptied.notified().await;
        }
    }

    pub(super) fn is_closing(&self) -> bool {
        self.lock().closing
    }

    /// The daemon is going away. Watches end now. Calls may still be answered.
    pub(super) fn close(&self) {
        let mut state = self.lock();
        state.closing = true;
        let open = state.open.iter();
        let watches = open.filter_map(|(number, it)| it.watching.as_ref().map(|_| *number));
        for number in watches.collect::<Vec<_>>() {
            state.close(number);
            let frame = Outgoing::ended(number, end(&Ended::Closing));
            state.last(frame, None);
        }
        drop(state);
        self.filled.notify_one();
    }

    // For those who work for a number. What comes after its last frame is dropped.

    pub(super) fn answer(&self, number: u64, answer: Body, place: Option<Arc<Place>>) {
        let mut state = self.lock();
        if state.close(number).is_some() {
            state.last(Outgoing::answer(number, answer), place);
            drop(state);
            self.filled.notify_one();
        }
    }

    pub(super) fn end(&self, number: u64, ended: Body) {
        let mut state = self.lock();
        if state.close(number).is_some() {
            state.last(Outgoing::ended(number, ended), None);
            drop(state);
            self.filled.notify_one();
        }
    }

    /// The whole state: the first event, and the one that follows a gap.
    pub(super) fn state(&self, number: u64, event: Arc<Body>) {
        let mut state = self.lock();
        if let Some(watching) = state.watching(number) {
            watching.missed = None;
            let frame = Outgoing::event(number, event);
            state.queue.push_back(Waiting::State(frame));
            drop(state);
            self.filled.notify_one();
        }
    }

    pub(super) fn event(&self, number: u64, event: Arc<Body>) {
        let mut state = self.lock();
        let Some(watching) = state.watching(number) else {
            return;
        };
        let bytes = event.length() as usize;
        // One event always has room, however large it is.
        let full = watching.unsent >= self.most_events
            || (watching.unsent > 0 && watching.bytes + bytes > self.most_bytes);
        if full || watching.missed.is_some() {
            state.fall_behind(number, 1);
        } else {
            watching.unsent += 1;
            watching.bytes += bytes;
            state.queue.push_back(Waiting::Event {
                number,
                frame: Outgoing::event(number, event),
                bytes,
            });
        }
        drop(state);
        self.filled.notify_one();
    }

    /// The service has lost events itself. That is the same as a reader who was too slow.
    pub(super) fn lost(&self, number: u64, count: u64) {
        self.lock().fall_behind(number, count);
        self.filled.notify_one();
    }

    pub(super) fn is_behind(&self, number: u64) -> bool {
        let mut state = self.lock();
        state.watching(number).is_some_and(|it| it.missed.is_some())
    }

    // For the writer.

    /// The next frame. `None` when the daemon is going away and all is said.
    pub(super) async fn next(&self) -> Option<Leaving> {
        loop {
            match self.take() {
                Next::Write(leaving) => return Some(leaving),
                Next::Wait => self.filled.notified().await,
                Next::Done => return None,
            }
        }
    }

    fn take(&self) -> Next {
        let mut state = self.lock();
        while let Some(waiting) = state.queue.pop_front() {
            let (frame, place) = match waiting {
                Waiting::Last(frame, place) => {
                    state.lasts -= 1;
                    self.emptied.notify_one();
                    (frame, place)
                }
                Waiting::State(frame) => (frame, None),
                Waiting::Event {
                    number,
                    frame,
                    bytes,
                } => {
                    if let Some(watching) = state.watching(number) {
                        watching.unsent -= 1;
                        watching.bytes -= bytes;
                    }
                    (frame, None)
                }
                Waiting::Gap(number) => {
                    // It may have ended meanwhile.
                    let Some(watching) = state.watching(number) else {
                        continue;
                    };
                    let missed = watching.missed.unwrap_or_default();
                    watching.caught_up.notify_one();
                    let event = Body::write(&Event::<Never>::Missed(missed), OWN_WORDS)
                        .expect("a number is a few bytes");
                    (Outgoing::event(number, event), None)
                }
            };
            return Next::Write(Leaving {
                frame,
                _place: place,
            });
        }
        if state.closing && state.open.is_empty() {
            Next::Done
        } else {
            Next::Wait
        }
    }
}

#[cfg(test)]
#[path = "outbox_tests.rs"]
mod tests;
