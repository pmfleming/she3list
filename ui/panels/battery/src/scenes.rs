//! The states that the design draws, each with a battery made up for it.

use battery_core::draft::Key;
use battery_core::levels::Line;
use battery_core::model::{Page as Sheet, Row as Which};
use battery_core::past::Range;
use battery_core::seam::{Mode, News, Period, Reply, Rest, Span};
use battery_core::show::Wish;
use frame::PanelView;
use frame::words::{Instead, Words};
use gpui::{App, AppContext as _, Context, Entity};
use kit_core::core::input::Act;
use kit_core::core::say::Tone;
use kit_core::core::view::Goto;

use crate::ids::*;
use crate::panel::{Battery, Note, tab_of};
use crate::pretend::Pretend;

type View = PanelView<Battery>;

/// A state: its name, the row and the tab that are open, and how the made-up daemon is
/// changed for it, see `Pretend::with`.
type Scene = (&'static str, Which, Sheet, &'static str);

const BATTERY: Which = Which::Battery;
const BALANCED: Which = Which::Mode(Mode::Balanced);
const PERFORMANCE: Which = Which::Mode(Mode::Performance);
const SUSPENDS: Which = Which::Rest(Rest::Suspend);
const HIBERNATES: Which = Which::Rest(Rest::Hibernate);

