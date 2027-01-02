//! Who may touch the database file itself, and what they do with it.
//!
//! Three things on disk coordinate the processes. The *gate* is an exclusive
//! lock held only while opening or recovering. The *session* lock is held
//! shared by every process for as long as it has the file open, so holding it
//! exclusively proves that nobody else does. The *marker* is a small file that
//! says recovery is needed.

use tv_contract::contract;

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
    /// Neither the database nor any sign that there ever was one.
    Absent,
    /// The database is not there, but there was one: a record about it, a
    /// snapshot of it or a recovery that has begun is left.
    Gone,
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
    /// It fails every time, and nobody can tell whether the file is at fault.
    Unclear,
    /// Written by a newer version of this crate.
    Newer,
}

/// What a person has chosen for a database that cannot be opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chosen {
    /// Nobody has been asked yet, or nobody has answered.
    Nothing,
    /// To look again and to leave everything where it is.
    Keep,
    Restore,
    Empty,
}

/// What the owner of the data has laid down for the case of damage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Damage {
    /// Nothing is replaced until a person has chosen.
    Ask,
    /// There are no copies to go back to: start empty.
    StartEmpty,
}

/// What there may be of a namespace's data beside its database.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Copies {
    /// Snapshots, and every damaged file that was replaced. If the database
    /// cannot be opened, a person chooses what to do.
    Snapshots,
    /// No snapshots. A damaged or missing database is replaced by an empty one
    /// at once, and the damaged one is kept under another name.
    OnlyDamaged,
    /// Nothing. As before, but the damaged database is deleted: it may hold
    /// what somebody has wiped.
    Never,
    /// No snapshots, and nothing is decided in advance. If the database cannot
    /// be opened, a person chooses what to do, each time, and also whether the
    /// damaged one is kept under another name or deleted.
    AskEachTime,
}

/// Whether damage waits for a person.
#[contract(
    id = "store.recovery.asks_if_there_are_copies",
    promise = "A database starts empty without a question exactly if its owner has laid that down for a namespace without snapshots, whether the damaged one is kept or deleted.",
    statement = r#"
        ∀ (c : recovery.Copies),
          recovery.on_damage c = .ok .StartEmpty ↔ c = .OnlyDamaged ∨ c = .Never
    "#,
    tier = T4,
)]
pub fn on_damage(copies: Copies) -> Damage {
    match copies {
        Copies::Snapshots | Copies::AskEachTime => Damage::Ask,
        Copies::OnlyDamaged | Copies::Never => Damage::StartEmpty,
    }
}

/// Whether the database that is replaced is deleted, and not kept under another
/// name.
#[contract(
    id = "store.recovery.deleted_as_laid_down",
    promise = "As it is laid down, and as a person is told who is asked, a database that is replaced is deleted exactly if its namespace may keep nothing, or if he chooses to delete it.",
    statement = r#"
        ∀ (c : recovery.Copies) (r : Option recovery.Request),
          recovery.deletes c r = .ok true ↔ c = .Never ∨ r = some .DeleteAndStartEmpty
    "#,
    tier = T4,
)]
pub fn deletes(copies: Copies, chosen: Option<Request>) -> bool {
    match (copies, chosen) {
        (Copies::Never, _) | (_, Some(Request::DeleteAndStartEmpty)) => true,
        (Copies::Snapshots | Copies::OnlyDamaged | Copies::AskEachTime, _) => false,
    }
}

