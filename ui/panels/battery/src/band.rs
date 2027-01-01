//! Which mode is on at which charge: a battery that lies, full at the left, with a part
//! for each mode and a line for each level.

use battery_core::charge::{Guard, Zone};
use battery_core::seam::Mode;
use battery_core::show::Band;
use gpui::Rgba;
use kit::chart::{From, Letters, Mark, Paint, Pen, Step, Wide, slice};
use kit::theme::mix;
use kit::tokens::battery::{CRITICAL, HOLLOW};
use kit::tokens::{Hue, Palette};
use kit::{Art, Sign};

use crate::board::{Spot, Told, WIDE, between, joined, tile, words};
use crate::said::Voice;

/// The battery inside its case: its left side and its width.
const BODY: (f32, f32) = (26., 486.);
const ROUND: f32 = 22.;
/// Two levels stand at least so far from each other.
const APART: f32 = 28.;

/// How high the tile is on a page that is so high. The switches under it stay as they are.
pub fn high(page: f32) -> f32 {
    page - 208.
}

/// The battery inside its case: left, top, width, height.
fn body(page: f32) -> Spot {
    let (x, w) = BODY;
    [x, between(page, 110., 134.), w, between(page, 140., 160.)]
}

/// What stands for a mode.
pub fn picture(mode: Mode) -> (Art, Hue) {
    match mode {
        Mode::Saver => (Art::Saver, Hue::Sage),
        Mode::Balanced => (Art::Balanced, Hue::Steel),
        Mode::Performance => (Art::Performance, Hue::Sand),
    }
}

/// Where a charge is. The last third has more than half of the room: that is where the
/// levels are.
pub fn at(percent: u32) -> f32 {
    let (x, w) = BODY;
    let percent = percent.min(100) as f32;
    if percent >= 30. {
        x + (100. - percent) / 70. * w * 0.42
    } else {
        x + w * 0.42 + (30. - percent) / 30. * w * 0.58
    }
}

/// Where the signs over the levels stand: low, critical, and hibernating. They never
/// touch, wherever the levels are.
pub fn signs(low: u32, critical: u32, reserve: u32) -> [f32; 3] {
    let (x, w) = BODY;
    let critical = at(critical).clamp(x + APART, x + w);
    let low = at(low).min(critical - APART);
    let free = |place: &f32| {
        let far = |other: f32| (place - other).abs() >= APART - 2.;
        far(low) && far(critical) && (x..=x + w + 22.).contains(place)
    };
    let own = at(reserve);
    let near = (0..300).flat_map(|by| [own + by as f32, own - by as f32]);
    [low, critical, near.into_iter().find(free).unwrap_or(own)]
}

/// The whole tile, for this mode.
pub fn ground(voice: Voice, mode: Mode, colours: &Palette, wide: Wide) -> Vec<Mark> {
    let model = voice.model;
    let mut marks = vec![tile([0., 0., WIDE, high(voice.high)], colours)];
    let (Some(battery), Some(levels)) = (&model.battery, model.levels()) else {
        return marks;
    };
    if model.is_mode_odd() {
        marks.extend(facts_at_top(voice, colours));
    }
    let whole = body(voice.high);
    let [x, y, w, h] = whole;
    let case = [x - 5., y - 5., w + 10., h + 10.];
    let cap = [10., y + 38., 14., h - 76.];
    marks.push(Mark::Box(case, 26., Paint::Flat(colours.control_over)));
    marks.push(Mark::Box(cap, 5., Paint::Flat(colours.outline)));
    marks.push(Mark::Box(whole, ROUND, Paint::Flat(HOLLOW)));
    let bands = model.bands();
    for band in &bands {
        marks.extend(part(
            voice,
            band,
            band.mode == Some(mode) && model.modes.is_some(),
            colours,
            wide,
        ));
    }
    let (low, critical, reserve) = (levels.low, levels.critical, model.reserve());
    let [over_low, over_critical, over_reserve] =
        signs(low.at, critical.at, reserve.map_or(0, |it| it.at));
    let ink = |on, ink| if on { ink } else { colours.ink_faint };
    let mut line = |percent, over: f32, sign, sign_ink, pen| {
        let (top, foot) = (y - 20., y + h + 8.);
        let path = vec![(over, top), (at(percent), y - 12.), (at(percent), foot)];
        marks.push(Mark::Line(path, pen));
        marks.push(Mark::Sign(sign, (over - 10., y - 44.), 20., sign_ink));
    };
    let pen = |on| {
        if on {
            Pen::new(2.5, colours.ink)
        } else {
            Pen::dashes(2.5, (5., 5.), colours.ink_faint)
        }
    };
    let sand = ink(low.on, Hue::Sand.rgba());
    line(low.at, over_low, Sign::Low, sand, pen(low.on));
    let red = ink(critical.on, CRITICAL);
    line(
        critical.at,
        over_critical,
        Sign::Critical,
        red,
        pen(critical.on),
    );
    let reserve = reserve.filter(|it| it.on && model.guard(it) != Guard::Cannot);
    if let Some(reserve) = reserve {
        let steel = Hue::Steel.rgba();
        let pen = Pen::dashes(2.5, (4., 5.), steel);
        line(reserve.at, over_reserve, Sign::Flake, steel, pen);
    }
    let now = at(battery.percent);
    let tip = [(now, y - 4.), (now - 9., y - 17.), (now + 9., y - 17.)];
    let steps = vec![
        Step::To(tip[0]),
        Step::Line(tip[1]),
        Step::Line(tip[2]),
        Step::Close,
    ];
    marks.push(Mark::Fill(steps, Paint::Flat(colours.accent_over)));
    let down = vec![(now, y - 4.), (now, y + h + 4.)];
    marks.push(Mark::Line(down, Pen::dots(2., 7., colours.accent_over)));
    marks
}

