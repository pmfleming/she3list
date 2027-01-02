//! Real protocol/FD traffic over a socket pair, never the desktop compositor.
use crate::{
    capture::worker::{Job, Session},
    wayland_test_server::{self as compositor, BOOTSTRAP, Representation, Server},
};
use std::{
    io::{Read, Write},
    sync::{Arc, mpsc},
    thread::JoinHandle,
    time::{Duration, Instant},
};
use wayland_server::Display;

struct Compositor {
    socket: std::os::unix::net::UnixStream,
    display: Display<Server>,
    state: Server,
    session: Arc<Session>,
    incoming: mpsc::Receiver<Job>,
    worker: Option<JoinHandle<Result<(), String>>>,
}
impl Drop for Compositor {
    fn drop(&mut self) {
        self.session.control.gate.close();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
impl Compositor {
    fn new(skip_initial: bool) -> Self {
        let display = compositor::display();
        let (socket, connection) = compositor::connect(&display);
        let (jobs, incoming) = mpsc::sync_channel(1);
        let (ready, mut acknowledged) = tokio::sync::oneshot::channel();
        let session = Arc::new(Session::new(8, jobs, ready));
        session.control.gate.resume().unwrap();
        let worker = {
            let session = session.clone();
            std::thread::spawn(move || super::run_on(connection, session, skip_initial))
        };
        let mut result = Self {
            socket,
            display,
            state: Server {
                bootstrap: true,
                ..Server::default()
            },
            session,
            incoming,
            worker: Some(worker),
        };
        result.until(|_| match acknowledged.try_recv() {
            Ok(ready) => {
                ready.unwrap();
                true
            }
            Err(tokio::sync::oneshot::error::TryRecvError::Empty) => false,
            Err(error) => panic!("capture never became ready: {error}"),
        });
        result.until(|fixture| fixture.state.destroyed == 1);
        result
    }

    fn until(&mut self, mut complete: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            self.display.dispatch_clients(&mut self.state).unwrap();
            self.display.flush_clients().unwrap();
            if complete(self) {
                return;
            }
            assert!(Instant::now() < deadline, "protocol progress timed out");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn send(&mut self, payload: &[Representation], primary: bool) -> Vec<String> {
        self.state.requested.clear();
        let destroyed = self.state.destroyed;
        self.state.offer(&self.display.handle(), payload, primary);
        self.until(|fixture| fixture.state.destroyed > destroyed);
        std::mem::take(&mut self.state.requested)
    }

    fn received(&mut self) -> Option<(String, Vec<u8>)> {
        match self.incoming.try_recv() {
            Ok(mut job) => {
                assert!(self.session.control.gate.accepts(job.generation));
                let mut bytes = Vec::new();
                job.file.read_to_end(&mut bytes).unwrap();
                Some((job.mime, bytes))
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(error) => panic!("capture job channel closed: {error}"),
        }
    }
}

/// A queue that is full loses none of the last copies, and nothing is taken after them.
#[test]
fn the_last_copies_wait_for_their_turn_and_nothing_comes_after_them() {
    let mut server = Compositor::new(true);
    server.send(&[("text/plain", b"first")], false);
    server.state.stall = true;
    let handle = server.display.handle();
    let second: &[Representation] = &[("text/plain", b"")];
    server.state.offer(&handle, second, false);
    server.until(|fixture| fixture.state.stalled.is_some());
    let mut second = server.state.stalled.take().unwrap();
    let last = Instant::now() + Duration::from_secs(60);
    server.session.control.let_finish(last);
    server.send(&[("text/plain", b"too late")], false);
    assert!(server.state.stalled.is_none(), "it was asked for");
    second.write_all(b"second").unwrap();
    drop(second);
    for expected in [b"first".as_slice(), b"second"] {
        let mut received = None;
        server.until(|fixture| {
            received = fixture.received();
            received.is_some()
        });
        assert_eq!(received.unwrap().1, expected);
    }
    server.until(|fixture| fixture.worker.as_ref().unwrap().is_finished());
    server.worker.take().unwrap().join().unwrap().unwrap();
    assert!(server.received().is_none());
}

#[test]
fn native_capture_enforces_offer_policy_bootstrap_and_backpressure() {
    for skip_initial in [false, true] {
        let mut server = Compositor::new(skip_initial);
        assert_eq!(
            server.received(),
            (!skip_initial).then(|| ("text/plain".into(), b"boot".to_vec()))
        );
        assert_eq!(server.state.requested.len(), usize::from(!skip_initial));
        for (payload, primary, requested, expected) in [
            (
                &[
                    ("text/plain", &b"secret"[..]),
                    ("x-kde-passwordManagerHint", b"secret"),
                ][..],
                false,
                &[][..],
                None,
            ),
            (&[("text/plain", &b"primary"[..])][..], true, &[][..], None),
            (
                &[("text/html", &b"<b>x</b>"[..]), ("text/plain", b" \n")][..],
                false,
                &["text/plain", "text/html"][..],
                Some(("text/html", &b"<b>x</b>"[..])),
            ),
            (
                &[
                    ("text/plain", &b"012345678"[..]),
                    ("text/html", b"fallback"),
                ][..],
                false,
                &["text/plain"][..],
                None,
            ),
            (
                &[("UTF8_STRING", &b"hello"[..])][..],
                false,
                &["UTF8_STRING"][..],
                Some(("UTF8_STRING", &b"hello"[..])),
            ),
        ] {
            assert_eq!(server.send(payload, primary), requested);
            assert_eq!(
                server.received(),
                expected.map(|(mime, bytes)| (mime.into(), bytes.to_vec()))
            );
        }
        // A full ingest queue drops new transfers instead of blocking the event loop.
        server.send(&[("text/plain", b"first")], false);
        server.send(&[("text/plain", b"second")], false);
        assert_eq!(
            server.received(),
            Some(("text/plain".into(), b"first".to_vec()))
        );
        assert!(server.received().is_none());
        if skip_initial {
            server.state.device.as_ref().unwrap().finished();
        } else {
            server.socket.shutdown(std::net::Shutdown::Both).unwrap();
        }
        server.until(|fixture| fixture.worker.as_ref().unwrap().is_finished());
        let error = server.worker.take().unwrap().join().unwrap().unwrap_err();
        assert!(error.contains("Wayland"), "{error}");
    }
    let mut server = Compositor::new(true);
    server.state.stall = true;
    server
        .state
        .offer(&server.display.handle(), BOOTSTRAP, false);
    server.until(|fixture| fixture.state.stalled.is_some());
    server.session.control.gate.close();
    server.until(|fixture| fixture.worker.as_ref().unwrap().is_finished());
    server.worker.take().unwrap().join().unwrap().unwrap();
    assert!(server.received().is_none());
    assert_eq!(
        server
            .state
            .stalled
            .as_mut()
            .unwrap()
            .write_all(b"late")
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::BrokenPipe
    );
}
