//! Idle time as a line: until when the computer is awake, when it suspends and when it
//! hibernates. Under it the lid, and who keeps it awake.

use battery_core::draft::Draft;
use battery_core::idle::{Hand, Pair, STEPS, pair, stands, total};
use battery_core::model::{Kind, Model};
use battery_core::seam::{Can, Lid, Rest, Want};
use battery_core::show::Why;
use gpui::{Rgba, SharedString};
use kit::Sign;
use kit::chart::{From, Letters, Mark, Wide};
use kit::lane::{self, Aside, Handle, Handles, LaneData, Ruler, Shown};
use kit::letters::first;
use kit::reason::Reason;
use kit::seam::Id;
use kit::theme::mix;
use kit::tokens::{Hue, Palette};

use crate::board::{Cut, GAP, Spot, Told, WIDE, in_two, struck, tile, words};
use crate::said::{LIDS, Voice};

/// How high the tile of the lid is, and that of who keeps it awake.
const LID_HIGH: f32 = 106.;
const WHO_HIGH: f32 = 72.;
/// How high the tile of the lines is, with little room and with enough.
const LINES_HIGH: (f32, f32) = (257., 416.);

/// Where everything is on the page: the tops of the parts, and the height of the first
/// tile. On a low page the lines stand closer together.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Places {
    lines: f32,
    on_battery: f32,
    same: f32,
    plugged: f32,
    /// Without a battery there is only the second line, in the middle.
    alone: f32,
    lid: f32,
    who: f32,
}

/// The places on a page that is `high`. `blocked`: the third tile is there.
fn places(high: f32, blocked: bool) -> Places {
    let rest = GAP + LID_HIGH + if blocked { GAP + WHO_HIGH } else { 0. };
    let (low, usual) = LINES_HIGH;
    let lines = (high - rest).clamp(low, usual);
    let share = (lines - low) / (usual - low);
    let at = |low: f32, usual: f32| low + (usual - low) * share;
    Places {
        lines,
        on_battery: at(-4., 38.),
        same: at(102., 187.),
        plugged: at(141., 264.),
        alone: at(69., 151.),
        lid: lines + GAP,
        who: lines + GAP + LID_HIGH + GAP,
    }
}

impl Places {
    fn of(voice: Voice) -> Self {
        places(voice.high, voice.blocker().is_some())
    }
}

/// Where the switch between the lines is.
pub fn same_at(voice: Voice) -> Spot {
    [18., Places::of(voice).same, 514., 46.]
}

/// Where the choice for the lid is.
pub fn lid_at(voice: Voice) -> Spot {
    [18., Places::of(voice).lid + 44., 514., 50.]
}

