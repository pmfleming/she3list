//! The battery with its levels, and beside it a line for each of them.

use battery_core::charge::Zone;
use battery_core::draft::Draft;
use battery_core::levels::Line;
use battery_core::model::Model;
use battery_core::seam::{Does, Mode};
use kit::Sign;
use kit::chart::{Area, From, Letters, Mark, Paint, Pen, Wide};
use kit::tokens::battery::CRITICAL;
use kit::tokens::{Hue, Palette};
use kit::vessel::{self, Level, Stamp, Vessel, Zone as Part};

use crate::board::{Spot, WIDE, between, holds, tile, words};
use crate::ids::{self, LIMITS, LOW, RESERVE_AT};
use crate::said::Voice;
use kit_core::core::ids::FieldId;

/// Left of the number boxes, and how large they are.
const BOX: (f32, f32, f32) = (334., 72., 36.);

/// The heights of the lines beside the battery.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rows {
    pub pack: f32,
    pub stop: f32,
    pub resume: f32,
    pub full: f32,
    pub low: f32,
    pub low_does: f32,
    pub critical: f32,
    pub critical_does: f32,
    pub reserve: f32,
    pub warn: f32,
}

/// With one pack, or with several, on a page that is `high`.
pub fn rows(several: bool, high: f32) -> Rows {
    let (low, all) = (LOW_ROWS, usual_rows(several));
    let at = |of: fn(&Rows) -> f32| between(high, of(&low), of(&all));
    Rows {
        pack: at(|it| it.pack),
        stop: at(|it| it.stop),
        resume: at(|it| it.resume),
        full: at(|it| it.full),
        low: at(|it| it.low),
        low_does: at(|it| it.low_does),
        critical: at(|it| it.critical),
        critical_does: at(|it| it.critical_does),
        reserve: at(|it| it.reserve),
        warn: at(|it| it.warn),
    }
}

/// Where they are on the lowest page: only what lies between them is less there, for a hand
/// needs as much room as ever.
const LOW_ROWS: Rows = Rows {
    pack: 22.,
    stop: 62.,
    resume: 102.,
    full: 142.,
    low: 190.,
    low_does: 230.,
    critical: 276.,
    critical_does: 316.,
    reserve: 364.,
    warn: 412.,
};

fn usual_rows(several: bool) -> Rows {
    let one = Rows {
        pack: 0.,
        stop: 42.,
        resume: 88.,
        full: 134.,
        low: 326.,
        low_does: 372.,
        critical: 424.,
        critical_does: 470.,
        reserve: 524.,
        warn: 572.,
    };
    if !several {
        return one;
    }
    Rows {
        pack: 38.,
        stop: 84.,
        resume: 128.,
        full: 172.,
        ..one
    }
}

impl Rows {
    pub fn of(&self, line: Line) -> f32 {
        match line {
            Line::Stop => self.stop,
            Line::Resume => self.resume,
            Line::Low => self.low,
            Line::Critical => self.critical,
            Line::Hibernate => self.reserve,
        }
    }
}

/// The lines that a field moves.
pub fn lines_of(id: FieldId) -> &'static [Line] {
    match id {
        LIMITS => &[Line::Stop, Line::Resume],
        LOW => &[Line::Low],
        ids::CRITICAL => &[Line::Critical],
        RESERVE_AT => &[Line::Hibernate],
        _ => &[],
    }
}

/// All lines on the battery with their charges, from the top. One whose charge is not known
/// has no place there.
fn lines(model: &Model) -> Vec<(Line, u32)> {
    let all = [
        Line::Stop,
        Line::Resume,
        Line::Low,
        Line::Critical,
        Line::Hibernate,
    ];
    let all = all.into_iter();
    all.filter(|line| model.level_at(*line).is_some())
        .map(|line| (line, model.line_at(line).unwrap_or(0)))
        .collect()
}

/// Where the number of a line stands.
pub fn number_box(line: Line, rows: &Rows) -> Spot {
    let (x, wide, high) = BOX;
    [x, rows.of(line) - high / 2., wide, high]
}

/// Where the hand can take the lines of a field: on the battery, and at the numbers.
pub fn places(model: &Model, id: FieldId, high: f32) -> Vec<(Line, Area)> {
    let rows = rows(model.has_several(), high);
    let lines = lines(model);
    let charges: Vec<_> = lines.iter().map(|(_, at)| *at as f32).collect();
    let mut all = Vec::new();
    for ((line, _), areas) in lines
        .iter()
        .zip(vessel::grips(&charges, vessel::unit_in(high)))
    {
        if lines_of(id).contains(line) {
            all.extend(areas.into_iter().map(|area| (*line, area)));
            all.push((*line, area(number_box(*line, &rows))));
        }
    }
    all
}

