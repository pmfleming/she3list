//! Lists that everybody may watch: what goes on, and the last of it that ended.
use bt_api::requests::{File, MOST_ENDED, Scan};
use tokio::sync::watch;

pub(crate) trait Entry: Clone {
    fn id(&self) -> &str;
    /// Nothing more comes of it.
    fn is_over(&self) -> bool;
}

impl Entry for Scan {
    fn id(&self) -> &str {
        &self.request_id
    }
    fn is_over(&self) -> bool {
        self.state.is_over()
    }
}

impl Entry for File {
    fn id(&self) -> &str {
        &self.request_id
    }
    fn is_over(&self) -> bool {
        self.state.is_over()
    }
}

pub(crate) struct Board<T>(watch::Sender<Vec<T>>);

impl<T> Default for Board<T> {
    fn default() -> Self {
        Self(watch::Sender::new(Vec::new()))
    }
}

impl<T: Entry> Board<T> {
    pub(crate) fn watch(&self) -> watch::Receiver<Vec<T>> {
        self.0.subscribe()
    }

    pub(crate) fn list(&self) -> Vec<T> {
        self.0.borrow().clone()
    }

    /// Writes how `entry` is now. Those that ended are in the order of their ends.
    pub(crate) fn put(&self, entry: T) {
        self.0.send_modify(|list| {
            let place = list.iter().position(|it| it.id() == entry.id());
            match place {
                Some(place) if !entry.is_over() => list[place] = entry,
                place => {
                    if let Some(place) = place {
                        list.remove(place);
                    }
                    list.push(entry);
                }
            }
            forget_old(list, T::is_over);
        });
    }
}

/// Keeps the last [`MOST_ENDED`] of those that are `over`, and all others.
pub(crate) fn forget_old<T>(list: &mut Vec<T>, over: impl Fn(&T) -> bool) {
    let mut surplus = list
        .iter()
        .filter(|it| over(it))
        .count()
        .saturating_sub(MOST_ENDED);
    list.retain(|it| {
        let goes = surplus > 0 && over(it);
        surplus -= usize::from(goes);
        !goes
    });
}

#[cfg(test)]
mod tests {
    use bt_api::requests::{Direction, FileState};

    use super::*;

    fn file(number: usize, state: FileState) -> File {
        File {
            request_id: format!("file-{number}"),
            direction: Direction::Outgoing,
            device_key: "device".into(),
            device_name: None,
            file_name: "name".into(),
            media_type: None,
            state,
            transferred: 0,
            size: 1,
        }
    }

    #[test]
    fn what_goes_on_stays_and_of_the_rest_the_last_ones() {
        let board = Board::default();
        board.put(file(0, FileState::Queued));
        for number in 1..=MOST_ENDED + 2 {
            board.put(file(number, FileState::Queued));
        }
        // The later ones end first.
        for number in (1..=MOST_ENDED + 2).rev() {
            board.put(file(number, FileState::Completed));
        }
        board.put(file(0, FileState::Active));
        let left = board.list();
        assert_eq!(left.len(), 1 + MOST_ENDED);
        assert_eq!(left[0], file(0, FileState::Active));
        assert_eq!(left[1], file(MOST_ENDED, FileState::Completed));
        assert_eq!(left[MOST_ENDED], file(1, FileState::Completed));
    }
}