/// The same for a replacement that is carried out now. `told`: what the person
/// who chose it was told, perhaps under another rule.
#[contract(
    id = "store.recovery.done_as_told",
    promise = "Whoever was told that the old database is deleted, or that it is kept, gets exactly that, whatever is laid down by the time it is done.",
    statement = r#"
        ∀ (told : Bool) (c : recovery.Copies) (r : Option recovery.Request),
          recovery.deletes_now (some told) c r = .ok told ∧
            recovery.deletes_now none c r = recovery.deletes c r
    "#,
    tier = T4,
)]
pub fn deletes_now(told: Option<bool>, copies: Copies, chosen: Option<Request>) -> bool {
    match told {
        Some(told) => told,
        None => deletes(copies, chosen),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Run the full integrity check, then ask again.
    CheckFile,
    /// Open it. `clear_marker` when a check has just proved the file sound.
    Open { clear_marker: bool },
    /// The first start: make an empty database.
    Create,
    /// Set aside what is left, and put the newest good snapshot in its place.
    Restore,
    /// Set aside what is left, and make an empty database.
    StartEmpty,
    /// Leave everything as it is, and go on without a database until a person
    /// has chosen.
    AwaitChoice,
    /// Make sure the marker exists, let go of both locks and try later.
    StandBack,
    /// Leave everything where it is and report it.
    LeaveAlone,
}

/// What to do about a database that is damaged or gone, by a process that is
/// alone with it.
fn replacement(chosen: Chosen, damage: Damage) -> Action {
    match (chosen, damage) {
        (Chosen::Restore, _) => Action::Restore,
        (Chosen::Empty, _) => Action::StartEmpty,
        (Chosen::Keep, _) => Action::AwaitChoice,
        (Chosen::Nothing, Damage::StartEmpty) => Action::StartEmpty,
        (Chosen::Nothing, Damage::Ask) => Action::AwaitChoice,
    }
}

#[contract(
    id = "store.recovery.only_alone_replaces",
    promise = "The database file is made, moved or replaced only by a process that has proved that nobody else has it open.",
    statement = r#"
        ∀ (s : recovery.Session) (m : Bool) (f : recovery.MainFile) (c : recovery.Check)
            (w : recovery.Chosen) (d : recovery.Damage) (a : recovery.Action),
          recovery.open_action s m f c w d = .ok a → recovery.replaces_file a = .ok true →
            s = .Exclusive
    "#,
    tier = T4,
)]
#[contract(
    id = "store.recovery.only_unreadable_is_replaced",
    promise = "A database that is there is replaced only after a check has found it unreadable, or if a check could not tell and a person has chosen to replace it. A sound or newer one never is, whatever was chosen.",
    statement = r#"
        ∀ (s : recovery.Session) (m : Bool) (c : recovery.Check) (w : recovery.Chosen)
            (d : recovery.Damage) (a : recovery.Action),
          recovery.open_action s m .Present c w d = .ok a → recovery.replaces_file a = .ok true →
            c = .Unreadable ∨ (c = .Unclear ∧ w ≠ .Nothing)
    "#,
    tier = T4,
)]
#[contract(
    id = "store.recovery.nothing_replaced_unasked",
    promise = "While nobody has chosen, a database that was there is not replaced, unless its owner has laid down that damage starts empty.",
    statement = r#"
        ∀ (s : recovery.Session) (m : Bool) (f : recovery.MainFile) (c : recovery.Check)
            (a : recovery.Action),
          recovery.open_action s m f c .Nothing .Ask = .ok a → recovery.replaces_file a = .ok true →
            a = .Create ∧ f = .Absent
    "#,
    tier = T4,
)]
#[contract(
    id = "store.recovery.done_as_chosen",
    promise = "A snapshot is restored only if that was chosen, and an empty database takes the place of an earlier one only if that was chosen, or if nothing was and its owner has laid it down.",
    statement = r#"
        ∀ (s : recovery.Session) (m : Bool) (f : recovery.MainFile) (c : recovery.Check)
            (w : recovery.Chosen) (d : recovery.Damage),
          (recovery.open_action s m f c w d = .ok .Restore → w = .Restore) ∧
            (recovery.open_action s m f c w d = .ok .StartEmpty →
              w = .Empty ∨ (w = .Nothing ∧ d = .StartEmpty))
    "#,
    tier = T4,
)]
#[contract(
    id = "store.recovery.nobody_joins",
    promise = "Once recovery was asked for, nobody joins the processes that still have the file open.",
    statement = r#"
        ∀ (f : recovery.MainFile) (c : recovery.Check) (w : recovery.Chosen) (d : recovery.Damage),
          recovery.open_action .Shared true f c w d = .ok .StandBack
    "#,
    tier = T4,
)]
#[contract(
    id = "store.recovery.first_opens_checked",
    promise = "The first process to open the file does so only after a complete check.",
    statement = r#"
        ∀ (m b : Bool) (f : recovery.MainFile) (c : recovery.Check) (w : recovery.Chosen)
            (d : recovery.Damage),
          recovery.open_action .Exclusive m f c w d = .ok (.Open b) →
            f = .Present ∧ c = .Sound ∧ b = m
    "#,
    tier = T4,
)]
pub fn open_action(
    session: Session,
    marker: bool,
    file: MainFile,
    check: Check,
    chosen: Chosen,
    damage: Damage,
) -> Action {
    match session {
        Session::Shared => match (marker, file) {
            (false, MainFile::Present) => Action::Open {
                clear_marker: false,
            },
            _ => Action::StandBack,
        },
        Session::Exclusive => match (file, check) {
            (MainFile::Absent, _) => Action::Create,
            (MainFile::Gone, _) => replacement(chosen, damage),
            (MainFile::Remains, _) => replacement(chosen, damage),
            (MainFile::Present, Check::NotDone) => Action::CheckFile,
            (MainFile::Present, Check::Sound) => Action::Open {
                clear_marker: marker,
            },
            (MainFile::Present, Check::Unreadable) => replacement(chosen, damage),
            // Perhaps nothing is wrong with it, so only a person may give it up.
            (MainFile::Present, Check::Unclear) => replacement(chosen, Damage::Ask),
            (MainFile::Present, Check::Newer) => Action::LeaveAlone,
        },
    }
}

/// Whether an action puts a database in place, and moves away what was there.
pub fn replaces_file(action: Action) -> bool {
    match action {
        Action::Create | Action::Restore | Action::StartEmpty => true,
        Action::CheckFile
        | Action::Open { .. }
        | Action::AwaitChoice
        | Action::StandBack
        | Action::LeaveAlone => false,
    }
}