/// Where the numbers of a field stand.
pub fn seat(model: &Model, id: FieldId, high: f32) -> Area {
    let rows = rows(model.has_several(), high);
    let boxes = lines_of(id)
        .iter()
        .map(|line| area(number_box(*line, &rows)));
    let both = |a: Area, b: Area| Area {
        bottom: b.bottom,
        ..a
    };
    boxes.reduce(both).unwrap_or(area([0., 0., WIDE, high]))
}

fn area([x, y, w, h]: Spot) -> Area {
    Area {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

/// What the hand has taken.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Taken {
    /// A number, to type.
    Number(Line),
    /// A line of the battery, so far below its middle.
    Line(Line, f32),
}

/// What is under the hand when it takes hold of a field.
pub fn taken(model: &Model, id: FieldId, at: (f32, f32), high: f32) -> Option<Taken> {
    let places = places(model, id, high);
    let area = |it: &Area| [it.left, it.top, it.right - it.left, it.bottom - it.top];
    let (line, _) = places.iter().find(|(_, it)| holds(area(it), at))?;
    if at.0 >= BOX.0 {
        return Some(Taken::Number(*line));
    }
    let charge = model.line_at(*line)?;
    Some(Taken::Line(
        *line,
        at.1 - vessel::height(charge as f32, vessel::unit_in(high)),
    ))
}

/// The sign of a mode.
pub fn mode_sign(mode: Mode) -> Sign {
    match mode {
        Mode::Saver => Sign::Leaf,
        Mode::Balanced => Sign::Scales,
        Mode::Performance => Sign::Fast,
    }
}

/// The battery as the record has it, with the number in the hand.
fn vessel(model: &Model, rows: &Rows, high: f32) -> Option<Vessel> {
    let battery = model.battery.as_ref()?;
    let levels = model.levels()?;
    let at = |line| model.line_at(line).unwrap_or(0) as f32;
    let held = model.line_held();
    let count = model.limits_count();
    let reserve = model.reserve();
    let hibernates = reserve.is_some_and(|it| it.on) && !model.cannot_hibernate();
    let asked = count && model.holds().is_some();
    let level = |line, ink, on, asked| Level {
        at: at(line),
        row: rows.of(line),
        ink,
        on,
        asked,
        held: held == Some(line),
    };
    let limits = match model.limits() {
        Some(_) => vec![
            level(Line::Stop, Hue::Teal.rgba(), count, asked),
            level(Line::Resume, Hue::Sage.rgba(), count, asked),
        ],
        None => Vec::new(),
    };
    let (low, critical, hibernate) = (at(Line::Low), at(Line::Critical), at(Line::Hibernate));
    let (sand, steel) = (Hue::Sand.rgba(), Hue::Steel.rgba());
    let mut zones = Vec::new();
    let mut part = |is, from, to, ink, share, dark| {
        if is && to > from {
            zones.push(Part {
                from,
                to,
                ink,
                share,
                dark,
            });
        }
    };
    part(levels.low.on, critical, low, sand, 0.5, 0.42);
    part(levels.critical.on, 0., critical, CRITICAL, 0.6, 0.5);
    part(hibernates, 0., hibernate, steel, 0.4, 0.75);
    let holds = model.holds().filter(|_| count);
    let holds = holds.map(|(resume, stop)| (resume as f32, stop as f32));
    let (from, to) = holds.unwrap_or((at(Line::Resume), at(Line::Stop)));
    let share = if battery.percent as f32 >= to {
        0.35
    } else {
        0.28
    };
    part(count, from, to, Hue::Teal.rgba(), share, 0.);
    let mode = |level: battery_core::seam::Level| match level.does {
        Does::Use(mode) if level.on => Some(mode_sign(mode)),
        _ => None,
    };
    let below = |edge: f32| if hibernates { hibernate.min(edge) } else { 0. };
    let mut stamps = Vec::new();
    let mut stamp = |sign, from: f32, to: f32, aside| {
        if to > from {
            stamps.push(Stamp {
                sign,
                from,
                to,
                aside,
            });
        }
    };
    if let Some(sign) = mode(levels.low) {
        stamp(
            sign,
            critical.max(if hibernates { hibernate } else { 0. }),
            low,
            0.,
        );
    }
    // Where both begin at one place their signs stand side by side.
    let both = hibernates && hibernate >= critical;
    if let Some(sign) = mode(levels.critical) {
        let from = if both { 0. } else { below(critical) };
        stamp(sign, from, critical, if both { -24. } else { 0. });
        let aside = if both && critical >= 4. { 24. } else { 0. };
        if hibernates {
            stamp(Sign::Flake, 0., hibernate, aside);
        }
    } else if hibernates {
        stamp(Sign::Flake, 0., hibernate, 0.);
    }
    let mut alarms = vec![
        level(Line::Low, sand, levels.low.on, false),
        level(Line::Critical, CRITICAL, levels.critical.on, false),
    ];
    if reserve.is_some() {
        alarms.push(level(Line::Hibernate, steel, hibernates, false));
    }
    Some(Vessel {
        unit: vessel::unit_in(high),
        charge: battery.percent,
        limits,
        alarms,
        zones,
        stamps,
        shut: count.then_some(to),
        holds: match holds {
            Some((resume, stop)) => vec![stop, resume],
            None => Vec::new(),
        },
    })
}

const NAME: Letters = Letters::new(14., 400.);

/// The tile, the battery, and the names of its lines.
pub fn ground(voice: Voice, colours: &Palette, wide: Wide) -> Vec<Mark> {
    let model = voice.model;
    let rows = rows(model.has_several(), voice.high);
    let mut marks = vec![tile([0., 0., WIDE, voice.high], colours)];
    if let Some(vessel) = vessel(model, &rows, voice.high) {
        marks.extend(vessel.marks(colours, wide));
    }
    let count = model.limits_count();
    let quiet = |hue: Hue| if count { hue.rgba() } else { colours.ink_faint };
    let names = [
        (Line::Stop, Sign::Stops, "Stop", quiet(Hue::Teal)),
        (Line::Resume, Sign::Bolt, "Resume", quiet(Hue::Sage)),
        (Line::Low, Sign::Low, "Low", Hue::Sand.rgba()),
        (Line::Critical, Sign::Critical, "Critical", CRITICAL),
        (Line::Hibernate, Sign::Flake, "Hibernate", Hue::Steel.rgba()),
    ];
    for (line, sign, name, ink) in names {
        let y = rows.of(line);
        marks.push(Mark::Sign(sign, (214., y - 12.), 24., ink));
        let name = voice.say(name);
        marks.push(words((250., y + 5.), From::Start, name, NAME, colours.ink));
    }
    if model.has_several() {
        let at = (216., rows.pack - 11.);
        marks.push(Mark::Sign(Sign::Cell, at, 22., colours.ink_soft));
    }
    marks
}

/// How a number box looks beside its number.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Boxed {
    /// The field cannot be used.
    pub off: bool,
    /// It is being edited.
    pub open: bool,
    /// It is being saved.
    pub saving: bool,
}

