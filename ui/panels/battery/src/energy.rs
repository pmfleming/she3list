//! What has used the energy: one bar for each application, all on one scale.

use battery_core::seam::Sure;
use battery_core::used::{Sum, Who};
use kit::Sign;
use kit::chart::{From, Letters, Mark, Paint, Wide};
use kit::tokens::{Hue, Palette, radius};

use crate::board::{HIGH, Spot, WIDE, on_tile, tile, words};
use crate::said::Voice;
use crate::sleep::fitting;

const TOP: Spot = [0., 0., WIDE, 64.];
const LIST: Spot = [0., 76., WIDE, HIGH - 76.];
/// Where the choice of the period lies, and the list.
pub const PERIOD_AT: Spot = [302., 12., 230., 40.];
pub const APPS_AT: Spot = [18., 86., 514., 522.];
/// A row is not higher than this.
const ROW: f32 = 104.;

/// Where a row is on the picture of the list.
fn row_at(at: usize, rows: usize) -> (f32, f32) {
    let high = (APPS_AT[3] / rows.max(1) as f32).min(ROW);
    let top = (APPS_AT[3] - high * rows as f32) / 2.;
    (top + high * at as f32, high)
}

/// The row at a height of the list, if there is one.
pub fn at(y: f32, rows: usize) -> Option<usize> {
    let (top, high) = row_at(0, rows);
    let at = ((y - top) / high).floor();
    (at >= 0. && at < rows as f32).then_some(at as usize)
}

/// The sum, how sure it is, and the tile of the list.
pub fn ground(voice: Voice, sum: &Sum, colours: &Palette, wide: Wide) -> Vec<Mark> {
    let clay = Hue::Clay.rgba();
    let letters = Letters::new(26., 620.);
    let all = voice.fill("≈ {} Wh", &[&voice.finely(sum.total)]);
    let mut x = 18. + wide(&all, letters) + 14.;
    let mut marks = vec![tile(TOP, colours), tile(LIST, colours)];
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

/// The rows. The place that is read is marked; one within "Other" marks that row.
pub fn rows(
    voice: Voice,
    sum: &Sum,
    place: Option<usize>,
    colours: &Palette,
    wide: Wide,
) -> Vec<Mark> {
    let clay = Hue::Clay.rgba();
    let mut marks = Vec::new();
    let marked = place.map(|it| it.min(sum.rows.saturating_sub(1)));
    let width = APPS_AT[2];
    for (at, line) in sum.lines.iter().take(sum.rows).enumerate() {
        let (top, high) = row_at(at, sum.rows);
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
            let letter = name.chars().next().map(|it| it.to_uppercase().to_string());
            let letter = letter.unwrap_or_default();
            let bold = Letters::new(17., 650.);
            marks.push(words((18., middle + 6.), From::Middle, letter, bold, clay));
        }
        let small = Letters::new(14., 400.);
        let (left, right) = (52., width - 76. - 14.);
        let name = fitting(name, right - left, &|text| wide(text, small));
        let at = (left, middle - 5.);
        marks.push(words(at, From::Start, name, small, colours.ink));
        let track = |to: f32, ink| {
            let area = [left, middle + 5., to, 12.];
            Mark::Box(area, 6., Paint::Flat(ink))
        };
        let ground = if marked.is_some_and(|it| it == at_row(top, sum.rows)) {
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
        marks.push(words((width, middle + 5.), From::End, much, bold, colours.ink));
    }
    marks
}

/// The row that begins there.
fn at_row(top: f32, rows: usize) -> usize {
    let (first, high) = row_at(0, rows);
    ((top - first) / high).round() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_is_where_it_is_drawn() {
        for rows in 1..=5 {
            for row in 0..rows {
                let (top, high) = row_at(row, rows);
                assert_eq!(at(top + 1., rows), Some(row));
                assert_eq!(at(top + high - 1., rows), Some(row));
                assert_eq!(at_row(top, rows), row);
            }
            assert_eq!(at(APPS_AT[3] + 1., rows), None);
        }
        assert_eq!(at(-1., 5), None);
    }
}
