//! Which snapshot to restore, and which to delete.
use alloc::vec::Vec;
use tv_contract::contract;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Unchecked,
    Good,
    Bad,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub taken_ms: i64,
    pub verdict: Verdict,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Check this one, record the verdict, and ask again.
    Check(usize),
    Restore(usize),
    NoneUsable,
}

/// Whether the snapshot at `index` is to be preferred to the best one so far.
fn better(snapshots: &[Snapshot], best: Option<usize>, index: usize) -> bool {
    if snapshots[index].verdict == Verdict::Bad {
        return false;
    }
    match best {
        None => true,
        Some(chosen) => snapshots[index].taken_ms > snapshots[chosen].taken_ms,
    }
}

/// The newest snapshot not known to be bad: restore it if it was checked and
/// is good, otherwise check it. An unchecked snapshot is never restored, and an
/// older one never while a newer one might still do.
#[contract(
    id = "store.snapshot.restores_newest_good",
    promise = "There is always an answer, and a snapshot is restored only if it was checked and is good, and only if every newer one is bad.",
    statement = r#"
        ∀ (s : Aeneas.Std.Slice snapshot.Snapshot),
          ∃ c, snapshot.choose s = .ok c ∧
            ∀ i, c = .Restore i →
              ∃ x, s.val[i.val]? = some x ∧ x.verdict = .Good ∧
                ∀ y ∈ s.val, x.taken_ms.val < y.taken_ms.val → y.verdict = .Bad
    "#,
    tier = T4,
)]
#[contract(
    id = "store.snapshot.empty_only_when_all_bad",
    promise = "The store says that there is nothing to restore only if every snapshot is known to be bad.",
    statement = r#"
        ∀ (s : Aeneas.Std.Slice snapshot.Snapshot),
          snapshot.choose s = .ok .NoneUsable ↔ ∀ y ∈ s.val, y.verdict = .Bad
    "#,
    tier = T4,
)]
pub fn choose(snapshots: &[Snapshot]) -> Choice {
    let mut best: Option<usize> = None;
    let mut index = 0;
    while index < snapshots.len() {
        if better(snapshots, best, index) {
            best = Some(index);
        }
        index += 1;
    }
    match best {
        None => Choice::NoneUsable,
        Some(index) => match snapshots[index].verdict {
            Verdict::Good => Choice::Restore(index),
            Verdict::Unchecked | Verdict::Bad => Choice::Check(index),
        },
    }
}

/// How many of the snapshots are newer than the one at `index`. Of two with the
/// same time, the later in the list counts as newer.
fn newer_than(taken_ms: &[i64], index: usize) -> usize {
    let mut newer = 0;
    let mut other = 0;
    while other < taken_ms.len() {
        if taken_ms[other] > taken_ms[index]
            || (taken_ms[other] == taken_ms[index] && other > index)
        {
            newer += 1;
        }
        other += 1;
    }
    newer
}

/// The snapshots to delete so that the newest `keep` stay (at least one does).
/// Called only after a new snapshot has been verified and published.
#[contract(
    id = "store.snapshot.newest_stay",
    promise = "Exactly the configured number of snapshots stays, at least one, and none that is deleted is newer than one that stays.",
    statement = r#"
        ∀ (t : Aeneas.Std.Slice Std.I64) (keep : Std.Usize),
          ∃ v, snapshot.expired t keep = .ok v ∧
            v.val.Nodup ∧ (∀ i ∈ v.val, i.val < t.val.length) ∧
            v.val.length = t.val.length - max 1 keep.val ∧
            ∀ i ∈ v.val, ∀ j < t.val.length, (∀ k ∈ v.val, k.val ≠ j) →
              ∀ x y, t.val[i.val]? = some x → t.val[j]? = some y → x.val ≤ y.val
    "#,
    tier = T4,
)]
pub fn expired(taken_ms: &[i64], keep: usize) -> Vec<usize> {
    let keep = if keep == 0 { 1 } else { keep };
    let mut result = Vec::new();
    let mut index = 0;
    while index < taken_ms.len() {
        if newer_than(taken_ms, index) >= keep {
            result.push(index);
        }
        index += 1;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every order and every soundness of up to five snapshots: the store's
    /// check-and-ask loop ends at the newest sound one, or at none.
    #[test]
    fn the_newest_sound_snapshot_wins() {
        for count in 0..=5_u32 {
            for sound in 0..1_u32 << count {
                for times in 0..4_u32.pow(count) {
                    let mut code = times;
                    let mut snapshots = Vec::new();
                    for _ in 0..count {
                        snapshots.push(Snapshot {
                            taken_ms: i64::from(code % 4),
                            verdict: Verdict::Unchecked,
                        });
                        code /= 4;
                    }
                    let mut checks = 0;
                    let chosen = loop {
                        match choose(&snapshots) {
                            Choice::Check(index) => {
                                assert_eq!(snapshots[index].verdict, Verdict::Unchecked);
                                let good = sound >> index & 1 == 1;
                                snapshots[index].verdict =
                                    if good { Verdict::Good } else { Verdict::Bad };
                                checks += 1;
                                assert!(checks <= count);
                            }
                            Choice::Restore(index) => break Some(index),
                            Choice::NoneUsable => break None,
                        }
                    };
                    let newest = (0..count as usize)
                        .filter(|index| sound >> index & 1 == 1)
                        .map(|index| snapshots[index].taken_ms)
                        .max();
                    assert_eq!(chosen.map(|index| snapshots[index].taken_ms), newest);
                    assert!(chosen.is_none_or(|index| sound >> index & 1 == 1));
                }
            }
        }
    }

    #[test]
    fn expiry_keeps_the_newest_and_never_everything() {
        assert_eq!(expired(&[5, 1, 9, 3], 2), [1, 3]);
        assert_eq!(expired(&[5, 1, 9, 3], 0), [0, 1, 3]);
        assert_eq!(expired(&[7, 7, 7], 1), [0, 1]);
        assert!(expired(&[], 1).is_empty() && expired(&[1, 2], 9).is_empty());
    }
}
