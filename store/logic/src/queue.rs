//! Admission to a namespace's write queue, and whose turn it is.

use tv_contract::contract;

/// What a full queue does. Chosen once, when the namespace is registered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overflow {
    /// For logs: make room by dropping the oldest entries, and count them.
    DropOldest,
    /// For data that must not be lost silently: tell the caller.
    Refuse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub jobs: usize,
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    Accept,
    /// Drop the oldest queued job, then ask again.
    DropOldest,
    RefuseFull,
    /// The job alone exceeds the limit; dropping others would not help.
    RefuseTooLarge,
}

/// Decide about one incoming job, given what is queued now.
#[contract(
    id = "store.queue.accepted_fits",
    promise = "An accepted job never takes the queue past its limits.",
    statement = r#"
        ∀ (rule : queue.Overflow) (l : queue.Limits) (jobs : Std.Usize) (bytes incoming : Std.U64),
          queue.admit rule l jobs bytes incoming = .ok .Accept →
            jobs.val < l.jobs.val ∧ bytes.val + incoming.val ≤ l.bytes.val
    "#,
    tier = T4,
)]
#[contract(
    id = "store.queue.refuse_never_drops",
    promise = "A namespace that chose to be told of failures never loses a queued write to make room.",
    statement = r#"
        ∀ (l : queue.Limits) (jobs : Std.Usize) (bytes incoming : Std.U64),
          queue.admit .Refuse l jobs bytes incoming ≠ .ok .DropOldest
    "#,
    tier = T4,
)]
#[contract(
    id = "store.queue.admit_answers",
    promise = "Every job gets an answer; the arithmetic cannot overflow.",
    statement = r#"
        ∀ (rule : queue.Overflow) (l : queue.Limits) (jobs : Std.Usize) (bytes incoming : Std.U64),
          ∃ a, queue.admit rule l jobs bytes incoming = .ok a
    "#,
    tier = T4,
)]
pub fn admit(rule: Overflow, limits: Limits, jobs: usize, bytes: u64, incoming: u64) -> Admission {
    if incoming > limits.bytes || limits.jobs == 0 {
        return Admission::RefuseTooLarge;
    }
    // `bytes` never exceeds the limit, and `incoming` does not either, so the
    // subtraction cannot wrap.
    if jobs < limits.jobs && bytes <= limits.bytes - incoming {
        return Admission::Accept;
    }
    match rule {
        Overflow::DropOldest if jobs > 0 => Admission::DropOldest,
        Overflow::DropOldest | Overflow::Refuse => Admission::RefuseFull,
    }
}

