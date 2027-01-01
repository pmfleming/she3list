//! What is left of each battery: how much of what it held when it was new.

use battery_core::seam::Pack;
use battery_core::show::health;
use kit::chart::{From, Letters, Mark, Paint, Pen, Wide};
use kit::theme::mix;
use kit::tokens::battery::{HOLLOW, ON_CHARGE};
use kit::tokens::{Hue, Palette};
use kit::vessel::{hatched, number};
use kit_core::desk::words::string;

use crate::board::{Cut, GAP, HIGH, Spot, Told, WIDE, in_two, joined, tile, words};
use crate::said::Voice;

/// The measures of a picture.
struct Size {
    /// The left side of the case.
    left: f32,
    wide: f32,
    high: f32,
    round: f32,
    /// The cap: its left side from the middle, and its width.
    cap: (f32, f32),
    /// The number, its unit, and how far under the line it stands, or over it.
    number: (f32, f32, f32, f32),
    /// From here on it stands over the line.
    room: f32,
    /// Where the words begin, and how much room they have.
    words: (f32, f32),
}

const LARGE: Size = Size {
    left: 59.,
    wide: 168.,
    high: 430.,
    round: 24.,
    cap: (28., 56.),
    number: (40., 20., 64., 20.),
    room: 80.,
    words: (275., 220.),
};
const SMALL: Size = Size {
    left: 87.,
    wide: 112.,
    high: 190.,
    round: 16.,
    cap: (20., 40.),
    number: (28., 16., 44., 14.),
    room: 56.,
    words: (247., 220.),
};

/// The tiles, one for each battery, and the names that are not whole.
pub fn ground(voice: Voice, colours: &Palette, wide: Wide) -> (Vec<Mark>, Vec<Cut>) {
    let (mut marks, mut cuts) = (Vec::new(), Vec::new());
    let Some(battery) = &voice.model.battery else {
        return (marks, cuts);
    };
    let count = battery.packs.len();
    let high = tile_high(voice, count);
    let size = if count < 2 { LARGE } else { SMALL };
    let size = &Size {
        high: size.high * voice.high / HIGH,
        ..size
    };
    for (at, pack) in battery.packs.iter().enumerate() {
        let area = tile_at(at, high);
        marks.push(tile(area, colours));
        marks.extend(one(pack, area, size, colours, wide));
        let middle = area[1] + high / 2.;
        let (more, cut) = facts(voice, pack, middle, size, colours, wide);
        marks.extend(more);
        cuts.extend(cut);
    }
    (marks, cuts)
}

/// How high the tile of each of so many is.
fn tile_high(voice: Voice, count: usize) -> f32 {
    let count = count.max(1) as f32;
    (voice.high - GAP * (count - 1.)) / count
}

fn tile_at(at: usize, high: f32) -> Spot {
    [0., (high + GAP) * at as f32, WIDE, high]
}

/// Each battery in words.
pub fn told(voice: Voice) -> Vec<Told> {
    let packs = voice.model.battery.as_ref().map(|it| &it.packs[..]);
    let packs = packs.unwrap_or_default();
    let high = tile_high(voice, packs.len());
    let one = |(at, pack): (usize, &Pack)| Told {
        at: tile_at(at, high),
        name: match packs.len() {
            1 => voice.say("Battery health"),
            _ => voice.fill("Health of {}", &[&string(&pack.key)]),
        },
        value: joined([
            health(pack).map_or_else(String::new, |it| {
                voice.fill("Holds {}% of what it held new", &[&it.to_string()])
            }),
            joined(about(voice, pack)),
        ]),
    };
    packs.iter().enumerate().map(one).collect()
}

