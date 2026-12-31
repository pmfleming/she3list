//! The picture of the weather: a landscape of the hours to come. The hill is the
//! temperature, the clouds are the clouds, and rain falls where and for as long as it
//! rains. Under it stand seven days.
//!
//! Everything here is a function of a [`Land`] and of how wide a text is, so it is
//! tested without a window.

use gpui::Rgba;
use kit::chart::{
    Curve, From, Letters, Mark, Paint, Pen, Scale, Spot, Wide, at_least, extent, low_high, trace,
    under,
};
use kit::tokens::Palette;
use kit::{Art, Sign};
use time_weather_core::date::{HOUR, Minute, ceil, day_of, local, moment, time_of};
use time_weather_core::seam::{Day, Told};
use time_weather_core::shift::Hit;
use time_weather_core::sky::{
    Span, Weather, days, end, has_hours, hour_begins, is_snow, is_wet, line, spans, weather,
};
use time_weather_core::sun::is_sure;

use crate::ground::{self, BARS, BRIGHT, CLOUD, DARK, DROP, FLAKE, GROUND, HEIGHT, HELD, LEADER};
use crate::ground::{MIST, NOW, SKY, WIDTH, art_at, thin, words};
use crate::said::{hour, midnight, warmth};

/// The foot of the clouds.
const CLOUDS: f32 = 226.;
/// The ground is between these two heights.
const HILL: (f32, f32) = (306., 388.);
/// Its foot.
const FOOT: f32 = 428.;
/// The top of the days.
const DAYS: f32 = 474.;
/// Their bars are this high together.
const BARS_HIGH: f32 = 56.;
/// Now is here, and an hour is one step to the right.
const FIRST: f32 = 22.;
const STEP: f32 = (WIDTH - 36.) / 23.;
/// One of the seven days.
const DAY_WIDE: f32 = (WIDTH - 20.) / 7.;
const NUMBER: Letters = Letters::new(16., 600.);
const SMALL: Letters = Letters::new(14., 500.);
const SMALL_STRONG: Letters = Letters::new(14., 640.);
/// The colour of the ground changes at these temperatures.
const WARM: f64 = 16.;
const FROST: f64 = 0.;

/// What the picture shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Land {
    /// The city and its forecast.
    pub told: Told,
    /// Now.
    pub now: Minute,
    /// The moment that is shown, if it is another one.
    pub at: Option<Minute>,
    /// The day that is shown.
    pub day: Option<i64>,
    /// It is only pointed at.
    pub pointed: bool,
    /// The large number.
    pub large: String,
    /// Which moment or day it is of, if not now.
    pub when: String,
    /// The sky in a word.
    pub sky: String,
    /// The sign for it.
    pub art: Art,
    /// When the forecast was read, if that is long ago.
    pub read: String,
    /// Up to three facts, each in its own place.
    pub facts: [Option<(Sign, String)>; 3],
    /// The names of the seven days, and that of each day at a midnight.
    pub names: Vec<String>,
}

/// The temperatures of a city: one curve for each stretch that is known, in minutes and
/// degrees.
pub fn curves(told: &Told, now: Minute) -> Vec<Curve> {
    let point = |mark: &time_weather_core::sky::Mark| (mark.at as f64, f64::from(mark.warm) / 10.);
    let lines = line(told, now);
    let lines = lines.iter().map(|it| it.iter().map(point).collect());
    lines.filter_map(Curve::new).collect()
}

/// The temperature at a moment in tenths of a degree, as the picture draws it.
pub fn warm_at(told: &Told, now: Minute, at: Minute) -> Option<i32> {
    let at = at.max(now) as f64;
    let curves = curves(told, now);
    let curve = curves.iter().find(|it| at >= it.from() && at < it.to());
    curve.map(|it| (it.at(at) * 10.).round() as i32)
}

/// Where a moment stands.
fn along(now: Minute) -> Scale {
    let hour = HOUR as f64;
    let now = now as f64;
    Scale::new((now, now + hour), (FIRST, FIRST + STEP))
}

/// What of the picture is at a place: an hour, a day, or nothing.
pub fn hit(told: &Told, now: Minute, (x, y): Spot) -> Option<Hit> {
    let inside = (0.0..=WIDTH).contains(&x) && (LEADER..=HEIGHT).contains(&y);
    if !inside {
        return None;
    }
    if is_among_days(y) {
        let days = days(told, now);
        let at = ((x - 10.) / DAY_WIDE).floor().clamp(0., 6.);
        return days.get(at as usize).map(|day| Hit::Day(day.day));
    }
    if !has_hours(told, now) || y > FOOT + 26. {
        return None;
    }
    let clock = told.clock?;
    let at = along(now).value(x).floor() as Minute;
    let begins = hour_begins(clock, at);
    Some(Hit::Moment(if x < FIRST { now } else { begins }))
}

