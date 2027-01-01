//! Batteries and pasts for the tests, all of them made up.

#![allow(dead_code)]

use battery_core::clock::{HOUR, MINUTE};
use battery_core::model::{Model, Page, Row};
use battery_core::news::Turn;
use battery_core::past::{Range, Spot};
use battery_core::seam::*;
use battery_core::text::Text;

/// Wednesday, the third of June 2026, 09:20 UTC.
pub const START: i64 = 20_607 * 24 * HOUR + 9 * HOUR + 20 * MINUTE;

pub fn text(words: &str) -> Text {
    words.chars().map(u32::from).collect()
}

/// So many milliseconds after the start.
pub fn after(ms: u64) -> Now {
    Now {
        ms: 1_000_000 + ms,
        utc: START + ms as i64,
        offset: 120,
    }
}

pub fn start() -> Now {
    after(0)
}

pub fn pack(id: u32) -> Pack {
    Pack {
        id: PackId(id),
        key: text(&format!("BAT{id}")),
        maker: text("Northlight Cell"),
        serial: text("0000"),
        energy: Some(34_000),
        full: Some(50_000),
        new: Some(60_000),
        cycles: Some(120),
        limits: Some(Limits {
            on: false,
            resume: 70,
            stop: 80,
            holds: None,
        }),
        once: false,
        paused: false,
        may_pause: true,
        may_calibrate: true,
        calibrates: None,
    }
}

pub fn levels() -> Levels {
    Levels {
        low: Level {
            on: true,
            at: 20,
            does: Does::Use(Mode::Balanced),
        },
        critical: Level {
            on: true,
            at: 10,
            does: Does::Use(Mode::Saver),
        },
        full: true,
    }
}

/// On battery, 68%, empty in 170 minutes.
pub fn battery() -> Battery {
    Battery {
        percent: 68,
        plugged: false,
        flow: Some(-12_000),
        strongest: Some(43_000),
        outlook: Outlook::Ends {
            target: 0,
            seconds: 170 * 60,
        },
        way: Vec::new(),
        read: START,
        newest: START,
        packs: vec![pack(0)],
        levels: levels(),
    }
}

pub fn modes() -> Modes {
    Modes {
        on: Mode::Performance,
        picked: Mode::Performance,
        follows: true,
        stuck: false,
        limited: None,
        held: None,
        tunes: Tunes {
            adaptive: Some(true),
            trickle: Some(false),
            screen: Some(false),
            graphics: None,
        },
    }
}

pub fn sleep() -> Sleep {
    Sleep {
        suspend: Can::Yes,
        hibernate: Can::Yes,
        awake: false,
        block: None,
        doing: None,
        password: false,
        reserve: Some(Reserve {
            on: true,
            at: 4,
            warn: 60,
        }),
        counts: None,
        spared: false,
    }
}

pub fn idle() -> Idle {
    let span = Span {
        suspend: 30,
        more: 30,
    };
    Idle {
        same: true,
        battery: span,
        plugged: span,
        lid: Lid::Suspend,
    }
}

pub fn told() -> Told {
    Told {
        battery: Some(battery()),
        modes: Some(modes()),
        sleep: sleep(),
        idle: Some(idle()),
        dozes: true,
    }
}

/// The same with a battery that is something else.
pub fn told_with(change: impl FnOnce(&mut Battery)) -> Told {
    let mut told = told();
    change(told.battery.as_mut().unwrap());
    told
}

/// Plugged in, protected and at 75%.
pub fn plugged() -> Told {
    told_with(|b| {
        b.plugged = true;
        b.percent = 75;
        b.flow = Some(0);
        b.outlook = Outlook::Nothing;
        b.packs[0].limits.as_mut().unwrap().on = true;
    })
}

/// A point so many minutes before the start.
pub fn point(minutes: i64, percent: u32, flow: i64) -> Point {
    Point {
        at: START - minutes * MINUTE,
        used: 1_000 * HOUR - minutes * MINUTE,
        percent,
        flow: Some(flow),
        follows: true,
    }
}

/// A panel that has heard this and is open.
pub fn panel_of(told: Told) -> Model {
    let mut m = Model::new(Range::Hours, Period::Week);
    let turn = m.hear(start(), News::Told(told));
    for ask in turn.asks {
        assert_eq!(ask.want, Want::Past);
        let points = vec![point(60, 74, -12_000), point(30, 71, -12_000)];
        let news = News::Past {
            ask: ask.number,
            points,
        };
        m.hear(start(), news);
    }
    m.open(start());
    m
}

