//! How much of a table may stay.

use tv_contract::contract;

/// How many of the oldest rows must go so that at most `limit` remain.
#[contract(
    id = "store.retention.excess_rows",
    promise = "A sweep deletes as many rows as exceed the limit, and none if none do.",
    statement = r#"
        ∀ (rows limit : Std.U64),
          ∃ n, retention.excess_rows rows limit = .ok n ∧ n.val = rows.val - limit.val
    "#,
    tier = T4,
)]
pub fn excess_rows(rows: u64, limit: u64) -> u64 {
    rows.saturating_sub(limit)
}

/// Rows stamped before the result are too old. Never later than `now_ms`, so a
/// row stamped now or in the future is never too old.
#[contract(
    id = "store.retention.fresh_rows_stay",
    promise = "A row stamped now or later is never too old.",
    statement = r#"
        ∀ (now : Std.I64) (age : Std.U64),
          ∃ t, retention.oldest_kept now age = .ok t ∧ t.val ≤ now.val
    "#,
    tier = T4,
)]
pub fn oldest_kept(now_ms: i64, max_age_ms: u64) -> i64 {
    if max_age_ms > i64::MAX as u64 {
        i64::MIN
    } else {
        now_ms.saturating_sub(max_age_ms as i64)
    }
}

/// How many rows may be changed between two sweeps: a tenth of the smallest
/// limit, so a table never holds more than its limit, that tenth, and one
/// transaction.
pub fn slack(smallest_limit: u64) -> u64 {
    smallest_limit / 10
}

/// Whether the transaction that has just changed `changed` rows must sweep.
pub fn sweep_now(changed_since_sweep: u64, slack: u64, interval_passed: bool) -> bool {
    interval_passed || changed_since_sweep > slack
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_left_never_exceed_the_limit() {
        for rows in 0..40 {
            for limit in 0..40 {
                let left = rows - excess_rows(rows, limit);
                assert!(left <= limit);
                assert!(
                    rows > limit || left == rows,
                    "nothing is deleted under the limit"
                );
            }
        }
    }

    #[test]
    fn age_never_reaches_the_present() {
        for now in [i64::MIN, -5, 0, 5, i64::MAX] {
            for age in [0, 1, 10, i64::MAX as u64, u64::MAX] {
                assert!(oldest_kept(now, age) <= now);
            }
        }
        assert_eq!(oldest_kept(1000, 10), 990);
    }

    #[test]
    fn a_burst_or_the_clock_triggers_a_sweep() {
        assert!(!sweep_now(10, 10, false));
        assert!(sweep_now(11, 10, false));
        assert!(sweep_now(0, 10, true));
        assert_eq!(slack(9), 0);
    }
}