/// Is a place at this height one of the days, and not of the hours?
pub fn is_among_days(y: f32) -> bool {
    y >= DAYS - 10.
}

/// Where the hand is, if it may go on over the edges: always at the height at which it
/// took hold.
pub fn along_only(x: f32, days: bool) -> Spot {
    let y = if days { DAYS + 20. } else { CLOUDS };
    (x.clamp(1., WIDTH - 1.), y)
}

/// The colour of a temperature.
fn colour(of: [Rgba; 3], warm: f64) -> Rgba {
    let [frost, mild, hot] = of;
    if warm <= FROST {
        frost
    } else if warm >= WARM {
        hot
    } else {
        mild
    }
}

/// The colours from the top down. One changes only where its temperature is passed.
fn layers(of: [Rgba; 3], up: &Scale, (low, high): (f64, f64)) -> Paint {
    let mut all = Vec::new();
    for (from, warm) in [(WARM, WARM), (FROST, (WARM + FROST) / 2.)] {
        if high >= from && low < from {
            all.push((up.at(from), colour(of, warm)));
        }
    }
    all.push((HEIGHT, colour(of, low)));
    Paint::Bands(all)
}

/// An hour of the sky, or the rest of the one that has begun.
#[derive(Debug, Clone, Copy)]
struct Piece {
    from: f32,
    to: f32,
    code: Option<u32>,
    light: bool,
    chance: Option<u32>,
    falls: u32,
    wet: bool,
}

impl Piece {
    fn new(span: &Span, along: &Scale, now: Minute) -> Self {
        let edge = |at: Minute| along.at(at as f64);
        let to = edge(span.to);
        let air = span.air;
        Self {
            from: if span.from <= now {
                0.
            } else {
                edge(span.from)
            },
            // The last hour goes on to the edge.
            to: if to > WIDTH - 20. { WIDTH } else { to },
            code: air.and_then(|it| it.code),
            light: air.is_some_and(|it| it.light),
            chance: air.and_then(|it| it.chance),
            falls: air.and_then(|it| it.falls).unwrap_or(0),
            wet: air.is_some_and(|it| is_wet(&it)),
        }
    }

    /// How much of the sky is covered.
    fn cover(&self) -> f32 {
        match weather(self.code) {
            Weather::Unknown | Weather::Clear | Weather::Fog => 0.,
            Weather::MostlyClear => 0.35,
            Weather::PartlyCloudy => 0.65,
            _ => 1.,
        }
    }
}

/// Neighbours of which the same is true: from where to where, what, and which.
fn runs<T: PartialEq>(all: &[Piece], what: impl Fn(&Piece) -> T) -> Vec<(f32, f32, T, &[Piece])> {
    let same = |a: &Piece, b: &Piece| what(a) == what(b);
    all.chunk_by(same)
        .filter_map(|run| {
            let (first, last) = (run.first()?, run.last()?);
            Some((first.from, last.to, what(first), run))
        })
        .collect()
}

/// A cloud as the signs have it, `size` times as large, standing on its line.
fn cloud(x: f32, size: f32) -> Vec<Mark> {
    let left = x - 16.2 * size;
    let top = CLOUDS - 22.5 * size;
    let puff =
        |cx: f32, cy: f32, r: f32| Mark::Disc((left + cx * size, top + cy * size), r * size, CLOUD);
    let middle = [left + 9.5 * size, top + 11.5 * size, 13. * size, 11. * size];
    vec![
        puff(9.5, 17., 5.5),
        puff(16.1, 13.5, 7.5),
        puff(22.3, 16.8, 5.7),
        Mark::Box(middle, 0., Paint::Flat(CLOUD)),
    ]
}

/// A bank of clouds: the same puffs side by side, lower where less of the sky is
/// covered.
fn bank(from: f32, to: f32, run: &[Piece]) -> Vec<Mark> {
    const HIGH: f32 = 26.;
    const PUFFS: [f32; 4] = [22., 17., 24., 19.];
    let wide = to - from;
    let covered = |x: f32| {
        let here = run.iter().find(|it| x < it.to).or(run.last());
        here.map_or(1., Piece::cover)
    };
    let count = (wide / 37.).round().max(3.) as usize;
    let step = (wide - HIGH) / (count - 1) as f32;
    let body = [from, CLOUDS - HIGH, wide, HIGH];
    let mut all = vec![Mark::Box(body, HIGH / 2., Paint::Flat(CLOUD))];
    for at in 0..count {
        let x = from + HIGH / 2. + step * at as f32;
        let much = 0.35 + 0.65 * covered(x);
        let (up, radius) = if at == 0 || at == count - 1 {
            (14., 14. * much.max(0.93))
        } else {
            (22., PUFFS[at % 4] * much)
        };
        all.push(Mark::Disc((x, CLOUDS - up * much.max(0.8)), radius, CLOUD));
    }
    all
}

