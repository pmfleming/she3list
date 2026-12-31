//! Idle time as a line: until when the computer is awake, when it suspends and when it
//! hibernates. Under it the lid, and who keeps it awake.

use battery_core::draft::{Draft, stands};
use battery_core::idle::{Hand, Pair, STEPS, pair, total};
use battery_core::model::{Kind, Model};
use battery_core::seam::{Can, Lid, Rest, Want};
use battery_core::show::Why;
use gpui::Rgba;
use kit::chart::{From, Letters, Mark, Wide};
use kit::lane::{self, Aside, Handle, Lane, Ruler, like_another};
use kit::theme::mix;
use kit::tokens::{Hue, Palette};
use kit::Sign;

use crate::board::{GAP, Spot, WIDE, tile, words};
use crate::said::{LIDS, Voice};

/// The tile of the lines, of the lid, and of who keeps it awake.
const LINES: Spot = [0., 0., WIDE, 416.];
const LID_TILE: Spot = [0., 428., WIDE, 106.];
const WHO: Spot = [0., 546., WIDE, 72.];
/// Where the lines are.
const ON_BATTERY: (f32, f32) = (18., 38.);
const PLUGGED: (f32, f32) = (18., 264.);
/// Without a battery there is only the second one, in the middle.
const ALONE: (f32, f32) = (18., 151.);
/// Where the switch between the lines is, and the choice for the lid.
pub const SAME_AT: Spot = [18., 187., 514., 46.];
pub const LID_AT: Spot = [18., 472., 514., 50.];

/// The measure of the lines.
const RULER: Ruler = Ruler {
    stops: &[
        (0, 0.),
        (5, 7.),
        (15, 18.),
        (30, 30.),
        (60, 43.),
        (120, 56.),
        (240, 68.),
        (480, 80.),
        (720, 89.),
    ],
    last: (10_080, 97.),
};

/// Where the line of the times is on the page.
pub fn lane_at(model: &Model, plugged: bool) -> Spot {
    let (x, y) = match (model.battery.is_some(), plugged) {
        (false, _) => ALONE,
        (_, true) => PLUGGED,
        _ => ON_BATTERY,
    };
    [x, y, lane::SIZE.0, lane::SIZE.1]
}

/// The two times of a line as they are saved.
fn saved(model: &Model, plugged: bool) -> Option<Pair> {
    let times = model.times()?;
    let same = times.same && model.battery.is_some();
    let span = if plugged && !same {
        times.plugged
    } else {
        times.battery
    };
    Some(pair(&span))
}

/// Do the times on battery hold when plugged in too?
pub fn is_twin(model: &Model) -> bool {
    let same = model.times().is_none_or(|it| it.same);
    model.battery.is_some() && same
}

/// A line. `off` says that it does not count.
pub fn lane(voice: Voice, plugged: bool, off: bool, colours: &Palette) -> Option<Lane> {
    let model = voice.model;
    let held = match &model.draft {
        Some(Draft::Idle(draft)) if draft.plugged == plugged => Some(draft),
        _ => None,
    };
    let saved = saved(model, plugged)?;
    let bad = held.is_some() && model.rule().is_some();
    // What the hand has goes on the line, unless it cannot be; then only its numbers are
    // shown, in red. The same with what was not saved.
    let failed = model.failed(Kind::Idle).and_then(|it| match it.want {
        Want::Idle(idle) if !plugged && held.is_none() => Some(pair(&idle.battery)),
        _ => None,
    });
    let (on, no) = match held {
        Some(draft) if bad => (saved, Some(draft.pair)),
        Some(draft) => (draft.pair, None),
        None => (saved, failed),
    };
    let said = no.unwrap_or(on);
    let at = |time: i64| time.clamp(0, i64::from(u32::MAX)) as u32;
    let first = stands(said, Hand::Suspend);
    let wrong = no.is_some() && first != on.suspend;
    let in_hand = |hand| held.is_some_and(|it| it.hand == hand);
    let minutes = |time: i64, wrong: bool| {
        if wrong && time > 0 {
            voice.fill("{} min", &[&time.to_string()])
        } else {
            voice.briefly(time)
        }
    };
    let handles = Handle {
        at: at(on.suspend),
        name: minutes(first, wrong).into(),
        wrong,
        held: in_hand(Hand::Suspend),
    };
    let sleep = model.sleep.as_ref();
    let can = sleep.is_none_or(|it| it.hibernate != Can::No);
    let (then, is) = (total(on), total(said));
    let wrong = no.is_some() && said.suspend > 0 && is != then;
    let second = (on.suspend > 0 && (then > 0 || can)).then(|| Handle {
        at: at(then),
        name: minutes(is, wrong).into(),
        wrong,
        held: in_hand(Hand::Hibernate),
    });
    // It never suspends by itself, but the lid does it, and then this time counts.
    let lid = model.times().is_some_and(|it| it.lid == Lid::Both);
    let wrong = no.is_some() && said.more != on.more;
    let aside = (on.suspend == 0 && (lid || wrong)).then(|| Aside {
        signs: if lid {
            vec![Sign::Laptop, Sign::Flake]
        } else {
            Vec::new()
        },
        text: minutes(stands(said, Hand::Hibernate), wrong).into(),
        wrong,
    });
    let part = |sign, hue: Hue, share| (sign, mix(hue.rgba(), share, colours.card));
    Some(Lane {
        sign: if plugged { Sign::Plug } else { Sign::Cell },
        ruler: RULER,
        parts: [
            part(Sign::Cup, Hue::Sage, 0.34),
            part(Sign::Moon, Hue::Lilac, 0.52),
            part(Sign::Flake, Hue::Teal, 0.48),
        ],
        first: handles,
        second,
        aside,
        off,
    })
}

