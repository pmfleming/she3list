//! Native data-control interaction against an isolated compositor, never the user's clipboard.
use crate::wayland_test_server::{self as compositor, Server};
use std::{
    sync::{Arc, Mutex, atomic::AtomicBool, mpsc},
    time::Duration,
};
use wayland_server::Resource;

#[test]
fn native_expiry_destroys_only_its_source_and_never_clears_a_newer_selection() {
    let mut display = compositor::display();
    let mut workers = Vec::new();
    let mut acknowledgements = Vec::new();
    for expiry in [Some(Duration::from_millis(100)), None] {
        let (_, connection) = compositor::connect(&display);
        let (send, recv) = mpsc::sync_channel(1);
        workers.push(std::thread::spawn(move || {
            super::run_on(
                connection,
                super::Secret::new("001234".into()),
                expiry,
                &send,
                &AtomicBool::new(false),
            )
        }));
        acknowledgements.push(recv);
    }
    let state = Arc::new(Mutex::new(Server::default()));
    let stopped = Arc::new(AtomicBool::new(false));
    let observed = state.clone();
    let stop = stopped.clone();
    let server = std::thread::spawn(move || {
        while !stop.load(std::sync::atomic::Ordering::SeqCst) {
            display
                .dispatch_clients(&mut *observed.lock().unwrap())
                .unwrap();
            display.flush_clients().unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
    });
    for ack in acknowledgements {
        ack.recv_timeout(Duration::from_secs(2)).unwrap().unwrap();
    }
    std::thread::sleep(Duration::from_millis(200));
    {
        let state = state.lock().unwrap();
        assert_eq!(state.sources.len(), 2);
        assert_eq!(
            state.sources.iter().filter(|s| s.is_alive()).count(),
            1,
            "only the expiring connection is destroyed"
        );
        assert_eq!(
            state.clears, 0,
            "an old timer must never issue set_selection(None)"
        );
        assert_eq!(
            state
                .offers
                .iter()
                .filter(|m| *m == "x-kde-passwordManagerHint")
                .count(),
            2
        );
        for source in &state.sources {
            if source.is_alive() {
                source.cancelled();
            }
        }
    }
    for worker in workers {
        worker.join().unwrap().unwrap();
    }
    stopped.store(true, std::sync::atomic::Ordering::SeqCst);
    server.join().unwrap();
}