/// What exactly is wrong with a database, and so what a question is about. Some of them are one
/// problem to a person, and still not the same question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Diagnosis {
    Missing,
    Damaged,
    /// The engine fails on the file every time.
    EngineFails,
    /// Every check is passed, and this process finds damage all the same.
    Distrusted,
    /// The log beside it belongs to another one, or to an earlier state of it.
    ForeignLog,
    MissingLog,
    OtherEngine,
}

/// Written out, so that the proof can go through the cases.
fn same_problem(asked: Diagnosis, found: Diagnosis) -> bool {
    matches!(
        (asked, found),
        (Diagnosis::Missing, Diagnosis::Missing)
            | (Diagnosis::Damaged, Diagnosis::Damaged)
            | (Diagnosis::EngineFails, Diagnosis::EngineFails)
            | (Diagnosis::Distrusted, Diagnosis::Distrusted)
            | (Diagnosis::ForeignLog, Diagnosis::ForeignLog)
            | (Diagnosis::MissingLog, Diagnosis::MissingLog)
            | (Diagnosis::OtherEngine, Diagnosis::OtherEngine)
    )
}

/// The last word before anything is replaced: what becomes of the action that `open_action` has
/// decided. `there`: there is a database. `asked`: what the person was asked about, and `found`
/// what the last look has found. An answer that was for another problem is void, and the
/// person is asked about this one.
#[contract(
    id = "store.recovery.an_answer_is_for_its_problem",
    promise = "An answer replaces a database that is still there only if the last look finds the very problem that the person was asked about.",
    statement = r#"
        ∀ (a b : recovery.Action) (w : recovery.Chosen) (asked : Option recovery.Diagnosis)
            (found : recovery.Diagnosis),
          w ≠ .Nothing → recovery.carried_out a true w asked found = .ok b →
            recovery.replaces_file b = .ok true → asked = some found
    "#,
    tier = T4,
)]
pub fn carried_out(
    action: Action,
    there: bool,
    chosen: Chosen,
    asked: Option<Diagnosis>,
    found: Diagnosis,
) -> Action {
    let void = match (there, chosen) {
        (false, _) | (true, Chosen::Nothing) => false,
        (true, Chosen::Keep | Chosen::Restore | Chosen::Empty) => match asked {
            None => true,
            Some(asked) => !same_problem(asked, found),
        },
    };
    if void && replaces_file(action) {
        Action::AwaitChoice
    } else {
        action
    }
}

/// What a person can ask for while a database cannot be opened. To wait is to
/// ask for nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    /// Put the last good snapshot in the place of the database.
    RestoreSnapshot,
    /// Begin with an empty database. The old one is kept under another name,
    /// unless the namespace may keep nothing.
    StartEmpty,
    /// Delete the old database and begin with an empty one. Only where that is
    /// left to the person, with [`Copies::AskEachTime`].
    DeleteAndStartEmpty,
    /// Look at the database again. If it is there, it is not replaced, also if it
    /// is damaged and the namespace takes no snapshots, and a replacement that
    /// was begun before and has not touched it is over. If a replacement has
    /// already removed it, there is nothing to look at, and that is finished.
    TryAgain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Do it.
    Accept,
    /// Nothing waits for a choice.
    NotBroken,
    /// The question that was answered is not the one that is open.
    Outdated,
    /// An earlier request is being carried out.
    AlreadyAsked,
    /// There is no good snapshot to restore.
    NoSnapshot,
    /// This namespace does not leave that to the person.
    NotOffered,
}

/// Whether a request is one of the answers that a question offers.
pub fn offers(copies: Copies, snapshot: bool, request: Request) -> bool {
    match (request, copies) {
        (Request::RestoreSnapshot, _) => snapshot,
        (Request::DeleteAndStartEmpty, Copies::AskEachTime) => true,
        (Request::DeleteAndStartEmpty, _) => false,
        (Request::StartEmpty | Request::TryAgain, _) => true,
    }
}

/// Whether to carry out a request. `open` names the question that is waiting for
/// an answer, `about` the one that the person saw.
#[contract(
    id = "store.recovery.only_the_open_question",
    promise = "A request is carried out exactly if it answers the question that is open, no other one is being carried out, and it is one of the answers offered: a snapshot only if there is a good one, and to delete the database only where that is left to the person.",
    statement = r#"
        ∀ (o : Option Std.I64) (a : Std.I64) (snapshot busy : Bool) (c : recovery.Copies)
            (r : recovery.Request),
          recovery.consider o a snapshot c busy r = .ok .Accept ↔
            o = some a ∧ busy = false ∧ (r = .RestoreSnapshot → snapshot = true) ∧
              (r = .DeleteAndStartEmpty → c = .AskEachTime)
    "#,
    tier = T4,
)]
pub fn consider(
    open: Option<i64>,
    about: i64,
    snapshot: bool,
    copies: Copies,
    busy: bool,
    request: Request,
) -> Answer {
    if busy {
        return Answer::AlreadyAsked;
    }
    match open {
        None => Answer::NotBroken,
        Some(waiting) => {
            if waiting != about {
                return Answer::Outdated;
            }
            if offers(copies, snapshot, request) {
                return Answer::Accept;
            }
            match request {
                Request::RestoreSnapshot => Answer::NoSnapshot,
                Request::StartEmpty | Request::DeleteAndStartEmpty | Request::TryAgain => {
                    Answer::NotOffered
                }
            }
        }
    }
}

