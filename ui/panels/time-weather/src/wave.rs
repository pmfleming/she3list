//! The picture of the time. The cities stand still, as far apart as their clocks: one
//! hour is the same step everywhere. One wave of the day rolls under them, highest at
//! noon and lowest at midnight. Moving the time moves the wave, and never a city or a
//! name.
//!
//! Everything here is a function of a [`Wave`] and of how wide a text is, so it is
//! tested without a window.

use std::rc::Rc;

use gpui::Rgba;
use kit::chart::{Area, From, Letters, Mark, Paint, Pen, Spot, Wide, under};
use kit::tokens::{Hue, Palette};
use kit::{Art, Sign};

use crate::ground::{self, BRIGHT, DAYLIGHT, HEIGHT, HELD, HILL, Hit, LEADER, NOW, SKY, WIDTH};
use crate::ground::{art_at, words};

/// The highest place of the wave.
const CREST: f32 = 324.;
/// The lowest.
const TROUGH: f32 = HEIGHT - 142.;
/// The foot of the hill.
const FOOT: f32 = HEIGHT - 86.;
/// The line that counts the hours.
const RULER: f32 = HEIGHT - 57.;
/// Names stand between these two heights.
const NAMES: (f32, f32) = (165., CREST - 17.);
/// One hour, at the most.
const HOUR: f32 = 26.;
const NAME: Letters = Letters::new(15., 500.);
const TIME: Letters = Letters::new(22., 620.);
const DAY: Letters = Letters::new(12., 600.);
const SUN: Letters = Letters::new(16., 600.);
/// The room of a time, and of the "+1" that can stand behind it.
const CLOCK: f32 = 76.;
/// Between a name and the time beside it.
const GAP: f32 = 8.;
/// How close names may come to each other where the room is least, as a share of how far
/// apart they stay where there is enough.
const FINEST: f32 = 0.3;
/// Minutes in a day.
const ROUND: i64 = 1440;

/// A city, as far as this picture knows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stop {
    /// Its number.
    pub id: u32,
    /// Its name.
    pub name: String,
    /// Its region, if another city has the same name.
    pub region: String,
    /// The owner is there.
    pub here: bool,
    /// It is home.
    pub home: bool,
    /// It is not saved.
    pub found: bool,
}

/// All cities whose clocks show the same.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lane {
    /// How many minutes their clocks are ahead of UTC.
    pub offset: i32,
    /// The cities. The first one speaks for all.
    pub stops: Vec<Stop>,
    /// The time there.
    pub time: String,
    /// "+1", if it is another day there.
    pub day: String,
}

/// The sun on one day of the chosen city, in minutes of that day.
#[derive(Debug, Clone, PartialEq)]
pub struct Sun {
    /// The day, counted from 1970.
    pub day: i64,
    /// Sunrise and sunset.
    pub light: (i64, i64),
    /// The same in words.
    pub said: (String, String),
}

/// What the picture shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Wave {
    /// The lanes, from the west to the east.
    pub lanes: Vec<Lane>,
    /// The lowest and the highest offset of all cities, those without a sure clock
    /// among them: nobody moves when one of them drops out.
    pub reach: (i32, i32),
    /// The lane of the chosen city, which is the first one in it.
    pub chosen: Option<usize>,
    /// The lane of the owner.
    pub here: Option<usize>,
    /// Nobody knows whether the owner is there.
    pub doubt: bool,
    /// The moment that is shown, in minutes since 1970.
    pub at: i64,
    /// Now, if that is another one.
    pub now: Option<i64>,
    /// The sun of the chosen city on the days around that moment, in order.
    pub suns: Vec<Sun>,
    /// It does not set there (`true`), or does not rise. With the words for it.
    pub stays: Option<(bool, String)>,
    /// The large time.
    pub clock: String,
    /// The date.
    pub date: String,
    /// Up to two short lines beside the large time, the lower one last, and whether they
    /// warn.
    pub beside: (Vec<String>, bool),
    /// The sentence about cities that are left out because their clocks change.
    pub lost: String,
    /// How far the clock of the chosen city is from the owner's: the text to stand under
    /// it, and a shorter one.
    pub far: Vec<String>,
}

impl Wave {
    /// Only what the places of the names depend on.
    pub fn without_time(&self) -> Self {
        let lanes = self.lanes.iter().map(|lane| Lane {
            offset: lane.offset,
            stops: lane.stops.clone(),
            ..Lane::default()
        });
        Self {
            lanes: lanes.collect(),
            reach: self.reach,
            chosen: self.chosen,
            here: self.here,
            ..Self::default()
        }
    }
}

/// Where the hours are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plan {
    /// Pixels in an hour.
    pub hour: f32,
    /// Where UTC is.
    pub zero: f32,
}

impl Plan {
    /// Where the cities of a lane stand.
    pub fn x(&self, offset: i32) -> f32 {
        self.zero + offset as f32 / 60. * self.hour
    }

    /// The local time that stands at `x` when it is `at`.
    fn local(&self, at: i64, x: f32) -> f64 {
        at as f64 + f64::from((x - self.zero) / self.hour) * 60.
    }

    /// Where a local time stands when it is `at`.
    fn place(&self, at: i64, local: i64) -> f32 {
        self.zero + (local - at) as f32 / 60. * self.hour
    }

    /// How many minutes the time moves if the wave is pulled so far.
    pub fn minutes(&self, dx: f32) -> i64 {
        (-dx / self.hour * 60.).round() as i64
    }
}

