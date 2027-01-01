//! What waits for the reader of a subscription: bounded, and honest about what is lost.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use crate::error::{Error, Why};

/// What a subscription has to say, in order.
///
/// `R` is how a refusal is told, see `Refused`.
///
/// **From a daemon that speaks frames** nobody has to read the state: it comes by itself, as
/// the [`Update::Event`] after each `Began` and after each `Missed`.
#[derive(Debug, Clone, PartialEq)]
pub enum Update<E, R = Error> {
    /// The daemon has taken the subscription: for the first time, or again after it was
    /// away. **Read the state now.** What happened before is not told.
    Began,
    /// An event.
    Event(E),
    /// So many events were lost, because they came faster than they were read, or
    /// because they could not be understood. Read the state now. The events that follow
    /// are newer than the lost ones.
    Missed(u64),
    /// The daemon is away. Nothing comes before the next [`Update::Began`].
    Away(Why),
    /// The daemon does not give this subscription. It is asked again after a while, and
    /// [`Update::Began`] follows if it changes its mind.
    Refused(R),
}

/// The updates that were not read yet.
#[derive(Debug)]
pub(crate) struct Inbox<E, R = Error> {
    /// With the size of the text it was made from.
    waiting: VecDeque<(Update<E, R>, usize)>,
    bytes: usize,
    most: usize,
    most_bytes: usize,
    /// `Missed` was told, and the whole state has not come yet.
    behind: bool,
}

impl<E, R> Inbox<E, R> {
    pub(crate) const fn new(most: usize, most_bytes: usize) -> Self {
        Self {
            waiting: VecDeque::new(),
            bytes: 0,
            most,
            most_bytes,
            behind: false,
        }
    }

    pub(crate) fn pop(&mut self) -> Option<Update<E, R>> {
        let (update, bytes) = self.waiting.pop_front()?;
        self.bytes -= bytes;
        Some(update)
    }

    fn push(&mut self, update: Update<E, R>, bytes: usize) {
        self.bytes += bytes;
        self.waiting.push_back((update, bytes));
    }

    /// Makes what was waiting before out of date, so it is thrown away.
    pub(crate) fn began(&mut self) {
        self.waiting.clear();
        self.bytes = 0;
        self.push(Update::Began, 0);
    }

    pub(crate) fn away(&mut self, why: Why) {
        self.stands(Update::Away(why));
    }

    pub(crate) fn refused(&mut self, error: R) {
        self.stands(Update::Refused(error));
    }

    /// Only the last of these matters, until it begins again.
    fn stands(&mut self, update: Update<E, R>) {
        self.behind = false;
        if let Some((Update::Away(_) | Update::Refused(_), _)) = self.waiting.back() {
            self.waiting.pop_back();
        }
        self.push(update, 0);
    }

    /// The whole state, from a daemon that sends it by itself.
    pub(crate) fn whole(&mut self, state: E, bytes: usize) {
        if !std::mem::take(&mut self.behind) {
            self.began();
        }
        self.push(Update::Event(state), bytes);
    }

    /// Whether one more event fits. One always has room, however large it is.
    pub(crate) fn has_room(&self, bytes: usize) -> bool {
        self.waiting.len() < self.most && (self.bytes == 0 || self.bytes + bytes <= self.most_bytes)
    }

    /// One more event has come, and there is no room. What follows is the whole state.
    pub(crate) fn overrun(&mut self) {
        let lost = self.throw_away();
        self.push(Update::Missed(lost.saturating_add(1)), 0);
        self.behind = true;
    }

    pub(crate) fn event(&mut self, event: E, bytes: usize) {
        self.make_room(bytes);
        self.push(Update::Event(event), bytes);
    }

    pub(crate) fn missed(&mut self, count: u64) {
        if let Some((Update::Missed(before), _)) = self.waiting.back_mut() {
            *before = before.saturating_add(count);
            return;
        }
        self.make_room(0);
        // Room may have been made by missing some more.
        if let Some((Update::Missed(before), _)) = self.waiting.back_mut() {
            *before = before.saturating_add(count);
            return;
        }
        self.push(Update::Missed(count), 0);
    }

    /// Whoever has missed one event must read the state anew, and that makes all that
    /// waited before it worthless. So all of them go at once, not the oldest only. One
    /// event always has room, however large it is.
    fn make_room(&mut self, bytes: usize) {
        let full = self.waiting.len() >= self.most || self.bytes + bytes > self.most_bytes;
        if !full {
            return;
        }
        let lost = self.throw_away();
        if lost > 0 {
            self.push(Update::Missed(lost), 0);
        }
    }

    /// Gives how many events that were.
    fn throw_away(&mut self) -> u64 {
        let mut lost = 0_u64;
        self.waiting.retain(|(update, _)| match update {
            Update::Event(_) => {
                lost += 1;
                false
            }
            Update::Missed(count) => {
                lost = lost.saturating_add(*count);
                false
            }
            Update::Began | Update::Away(_) | Update::Refused(_) => true,
        });
        self.bytes = 0;
        lost
    }
}

/// Something that one side fills and one task of the other side waits for.
#[derive(Debug)]
pub(crate) struct Post<Q>(Mutex<Inner<Q>>);

#[derive(Debug)]
struct Inner<Q> {
    content: Q,
    reader: Option<Waker>,
    closed: bool,
}

impl<Q> Post<Q> {
    pub(crate) const fn new(content: Q) -> Self {
        Self(Mutex::new(Inner {
            content,
            reader: None,
            closed: false,
        }))
    }

