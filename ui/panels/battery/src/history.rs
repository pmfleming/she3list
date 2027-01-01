//! The history: one line of time with the charge, the flow and what comes, and over it
//! what holds at the moment one looks at.

use battery_core::charge::{Ahead as Coming, Mile as Which, STILL};
use battery_core::clock::HOUR;
use battery_core::model::Model;
use battery_core::past::{Recorded, Spot as Moment, Tick};
use gpui::{Rgba, SharedString};
use kit::Sign;
use kit::chart::{
    Ahead, Bars, ChartData, From, Joined, Letters, Looked, Margins, Mark, Mile, Paint, Plan,
    Present,
};
use kit::tokens::battery::CRITICAL;
use kit::tokens::{Hue, Palette};

use crate::board::{Spot, WIDE, joined, tile, words};
use crate::ids::MOMENT;
use crate::said::{Voice, hours};

/// The left side of the picture, its top, and its width.
const CHART: (f32, f32, f32) = (18., 56., 514.);
/// Where the choice of the range lies.
pub const RANGE_AT: Spot = [318., 12., 214., 42.];
/// The room under the ground of the picture, for words.
const FOOT: f32 = 38.;
/// From the last value on the picture tells what comes.
const EDGE: f32 = 3.;
/// The hand has to be so near to something that comes.
const NEAR: f32 = 20.;
/// And so near to a stroke that stands upright.
const BESIDE: f32 = 4.;
/// It is above or below the ends of the stroke within this.
const INSIDE: f32 = 6.;

/// Where the picture lies on a page that is `high`.
pub fn chart_at(high: f32) -> Spot {
    let (x, y, w) = CHART;
    [x, y, w, high - y - 10.]
}

fn size(voice: Voice) -> (f32, f32) {
    let [_, _, w, h] = chart_at(voice.high);
    (w, h)
}

/// The sign of something that comes, and its colour.
fn sign_of(mile: &Coming, colours: &Palette) -> (Sign, Rgba) {
    match mile.mile {
        Which::Low => (Sign::Low, Hue::Sand.rgba()),
        Which::Critical => (Sign::Critical, CRITICAL),
        Which::Hibernate => (Sign::Flake, Hue::Steel.rgba()),
        Which::End => {
            let sign = match mile.percent {
                0 => Sign::Cell,
                100 => Sign::ChargeFull,
                _ => Sign::Stops,
            };
            (sign, colours.accent_over)
        }
    }
}

/// How long until then, on the axis of the picture.
fn until(model: &Model, at: i64) -> f64 {
    at.saturating_sub(model.now.utc) as f64 / HOUR as f64
}

/// What comes, as the picture has it: its end, and the levels before that.
fn ahead(voice: Voice, colours: &Palette) -> Option<Ahead> {
    let model = voice.model;
    let all = model.ahead();
    let end = all.iter().find(|it| it.mile == Which::End)?;
    let place = |it: &Coming| (until(model, it.at), f64::from(it.percent));
    let miles = all.iter().filter(|it| it.mile != Which::End).map(|it| {
        let (sign, ink) = sign_of(it, colours);
        Mile {
            at: place(it),
            sign,
            ink,
            vain: it.vain,
        }
    });
    let bends = model.bends().into_iter();
    let bends = bends.map(|(at, percent)| (until(model, at), f64::from(percent)));
    Some(Ahead {
        end: place(end),
        bends: bends.collect(),
        name: voice.when(end.at).into(),
        miles: miles.collect(),
    })
}