/// What a request means for the file, by itself. [`choice_now`] says what holds
/// if something was begun before.
#[contract(
    id = "store.recovery.trying_again_replaces_nothing",
    promise = "To try again is a choice of its own, and it replaces nothing, whatever is found and whatever the owner has laid down for damage. Only where there never was a database, one is made.",
    statement = r#"
        ∃ w, recovery.chosen_by .TryAgain = .ok w ∧
          ∀ (s : recovery.Session) (m : Bool) (f : recovery.MainFile) (c : recovery.Check)
              (d : recovery.Damage) (a : recovery.Action),
            recovery.open_action s m f c w d = .ok a → recovery.replaces_file a = .ok true →
              a = .Create ∧ f = .Absent
    "#,
    tier = T4,
)]
pub fn chosen_by(request: Request) -> Chosen {
    match request {
        Request::RestoreSnapshot => Chosen::Restore,
        Request::StartEmpty | Request::DeleteAndStartEmpty => Chosen::Empty,
        Request::TryAgain => Chosen::Keep,
    }
}

/// A replacement that was written down and has not ended, as the next process
/// finds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Begun {
    No,
    /// The owner of the data had laid it down, and nobody was asked.
    Unasked,
    /// A person had chosen it.
    Chosen(Request),
}

/// What holds for a database that is damaged or gone. `request`: what a person
/// has just asked for, about this very file. `asked`: he has been asked about it,
/// now or before the last restart, and has not answered.
#[contract(
    id = "store.recovery.asked_is_waited_for",
    promise = "Once a person has been asked about a database, nothing takes its place until he has answered, whatever the owner has laid down for damage, and whatever was begun without him. Only a replacement that he himself has chosen is finished.",
    statement = r#"
        ∀ (b : recovery.Begun) (s : recovery.Session) (m : Bool) (f : recovery.MainFile)
            (c : recovery.Check) (w : recovery.Chosen) (d : recovery.Damage) (a : recovery.Action),
          b = .No ∨ b = .Unasked →
            recovery.choice_now none true b f = .ok w → recovery.open_action s m f c w d = .ok a →
              recovery.replaces_file a = .ok true → a = .Create ∧ f = .Absent
    "#,
    tier = T4,
)]
#[contract(
    id = "store.recovery.trying_again_leaves_the_file",
    promise = "Whoever asks to try again never has a database replaced that is there, also if a replacement was written down before and has not touched it.",
    statement = r#"
        ∀ (asked m : Bool) (b : recovery.Begun) (s : recovery.Session) (c : recovery.Check)
            (w : recovery.Chosen) (d : recovery.Damage) (a : recovery.Action),
          recovery.choice_now (some .TryAgain) asked b .Present = .ok w →
            recovery.open_action s m .Present c w d = .ok a → recovery.replaces_file a = .ok false
    "#,
    tier = T4,
)]
#[contract(
    id = "store.recovery.each_time_means_each_time",
    promise = "A namespace that asks each time never has a database replaced unless a person has chosen that, whether he was asked before or not, and whatever was begun without him.",
    statement = r#"
        ∀ (r : Option recovery.Request) (asked m : Bool) (b : recovery.Begun)
            (s : recovery.Session) (f : recovery.MainFile) (c : recovery.Check)
            (w : recovery.Chosen) (d : recovery.Damage) (a : recovery.Action),
          r = none ∨ r = some .TryAgain → b = .No ∨ b = .Unasked →
            recovery.on_damage .AskEachTime = .ok d → recovery.choice_now r asked b f = .ok w →
              recovery.open_action s m f c w d = .ok a → recovery.replaces_file a = .ok true →
                a = .Create ∧ f = .Absent
    "#,
    tier = T4,
)]
pub fn choice_now(request: Option<Request>, asked: bool, begun: Begun, file: MainFile) -> Chosen {
    match (request, begun, file) {
        (Some(Request::RestoreSnapshot), _, _) => Chosen::Restore,
        (Some(Request::StartEmpty | Request::DeleteAndStartEmpty), _, _) => Chosen::Empty,
        // The database goes first, so nothing has happened to it yet, or it was
        // put back. The later choice counts.
        (Some(Request::TryAgain), _, MainFile::Present) => Chosen::Keep,
        // The place is empty, or nobody has chosen anything else since. What was
        // begun is finished.
        (_, Begun::Chosen(earlier), _) => chosen_by(earlier),
        (Some(Request::TryAgain), Begun::No, _) => Chosen::Keep,
        (Some(Request::TryAgain), Begun::Unasked, _) => Chosen::Nothing,
        (None, Begun::No | Begun::Unasked, _) => {
            if asked {
                Chosen::Keep
            } else {
                Chosen::Nothing
            }
        }
    }
}

