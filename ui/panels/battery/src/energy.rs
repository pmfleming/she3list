//! What has used the energy: one bar for each application, all on one scale.

use battery_core::seam::Sure;
use battery_core::used::{Sum, Who};
use kit::Sign;
use kit::chart::{From, Letters, Mark, Paint, Wide};
use kit::letters::first;
use kit::tokens::{Hue, Palette, radius};

use crate::board::{Cut, Spot, Told, WIDE, in_two, joined, on_tile, tile, words};
use crate::said::Voice;

const TOP: Spot = [0., 0., WIDE, 64.];
/// The top of the tile of the list.
const LIST: f32 = 76.;
/// Where the choice of the period lies, and the list.
pub const PERIOD_AT: Spot = [302., 12., 230., 40.];
/// How wide the list is.
const LONG: f32 = 514.;
/// A row is not higher than this.
const ROW: f32 = 104.;

/// Where the list lies on a page that is `high`.
pub fn apps_at(high: f32) -> Spot {
    [18., LIST + 10., LONG, high - LIST - 20.]
}

/// Where a row is on the picture of the list, on a page that is `page` high.
fn row_at(at: usize, rows: usize, page: f32) -> (f32, f32) {
    let all = apps_at(page)[3];
    let high = (all / rows.max(1) as f32).min(ROW);
    let top = (all - high * rows as f32) / 2.;
    (top + high * at as f32, high)
}

/// The row at a height of the list, if there is one.
pub fn at(y: f32, rows: usize, page: f32) -> Option<usize> {
    let (top, high) = row_at(0, rows, page);
    let at = ((y - top) / high).floor();
    (at >= 0. && at < rows as f32).then_some(at as usize)
}

fn total(voice: Voice, sum: &Sum) -> String {
    voice.fill("≈ {} Wh", &[&voice.finely(sum.total)])
}

/// The sum in words.
pub fn told(voice: Voice, sum: &Sum) -> Told {
    Told {
        at: [18., 12., 270., 40.],
        name: voice.say("Energy used in all"),
        value: joined([total(voice, sum), voice.sure(sum.sure)]),
    }
}

/// The sum, how sure it is, and the tile of the list.
pub fn ground(voice: Voice, sum: &Sum, colours: &Palette, wide: Wide) -> Vec<Mark> {
    let clay = Hue::Clay.rgba();
    let letters = Letters::new(26., 620.);
    let all = total(voice, sum);
    let mut x = 18. + wide(&all, letters) + 14.;
    let mut marks = vec![
        tile(TOP, colours),
        tile([0., LIST, WIDE, voice.high - LIST], colours),
    ];
    marks.push(words((18., 41.), From::Start, all, letters, clay));
    let sure = match sum.sure {
        Sure::Low => 1,
        Sure::Medium => 2,
        Sure::High => 3,
    };
    for (at, high) in [6., 11., 16.].into_iter().enumerate() {
        let ink = if at < sure { clay } else { colours.outline };
        marks.push(Mark::Box([x, 40. - high, 4., high], 2., Paint::Flat(ink)));
        x += 7.;
    }
    marks
}

/// The rows, and the names that are not whole. The place that is read is marked; one
/// within "Other" marks that row.
pub fn rows(
    voice: Voice,
    sum: &Sum,
    place: Option<usize>,
    colours: &Palette,
    wide: Wide,
) -> (Vec<Mark>, Vec<Cut>) {
    let clay = Hue::Clay.rgba();
    let (mut marks, mut cuts) = (Vec::new(), Vec::new());
    let marked = place.map(|it| it.min(sum.rows.saturating_sub(1)));
    let width = LONG;
    for (at, line) in sum.lines.iter().take(sum.rows).enumerate() {
        let (top, high) = row_at(at, sum.rows, voice.high);
        let middle = top + high / 2.;
        if marked == Some(at) {
            let area = [-10., top + 2., width + 20., high - 4.];
            let round = f32::from(radius::CORNER);
            marks.push(Mark::Box(area, round, Paint::Flat(colours.control)));
        }
        let ground = on_tile(clay, 0.22, colours);
        let square = [0., middle - 18., 36., 36.];
        marks.push(Mark::Box(square, 12., Paint::Flat(ground)));
        let others = matches!(line.who, Who::Others);
        let name = voice.who(line);
        if others {
            marks.push(Mark::Sign(Sign::More, (7., middle - 11.), 22., clay));
        } else {
            // The record has no picture of an application, so its first letter stands
            // for it.
            let letter = first(&name).to_uppercase();
            let bold = Letters::new(17., 650.);
            marks.push(words((18., middle + 6.), From::Middle, letter, bold, clay));
        }
        let small = Letters::new(14., 400.);
        let (left, right) = (52., width - 76. - 14.);
        let (lines, cut) = in_two(&name, right - left, &|text| wide(text, small));
        for (up, line) in lines.into_iter().rev().enumerate() {
            let at = (left, middle - 5. - up as f32 * 18.);
            marks.push(words(at, From::Start, line, small, colours.ink));
        }
        if cut {
            cuts.push(([left, middle - 38., right - left, 40.], name));
        }
        let track = |to: f32, ink| {
            let area = [left, middle + 5., to, 12.];
            Mark::Box(area, 6., Paint::Flat(ink))
        };
        let ground = if marked == Some(at) {
            colours.control_over
        } else {
            colours.control
        };
        marks.push(track(right - left, ground));
        let share = line.energy as f32 / sum.total.max(1) as f32;
        let long = ((right - left) * share.clamp(0., 1.)).max(if share > 0. { 4. } else { 0. });
        let ink = if others { colours.ink_faint } else { clay };
        if long > 0. {
            marks.push(track(long, ink));
        }
        let much = voice.finely(line.energy);
        let bold = Letters::new(14., 620.);
        marks.push(words(
            (width, middle + 5.),
            From::End,
            much,
            bold,
            colours.ink,
        ));
    }
    (marks, cuts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{HIGH, LOWEST};

    #[test]
    fn a_row_is_where_it_is_drawn() {
        for (rows, page) in (1..=5).flat_map(|it| [(it, HIGH), (it, LOWEST)]) {
            for row in 0..rows {
                let (top, high) = row_at(row, rows, page);
                // Two lines of a name, and what stands under them.
                assert!(high >= 72.);
                assert_eq!(at(top + 1., rows, page), Some(row));
                assert_eq!(at(top + high - 1., rows, page), Some(row));
            }
            assert_eq!(at(apps_at(page)[3] + 1., rows, page), None);
        }
        assert_eq!(at(-1., 5, HIGH), None);
    }
}
