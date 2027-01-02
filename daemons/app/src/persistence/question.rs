//! What the daemon remembers of an open question about the history, in the database of the
//! preferences: since when it is open, and whether the person has chosen to wait.
use super::{Storage, Unread};
use app_api::kept::HistoryQuestion;
use store::{ReadError, Ready, WriteError, sql};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Open {
    pub(crate) since_ms: i64,
    last_write_ms: i64,
    log_deleted: bool,
    pub(crate) waits_since_ms: Option<i64>,
}

impl Open {
    /// The question about what the store has found now: the one that is `known` if nobody has
    /// written into the file since, and otherwise a new one. A new one is not put any more when
    /// nothing in the file would be shown: the daemon gives that up by itself.
    pub(crate) fn about(found: &Unread, known: Option<Self>, now_ms: i64) -> Option<Self> {
        let known = known.filter(|known| known.last_write_ms == found.last_write_ms);
        let mut open = match known {
            Some(known) => known,
            None if found.until_ms > now_ms => Self {
                since_ms: found.found_ms,
                last_write_ms: found.last_write_ms,
                log_deleted: false,
                waits_since_ms: None,
            },
            None => return None,
        };
        open.log_deleted |= found.log_deleted;
        Some(open)
    }

    /// Two who know of the same question, one of them from an earlier start of the daemon.
    pub(crate) fn or_earlier(known: Option<Self>, stored: Option<Self>) -> Option<Self> {
        match (known, stored) {
            (Some(known), Some(stored)) if known.last_write_ms == stored.last_write_ms => {
                Some(Self {
                    since_ms: known.since_ms.min(stored.since_ms),
                    last_write_ms: known.last_write_ms,
                    log_deleted: known.log_deleted || stored.log_deleted,
                    waits_since_ms: stored.waits_since_ms.or(known.waits_since_ms),
                })
            }
            (known, stored) => known.or(stored),
        }
    }

    /// The same question when the person has chosen to wait.
    pub(crate) fn waiting(self, now_ms: i64) -> Self {
        Self {
            waits_since_ms: self.waits_since_ms.or(Some(now_ms)),
            ..self
        }
    }

    pub(crate) fn told(&self, found: &Unread) -> HistoryQuestion {
        HistoryQuestion {
            since_ms: self.since_ms,
            why: found.why,
            last_write_ms: self.last_write_ms,
            until_ms: found.until_ms,
            log_deleted: self.log_deleted,
            waits_since_ms: self.waits_since_ms,
        }
    }
}

pub(crate) async fn load(storage: &Storage) -> Result<Option<Open>, ReadError> {
    let rows = storage
        .read(vec![sql!(
            "SELECT since_ms,last_write_ms,log_deleted,waits_since_ms FROM app__history_question"
        )])
        .await?;
    Ok(rows.iter().flatten().next().and_then(|row| {
        Some(Open {
            since_ms: row.integer(0)?,
            last_write_ms: row.integer(1)?,
            log_deleted: row.integer(2)? == 1,
            waits_since_ms: row.integer(3),
        })
    }))
}

/// Keep this one and no other.
pub(crate) async fn keep(
    storage: &Storage,
    ready: &Ready,
    open: Option<&Open>,
) -> Result<(), WriteError> {
    let statement = match open {
        Some(open) => sql!(
            "INSERT OR REPLACE INTO app__history_question\
             (id,since_ms,last_write_ms,log_deleted,waits_since_ms) VALUES (1,?1,?2,?3,?4)",
            open.since_ms,
            open.last_write_ms,
            i64::from(open.log_deleted),
            open.waits_since_ms,
        ),
        None => sql!("DELETE FROM app__history_question"),
    };
    storage.write(ready, vec![statement]).await.map(drop)
}