/// Everything that is measured for one picture.
struct Plan<'a> {
    land: &'a Land,
    along: Scale,
    up: Scale,
    curves: Vec<Curve>,
    /// The lowest and the highest temperature.
    reach: (f64, f64),
    pieces: Vec<Piece>,
    /// Where the last known hour ends.
    end: f32,
    held: bool,
}

impl<'a> Plan<'a> {
    fn new(land: &'a Land) -> Self {
        let (told, now) = (&land.told, land.now);
        let along = along(now);
        let curves = curves(told, now);
        let warm = curves
            .iter()
            .flat_map(|it| it.points().iter().map(|it| it.1));
        let reach = extent(warm).unwrap_or((0., 0.));
        let up = Scale::new(at_least(reach, 9.), (HILL.1, HILL.0));
        let day = now + time_weather_core::date::DAY;
        let pieces = spans(told, now);
        let pieces = pieces.iter().filter(|it| it.from < day);
        let pieces: Vec<_> = pieces.map(|it| Piece::new(it, &along, now)).collect();
        Self {
            land,
            up,
            curves,
            reach,
            pieces,
            end: end(told).map_or(0., |end| along.at(end as f64)),
            along,
            held: land.at.is_some() || land.day.is_some(),
        }
    }

    fn x(&self, at: Minute) -> f32 {
        self.along.at(at as f64)
    }

    /// The temperature at a place, as it is drawn.
    fn warm(&self, x: f32) -> Option<f64> {
        let at = self.along.value(x).max(self.land.now as f64);
        let curve = self
            .curves
            .iter()
            .find(|it| at >= it.from() && at <= it.to());
        curve.map(|it| it.at(at))
    }

    /// How high the ground is there.
    fn ground(&self, x: f32) -> f32 {
        self.warm(x).map_or(FOOT, |warm| self.up.at(warm))
    }

    /// From where to where a curve is drawn: over the edges at both ends of the hours.
    fn stretch(&self, curve: &Curve) -> (f32, f32) {
        let (from, to) = (self.along.at(curve.from()), self.along.at(curve.to()));
        let last = to >= self.end - 1. && self.end > WIDTH - 30.;
        let from = if from <= FIRST { 0. } else { from };
        (from, if last { WIDTH } else { to.min(WIDTH) })
    }

    fn hill(&self, all: &mut Vec<Mark>, colours: &Palette) {
        let mut known = 0.;
        let mut gaps = Vec::new();
        for curve in &self.curves {
            let (from, to) = self.stretch(curve);
            if to <= from {
                continue;
            }
            let line = trace(curve, &self.along, &self.up, (from, to));
            all.push(Mark::Fill(
                under(&line, FOOT),
                layers(GROUND, &self.up, self.reach),
            ));
            if from - known > 3. {
                gaps.push((known, from));
            }
            known = to + 1.;
        }
        if known < WIDTH - 30. {
            gaps.push((known, WIDTH));
        }
        for (from, to) in gaps {
            all.push(dots((from + 5., FOOT - 1.), (to - 5., FOOT - 1.), colours));
        }
    }

    /// The line from the large number to its hour, behind the clouds, and the band of
    /// an hour that is held.
    fn leader(&self, all: &mut Vec<Mark>) {
        let land = self.land;
        let Some(clock) = land.told.clock else {
            return;
        };
        if land.day.is_some() {
            return;
        }
        let at = land.at.unwrap_or(land.now);
        if land.at.is_some() {
            let begins = hour_begins(clock, at);
            let from = self.x(begins.max(land.now));
            let to = self.x(begins + HOUR).min(WIDTH);
            let area = [from, LEADER + 14., to - from, FOOT - LEADER - 14.];
            all.push(Mark::Box(area, 0., Paint::Flat(thin(HELD, 0.16))));
        }
        let ink = if self.held { HELD } else { NOW };
        let pen = if land.pointed {
            Pen::dots(2.5, 7., ink)
        } else {
            Pen::new(2.5, ink)
        };
        let x = self.x(at);
        all.push(ground::leader(x, self.ground(x), pen));
    }