/// The picture with this place looked at.
pub fn chart(
    voice: Voice,
    name: SharedString,
    place: Option<usize>,
    colours: &Palette,
) -> ChartData {
    let model = voice.model;
    let line = model.line();
    let points = line.iter();
    let points: Vec<_> = points
        .map(|(ago, charge)| (hours(*ago), Some(*charge as f64 / 100.)))
        .collect();
    let charge = model.battery.as_ref().map_or(0, |it| it.percent);
    let last = match points.last() {
        Some((at, _)) => *at,
        None if model.is_old() => hours(model.age()),
        None => 0.,
    };
    let most = model.measure() / 1000;
    let faded = |hue: Hue| Rgba {
        a: 0.62,
        ..hue.rgba()
    };
    let bars = model.bars().into_iter();
    let bars = bars.map(|it| (hours(it.from), hours(it.to), it.flow as f64 / 1000.));
    let looked = place.and_then(|place| model.spot(place));
    // The place that is looked at, or how it stands now, and what is missing of the rest.
    let value = match (&looked, &model.battery) {
        (Some(spot), _) => voice.spot(spot),
        (None, Some(battery)) => joined([voice.whole(battery), missing(voice)]),
        (None, None) => String::new(),
    };
    let looked = looked.map(|spot| match spot {
        Moment::Point { ago, percent, .. } => Looked {
            at: (hours(ago), f64::from(percent)),
            from: None,
        },
        Moment::Off { ago, was, is, .. } => Looked {
            at: (hours(ago), f64::from(is)),
            from: Some(f64::from(was)),
        },
        Moment::Ahead(mile) => Looked {
            at: (until(model, mile.at), f64::from(mile.percent)),
            from: None,
        },
    });
    let mut data = ChartData {
        id: MOMENT.0,
        name,
        value: value.into(),
        points,
        across: (hours(model.width()), 0.),
        up: Some((0., 100.)),
        guides: vec![
            (100., "100%".into()),
            (50., SharedString::default()),
            (0., "0".into()),
        ],
        joined: Joined::Straight(colours.accent_over),
        margins: Some(Margins {
            left: 32.,
            top: 14.,
            right: 32.,
            foot: FOOT,
            ahead: 94.,
        }),
        bars: Some(Bars {
            list: bars.collect(),
            most: most as f64,
            inks: (faded(Hue::Sage), faded(Hue::Sand)),
            names: (
                voice.fill("+{} W", &[&most.to_string()]).into(),
                format!("−{most}").into(),
            ),
            share: 0.62,
        }),
        present: Some(Present {
            name: voice.say("Now").into(),
            last: (last, f64::from(charge)),
            ahead: ahead(voice, colours),
        }),
        looked,
        ..ChartData::default()
    };
    let (ticks, below) = marked(voice, &data.plan(size(voice)));
    (data.ticks, data.below) = (ticks, below);
    data
}

/// Which moments have a line at the axis: the days first, and none too near to another
/// or to an end. Only the first has its time.
fn marked(voice: Voice, plan: &Plan) -> (Vec<f64>, Vec<(f64, SharedString)>) {
    let mut kept: Vec<(f32, Tick)> = Vec::new();
    for tick in voice.model.ticks() {
        let x = plan.along.at(hours(tick.ago));
        let room = if tick.day { 30. } else { 44. };
        let edge = x < plan.ground.left + 6. || x > plan.ground.right - 52.;
        if !edge && kept.iter().all(|(other, _)| (other - x).abs() >= room) {
            kept.push((x, tick));
        }
    }
    let first = kept.iter().min_by(|a, b| a.0.total_cmp(&b.0));
    let below = first.map(|(x, tick)| {
        let name = if tick.day {
            voice.weekday(tick.at)
        } else {
            voice.when(tick.at)
        };
        // A day and a time need more room at the edge.
        let least = plan.ground.left + if name.chars().count() > 5 { 30. } else { 0. };
        (plan.along.value(x.max(least)), name.into())
    });
    let ticks = kept.iter().map(|(_, tick)| hours(tick.ago)).collect();
    (ticks, below.into_iter().collect())
}

/// The place that the hand points at, on the picture.
pub fn place_at(voice: Voice, colours: &Palette, (x, y): (f32, f32)) -> Option<usize> {
    let model = voice.model;
    let data = chart(voice, SharedString::default(), None, colours);
    let plan = data.plan(size(voice));
    if x >= plan.ground.right - EDGE {
        let coming = data.present.and_then(|it| it.ahead)?;
        let now = model.battery.as_ref().map_or(0, |it| it.percent);
        let miles = plan.miles(f64::from(now), &coming);
        let end = (plan.x(coming.end.0), plan.up.at(coming.end.1));
        let far = |(a, b): (f32, f32)| (a - x).hypot(b - y);
        // The miles stand in the order of `Model::ahead`, whose end is somewhere.
        let mut miles = miles.iter().map(|it| it.far((x, y)));
        let all = model.ahead();
        let all = all.iter().map(|it| match it.mile {
            Which::End => far(end),
            _ => miles.next().unwrap_or(f32::MAX),
        });
        let near = all.enumerate().min_by(|a, b| a.1.total_cmp(&b.1));
        let near = near.filter(|(_, far)| *far <= NEAR)?;
        return Some(model.spots().len() + near.0);
    }
    if x < plan.ground.left {
        return None;
    }
    let upright = model.spots().iter().position(|spot| match spot {
        Moment::Off { ago, was, is, .. } => {
            let ends = (plan.up.at(f64::from(*was)), plan.up.at(f64::from(*is)));
            let (top, foot) = (ends.0.min(ends.1), ends.0.max(ends.1));
            (plan.along.at(hours(*ago)) - x).abs() <= BESIDE
                && y > top + INSIDE
                && y < foot - INSIDE
        }
        _ => false,
    });
    let ago = -plan.along.value(x) * HOUR as f64;
    upright.or_else(|| model.nearest(ago.round() as i64))
}