pub fn panel() -> Model {
    panel_of(told())
}

/// The number of the only request.
pub fn number(turn: &Turn) -> u32 {
    let [ask] = &turn.asks[..] else {
        panic!("one request, not {:?}", turn.asks);
    };
    ask.number
}

pub fn want(turn: &Turn) -> Want {
    let [ask] = &turn.asks[..] else {
        panic!("one request, not {:?}", turn.asks);
    };
    ask.want
}

pub fn answer(ask: u32, reply: Reply) -> News {
    News::Answer { ask, reply }
}

/// What the daemon tells once it has done what was asked.
pub fn done(told: &mut Told, want: &Want) {
    let pack_of = |told: &mut Told, id: PackId, change: &dyn Fn(&mut Pack)| {
        if let Some(battery) = &mut told.battery {
            battery
                .packs
                .iter_mut()
                .filter(|p| p.id == id)
                .for_each(change);
        }
    };
    match want {
        Want::Protect(id, on) => pack_of(told, *id, &|p| {
            if let Some(limits) = &mut p.limits {
                limits.on = *on;
            }
        }),
        Want::Limits(id, resume, stop) => pack_of(told, *id, &|p| {
            if let Some(limits) = &mut p.limits {
                (limits.resume, limits.stop, limits.holds) = (*resume, *stop, None);
            }
        }),
        Want::Once(id) => pack_of(told, *id, &|p| p.once = true),
        Want::Pause(id, on) => pack_of(told, *id, &|p| p.paused = *on),
        Want::Calibrate(id, on) => pack_of(told, *id, &|p| {
            p.calibrates = on.then_some(Phase::Draining);
        }),
        Want::Mode(mode) => {
            if let Some(modes) = &mut told.modes {
                (modes.on, modes.picked, modes.stuck) = (*mode, *mode, false);
            }
        }
        Want::Follow => {
            let zone = told.battery.as_ref().map(|b| {
                let (low, critical) = (b.levels.low, b.levels.critical);
                if b.plugged || b.percent > low.at {
                    Does::Keep
                } else {
                    let level = if b.percent <= critical.at {
                        critical
                    } else {
                        low
                    };
                    if level.on { level.does } else { Does::Keep }
                }
            });
            if let Some(modes) = &mut told.modes {
                (modes.follows, modes.stuck) = (true, false);
                modes.on = match zone {
                    Some(Does::Use(mode)) => mode,
                    _ => modes.picked,
                };
            }
        }
        Want::Tune(tune, on) => {
            if let Some(modes) = &mut told.modes {
                let place = match tune {
                    Tune::Adaptive => &mut modes.tunes.adaptive,
                    Tune::Trickle => &mut modes.tunes.trickle,
                    Tune::Screen => &mut modes.tunes.screen,
                    Tune::Graphics => &mut modes.tunes.graphics,
                };
                *place = Some(*on);
            }
        }
        Want::Levels(levels) => {
            if let Some(battery) = &mut told.battery {
                battery.levels = *levels;
            }
        }
        Want::Reserve(reserve) => told.sleep.reserve = Some(*reserve),
        Want::Idle(idle) => told.idle = Some(*idle),
        Want::Awake(on) => told.sleep.awake = *on,
        Want::Spare => (told.sleep.counts, told.sleep.spared) = (None, true),
        Want::Rest(_) | Want::Read | Want::Past | Want::Used(_) => {}
    }
}

/// Every row with every tab that it has.
pub fn everywhere(m: &Model) -> Vec<(Row, Page)> {
    let mut all = Vec::new();
    for row in m.rows() {
        for page in [Page::First, Page::Levels, Page::Used, Page::Health] {
            let mut there = m.clone();
            there.turn_to(m.now, row, page);
            if there.has_page(page) {
                all.push((row, page));
            }
        }
    }
    all
}

/// How long ago a spot is. What comes is not ago.
pub fn ago_of(spot: &Spot) -> i64 {
    match spot {
        Spot::Point { ago, .. } | Spot::Off { ago, .. } => *ago,
        Spot::Ahead(_) => 0,
    }
}
