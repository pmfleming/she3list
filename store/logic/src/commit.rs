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

/// `Committed` only for a successful `COMMIT`; `RolledBack` only when no
/// `COMMIT` was ever sent and `ROLLBACK` succeeded; otherwise `Uncertain`.
#[contract(
    id = "store.commit.committed",
    promise = "A transaction is reported as stored if and only if its COMMIT succeeded.",
    statement = r#"
        ∀ (c r : commit.Step), commit.settle c r = .ok .Committed ↔ c = .Succeeded
    "#,
    tier = T4,
)]
#[contract(
    id = "store.commit.rolled_back",
    promise = "A transaction is reported as not stored only if no COMMIT was sent and the ROLLBACK succeeded; everything else is uncertain.",
    statement = r#"
        ∀ (c r : commit.Step),
          (commit.settle c r = .ok .RolledBack ↔ c = .NotTried ∧ r = .Succeeded) ∧
            (commit.settle c r = .ok .Uncertain ↔
              c ≠ .Succeeded ∧ ¬(c = .NotTried ∧ r = .Succeeded))
    "#,
    tier = T4,
)]
pub fn settle(committing: Step, undoing: Step) -> Settled {
    match (committing, undoing) {
        (Step::Succeeded, _) => Settled::Committed,
        (Step::Failed, _) => Settled::Uncertain,
        (Step::NotTried, Step::Succeeded) => Settled::RolledBack,
        (Step::NotTried, Step::NotTried | Step::Failed) => Settled::Uncertain,
    }
}

#[cfg(test)]
mod tests {
    use super::{Settled, Step, settle};

    #[test]
    fn success_is_never_claimed_without_a_successful_commit() {
        let steps = [Step::NotTried, Step::Succeeded, Step::Failed];
        for commit in steps {
            for rollback in steps {
                let settled = settle(commit, rollback);
                assert_eq!(settled == Settled::Committed, commit == Step::Succeeded);
                assert_eq!(
                    settled == Settled::RolledBack,
                    commit == Step::NotTried && rollback == Step::Succeeded
                );
            }
        }
    }
}
