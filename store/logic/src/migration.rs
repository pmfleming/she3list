//! Which migrations a namespace still needs.

use tv_contract::contract;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Run the migrations from this index to the end of the list, in order.
    /// An index equal to the list's length means nothing is left to do.
    RunFrom(usize),
    /// The file was written by a newer program. Leave it alone.
    Newer,
    /// The program's own list is not 1, 2, 3, ...
    Malformed,
}

/// `recorded` is the version the file holds (0 for a new namespace) and
/// `known` the versions this program can apply, in the order it lists them.
#[allow(
    clippy::len_zero,
    reason = "`is_empty` on a slice has no model in Aeneas"
)]
#[contract(
    id = "store.migration.runs_what_is_missing",
    promise = "There is always an answer, and migrations start with the first one the file has not had, and only from a list numbered 1, 2, 3, and so on.",
    statement = r#"
        ∀ (recorded : Std.U32) (known : Aeneas.Std.Slice Std.U32),
          ∃ p, migration.plan recorded known = .ok p ∧
            ∀ i, p = .RunFrom i →
              i.val = recorded.val ∧ i.val ≤ known.val.length ∧
                ∀ k v, known.val[k]? = some v → v.val = k + 1
    "#,
    tier = T4,
)]
#[contract(
    id = "store.migration.newer_is_left_alone",
    promise = "A file with a version this program does not know is left alone.",
    statement = r#"
        ∀ (recorded : Std.U32) (known : Aeneas.Std.Slice Std.U32) (i : Std.Usize),
          known.val.length < recorded.val → migration.plan recorded known ≠ .ok (.RunFrom i)
    "#,
    tier = T4,
)]
pub fn plan(recorded: u32, known: &[u32]) -> Plan {
    if known.len() == 0 {
        return Plan::Malformed;
    }
    let mut expected: u32 = 1;
    let mut index = 0;
    while index < known.len() {
        if known[index] != expected || expected == u32::MAX {
            return Plan::Malformed;
        }
        expected += 1;
        index += 1;
    }
    // Here `expected` is one more than the newest known version.
    if recorded >= expected {
        return Plan::Newer;
    }
    Plan::RunFrom(recorded as usize)
}

#[cfg(test)]
mod tests {
    use super::{Plan, plan};

    #[test]
    fn runs_exactly_what_is_missing() {
        assert_eq!(plan(0, &[1, 2, 3]), Plan::RunFrom(0));
        assert_eq!(plan(2, &[1, 2, 3]), Plan::RunFrom(2));
        assert_eq!(plan(3, &[1, 2, 3]), Plan::RunFrom(3));
        assert_eq!(plan(4, &[1, 2, 3]), Plan::Newer);
        assert_eq!(plan(u32::MAX, &[1]), Plan::Newer);
    }

    #[test]
    fn refuses_a_list_with_a_gap_a_repeat_or_a_wrong_order() {
        for known in [&[][..], &[2], &[1, 3], &[1, 1], &[2, 1], &[0, 1]] {
            assert_eq!(plan(0, known), Plan::Malformed, "{known:?}");
        }
    }
}