    fn sky(&self, all: &mut Vec<Mark>, colours: &Palette) {
        let clear = |it: &Piece| match weather(it.code) {
            Weather::Clear | Weather::MostlyClear | Weather::PartlyCloudy => Some(it.light),
            _ => None,
        };
        for (from, to, light, _) in runs(&self.pieces, clear) {
            let wide = to - from;
            if let (Some(light), true) = (light, wide >= 38.) {
                let art = if light {
                    Art::SkyClearDay
                } else {
                    Art::SkyClearNight
                };
                let middle = ((from + to) / 2., CLOUDS - 22.);
                all.push(art_at(art, middle, wide.min(50.)));
            }
        }
        for (from, to, unknown, _) in runs(&self.pieces, |it| it.code.is_none()) {
            if unknown {
                let y = CLOUDS - 10.;
                all.push(dots((from + 7., y), (to - 7., y), colours));
            }
        }
        let mut clouds = Vec::new();
        let kind = |it: &Piece| match it.cover() {
            1.0.. => 2,
            0.01.. => 1,
            _ => 0,
        };
        for (from, to, kind, run) in runs(&self.pieces, kind) {
            match kind {
                // Fair weather: single small clouds, a little beside the sun.
                1 => {
                    let wide = to - from;
                    let count = (wide / 64.).round().max(1.);
                    for at in 0..count as usize {
                        let aside = if wide > 40. { 15. } else { 0. };
                        let x = from + wide * (at as f32 + 0.5) / count - aside;
                        let here = run.iter().find(|it| x < it.to).or(run.first());
                        let cover = here.map_or(0., Piece::cover);
                        clouds.extend(cloud(x, 0.85 + 0.35 * cover));
                    }
                }
                2 => {
                    let from = if from > 0. { from + 1. } else { -24. };
                    let to = if to >= WIDTH - 1. {
                        WIDTH + 24.
                    } else {
                        to - 1.
                    };
                    if to - from < 66. {
                        clouds.extend(cloud((from + to) / 2., ((to - from) / 25.).max(1.05)));
                    } else {
                        clouds.extend(bank(from, to, run));
                    }
                }
                _ => {}
            }
        }
        all.push(Mark::Within(0., CLOUDS, clouds));
    }

    /// What falls: as long as it is much, as pale as it is unsure.
    fn falls(&self, all: &mut Vec<Mark>) {
        for piece in self.pieces.iter().filter(|it| it.wet) {
            let much = 0.12 + 0.42 * (piece.falls as f32 / 100.).sqrt();
            let count = (much.clamp(0., 1.) * 6.).round().max(1.) as usize;
            let chance = piece.chance.unwrap_or(50) as f32 / 100.;
            let unsure = chance < 0.3;
            let ink = if unsure {
                0.3 + 0.4 * chance
            } else {
                0.28 + 0.72 * chance.min(1.)
            };
            let wide = piece.to - piece.from;
            let mut drops = Vec::new();
            for (share, lower) in [(0.3, 0.), (0.8, 10.)] {
                let x = piece.from + wide * share;
                let floor = self.ground(x) - 9.;
                for at in 0..count {
                    let y = CLOUDS + 9. + at as f32 * 20. + lower;
                    if y + 11. > floor {
                        break;
                    }
                    if is_snow(piece.code) {
                        let aside = if at % 2 == 1 { 3. } else { -2. };
                        let radius = if unsure { 2. } else { 3. };
                        let flake = thin(FLAKE, ink);
                        all.push(Mark::Disc((x + aside, y + 5.), radius, flake));
                    } else {
                        drops.push(((x + 2., y), (x - 1.6, y + 10.)));
                    }
                }
            }
            if !drops.is_empty() {
                let width = if unsure { 2. } else { 3.4 };
                all.push(Mark::Strokes(drops, Pen::new(width, thin(DROP, ink))));
            }
        }
        let fog = |it: &Piece| weather(it.code) == Weather::Fog;
        for (from, to, _, _) in runs(&self.pieces, fog).into_iter().filter(|it| it.2) {
            for (up, aside, dash) in [(12., 0., 46.), (24., 9., 30.), (36., 3., 46.)] {
                let shorter = if up > 30. { 12. } else { 0. };
                let line = self.along_the_ground(from + 4. + aside, to - 4. - shorter, up);
                all.push(Mark::Line(line, Pen::dashes(4., (dash, 12.), MIST)));
            }
        }
        let storm = |it: &Piece| it.code.is_some_and(|code| code > 94);
        for (from, to, _, _) in runs(&self.pieces, storm).into_iter().filter(|it| it.2) {
            all.push(Mark::Sign(
                Sign::Bolt,
                ((from + to) / 2. - 12., CLOUDS + 2.),
                26.,
                ground::WARM_INK,
            ));
        }
    }