/// The first namespace with work among those from `from` up to, not
/// including, `to`.
fn first_with_work(has_work: &[bool], from: usize, to: usize) -> Option<usize> {
    let mut index = from;
    while index < to && index < has_work.len() {
        if has_work[index] {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// The next namespace to serve: the first one with work after `last`, going
/// round. A namespace with work therefore waits for at most one turn of each
/// of the others.
#[contract(
    id = "store.queue.turn_has_work",
    promise = "If any namespace has work, one that has work is served.",
    statement = r#"
        ∀ (w : Aeneas.Std.Slice Bool) (last : Std.Usize),
          ∃ t, queue.next_turn w last = .ok t ∧
            (∀ i, t = some i → w.val[i.val]? = some true) ∧
            (t = none → ∀ b ∈ w.val, b = false)
    "#,
    tier = T4,
)]
#[contract(
    id = "store.queue.turns_go_round",
    promise = "Turns go round: no namespace with work stands between the last one served and the next, so none waits for more than one turn of each other.",
    statement = r#"
        ∀ (w : Aeneas.Std.Slice Bool) (last i : Std.Usize) (j : Nat),
          queue.next_turn w last = .ok (some i) → last.val < w.val.length → w.val[j]? = some true →
            (i.val + w.val.length - last.val - 1) % w.val.length ≤
              (j + w.val.length - last.val - 1) % w.val.length
    "#,
    tier = T4,
)]
#[contract(
    id = "store.queue.nobody_is_passed_twice",
    promise = "Over any run of turns, nobody who is waiting is passed over more than once by the same other: before a namespace gets a second turn, everyone who had work all the time has had one.",
    statement = r#"
        ∀ (w : Nat → Aeneas.Std.Slice Bool) (turn : Nat → Std.Usize) (n a b j : Nat), a < b →
          (∀ k, a ≤ k → k ≤ b →
            (w k).val.length = n ∧ (w k).val[j]? = some true ∧
              queue.next_turn (w k) (turn k) = .ok (some (turn (k + 1)))) →
          turn (a + 1) = turn (b + 1) →
            ∃ k, a ≤ k ∧ k ≤ b ∧ (turn (k + 1)).val = j
    "#,
    tier = T4,
)]
pub fn next_turn(has_work: &[bool], last: usize) -> Option<usize> {
    let count = has_work.len();
    let after = if last < count { last + 1 } else { 0 };
    match first_with_work(has_work, after, count) {
        Some(index) => Some(index),
        None => first_with_work(has_work, 0, after),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterBusy {
    /// Put the job back at the head of its queue.
    KeepQueued,
    /// Tell the caller that nothing was written.
    Report,
}

/// Another process held the write lock for the whole bounded wait, so the
/// transaction never began. Data that may be dropped may also wait in its
/// bounded queue; data that may not be lost silently is reported at once.
#[contract(
    id = "store.queue.busy_is_reported",
    promise = "When another process keeps the file busy, a write that must not be lost silently is reported to its caller.",
    statement = r#"
        ∀ (resumable : Bool), queue.after_busy .Refuse resumable = .ok .Report
    "#,
    tier = T4,
)]
pub fn after_busy(rule: Overflow, resumable: bool) -> AfterBusy {
    match rule {
        Overflow::DropOldest if resumable => AfterBusy::KeepQueued,
        Overflow::DropOldest | Overflow::Refuse => AfterBusy::Report,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    const LIMITS: Limits = Limits { jobs: 3, bytes: 10 };

    /// The loop the store runs around `admit`.
    fn enqueue(rule: Overflow, queue: &mut Vec<u64>, incoming: u64) -> (Admission, usize) {
        let mut dropped = 0;
        loop {
            match admit(rule, LIMITS, queue.len(), queue.iter().sum(), incoming) {
                Admission::Accept => {
                    queue.push(incoming);
                    return (Admission::Accept, dropped);
                }
                Admission::DropOldest => {
                    queue.remove(0);
                    dropped += 1;
                }
                refusal => return (refusal, dropped),
            }
        }
    }

    /// Every sequence of five jobs, for both rules: the limits always hold,
    /// `Refuse` never drops, and `DropOldest` refuses only the impossible.
    #[test]
    fn limits_hold_for_every_short_sequence() {
        const SIZES: [u64; 6] = [0, 1, 4, 9, 10, 11];
        for rule in [Overflow::DropOldest, Overflow::Refuse] {
            for code in 0..6_usize.pow(5) {
                let (mut code, mut queue) = (code, Vec::new());
                for _ in 0..5 {
                    let incoming = SIZES[code % 6];
                    code /= 6;
                    let before = queue.clone();
                    let (admission, dropped) = enqueue(rule, &mut queue, incoming);
                    assert!(
                        queue.len() <= LIMITS.jobs && queue.iter().sum::<u64>() <= LIMITS.bytes
                    );
                    match rule {
                        Overflow::Refuse => assert_eq!(dropped, 0),
                        Overflow::DropOldest => {
                            assert_eq!(admission == Admission::Accept, incoming <= LIMITS.bytes);
                        }
                    }
                    // Only the oldest go, and only when the new job is taken.
                    if admission == Admission::Accept {
                        assert_eq!(&queue[..queue.len() - 1], &before[dropped..]);
                    } else {
                        assert_eq!(queue, before);
                    }
                }
            }
        }
    }

    /// For every pattern of up to six busy namespaces, each one with work is
    /// served within one round, whoever was served last.
    #[test]
    fn nobody_waits_longer_than_one_round() {
        for count in 1..=6_usize {
            for pattern in 0..1_usize << count {
                let work: Vec<bool> = (0..count).map(|bit| pattern >> bit & 1 == 1).collect();
                for last in 0..count + 2 {
                    let mut turn = last;
                    let mut served = Vec::new();
                    for _ in 0..count {
                        match next_turn(&work, turn) {
                            Some(next) => {
                                assert!(work[next]);
                                served.push(next);
                                turn = next;
                            }
                            None => assert_eq!(pattern, 0),
                        }
                    }
                    for (index, has_work) in work.iter().enumerate() {
                        assert!(
                            !has_work || served.contains(&index),
                            "{work:?} after {last}"
                        );
                    }
                }
            }
        }
    }

    /// Up to five namespaces, one of which always has work, while the others may
    /// have some or none at every turn. Every run of turns is followed until that
    /// one is served; until then nobody else is served twice.
    #[test]
    fn nobody_is_passed_over_twice_by_the_same() {
        for count in 1..=5_usize {
            for waiting in 0..count {
                // Who was served last, and who has been since the run began.
                let mut open: Vec<(usize, usize)> = (0..=count).map(|last| (last, 0)).collect();
                let mut seen = open.clone();
                while let Some((last, served)) = open.pop() {
                    for pattern in 0..1_usize << count {
                        let has_work = |index| index == waiting || pattern >> index & 1 == 1;
                        let work: Vec<bool> = (0..count).map(has_work).collect();
                        let next = next_turn(&work, last).expect("somebody has work");
                        if next == waiting {
                            continue;
                        }
                        assert_eq!(served >> next & 1, 0, "{count} {waiting} {work:?} {last}");
                        let after = (next, served | 1 << next);
                        if !seen.contains(&after) {
                            seen.push(after);
                            open.push(after);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn only_droppable_data_waits_for_a_busy_file() {
        assert_eq!(
            after_busy(Overflow::DropOldest, true),
            AfterBusy::KeepQueued
        );
        assert_eq!(after_busy(Overflow::DropOldest, false), AfterBusy::Report);
        assert_eq!(after_busy(Overflow::Refuse, true), AfterBusy::Report);
    }
}