/// The numbers of a field.
pub fn numbers(voice: Voice, id: FieldId, how: Boxed, colours: &Palette) -> Vec<Mark> {
    let model = voice.model;
    let rows = rows(model.has_several(), voice.high);
    let wrong = model.rule().is_some() && how.open;
    let drafts = |line: Line| match (&model.draft, line) {
        (Some(Draft::Limits(it)), Line::Stop) => Some(it.stop),
        (Some(Draft::Limits(it)), Line::Resume) => Some(it.resume),
        (Some(Draft::Level(it)), line) if it.line == line => Some(it.at),
        _ => None,
    };
    let mut marks = Vec::new();
    for line in lines_of(id) {
        let area = number_box(*line, &rows);
        let [x, y, w, h] = area;
        let held = how.open && model.line_held() == Some(*line);
        let number = drafts(*line).unwrap_or_else(|| model.level_at(*line));
        let text = match number {
            Some(at) => format!("{at}%"),
            None if held => "%".into(),
            None => "—".into(),
        };
        if how.off {
            let pen = Pen::new(1.5, colours.control);
            marks.push(Mark::Frame(area, h / 2., pen));
        } else {
            marks.push(Mark::Box(area, h / 2., Paint::Flat(colours.control)));
        }
        if held {
            let ring = if wrong {
                colours.error
            } else {
                colours.accent_over
            };
            let around = [x - 2., y - 2., w + 4., h + 4.];
            marks.push(Mark::Frame(around, h / 2. + 2., Pen::new(2., ring)));
        }
        let ink = match (wrong && held, how.off || how.saving) {
            (true, _) => colours.error_soft,
            (_, true) => colours.ink_soft,
            _ => colours.ink,
        };
        let at = (x + w / 2., y + h / 2. + 5.5);
        marks.push(words(at, From::Middle, text, Letters::new(15., 620.), ink));
    }
    marks
}

/// How it stands with a charge, for the small batteries.
pub fn fill(model: &Model, percent: u32) -> kit::Fill {
    let Some(levels) = model.levels() else {
        return kit::Fill::Good;
    };
    let zone = if levels.critical.on && percent <= levels.critical.at {
        Zone::Critical
    } else if levels.low.on && percent <= levels.low.at {
        Zone::Low
    } else {
        Zone::Normal
    };
    match zone {
        Zone::Normal => kit::Fill::Good,
        Zone::Low => kit::Fill::Low,
        Zone::Critical => kit::Fill::Critical,
    }
}
