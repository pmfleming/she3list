//! The store's decisions, with nothing else in them.
//!
//! Everything here is a total function over integers, booleans, enums and
//! slices: no I/O, no clock, no async, no dependencies, no panics. The crate
//! above asks these functions what to do and then does it.
//!
//! Each `#[contract]` states what a function promises, in plain words and in Lean.
//! `tv prove` checks the proofs, which live in the proof repository, against
//! this source. `SPECS.md` in the crate above is an index and no more.
//!
//! The code keeps to the Rust that Charon and Aeneas translate and model: loops
//! over an index, no removal from a `Vec`, integers rather than strings, no
//! labels, no `?` on an `Option`, no parameter named like its module.
#![no_std]
extern crate alloc;

use tv_contract::contract;

// The proofs are about code that stops at an overflow. This refuses to compile
// the crate, in any workspace and profile, when the checks are off.
tv_contract::require_overflow_checks!();

pub mod commit;
pub mod directory;
pub mod lifecycle;
pub mod log;
pub mod migration;
pub mod queue;
pub mod recovery;
pub mod retention;
pub mod snapshot;

/// Whether something done every `interval_ms` is due. A clock that went
/// backwards makes it due rather than postponing it for ever.
#[contract(
    id = "store.due.after_clock_change",
    promise = "Something that was never done, or was done in the future because the clock went back, is due.",
    statement = r#"
        ∀ (now interval : Std.I64),
          due none now interval = .ok true ∧
            ∀ last : Std.I64, now.val < last.val → due (some last) now interval = .ok true
    "#,
    tier = T4,
)]
pub fn due(last_ms: Option<i64>, now_ms: i64, interval_ms: i64) -> bool {
    match last_ms {
        None => true,
        Some(last) => now_ms < last || now_ms.saturating_sub(last) >= interval_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::due;

    #[test]
    fn due_after_the_interval_or_a_clock_step_backwards() {
        assert!(due(None, 0, 10));
        assert!(!due(Some(100), 109, 10));
        assert!(due(Some(100), 110, 10));
        assert!(due(Some(100), 99, 10));
        assert!(due(Some(i64::MIN), i64::MAX, 10));
    }
}
