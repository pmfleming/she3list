//! What a daemon says about the database it keeps its data in, and how a person
//! answers when that database cannot be opened.
//!
//! The same shapes for every daemon that keeps its data in the `store` crate. Each
//! daemon declares them in its own `api` crate, under its own names:
//!
//! | Message | Name | Body |
//! |---|---|---|
//! | Method | `<domain>.persistence` | nothing, answered with [`Persistence`] |
//! | Method | `<domain>.persistence.choose` | [`Choose`], answered with [`Persistence`] or [`NotChosen`] |
//! | Stream | `<domain>.persistence.changed` | [`Persistence`] |
//!
//! A daemon runs on without its database. It never replaces one on its own: while
//! [`Persistence::question`] is there, the database lies untouched and the shell asks
//! the person. To wait is no message at all.
//!
//! These are plain values. Nothing here knows the store or opens anything.
use serde::{Deserialize, Serialize};

/// Whether a daemon can keep its data now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    /// The database is in use.
    Ready,
    /// It cannot be opened, and a person has to choose: see [`Persistence::question`].
    Broken,
    /// There is none for another reason, and nobody has to choose anything.
    Without,
}

/// The state of a daemon's database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Persistence {
    pub state: State,
    /// Why it is not in use, for a person to read. When it is ready there is usually nothing
    /// here. Otherwise it says that the last changes are lost, because the database was opened
    /// without its log, or where a log lies that was not its own and was set aside.
    pub detail: String,
    /// The daemon goes on trying, and the database may come back by itself.
    pub retrying: bool,
    /// There exactly when the state is `broken`.
    pub question: Option<Question>,
    /// The last time a database was replaced, and what that lost.
    pub last_recovery: Option<Recovery>,
    /// Data that the daemon keeps in files of their own, if there is anything to say about
    /// them. Everything above is about the main database only.
    pub parts: Vec<Part>,
}

/// Data in a file of their own without snapshots. [`Persistence::question`] is never about them:
/// if the file is damaged or gone, they begin empty, and if only its log is, they go on without
/// the last changes. A daemon that asks the person about them in other cases says so beside this.
/// One that is ready, was never replaced and has nothing to say in `detail` is not mentioned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    /// What the data are, such as `history`.
    pub name: String,
    /// `ready` or `without`, never `broken`.
    pub state: State,
    /// Why the file is not in use, for a person to read. When it is ready, the same as
    /// [`Persistence::detail`] says then.
    pub detail: String,
    /// The daemon goes on trying, and the file may come back by itself.
    pub retrying: bool,
    /// The last time the data began empty.
    pub last_recovery: Option<Recovery>,
}

/// What is wrong with a database, and what a person can choose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    /// Names this finding. An answer carries it, so that one that comes too late, or
    /// from an old dialog, does nothing.
    pub id: i64,
    pub problem: Problem,
    /// What exactly the check or the engine said.
    pub detail: String,
    /// When the database was last written, in Unix milliseconds, if that is known.
    pub last_write_ms: Option<i64>,
    /// When the last good snapshot was taken. What was written after it is lost if it
    /// is restored. `None` if there is none.
    pub snapshot_ms: Option<i64>,
    /// How many snapshots did not pass their check.
    pub bad_snapshots: u32,
    /// Replacing the database deletes it. Otherwise it is kept under another name.
    pub deletes: bool,
    /// What can be chosen now, in the order to offer it.
    pub choices: Vec<Choice>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Problem {
    /// There was a database, and it is gone.
    Missing,
    /// A complete check found damage.
    Damaged,
    /// The engine fails on it every time. It may be damaged or perfectly sound, and
    /// the daemon goes on trying. Or its log belongs to another one, and
    /// [`Question::detail`] alone says so.
    Unclear,
    /// Another version of the engine wrote it, and this one cannot read it.
    OtherEngine,
    /// The database itself is sound, and only its log is missing, with the changes since
    /// [`Question::last_write_ms`]. [`Choice::TryAgain`] goes on without them.
    MissingLog,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Choice {
    /// Put the last good snapshot in the place of the database.
    RestoreSnapshot,
    /// Begin with an empty database.
    StartEmpty,
    /// Look at the database again. Nothing is replaced. After [`Problem::MissingLog`] this is to
    /// go on without the changes that were in the log.
    TryAgain,
}

/// The parameters of `<domain>.persistence.choose`: a person's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choose {
    /// [`Question::id`] of the question that the person saw.
    pub question: i64,
    pub choice: Choice,
}