/// The modes from full to empty in words, and what does not agree.
pub fn told(voice: Voice) -> Option<Told> {
    let model = voice.model;
    (model.battery.as_ref()).and(model.levels())?;
    let name = |mode: Option<Mode>| match mode {
        Some(mode) => voice.mode(mode),
        None => voice.say("Not known"),
    };
    let bands = model.bands();
    let bands = bands.iter().filter(|it| it.from > it.to).map(|it| {
        let sentence = if it.waits {
            "{} from {}%, not now"
        } else {
            "{} from {}%"
        };
        voice.fill(sentence, &[&name(it.mode), &it.from.to_string()])
    });
    let facts = facts(voice).map(|(name, value)| format!("{name}: {value}"));
    let odd = facts.into_iter().filter(|_| model.is_mode_odd());
    Some(Told {
        at: [0., 0., WIDE, high(voice.high)],
        name: voice.say("Power mode at each charge"),
        value: joined(bands.chain(odd)),
    })
}

/// The part of one mode, with its picture and its name.
fn part(voice: Voice, band: &Band, chosen: bool, colours: &Palette, wide: Wide) -> Vec<Mark> {
    let whole = body(voice.high);
    let [x, y, w, h] = whole;
    let (from, to) = (at(band.from), at(band.to));
    let (middle, room) = ((from + to) / 2., to - from);
    let mut marks = Vec::new();
    if room <= 0. {
        return marks;
    }
    // Without the service nobody knows what was picked.
    let shown = band.mode.map(picture);
    let share = match (band.waits, chosen) {
        (true, _) => 0.05,
        (_, true) => 0.62,
        _ => 0.16,
    };
    let ground = shown.map_or(HOLLOW, |(_, hue)| mix(hue.rgba(), share, HOLLOW));
    let steps = slice(whole, ROUND, (from, to));
    marks.push(Mark::Fill(steps, Paint::Flat(ground)));
    if band.waits && room > 10. {
        let area = [from + 5., y + 5., room - 10., h - 10.];
        let pen = Pen::dashes(1.5, (4., 5.), colours.outline);
        marks.push(Mark::Frame(area, 12., pen));
    }
    let size = (room - 10.).min(48.);
    if let Some((art, _)) = shown.filter(|_| size > 14.) {
        let corner = (middle - size / 2., y + (h - size) / 2.);
        marks.push(Mark::Art(art, corner, size));
        // A picture has no strength of its own: what is over it takes some away.
        let over = match (band.waits, chosen) {
            (true, _) => 0.65,
            (_, true) => 0.,
            _ => 0.3,
        };
        let veil = Paint::Flat(Rgba { a: over, ..ground });
        if over > 0. {
            marks.push(Mark::Box([corner.0, corner.1, size, size], 0., veil));
        }
    }
    if room > 54. {
        let name = match (band.by, band.mode) {
            (_, None) => voice.say("Not known"),
            (Zone::Normal, Some(mode)) => voice.fill("You: {}", &[&voice.mode(mode)]),
            (_, Some(mode)) => voice.mode(mode),
        };
        let letters = Letters::new(14., if chosen { 650. } else { 400. });
        let half = wide(&name, letters) / 2.;
        let place = middle.clamp(6. + half, WIDE - 6. - half);
        let ink = if chosen {
            colours.ink
        } else {
            colours.ink_soft
        };
        marks.push(words(
            (place, y + h + 30.),
            From::Middle,
            name,
            letters,
            ink,
        ));
        if band.keeps {
            let on = voice.model.levels().is_some_and(|it| match band.by {
                Zone::Critical => it.critical.on,
                _ => it.low.on,
            });
            let sign = if on { Sign::Bell } else { Sign::Ban };
            let corner = (middle - 9., y + h + 38.);
            marks.push(Mark::Sign(sign, corner, 18., colours.ink_soft));
        }
    }
    debug_assert!(from >= x && to <= x + w + 0.1);
    marks
}

/// What is in force, what was picked, and what the levels do: said only if these are
/// not the same.
fn facts(voice: Voice) -> [(String, String); 3] {
    let model = voice.model;
    let on = model.mode_on();
    let on = on.map_or_else(|| voice.say("Not known"), |it| voice.mode(it));
    let picked = model.modes.as_ref().map(|it| it.picked);
    let picked = picked.map_or_else(|| voice.say("Not known"), |it| voice.mode(it));
    [
        (voice.say("In force"), on),
        (voice.say("You picked"), picked),
        (voice.say("By charge"), voice.by_charge()),
    ]
}

fn facts_at_top(voice: Voice, colours: &Palette) -> Vec<Mark> {
    let place = |(at, (name, value)): (usize, (String, String))| {
        let x = 18. + at as f32 * 176.5;
        let small = Letters::new(12., 400.);
        let large = Letters::new(15., 500.);
        [
            words((x, 28.), From::Start, name, small, colours.ink_soft),
            words((x, 48.), From::Start, value, large, colours.ink),
        ]
    };
    facts(voice)
        .into_iter()
        .enumerate()
        .flat_map(place)
        .collect()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        #[test]
        fn a_lower_charge_is_further_right(a in 0u32..=100, b in 0u32..=100) {
            prop_assert_eq!(a < b, at(a) > at(b));
        }

        #[test]
        fn the_signs_of_the_levels_never_touch(
            low in 0u32..=100, under in 0u32..=100, reserve in 1u32..=20,
        ) {
            let [low, critical, own] = signs(low, low.min(under), reserve);
            prop_assert!((low - critical).abs() >= 27.9);
            prop_assert!((own - critical).abs() >= 25.9);
            prop_assert!((own - low).abs() >= 25.9);
        }
    }
}
