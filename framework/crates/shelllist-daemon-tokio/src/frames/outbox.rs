//! What one connection still has to send, and which of its numbers are open.
//!
//! Everything about the order of frames is decided here, under one lock: a number has one
//! last frame and nothing after it, whoever comes first. It reads and writes no socket.
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use shelllist_daemon_core::{
    api,
    socket::{Body, Ended, NotDone, Outgoing, Refused},
};
use tokio::sync::{Notify, oneshot};

use super::{
    FrameLimits,
    places::Place,
    shares::{BESIDE, Part, SMALL, Share, Shares, Unsent},
};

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
    of_all: Part,
}

impl Watching {
    fn new(of_all: Part) -> (Self, Arc<Notify>) {
        let caught_up = Arc::new(Notify::new());
        let watching = Self {
            unsent: 0,
            bytes: 0,
            missed: None,
            caught_up: caught_up.clone(),
            of_all,
        };
        (watching, caught_up)
    }
}

struct Open {
    /// Dropped with this, and that tells the one who works for the number.
    _over: oneshot::Sender<()>,
    watching: Option<Watching>,
}

enum Waiting {
    /// An answer or an end.
    Last(Outgoing, Holds),
    /// The whole state. It is never left out: what a watch begins with must come.
    State(Outgoing, Unsent),
    Event {
        number: u64,
        frame: Outgoing,
        bytes: usize,
        unsent: Unsent,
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
    /// Those that are open, and those whose end is in the queue.
    watches: usize,
    /// How many answers and ends are in the queue.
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

/// A frame on its way out. What it holds is free when it is written.
pub(super) struct Leaving {
    pub(super) frame: Outgoing,
    _holds: Holds,
}

/// What a frame takes from others until it is written.
#[derive(Default)]
pub(super) struct Holds {
    /// Among the calls, if it is an answer.
    _place: Option<Arc<Place>>,
    /// Among the watches, if it is an end that the service gave: it can be long.
    watch: Option<Part>,
    _unsent: Option<Unsent>,
}

impl Holds {
    fn bytes(unsent: Unsent) -> Self {
        Self {
            _unsent: Some(unsent),
            ..Self::default()
        }
    }
}

pub(super) struct Outbox {
    most_watches: usize,
    most_events: usize,
    most_bytes: usize,
    most_lasts: usize,
    all_watches: Arc<Share>,
    /// Of this caller and of all. Of states and events:
    unsent: [Arc<Share>; 2],
    /// And of answers.
    answers: [Arc<Share>; 2],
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

    fn last(&mut self, frame: Outgoing, holds: Holds) {
        self.queue.push_back(Waiting::Last(frame, holds));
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
    pub(super) fn new(limits: &FrameLimits, all: &Shares) -> Self {
        Self {
            most_watches: limits.watches,
            most_events: limits.unsent_events,
            most_bytes: limits.unsent_event_bytes,
            most_lasts: limits.unsent_ends,
            all_watches: all.watches.clone(),
            unsent: [Share::new(None, limits.unsent_bytes), all.unsent.clone()],
            answers: [
                Share::new(None, limits.all_answer_bytes / 2),
                all.answers.clone(),
            ],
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

    /// `None` when there are too many, here or in all, or too much waits to be written.
    fn may_watch(&self, state: &State) -> Option<Part> {
        let full =
            state.watches >= self.most_watches || self.unsent.iter().any(|it| it.is_used_up());
        (!full).then(|| self.all_watches.take(1))?
    }

    /// `None` when there are too many. The other part is told after every gap.
    pub(super) fn open_watch(&self, number: u64) -> Option<(Over, Arc<Notify>)> {
        let mut state = self.lock();
        let (watching, caught_up) = Watching::new(self.may_watch(&state)?);
        Some((Self::open(&mut state, number, Some(watching)), caught_up))
    }

    /// What was turned away gets its last frame without ever being open.
    pub(super) fn turn_away_call(&self, number: u64, why: NotDone) {
        let frame = Outgoing::answer(number, api::refusal(&Refused::NotDone(why)));
        self.lock().last(frame, Holds::default());
        self.filled.notify_one();
    }

    pub(super) fn turn_away_watch(&self, number: u64, why: NotDone) {
        let ended = match why {
            NotDone::Stopping => Ended::Closing,
            why => Ended::Refused(Refused::NotDone(why)),
        };
        let frame = Outgoing::ended(number, api::ended(&ended));
        self.lock().last(frame, Holds::default());
        self.filled.notify_one();
    }

    /// `Stop` for a number that is over crossed with its last frame, and means nothing.
    pub(super) fn stop(&self, number: u64) -> Result<(), Misused> {
        let mut state = self.lock();
        if state.used.is_none_or(|used| number > used) {
            return Err(Misused::Stop);
        }
        if state.close(number).is_some() {
            let frame = Outgoing::ended(number, api::ended(&Ended::Stopped));
            state.last(frame, Holds::default());
            drop(state);
            self.filled.notify_one();
        }
        Ok(())
    }

    /// How many more last frames may wait for the caller. While there are too many, this waits.
    pub(super) async fn room(&self) -> usize {
        loop {
            let lasts = self.lock().lasts;
            match self.most_lasts.checked_sub(lasts) {
                None | Some(0) => self.emptied.notified().await,
                Some(room) => return room,
            }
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
            let frame = Outgoing::ended(number, api::ended(&Ended::Closing));
            state.last(frame, Holds::default());
        }
        drop(state);
        self.filled.notify_one();
    }

    /// The caller has gone. What waits for it is dropped, and what its numbers have is free, also
    /// while work goes on that still knows this.
    pub(super) fn leave(&self) {
        let mut state = self.lock();
        let waited = std::mem::take(&mut state.queue);
        let open = std::mem::take(&mut state.open);
        (state.watches, state.lasts) = (0, 0);
        drop(state);
        // Long bodies are wiped here. Nobody has to wait for that.
        drop((waited, open));
    }

    // For those who work for a number. What comes after its last frame is dropped.

    /// What an answer holds. `None` when too many bytes of answers wait, and this is not a small
    /// one: then it cannot be kept.
    pub(super) fn room_for_answer(&self, answer: &Body, place: Arc<Place>) -> Option<Holds> {
        let size = answer.length() as usize;
        let unsent = if size > SMALL {
            Some(Unsent::take(&self.answers, size)?)
        } else {
            None
        };
        Some(Holds {
            _place: Some(place),
            _unsent: unsent,
            ..Holds::default()
        })
    }

    pub(super) fn answer(&self, number: u64, answer: Body, holds: Holds) {
        let mut state = self.lock();
        if state.close(number).is_some() {
            state.last(Outgoing::answer(number, answer), holds);
            drop(state);
            self.filled.notify_one();
        }
    }

    /// The result of a call whose work goes on: from here on its number is a watch. `None`
    /// when it is over, because it was stopped before or cannot be watched now.
    pub(super) fn answer_and_go_on(
        &self,
        number: u64,
        answer: Body,
        holds: Holds,
    ) -> Option<Arc<Notify>> {
        let mut state = self.lock();
        if !state.open.contains_key(&number) {
            return None;
        }
        state.last(Outgoing::answer(number, answer), holds);
        let of_all = if state.closing {
            Err(Ended::Closing)
        } else {
            let busy = Ended::Refused(Refused::NotDone(NotDone::Busy));
            self.may_watch(&state).ok_or(busy)
        };
        let caught_up = match of_all {
            Err(ended) => {
                state.close(number);
                let frame = Outgoing::ended(number, api::ended(&ended));
                state.last(frame, Holds::default());
                None
            }
            Ok(of_all) => {
                let (watching, caught_up) = Watching::new(of_all);
                state.watches += 1;
                state.open.get_mut(&number)?.watching = Some(watching);
                Some(caught_up)
            }
        };
        drop(state);
        self.filled.notify_one();
        caught_up
    }

    pub(super) fn end(&self, number: u64, ended: Body) {
        let mut state = self.lock();
        if let Some(open) = state.open.remove(&number) {
            // It must come, and it can have `api::MOST_ENDED` bytes. So its place is not free
            // before it is written, and there are no more of these than watches.
            let holds = Holds {
                watch: open.watching.map(|it| it.of_all),
                ..Holds::default()
            };
            state.last(Outgoing::ended(number, ended), holds);
            drop(state);
            self.filled.notify_one();
        }
    }

    /// Waits until a state of so many bytes may be unsent, and keeps the room for it.
    pub(super) async fn room_for_state(&self, size: usize) -> Unsent {
        Unsent::wait(&self.unsent, size + BESIDE).await
    }

    /// The whole state: the first event, and the one that follows a gap. Whether it was taken:
    /// not when too much waits to be written. Do not keep it then. `room` is what was kept for
    /// it.
    #[must_use]
    pub(super) fn state(&self, number: u64, event: Arc<Body>, room: Option<Unsent>) -> bool {
        let mut state = self.lock();
        let Some(watching) = state.watching(number) else {
            return true;
        };
        let size = event.length() as usize;
        let unsent = match room {
            Some(room) => room.resized(size + BESIDE),
            None => Unsent::take(&self.unsent, size + BESIDE),
        };
        let Some(unsent) = unsent else {
            return false;
        };
        watching.missed = None;
        let frame = Outgoing::event(number, event);
        state.queue.push_back(Waiting::State(frame, unsent));
        drop(state);
        self.filled.notify_one();
        true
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
        let has_room = !full && watching.missed.is_none();
        if let Some(unsent) = has_room
            .then(|| Unsent::take(&self.unsent, bytes + BESIDE))
            .flatten()
        {
            watching.unsent += 1;
            watching.bytes += bytes;
            state.queue.push_back(Waiting::Event {
                number,
                frame: Outgoing::event(number, event),
                bytes,
                unsent,
            });
        } else {
            state.fall_behind(number, 1);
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
            let (frame, holds) = match waiting {
                Waiting::Last(frame, holds) => {
                    state.lasts -= 1;
                    state.watches -= usize::from(holds.watch.is_some());
                    self.emptied.notify_one();
                    (frame, holds)
                }
                Waiting::State(frame, unsent) => (frame, Holds::bytes(unsent)),
                Waiting::Event {
                    number,
                    frame,
                    bytes,
                    unsent,
                } => {
                    if let Some(watching) = state.watching(number) {
                        watching.unsent -= 1;
                        watching.bytes -= bytes;
                    }
                    (frame, Holds::bytes(unsent))
                }
                Waiting::Gap(number) => {
                    // It may have ended meanwhile.
                    let Some(watching) = state.watching(number) else {
                        continue;
                    };
                    let missed = watching.missed.unwrap_or_default();
                    watching.caught_up.notify_one();
                    let frame = Outgoing::event(number, api::missed(missed));
                    (frame, Holds::default())
                }
            };
            return Next::Write(Leaving {
                frame,
                _holds: holds,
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