/// What replacing a database did and what it could not bring back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recovery {
    pub at_ms: i64,
    /// Why it was replaced.
    pub reason: String,
    /// When the snapshot was taken that is in use since. `None`: it started empty.
    pub restored_from_ms: Option<i64>,
    /// When the old database was last written, if that is known. What was written
    /// between `restored_from_ms` and this time is lost.
    pub last_write_ms: Option<i64>,
    /// Where the old files are now, unchanged.
    pub kept: Vec<String>,
}

/// Why an answer was not carried out. After each of these the database is as it was. If it
/// was carried out and nobody knows with what result, that is
/// [`Unknown::Unconfirmed`](crate::socket::Unknown::Unconfirmed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotChosen {
    /// The database is in use. There is nothing to choose.
    NotBroken,
    /// The question is another one by now. Show that one.
    Outdated,
    /// An earlier answer is being carried out.
    AlreadyAsked,
    /// There is no good snapshot to restore.
    NoSnapshot,
    /// Not one of [`Question::choices`].
    NotOffered,
    /// It was tried, and the database still cannot be opened. [`Persistence::question`] says
    /// what is wrong with it now.
    StillBroken,
    /// There is no database for another reason. [`Persistence::detail`] has it.
    Unavailable,
}

impl Persistence {
    #[must_use]
    pub const fn ready(last_recovery: Option<Recovery>) -> Self {
        Self {
            state: State::Ready,
            detail: String::new(),
            retrying: false,
            question: None,
            last_recovery,
            parts: Vec::new(),
        }
    }

    /// Made-up, for the examples of every daemon: a damaged database with a
    /// snapshot to go back to.
    #[must_use]
    pub fn example() -> Self {
        let detail = "the database is damaged: *** in database main ***";
        Self {
            state: State::Broken,
            detail: detail.into(),
            retrying: false,
            question: Some(Question {
                id: 1_767_139_200_000,
                problem: Problem::Damaged,
                detail: detail.into(),
                last_write_ms: Some(1_767_139_100_000),
                snapshot_ms: Some(1_767_121_200_000),
                bad_snapshots: 1,
                deletes: false,
                choices: vec![
                    Choice::RestoreSnapshot,
                    Choice::StartEmpty,
                    Choice::TryAgain,
                ],
            }),
            last_recovery: Some(Recovery {
                at_ms: 1_764_547_200_000,
                reason: "the database is missing".into(),
                restored_from_ms: Some(1_764_540_000_000),
                last_write_ms: None,
                kept: vec!["/state/example.db.unreadable-1764547200000".into()],
            }),
            parts: Vec::new(),
        }
    }

    /// Made-up, for the example of a daemon with [`Self::parts`]: one that cannot
    /// be used now and has begun empty before.
    #[must_use]
    pub fn example_with_part(name: &str) -> Self {
        let part = Part {
            name: name.into(),
            state: State::Without,
            detail: "process 4242 has the database".into(),
            retrying: true,
            last_recovery: Some(Recovery {
                at_ms: 1_764_547_200_000,
                reason: "the database is damaged".into(),
                restored_from_ms: None,
                last_write_ms: Some(1_764_547_100_000),
                kept: Vec::new(),
            }),
        };
        Self {
            parts: vec![part],
            ..Self::ready(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::socket::Body;

    fn with_problem(problem: Problem) -> Persistence {
        let mut state = Persistence::example();
        state.question.as_mut().unwrap().problem = problem;
        state
    }

    /// The codec writes every field by its place, so one that is left out moves the rest.
    #[test]
    fn a_database_in_any_state_is_read_as_it_was_written() {
        for state in [
            Persistence::ready(None),
            Persistence::ready(Persistence::example().last_recovery),
            Persistence::example(),
            Persistence::example_with_part("history"),
            with_problem(Problem::MissingLog),
        ] {
            let body = Body::write(&state, 4096).unwrap();
            assert_eq!(body.read::<Persistence>(), Ok(state));
        }
    }
}