    fn along_the_ground(&self, from: f32, to: f32, up: f32) -> Vec<Spot> {
        let count = ((to - from) / 4.).floor().max(0.) as usize;
        let xs = (0..=count).map(|at| from + at as f32 * 4.);
        xs.filter_map(|x| Some((x, self.up.at(self.warm(x)?) - up)))
            .collect()
    }

    /// Now, the highest and the lowest. What the large number says is not said again.
    fn numbers(&self, all: &mut Vec<Mark>) {
        let now = self.warm(FIRST);
        let (low, high) = self.reach;
        let said = |warm: f64| warmth((warm * 10.).round() as i32);
        let mut put: Vec<Spot> = Vec::new();
        let mut write = |x: f32, warm: f64| {
            let (x, y) = (x.clamp(18., WIDTH - 20.), self.up.at(warm) + 30.);
            if put
                .iter()
                .any(|it| (it.0 - x).abs() < 34. && (it.1 - y).abs() < 20.)
            {
                return;
            }
            put.push((x, y));
            let on_frost = high <= FROST || low <= FROST && self.up.at(FROST) < y - 8.;
            let ink = if on_frost { DARK } else { BRIGHT };
            all.push(words((x, y), From::Middle, &said(warm), NUMBER, ink));
        };
        if let (Some(now), true) = (now, self.held) {
            write(FIRST, now);
        }
        if said(high) == said(low) {
            return;
        }
        for warm in [high, low] {
            let mut points = self.curves.iter().flat_map(|it| it.points());
            let Some((at, _)) = points.find(|it| it.1 == warm) else {
                continue;
            };
            let x = self.along.at(*at);
            let again = now.is_some_and(|now| {
                said(warm) == said(now) || (x < 64. && (warm - now).abs() < 1.5)
            });
            if !again {
                write(x, warm);
            }
        }
    }

    /// The mark at the moment that is shown, the one at now, and the hours.
    fn marker(&self, all: &mut Vec<Mark>, colours: &Palette) {
        let land = self.land;
        let x = self.x(land.at.unwrap_or(land.now));
        if self.held
            && (land.day.is_some() || x - FIRST > 18.)
            && let Some(warm) = self.warm(FIRST)
        {
            let at = (FIRST, self.up.at(warm));
            all.push(Mark::Disc(at, 6., NOW));
            all.push(Mark::Circle(at, 6., Pen::new(2., SKY)));
        }
        if land.day.is_none() {
            let ink = if self.held { HELD } else { NOW };
            let at = (x, self.ground(x));
            let (fill, pen) = match self.warm(x) {
                Some(warm) => (colour(GROUND, warm), Pen::new(3.5, ink)),
                None => (SKY, Pen::dashes(3.5, (4., 4.), ink)),
            };
            all.push(Mark::Disc(at, 10., fill));
            all.push(Mark::Circle(at, 10., pen));
        }
        let Some(clock) = land.told.clock else {
            return;
        };
        let mut shown = ceil(local(land.now, clock.offset) + 20, 6 * HOUR);
        loop {
            let at = moment(shown, clock.offset);
            let x = self.x(at);
            if x > WIDTH - 26. {
                break;
            }
            if x >= 30. && is_sure(clock, at) {
                let place = (x, FOOT + 20.);
                let day = day_of(shown);
                if shown == midnight(day) {
                    let first = day_of(local(land.now, clock.offset));
                    let name = usize::try_from(day - first).ok();
                    let name = name.and_then(|at| land.names.get(at));
                    let name = name.map_or("", |it| it.as_str());
                    all.push(words(place, From::Middle, name, SMALL_STRONG, colours.ink));
                } else {
                    let time = hour(time_of(shown));
                    all.push(words(place, From::Middle, &time, SMALL, colours.ink_soft));
                }
            }
            shown += 6 * HOUR;
        }
    }