/// Where the hours are, if the clocks of the cities reach from here to there.
pub fn plan(reach: (i32, i32)) -> Plan {
    let (low, high) = (reach.0 as f32 / 60., reach.1 as f32 / 60.);
    let hour = HOUR.min((WIDTH - 168.) / (high - low).max(1.));
    // Names hang to the right: a little more room there.
    let middle = WIDTH / 2. - 24. - hour * (low + high) / 2.;
    Plan {
        hour,
        zero: middle.max(86. - hour * low),
    }
}

/// How high the wave is at a time of the day.
fn height(local: f64) -> f32 {
    let turn = (local.rem_euclid(ROUND as f64) - 720.) / ROUND as f64 * std::f64::consts::TAU;
    (CREST + TROUGH) / 2. - (TROUGH - CREST) / 2. * turn.cos() as f32
}

/// The wave between two places.
fn line(plan: &Plan, at: i64, (from, to): (f32, f32)) -> Vec<Spot> {
    const EVERY: f32 = 4.;
    let spot = |x: f32| (x, height(plan.local(at, x)));
    let mut spots = vec![spot(from)];
    let mut x = (from / EVERY).floor() * EVERY + EVERY;
    while x < to {
        spots.push(spot(x));
        x += EVERY;
    }
    spots.push(spot(to));
    spots
}

// ---- Names ----

/// A line of a name.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Whose name it is; nobody's for "2 more".
    city: Option<u32>,
    /// The sign before it.
    sign: Option<Sign>,
    text: String,
    width: f32,
}

/// The names of a lane, one under the other, and the room they need.
#[derive(Debug, Clone, PartialEq)]
struct Form {
    rows: Rc<[Row]>,
    width: f32,
    height: f32,
    /// It says "2 more" although all names could stand there.
    short: bool,
    /// The time stands beside the names and not under them.
    flat: bool,
}

/// The names of a lane in their place.
#[derive(Debug, Clone, PartialEq)]
pub struct Name {
    /// The offset of the lane.
    offset: i32,
    /// Where its pole is.
    pole: f32,
    /// The names, and the time under them.
    area: Area,
    rows: Rc<[Row]>,
    /// It ends at its right edge.
    right: bool,
    /// It stands on the pole and not beside it.
    on: bool,
    /// The time stands beside the names and not under them.
    flat: bool,
    /// How much worse it is than the best place.
    cost: f32,
}

impl Name {
    /// Where the pole begins.
    fn top(&self) -> f32 {
        if self.on {
            self.area.bottom
        } else {
            self.area.top
        }
    }

    /// Do two of them touch, or does one stand on the pole of the other?
    fn clashes(&self, other: &Self, room: f32) -> bool {
        let (a, b) = (&self.area, &other.area);
        let near = a.left < b.right + 8. * room
            && a.right > b.left - 8. * room
            && a.top < b.bottom + 6. * room
            && a.bottom > b.top - 6. * room;
        let cut = |it: &Self, by: &Self| {
            by.pole > it.area.left - 4. && by.pole < it.area.right + 4. && it.area.bottom > by.top()
        };
        near || cut(self, other) || cut(other, self)
    }
}

/// The text, cut with "…" if it is wider.
fn cut(text: &str, room: f32, wide: Wide) -> String {
    if wide(text, NAME) <= room {
        return text.to_owned();
    }
    let mut letters: Vec<char> = text.chars().collect();
    loop {
        letters.pop();
        let short: String = letters.iter().collect();
        let short = format!("{}…", short.trim_end());
        if letters.is_empty() || wide(&short, NAME) <= room {
            return short;
        }
    }
}

/// The names in a lane. `broken`: one with two words has two lines. `few`: only one of
/// them, and how many more there are.
fn rows(lane: &Lane, chosen: bool, broken: bool, few: bool, more: &str, wide: Wide) -> Vec<Row> {
    let others = &lane.stops[usize::from(chosen).min(lane.stops.len())..];
    let count = match others.len() {
        _ if few => 1,
        0..4 => others.len(),
        _ => 2,
    };
    let mut shown: Vec<&Stop> = others.iter().take(count).collect();
    if count == others.len() {
        shown.sort_by_key(|stop| stop.name.to_lowercase());
    }
    let mut rows = Vec::new();
    let mut add = |city, sign: Option<Sign>, text: &str| {
        let text = cut(text, 118., wide);
        let width = wide(&text, NAME) + if sign.is_some() { 18. } else { 0. };
        rows.push(Row {
            city,
            sign,
            text,
            width,
        });
    };
    for stop in shown {
        let sign = match stop {
            Stop { here: true, .. } => Some(Sign::Target),
            Stop { home: true, .. } => Some(Sign::Home),
            _ => None,
        };
        let two = stop
            .name
            .split_once(' ')
            .filter(|_| broken && stop.region.is_empty());
        match two {
            Some((first, second)) => {
                add(Some(stop.id), sign, first);
                add(Some(stop.id), None, second);
            }
            None => add(Some(stop.id), sign, &stop.name),
        }
        if !stop.region.is_empty() {
            add(Some(stop.id), None, &stop.region);
        }
    }
    if others.len() > count {
        let left = (others.len() - count).to_string();
        add(None, None, &more.replacen("{}", &left, 1));
    }
    rows
}

