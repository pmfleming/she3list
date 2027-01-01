//! Against the made-up compositor, each over a connection of its own.
use super::{Seats, Uncleared, clear_on};
use crate::wayland_test_server::{Listening, Representation, Server};
use std::{os::unix::net::UnixStream, time::Duration};
use wayland_client::Connection;

const OLD: &[Representation] = &[("text/plain", b"made-up old")];
const NEW: &[Representation] = &[("text/html", b"made-up new")];

/// A compositor with something on the clipboard of its first seat, and how to clear it.
fn screen(
    set: impl FnOnce(&mut Server),
) -> (Listening, impl Fn(Duration) -> Result<(), Uncleared>) {
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("wayland");
    let screen = Listening::on(socket.clone());
    set(&mut screen.state.lock().unwrap());
    screen.copy(OLD);
    (screen, move |patience| {
        let _folder = &folder;
        let stream = UnixStream::connect(&socket).unwrap();
        clear_on(Connection::from_socket(stream).unwrap(), patience)
    })
}
const LONG: Duration = Duration::from_secs(30);

#[test]
fn it_is_cleared_also_when_there_was_nothing() {
    let (screen, clear) = screen(|_| {});
    for _ in 0..2 {
        assert_eq!(clear(LONG), Ok(()));
        assert_eq!(screen.pastable(), None);
    }
}

/// Or it would clear, once it goes on, what the person has copied since they were told that
/// it could not be cleared.
#[test]
fn a_compositor_that_does_not_answer_is_not_asked_to_clear() {
    let (screen, clear) = screen(|_| {});
    let held = screen.state.lock().unwrap();
    let answer = clear(Duration::from_millis(50)).unwrap_err();
    assert!(matches!(answer, Uncleared::Unreached(_)), "{answer}");
    assert!(answer.to_string().contains("does not answer"), "{answer}");
    drop(held);
    screen.copy(NEW);
    // This one comes after all that the first may have sent.
    let later = UnixStream::connect(screen.socket()).unwrap();
    let connection = Connection::from_socket(later).unwrap();
    connection.roundtrip().unwrap();
    assert_eq!(screen.state.lock().unwrap().clears, 0);
    assert_eq!(screen.pastable(), Some(vec!["text/html".into()]));
}

#[test]
fn if_the_answer_is_late_it_says_that_it_may_still_be_cleared() {
    let (_screen, clear) = screen(|server| server.slow = Duration::from_millis(400));
    assert_eq!(
        clear(Duration::from_millis(200)),
        Err(Uncleared::Unanswered)
    );
}

#[test]
fn what_stays_and_what_comes_back_are_told_apart() {
    let (stubborn, clear) = screen(|server| server.stubborn = true);
    let one = Seats { these: 1, all: 2 };
    assert_eq!(clear(LONG), Err(Uncleared::Kept(one)));
    assert!(stubborn.pastable().is_some());
    let (_screen, clear) = screen(|server| server.restored = Some(NEW));
    assert_eq!(clear(LONG), Err(Uncleared::Refilled(one)));
    // Who has one seat need not know that there is such a thing.
    for there in [Uncleared::Kept, Uncleared::Refilled] {
        let said = there(Seats { these: 1, all: 1 }).to_string();
        assert!(!said.contains("seat"), "{said}");
    }
}

#[test]
fn every_seat_is_looked_at() {
    let (screen, clear) = screen(|server| server.second = Some(OLD));
    for _ in 0..8 {
        let answer = clear(LONG).unwrap_err();
        assert_eq!(answer, Uncleared::Kept(Seats { these: 1, all: 2 }));
        assert!(answer.to_string().contains(" of 1 of 2 seats"), "{answer}");
    }
    assert_eq!(screen.pastable(), None);
    screen.state.lock().unwrap().second = None;
    assert_eq!(clear(LONG), Ok(()));
}
