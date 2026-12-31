//! How the namespaces of a directory are spread over files, and who may use it.
//!
//! A directory has one layout, written down in it. A process that wants the
//! other one is kept out. It would otherwise start with an empty database beside
//! the one that holds the data, and nobody would be told.

use tv_contract::contract;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Files {
    /// One file for all namespaces, opened by several processes.
    Shared,
    /// A file for each namespace, opened by its owner alone.
    PerNamespace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Go,
    /// Nobody has written the layout down yet, and nothing speaks against the
    /// one that is wanted. Write it down, unless somebody was faster, and look
    /// again.
    WriteDown,
    /// The directory belongs to the other layout.
    Refuse,
}

/// Whether a process that wants the layout `wanted` may use a directory.
/// `shared_there` and `separate_there` say which databases or snapshots are in
/// it. They only count while no layout is written down.
#[contract(
    id = "store.directory.one_layout",
    promise = "A process uses a directory exactly if the layout it wants is the one written down there.",
    statement = r#"
        ∀ (r : Option directory.Files) (s p : Bool) (w : directory.Files),
          directory.enter r s p w = .ok .Go ↔ r = some w
    "#,
    tier = T4,
)]
#[contract(
    id = "store.directory.nothing_is_hidden",
    promise = "A layout is written down only where none is yet and where there is no database of the other layout.",
    statement = r#"
        ∀ (r : Option directory.Files) (s p : Bool),
          (directory.enter r s p .Shared = .ok .WriteDown ↔ r = none ∧ p = false) ∧
            (directory.enter r s p .PerNamespace = .ok .WriteDown ↔ r = none ∧ s = false)
    "#,
    tier = T4,
)]
pub fn enter(
    recorded: Option<Files>,
    shared_there: bool,
    separate_there: bool,
    wanted: Files,
) -> Entry {
    match (recorded, wanted) {
        (Some(Files::Shared), Files::Shared) => Entry::Go,
        (Some(Files::PerNamespace), Files::PerNamespace) => Entry::Go,
        (Some(_), _) => Entry::Refuse,
        (None, Files::Shared) => {
            if separate_there {
                Entry::Refuse
            } else {
                Entry::WriteDown
            }
        }
        (None, Files::PerNamespace) => {
            if shared_there {
                Entry::Refuse
            } else {
                Entry::WriteDown
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_never_gets_a_second_layout() {
        let both = [Files::Shared, Files::PerNamespace];
        for wanted in both {
            for (shared, separate) in [(false, false), (false, true), (true, false), (true, true)] {
                for recorded in both {
                    let entry = enter(Some(recorded), shared, separate, wanted);
                    assert_eq!(entry == Entry::Go, recorded == wanted);
                    assert_ne!(entry, Entry::WriteDown);
                }
                let other = match wanted {
                    Files::Shared => separate,
                    Files::PerNamespace => shared,
                };
                let expected = if other {
                    Entry::Refuse
                } else {
                    Entry::WriteDown
                };
                assert_eq!(enter(None, shared, separate, wanted), expected);
            }
        }
    }
}