    /// The seven days, all on one measure. Only the warmest and the coldest carry a
    /// number.
    fn week(&self, all: &mut Vec<Mark>, colours: &Palette) {
        let land = self.land;
        let days = days(&land.told, land.now);
        let degrees = |tenths: i32| f64::from(tenths) / 10.;
        let values = days.iter().flat_map(|it| [it.high, it.low]).flatten();
        let reach = extent(values.map(degrees)).unwrap_or((0., 0.));
        let bars = (DAYS + 42. + BARS_HIGH, DAYS + 42.);
        let up = Scale::new(at_least(reach, 10.), bars);
        let y = |tenths: i32| up.at(degrees(tenths));
        let shown = land.told.clock.zip(land.at);
        let shown = shown.map(|(clock, at)| day_of(local(at, clock.offset)));
        for (at, day) in days.iter().enumerate() {
            let x = 10. + DAY_WIDE * (at as f32 + 0.5);
            let held = land.day == Some(day.day);
            if held {
                let left = x - DAY_WIDE / 2. + 3.;
                let area = [left, DAYS - 7., DAY_WIDE - 6., HEIGHT - DAYS];
                all.push(Mark::Box(area, 24., Paint::Flat(thin(HELD, 0.12))));
                let pen = if land.pointed {
                    Pen::dots(2., 7., HELD)
                } else {
                    Pen::new(2., HELD)
                };
                all.push(Mark::Frame(area, 24., pen));
            }
            let never_light =
                land.told.sun.iter().any(|it| {
                    it.day == day.day && it.light == time_weather_core::seam::Light::Never
                });
            let art = picture(weather(day.code), !never_light);
            all.push(art_at(art, (x, DAYS + 13.), 30.));
            self.bar(day, x, (&up, &y), all, colours);
            let name = land.names.get(at).map_or("", |it| it.as_str());
            let marked = held || shown == Some(day.day);
            let (letters, ink) = match (marked, at) {
                (true, _) => (SMALL_STRONG, HELD),
                (_, 0) => (SMALL_STRONG, colours.ink),
                _ => (SMALL, colours.ink_soft),
            };
            all.push(words((x, HEIGHT - 22.), From::Middle, name, letters, ink));
        }
        let highest = days.iter().filter_map(|it| it.high).max();
        let lowest = days.iter().filter_map(|it| it.low).min();
        let place = |what: &dyn Fn(&Day) -> bool| {
            let at = days.iter().position(what)?;
            Some(10. + DAY_WIDE * (at as f32 + 0.5) + 11.)
        };
        if let Some(high) = highest
            && let Some(x) = place(&|it| it.high == Some(high))
        {
            let at = (x, y(high) + 4.);
            all.push(words(at, From::Start, &warmth(high), NUMBER, BRIGHT));
        }
        if let Some(low) = lowest
            && highest.is_none_or(|high| warmth(high) != warmth(low))
            && let Some(x) = place(&|it| it.low == Some(low))
        {
            // Under the other one, if the coldest day is the warmest too.
            let both = |it: &Day| it.low == Some(low) && it.high == highest;
            let under = match highest {
                Some(high) if days.iter().any(both) => y(high) + 18.,
                _ => 0.,
            };
            let at = y(low).max(under).min(bars.0 - 2.) + 5.;
            all.push(words((x, at), From::Start, &warmth(low), NUMBER, BRIGHT));
        }
    }

    /// The bar of a day.
    fn bar(
        &self,
        day: &Day,
        x: f32,
        (up, y): (&Scale, &dyn Fn(i32) -> f32),
        all: &mut Vec<Mark>,
        colours: &Palette,
    ) {
        match (day.high, day.low) {
            (Some(high), Some(low)) => {
                let top = y(high);
                let bottom = y(low).max(top + 10.);
                let reach = (f64::from(low) / 10., f64::from(high) / 10.);
                all.push(low_high(x, 10., (bottom, top), layers(BARS, up, reach)));
            }
            (Some(one), None) | (None, Some(one)) => {
                let ink = colour(BARS, f64::from(one) / 10.);
                all.push(Mark::Disc((x, y(one)), 5., ink));
            }
            (None, None) => {
                all.push(dots((x, DAYS + 52.), (x, DAYS + 88.), colours));
            }
        }
    }

    /// The large number, its word and sign, and the facts beside it.
    fn head(&self, all: &mut Vec<Mark>, colours: &Palette, wide: Wide) {
        const WORD: Letters = Letters::new(18., 500.);
        const WHEN: Letters = Letters::new(18., 640.);
        let land = self.land;
        let ink = if self.held { HELD } else { colours.ink };
        let mut x = FIRST;
        let mut write = |text: &str, letters, ink| {
            all.push(words((x, 142.), From::Start, text, letters, ink));
            x += wide(text, letters);
        };
        if !land.when.is_empty() {
            write(&land.when, WHEN, ink);
            write(" · ", WORD, colours.ink);
        }
        write(&land.sky, WORD, colours.ink);
        if !land.read.is_empty() {
            let x = x + 16.;
            all.push(Mark::Sign(Sign::History, (x, 127.), 18., colours.ink_soft));
            let at = (x + 24., 142.);
            all.push(words(at, From::Start, &land.read, WORD, colours.ink_soft));
        }
        if !land.large.is_empty() {
            let at = (15., 110.);
            all.push(words(
                at,
                From::Start,
                &land.large,
                Letters::large(116.),
                ink,
            ));
        }
        all.push(Mark::Art(land.art, (262., 24.), 108.));
        for (at, fact) in land.facts.iter().enumerate() {
            if let Some((sign, text)) = fact {
                let y = 54. + 36. * at as f32;
                all.push(Mark::Sign(*sign, (394., y - 17.), 22., colours.ink_soft));
                let letters = Letters::new(17., 560.);
                all.push(words((424., y), From::Start, text, letters, colours.ink));
            }
        }
    }
}