/// Which database the report of a replacement that was begun is about, compared
/// with the one that is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    /// The report does not say.
    Unknown,
    /// Exactly this one, unchanged.
    This,
    Another,
}

/// Whether a replacement that was begun is over, although it has not said so.
/// `there`: there is a database. `placing`: the old one had gone, and the new one
/// was about to be put in its place. `chosen`: a person had chosen it.
#[contract(
    id = "store.recovery.a_choice_is_for_one_database",
    promise = "What a person has chosen for a database is over, and not carried out, once another one is there: one that somebody has put in its place, or the new one itself.",
    statement = r#"
        ∀ (placing : Bool) (about : recovery.About),
          recovery.is_over true placing about true = .ok false → placing = false ∧ about = .This
    "#,
    tier = T4,
)]
pub fn is_over(there: bool, placing: bool, about: About, chosen: bool) -> bool {
    if !there {
        return false;
    }
    match about {
        About::Another => true,
        // Nobody can say that this is the one which he was asked about.
        About::Unknown => placing || chosen,
        About::This => placing,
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
#[contract(
    id = "store.engine.same_or_out",
    promise = "A process joins others on the file only with the engine version they use.",
    statement = r#"
        ∀ (f : recovery.MainFile) (same : Bool),
          recovery.engine_rule .Shared f same = .ok .Go ↔ same = true
    "#,
    tier = T4,
)]
#[contract(
    id = "store.engine.copy_before_upgrade",
    promise = "A database written by another engine version is copied and verified before this one opens it.",
    statement = r#"
        recovery.engine_rule .Exclusive .Present false = .ok .SnapshotFirst
    "#,
    tier = T4,
)]
pub fn engine_rule(session: Session, file: MainFile, same_version: bool) -> EngineRule {
    match (session, file, same_version) {
        (_, _, true) => EngineRule::Go,
        (Session::Shared, _, false) => EngineRule::Refuse,
        (Session::Exclusive, MainFile::Present, false) => EngineRule::SnapshotFirst,
        (Session::Exclusive, MainFile::Absent | MainFile::Gone | MainFile::Remains, false) => {
            EngineRule::Go
        }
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
#[contract(
    id = "store.recovery.alarms_are_bounded",
    promise = "A process may raise only a fixed number of false alarms.",
    statement = r#"
        ∀ (u l : Std.U32), recovery.suspect u l = .ok .AskForRecovery ↔ u.val < l.val
    "#,
    tier = T4,
)]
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

    const FILES: [MainFile; 4] = [
        MainFile::Absent,
        MainFile::Gone,
        MainFile::Remains,
        MainFile::Present,
    ];
    const CHECKS: [Check; 5] = [
        Check::NotDone,
        Check::Sound,
        Check::Unreadable,
        Check::Unclear,
        Check::Newer,
    ];
    const CHOICES: [Chosen; 4] = [
        Chosen::Nothing,
        Chosen::Keep,
        Chosen::Restore,
        Chosen::Empty,
    ];

    /// Every case: session, marker, file, check, choice, rule and the action.
    type Case = (Session, bool, MainFile, Check, Chosen, Damage, Action);

    fn cases() -> Vec<Case> {
        let mut all = Vec::new();
        for session in [Session::Exclusive, Session::Shared] {
            for marker in [false, true] {
                for file in FILES {
                    for check in CHECKS {
                        for chosen in CHOICES {
                            for damage in [Damage::Ask, Damage::StartEmpty] {
                                let action =
                                    open_action(session, marker, file, check, chosen, damage);
                                all.push((session, marker, file, check, chosen, damage, action));
                            }
                        }
                    }
                }
            }
        }
        all
    }

    #[test]
    fn only_an_exclusive_session_replaces_the_file() {
        assert_eq!(cases().len(), 640);
        for (session, marker, file, check, chosen, _, action) in cases() {
            if replaces_file(action) {
                assert_eq!(session, Session::Exclusive);
                if file == MainFile::Present {
                    assert!(matches!(check, Check::Unreadable | Check::Unclear));
                    assert!(check == Check::Unreadable || chosen != Chosen::Nothing);
                }
                if chosen == chosen_by(Request::TryAgain) {
                    assert_eq!((action, file), (Action::Create, MainFile::Absent));
                }
            }
            // A marked file is opened only after a check proved it.
            let unproved = Action::Open {
                clear_marker: false,
            };
            assert!(
                !marker || action != unproved,
                "{session:?} {file:?} {check:?}"
            );
        }
    }

    /// Without a choice nothing that was there is replaced, unless the owner
    /// said so. With one, exactly that is done, and only where it is needed.
    #[test]
    fn a_choice_is_waited_for_and_obeyed() {
        for (session, _, file, check, chosen, damage, action) in cases() {
            let lost = match file {
                MainFile::Absent => false,
                MainFile::Gone | MainFile::Remains => true,
                MainFile::Present => matches!(check, Check::Unreadable | Check::Unclear),
            };
            if session == Session::Shared || !lost {
                assert_ne!(action, Action::AwaitChoice);
                assert!(!matches!(action, Action::Restore | Action::StartEmpty));
                continue;
            }
            let proved = file != MainFile::Present || check == Check::Unreadable;
            let expected = match chosen {
                Chosen::Restore => Action::Restore,
                Chosen::Empty => Action::StartEmpty,
                Chosen::Nothing if damage == Damage::StartEmpty && proved => Action::StartEmpty,
                Chosen::Nothing | Chosen::Keep => Action::AwaitChoice,
            };
            assert_eq!(action, expected, "{file:?} {check:?} {chosen:?} {damage:?}");
        }
    }

    #[test]
    fn only_who_laid_it_down_is_not_asked() {
        assert_eq!(on_damage(Copies::Snapshots), Damage::Ask);
        assert_eq!(on_damage(Copies::AskEachTime), Damage::Ask);
        assert_eq!(on_damage(Copies::OnlyDamaged), Damage::StartEmpty);
        assert_eq!(on_damage(Copies::Never), Damage::StartEmpty);
    }

    const KINDS: [Copies; 4] = [
        Copies::Snapshots,
        Copies::OnlyDamaged,
        Copies::Never,
        Copies::AskEachTime,
    ];
    const REQUESTS: [Request; 4] = [
        Request::RestoreSnapshot,
        Request::StartEmpty,
        Request::DeleteAndStartEmpty,
        Request::TryAgain,
    ];

    #[test]
    fn a_request_answers_the_question_that_is_open() {
        use Request::{DeleteAndStartEmpty, RestoreSnapshot, StartEmpty, TryAgain};
        for (copies, request) in KINDS
            .into_iter()
            .flat_map(|copies| REQUESTS.map(|request| (copies, request)))
        {
            for snapshot in [true, false] {
                let expected = match request {
                    RestoreSnapshot if !snapshot => Answer::NoSnapshot,
                    DeleteAndStartEmpty if copies != Copies::AskEachTime => Answer::NotOffered,
                    _ => Answer::Accept,
                };
                let answer = |open, busy| consider(open, 7, snapshot, copies, busy, request);
                assert_eq!(answer(Some(7), false), expected);
                assert_eq!(
                    offers(copies, snapshot, request),
                    expected == Answer::Accept
                );
                assert_eq!(answer(Some(8), false), Answer::Outdated);
                assert_eq!(answer(None, false), Answer::NotBroken);
                assert_eq!(answer(Some(7), true), Answer::AlreadyAsked);
            }
            let deleted = copies == Copies::Never || request == DeleteAndStartEmpty;
            assert_eq!(deletes(copies, Some(request)), deleted);
            assert_eq!(deletes(copies, None), copies == Copies::Never);
        }
        assert_eq!(chosen_by(TryAgain), Chosen::Keep);
        assert_eq!(chosen_by(RestoreSnapshot), Chosen::Restore);
        assert_eq!(chosen_by(StartEmpty), Chosen::Empty);
        assert_eq!(chosen_by(DeleteAndStartEmpty), Chosen::Empty);
    }

    /// Without a choice, whatever is found, whether it was asked about before and
    /// whatever was begun without the person: the database stays.
    #[test]
    fn asking_each_time_replaces_nothing_by_itself() {
        let damage = on_damage(Copies::AskEachTime);
        for (session, marker, file, check, _, _, _) in cases() {
            for request in [None, Some(Request::TryAgain)] {
                for begun in [Begun::No, Begun::Unasked] {
                    for asked in [true, false] {
                        let chosen = choice_now(request, asked, begun, file);
                        let action = open_action(session, marker, file, check, chosen, damage);
                        assert_eq!(
                            replaces_file(action),
                            session == Session::Exclusive && file == MainFile::Absent
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn who_was_asked_is_waited_for() {
        for (file, begun) in FILES
            .into_iter()
            .flat_map(|file| [(file, Begun::No), (file, Begun::Unasked)])
        {
            let unanswered = |asked| choice_now(None, asked, begun, file);
            assert_eq!(unanswered(true), Chosen::Keep);
            assert_eq!(unanswered(false), Chosen::Nothing);
        }
    }

    /// What was begun is finished, unless somebody has chosen something else
    /// since, and to look again is something else while the database is there.
    #[test]
    fn the_latest_choice_counts() {
        use Request::{DeleteAndStartEmpty, RestoreSnapshot, StartEmpty, TryAgain};
        let earlier = [
            Begun::No,
            Begun::Unasked,
            Begun::Chosen(RestoreSnapshot),
            Begun::Chosen(StartEmpty),
        ];
        for (file, asked, begun) in FILES.into_iter().flat_map(|file| {
            [true, false]
                .into_iter()
                .flat_map(move |asked| earlier.map(|begun| (file, asked, begun)))
        }) {
            let now = |request| choice_now(request, asked, begun, file);
            assert_eq!(now(Some(RestoreSnapshot)), Chosen::Restore);
            assert_eq!(now(Some(StartEmpty)), Chosen::Empty);
            assert_eq!(now(Some(DeleteAndStartEmpty)), Chosen::Empty);
            let again = match begun {
                _ if file == MainFile::Present => Chosen::Keep,
                Begun::No => Chosen::Keep,
                Begun::Unasked => Chosen::Nothing,
                Begun::Chosen(earlier) => chosen_by(earlier),
            };
            assert_eq!(now(Some(TryAgain)), again);
            match begun {
                Begun::Chosen(earlier) => assert_eq!(now(None), chosen_by(earlier)),
                Begun::No | Begun::Unasked => {
                    let waits = [Chosen::Nothing, Chosen::Keep][usize::from(asked)];
                    assert_eq!(now(None), waits);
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
        /// Holds nothing, and waits until its person has chosen.
        Waiting,
    }

    #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
    struct World {
        at: [At; 3],
        /// Whose person has chosen to replace the file.
        chosen: [bool; 3],
        marker: bool,
        damaged: bool,
        /// A replacement has begun: written down, and the old file moved away.
        begun: bool,
    }

    const START: World = World {
        at: [At::Away; 3],
        chosen: [false; 3],
        marker: false,
        damaged: false,
        begun: false,
    };

    /// The state of the file and what a check of it says.
    fn seen(world: &World) -> (MainFile, Check) {
        match (world.begun, world.damaged) {
            (true, _) => (MainFile::Gone, Check::NotDone),
            (false, true) => (MainFile::Present, Check::Unreadable),
            (false, false) => (MainFile::Present, Check::Sound),
        }
    }

    /// `people`: whether anybody ever chooses.
    fn successors(world: &World, people: bool) -> Vec<World> {
        let mut result = Vec::new();
        for me in 0..3 {
            let others = |state: &[At]| {
                world
                    .at
                    .iter()
                    .enumerate()
                    .any(|(index, at)| index != me && state.contains(at))
            };
            let mut go = |at: At, change: &dyn Fn(&mut World)| {
                let mut next = world.clone();
                next.at[me] = at;
                change(&mut next);
                result.push(next);
            };
            // Dying releases every lock, wherever the process was, and forgets
            // the choice, unless the replacement had begun.
            go(At::Away, &|next| next.chosen[me] = false);
            match world.at[me] {
                At::Away => {
                    if !others(&[At::Gate, At::Alone, At::Replacing]) {
                        go(At::Gate, &|_| {});
                    }
                }
                At::Waiting => {
                    if people {
                        go(At::Away, &|next| next.chosen[me] = true);
                    }
                    // Tries again, or saw that the file is another one.
                    go(At::Away, &|_| {});
                }
                At::Gate => {
                    let session = if others(&[At::Using, At::Alone, At::Replacing]) {
                        Session::Shared
                    } else {
                        Session::Exclusive
                    };
                    let action = open_action(
                        session,
                        world.marker,
                        MainFile::Present,
                        Check::NotDone,
                        Chosen::Nothing,
                        Damage::Ask,
                    );
                    match action {
                        // The file is sound or in use, so the choice is void.
                        Action::Open { .. } => go(At::Using, &|next| next.chosen[me] = false),
                        Action::StandBack => go(At::Away, &|next| next.marker = true),
                        Action::CheckFile => go(At::Alone, &|_| {}),
                        other => panic!("{other:?}"),
                    }
                }
                At::Alone => {
                    let chosen = if world.chosen[me] || world.begun {
                        Chosen::Restore
                    } else {
                        Chosen::Nothing
                    };
                    let (file, check) = seen(world);
                    let session = Session::Exclusive;
                    match open_action(session, world.marker, file, check, chosen, Damage::Ask) {
                        Action::Open { clear_marker } => go(At::Using, &|next| {
                            next.marker &= !clear_marker;
                            next.chosen[me] = false;
                        }),
                        Action::Restore => go(At::Replacing, &|next| next.begun = true),
                        Action::AwaitChoice => go(At::Waiting, &|_| {}),
                        other => panic!("{other:?}"),
                    }
                }
                At::Replacing => go(At::Alone, &|next| {
                    next.damaged = false;
                    next.begun = false;
                    next.chosen[me] = false;
                }),
                At::Using => {
                    // The file goes bad, or this process notices that it has.
                    go(At::Using, &|next| next.damaged = true);
                    if world.damaged {
                        go(At::Away, &|next| next.marker = true);
                    }
                    if must_leave(world.marker, false) {
                        go(At::Away, &|_| {});
                    }
                }
            }
        }
        result
    }

    fn reachable(start: &World, people: bool) -> BTreeSet<World> {
        let mut seen = BTreeSet::from([start.clone()]);
        let mut queue = Vec::from([start.clone()]);
        while let Some(world) = queue.pop() {
            for next in successors(&world, people) {
                if seen.insert(next.clone()) {
                    queue.push(next);
                }
            }
        }
        seen
    }

    /// Explore every interleaving of three processes that open, use, die, meet
    /// corruption, ask, are answered and recover.
    #[test]
    fn nobody_uses_the_file_while_it_is_replaced() {
        let seen = reachable(&START, true);
        for world in &seen {
            let count = |at: At| world.at.iter().filter(|other| **other == at).count();
            let alone = count(At::Alone) + count(At::Replacing);
            assert!(
                alone == 0 || (alone == 1 && count(At::Using) == 0),
                "{world:?}"
            );
            // Nobody uses a file whose replacement was cut off.
            assert!(!world.begun || count(At::Using) == 0, "{world:?}");
        }
        assert!(seen.len() > 200, "{}", seen.len());
        // Recovery is reachable, and so is a clean shared state after it.
        assert!(seen.iter().any(|world| world.at.contains(&At::Replacing)));
        // From every state there is a way back to a sound, unmarked, open file.
        // Going backwards from the good states finds all that lead there.
        let good = |world: &World| {
            !world.damaged && !world.marker && !world.begun && world.at.contains(&At::Using)
        };
        let mut healed: BTreeSet<World> =
            seen.iter().filter(|world| good(world)).cloned().collect();
        loop {
            let more: Vec<World> = seen
                .iter()
                .filter(|world| !healed.contains(*world))
                .filter(|world| {
                    let next = successors(world, true);
                    next.iter().any(|next| healed.contains(next))
                })
                .cloned()
                .collect();
            if more.is_empty() {
                break;
            }
            healed.extend(more);
        }
        let stuck = seen.iter().find(|world| !healed.contains(*world));
        assert!(stuck.is_none(), "stuck: {stuck:?}");
    }

    /// If nobody chooses, a damaged file stays what and where it is, whatever
    /// the processes do.
    #[test]
    fn without_a_choice_a_damaged_file_stays() {
        let start = World {
            damaged: true,
            ..START
        };
        let seen = reachable(&start, false);
        assert!(seen.iter().any(|world| world.at == [At::Waiting; 3]));
        for world in seen {
            assert!(world.damaged && !world.begun, "{world:?}");
            assert!(!world.at.contains(&At::Replacing) && !world.at.contains(&At::Using));
        }
    }

    #[test]
    fn what_was_told_is_done() {
        for copies in KINDS {
            for chosen in [
                None,
                Some(Request::StartEmpty),
                Some(Request::DeleteAndStartEmpty),
            ] {
                assert!(deletes_now(Some(true), copies, chosen));
                assert!(!deletes_now(Some(false), copies, chosen));
                let laid_down = deletes(copies, chosen);
                assert_eq!(deletes_now(None, copies, chosen), laid_down);
            }
        }
    }

    /// An answer replaces a database that is there only for the problem that it was about.
    /// Everything else is done as it was decided.
    #[test]
    fn an_answer_is_for_its_problem() {
        use Diagnosis::*;
        let problems = [
            Missing,
            Damaged,
            EngineFails,
            Distrusted,
            ForeignLog,
            MissingLog,
            OtherEngine,
        ];
        let asked = problems.into_iter().map(Some).chain([None]);
        for (asked, found) in asked.flat_map(|asked| problems.map(|found| (asked, found))) {
            for chosen in [
                Chosen::Nothing,
                Chosen::Keep,
                Chosen::Restore,
                Chosen::Empty,
            ] {
                for action in [Action::Restore, Action::StartEmpty, Action::Create] {
                    let now = |there| carried_out(action, there, chosen, asked, found);
                    assert_eq!(now(false), action);
                    let void = chosen != Chosen::Nothing && asked != Some(found);
                    let expected = if void { Action::AwaitChoice } else { action };
                    assert_eq!(now(true), expected);
                }
                for action in [
                    Action::CheckFile,
                    Action::Open { clear_marker: true },
                    Action::AwaitChoice,
                    Action::StandBack,
                    Action::LeaveAlone,
                ] {
                    assert_eq!(carried_out(action, true, chosen, asked, found), action);
                }
            }
        }
    }

    /// A replacement goes on if nothing is there, or exactly what it was about.
    #[test]
    fn a_choice_is_for_one_database() {
        for about in [About::Unknown, About::This, About::Another] {
            for placing in [false, true] {
                for chosen in [false, true] {
                    assert!(!is_over(false, placing, about, chosen));
                    let goes_on = match about {
                        About::This => !placing,
                        About::Unknown => !placing && !chosen,
                        About::Another => false,
                    };
                    assert_eq!(is_over(true, placing, about, chosen), !goes_on);
                }
            }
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
