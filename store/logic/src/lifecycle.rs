//! One namespace, as its owning process sees it.
//!
//! The state is changed by `apply` alone. Each namespace has its own value, and
//! `apply` takes one of them, so nothing that happens to one namespace can
//! change another.

use tv_contract::contract;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waiting {
    /// The file has not been opened yet.
    Opening,
    /// The file is being reopened after an uncertain write.
    Reopening,
    /// The file must be checked, and other processes may still have it open.
    Recovery,
    /// The file cannot be opened, and nothing happens to it until a person has
    /// chosen what to do. This one does not end by itself.
    Choice,
    /// Another process is this namespace's writer.
    OwnedElsewhere,
    /// Processes with another version of the database engine have it open.
    OtherEngine,
    /// The file cannot be opened; the store keeps trying.
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    DroppingWrites,
    RefusingWrites,
    TransactionsTimeOut,
    FileBusy,
    WritesFail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    MigrationFailed,
    SchemaNewer,
    IdentityMismatch,
    /// The migrations made something outside the namespace, or left a table
    /// without a retention limit.
    SchemaRejected,
    RegistrationInvalid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Waiting(Waiting),
    Ok,
    Degraded(Trouble),
    /// Off until the service asks for a reopen or the process restarts.
    Disabled(Refusal),
    /// A write had an unknown outcome. The service must reopen the namespace
    /// and read its data again before it may write.
    Fenced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Namespace {
    /// This process holds the namespace's ownership lock.
    pub owned: bool,
    pub state: State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    OwnershipTaken,
    OwnershipRefused,
    /// The migrations have run and the schema was accepted.
    Prepared,
    Rejected(Refusal),
    /// The file is closed, for the reason given.
    FileClosed(Waiting),
    /// A transaction committed; `drained` when the queue is now empty.
    Committed {
        drained: bool,
    },
    Trouble(Trouble),
    UncertainWrite,
    ReopenRequested,
}

pub const NEW: Namespace = Namespace {
    owned: false,
    state: State::Waiting(Waiting::Opening),
};

#[contract(
    id = "store.life.fenced_stays",
    promise = "A namespace fenced by an uncertain write stays fenced, whatever happens, until its service asks for a reopen.",
    statement = r#"
        ∀ (o : Bool) (e : lifecycle.Event), e ≠ .ReopenRequested →
          ∃ n, lifecycle.apply ⟨o, .Fenced⟩ e = .ok n ∧ n.state = .Fenced
    "#,
    tier = T4,
)]
#[contract(
    id = "store.life.disabled_stays",
    promise = "A disabled namespace stays disabled, with the same reason, until its service asks for a reopen.",
    statement = r#"
        ∀ (o : Bool) (r : lifecycle.Refusal) (e : lifecycle.Event), e ≠ .ReopenRequested →
          ∃ n, lifecycle.apply ⟨o, .Disabled r⟩ e = .ok n ∧ n.state = .Disabled r
    "#,
    tier = T4,
)]
#[contract(
    id = "store.life.usable_only_when_prepared",
    promise = "A namespace becomes usable in one way only: its owner has prepared its tables.",
    statement = r#"
        ∀ (n m : lifecycle.Namespace) (e : lifecycle.Event),
          lifecycle.usable n = .ok false → lifecycle.apply n e = .ok m →
            lifecycle.usable m = .ok true → e = .Prepared ∧ n.owned = true
    "#,
    tier = T4,
)]
#[contract(
    id = "store.life.uncertain_is_unusable",
    promise = "After an uncertain write the namespace cannot be used.",
    statement = r#"
        ∀ (n m : lifecycle.Namespace),
          lifecycle.apply n .UncertainWrite = .ok m → lifecycle.usable m = .ok false
    "#,
    tier = T4,
)]
pub fn apply(current: Namespace, event: Event) -> Namespace {
    let Namespace { owned, state } = current;
    match event {
        Event::OwnershipTaken => match state {
            State::Waiting(_) => Namespace {
                owned: true,
                state: State::Waiting(Waiting::Opening),
            },
            _ => current,
        },
        Event::OwnershipRefused => match state {
            State::Waiting(_) => Namespace {
                owned: false,
                state: State::Waiting(Waiting::OwnedElsewhere),
            },
            _ => current,
        },
        Event::ReopenRequested => match state {
            State::Disabled(_) | State::Fenced => Namespace {
                owned,
                state: State::Waiting(Waiting::Reopening),
            },
            _ => current,
        },
        Event::Prepared => match state {
            State::Waiting(_) if owned => Namespace {
                owned,
                state: State::Ok,
            },
            _ => current,
        },
        Event::Rejected(refusal) => match state {
            State::Waiting(_) => Namespace {
                owned,
                state: State::Disabled(refusal),
            },
            _ => current,
        },
        Event::FileClosed(reason) => match state {
            State::Waiting(_) | State::Ok | State::Degraded(_) => Namespace {
                owned,
                state: State::Waiting(reason),
            },
            State::Disabled(_) | State::Fenced => current,
        },
        Event::Committed { drained } => match state {
            State::Degraded(_) if drained => Namespace {
                owned,
                state: State::Ok,
            },
            _ => current,
        },
        Event::Trouble(trouble) => match state {
            State::Ok | State::Degraded(_) => Namespace {
                owned,
                state: State::Degraded(trouble),
            },
            _ => current,
        },
        Event::UncertainWrite => match state {
            State::Disabled(_) => current,
            _ => Namespace {
                owned,
                state: State::Fenced,
            },
        },
    }
}

