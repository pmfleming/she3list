//! What may be said about a transaction once its last statement has run.

use tv_contract::contract;

/// What happened to one closing statement (`COMMIT` or `ROLLBACK`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    NotTried,
    Succeeded,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settled {
    Committed,
    RolledBack,
    /// Nobody can say. The namespace is fenced and the file reopened.
    Uncertain,
}

/// `Committed` only for a successful `COMMIT` in the file that is still the
/// database afterwards; `RolledBack` only when no `COMMIT` was ever sent and
/// `ROLLBACK` succeeded; otherwise `Uncertain`.
///
/// `in_place`: after the closing statement, the names of the database and of its log
/// still led to the files that it was sent to.
#[contract(
    id = "store.commit.committed",
    promise = "A transaction is reported as stored if and only if its COMMIT succeeded and the file it was sent to was still the database afterwards.",
    statement = r#"
        ∀ (c r : commit.Step) (p : Bool),
          commit.settle c r p = .ok .Committed ↔ c = .Succeeded ∧ p = true
    "#,
    tier = T4,
)]
#[contract(
    id = "store.commit.rolled_back",
    promise = "A transaction is reported as not stored only if no COMMIT was sent and the ROLLBACK succeeded; everything else is uncertain.",
    statement = r#"
        ∀ (c r : commit.Step) (p : Bool),
          (commit.settle c r p = .ok .RolledBack ↔ c = .NotTried ∧ r = .Succeeded) ∧
            (commit.settle c r p = .ok .Uncertain ↔
              ¬(c = .Succeeded ∧ p = true) ∧ ¬(c = .NotTried ∧ r = .Succeeded))
    "#,
    tier = T4,
)]
pub fn settle(committing: Step, undoing: Step, in_place: bool) -> Settled {
    match (committing, undoing) {
        (Step::Succeeded, _) if in_place => Settled::Committed,
        (Step::Succeeded | Step::Failed, _) => Settled::Uncertain,
        (Step::NotTried, Step::Succeeded) => Settled::RolledBack,
        (Step::NotTried, Step::NotTried | Step::Failed) => Settled::Uncertain,
    }
}

#[cfg(test)]
mod tests {
    use super::{Settled, Step, settle};

    #[test]
    fn success_is_never_claimed_without_a_successful_commit_in_the_database() {
        let steps = [Step::NotTried, Step::Succeeded, Step::Failed];
        for commit in steps {
            for rollback in steps {
                for in_place in [true, false] {
                    let settled = settle(commit, rollback, in_place);
                    assert_eq!(
                        settled == Settled::Committed,
                        commit == Step::Succeeded && in_place
                    );
                    assert_eq!(
                        settled == Settled::RolledBack,
                        commit == Step::NotTried && rollback == Step::Succeeded
                    );
                }
            }
        }
    }
}