    fn lock(&self) -> MutexGuard<'_, Inner<Q>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn put(&self, change: impl FnOnce(&mut Q)) {
        let mut inner = self.lock();
        change(&mut inner.content);
        let reader = inner.reader.take();
        drop(inner);
        if let Some(reader) = reader {
            reader.wake();
        }
    }

    pub(crate) fn look<T>(&self, look: impl FnOnce(&Q) -> T) -> T {
        look(&self.lock().content)
    }

    /// Nothing more will be put in.
    pub(crate) fn close(&self) {
        let mut inner = self.lock();
        inner.closed = true;
        let reader = inner.reader.take();
        drop(inner);
        if let Some(reader) = reader {
            reader.wake();
        }
    }

    /// `None` after the end.
    pub(crate) fn poll<T>(
        &self,
        cx: &mut Context<'_>,
        take: impl FnOnce(&mut Q) -> Option<T>,
    ) -> Poll<Option<T>> {
        let mut inner = self.lock();
        if let Some(found) = take(&mut inner.content) {
            return Poll::Ready(Some(found));
        }
        if inner.closed {
            return Poll::Ready(None);
        }
        let before = inner.reader.replace(cx.waker().clone());
        drop(inner);
        // Not under the lock: it may be the last trace of a task.
        drop(before);
        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[derive(Debug, Clone)]
    enum Step {
        Event(usize),
        Unreadable,
        Began,
        Away,
        Refused,
        Read,
    }

    fn step() -> impl Strategy<Value = Step> {
        prop_oneof![
            12 => (0_usize..40).prop_map(Step::Event),
            2 => Just(Step::Unreadable),
            1 => Just(Step::Began),
            1 => Just(Step::Away),
            1 => Just(Step::Refused),
            4 => Just(Step::Read),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1_000))]

        /// A reader that reads the state at `Began` and `Missed` and follows the events
        /// ends up knowing what the last event said, whatever was lost on the way.
        #[test]
        fn nothing_is_lost_in_silence(steps in prop::collection::vec(step(), 0..200)) {
            let mut inbox: Inbox<u64> = Inbox::new(5, 100);
            // Numbers of events: the last that was sent, and the last the reader knows.
            let (mut last, mut known, mut seen) = (0_u64, 0, 0);
            let mut read = |inbox: &mut Inbox<u64>, last: u64| {
                match inbox.pop() {
                    Some(Update::Event(number)) => {
                        assert!(number > seen, "out of order");
                        seen = number;
                        known = known.max(number);
                    }
                    Some(Update::Began) => known = last,
                    Some(Update::Missed(count)) => {
                        assert!(count > 0);
                        known = last;
                    }
                    Some(Update::Away(_) | Update::Refused(_)) => {}
                    None => return None,
                }
                Some(known)
            };
            for step in steps {
                match step {
                    Step::Event(bytes) => {
                        last += 1;
                        inbox.event(last, bytes);
                    }
                    Step::Unreadable => {
                        last += 1;
                        inbox.missed(1);
                    }
                    Step::Began => inbox.began(),
                    Step::Away => inbox.away(Why::Closed),
                    Step::Refused => inbox.refused(Error::Unreadable(String::new())),
                    Step::Read => {
                        read(&mut inbox, last);
                    }
                }
                prop_assert!(inbox.bytes <= 100);
                let events = inbox.waiting.iter().filter(|(it, _)| matches!(it, Update::Event(_)));
                prop_assert!(events.count() <= 5);
            }
            let mut end = None;
            while let Some(known) = read(&mut inbox, last) {
                end = Some(known);
            }
            prop_assert!(end.is_none_or(|it| it == last));
            prop_assert_eq!(inbox.bytes, 0);
        }
    }

    #[test]
    fn a_state_that_comes_by_itself_follows_what_was_missed() {
        let mut inbox: Inbox<i32> = Inbox::new(3, 100);
        inbox.whole(1, 10);
        inbox.event(2, 10);
        assert!(!inbox.has_room(0), "three wait");
        inbox.overrun();
        assert!(inbox.has_room(1_000), "one has");
        // It begins nothing new.
        inbox.whole(4, 10);
        let all: Vec<_> = std::iter::from_fn(|| inbox.pop()).collect();
        let all_but_began = [Update::Began, Update::Missed(3), Update::Event(4)];
        assert_eq!(all, all_but_began);
        // Unless the daemon went away between the two.
        inbox.whole(5, 10);
        assert_eq!(inbox.pop(), Some(Update::Began));
        inbox.overrun();
        inbox.away(Why::Closed);
        inbox.whole(6, 10);
        assert_eq!(inbox.pop(), Some(Update::Began));
        assert_eq!(inbox.pop(), Some(Update::Event(6)));
        assert_eq!(inbox.pop(), None);
    }

    #[test]
    fn a_large_event_has_room_alone() {
        let mut inbox: Inbox<i32> = Inbox::new(5, 100);
        inbox.event(1, 10);
        inbox.event(2, 1_000);
        assert_eq!(inbox.pop(), Some(Update::Missed(1)));
        assert_eq!(inbox.pop(), Some(Update::Event(2)));
        assert_eq!(inbox.pop(), None);
    }

    #[test]
    fn coming_and_going_unread_does_not_pile_up() {
        let mut inbox = Inbox::<()>::new(5, 100);
        for _ in 0..1_000 {
            inbox.away(Why::Closed);
            inbox.refused(Error::Unreadable(String::new()));
            inbox.away(Why::NotRunning);
            assert!(inbox.waiting.len() <= 3);
            inbox.began();
            inbox.away(Why::Closed);
        }
        assert_eq!(inbox.waiting.len(), 2);
    }
}