/// The ways to write the names of a lane, the best one first. `flat`: with the time
/// beside the names and not under them, which is wider and not as high. Four lanes an hour
/// apart on one side of the chosen city have to stand there one above the other, and only
/// so is the sky high enough for them.
fn forms(lane: &Lane, chosen: bool, flat: bool, more: &str, wide: Wide) -> Vec<Form> {
    let others = lane.stops.len() - usize::from(chosen).min(lane.stops.len());
    let whole = rows(lane, chosen, false, false, more, wide);
    let ends_short = |rows: &[Row]| rows.last().is_some_and(|row| row.city.is_none());
    let was_short = ends_short(&whole);
    let mut ways = vec![whole];
    if ways[0].iter().any(|row| row.text.contains(' ')) {
        ways.push(rows(lane, chosen, true, false, more, wide));
    }
    if others > 2 {
        ways.push(rows(lane, chosen, false, true, more, wide));
    }
    let form = |rows: Vec<Row>| {
        let names = rows.iter().map(|row| row.width).fold(0., f32::max);
        // The time stands under them, but for the chosen lane: there it is the large one.
        let (width, foot) = match (chosen, flat) {
            (true, _) => (names, 2.),
            (_, true) => (names + GAP + CLOCK, 6.),
            _ => (names.max(CLOCK), 26.),
        };
        Form {
            width,
            height: rows.len() as f32 * 18. + foot,
            short: ends_short(&rows) && !was_short,
            flat: flat && !chosen,
            rows: rows.into(),
        }
    };
    ways.into_iter()
        .filter(|it| !it.is_empty())
        .map(form)
        .collect()
}

/// Every place where the names of a lane can hang: beside its pole or on top of it, at
/// any height in the sky; under the line that leads to the chosen city, or behind that
/// and clear of the large time.
fn candidates(x: f32, forms: &[Form], chosen: bool, pole: f32, step: f32) -> Vec<Name> {
    const ON: [f32; 5] = [0., 0.25, 0.5, 0.75, 1.001];
    const ON_FINE: [f32; 9] = [0., 0.12, 0.25, 0.37, 0.5, 0.62, 0.75, 0.87, 1.001];
    let on: &[f32] = match chosen {
        true => &[],
        false if step < 8. => &ON_FINE,
        false => &ON,
    };
    let mut all = Vec::new();
    for (at, form) in forms.iter().enumerate() {
        let mut bottom = NAMES.1;
        while bottom - form.height >= 64. {
            let top = bottom - form.height;
            let beside = [(x + 8., false), (x - 8. - form.width, true)];
            let beside = beside.map(|(left, right)| (left, right, false));
            let above = on.iter().map(|share| {
                let aside = match *share {
                    share if share > 1. => 6.,
                    share if share > 0. => 0.,
                    _ => -6.,
                };
                (x - form.width * share + aside, false, true)
            });
            // Where the room is narrow: as far as the edge, or as the pole of the chosen one.
            let edges = [
                12.,
                WIDTH - 10. - form.width,
                pole + 5.5,
                pole - 5.5 - form.width,
            ];
            let edges = edges.into_iter().filter(|left| {
                step < 8. && !chosen && (left - 6.0..=left + form.width + 6.).contains(&x)
            });
            let edges = edges.map(|left| (left, false, true));
            for (left, right, on) in beside.into_iter().chain(above).chain(edges) {
                let end = left + form.width;
                let under_the_time =
                    top < NAMES.0 && (left < pole + 5. || (top < 152. && left < 412.));
                let on_the_pole = !chosen && pole > left - 5. && pole < end + 5.;
                if left < 12. || end > WIDTH - 10. || under_the_time || on_the_pole {
                    continue;
                }
                let side = match (on, right) {
                    (true, _) => 1.6,
                    (_, true) => 0.6,
                    _ => 0.,
                };
                let way = if form.short { 20. } else { at as f32 * 1.2 };
                all.push(Name {
                    offset: 0,
                    pole: x,
                    area: Area {
                        left,
                        top,
                        right: end,
                        bottom,
                    },
                    rows: form.rows.clone(),
                    right,
                    on,
                    flat: form.flat,
                    cost: (NAMES.1 - bottom) * 0.05 + side + way,
                });
            }
            bottom -= step;
        }
    }
    all.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    all
}

/// Finds the cheapest places for all, by trying the lane with the fewest first.
struct Search {
    best: Option<(f32, Vec<Name>)>,
    /// How far apart they stay.
    room: f32,
    /// How many places were compared, and how many may be: with a list full of cities
    /// all ways to place them are far too many, and a good one is found early.
    work: usize,
    most: usize,
    /// Somebody may stay without a name, but not these.
    kept: Option<Vec<i32>>,
}

impl Search {
    fn too_dear(&self, cost: f32) -> bool {
        self.best.as_ref().is_some_and(|(best, _)| cost >= *best)
    }

    fn go(&mut self, left: Vec<Vec<Name>>, done: &mut Vec<Name>, cost: f32) {
        let Some(next) = (0..left.len()).min_by_key(|at| left[*at].len()) else {
            if !self.too_dear(cost) {
                self.best = Some((cost, done.clone()));
            }
            return;
        };
        let least: f32 = left.iter().map(|it| it[0].cost).sum();
        if self.work > self.most || self.too_dear(cost + least) {
            return;
        }
        for place in &left[next] {
            if self.work > self.most || self.too_dear(cost + place.cost) {
                break;
            }
            let mut gone = 0.;
            let mut rest = Vec::new();
            for (at, others) in left.iter().enumerate().filter(|(at, _)| *at != next) {
                self.work += others.len();
                let free: Vec<_> = (others.iter())
                    .filter(|it| !place.clashes(it, self.room))
                    .cloned()
                    .collect();
                if !free.is_empty() {
                    rest.push(free);
                    continue;
                }
                match &self.kept {
                    Some(kept) if !kept.contains(&left[at][0].offset) => gone += 120.,
                    _ => {
                        gone = f32::INFINITY;
                        break;
                    }
                }
            }
            if gone.is_finite() {
                done.push(place.clone());
                self.go(rest, done, cost + place.cost + gone);
                done.pop();
            }
        }
    }
}