/// Is the picture itself pointed at, and not the words under it?
pub fn is_on(voice: Voice, y: f32) -> bool {
    y > 0. && y < size(voice).1 - FOOT + 16.
}

/// What is said in the place of a history that is not there. What nobody has told is not
/// nothing. Empty if it is there.
fn missing(voice: Voice) -> String {
    voice.say(match voice.model.recorded() {
        Recorded::Known => return String::new(),
        Recorded::Nothing => "Nothing recorded yet",
        Recorded::Reading => "Reading the history",
        Recorded::NotKnown => "The history is not known",
    })
}

/// The tile, and the line over the picture. `held` says that the place is in the hand.
pub fn ground(
    voice: Voice,
    place: Option<usize>,
    held: bool,
    colours: &Palette,
    wide: kit::chart::Wide,
) -> Vec<Mark> {
    const TIME: Letters = Letters::new(14., 400.);
    const CHARGE: Letters = Letters::new(26., 620.);
    const FLOW: Letters = Letters::new(18., 620.);
    let model = voice.model;
    let mut marks = vec![tile([0., 0., WIDE, voice.high], colours)];
    let Some(battery) = &model.battery else {
        return marks;
    };
    let flow_ink = |flow: Option<i64>| match flow {
        Some(flow) if flow >= STILL => Hue::Sage.rgba(),
        Some(flow) if flow <= -STILL => Hue::Sand.rgba(),
        _ => colours.ink_faint,
    };
    let spot = place.and_then(|place| model.spot(place));
    let mut event = None;
    let (time, percent, text, ink) = match &spot {
        None => (
            if model.is_old() {
                voice.clock(battery.read)
            } else {
                voice.say("Now")
            },
            battery.percent,
            voice.flow(battery.flow),
            flow_ink(battery.flow),
        ),
        Some(Moment::Point {
            at, percent, flow, ..
        }) => (
            voice.clock(*at),
            *percent,
            voice.flow(*flow),
            flow_ink(*flow),
        ),
        Some(off @ Moment::Off { to, was, is, .. }) => (
            voice.clock(*to),
            *is,
            voice.while_off(off).unwrap_or_default(),
            match is.cmp(was) {
                std::cmp::Ordering::Greater => Hue::Sage.rgba(),
                std::cmp::Ordering::Less => Hue::Sand.rgba(),
                std::cmp::Ordering::Equal => colours.ink_faint,
            },
        ),
        Some(Moment::Ahead(mile)) => {
            let (sign, ink) = sign_of(mile, colours);
            let (ink, name) = if mile.vain {
                (colours.warn, colours.warn)
            } else {
                (ink, colours.ink)
            };
            event = Some((sign, ink));
            (voice.clock(mile.at), mile.percent, voice.mile(mile), name)
        }
    };
    if held {
        marks.push(Mark::Box(
            [18., 22., 54., 22.],
            11.,
            Paint::Flat(colours.accent_over),
        ));
        let bold = Letters::new(14., 650.);
        marks.push(words(
            (45., 38.),
            From::Middle,
            time,
            bold,
            colours.on_accent,
        ));
    } else {
        marks.push(words((18., 38.), From::Start, time, TIME, colours.ink_soft));
    }
    marks.push(words(
        (80., 42.),
        From::Start,
        format!("{percent}%"),
        CHARGE,
        colours.accent_over,
    ));
    let mut x = 156.;
    if let Some((sign, ink)) = event {
        marks.push(Mark::Sign(sign, (x, 22.), 22., ink));
        x += 30.;
    }
    // Long words get smaller before they touch the choice at the right.
    let room = RANGE_AT[0] - 8. - x;
    let by = (room / wide(&text, FLOW)).min(1.);
    let letters = Letters::new(FLOW.size * by, FLOW.weight);
    marks.push(words((x, 39.), From::Start, text, letters, ink));
    let says = missing(voice);
    if !says.is_empty() {
        let at = (CHART.0 + 210., CHART.1 + size(voice).1 / 4.);
        let letters = Letters::new(12., 500.);
        marks.push(words(at, From::Middle, says, letters, colours.ink_soft));
    }
    marks
}
