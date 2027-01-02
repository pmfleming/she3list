//! What somebody was shown before he deletes it. A ticket is good once, for a minute, and only
//! for the caller who asked for it. It goes when he does.
use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

use anyhow::Result;
use bar_api::notifications::history::{MOST_CONFIRMATIONS, NotDeleted};
use shelllist_daemon_tokio::frames::say;

use super::history::{Position, new_epoch};
use crate::{activity::refusal::Cause, time::unix_ms};

const TIME_MS: u64 = 60_000;

struct Ticket {
    owner: String,
    expires: u64,
    positions: Vec<Position>,
}

#[derive(Default)]
pub(super) struct Tickets(Mutex<HashMap<String, Ticket>>);

impl Tickets {
    fn open(&self) -> MutexGuard<'_, HashMap<String, Ticket>> {
        let mut tickets = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let now = unix_ms();
        tickets.retain(|_, ticket| ticket.expires > now);
        tickets
    }

    /// Its token, and until when it is good.
    pub(super) fn give(&self, owner: &str, positions: Vec<Position>) -> Result<(String, u64)> {
        let token = new_epoch()?;
        let expires = unix_ms() + TIME_MS;
        let mut tickets = self.open();
        let own = tickets.values().filter(|it| it.owner == owner).count();
        if own >= MOST_CONFIRMATIONS as usize {
            return Err(Cause::Busy.because("Too many pending delete confirmations"));
        }
        let ticket = Ticket {
            owner: owner.into(),
            expires,
            positions,
        };
        tickets.insert(token.clone(), ticket);
        Ok((token, expires))
    }

    /// It is used up, whatever becomes of it.
    pub(super) fn take(&self, owner: &str, token: &str) -> Result<Vec<Position>> {
        let mut tickets = self.open();
        let own = tickets.get(token).is_some_and(|it| it.owner == owner);
        let ticket = own.then(|| tickets.remove(token)).flatten();
        let ticket = ticket.ok_or_else(|| {
            let sentence = "the caller has no such delete confirmation, or not any more";
            say(NotDeleted::Expired, sentence)
        })?;
        Ok(ticket.positions)
    }

    pub(super) fn forget(&self, owner: &str) {
        self.open().retain(|_, ticket| ticket.owner != owner);
    }

    #[cfg(test)]
    pub(super) fn count(&self) -> usize {
        self.open().len()
    }
}
