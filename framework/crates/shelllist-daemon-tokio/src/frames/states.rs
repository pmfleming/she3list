//! What a daemon writes for a stream: states, and no bodies.
use std::{marker::PhantomData, sync::Arc};

use futures::{Stream, StreamExt as _, stream};
use shelllist_daemon_core::{
    api::{Asks, Watch},
    socket::{Answer, Body, Ended, Refused},
};
use tokio::sync::{broadcast, watch};

use super::{Asker, Change, Watched};

/// What a daemon gives to whoever watches `W`: the whole state now, and what comes after it.
/// It is what the functions of a `Handler` for streams return.
///
/// Nothing may be lost between the two, so **begin to listen for changes before reading the
/// state**, and tell of a change while its lock is still held. A change that is in the state
/// already may come once more.
///
/// It is given anew to a reader that has missed something, so it may not cost much. It may be
/// dropped at any time, and is, as soon as nobody watches: what is inside it, such as the
/// receiver of a channel, can be counted as one who watches.
pub struct States<W> {
    begun: Watched,
    of: PhantomData<fn() -> W>,
}

impl<W: Watch> States<W> {
    /// `now`, and the states after it. When `later` is at its end, what was watched has
    /// finished. What is finished already has [`stream::empty`](futures::stream::empty).
    pub fn new(
        now: &W::State,
        later: impl Stream<Item = W::State> + Send + 'static,
    ) -> Answer<Self, W::Refused> {
        Self::with(now, later.map(|state| Self::change(&state)))
    }

    /// The value of a channel, and every one that is there later.
    pub fn of(mut values: watch::Receiver<W::State>) -> Answer<Self, W::Refused>
    where
        W::State: Clone + Sync,
    {
        let now = Self::write(&values.borrow_and_update())?;
        let later = stream::unfold(values, |mut values| async move {
            values.changed().await.ok()?;
            let change = Self::change(&values.borrow_and_update());
            Some((change, values))
        });
        Ok(Self::begun(Watched::new(now, later)))
    }

    /// With events that were written once for all who watch, by [`Watch::write_state`].
    pub fn following(
        now: &W::State,
        events: broadcast::Receiver<Arc<Body>>,
    ) -> Answer<Self, W::Refused> {
        let now = Self::write(now)?;
        Ok(Self::begun(Watched::following(now, events)))
    }

    /// For a daemon that says itself that something was lost, or how it ends.
    pub fn with(
        now: &W::State,
        changes: impl Stream<Item = Change> + Send + 'static,
    ) -> Answer<Self, W::Refused> {
        let now = Self::write(now)?;
        Ok(Self::begun(Watched::new(now, changes)))
    }

    const fn begun(begun: Watched) -> Self {
        let of = PhantomData;
        Self { begun, of }
    }

    fn write(state: &W::State) -> Answer<Body, W::Refused> {
        W::write_state(state).map_err(|error| Refused::Unknown(error.into()))
    }

    /// A state that cannot be written ends the watch, and says so.
    fn change(state: &W::State) -> Change {
        match W::write_state(state) {
            Ok(event) => Change::Event(Arc::new(event)),
            Err(error) => Change::Ended(shelllist_daemon_core::api::ended(&Ended::Refused(
                Refused::Unknown(error.into()),
            ))),
        }
    }
}

impl Asks for Asker {
    type Watched<W: Watch> = States<W>;
    type Begun = Watched;

    fn begin<W: Watch>(states: States<W>) -> Watched {
        states.begun
    }
}
