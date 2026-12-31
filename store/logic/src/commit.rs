//! What may be said about a transaction once its last statement has run.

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
