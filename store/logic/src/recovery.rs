//! Who may touch the database file itself, and what they do with it.
//!
//! Three things on disk coordinate the processes. The *gate* is an exclusive
//! lock held only while opening or recovering. The *session* lock is held
//! shared by every process for as long as it has the file open, so holding it
//! exclusively proves that nobody else does. The *marker* is a small file that
//! says recovery is needed.

/// How the opener, who holds the gate, got the session lock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Session {
    /// Nobody has the file open.
    Exclusive,
    /// Others have it open.
    Shared,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MainFile {
    /// Neither the database nor a leftover of it.
    Absent,
    /// Side files without a database, or a database of no bytes.
    Remains,
    Present,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    NotDone,
    Sound,
    /// The engine or the integrity check rejected the contents.
    Unreadable,
    /// Written by a newer version of this crate.
    Newer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Run the full integrity check, then ask again.
    CheckFile,
    /// Open it. `clear_marker` when a check has just proved the file sound.
    Open { clear_marker: bool },
    /// No database and none to restore: start an empty one, unless a snapshot
    /// exists, which is then restored.
    RestoreOrCreate,
    /// Move the file aside, then restore the newest good snapshot.
    MoveAsideAndRestore,
    /// Make sure the marker exists, let go of both locks and try later.
    StandBack,
    /// Leave everything where it is and report it.
    LeaveAlone,
}

pub fn open_action(session: Session, marker: bool, file: MainFile, check: Check) -> Action {
    match session {
        Session::Shared => {
            if marker || file != MainFile::Present {
                Action::StandBack
            } else {
                Action::Open {
                    clear_marker: false,
                }
            }
        }
        Session::Exclusive => match (file, check) {
            (MainFile::Absent, _) => Action::RestoreOrCreate,
            (MainFile::Remains, _) => Action::MoveAsideAndRestore,
            (MainFile::Present, Check::NotDone) => Action::CheckFile,
            (MainFile::Present, Check::Sound) => Action::Open {
                clear_marker: marker,
            },
            (MainFile::Present, Check::Unreadable) => Action::MoveAsideAndRestore,
            (MainFile::Present, Check::Newer) => Action::LeaveAlone,
        },
    }
}

/// Whether an action changes or replaces the database file.
pub fn replaces_file(action: Action) -> bool {
    match action {
        Action::RestoreOrCreate | Action::MoveAsideAndRestore => true,
        Action::CheckFile | Action::Open { .. } | Action::StandBack | Action::LeaveAlone => false,
    }
}