/// The picture of a line.
pub fn marks(voice: Voice, plugged: bool, off: bool, colours: &Palette, w: Wide) -> Vec<Mark> {
    if plugged && is_twin(voice.model) {
        return like_another(Sign::Plug, Sign::Linked, colours);
    }
    if voice.model.times().is_none() {
        // Nobody knows them, which is not the same as never.
        let sign = if plugged { Sign::Plug } else { Sign::Cell };
        return like_another(sign, Sign::Moon, colours);
    }
    let lane = lane(voice, plugged, off, colours);
    lane.map_or_else(Vec::new, |lane| lane.marks(colours, w))
}

/// Which handle is taken there.
pub fn taken(voice: Voice, plugged: bool, colours: &Palette, at: (f32, f32)) -> Option<Hand> {
    let lane = lane(voice, plugged, false, colours)?;
    Some(match lane.taken(at)? {
        0 => Hand::Suspend,
        _ => Hand::Hibernate,
    })
}

/// The step that is nearest to a place; 0 is never.
pub fn step_at(x: f32) -> u32 {
    let steps: Vec<_> = STEPS.into_iter().chain([0]).collect();
    RULER.nearest(x, &steps).unwrap_or(0)
}

/// The sign of something the lid can do.
pub fn lid_sign(lid: Lid) -> Sign {
    match lid {
        Lid::System => Sign::Laptop,
        Lid::Nothing => Sign::Ban,
        Lid::Lock => Sign::Lock,
        Lid::Suspend => Sign::Moon,
        Lid::Hibernate => Sign::Flake,
        Lid::Both => Sign::SleepBoth,
    }
}

/// The tiles under the fields of the page. `lid` is the choice as the hand has it.
pub fn ground(voice: Voice, lid: Option<Lid>, colours: &Palette, wide: Wide) -> Vec<Mark> {
    let mut marks = vec![tile(LINES, colours), tile(LID_TILE, colours)];
    let [_, top, ..] = LID_TILE;
    let y = top + 28.;
    let small = Letters::new(14., 400.);
    let known = lid.is_some();
    let ink = if known { colours.ink_soft } else { colours.ink_faint };
    marks.push(Mark::Sign(Sign::Laptop, (18., y - 11.), 22., ink));
    let name = voice.say("Lid closed");
    marks.push(words((50., y + 5.), From::Start, name, small, ink));
    if let Some((_, name)) = LIDS.iter().find(|(it, _)| Some(*it) == lid) {
        let name = voice.say(name);
        marks.push(words((532., y + 5.), From::End, name, small, ink));
    }
    if let Some((app, why)) = voice.blocker() {
        marks.extend(who(voice, app, why, colours, wide));
    }
    marks
}

/// Who keeps the computer awake, and why.
fn who(voice: Voice, app: String, why: String, colours: &Palette, wide: Wide) -> Vec<Mark> {
    let [_, top, _, high] = WHO;
    let middle = top + high / 2.;
    let mut marks = vec![tile(WHO, colours)];
    let sand = Hue::Sand.rgba();
    let ground: Rgba = mix(sand, 0.22, colours.card);
    marks.push(Mark::Disc((40., middle), 22., ground));
    if voice.model.blocks(Rest::Suspend) == Some(Why::Awake) {
        marks.push(Mark::Sign(Sign::Cup, (29., middle - 11.), 22., sand));
    } else {
        let first = app.chars().next().unwrap_or(' ').to_uppercase().to_string();
        let letters = Letters::new(18., 620.);
        marks.push(words((40., middle + 6.5), From::Middle, first, letters, sand));
    }
    let name = Letters::new(14., 500.);
    let small = Letters::new(13., 400.);
    let room = 532. - 76. - wide(&app, name) - GAP;
    let why = fitting(why, room, &|text| wide(text, small));
    marks.push(words((76., middle + 5.), From::Start, app, name, colours.ink));
    let at = (532., middle + 4.5);
    marks.push(words(at, From::End, why, small, colours.ink_soft));
    marks
}

/// As much of a text as there is room for.
pub fn fitting(text: String, room: f32, wide: &dyn Fn(&str) -> f32) -> String {
    if wide(&text) <= room {
        return text;
    }
    let letters: Vec<char> = text.chars().collect();
    let cut = |n: usize| letters[..n].iter().collect::<String>().trim_end().to_owned() + "…";
    let all = (0..letters.len()).rev().map(cut);
    let mut fits = all.filter(|it| wide(it) <= room);
    fits.next().unwrap_or_default()
}

