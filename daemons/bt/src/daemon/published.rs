//! Atomic full-state publication. These revisions are not delivery sequences.
use bt_api::model::Watermark;
use tokio::sync::watch;

pub(super) const MAX_REVISION: u64 = (1_u64 << 53) - 1;

#[derive(Clone, PartialEq)]
pub(super) struct Published<T> {
    pub(super) value: T,
    /// It goes with every answer, a refusal too: an old unavailable read must not
    /// invalidate a newer available observation.
    pub(super) watermark: Watermark,
}

impl<T> Published<T> {
    pub(super) fn new(value: T) -> Self {
        Self {
            value,
            watermark: Watermark {
                epoch: uuid::Uuid::new_v4().to_string(),
                revision: 1,
                previous_epoch: None,
            },
        }
    }

    #[cfg(test)]
    pub(super) fn marked(value: T, epoch: &str, revision: u64, before: Option<&str>) -> Self {
        Self {
            value,
            watermark: Watermark {
                epoch: epoch.into(),
                revision,
                previous_epoch: before.map(str::to_owned),
            },
        }
    }
}

impl<T: PartialEq> Published<T> {
    pub(super) fn update(sender: &watch::Sender<Self>, next: T) {
        sender.send_if_modified(|current| {
            if current.value == next {
                return false;
            }
            if current.watermark.revision == MAX_REVISION {
                // A coalescing watch may skip the final revision of the old
                // epoch. Explicit lineage allows that transition without
                // accepting an unrelated or retired epoch from a late read.
                current.watermark.previous_epoch = Some(current.watermark.epoch.clone());
                current.watermark.epoch = uuid::Uuid::new_v4().to_string();
                current.watermark.revision = 1;
            } else {
                current.watermark.revision += 1;
            }
            current.value = next;
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captured_reads_and_coalesced_watches_keep_their_own_watermark() {
        let (sender, mut receiver) = watch::channel(Published::new(0));
        let before = receiver.borrow_and_update().clone();
        Published::update(&sender, 0);
        assert!(!receiver.has_changed().unwrap());
        for n in 1..=3 {
            Published::update(&sender, n);
        }
        let latest = receiver.borrow_and_update().clone();
        assert_eq!((before.value, before.watermark.revision), (0, 1));
        assert_eq!((latest.value, latest.watermark.revision), (3, 4));
        assert_eq!(latest.watermark.epoch, before.watermark.epoch);
        assert!(*sender.subscribe().borrow() == latest);
        assert!(*sender.borrow() == latest);
    }

    #[test]
    fn errors_rollover_and_new_publishers_never_reuse_state_identity() {
        let initial = Published::new(Err("loading"));
        let epoch = initial.watermark.epoch.clone();
        assert_ne!(Published::new(initial.value).watermark.epoch, epoch);
        let (sender, _) = watch::channel(initial);
        sender.send_modify(|state| state.watermark.revision = MAX_REVISION);
        Published::update(&sender, Err("unavailable"));
        let next = sender.borrow().clone();
        assert_eq!(next.value, Err("unavailable"));
        assert_eq!(next.watermark.revision, 1);
        assert_ne!(next.watermark.epoch, epoch);
        assert_eq!(next.watermark.previous_epoch.as_ref(), Some(&epoch));
        Published::update(&sender, Ok(()));
        let coalesced = sender.borrow().clone();
        assert_eq!(coalesced.watermark.revision, 2);
        assert_eq!(coalesced.watermark.previous_epoch, Some(epoch));
    }
}