/// Whether a process that has the file open must close it now, so that
/// recovery can get the exclusive session lock.
pub fn must_leave(marker: bool, file_replaced: bool) -> bool {
    marker || file_replaced
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineRule {
    /// The processes that have the file open run another engine version. Stay
    /// out until they have ended.
    Refuse,
    /// Alone with a file another version wrote: copy and verify it first.
    SnapshotFirst,
    Go,
}

/// Whether this process may open the file with its engine. `same_version` says
/// that the recorded version, which the last process to have the file alone
/// wrote down, is this process's own.
pub fn engine_rule(session: Session, file: MainFile, same_version: bool) -> EngineRule {
    match (session, file, same_version) {
        (_, _, true) => EngineRule::Go,
        (Session::Shared, _, false) => EngineRule::Refuse,
        (Session::Exclusive, MainFile::Present, false) => EngineRule::SnapshotFirst,
        (Session::Exclusive, MainFile::Absent | MainFile::Remains, false) => EngineRule::Go,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Suspicion {
    /// Write the marker, close the file and let recovery judge it.
    AskForRecovery,
    /// The file was found sound every time. The fault is in this process, so
    /// it goes without its store instead of stopping the others again.
    GiveUp,
}

/// This process met corruption, and `unconfirmed` earlier alarms of its own
/// ended with a sound file.
pub fn suspect(unconfirmed: u32, limit: u32) -> Suspicion {
    if unconfirmed < limit {
        Suspicion::AskForRecovery
    } else {
        Suspicion::GiveUp
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{collections::BTreeSet, vec::Vec};

    const FILES: [MainFile; 3] = [MainFile::Absent, MainFile::Remains, MainFile::Present];
    const CHECKS: [Check; 4] = [
        Check::NotDone,
        Check::Sound,
        Check::Unreadable,
        Check::Newer,
    ];

    #[test]
    fn only_an_exclusive_session_replaces_the_file() {
        for session in [Session::Exclusive, Session::Shared] {
            for marker in [false, true] {
                for file in FILES {
                    for check in CHECKS {
                        let action = open_action(session, marker, file, check);
                        if replaces_file(action) {
                            assert_eq!(session, Session::Exclusive);
                            assert!(check != Check::Sound || file != MainFile::Present);
                            assert!(check != Check::Newer || file != MainFile::Present);
                        }
                        // A marked file is opened only after a check proved it.
                        if marker
                            && action
                                == (Action::Open {
                                    clear_marker: false,
                                })
                        {
                            panic!("{session:?} {file:?} {check:?}");
                        }
                    }
                }
            }
        }
    }

    /// A process in the model. The program counter follows the store's code.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
    enum At {
        Away,
        /// Holds the gate, and nothing else yet.
        Gate,
        /// Holds the gate and the session lock exclusively.
        Alone,
        /// Holds the gate and the session lock exclusively, file being replaced.
        Replacing,
        /// Holds the session lock shared.
        Using,
    }

    #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
    struct World {
        at: [At; 3],
        marker: bool,
        damaged: bool,
    }

    fn successors(world: &World) -> Vec<World> {
        let mut result = Vec::new();
        for me in 0..3 {
            let others = |state: &[At]| {
                world
                    .at
                    .iter()
                    .enumerate()
                    .any(|(index, at)| index != me && state.contains(at))
            };
            let mut go = |at: At, marker: bool, damaged: bool| {
                let mut next = world.clone();
                next.at[me] = at;
                next.marker = marker;
                next.damaged = damaged;
                result.push(next);
            };
            // Dying releases every lock, wherever the process was.
            go(At::Away, world.marker, world.damaged);
            match world.at[me] {
                At::Away => {
                    if !others(&[At::Gate, At::Alone, At::Replacing]) {
                        go(At::Gate, world.marker, world.damaged);
                    }
                }
                At::Gate => {
                    let session = if others(&[At::Using, At::Alone, At::Replacing]) {
                        Session::Shared
                    } else {
                        Session::Exclusive
                    };
                    match open_action(session, world.marker, MainFile::Present, Check::NotDone) {
                        Action::Open { .. } => go(At::Using, world.marker, world.damaged),
                        Action::StandBack => go(At::Away, true, world.damaged),
                        Action::CheckFile => go(At::Alone, world.marker, world.damaged),
                        other => panic!("{other:?}"),
                    }
                }
                At::Alone => {
                    let check = if world.damaged {
                        Check::Unreadable
                    } else {
                        Check::Sound
                    };
                    match open_action(Session::Exclusive, world.marker, MainFile::Present, check) {
                        Action::Open { clear_marker } => {
                            go(At::Using, world.marker && !clear_marker, world.damaged);
                        }
                        action if replaces_file(action) => {
                            go(At::Replacing, world.marker, world.damaged)
                        }
                        other => panic!("{other:?}"),
                    }
                }
                At::Replacing => go(At::Alone, world.marker, false),
                At::Using => {
                    // The file goes bad, or this process notices that it has.
                    go(At::Using, world.marker, true);
                    if world.damaged {
                        go(At::Away, true, true);
                    }
                    if must_leave(world.marker, false) {
                        go(At::Away, world.marker, world.damaged);
                    }
                }
            }
        }
        result
    }

    /// Explore every interleaving of three processes that open, use, die, meet
    /// corruption and recover.
    #[test]
    fn nobody_uses_the_file_while_it_is_replaced() {
        let start = World {
            at: [At::Away; 3],
            marker: false,
            damaged: false,
        };
        let mut seen = BTreeSet::from([start.clone()]);
        let mut queue = Vec::from([start]);
        while let Some(world) = queue.pop() {
            let count = |at: At| world.at.iter().filter(|other| **other == at).count();
            let alone = count(At::Alone) + count(At::Replacing);
            assert!(
                alone == 0 || (alone == 1 && count(At::Using) == 0),
                "{world:?}"
            );
            for next in successors(&world) {
                if seen.insert(next.clone()) {
                    queue.push(next);
                }
            }
        }
        assert!(seen.len() > 50, "{}", seen.len());
        // Recovery is reachable, and so is a clean shared state after it.
        assert!(seen.iter().any(|world| world.at.contains(&At::Replacing)));
        // From every state there is a way back to a sound, unmarked, open file.
        for world in &seen {
            let mut reached = BTreeSet::from([world.clone()]);
            let mut queue = Vec::from([world.clone()]);
            let mut healed = false;
            while let Some(world) = queue.pop() {
                if !world.damaged && !world.marker && world.at.contains(&At::Using) {
                    healed = true;
                    break;
                }
                for next in successors(&world) {
                    if reached.insert(next.clone()) {
                        queue.push(next);
                    }
                }
            }
            assert!(healed, "stuck: {world:?}");
        }
    }

    /// Two engine versions never have the file open together, and a file is
    /// never opened by a version that did not write it without a copy first.
    #[test]
    fn engine_versions_do_not_mix() {
        for file in FILES {
            assert_eq!(
                engine_rule(Session::Shared, file, false),
                EngineRule::Refuse
            );
            for session in [Session::Shared, Session::Exclusive] {
                assert_eq!(engine_rule(session, file, true), EngineRule::Go);
            }
            assert_eq!(
                engine_rule(Session::Exclusive, file, false) == EngineRule::SnapshotFirst,
                file == MainFile::Present
            );
        }
    }

    #[test]
    fn repeated_false_alarms_end() {
        assert_eq!(suspect(0, 2), Suspicion::AskForRecovery);
        assert_eq!(suspect(2, 2), Suspicion::GiveUp);
    }
}