const ALL: [Scene; 53] = [
    ("shut", BATTERY, Sheet::First, "no-idle blocked"),
    ("main", BATTERY, Sheet::First, "no-idle blocked"),
    (
        "hours",
        BATTERY,
        Sheet::First,
        "charge=74 flow=-6100 mode=balanced past=-8:41,-6.5:88;-3.5:87,-2:100,-1.5:100,0:74",
    ),
    (
        "charging",
        BATTERY,
        Sheet::First,
        "charge=80 plugged flow=0 limits=70-80 mode=balanced past=-9:72,-7:39;-4:38,-1.7:80,0:80",
    ),
    (
        "filling",
        BATTERY,
        Sheet::First,
        "charge=57 plugged flow=27300 limits=70-80 mode=balanced \
         past=-9:83,-6.4:44;-2.2:43,-0.6:29,0:57",
    ),
    (
        "slow",
        BATTERY,
        Sheet::First,
        "charge=24 plugged flow=10800 mode=balanced past=-7:91,-5:62;-2.6:62,-0.4:16,0:24",
    ),
    (
        "weak",
        BATTERY,
        Sheet::First,
        "charge=46 plugged flow=-8200 mode=balanced past=-6:97,-4:81;-2.4:80,-1:62,0:46",
    ),
    (
        "estimating",
        BATTERY,
        Sheet::First,
        "charge=80 flow=-19400 estimating limits=70-80 past=-7:66,-5:33;-2.7:32,-0.5:80,0:80",
    ),
    (
        "low",
        BATTERY,
        Sheet::First,
        "charge=14 flow=-9100 mode=saver:balanced low=18:saver critical=7:keep reserve=3:60 \
         past=-9:92,-6:55;-4:55,-1.6:30,0:14",
    ),
    ("care", BATTERY, Sheet::Levels, ""),
    ("careedit", BATTERY, Sheet::Levels, "limits=70-80"),
    (
        "pending",
        BATTERY,
        Sheet::Levels,
        "charge=84 plugged flow=0 limits=80-88 past=-6:40,-2:84,0:84",
    ),
    (
        "refused",
        BATTERY,
        Sheet::Levels,
        "charge=84 plugged flow=0 limits=80-88 past=-6:40,-2:84,0:84",
    ),
    (
        "differs",
        BATTERY,
        Sheet::Levels,
        "charge=74 plugged flow=0 limits=70-80 keeps=65-75 past=-6:40,-2:74,0:74",
    ),
    (
        "calibrating",
        BATTERY,
        Sheet::Levels,
        "charge=37 plugged flow=-14600 limits=70-80 calibrates mode=balanced \
         past=-6:62,-3:80,0:37",
    ),
    (
        "confirmcal",
        BATTERY,
        Sheet::Levels,
        "charge=80 plugged flow=0 limits=70-80 past=-4:38,-1.7:80,0:80",
    ),
    ("confirmhib", BATTERY, Sheet::Levels, "reserve=4:60:off"),
    ("energy", BATTERY, Sheet::Used, ""),
    ("health", BATTERY, Sheet::Health, ""),
    (
        "twohealth",
        BATTERY,
        Sheet::Health,
        "two=24100/26000/19800/26000",
    ),
    (
        "modelow",
        BALANCED,
        Sheet::First,
        "charge=17 flow=-9100 mode=balanced:performance past=-6:88,-3:70;-2:70,0:17",
    ),
    ("mode", PERFORMANCE, Sheet::First, ""),
    ("limited", PERFORMANCE, Sheet::First, "hot"),
    (
        "paused",
        PERFORMANCE,
        Sheet::First,
        "charge=17 flow=-21000 waits past=-6:88,-3:70;-2:70,0:17",
    ),
    ("power", SUSPENDS, Sheet::First, ""),
    (
        "ac",
        SUSPENDS,
        Sheet::First,
        "charge=61 plugged flow=27300 limits=70-80 lid=both idle=15+105/45+0 past=-3:20,0:61",
    ),
    ("lidonly", SUSPENDS, Sheet::First, "lid=both idle=0+30/0+90"),
    (
        "critical",
        HIBERNATES,
        Sheet::First,
        "charge=4 flow=-8700 mode=saver:balanced counts=42 past=-6:80,-3:41;-2:40,0:4",
    ),
    ("blocked", SUSPENDS, Sheet::First, "blocked"),
    ("nosleep", SUSPENDS, Sheet::First, "no-idle"),
    ("unsure", SUSPENDS, Sheet::First, ""),
    ("two", BATTERY, Sheet::Levels, "two=24100/26000/19800/26000"),
    (
        "twohistory",
        BATTERY,
        Sheet::First,
        "two=24100/26000/19800/26000",
    ),
    (
        "once",
        BATTERY,
        Sheet::Levels,
        "charge=85 plugged flow=24600 limits=70-80 once mode=balanced past=-3:52,0:85",
    ),
    (
        "full",
        BATTERY,
        Sheet::First,
        "charge=100 plugged flow=0 mode=balanced past=-6:81,-4:47;-2.5:46,-0.5:100,0:100",
    ),
    (
        "waiting",
        BATTERY,
        Sheet::First,
        "charge=73 plugged flow=0 limits=70-80 mode=balanced past=-6:95,-4:88;-1.5:86,0:73",
    ),
    ("unsupported", BATTERY, Sheet::Levels, "no-limits"),
    (
        "stale",
        BATTERY,
        Sheet::First,
        "charge=8 flow=-8700 mode=saver:balanced read=9 past=-7:92,-5:70;-3:69,-0.15:8",
    ),
    ("nohistory", BATTERY, Sheet::First, "past="),
    ("noenergy", BATTERY, Sheet::Used, "no-energy"),
    ("adding", BATTERY, Sheet::Used, "adding"),
    (
        "held",
        BALANCED,
        Sheet::First,
        "mode=balanced held=performance",
    ),
    ("nomode", PERFORMANCE, Sheet::First, "no-modes"),
    (
        "switchfailed",
        BALANCED,
        Sheet::First,
        "charge=17 flow=-18200 stuck past=-6:88,-3:70;-2:70,0:17",
    ),
    (
        "nohib",
        SUSPENDS,
        Sheet::First,
        "no-hibernating reserve=4:60:off idle=20+0",
    ),
    ("rights", HIBERNATES, Sheet::First, "asks"),
    ("timersfailed", SUSPENDS, Sheet::First, ""),
    (
        "nobattery",
        SUSPENDS,
        Sheet::First,
        "no-battery idle=20+40/45+75",
    ),
    ("prefs", BATTERY, Sheet::First, "no-idle"),
    ("messages", BATTERY, Sheet::First, ""),
    ("refreshing", BATTERY, Sheet::First, ""),
    ("nomatch", BATTERY, Sheet::First, ""),
    ("down", BATTERY, Sheet::First, ""),
];

/// The names of the states, in the order the design tells them.
pub const SCENES: [&str; 53] = {
    let mut names = [""; 53];
    let mut at = 0;
    while at < 53 {
        names[at] = ALL[at].0;
        at += 1;
    }
    names
};

macro_rules! week {
    ($more:literal) => {
        concat!(
            "past=-198:90,-190:22,-187:88,-177:15,-174:80,-161:20,-158:100,-146:30;",
            "-131:28,-127:85,-115:18,-111:95,-99:35,-95:80,-85:12,-81:100,-67:25;",
            "-52:24,-48:90,-36:20,-33:75,-22:15,-18:96,-9:40,-6:88,0:68 ",
            $more
        )
    };
}
const WEEK: &str = week!("minutes");
const WEEK_OF_SECONDS: &str = week!("seconds=20");