/// A dotted line: nothing is known there.
fn dots(from: Spot, to: Spot, colours: &Palette) -> Mark {
    Mark::Line(vec![from, to], Pen::dots(2., 7., colours.ink_faint))
}

/// The sign for a sky.
pub fn picture(weather: Weather, light: bool) -> Art {
    match (weather, light) {
        (Weather::Unknown, _) => Art::SkyUnknown,
        (Weather::Clear, true) => Art::SkyClearDay,
        (Weather::Clear, false) => Art::SkyClearNight,
        (Weather::MostlyClear, true) => Art::SkyMostlyDay,
        (Weather::MostlyClear, false) => Art::SkyMostlyNight,
        (Weather::PartlyCloudy, true) => Art::SkyPartlyDay,
        (Weather::PartlyCloudy, false) => Art::SkyPartlyNight,
        (Weather::Overcast, true) => Art::SkyOvercastDay,
        (Weather::Overcast, false) => Art::SkyOvercastNight,
        (Weather::Fog, true) => Art::SkyFogDay,
        (Weather::Fog, false) => Art::SkyFogNight,
        (Weather::Drizzle, true) => Art::SkyDrizzleDay,
        (Weather::Drizzle, false) => Art::SkyDrizzleNight,
        (Weather::Rain | Weather::Showers, true) => Art::SkyRainDay,
        (Weather::Rain | Weather::Showers, false) => Art::SkyRainNight,
        (Weather::Snow | Weather::SnowShowers, true) => Art::SkySnowDay,
        (Weather::Snow | Weather::SnowShowers, false) => Art::SkySnowNight,
        (Weather::Storm, true) => Art::SkyStormDay,
        (Weather::Storm, false) => Art::SkyStormNight,
    }
}

