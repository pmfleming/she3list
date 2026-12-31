//! When the shared log is moved into the database file.

use tv_contract::contract;

/// Four megabytes: a few seconds of heavy writing, weeks of quiet use.
pub const WORTH_IT: u64 = 4 << 20;
pub const OVERDUE: u64 = 32 << 20;
/// Past about a gigabyte the engine's shared index of the log is full, and one
/// failed write then locks every reader out (turso#12321).
pub const TOO_LONG: u64 = 256 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emptying {
    Leave,
    /// Empty it if nobody happens to be reading.
    IfQuiet,
    /// Empty it, and wait for a pause in the reading if need be.
    Wait,
    /// Somebody has kept it from being emptied all along. Everybody closes the
    /// file once, and the next one to open it, alone, empties it.
    CloseEverywhere,
}

#[contract(
    id = "store.log.thresholds",
    promise = "A log shorter than four megabytes is left alone, and only one of 256 megabytes or more makes the processes close the file.",
    statement = r#"
        ∀ (n : Std.U64),
          (log.emptying n = .ok .Leave ↔ n.val < 4194304) ∧
            (log.emptying n = .ok .CloseEverywhere ↔ 268435456 ≤ n.val)
    "#,
    tier = T4,
)]
pub fn emptying(log_bytes: u64) -> Emptying {
    if log_bytes < WORTH_IT {
        Emptying::Leave
    } else if log_bytes < OVERDUE {
        Emptying::IfQuiet
    } else if log_bytes < TOO_LONG {
        Emptying::Wait
    } else {
        Emptying::CloseEverywhere
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_longer_log_is_never_treated_more_lightly() {
        let rank = |bytes| match emptying(bytes) {
            Emptying::Leave => 0,
            Emptying::IfQuiet => 1,
            Emptying::Wait => 2,
            Emptying::CloseEverywhere => 3,
        };
        let steps = [
            0,
            WORTH_IT - 1,
            WORTH_IT,
            OVERDUE - 1,
            OVERDUE,
            TOO_LONG - 1,
            TOO_LONG,
            u64::MAX,
        ];
        assert_eq!(steps.map(rank), [0, 0, 1, 1, 2, 2, 3, 3]);
    }
}