fn one(
    pack: &Pack,
    [_, top, _, tall]: Spot,
    size: &Size,
    colours: &Palette,
    wide: Wide,
) -> Vec<Mark> {
    let whole = size.high + 28.;
    let y = top + (tall - whole) / 2. + 24.;
    let holds = health(pack);
    let share = holds.unwrap_or(0).clamp(0, 100) as f32;
    let cut = y + (100. - share) / 100. * size.high;
    let middle = size.left + size.wide / 2.;
    let inside = [size.left + 4., y, size.wide - 8., size.high];
    let round = size.round - 4.;
    let flat = |ink| Paint::Flat(ink);
    let (cap, across) = size.cap;
    let cap = [middle - cap, y - 18., across, 22.];
    let case = [size.left, y - 4., size.wide, size.high + 8.];
    let mut marks = vec![
        Mark::Box(cap, 7., flat(colours.outline)),
        Mark::Box(case, size.round, flat(colours.control_over)),
        Mark::Box(inside, round, flat(HOLLOW)),
    ];
    if holds.is_some() {
        let green = mix(Hue::Sage.rgba(), 0.82, HOLLOW);
        marks.push(Mark::Within(
            cut,
            y + size.high,
            vec![Mark::Box(inside, round, flat(green))],
        ));
        if share < 100. {
            marks.push(hatched(inside, round, cut, colours.outline));
            let line = vec![(size.left, cut), (size.left + size.wide, cut)];
            marks.push(Mark::Line(line, Pen::new(2.5, colours.ink)));
        }
    }
    let (large, small, under, over) = size.number;
    let low = holds.is_none() || cut + size.room > y + size.high;
    let place = match holds {
        None => y + size.high / 2.,
        Some(_) if low => cut - over,
        Some(_) => cut + under,
    };
    let ink = if low { colours.ink } else { ON_CHARGE };
    let letters = (Letters::new(large, 650.), Letters::new(small, 650.));
    match holds {
        Some(holds) => {
            let text = holds.to_string().into();
            marks.extend(number((middle, place), text, letters, ink, wide));
        }
        None => marks.push(words((middle, place), From::Middle, "–", letters.0, ink)),
    }
    marks
}

/// What is known of it: the amounts, how often it was full, who made it and its number.
fn about(voice: Voice, pack: &Pack) -> [String; 4] {
    let several = voice.model.has_several();
    let key = string(&pack.key);
    let serial = string(&pack.serial);
    let serial = match (serial.is_empty(), several) {
        (true, true) => String::new(),
        (true, false) => key,
        (_, true) => serial,
        (_, false) => voice.fill("{} · serial {}", &[&key, &serial]),
    };
    let amount = voice.fill(
        "{} / {} Wh",
        &[&voice.energy(pack.full), &voice.energy(pack.new)],
    );
    let cycles = match pack.cycles {
        Some(1) => voice.say("1 cycle"),
        Some(cycles) => voice.fill("{} cycles", &[&cycles.to_string()]),
        None => voice.say("Cycles not known"),
    };
    [amount, cycles, string(&pack.maker), serial]
}

/// The same in lines beside its picture.
fn facts(
    voice: Voice,
    pack: &Pack,
    middle: f32,
    size: &Size,
    colours: &Palette,
    wide: Wide,
) -> (Vec<Mark>, Vec<Cut>) {
    let [amount, cycles, maker, serial] = about(voice, pack);
    let (soft, ink) = (colours.ink_soft, colours.ink);
    // The words, how they look, how high their line is, and the space over it.
    let mut lines = vec![
        (amount, Letters::new(22., 620.), 30., 0., ink),
        (cycles, Letters::new(17., 500.), 26., 6., ink),
        (maker, Letters::new(14., 400.), 20., 16., soft),
        (serial, Letters::new(14., 400.), 20., 6., soft),
    ];
    if voice.model.has_several() {
        lines[0].3 = 6.;
        let key = string(&pack.key);
        lines.insert(0, (key, Letters::new(16., 500.), 24., 0., soft));
    }
    lines.retain(|it| !it.0.is_empty());
    let (at, room) = size.words;
    let lines = lines.into_iter().map(|(text, letters, line, over, ink)| {
        let (parts, cut) = in_two(&text, room, &|text| wide(text, letters));
        (parts, cut.then_some(text), letters, line, over, ink)
    });
    let lines: Vec<_> = lines.collect();
    let high = lines.iter().map(|it| it.0.len() as f32 * it.3 + it.4);
    let high: f32 = high.sum();
    let mut y = middle - high / 2.;
    let (mut marks, mut cuts) = (Vec::new(), Vec::new());
    for (parts, cut, letters, line, over, ink) in lines {
        y += over;
        let long = parts.len() as f32 * line;
        cuts.extend(cut.map(|whole| ([at, y, room, long], whole)));
        for part in parts {
            // The line the letters stand on is a third of their size under the middle.
            let foot = y + line / 2. + letters.size * 0.36;
            marks.push(words((at, foot), From::Start, part, letters, ink));
            y += line;
        }
    }
    (marks, cuts)
}