/// Everything in the picture.
pub fn marks(land: &Land, colours: &Palette, wide: Wide) -> Vec<Mark> {
    let plan = Plan::new(land);
    let mut all = Vec::new();
    if has_hours(&land.told, land.now) {
        plan.hill(&mut all, colours);
        plan.leader(&mut all);
        plan.sky(&mut all, colours);
        plan.falls(&mut all);
        plan.numbers(&mut all);
        plan.marker(&mut all, colours);
    } else {
        let at = (WIDTH / 2., CLOUDS + 68.);
        all.push(art_at(Art::SkyNone, at, 120.));
        let y = FOOT - 1.;
        all.push(dots((20., y), (WIDTH - 20., y), colours));
    }
    plan.week(&mut all, colours);
    plan.head(&mut all, colours, wide);
    all
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use time_weather_core::seam::{Air, Sky};
    use time_weather_core::show::degrees;

    use kit::chart::Area;

    use super::*;
    use crate::pretend::{MORNING, Pretend};
    use crate::said::warmth;

    /// Letters that are all alike, about as wide as real ones.
    fn wide(text: &str, letters: Letters) -> f32 {
        text.chars().count() as f32 * letters.size * 0.55
    }

    /// Where the words and numbers of a picture stand.
    fn written(marks: &[Mark], wide: Wide) -> Vec<(Area, String)> {
        let place = |mark: &Mark| {
            let Mark::Words {
                at: (x, y),
                from,
                text,
                letters,
                ..
            } = mark
            else {
                return None;
            };
            let long = wide(text, *letters);
            let left = match from {
                From::Start => *x,
                From::Middle => x - long / 2.,
                From::End => x - long,
            };
            let area = Area {
                left,
                top: y - letters.size * 0.72,
                right: left + long,
                bottom: *y,
            };
            Some((area, text.to_string()))
        };
        marks.iter().filter_map(place).collect()
    }

    fn land(told: Told) -> Land {
        Land {
            told,
            now: MORNING,
            at: None,
            day: None,
            pointed: false,
            large: "12°".into(),
            when: String::new(),
            sky: "Rain".into(),
            art: Art::SkyRainDay,
            read: String::new(),
            facts: [const { None }; 3],
            names: ["Today", "Wed", "Thu", "Fri", "Sat", "Sun", "Mon"]
                .map(String::from)
                .to_vec(),
        }
    }

    fn maybe<T: std::fmt::Debug + Clone + 'static>(
        value: impl Strategy<Value = T> + 'static,
    ) -> impl Strategy<Value = Option<T>> {
        proptest::option::weighted(0.8, value)
    }

    fn air() -> impl Strategy<Value = Air> {
        let codes = prop::sample::select(vec![0u32, 1, 2, 3, 45, 51, 61, 63, 65, 71, 75, 85, 95]);
        let falls = prop_oneof![1 => Just(0u32), 1 => 1..900u32];
        let light = any::<bool>();
        (maybe(-300..450i32), maybe(codes), light, maybe(falls)).prop_map(
            |(warm, code, light, falls)| Air {
                warm,
                feels: None,
                code,
                light,
                chance: None,
                falls,
                wind: None,
            },
        )
    }

    /// A city of which not everything is known.
    fn told() -> impl Strategy<Value = Told> {
        let days = proptest::collection::vec((maybe(-300..450i32), 0..150i32, maybe(0..1u8)), 7);
        (
            proptest::collection::vec(air(), 24),
            days,
            0..25usize,
            0..8usize,
        )
            .prop_map(|(airs, highs, hours, days)| {
                let mut daemon = Pretend::morning();
                let mut told = daemon.of("lisbon").clone();
                let Sky::Read(forecast) = &mut told.sky else {
                    unreachable!("the made-up city has a forecast")
                };
                for (hour, air) in forecast.hours.iter_mut().zip(airs) {
                    hour.air = air;
                }
                for (day, (high, less, low)) in forecast.days.iter_mut().zip(highs) {
                    day.high = high;
                    day.low = high.and_then(|it| low.map(|_| it - less));
                }
                forecast.hours.truncate(hours);
                forecast.days.truncate(days);
                told
            })
    }

    fn is_number(text: &str) -> bool {
        text.ends_with('°')
    }

    proptest! {
        /// `chart.names.apart`: no two numbers of this picture touch.
        #[test]
        fn no_number_touches_another(told in told()) {
            let marks = marks(&land(told), &kit::tokens::DARK, &wide);
            let all = written(&marks, &wide);
            for (at, (area, text)) in all.iter().enumerate() {
                for (other, second) in &all[at + 1..] {
                    prop_assert!(!area.touches(other, 0.), "{text} {area:?}, {second} {other:?}");
                }
            }
        }

        /// `time.sky.known`: a temperature that nobody has told is not drawn.
        #[test]
        fn no_number_is_made_up(told in told()) {
            let Sky::Read(forecast) = &told.sky else { unreachable!() };
            let hours = forecast.hours.iter().map(|it| it.air.warm);
            let days = forecast.days.iter().flat_map(|it| [it.high, it.low]);
            let now = forecast.now.map(|it| it.warm);
            let known: Vec<_> = hours.chain(days).chain(now).flatten().map(warmth).collect();
            let marks = marks(&land(told.clone()), &kit::tokens::DARK, &wide);
            for (area, text) in written(&marks, &wide).iter().filter(|it| is_number(&it.1)) {
                // The large one is given to the picture.
                let large = area.bottom - area.top > 40.;
                prop_assert!(large || known.contains(text), "{text} is not among {known:?}");
            }
        }

        /// The number for a moment is the place of the mark on the drawn line.
        #[test]
        fn the_line_passes_through_every_hour(told in told()) {
            let Sky::Read(forecast) = &told.sky else { unreachable!() };
            let hours = forecast.hours.iter().filter(|it| it.at > MORNING);
            for hour in hours {
                let drawn = warm_at(&told, MORNING, hour.at);
                if let (Some(warm), Some(drawn)) = (hour.air.warm, drawn) {
                    prop_assert!((degrees(warm) - degrees(drawn)).abs() <= 1);
                    prop_assert!((warm - drawn).abs() <= 1, "{warm} is drawn as {drawn}");
                }
                prop_assert!(hour.air.warm.is_some() || drawn.is_none(), "a gap is closed");
            }
        }
    }

    #[test]
    fn the_hand_finds_the_hour_and_the_day_it_is_on() {
        let mut daemon = Pretend::morning();
        let told = daemon.of("lisbon").clone();
        let find = |x, y| hit(&told, MORNING, (x, y));
        assert_eq!(find(FIRST - 9., CLOUDS), Some(Hit::Moment(MORNING)));
        let eight = MORNING - MORNING % HOUR + HOUR;
        let along = along(MORNING);
        let middle = along.at((eight + 30) as f64);
        assert_eq!(find(middle, CLOUDS), Some(Hit::Moment(eight)));
        assert_eq!(
            find(middle, LEADER - 1.),
            None,
            "the large number is no hour"
        );
        let today = MORNING.div_euclid(1440);
        assert_eq!(find(20., DAYS + 30.), Some(Hit::Day(today)));
        assert_eq!(find(WIDTH - 20., DAYS + 30.), Some(Hit::Day(today + 6)));
        assert_eq!(find(-1., DAYS + 30.), None);
    }
}
