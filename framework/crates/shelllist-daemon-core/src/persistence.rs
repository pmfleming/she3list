//! What a daemon says about the database it keeps its data in, and how a person
//! answers when that database cannot be opened.
//!
//! The same shapes for every daemon that keeps its data in the `store` crate. Each
//! daemon declares them in its own `api` crate, under its own names:
//!
//! | Message | Name | Body |
//! |---|---|---|
//! | Method | `<domain>.persistence` | nothing, answered with [`Persistence`] |
//! | Method | `<domain>.persistence.choose` | [`Choose`], answered with [`Persistence`] |
//! | Event | `changed` of the stream `<domain>.persistence.changed` | [`PersistenceData`] |
//!
//! A daemon runs on without its database. It never replaces one on its own: while
//! [`Persistence::question`] is there, the database lies untouched and the shell asks
//! the person. To wait is no message at all.
//!
//! These are plain values. Nothing here knows the store or opens anything.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Whether a daemon can keep its data now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// The database is in use.
    Ready,
    /// It cannot be opened, and a person has to choose: see [`Persistence::question`].
    Broken,
    /// There is none for another reason, and nobody has to choose anything.
    Without,
}

/// The state of a daemon's database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Persistence {
    pub state: State,
    /// Why it is not in use, for a person to read. Empty when it is ready.
    pub detail: String,
    /// The daemon goes on trying, and the database may come back by itself.
    pub retrying: bool,
    /// There exactly when the state is `broken`.
    pub question: Option<Question>,
    /// The last time a database was replaced, and what that lost.
    pub last_recovery: Option<Recovery>,
    /// Data that the daemon keeps in files of their own, if there is anything to say about
    /// them. Everything above is about the main database only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Part>,
}

/// Data in a file of their own without snapshots. Nobody is asked about them: if the file
/// is damaged or gone, they begin empty. One that is ready and was never replaced is not
/// mentioned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Part {
    /// What the data are, such as `history`.
    pub name: String,
    /// `ready` or `without`, never `broken`.
    pub state: State,
    /// Why the file is not in use, for a person to read. Empty when it is ready.
    pub detail: String,
    /// The daemon goes on trying, and the file may come back by itself.
    pub retrying: bool,
    /// The last time the data began empty.
    pub last_recovery: Option<Recovery>,
}

/// What is wrong with a database, and what a person can choose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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
    /// is restored. Null if there is none.
    pub snapshot_ms: Option<i64>,
    /// How many snapshots did not pass their check.
    pub bad_snapshots: u32,
    /// Replacing the database deletes it. Otherwise it is kept under another name.
    pub deletes: bool,
    /// What can be chosen now, in the order to offer it.
    pub choices: Vec<Choice>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Problem {
    /// There was a database, and it is gone.
    Missing,
    /// A complete check found damage.
    Damaged,
    /// The engine fails on it every time. It may be damaged or perfectly sound, and
    /// the daemon goes on trying.
    Unclear,
    /// Another version of the engine wrote it, and this one cannot read it.
    OtherEngine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Choice {
    /// Put the last good snapshot in the place of the database.
    RestoreSnapshot,
    /// Begin with an empty database.
    StartEmpty,
    /// Look at the database again. Nothing is replaced.
    TryAgain,
}

/// The parameters of `<domain>.persistence.choose`: a person's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Choose {
    /// [`Question::id`] of the question that the person saw.
    pub question: i64,
    pub choice: Choice,
}

/// What replacing a database did and what it could not bring back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Recovery {
    pub at_ms: i64,
    /// Why it was replaced.
    pub reason: String,
    /// When the snapshot was taken that is in use since. Null: it started empty.
    pub restored_from_ms: Option<i64>,
    /// When the old database was last written, if that is known. What was written
    /// between `restored_from_ms` and this time is lost.
    pub last_write_ms: Option<i64>,
    /// Where the old files are now, unchanged.
    pub kept: Vec<String>,
}

/// The `data` of the event `changed` of `<domain>.persistence.changed`. The first one
/// follows at once on `subscribed`, with the state as it is then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PersistenceData {
    pub persistence: Persistence,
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

    /// Made-up, for the frozen messages of every daemon: a damaged database with a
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

    /// Made-up, for the frozen messages of a daemon with [`Self::parts`]: one that cannot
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
    use serde_json::json;

    #[test]
    fn a_question_and_its_answer_keep_their_text() {
        let example = Persistence::example();
        let text = serde_json::to_value(&example).unwrap();
        assert_eq!(text["state"], "broken");
        assert_eq!(text["question"]["problem"], "damaged");
        assert_eq!(
            text["question"]["choices"],
            json!(["restore-snapshot", "start-empty", "try-again"])
        );
        assert_eq!(
            serde_json::from_value::<Persistence>(text).unwrap(),
            example
        );
        let ready = serde_json::to_value(Persistence::ready(None)).unwrap();
        assert_eq!(
            ready,
            json!({"state":"ready", "detail":"", "retrying":false, "question":null, "last_recovery":null})
        );
        let with_part = serde_json::to_value(Persistence::example_with_part("history")).unwrap();
        assert_eq!(with_part["state"], "ready");
        assert_eq!(with_part["parts"][0]["state"], "without");
        assert_eq!(
            serde_json::from_value::<Persistence>(with_part).unwrap(),
            Persistence::example_with_part("history")
        );
        let answer = json!({"question": 7, "choice": "start-empty"});
        let read: Choose = serde_json::from_value(answer).unwrap();
        assert_eq!((read.question, read.choice), (7, Choice::StartEmpty));
        // A choice with a word too many is refused: it may have meant something else.
        let more = json!({"question": 7, "choice": "start-empty", "keep": true});
        assert!(serde_json::from_value::<Choose>(more).is_err());
        assert!(serde_json::from_value::<Choose>(json!({"choice": "start-empty"})).is_err());
    }
}