/// What the design does not have.
const OTHERS: [Scene; 18] = [
    ("stopwrong", BATTERY, Sheet::Levels, "limits=70-80"),
    (
        "hibernatebare",
        HIBERNATES,
        Sheet::First,
        "no-battery idle=20+40/45+75",
    ),
    (
        "manyapps",
        BATTERY,
        Sheet::Used,
        "week=431000/98000/71000/64000/52000/31000/27000/21000/17000/13000/9000/7000/5000/\
         4000/3000/2000",
    ),
    ("blockedlong", SUSPENDS, Sheet::First, "blocked=long"),
    (
        "waybends",
        BATTERY,
        Sheet::First,
        "charge=57 plugged flow=27300 bends mode=balanced \
         past=-9:83,-6.4:44;-2.2:43,-0.6:29,0:57",
    ),
    ("waysaves", BATTERY, Sheet::First, "bends"),
    ("pastunknown", BATTERY, Sheet::First, "no-history"),
    ("strongestunknown", BATTERY, Sheet::First, "no-strongest"),
    // Seven days in use as the daemon keeps them: a point each minute of the last day, and
    // one each quarter of an hour before it.
    ("pastweek", BATTERY, Sheet::First, WEEK),
    // The same, its last six hours.
    ("pastminutes", BATTERY, Sheet::First, WEEK),
    // A point each twenty seconds, which is too many.
    ("pastthinned", BATTERY, Sheet::First, WEEK_OF_SECONDS),
    (
        "overdue",
        BATTERY,
        Sheet::First,
        "charge=1 flow=-60000 read=1",
    ),
    ("levelunknown", BATTERY, Sheet::Levels, "no-reserve"),
    ("nopacks", BATTERY, Sheet::Health, "no-packs"),
    ("nopacklevels", BATTERY, Sheet::Levels, "no-packs"),
    (
        "threepacks",
        BATTERY,
        Sheet::Health,
        "two=24100/26000/19800/26000 two=24100/26000/19800/26000",
    ),
    ("timesunknown", SUSPENDS, Sheet::First, "no-times"),
    ("pluggedfailed", SUSPENDS, Sheet::First, "idle=20+40/15+45"),
];

/// The names of those.
pub const MORE: [&str; OTHERS.len()] = {
    let mut names = [""; OTHERS.len()];
    let mut at = 0;
    while at < OTHERS.len() {
        names[at] = OTHERS[at].0;
        at += 1;
    }
    names
};

/// Opens one of [`SCENES`] or of [`MORE`].
///
/// # Panics
///
/// If there is no such state.
pub fn open(scene: &str, instead: Instead, cx: &mut App) -> Entity<View> {
    cx.new(|cx| build(scene, instead, cx))
}

fn found(scene: &str) -> Scene {
    let mut all = ALL.into_iter().chain(OTHERS);
    let found = all.find(|it| it.0 == scene);
    found.unwrap_or_else(|| panic!("no state {scene}"))
}

/// The computer of a scene. `instead` can have others for it, as `scene main`.
fn daemon(scene: &str, instead: &Instead) -> Pretend {
    let (_, _, _, own) = found(scene);
    let words = Words::new(instead.clone());
    let mut all = Pretend::afternoon();
    let other = instead.get(&format!("scene {scene}"));
    all.with(other.map_or(own, String::as_str));
    all.rename(&|text| words.say(text));
    all
}

fn build(scene: &str, instead: Instead, cx: &mut Context<View>) -> View {
    let mut source = daemon(scene, &instead);
    let words = Words::new(instead.clone());
    // Each picture is of a moment before the next answer.
    source.mute = true;
    let told = source.told();
    let news = |ask| [source.past(ask), source.used(ask, Period::Week)];
    let news = [news(0), news(0)].concat();
    let later = news.clone();
    let mut view = crate::battery(Box::new(source), instead, cx);
    if scene == "down" {
        crate::tell(&mut view, News::Down, cx);
        view.act(Act::Fold(false), cx);
        return view;
    }
    crate::tell(&mut view, told, cx);
    give(&mut view, news, cx);
    if scene == "shut" {
        return view;
    }
    view.act(Act::Fold(false), cx);
    let (_, row, page, _) = found(scene);
    if view.panel().model.row != row {
        view.choose(row_id(row), cx);
    }
    if page != Sheet::First {
        view.act(Act::Tab(tab_of(page)), cx);
        give(&mut view, later, cx);
    }
    goes_on(&mut view, scene, &words, cx);
    view
}

