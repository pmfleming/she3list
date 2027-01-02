//! Kills at the moments in which the store knows least about its log: while it empties it, and
//! in the first change after that.
//!
//! The store writes down how the log of a file of its own ends (`she3list.<namespace>.written`),
//! also before it empties it and before that change. So whoever reads this note all the time
//! sees both begin. The second may be over before a signal arrives. So the process is stopped
//! first, and goes on if it is past the moment by then.
use crate::{ledger::Rng, signal};
use rustix::process::Signal;
use std::{
    fs::File,
    os::unix::fs::FileExt,
    path::Path,
    process::Child,
    time::{Duration, Instant},
};

/// How the note begins at each moment.
const MOMENTS: [&str; 2] = ["log=emptied", "log=begun"];
/// A busy store empties its log a few times in a second.
const PATIENCE: Duration = Duration::from_secs(3);

fn state(note: &File) -> String {
    let mut text = [0; 16];
    let length = note.read_at(&mut text, 0).unwrap_or(0);
    let text = String::from_utf8_lossy(&text[..length]);
    text.lines().next().unwrap_or_default().to_owned()
}

fn is_stopped(child: &Child) -> bool {
    let text = std::fs::read_to_string(format!("/proc/{}/stat", child.id())).unwrap_or_default();
    // After the name, which is in brackets.
    text.rsplit(')')
        .next()
        .is_some_and(|rest| rest.starts_with(" T"))
}

/// Wait until the process is in one of the two moments, and stop it there. This uses a whole
/// processor: on a RAM disk the moments are shorter than any pause.
pub fn stop_at_a_moment(child: &Child, database: &Path, rng: &mut Rng) {
    let Ok(note) = File::open(database.with_extension("written")) else {
        return;
    };
    let moment = MOMENTS[rng.below(2) as usize];
    let begun = Instant::now();
    let mut before = true;
    while begun.elapsed() < PATIENCE {
        let now = state(&note) == moment;
        if now && !before {
            let (since, rest) = (Instant::now(), Duration::from_micros(rng.below(100)));
            while since.elapsed() < rest {
                std::hint::spin_loop();
            }
            signal(child, Signal::STOP);
            while !is_stopped(child) && begun.elapsed() < PATIENCE {
                std::hint::spin_loop();
            }
            if state(&note) == moment {
                return;
            }
            signal(child, Signal::CONT);
        }
        before = now;
    }
}

/// What the killed process has left: the note, and how much is in the log.
pub fn left(database: &Path) -> String {
    let note = File::open(database.with_extension("written"));
    let log = std::fs::metadata(database.with_extension("db-wal")).map_or(0, |log| log.len());
    let log = match log {
        0 => "empty",
        1..=32 => "only its beginning",
        _ => "with pages",
    };
    format!(
        "{}, {log}",
        note.map_or_else(|_| "no note".into(), |note| state(&note))
    )
}
