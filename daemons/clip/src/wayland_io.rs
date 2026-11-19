//! Shared event-driven polling. Callers pass their nearest real deadline; with
//! none, the loop sleeps until Wayland, a transfer or its wake fd is readable.
use std::{
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    time::Duration,
};

use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use wayland_client::{Connection, EventQueue};

/// Bounded fallback used only when no eventfd could be created.
const FALLBACK_TICK: Duration = Duration::from_millis(25);

/// Wakes a blocked poll loop from another thread. Without an eventfd (e.g. fd
/// exhaustion) it degrades to the old bounded tick instead of failing.
pub(crate) struct Wake(Option<OwnedFd>);

impl Default for Wake {
    fn default() -> Self {
        Self(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).ok())
    }
}

impl Wake {
    pub fn signal(&self) {
        if let Some(fd) = &self.0 {
            let _ = rustix::io::write(fd, &1u64.to_ne_bytes());
        }
    }

    pub fn drain(&self) {
        if let Some(fd) = &self.0 {
            let _ = rustix::io::read(fd, &mut [0; 8]);
        }
    }

    pub fn fd(&self) -> Option<BorrowedFd<'_>> {
        self.0.as_ref().map(AsFd::as_fd)
    }

    pub fn timeout(&self, timeout: Option<Duration>) -> Option<Duration> {
        match (&self.0, timeout) {
            (Some(_), timeout) => timeout,
            (None, Some(timeout)) => Some(timeout.min(FALLBACK_TICK)),
            (None, None) => Some(FALLBACK_TICK),
        }
    }
}

/// `timeout: None` blocks until a descriptor is readable.
pub(crate) fn read_events<'fd, State, const N: usize>(
    connection: &'fd Connection,
    queue: &mut EventQueue<State>,
    wakeups: impl IntoIterator<Item = BorrowedFd<'fd>>,
    timeout: Option<Duration>,
) -> Result<(), String> {
    queue.flush().map_err(|_| "Wayland flush failed")?;
    let Some(guard) = queue.prepare_read() else {
        return Ok(());
    };
    // N includes the connection. No per-tick allocation, even with transfers.
    let mut fds: [_; N] = std::array::from_fn(|_| PollFd::new(connection, PollFlags::IN));
    let mut count = 1;
    for fd in wakeups {
        let slot = fds
            .get_mut(count)
            .ok_or("Too many Wayland transfers to poll")?;
        *slot = PollFd::from_borrowed_fd(fd, PollFlags::IN);
        count += 1;
    }
    let active = fds.get_mut(..count).ok_or("Missing Wayland poll slot")?;
    let timeout = timeout.map(|timeout| Timespec {
        tv_sec: timeout.as_secs().try_into().unwrap_or(i64::MAX),
        tv_nsec: timeout.subsec_nanos().into(),
    });
    match poll(active, timeout.as_ref()) {
        Ok(_) if !active[0].revents().is_empty() => {
            guard.read().map_err(|_| "Wayland disconnected")?;
        }
        Ok(_) | Err(rustix::io::Errno::INTR) => {}
        Err(_) => return Err("Wayland poll failed".into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Connection, Wake, read_events};
    use std::{
        io::Write,
        os::{fd::AsFd, unix::net::UnixStream},
        time::{Duration, Instant},
    };

    const TICK: Option<Duration> = Some(Duration::from_millis(25));

    #[test]
    fn polling_bounds_transfer_wakeups_and_disconnects() {
        let (socket, peer) = UnixStream::pair().unwrap();
        let connection = Connection::from_socket(socket).unwrap();
        let mut queue = connection.new_event_queue::<()>();
        let (transfer, mut writer) = UnixStream::pair().unwrap();
        writer.write_all(b"ready").unwrap();
        assert!(read_events::<_, 0>(&connection, &mut queue, [], TICK).is_err());
        assert!(read_events::<_, 1>(&connection, &mut queue, [transfer.as_fd()], TICK).is_err());
        assert!(read_events::<_, 2>(&connection, &mut queue, [transfer.as_fd()], TICK).is_ok());
        assert!(read_events::<_, 1>(&connection, &mut queue, [], TICK).is_ok());
        drop(peer);
        assert!(read_events::<_, 1>(&connection, &mut queue, [], TICK).is_err());
    }

    #[test]
    fn an_untimed_poll_sleeps_until_woken() {
        let (socket, _peer) = UnixStream::pair().unwrap();
        let connection = Connection::from_socket(socket).unwrap();
        let mut queue = connection.new_event_queue::<()>();
        let wake = std::sync::Arc::new(Wake::default());
        assert!(wake.fd().is_some());
        assert_eq!(wake.timeout(None), None);
        let signal = wake.clone();
        let started = Instant::now();
        let waker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            signal.signal();
        });
        read_events::<_, 2>(&connection, &mut queue, wake.fd(), None).unwrap();
        assert!(started.elapsed() >= Duration::from_millis(150));
        waker.join().unwrap();
        wake.drain();
        // Drained: a short timed poll now returns on its timeout instead.
        read_events::<_, 2>(&connection, &mut queue, wake.fd(), TICK).unwrap();
    }

    #[test]
    fn missing_eventfd_falls_back_to_a_bounded_tick() {
        let wake = Wake(None);
        assert_eq!(wake.timeout(None), TICK);
        assert_eq!(wake.timeout(Some(Duration::from_secs(5))), TICK);
        assert_eq!(
            wake.timeout(Some(Duration::from_millis(1))),
            Some(Duration::from_millis(1))
        );
        wake.signal();
        wake.drain();
    }
}
