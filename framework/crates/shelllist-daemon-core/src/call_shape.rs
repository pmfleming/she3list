//! What a caller must know of a method or a stream to use it over the
//! [`socket`](crate::socket): its number, its limits and its types.
use std::{fmt, marker::PhantomData};

/// Every answer and every event may have so many bytes, whatever its limit says, so that a
/// refusal always has room.
const LEAST: u32 = 64;

const fn with_room(most: u32) -> u32 {
    if most < LEAST { LEAST } else { most }
}

/// A method: it takes `P`, gives `R` and refuses with `E`.
///
/// ```
/// # use shelllist_daemon_core::{CallShape, socket::Never};
/// const DOUBLE: CallShape<u32, u32, Never> = CallShape::new(1, 16, 16);
/// assert_eq!(DOUBLE.method(), 1);
/// ```
pub struct CallShape<P, R, E> {
    method: u16,
    parameters: u32,
    answer: u32,
    types: PhantomData<fn(P) -> Result<R, E>>,
}

impl<P, R, E> CallShape<P, R, E> {
    /// The number of the method, and the most bytes of its parameters and of its answer.
    #[must_use]
    pub const fn new(method: u16, parameters: u32, answer: u32) -> Self {
        Self {
            method,
            parameters,
            answer: with_room(answer),
            types: PhantomData,
        }
    }

    #[must_use]
    pub const fn method(&self) -> u16 {
        self.method
    }

    /// The most bytes of the parameters.
    #[must_use]
    pub const fn parameters(&self) -> u32 {
        self.parameters
    }

    /// The most bytes of the answer.
    #[must_use]
    pub const fn answer(&self) -> u32 {
        self.answer
    }
}

/// A stream: `P` says which part of it, its events carry `T`, and it refuses with `E`.
pub struct WatchShape<P, T, E> {
    stream: u16,
    part: u32,
    event: u32,
    types: PhantomData<fn(P) -> Result<T, E>>,
}

impl<P, T, E> WatchShape<P, T, E> {
    /// The number of the stream, and the most bytes of the part and of one event.
    #[must_use]
    pub const fn new(stream: u16, part: u32, event: u32) -> Self {
        Self {
            stream,
            part,
            event: with_room(event),
            types: PhantomData,
        }
    }

    #[must_use]
    pub const fn stream(&self) -> u16 {
        self.stream
    }

    /// The most bytes of what says which part.
    #[must_use]
    pub const fn part(&self) -> u32 {
        self.part
    }

    /// The most bytes of one event, and of the end.
    #[must_use]
    pub const fn event(&self) -> u32 {
        self.event
    }
}

// By hand, because a derive would ask the same of the types.
impl<P, R, E> Clone for CallShape<P, R, E> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<P, R, E> Copy for CallShape<P, R, E> {}
impl<P, R, E> fmt::Debug for CallShape<P, R, E> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "method {}", self.method)
    }
}
impl<P, T, E> Clone for WatchShape<P, T, E> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<P, T, E> Copy for WatchShape<P, T, E> {}
impl<P, T, E> fmt::Debug for WatchShape<P, T, E> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "stream {}", self.stream)
    }
}

#[cfg(test)]
mod tests {
    use super::{CallShape, WatchShape};
    use crate::socket::{Answer, Body, Never, NotDone, Refused, Unknown};

    /// The largest of the refusals that a listener makes itself.
    #[test]
    fn a_refusal_has_room_under_every_limit() {
        let call = CallShape::<(), (), Never>::new(1, 0, 0);
        let watch = WatchShape::<(), (), Never>::new(1, 0, 0);
        assert_eq!((call.parameters(), watch.part()), (0, 0));
        for refused in [
            Refused::NotDone(NotDone::TooLarge { most: u32::MAX }),
            Refused::Unknown(Unknown::Broke { ticket: u64::MAX }),
            Refused::Failed { ticket: u64::MAX },
        ] {
            let answer: Answer<(), Never> = Err(refused);
            Body::write(&answer, call.answer().min(watch.event())).unwrap();
        }
    }
}
