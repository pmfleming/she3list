//! The energy by application: the largest, and what they are of the whole.

use crate::clock::share;
use crate::model::{Kind, Model, Page, Row, Service, USED_MS};
use crate::seam::{App, Period, Sure, Used};
use crate::text::{Text, copy};

/// So many applications have a row of their own.
pub const ROWS: usize = 4;
/// Energy that is still being added up is asked for again after so long.
pub const ADD_MS: u64 = 5_000;

/// Who has used it.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub enum Who {
    /// This application.
    App(Text),
    /// All that have no row.
    Others,
    /// This one of them.
    Within(Text),
    /// Those of them that nobody named.
    Rest,
}

/// A line of the list. Only the first [`Sum::rows`] are drawn as rows; the others are read
/// one by one.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Line {
    /// Who.
    pub who: Who,
    /// Milliwatt hours.
    pub energy: i64,
}

/// The energy as it is shown.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Sum {
    /// All of it.
    pub total: i64,
    /// How sure that is.
    pub sure: Sure,
    /// Its lines.
    pub lines: Vec<Line>,
    /// So many of them are rows.
    pub rows: usize,
}

/// What the tab shows.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub enum Sums {
    /// It was asked for.
    Reading,
    /// It is being added up.
    Adding,
    /// Nothing was used.
    Nothing,
    /// Nobody knows.
    Failed,
    /// This was used.
    Known(Sum),
}

/// Per cent of something, rounded. Nothing of nothing is nothing.
pub fn percent_of(part: i64, whole: i64) -> i64 {
    if whole <= 0 {
        return 0;
    }
    // Twice as fine, and then rounded, away from nothing. No amount is too large for it.
    let halves = share(part, 200, whole);
    let up = if halves < 0 { -1 } else { 1 };
    halves.saturating_add(up).checked_div(2).unwrap_or(0)
}

/// The place of the application that used most among those that are not taken yet.
fn largest(apps: &[App], taken: &[usize]) -> Option<usize> {
    let mut best: Option<usize> = None;
    let mut most = 0;
    let mut i = 0;
    while i < apps.len() {
        if let Some(app) = apps.get(i) {
            if app.energy > most && !holds(taken, i) {
                best = Some(i);
                most = app.energy;
            }
        }
        i = i.saturating_add(1);
    }
    best
}

fn holds(list: &[usize], n: usize) -> bool {
    let mut i = 0;
    while i < list.len() {
        if list.get(i) == Some(&n) {
            return true;
        }
        i = i.saturating_add(1);
    }
    false
}

/// Makes the list out of what was told. The rows add up to the whole, and what is within
/// the others adds up to them.
pub fn sum(told: i64, sure: Sure, apps: &[App]) -> Sum {
    let mut lines: Vec<Line> = Vec::new();
    let mut taken: Vec<usize> = Vec::new();
    let mut named: i64 = 0;
    let mut rows: i64 = 0;
    while let Some(place) = largest(apps, &taken) {
        taken.push(place);
        if let Some(app) = apps.get(place) {
            named = named.saturating_add(app.energy);
            let who = if lines.len() < ROWS {
                rows = named;
                Who::App(copy(&app.name))
            } else {
                Who::Within(copy(&app.name))
            };
            lines.push(Line {
                who,
                energy: app.energy,
            });
        }
    }
    // More than the whole cannot have been named: then the whole is what was named.
    let total = if told > named { told } else { named };
    let rest = total.saturating_sub(named);
    let others = total.saturating_sub(rows);
    let mut count = lines.len();
    if count > ROWS {
        count = ROWS;
    }
    if others > 0 {
        let named_others = lines.len() > count;
        lines.insert(
            count,
            Line {
                who: Who::Others,
                energy: others,
            },
        );
        count = count.saturating_add(1);
        if rest > 0 && named_others {
            lines.push(Line {
                who: Who::Rest,
                energy: rest,
            });
        }
    }
    Sum {
        total,
        sure,
        lines,
        rows: count,
    }
}

impl Model {
    /// Shows the energy of another period.
    pub fn since(&mut self, period: Period) {
        self.period = period;
    }

    /// Is the tab of the energy open?
    fn shows_sums(&self) -> bool {
        self.open
            && self.service == Service::Well
            && self.gone.is_none()
            && self.battery.is_some()
            && self.page == Page::Used
            && self.row == Row::Battery
    }

    /// When the energy has to be asked for next. `None` if nobody looks at it, or if it is
    /// being asked for.
    pub fn sums_at(&self) -> Option<u64> {
        if !self.shows_sums() || self.is_busy(Kind::Used) {
            return None;
        }
        match &self.used {
            Some((period, used)) if *period == self.period => {
                let wait = match used {
                    Used::Adding => ADD_MS,
                    _ => USED_MS,
                };
                match self.used_at {
                    Some(at) => Some(at.saturating_add(wait)),
                    None => Some(self.now.ms),
                }
            }
            _ => Some(self.now.ms),
        }
    }

    /// What the tab shows.
    pub fn sums(&self) -> Sums {
        match &self.used {
            Some((period, used)) if *period == self.period => match used {
                Used::Adding => Sums::Adding,
                Used::Failed => Sums::Failed,
                Used::Apps { total, sure, apps } => {
                    let sum = sum(*total, *sure, apps);
                    if sum.total <= 0 {
                        Sums::Nothing
                    } else {
                        Sums::Known(sum)
                    }
                }
            },
            _ => Sums::Reading,
        }
    }
}