/// Answers what the panel has asked by itself.
fn give(view: &mut View, news: Vec<News>, cx: &mut Context<View>) {
    for news in news {
        let model = &view.panel().model;
        let kind = match &news {
            News::Past { .. } | News::Answer { .. } => battery_core::model::Kind::Past,
            _ => battery_core::model::Kind::Used,
        };
        let Some(errand) = model.errand(kind) else {
            continue;
        };
        let ask = errand.ask.number;
        let news = match news {
            News::Past { points, .. } => News::Past { ask, points },
            News::Used { used, .. } => News::Used { ask, used },
            News::Answer { reply, .. } => News::Answer { ask, reply },
            other => other,
        };
        crate::tell(view, news, cx);
    }
}

/// What the owner has done to get there.
fn goes_on(view: &mut View, scene: &str, words: &Words, cx: &mut Context<View>) {
    // The two numbers that are asked for.
    let own = if scene.ends_with("failed") {
        "10 and 35"
    } else {
        "70 and 80"
    };
    let own: Vec<u32> = (words.say(own).split(" and "))
        .filter_map(|it| it.parse().ok())
        .collect();
    match scene {
        "careedit" => {
            view.act(Act::Edit(LIMITS, true), cx);
            let panel = view.panel_mut();
            let resume = panel.model.line_at(Line::Resume).unwrap_or(0);
            panel.model.hold_line(Line::Resume);
            panel.model.drag_line(resume - 5);
            redraw(view, cx);
        }
        "stopwrong" => {
            view.act(Act::Edit(LIMITS, true), cx);
            let model = &mut view.panel_mut().model;
            model.hold_line(Line::Stop);
            model.type_anew();
            for digit in [6, 0] {
                model.key(Key::Digit(digit), false);
            }
            redraw(view, cx);
        }
        "manyapps" => {
            view.act(Act::Edit(APPS, true), cx);
            view.panel_mut().model.key(Key::End, false);
            redraw(view, cx);
        }
        "pending" => wish(view, Wish::Limits(own[0], own[1]), cx),
        "refused" => {
            wish(view, Wish::Limits(own[0], own[1]), cx);
            answer(view, Reply::Refused, cx);
        }
        "unsure" => {
            wish(view, Wish::Rest(Rest::Suspend), cx);
            answer(view, Reply::Unknown, cx);
        }
        "timersfailed" | "pluggedfailed" => {
            let times = view.panel().model.times();
            if let Some(mut times) = times {
                let wanted = Span {
                    suspend: own[0],
                    more: own[1],
                };
                if scene == "timersfailed" {
                    times.battery = wanted;
                } else {
                    times.plugged = wanted;
                }
                wish(view, Wish::Idle(times), cx);
                answer(view, Reply::Refused, cx);
            }
        }
        "refreshing" => wish(view, Wish::Read, cx),
        "confirmcal" => view.act(Act::Go(Goto::State(CALIBRATE)), cx),
        "confirmhib" => view.act(Act::Go(Goto::State(RESERVE)), cx),
        "ac" => view.act(Act::Edit(PLUGGED, false), cx),
        "pastweek" | "pastthinned" => {
            view.panel_mut().model.look_back(Range::Week);
            redraw(view, cx);
        }
        "nomatch" => view.look_for(&words.say("harbour"), cx),
        "prefs" => view.act(Act::Settings(None), cx),
        "messages" => {
            for (minute, tone, text) in [
                (741, Tone::Ok, "Protected: 70 to 80%"),
                (812, Tone::Ok, "Levels are saved"),
                (858, Tone::Warn, "Low battery · Balanced on"),
                (861, Tone::Why, "Plug in first"),
                (914, Tone::Err, "Suspend was refused"),
            ] {
                let text = words.say(text);
                view.panel_mut().notes.push(Note { minute, tone, text });
            }
            view.act(Act::Settings(Some(MESSAGES)), cx);
        }
        _ => {}
    }
}

fn act(view: &mut View, acts: Vec<Act>, cx: &mut Context<View>) {
    for act in acts {
        view.act(act, cx);
    }
}

fn redraw(view: &mut View, cx: &mut Context<View>) {
    let acts = view.panel_mut().redrawn();
    act(view, acts, cx);
}

fn wish(view: &mut View, wish: Wish, cx: &mut Context<View>) {
    let acts = view.panel_mut().wish(wish);
    act(view, acts, cx);
}

/// The daemon's answer to what was asked last.
fn answer(view: &mut View, reply: Reply, cx: &mut Context<View>) {
    let ask = view.panel().model.last;
    crate::tell(view, News::Answer { ask, reply }, cx);
}