/// Whether the service may read and write now.
#[contract(
    id = "store.life.usable_needs_ownership",
    promise = "A namespace can be used only by the process that holds its ownership lock.",
    statement = r#"
        ∀ (n : lifecycle.Namespace), lifecycle.usable n = .ok true → n.owned = true
    "#,
    tier = T4,
)]
pub fn usable(current: Namespace) -> bool {
    match current.state {
        State::Ok | State::Degraded(_) => current.owned,
        State::Waiting(_) | State::Disabled(_) | State::Fenced => false,
    }
}

/// Whether an open file should be prepared for this namespace.
pub fn wants_preparing(current: Namespace) -> bool {
    match current.state {
        State::Waiting(_) => true,
        State::Ok | State::Degraded(_) | State::Disabled(_) | State::Fenced => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    const EVENTS: [Event; 16] = [
        Event::OwnershipTaken,
        Event::OwnershipRefused,
        Event::Prepared,
        Event::Rejected(Refusal::MigrationFailed),
        Event::Rejected(Refusal::SchemaNewer),
        Event::FileClosed(Waiting::Reopening),
        Event::FileClosed(Waiting::Recovery),
        Event::FileClosed(Waiting::Choice),
        Event::FileClosed(Waiting::Unavailable),
        Event::Committed { drained: true },
        Event::Committed { drained: false },
        Event::Trouble(Trouble::DroppingWrites),
        Event::Trouble(Trouble::FileBusy),
        Event::Trouble(Trouble::WritesFail),
        Event::UncertainWrite,
        Event::ReopenRequested,
    ];

    /// Every state that can be reached from a new namespace.
    fn reachable() -> Vec<Namespace> {
        let mut all = Vec::from([NEW]);
        let mut next = 0;
        while next < all.len() {
            for event in EVENTS {
                let reached = apply(all[next], event);
                if !all.contains(&reached) {
                    all.push(reached);
                }
            }
            next += 1;
        }
        all
    }

    #[test]
    fn a_usable_namespace_is_always_owned() {
        let all = reachable();
        assert!(all.len() > 10);
        for namespace in all {
            let good = matches!(namespace.state, State::Ok | State::Degraded(_));
            assert!(!good || namespace.owned, "{namespace:?}");
            assert_eq!(usable(namespace), good);
        }
    }

    #[test]
    fn an_uncertain_write_is_left_only_by_an_explicit_reopen_and_preparing() {
        for namespace in reachable() {
            let after = apply(namespace, Event::UncertainWrite);
            assert!(!usable(after));
            if after.state != State::Fenced {
                continue;
            }
            for event in EVENTS {
                let next = apply(after, event);
                assert!(!usable(next));
                if next.state != State::Fenced {
                    assert_eq!(event, Event::ReopenRequested);
                }
            }
        }
    }

    #[test]
    fn a_refused_namespace_stays_off_until_asked() {
        for namespace in reachable() {
            if let State::Disabled(refusal) = namespace.state {
                for event in EVENTS {
                    let next = apply(namespace, event);
                    if event != Event::ReopenRequested {
                        assert_eq!(next.state, State::Disabled(refusal));
                    }
                }
            }
        }
    }

    /// Becoming usable takes `Prepared`; nothing else turns a namespace on.
    #[test]
    fn only_preparing_turns_a_namespace_on() {
        for namespace in reachable() {
            for event in EVENTS {
                if !usable(namespace) && usable(apply(namespace, event)) {
                    assert_eq!(event, Event::Prepared);
                }
            }
        }
    }
}