/// The places of all names. They do not depend on the time. `more` is the sentence for
/// "2 more".
pub fn names(wave: &Wave, more: &str, wide: Wide) -> Vec<Name> {
    let plan = plan(wave.reach);
    let pole = wave.chosen.map_or(-99., |at| plan.x(wave.lanes[at].offset));
    // Every place for every lane that has one, and the best way to place them all.
    let look = |(step, room, flat, most): (f32, f32, bool, usize)| {
        let mut every = true;
        let mut all = Vec::new();
        for (at, lane) in wave.lanes.iter().enumerate() {
            let chosen = Some(at) == wave.chosen;
            let forms = forms(lane, chosen, flat, more, wide);
            let mut places = candidates(plan.x(lane.offset), &forms, chosen, pole, step);
            for name in &mut places {
                name.offset = lane.offset;
            }
            every &= forms.is_empty() || !places.is_empty();
            if !places.is_empty() {
                all.push(places);
            }
        }
        let mut search = Search {
            best: None,
            room,
            work: 0,
            most,
            kept: None,
        };
        search.go(all.clone(), &mut Vec::new(), 0.);
        (all, search, every)
    };
    let whole = |how| {
        let (_, search, every) = look(how);
        search.best.filter(|_| every).map(|(_, best)| best)
    };
    // A finer look, a little closer together, only if somebody has found no place.
    for how in [(14., 1., false, 400_000), (8., 0.5, false, 400_000)] {
        if let Some(best) = whole(how) {
            return best;
        }
    }
    let (all, mut search, every) = look((4., FINEST, false, 800_000));
    if every && let Some((_, best)) = search.best {
        return best;
    }
    // With the times under the names they do not all fit. Beside them they may.
    for how in [(7., 1., true, 200_000), (4., FINEST, true, 400_000)] {
        if let Some(best) = whole(how) {
            return best;
        }
    }
    if let Some((_, best)) = search.best {
        return best;
    }
    // Somebody who is neither home nor where the owner is goes without a name.
    let known = |lane: &&Lane| lane.stops.iter().any(|it| it.here || it.home);
    let kept: Vec<_> = wave
        .lanes
        .iter()
        .filter(known)
        .map(|it| it.offset)
        .collect();
    (search.work, search.kept) = (0, Some(kept.clone()));
    search.go(all.clone(), &mut Vec::new(), 0.);
    if let Some((_, best)) = search.best {
        return best;
    }
    let is_kept = |places: &Vec<Name>| kept.contains(&places[0].offset);
    let (mut first, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(is_kept);
    (search.work, search.kept) = (0, None);
    search.go(first.clone(), &mut Vec::new(), 0.);
    if let Some((_, best)) = search.best {
        return one_by_one(best, rest, FINEST);
    }
    // Not even these fit together: then above all where the owner is.
    let here = wave.here.map(|at| wave.lanes[at].offset);
    first.sort_by_key(|places| Some(places[0].offset) != here);
    first.extend(rest);
    one_by_one(Vec::new(), first, FINEST)
}

/// For a crowd in which no good way was found: beside those that are done, each takes
/// the best place that is left, and who finds none goes without a name.
fn one_by_one(mut done: Vec<Name>, rest: Vec<Vec<Name>>, room: f32) -> Vec<Name> {
    for places in rest {
        let is_free = |place: &Name| !done.iter().any(|it| it.clashes(place, room));
        if let Some(place) = places.into_iter().find(is_free) {
            done.push(place);
        }
    }
    done
}

// ---- The picture ----

/// The stretches of the picture in which it is day in the chosen city.
fn days(wave: &Wave, plan: &Plan) -> Vec<(f32, f32)> {
    let within = |from: f32, to: f32| (from.max(0.), to.min(WIDTH));
    match &wave.stays {
        Some((true, _)) => return vec![(0., WIDTH)],
        Some((false, _)) => return Vec::new(),
        None => {}
    }
    // On the days that this picture reaches into and nobody knows, the sun does what it
    // does on the nearest one.
    let (Some(first), Some(last)) = (wave.suns.first(), wave.suns.last()) else {
        return Vec::new();
    };
    let day = |x: f32| (plan.local(wave.at, x) / ROUND as f64).floor() as i64;
    (day(0.)..=day(WIDTH))
        .map(|day| {
            let near = day.clamp(first.day, last.day);
            let sun = wave.suns.iter().find(|it| it.day == near).unwrap_or(first);
            let at = |minute: i64| plan.place(wave.at, day * ROUND + minute);
            within(at(sun.light.0), at(sun.light.1))
        })
        .filter(|(from, to)| to > from)
        .collect()
}

/// Everything in the picture, and what in it answers to the hand; what lies on top is
/// the last of it.
pub fn marks(wave: &Wave, names: &[Name], colours: &Palette, wide: Wide) -> (Vec<Mark>, Vec<Hit>) {
    let plan = plan(wave.reach);
    let mut all = Vec::new();
    let mut hits = Vec::new();
    let held = wave.now.is_some();
    let x_of = |lane: &Lane| plan.x(lane.offset);
    let y_of = |lane: &Lane| height(plan.local(wave.at, x_of(lane)));
    let chosen = wave.chosen.map(|at| &wave.lanes[at]);
    let here = wave.here.map(|at| &wave.lanes[at]);

    let whole = under(&line(&plan, wave.at, (0., WIDTH)), FOOT);
    all.push(Mark::Fill(whole, Paint::Flat(HILL)));
    let light = days(wave, &plan);
    for stretch in &light {
        let day = under(&line(&plan, wave.at, *stretch), FOOT);
        all.push(Mark::Fill(day, Paint::Flat(DAYLIGHT)));
    }
    if let Some(now) = wave.now {
        let pen = Pen::dots(1.5, 7., colours.ink_soft);
        all.push(Mark::Line(line(&plan, now, (0., WIDTH)), pen));
    }
    sun_and_moon(wave, &plan, chosen, &light, &mut all, wide);
    ruler(wave, &plan, (chosen, here), colours, &mut all, wide);

    let hue = |lane: &Lane| match lane.stops.first() {
        Some(Stop { here: true, .. }) => Hue::Teal,
        // Sand is the colour of a moment that is not now.
        Some(Stop { home: true, .. }) if !held => Hue::Sand,
        _ => Hue::Steel,
    };
    let is_chosen = |lane: &Lane| chosen.is_some_and(|it| it.offset == lane.offset);
    let name_of = |lane: &Lane| names.iter().find(|name| name.offset == lane.offset);
    let ring = if held { HELD } else { NOW };
    for lane in &wave.lanes {
        let (x, y) = (x_of(lane), y_of(lane));
        if is_chosen(lane) {
            all.push(ground::leader(x, y, Pen::new(2.5, ring)));
        } else if let Some(name) = name_of(lane) {
            let from = if name.on {
                name.area.bottom + 4.
            } else {
                name.area.top + 2.
            };
            let pen = Pen::new(2., hue(lane).rgba());
            all.push(Mark::Line(vec![(x, from), (x, y)], pen));
        }
    }
    for lane in &wave.lanes {
        if let Some(name) = name_of(lane) {
            let ink = if held { HELD } else { colours.ink };
            lane_name(
                lane,
                name,
                is_chosen(lane),
                ink,
                colours,
                wide,
                (&mut all, &mut hits),
            );
        }
    }
    let mut last: Vec<&Lane> = wave.lanes.iter().filter(|it| !is_chosen(it)).collect();
    last.extend(chosen);
    for lane in last {
        let Some(first) = lane.stops.first() else {
            continue;
        };
        let middle = (x_of(lane), y_of(lane));
        let near = (plan.hour * 0.6).clamp(8., 15.);
        hits.push(Hit {
            area: Area {
                left: middle.0 - near,
                top: middle.1 - near,
                right: middle.0 + near,
                bottom: middle.1 + near,
            },
            city: first.id,
        });
        let fill = if first.found { SKY } else { hue(lane).rgba() };
        let (radius, pen) = match (is_chosen(lane), first.found) {
            (true, _) => (10., Pen::new(3.5, ring)),
            (false, true) => (7., Pen::dashes(2., (4., 3.), Hue::Steel.rgba())),
            (false, false) => (7., Pen::new(2., SKY)),
        };
        all.push(Mark::Disc(middle, radius, fill));
        all.push(Mark::Circle(middle, radius, pen));
    }

    let ink = if held { HELD } else { colours.ink };
    all.extend(ground::head(&wave.clock, &wave.date, ink, colours.ink));
    let (beside, warns) = &wave.beside;
    let ink = match (warns, held) {
        (true, _) => colours.warn,
        (_, true) => HELD,
        _ => colours.ink,
    };
    for (up, text) in beside.iter().rev().enumerate() {
        let at = (286., 110. - 23. * up as f32);
        all.push(words(at, From::Start, text, Letters::new(18., 500.), ink));
    }
    (all, hits)
}

/// The names of a lane, and the time under them or beside them.
fn lane_name(
    lane: &Lane,
    name: &Name,
    chosen: bool,
    ink: Rgba,
    colours: &Palette,
    wide: Wide,
    (all, hits): (&mut Vec<Mark>, &mut Vec<Hit>),
) {
    let Area {
        left,
        top,
        right,
        bottom,
    } = name.area;
    // Where the names end, where the time begins, and how low the first name stands.
    let (end, begin, first) = match name.flat {
        true => (right - CLOCK - GAP, right - CLOCK, 21.),
        false => (right, left, 14.),
    };
    let mut hit = |(left, right): (f32, f32), (top, bottom): (f32, f32), city: Option<u32>| {
        // "2 more" stands for the last of them.
        if let Some(city) = city.or(lane.stops.last().map(|it| it.id)) {
            let area = Area {
                left: left - 4.,
                top,
                right: right + 4.,
                bottom,
            };
            hits.push(Hit { area, city });
        }
    };
    let (x, from) = match name.right {
        true => (end, From::End),
        false => (left, From::Start),
    };
    for (at, row) in name.rows.iter().enumerate() {
        let y = top + first + at as f32 * 18.;
        hit((left, end), (y - 15., y + 3.), row.city);
        let mut start = x;
        if let Some(sign) = row.sign {
            let at = if name.right { x - row.width } else { x };
            all.push(Mark::Sign(sign, (at, y - 13.), 15., colours.ink_strong));
            start += if name.right { 0. } else { 18. };
        }
        all.push(words((start, y), from, &row.text, NAME, colours.ink_strong));
    }
    if chosen {
        return;
    }
    let foremost = lane.stops.first().map(|it| it.id);
    hit((begin, right), (bottom - 22., bottom + 2.), foremost);
    let y = bottom - 3.;
    let more = if lane.day.is_empty() {
        0.
    } else {
        3. + wide(&lane.day, DAY)
    };
    let end = match name.right && !name.flat {
        true => right - more,
        false => begin + wide(&lane.time, TIME),
    };
    all.push(words((end, y), From::End, &lane.time, TIME, ink));
    if !lane.day.is_empty() {
        let at = (end + 3., y - 7.);
        all.push(words(at, From::Start, &lane.day, DAY, colours.accent_over));
    }
}

/// Noon, midnight, sunrise and sunset of the chosen city, in the hill.
fn sun_and_moon(
    wave: &Wave,
    plan: &Plan,
    chosen: Option<&Lane>,
    light: &[(f32, f32)],
    all: &mut Vec<Mark>,
    wide: Wide,
) {
    const SIDE: f32 = 32.;
    let middle = FOOT - SIDE;
    let own = chosen.map(|lane| plan.x(lane.offset));
    let mut signs = Vec::new();
    let first = (plan.local(wave.at, 0.) / ROUND as f64).floor() as i64;
    for day in first..=first + 2 {
        for (minute, art) in [(0, Art::Moon), (720, Art::Sun)] {
            let x = plan.place(wave.at, day * ROUND + minute);
            let covered = wave.stays.is_some() && own.is_some_and(|own| (x - own).abs() < 62.);
            let no_noon = wave.stays.is_some() && art == Art::Sun;
            if !(-14. ..=WIDTH + 14.).contains(&x) || covered || no_noon {
                continue;
            }
            signs.push(x);
            all.push(art_at(art, (x, middle), SIDE));
        }
    }
    let Some(own) = own else {
        return;
    };
    let y = middle + 6.;
    if let Some((_, says)) = &wave.stays {
        // Under its own mark: there the light never comes, or never goes.
        let half = wide(says, SUN) / 2.;
        let x = own.clamp(half + 8., WIDTH - half - 8.);
        all.push(words((x, y), From::Middle, says, SUN, BRIGHT));
        return;
    }
    let away = |(from, to): &(f32, f32)| (from - own).max(own - to).max(0.);
    let Some((from, to)) = light
        .iter()
        .min_by(|a, b| away(a).total_cmp(&away(b)))
        .copied()
    else {
        return;
    };
    let day = (plan.local(wave.at, (from + to) / 2.) / ROUND as f64).floor() as i64;
    let sun = wave
        .suns
        .iter()
        .find(|it| it.day == day)
        .or(wave.suns.last());
    let Some(Sun {
        said: (up, down), ..
    }) = sun
    else {
        return;
    };
    let free = |left: f32, right: f32| signs.iter().all(|x| x + 18. < left || x - 18. > right);
    let (rises, sets) = (from > 1., to < WIDTH);
    if rises && to - from >= 66. && free(from + 11., from + 55.) {
        all.push(words((from + 11., y), From::Start, up, SUN, BRIGHT));
    }
    let least = if rises { 152. } else { 66. };
    if sets && to - from >= least && free(to - 55., to - 11.) {
        all.push(words((to - 11., y), From::End, down, SUN, BRIGHT));
    }
}

/// The line at the foot: a step for every hour, counted from the owner.
fn ruler(
    wave: &Wave,
    plan: &Plan,
    (chosen, here): (Option<&Lane>, Option<&Lane>),
    colours: &Palette,
    all: &mut Vec<Mark>,
    wide: Wide,
) {
    const NUMBER: Letters = Letters::new(17., 640.);
    let Some(zero) = here.or(chosen).or(wave.lanes.first()) else {
        return;
    };
    let zero = plan.x(zero.offset);
    let steps = (-26..=26).map(|step| zero + step as f32 * plan.hour);
    let steps = steps.filter(|x| *x > 12. && *x < WIDTH - 12.);
    let steps = steps.map(|x| ((x, RULER - 3.), (x, RULER + 3.)));
    all.push(Mark::Strokes(
        steps.collect(),
        Pen::new(1.5, colours.ink_faint),
    ));

    let owner = if wave.doubt {
        colours.warn
    } else {
        Hue::Teal.rgba()
    };
    let apart = |lane: &&Lane| here.is_none_or(|it| it.offset != lane.offset);
    let chosen = chosen.filter(apart);
    if let (Some(chosen), Some(_)) = (chosen, here) {
        let way = vec![(zero, RULER), (plan.x(chosen.offset), RULER)];
        all.push(Mark::Line(way, Pen::new(4., colours.ink)));
    }
    for lane in wave.lanes.iter().filter(apart) {
        let (radius, ink) = match chosen {
            Some(it) if it.offset == lane.offset => (6., colours.ink),
            _ => (4., colours.ink_soft),
        };
        all.push(Mark::Disc((plan.x(lane.offset), RULER), radius, ink));
    }
    if here.is_some() {
        all.push(Mark::Disc((zero, RULER), 6., owner));
        all.push(Mark::Sign(
            Sign::Target,
            (zero - 7.5, RULER + 15.),
            15.,
            owner,
        ));
    }
    // The number stands under its mark. Close to the owner it moves aside a little;
    // without room it is left out.
    if let (Some(chosen), Some(_)) = (chosen, here) {
        let x = plan.x(chosen.offset);
        for text in &wave.far {
            let half = wide(text, NUMBER) / 2.;
            let at = if x > zero {
                x.max(zero + 11. + half)
            } else {
                x.min(zero - 11. - half)
            };
            if (at - x).abs() <= 14. {
                let at = (at, RULER + 28.);
                all.push(words(at, From::Middle, text, NUMBER, colours.ink));
                break;
            }
        }
    }
    if !wave.lost.is_empty() {
        let says = cut(&wave.lost, WIDTH - LEADER, wide);
        let at = (WIDTH / 2., RULER + 30.);
        all.push(words(at, From::Middle, &says, NAME, colours.warn));
    }
}

#[cfg(test)]
mod tests {
    use kit::tokens::DARK;
    use proptest::prelude::*;

    use super::*;

    /// Letters that are all alike, about as wide as real ones.
    fn wide(text: &str, letters: Letters) -> f32 {
        text.chars().count() as f32 * letters.size * 0.55
    }

    fn stop(id: usize, name: &str) -> Stop {
        Stop {
            id: id as u32,
            name: name.into(),
            ..Stop::default()
        }
    }

    /// The picture of these cities: each a quarter of an hour and a name. The first one
    /// is where the owner is, the second one is home, one of them is chosen.
    fn wave(cities: &[(i32, String)], chosen: usize) -> Wave {
        let mut lanes: Vec<Lane> = Vec::new();
        let mut all: Vec<_> = cities.iter().enumerate().collect();
        // The chosen city is the first of its lane.
        all.sort_by_key(|(at, city)| (city.0, *at != chosen));
        for (at, (quarter, name)) in all {
            let mut one = stop(at, name);
            (one.here, one.home) = (at == 0, at == 1);
            match lanes.last_mut() {
                Some(lane) if lane.offset == quarter * 15 => lane.stops.push(one),
                _ => lanes.push(Lane {
                    offset: quarter * 15,
                    stops: vec![one],
                    ..Lane::default()
                }),
            }
        }
        let lane_of = |id: usize| {
            let has = |lane: &Lane| lane.stops.iter().any(|it| it.id == id as u32);
            lanes.iter().position(has)
        };
        Wave {
            reach: (lanes[0].offset, lanes[lanes.len() - 1].offset),
            chosen: lane_of(chosen),
            here: lane_of(0),
            lanes,
            ..Wave::default()
        }
    }

    /// What is wrong with the places of the names.
    fn wrong(wave: &Wave, names: &[Name]) -> Option<String> {
        for (at, name) in names.iter().enumerate() {
            let area = &name.area;
            if area.left < 0. || area.right > WIDTH || area.top < 0. || area.bottom > CREST {
                return Some(format!("{name:?} is not in the sky"));
            }
            for other in &names[at + 1..] {
                if area.touches(&other.area, 0.) {
                    return Some(format!("{name:?} touches {other:?}"));
                }
                if name.clashes(other, 0.) {
                    return Some(format!("a pole goes through {name:?} or {other:?}"));
                }
            }
            // The pole of the chosen city goes up to the large time.
            let pole = wave.chosen.map(|at| wave.lanes[at].offset);
            let pole = pole.filter(|it| *it != name.offset);
            let pole = pole.map(|it| plan(wave.reach).x(it));
            if pole.is_some_and(|x| x > area.left && x < area.right) {
                return Some(format!("the pole goes through {name:?}"));
            }
        }
        None
    }

    /// What is wrong with the names of a few cities: each lane has its names, but for the
    /// chosen city when it stands alone, whose name is at the head of the page.
    fn not_as_promised(wave: &Wave) -> Option<String> {
        let names = names(wave, "{} more", &wide);
        for (at, lane) in wave.lanes.iter().enumerate() {
            let name = names.iter().find(|name| name.offset == lane.offset);
            let chosen = Some(at) == wave.chosen;
            let others = &lane.stops[usize::from(chosen)..];
            let all_there = match name {
                Some(name) => {
                    let has = |stop: &Stop| name.rows.iter().any(|row| row.city == Some(stop.id));
                    // Of four and more in one lane two are named, and how many more there are.
                    let count = if others.len() < 4 { others.len() } else { 2 };
                    !others.is_empty() && others.iter().filter(|stop| has(stop)).count() == count
                }
                None => others.is_empty(),
            };
            if !all_there {
                return Some(format!("{name:?} is all there is for {lane:?}"));
            }
        }
        wrong(wave, &names)
    }

    fn city() -> impl Strategy<Value = (i32, String)> {
        // Most zones are whole hours.
        let quarter = prop_oneof![4 => (-10..13i32).prop_map(|it| it * 4), 1 => -40..56i32];
        (quarter, "[A-Z][a-z]{2,11}( [A-Z][a-z]{2,8})?")
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 64, max_shrink_iters: 200, ..ProptestConfig::default() })]

        /// `time.names.apart`
        #[test]
        fn no_name_touches_another_or_a_pole(
            cities in proptest::collection::vec(city(), 1..33),
            chosen in any::<prop::sample::Index>(),
        ) {
            let wave = wave(&cities, chosen.index(cities.len()));
            let names = names(&wave, "{} more", &wide);
            prop_assert_eq!(wrong(&wave, &names), None);
            // However many there are, some have a name, and so has where the owner is.
            let others = wave.lanes.len() - 1;
            prop_assert!(names.len() + 1 >= others.min(4), "{} of {others}", names.len());
            let here = wave.here.filter(|it| Some(*it) != wave.chosen);
            if let Some(lane) = here.map(|at| &wave.lanes[at]) {
                let x = |lane: &Lane| plan(wave.reach).x(lane.offset);
                let pole = wave.chosen.map_or(-99., |at| x(&wave.lanes[at]));
                let forms = forms(lane, false, false, "{} more", &wide);
                let named = names.iter().any(|name| name.offset == lane.offset);
                // A quarter of an hour beside the chosen city there can be no room at all.
                let has_room = !candidates(x(lane), &forms, false, pole, 4.).is_empty();
                prop_assert!(named || !has_room, "the owner's place has no name");
            }
        }

        /// `time.names.few`
        #[test]
        fn few_cities_all_have_their_names(
            cities in proptest::collection::vec((-10..13i32, "[A-Z][a-z]{2,7}"), 1..6),
            chosen in any::<prop::sample::Index>(),
        ) {
            let cities: Vec<_> = cities.into_iter().map(|(hour, it)| (hour * 4, it)).collect();
            let wave = wave(&cities, chosen.index(cities.len()));
            prop_assert_eq!(not_as_promised(&wave), None, "{:?}", wave);
        }

        /// The mark of the chosen city shows the large time: the wave is as high there as
        /// it is at that time.
        #[test]
        fn a_pull_moves_the_wave_as_far_as_the_hand(by in -300..300i32, hours in 1..24i32) {
            let plan = plan((-hours * 30, hours * 30));
            let moved = plan.minutes(by as f32) as f32 / 60. * plan.hour;
            prop_assert!((moved + by as f32).abs() < 1.);
        }
    }

    /// Cities an hour apart or so, by their hours, with these names.
    fn close(hours: &[i32], name: &str, chosen: usize) -> Wave {
        let cities: Vec<_> = hours.iter().map(|it| (it * 4, name.to_owned())).collect();
        wave(&cities, chosen)
    }

    /// The first city is where the owner is and is chosen. Three lanes, one of them with
    /// two names, stand on the side of it where the sky is lowest.
    #[test]
    fn four_cities_west_of_the_chosen_one_all_have_their_names() {
        let wave = close(&[-4, -5, -5, -7, -6], "Aaa", 0);
        assert_eq!(not_as_promised(&wave), None);
    }

    /// Four lanes beside the chosen city, one of them an hour further off or not: on
    /// either side, with short names and with the longest that are called short.
    #[test]
    fn four_lanes_beside_the_chosen_city_all_have_their_names() {
        for name in ["Aaa", "Aaaaaaaa"] {
            for hours in [[0, 1, 2, 3, 4], [0, 1, 2, 3, 5], [0, 1, 3, 4, 6]] {
                let other_side = hours.map(|hour| -hour);
                for hours in [hours, other_side] {
                    let wave = close(&hours, name, 0);
                    assert_eq!(not_as_promised(&wave), None, "{name} at {hours:?}");
                }
            }
        }
    }

    /// Where the time stands beside the names, no word lies on another one, and a press on
    /// a name or on a time is for the city whose it is.
    #[test]
    fn a_time_beside_its_names_is_clear_of_them() {
        for side in [-1, 1] {
            let mut wave = close(&[0, side, side, side * 2, side * 3], "Aaaaaaaa", 0);
            for lane in &mut wave.lanes {
                (lane.time, lane.day) = ("18:00".into(), "+1".into());
            }
            let names = names(&wave, "{} more", &wide);
            assert!(names.iter().all(|name| name.flat), "{names:?}");
            let (marks, hits) = marks(&wave, &names, &DARK, &wide);
            let mut said = Vec::new();
            for mark in &marks {
                let Mark::Words {
                    at: (x, y),
                    from,
                    text,
                    letters,
                    ..
                } = mark
                else {
                    continue;
                };
                if *letters != NAME && *letters != TIME {
                    continue;
                }
                let long = wide(text, *letters);
                let left = if *from == From::End { x - long } else { *x };
                let area = Area {
                    left,
                    top: y - letters.size * 0.7,
                    right: left + long,
                    bottom: *y,
                };
                said.push((text.clone(), area));
            }
            // Four names and three times.
            assert_eq!(said.len(), 7, "{said:?}");
            for (at, (text, area)) in said.iter().enumerate() {
                for (other, its) in &said[at + 1..] {
                    assert!(!area.touches(its, 1.), "{text} {area:?} {other} {its:?}");
                }
            }
            let pressed = |area: &Area| {
                let middle = ((area.left + area.right) / 2., (area.top + area.bottom) / 2.);
                let hit = hits.iter().rev().find(|hit| hit.area.holds(middle));
                hit.map(|hit| hit.city)
            };
            let mut of_names: Vec<_> = (said.iter())
                .filter(|(text, _)| !text.contains(':'))
                .map(|(_, area)| pressed(area))
                .collect();
            of_names.sort();
            assert_eq!(of_names, [Some(1), Some(2), Some(3), Some(4)]);
            let mut of_times: Vec<_> = (said.iter())
                .filter(|(text, _)| text.contains(':'))
                .map(|(_, area)| pressed(area))
                .collect();
            of_times.sort();
            assert_eq!(of_times, [Some(1), Some(3), Some(4)]);
        }
    }

    /// Where there is room, the time stands under the names, as it always did.
    #[test]
    fn a_time_stands_under_its_names_where_there_is_room() {
        let wave = close(&[0, 1, 9, 9, -6], "Aaaaaaaa", 0);
        let names = names(&wave, "{} more", &wide);
        assert_eq!(names.len(), 3);
        assert!(names.iter().all(|name| !name.flat), "{names:?}");
    }

    #[test]
    fn names_stay_where_they_are_while_the_time_moves() {
        let cities = [
            (0, "Lisbon".to_owned()),
            (4, "Berlin".into()),
            (36, "Tokyo".into()),
        ];
        let mut wave = wave(&cities, 0);
        let before = wave.without_time();
        wave.at += 600;
        wave.now = Some(0);
        wave.lanes[1].time = "18:00".into();
        assert_eq!(wave.without_time(), before);
    }

    #[test]
    fn noon_is_the_top_and_midnight_the_bottom() {
        assert!((height(720.) - CREST).abs() < 0.01);
        assert!((height(0.) - TROUGH).abs() < 0.01);
        assert!((height(1440.) - TROUGH).abs() < 0.01);
    }
}