/// The measure of the lines.
pub const RULER: Ruler = Ruler {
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
pub fn lane_at(voice: Voice, plugged: bool) -> Spot {
    let places = Places::of(voice);
    let y = match (voice.model.battery.is_some(), plugged) {
        (false, _) => places.alone,
        (_, true) => places.plugged,
        _ => places.on_battery,
    };
    [18., y, lane::SIZE.0, lane::SIZE.1]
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

/// What a line holds, if its times are known.
pub fn handles(voice: Voice, plugged: bool, colours: &Palette) -> Option<Handles> {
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
        Want::Idle(_) if held.is_some() => None,
        Want::Idle(idle) if plugged => Some(pair(&idle.plugged)),
        Want::Idle(idle) => Some(pair(&idle.battery)),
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
    let invalid = no.is_some() && first != on.suspend;
    let in_hand = |hand| held.is_some_and(|it| it.hand == hand);
    let minutes = |time: i64, invalid: bool| {
        if invalid && time > 0 {
            voice.fill("{} min", &[&time.to_string()])
        } else {
            voice.briefly(time)
        }
    };
    let suspends = Handle {
        at: at(on.suspend),
        name: minutes(first, invalid).into(),
        invalid,
        editing: in_hand(Hand::Suspend),
    };
    let sleep = model.sleep.as_ref();
    let can = sleep.is_none_or(|it| it.hibernate != Can::No);
    let (then, is) = (total(on), total(said));
    let invalid = no.is_some() && said.suspend > 0 && is != then;
    let second = (on.suspend > 0 && (then > 0 || can)).then(|| Handle {
        at: at(then),
        name: minutes(is, invalid).into(),
        invalid,
        editing: in_hand(Hand::Hibernate),
    });
    // It never suspends by itself, but the lid does it, and then this time counts.
    let lid = model.times().is_some_and(|it| it.lid == Lid::Both);
    let invalid = no.is_some() && said.more != on.more;
    let aside = (on.suspend == 0 && (lid || invalid)).then(|| Aside {
        signs: if lid {
            vec![Sign::Laptop, Sign::Flake]
        } else {
            Vec::new()
        },
        text: minutes(stands(said, Hand::Hibernate), invalid).into(),
        invalid,
    });
    let part = |sign, hue: Hue, share| (sign, mix(hue.rgba(), share, colours.card));
    Some(Handles {
        ruler: RULER,
        parts: [
            part(Sign::Cup, Hue::Sage, 0.34),
            part(Sign::Moon, Hue::Lilac, 0.52),
            part(Sign::Flake, Hue::Teal, 0.48),
        ],
        first: suspends,
        second,
        aside,
    })
}

/// A line as it is drawn. `field` is its field: its number, its name, its times in words,
/// and why it does not count now.
pub fn lane(
    voice: Voice,
    plugged: bool,
    (id, name, value, asleep): (Id, SharedString, SharedString, Option<Reason>),
    colours: &Palette,
) -> LaneData {
    let shown = if plugged && is_twin(voice.model) {
        Shown::Empty(Sign::Linked)
    } else {
        // Nobody knows them, which is not the same as never.
        handles(voice, plugged, colours)
            .map_or(Shown::Empty(Sign::Moon), |it| Shown::Handles(Box::new(it)))
    };
    LaneData {
        id,
        name,
        value,
        asleep,
        sign: if plugged { Sign::Plug } else { Sign::Cell },
        shown,
    }
}

/// Which handle is taken there.
pub fn taken(voice: Voice, plugged: bool, colours: &Palette, at: (f32, f32)) -> Option<Hand> {
    Some(match handles(voice, plugged, colours)?.taken(at)? {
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

/// The tiles under the fields of the page, and the words that are not whole. `lid` is the
/// choice as the hand has it.
pub fn ground(
    voice: Voice,
    lid: Option<Lid>,
    colours: &Palette,
    wide: Wide,
) -> (Vec<Mark>, Vec<Cut>) {
    let places = Places::of(voice);
    let mut marks = vec![
        tile([0., 0., WIDE, places.lines], colours),
        tile([0., places.lid, WIDE, LID_HIGH], colours),
    ];
    let mut cuts = Vec::new();
    let y = places.lid + 28.;
    let small = Letters::new(14., 400.);
    let on = lid.is_some() && voice.model.dozes();
    let ink = if on {
        colours.ink_soft
    } else {
        colours.ink_faint
    };
    marks.push(Mark::Sign(Sign::Laptop, (18., y - 11.), 22., ink));
    if !on {
        marks.extend(struck((18., y - 11.), 22., (ink, colours.tile)));
    }
    let name = voice.say("Lid closed");
    marks.push(words((50., y + 5.), From::Start, name, small, ink));
    if let Some((_, name)) = LIDS.iter().find(|(it, _)| Some(*it) == lid) {
        let name = voice.say(name);
        marks.push(words((532., y + 5.), From::End, name, small, ink));
    }
    if let Some((app, why)) = voice.blocker() {
        let (more, cut) = who(voice, &app, &why, places.who, (colours, wide));
        marks.extend(more);
        cuts = cut;
    }
    (marks, cuts)
}

/// The same in words, if somebody does.
pub fn told(voice: Voice) -> Option<Told> {
    let (app, why) = voice.blocker()?;
    Some(Told {
        at: [0., Places::of(voice).who, WIDE, WHO_HIGH],
        name: voice.say("What keeps it awake"),
        value: crate::board::joined([app, why]),
    })
}

/// Who keeps the computer awake, and why.
fn who(
    voice: Voice,
    app: &str,
    why: &str,
    top: f32,
    (colours, wide): (&Palette, Wide),
) -> (Vec<Mark>, Vec<Cut>) {
    const LEFT: f32 = 76.;
    const RIGHT: f32 = 532.;
    let middle = top + WHO_HIGH / 2.;
    let mut marks = vec![tile([0., top, WIDE, WHO_HIGH], colours)];
    let sand = Hue::Sand.rgba();
    let ground: Rgba = mix(sand, 0.22, colours.card);
    marks.push(Mark::Disc((40., middle), 22., ground));
    if voice.model.blocks(Rest::Suspend) == Some(Why::Awake) {
        marks.push(Mark::Sign(Sign::Cup, (29., middle - 11.), 22., sand));
    } else {
        let first = first(app).to_uppercase();
        let letters = Letters::new(18., 620.);
        marks.push(words(
            (40., middle + 6.5),
            From::Middle,
            first,
            letters,
            sand,
        ));
    }
    let name = Letters::new(14., 500.);
    let small = Letters::new(13., 400.);
    // The name has what it needs, up to a half. The reason has the rest.
    let half = (RIGHT - LEFT - GAP) / 2.;
    let mine = wide(app, name).min((RIGHT - LEFT - GAP - wide(why, small)).max(half));
    let (lines, app_cut) = in_two(app, mine, &|text| wide(text, name));
    let of = |count: usize, at: usize| middle + 5. + (at as f32 - (count as f32 - 1.) / 2.) * 18.;
    for (at, line) in lines.iter().enumerate() {
        let place = (LEFT, of(lines.len(), at));
        marks.push(words(place, From::Start, line.clone(), name, colours.ink));
    }
    let rest = RIGHT - LEFT - GAP - mine;
    let (lines, why_cut) = in_two(why, rest, &|text| wide(text, small));
    for (at, line) in lines.iter().enumerate() {
        let place = (RIGHT, of(lines.len(), at) - 0.5);
        marks.push(words(
            place,
            From::End,
            line.clone(),
            small,
            colours.ink_soft,
        ));
    }
    let mut cuts = Vec::new();
    if app_cut {
        cuts.push(([LEFT, top, mine, WHO_HIGH], app.to_owned()));
    }
    if why_cut {
        cuts.push(([RIGHT - rest, top, rest, WHO_HIGH], why.to_owned()));
    }
    (marks, cuts)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::board::{HIGH, LOWEST};

    proptest! {
        /// `slider.value.back`, on the ruler and with the steps of this panel: from every
        /// pixel that is nearer to a step than to another one leads the way to it.
        #[test]
        fn a_place_near_a_step_is_that_step(at in 0..=STEPS.len(), aside in -0.49..0.49f32) {
            let all: Vec<u32> = STEPS.into_iter().chain([0]).collect();
            let place = |at: usize| RULER.at(all[at]);
            let here = place(at);
            let room = if aside < 0. {
                at.checked_sub(1).map_or(20., |it| here - place(it))
            } else {
                all.get(at + 1).map_or(20., |_| place(at + 1) - here)
            };
            // A hand can hold each of them.
            prop_assert!(room >= 4., "{room} beside {}", all[at]);
            prop_assert_eq!(step_at(here + aside * room), all[at]);
            prop_assert_eq!(step_at(here.round()), all[at]);
        }

        /// No part of the page is over another, and all of it is there without scrolling.
        #[test]
        fn the_parts_of_the_page_have_room(high in LOWEST..=HIGH, blocked: bool) {
            let it = places(high, blocked);
            // The picture of a line has some air over what is drawn, and under it. The
            // switch between the two lines is 32 high, in the middle of 46.
            let (over, under) = (10., 108.);
            let switch = (it.same + 7., it.same + 39.);
            prop_assert!(it.on_battery + over >= 0. && it.on_battery + under <= switch.0);
            prop_assert!(switch.1 <= it.plugged && it.plugged + under <= it.lines);
            prop_assert!(it.alone >= 0. && it.alone + under <= it.lines);
            let end = if blocked { it.who + WHO_HIGH } else { it.lid + LID_HIGH };
            prop_assert!(end <= high + 0.01, "{} of {}", end, high);
        }
    }
}
