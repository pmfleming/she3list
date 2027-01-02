// How a piece of work is ended: by a person, by the end of the daemon, or because its time
// is over. None of that waits for the disk or for a lock that somebody holds while they
// wait for the disk.
use anyhow::{Context as _, Result};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

const OPEN: u8 = 0;
const CANCELLED: u8 = 1;
// What was done is being saved. It is too late to end it, and nobody is told otherwise.
const CLOSED: u8 = 2;

#[derive(Debug, Default)]
pub(crate) struct Course {
    way: AtomicU8,
    cancel: AtomicBool,
    overdue: AtomicBool,
    // After it the daemon begins nothing by itself for a while.
    quiet: AtomicBool,
}
impl Course {
    // Ends the work at its next step. False when it has come to its end already.
    pub(crate) fn cancel(&self) -> bool {
        let before = self
            .way
            .compare_exchange(OPEN, CANCELLED, Ordering::SeqCst, Ordering::SeqCst);
        if before == Err(CLOSED) {
            return false;
        }
        self.cancel.store(true, Ordering::SeqCst);
        true
    }
    // Before the last thing that is saved: nobody can end it any more. False when somebody
    // has, and every time that this is asked.
    pub(crate) fn close(&self) -> bool {
        let before = self
            .way
            .compare_exchange(OPEN, CLOSED, Ordering::SeqCst, Ordering::SeqCst);
        before != Err(CANCELLED)
    }
    pub(crate) fn cancelled(&self) -> bool {
        self.way.load(Ordering::SeqCst) == CANCELLED
    }
    // What the work itself looks at between two steps.
    pub(crate) fn flag(&self) -> &AtomicBool {
        &self.cancel
    }
    pub(crate) fn be_quiet_after(&self) {
        self.quiet.store(true, Ordering::SeqCst);
    }
    pub(crate) fn quiet_after(&self) -> bool {
        self.quiet.load(Ordering::SeqCst)
    }
    pub(crate) fn time_is_over(&self) {
        // In this order: who sees that it is cancelled sees why, too.
        self.overdue.store(true, Ordering::SeqCst);
        self.be_quiet_after();
        self.cancel();
    }
    pub(crate) fn overdue(&self) -> bool {
        self.cancelled() && self.overdue.load(Ordering::SeqCst)
    }
}

// The last resort against a step that does not end. It has a thread of its own, takes no
// lock, reads no file, writes none and logs nothing: whatever hangs, this does not.
#[derive(Debug)]
pub(crate) struct Deadline(mpsc::Sender<Option<Instant>>);
impl Deadline {
    // `expire` ends the process.
    pub(crate) fn new(expire: impl FnOnce() + Send + 'static) -> Result<Self> {
        let (sender, receiver) = mpsc::channel::<Option<Instant>>();
        let watch = move || {
            let mut until = None;
            loop {
                until = match until {
                    None => match receiver.recv() {
                        Ok(next) => next,
                        Err(_) => return,
                    },
                    Some(at) => {
                        let left = Instant::duration_since(&at, Instant::now());
                        match receiver.recv_timeout(left) {
                            Ok(next) => next,
                            Err(RecvTimeoutError::Timeout) => return expire(),
                            Err(RecvTimeoutError::Disconnected) => return,
                        }
                    }
                };
            }
        };
        std::thread::Builder::new()
            .name("deadline".into())
            .spawn(watch)
            .context("No thread for the deadline")?;
        Ok(Self(sender))
    }
    pub(crate) fn set(&self, within: Duration) {
        let _ = self.0.send(Some(Instant::now() + within));
    }
    pub(crate) fn lift(&self) {
        let _ = self.0.send(None);
    }
}

#[cfg(test)]
mod tests {
    use super::{Course, Deadline, Duration, Instant, mpsc};

    #[test]
    fn what_is_being_saved_cannot_be_ended_any_more() {
        let course = Course::default();
        assert!(course.close() && course.close());
        assert!(!course.cancel() && !course.cancelled());
        course.time_is_over();
        assert!(!course.overdue());
        let course = Course::default();
        assert!(course.cancel() && course.cancel());
        assert!(!course.close() && course.cancelled());
    }

    #[test]
    fn a_deadline_expires_once_it_is_over_and_not_when_it_was_lifted() {
        let (told, expired) = mpsc::channel();
        let deadline = Deadline::new(move || told.send(Instant::now()).unwrap()).unwrap();
        deadline.set(Duration::from_millis(20));
        deadline.lift();
        assert!(expired.recv_timeout(Duration::from_millis(200)).is_err());
        let begun = Instant::now();
        deadline.set(Duration::from_millis(20));
        assert!(expired.recv().unwrap() - begun >= Duration::from_millis(20));
    }
}
