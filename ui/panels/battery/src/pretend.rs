//! A made-up daemon: it holds a battery, modes and idle times, answers what the panel
//! asks for, and lets time pass. The gallery, the tests and the shell stand on it until
//! the real ones are connected.
//!
//! All of it is invented: the battery, its maker, its past, and the applications.

use battery_core::charge::STILL;
use battery_core::clock::{DAY, HOUR, MINUTE};
use battery_core::seam::{
    App, Ask, Battery, Bend, Block, Can, Does, Hold, Idle, Level, Levels, Lid, Limits, Mode, Modes,
    News, Outlook, Pack, PackId, Period, Phase, Point, Reply, Reserve, Rest, Sleep, Span, Sure,
    Told, Tune, Tunes, Used, Want,
};
use kit_core::desk::words::letters;

use crate::source::Source;

/// How long the made-up daemon takes, in milliseconds: to read, to save, to set the
/// battery, to switch the mode, and to come back from sleep.
const READS: u64 = 300;
const SAVES: u64 = 500;
const SETS: u64 = 1200;
const SWITCHES: u64 = 700;
const SLEEPS: u64 = 1500;
/// It reads the battery so often.
const EVERY: u64 = 60_000;
/// How much a charger gives, and a computer takes, in milliwatts.
const GIVES: i64 = 31_000;
const TAKES: i64 = -12_400;
/// The strongest flow it has ever had.
const STRONGEST: i64 = 43_800;
/// Ten past four on a Tuesday in March, one hour ahead of UTC.
const BEGINS: i64 = 1_773_760_200_000;
const AHEAD: i32 = 60;

/// What it was like before: hours from now and charges. A line is one time in use; the
/// flow follows from how the charge changes.
const PAST: [&[(f64, f64)]; 9] = [
    &[(-150., 71.), (-147., 34.), (-145.5, 88.), (-143., 57.)],
    &[(-126., 57.), (-124., 26.), (-121., 100.), (-119., 74.)],
    &[(-101., 73.), (-98., 41.), (-96.4, 90.), (-94.8, 90.)],
    &[(-77., 89.), (-73., 31.), (-71., 82.), (-69.5, 63.)],
    &[(-54., 62.), (-52., 29.), (-49., 97.), (-46., 55.)],
    &[(-30., 54.), (-28., 22.), (-25.5, 92.), (-22., 48.)],
    &[(-9.6, 47.), (-8.2, 24.), (-7.1, 61.)],
    &[(-6., 60.), (-4.9, 35.), (-3.6, 93.), (-3.1, 93.)],
    &[(-2.3, 92.), (-1.4, 81.), (-0.7, 74.), (0., 68.)],
];

/// What it has yet to do.
enum Work {
    /// Answer this.
    Answer(Ask),
    /// Read the battery again.
    Look,
    /// Wake up.
    Wake,
}

/// The made-up daemon.
pub struct Pretend {
    pub(crate) told: Told,
    pub(crate) points: Vec<Point>,
    /// It cannot read its history.
    pub(crate) forgets: bool,
    pub(crate) used: [Used; 2],
    works: Vec<(u64, Work)>,
    /// It takes requests and never answers.
    pub(crate) mute: bool,
    /// The clock on the wall when the panel's own clock was 0.
    pub(crate) began: i64,
    /// It foretells more than the end: how fast the charge will change on the way.
    bends: bool,
    /// When it hibernates, while it counts.
    counts: Option<u64>,
    /// The panel's clock when the battery was read last.
    looked: u64,
}

/// A battery of the made-up computer.
fn pack(id: u32, key: &str, (full, new): (i64, i64)) -> Pack {
    Pack {
        id: PackId(id),
        key: letters(key),
        maker: letters(&format!("Northlight NL-{}", 52 + id)),
        serial: letters(&format!("{:04}", 4100 + id * 27)),
        energy: Some(full * 68 / 100),
        full: Some(full),
        new: Some(new),
        cycles: Some(212 - id * 31),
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

/// The energy of a few applications nobody has.
fn used(total: i64, sure: Sure, apps: &[(&str, i64)]) -> Used {
    let app = |(name, energy): &(&str, i64)| App {
        name: letters(name),
        energy: *energy,
    };
    Used::Apps {
        total,
        sure,
        apps: apps.iter().map(app).collect(),
    }
}

/// The points of the time in use, from its corners: one each quarter of an hour.
pub(crate) fn walked(runs: &[Vec<(f64, f64)>], full: i64) -> Vec<Vec<(f64, f64, i64)>> {
    let mut all = Vec::new();
    for run in runs {
        let mut points: Vec<(f64, f64, i64)> = Vec::new();
        for two in run.windows(2) {
            let ((a, p), (b, q)) = (two[0], two[1]);
            let count = ((b - a) / 0.25).round().max(1.) as usize;
            let flow = ((q - p) / 100. * full as f64 / (b - a)).round() as i64;
            let from = usize::from(!points.is_empty());
            points.extend((from..=count).map(|n| {
                let part = n as f64 / count as f64;
                (a + (b - a) * part, p + (q - p) * part, flow)
            }));
        }
        all.push(points);
    }
    all
}

/// The same as the daemon tells it: what was off has no width.
pub(crate) fn told_points(runs: &[Vec<(f64, f64, i64)>], now: i64) -> Vec<Point> {
    let hours = |at: f64| (at * HOUR as f64).round() as i64;
    let mut used = 0;
    let mut all: Vec<Point> = Vec::new();
    for run in runs {
        let mut before: Option<i64> = None;
        for (at, percent, flow) in run {
            let at = now + hours(*at);
            used += before.map_or(0, |before| at - before);
            all.push(Point {
                at,
                used,
                percent: percent.round() as u32,
                flow: Some(*flow),
                follows: before.is_some(),
            });
            before = Some(at);
        }
    }
    all
}

/// More points between these, one each `every` milliseconds of the last `long` in use. The
/// flow is never the same for long, and neither is it here.
fn finer(points: &[Point], every: i64, long: i64) -> Vec<Point> {
    let begins = points.last().map_or(0, |it| it.used - long);
    let mut all: Vec<Point> = points.iter().take(1).copied().collect();
    for two in points.windows(2) {
        let (from, to) = (two[0], two[1]);
        let long = to.used - from.used;
        let count = if to.follows && to.used > begins {
            (long / every).max(1)
        } else {
            1
        };
        let between = |a: i64, b: i64, n: i64| a + (b - a) * n / count;
        all.extend((1..count).map(|n| {
            let used = between(from.used, to.used, n);
            let turns = (used / every) as f64;
            let more = 1. + 0.3 * (turns * 0.61).sin() + 0.25 * (turns * 0.17).sin();
            Point {
                at: between(from.at, to.at, n),
                used,
                percent: between(from.percent.into(), to.percent.into(), n) as u32,
                flow: to.flow.map(|flow| (flow as f64 * more) as i64),
                follows: true,
            }
        }));
        all.push(to);
    }
    all
}

/// The way to this charge if a per cent takes so many seconds, but more on the last fifth
/// before it is full, where a battery takes less, and below the low level, where the mode
/// saves. A point for each per cent.
fn bent(from: u32, target: u32, each: f64) -> (Outlook, Vec<Bend>) {
    let mut seconds = 0.;
    let mut way = Vec::new();
    let mut percent = from;
    while percent != target {
        let slower = if target > from {
            1. + f64::from(percent.saturating_sub(80)) / 5.
        } else if percent > 20 {
            1.
        } else {
            1.8
        };
        seconds += each * slower;
        percent = if target > from {
            percent + 1
        } else {
            percent - 1
        };
        way.push(Bend {
            seconds: seconds as u32,
            percent,
        });
    }
    way.pop();
    let seconds = seconds as u32;
    (Outlook::Ends { target, seconds }, way)
}

impl Pretend {
    /// An ordinary afternoon on battery.
    pub fn afternoon() -> Self {
        let level = |at, does| Level { on: true, at, does };
        let battery = Battery {
            percent: 68,
            plugged: false,
            flow: Some(TAKES),
            strongest: Some(STRONGEST),
            outlook: Outlook::Nothing,
            way: Vec::new(),
            read: BEGINS,
            newest: BEGINS,
            packs: vec![pack(0, "BAT0", (52_300, 57_000))],
            levels: Levels {
                low: level(20, Does::Use(Mode::Balanced)),
                critical: level(10, Does::Use(Mode::Saver)),
                full: true,
            },
        };
        let span = Span {
            suspend: 20,
            more: 40,
        };
        let week = [
            ("Paper Boat", 214_300),
            ("Lantern", 131_800),
            ("Tidewater", 60_200),
            ("Kite Mail", 24_900),
            ("Orchard", 17_400),
            ("Slate Notes", 9_100),
        ];
        let charge = [
            ("Lantern", 5_260),
            ("Paper Boat", 3_940),
            ("Tidewater", 1_710),
            ("Orchard", 480),
            ("Kite Mail", 320),
        ];
        let past = PAST.map(<[_]>::to_vec);
        let mut all = Self {
            told: Told {
                battery: Some(battery),
                modes: Some(Modes {
                    on: Mode::Performance,
                    picked: Mode::Performance,
                    follows: true,
                    stuck: false,
                    limited: None,
                    held: None,
                    tunes: Tunes {
                        adaptive: Some(true),
                        trickle: Some(false),
                        screen: Some(true),
                        graphics: Some(false),
                    },
                }),
                sleep: Sleep {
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
                },
                idle: Some(Idle {
                    same: true,
                    battery: span,
                    plugged: span,
                    lid: Lid::Suspend,
                }),
                dozes: true,
            },
            forgets: false,
            points: told_points(&walked(&past, 52_300), BEGINS),
            used: [
                used(12_140, Sure::Medium, &charge),
                used(468_500, Sure::High, &week),
            ],
            works: Vec::new(),
            mute: false,
            began: BEGINS,
            bends: false,
            counts: None,
            looked: 0,
        };
        all.foretell();
        all
    }

    /// Its battery.
    pub(crate) fn battery(&mut self) -> &mut Battery {
        let battery = self.told.battery.as_mut();
        battery.expect("the made-up computer has a battery")
    }

    /// Everything it knows.
    pub fn told(&self) -> News {
        News::Told(self.told.clone())
    }

    /// The history that the panel would get.
    pub(crate) fn past(&self, ask: u32) -> News {
        if self.forgets {
            let reply = Reply::Unknown;
            return News::Answer { ask, reply };
        }
        News::Past {
            ask,
            points: self.points.clone(),
        }
    }

    pub(crate) fn used(&self, ask: u32, period: Period) -> News {
        let used = &self.used[usize::from(period == Period::Week)];
        News::Used {
            ask,
            used: used.clone(),
        }
    }

    /// Where charging stops now.
    fn goal(battery: &Battery) -> u32 {
        match battery.packs.first() {
            Some(pack) if !pack.once && pack.calibrates.is_none() => match pack.limits {
                Some(limits) if limits.on => limits.stop,
                _ => 100,
            },
            _ => 100,
        }
    }

    /// Works out the end from the charge and the flow.
    pub(crate) fn foretell(&mut self) {
        let Some(battery) = &mut self.told.battery else {
            return;
        };
        let full: i64 = battery.packs.iter().filter_map(|it| it.full).sum();
        let flow = battery.flow.unwrap_or(0);
        let to = if flow > 0 { Self::goal(battery) } else { 0 };
        let by = i64::from(to) - i64::from(battery.percent);
        let seconds = match flow {
            _ if flow.abs() < STILL => None,
            // Milliwatt hours over milliwatts, in seconds.
            _ => Some(by * full / 100 * 3600 / flow).filter(|it| *it > 0),
        };
        let calibrates = battery.packs.iter().any(|it| it.calibrates.is_some());
        battery.outlook = match seconds {
            Some(seconds) if !calibrates => Outlook::Ends {
                target: to,
                seconds: seconds as u32,
            },
            _ => Outlook::Nothing,
        };
        battery.way = Vec::new();
        if let (true, Outlook::Ends { target, .. }) = (self.bends, battery.outlook) {
            let each = 36 * full / flow.abs().max(1);
            (battery.outlook, battery.way) = bent(battery.percent, target, each as f64);
        }
    }

    /// The flow that follows from what is set.
    fn settle(&mut self) {
        let Some(battery) = &mut self.told.battery else {
            return;
        };
        let goal = Self::goal(battery);
        let Some(pack) = battery.packs.first() else {
            return;
        };
        let resume = match pack.limits {
            Some(limits) if goal != 100 => limits.resume,
            _ => 100,
        };
        let charging = battery.flow.unwrap_or(0) > 0;
        let below = battery.percent < resume || (charging && battery.percent < goal);
        battery.flow = Some(match pack.calibrates {
            _ if !battery.plugged => battery.flow.unwrap_or(TAKES).min(-STILL),
            Some(Phase::Draining) => TAKES,
            _ if pack.paused => 0,
            _ if below => GIVES,
            _ => 0,
        });
        self.foretell();
    }

    /// Reads the battery: what has flowed since the last time is in it or out of it.
    fn look(&mut self, now: u64) {
        let hours = (now - self.looked) as f64 / HOUR as f64;
        self.looked = now;
        let utc = self.utc(now);
        let Some(battery) = &mut self.told.battery else {
            return;
        };
        battery.read = utc;
        let count = battery.packs.len() as f64;
        let by = battery.flow.unwrap_or(0) as f64 * hours / count;
        let (mut all, mut held) = (0, 0);
        for pack in &mut battery.packs {
            let full = pack.full.unwrap_or(0);
            let energy = pack.energy.unwrap_or(0) + by.round() as i64;
            pack.energy = Some(energy.clamp(0, full));
            all += full;
            held += energy.clamp(0, full);
        }
        if all > 0 {
            let percent = (held * 100 + all / 2) / all;
            battery.percent = percent.clamp(0, 100) as u32;
        }
        self.settle();
        self.guard(now);
    }

    /// Begins to count, or stops it.
    fn guard(&mut self, now: u64) {
        let Some(battery) = &self.told.battery else {
            return;
        };
        let sleep = &mut self.told.sleep;
        let Some(reserve) = sleep.reserve else {
            return;
        };
        let low = battery.percent <= reserve.at && !battery.plugged;
        if !low {
            sleep.spared = false;
        }
        let counts = low && reserve.on && !sleep.spared && sleep.hibernate != Can::No;
        match (counts, self.counts) {
            (true, None) => self.count(now, reserve.warn),
            (false, Some(_)) => {
                self.counts = None;
                self.told.sleep.counts = None;
            }
            _ => {}
        }
    }

    /// Counts from now on.
    pub(crate) fn count(&mut self, now: u64, seconds: u32) {
        self.counts = Some(now + u64::from(seconds) * 1000);
        self.told.sleep.counts = Some(seconds);
    }

    fn level(&self) -> Option<Level> {
        let battery = self.told.battery.as_ref().filter(|it| !it.plugged)?;
        let levels = battery.levels;
        let mut both = [levels.critical, levels.low].into_iter();
        both.find(|it| it.on && battery.percent <= it.at)
    }

    /// The mode that the levels want.
    fn switch(&mut self) {
        let level = self.level();
        if let Some(modes) = &mut self.told.modes
            && modes.follows
        {
            modes.on = match level.map(|it| it.does) {
                Some(Does::Use(mode)) => mode,
                _ => modes.picked,
            };
        }
    }

    fn pack(&mut self, id: PackId) -> Option<&mut Pack> {
        let packs = &mut self.told.battery.as_mut()?.packs;
        packs.iter_mut().find(|it| it.id == id)
    }

    /// Does what is asked. `None` for something that is not here.
    fn obey(&mut self, want: Want, now: u64) -> Option<()> {
        match want {
            Want::Protect(id, on) => self.pack(id)?.limits.as_mut()?.on = on,
            Want::Limits(id, resume, stop) => {
                let limits = self.pack(id)?.limits.as_mut()?;
                (limits.resume, limits.stop) = (resume, stop);
                limits.holds = None;
            }
            Want::Once(id) => self.pack(id)?.once = true,
            Want::Pause(id, on) => self.pack(id)?.paused = on,
            Want::Calibrate(id, on) => {
                self.pack(id)?.calibrates = on.then_some(Phase::Draining);
            }
            Want::Mode(mode) => {
                let low = self.level().is_some();
                let modes = self.told.modes.as_mut()?;
                (modes.on, modes.picked, modes.stuck) = (mode, mode, false);
                modes.follows = !low;
            }
            Want::Follow => {
                self.told.modes.as_mut()?.follows = true;
                self.switch();
            }
            Want::Tune(tune, on) => {
                let tunes = &mut self.told.modes.as_mut()?.tunes;
                *match tune {
                    Tune::Adaptive => &mut tunes.adaptive,
                    Tune::Trickle => &mut tunes.trickle,
                    Tune::Screen => &mut tunes.screen,
                    Tune::Graphics => &mut tunes.graphics,
                } = Some(on);
            }
            Want::Levels(levels) => {
                self.told.battery.as_mut()?.levels = levels;
                self.switch();
            }
            Want::Reserve(reserve) => {
                self.told.sleep.reserve = Some(reserve);
                self.told.sleep.spared = false;
                self.guard(now);
            }
            Want::Idle(idle) => {
                self.told.dozes.then_some(())?;
                self.told.idle = Some(idle);
            }
            Want::Rest(rest) => {
                self.told.sleep.doing = Some(rest);
                self.works.push((now + SLEEPS, Work::Wake));
            }
            Want::Awake(on) => self.told.sleep.awake = on,
            Want::Spare => {
                self.counts = None;
                self.told.sleep.counts = None;
                self.told.sleep.spared = true;
            }
            Want::Read | Want::Past | Want::Used(_) => {}
        }
        Some(())
    }

    fn answer(&mut self, ask: Ask, now: u64) -> Vec<News> {
        let number = ask.number;
        match ask.want {
            Want::Past => return vec![self.past(number)],
            Want::Used(period) => return vec![self.used(number, period)],
            Want::Read => self.look(now),
            want => {
                if self.obey(want, now).is_none() {
                    let reply = Reply::Refused;
                    return vec![News::Answer { ask: number, reply }];
                }
                if matches!(
                    want,
                    Want::Protect(..)
                        | Want::Limits(..)
                        | Want::Once(_)
                        | Want::Pause(..)
                        | Want::Calibrate(..)
                ) {
                    self.settle();
                }
            }
        }
        let reply = Reply::Done;
        vec![self.told(), News::Answer { ask: number, reply }]
    }

    fn work(&mut self, work: &Work, now: u64) -> Vec<News> {
        match work {
            Work::Answer(ask) => return self.answer(*ask, now),
            Work::Look => {
                self.look(now);
                self.switch();
                self.works.push((now + EVERY, Work::Look));
            }
            Work::Wake => self.told.sleep.doing = None,
        }
        vec![self.told()]
    }

    /// From now on it reads the battery each minute.
    #[must_use]
    pub fn alive(mut self) -> Self {
        self.works.push((EVERY, Work::Look));
        self
    }
}

impl Source for Pretend {
    fn ask(&mut self, now: u64, ask: Ask) {
        if self.mute {
            return;
        }
        let takes = match ask.want {
            Want::Read | Want::Past | Want::Used(_) => READS,
            Want::Mode(_) | Want::Follow => SWITCHES,
            Want::Rest(_) | Want::Spare | Want::Awake(_) => READS,
            Want::Protect(..)
            | Want::Limits(..)
            | Want::Once(_)
            | Want::Pause(..)
            | Want::Calibrate(..) => SETS,
            _ => SAVES,
        };
        self.works.push((now + takes, Work::Answer(ask)));
    }

    fn utc(&self, now: u64) -> i64 {
        self.began + now as i64
    }

    fn offset(&self, _: u64) -> i32 {
        AHEAD
    }

    fn due(&self) -> Option<u64> {
        let works = self.works.iter().map(|(due, _)| *due);
        works.chain(self.counts).min()
    }

    fn pass(&mut self, now: u64) -> Vec<News> {
        let works = std::mem::take(&mut self.works);
        let (due, later): (Vec<_>, Vec<_>) = works.into_iter().partition(|(due, _)| *due <= now);
        self.works = later;
        let mut news = Vec::new();
        for (_, work) in &due {
            news.extend(self.work(work, now));
        }
        if self.counts.is_some_and(|end| end <= now) {
            // It hibernates, and is awake again after a while, plugged in.
            self.counts = None;
            self.told.sleep.counts = Some(0);
            self.told.sleep.doing = Some(Rest::Hibernate);
            news.push(self.told());
            self.told.sleep.counts = None;
            self.told.sleep.spared = true;
            self.works.push((now + SLEEPS, Work::Wake));
        }
        news
    }
}

// ---- What a scene changes ----

fn mode(name: &str) -> Mode {
    match name {
        "saver" => Mode::Saver,
        "balanced" => Mode::Balanced,
        "performance" => Mode::Performance,
        _ => panic!("no mode {name}"),
    }
}

fn numbers<T: std::str::FromStr>(text: &str, by: char) -> Vec<T> {
    let number = |it: &str| {
        let number = it.parse::<T>();
        number.unwrap_or_else(|_| panic!("no number: {it}"))
    };
    text.split(by).map(number).collect()
}

/// "24:balanced", "24:keep", "24:keep:off"
fn level(text: &str) -> Level {
    let mut parts = text.split(':');
    let at = numbers(parts.next().unwrap_or_default(), ' ')[0];
    let does = match parts.next() {
        None | Some("keep") => Does::Keep,
        Some(name) => Does::Use(mode(name)),
    };
    let on = parts.next() != Some("off");
    Level { on, at, does }
}

/// "30+60": it suspends after 30 minutes, and hibernates an hour after that.
fn span(text: &str) -> Span {
    let both: Vec<u32> = numbers(text, '+');
    Span {
        suspend: both[0],
        more: both[1],
    }
}

/// "70-80"
fn two(text: &str) -> (u32, u32) {
    let both: Vec<u32> = numbers(text, '-');
    (both[0], both[1])
}

/// The corners of the history: "-3:90,-1:80;0:70,…". A third number is the flow.
fn runs(text: &str, full: i64) -> Vec<Vec<(f64, f64, i64)>> {
    let runs = text.split(';').map(|run| {
        let points = run.split(',').map(|it| numbers::<f64>(it, ':'));
        points.collect::<Vec<_>>()
    });
    let runs: Vec<Vec<Vec<f64>>> = runs.collect();
    if runs.iter().flatten().all(|it| it.len() == 3) {
        let exact = |it: &Vec<f64>| (it[0], it[1], it[2] as i64);
        return runs
            .iter()
            .map(|run| run.iter().map(exact).collect())
            .collect();
    }
    let corners = |run: &Vec<Vec<f64>>| run.iter().map(|it| (it[0], it[1])).collect();
    walked(&runs.iter().map(corners).collect::<Vec<_>>(), full)
}

impl Pretend {
    /// Changes what these words say: `charge=54 plugged flow=-7400`. A word that is not
    /// known is a mistake in the scene.
    ///
    /// # Panics
    ///
    /// If there is one.
    pub(crate) fn with(&mut self, all: &str) {
        let mut minutes = 0;
        for word in all.split_whitespace() {
            let (name, value) = word.split_once('=').unwrap_or((word, ""));
            if self.with_battery(name, value) || self.with_rest(name, value) {
                continue;
            }
            match name {
                "began" => self.began = numbers(value, ' ')[0],
                "bends" => self.bends = true,
                "read" => minutes = numbers(value, ' ')[0],
                _ => panic!("a scene has no {word}"),
            }
        }
        let began = self.began;
        if let Some(battery) = &mut self.told.battery {
            battery.newest = self.points.last().map_or(0, |it| it.at);
            let estimating = battery.outlook == Outlook::Estimating;
            battery.read = began;
            if let Some(strongest) = &mut battery.strongest {
                let flows = self.points.iter().map(|it| it.flow);
                let flows = flows.chain([battery.flow]).flatten();
                *strongest = flows.map(i64::abs).fold(*strongest, i64::max);
            }
            for pack in &mut battery.packs {
                pack.energy = pack.full.map(|it| it * i64::from(battery.percent) / 100);
            }
            if !estimating {
                self.foretell();
            }
            self.battery().read = began - minutes * MINUTE;
        }
    }

    fn with_battery(&mut self, name: &str, value: &str) -> bool {
        let began = self.began;
        let Some(battery) = &mut self.told.battery else {
            return false;
        };
        let pack = &mut battery.packs[0];
        match name {
            "charge" => battery.percent = numbers(value, ' ')[0],
            "plugged" => battery.plugged = true,
            "flow" => battery.flow = Some(numbers(value, ' ')[0]),
            "no-strongest" => battery.strongest = None,
            "estimating" => battery.outlook = Outlook::Estimating,
            "holds" => {
                let (full, new) = two(value);
                pack.full = Some(i64::from(full));
                pack.new = Some(i64::from(new));
            }
            "cycles" => pack.cycles = Some(numbers(value, ' ')[0]),
            "low" => battery.levels.low = level(value),
            "critical" => battery.levels.critical = level(value),
            "limits" => {
                let (range, on) = value.split_once(':').unwrap_or((value, "on"));
                let (resume, stop) = two(range);
                pack.limits = Some(Limits {
                    on: on == "on",
                    resume,
                    stop,
                    holds: None,
                });
            }
            "keeps" => {
                if let Some(limits) = &mut pack.limits {
                    limits.holds = Some(two(value));
                }
            }
            "no-limits" => pack.limits = None,
            // The last word about the battery: the others are about a pack.
            "no-packs" => battery.packs.clear(),
            "once" => pack.once = true,
            "paused" => pack.paused = true,
            "calibrates" => pack.calibrates = Some(Phase::Draining),
            // Full and new of both, the cycles of the second one and its limits.
            "two" => {
                let all: Vec<i64> = numbers(value, '/');
                (pack.full, pack.new) = (Some(all[0]), Some(all[1]));
                let mut other = self::pack(1, "BAT1", (all[2], all[3]));
                if let Some(cycles) = all.get(4) {
                    other.cycles = Some(*cycles as u32);
                }
                let limit = |at: usize, other| all.get(at).map_or(other, |it| *it as u32);
                other.limits = Some(Limits {
                    on: true,
                    resume: limit(5, 60),
                    stop: limit(6, 75),
                    holds: None,
                });
                battery.packs.push(other);
            }
            "past" if value.is_empty() => self.points = Vec::new(),
            // The history as the daemon keeps it: a point each minute of the last day.
            "minutes" => self.points = finer(&self.points, MINUTE, DAY),
            // Far more than it should have: a point each so many seconds of the whole week.
            "seconds" => {
                let every = numbers::<i64>(value, ' ')[0] * 1_000;
                self.points = finer(&self.points, every, 7 * DAY);
            }
            "past" => {
                let full = battery.packs.iter().filter_map(|it| it.full).sum();
                self.points = told_points(&runs(value, full), began);
            }
            _ => return false,
        }
        true
    }

    fn with_rest(&mut self, name: &str, value: &str) -> bool {
        let sleep = &mut self.told.sleep;
        let modes = self.told.modes.as_mut();
        match (name, modes) {
            ("reserve", _) => {
                let parts: Vec<_> = value.split(':').collect();
                sleep.reserve = Some(Reserve {
                    at: numbers(parts[0], ' ')[0],
                    warn: numbers(parts[1], ' ')[0],
                    on: parts.get(2) != Some(&"off"),
                });
            }
            ("mode", Some(modes)) => {
                let (on, picked) = value.split_once(':').unwrap_or((value, value));
                (modes.on, modes.picked) = (mode(on), mode(picked));
            }
            ("waits", Some(modes)) => modes.follows = false,
            ("stuck", Some(modes)) => modes.stuck = true,
            ("hot", Some(modes)) => modes.limited = Some(battery_core::seam::Cause::Hot),
            ("held", Some(modes)) => {
                modes.on = mode(value);
                modes.held = Some(Hold {
                    app: letters("Paper Boat"),
                    mode: mode(value),
                });
            }
            ("tunes", Some(modes)) => {
                let on: Vec<u8> = numbers(value, '/');
                let on = |at: usize| Some(on[at] == 1);
                modes.tunes = Tunes {
                    adaptive: on(0),
                    trickle: on(1),
                    screen: on(2),
                    graphics: on(3),
                };
            }
            ("no-modes", _) => self.told.modes = None,
            ("no-idle", _) => self.told.dozes = false,
            ("no-times", _) => self.told.idle = None,
            ("no-reserve", _) => sleep.reserve = None,
            ("no-battery", _) => self.told.battery = None,
            ("no-hibernating", _) => sleep.hibernate = Can::No,
            ("asks", _) => sleep.hibernate = Can::Asks,
            ("blocked", _) => {
                let why = match value {
                    "long" => {
                        "Playing the whole film of the lighthouse and the paper boat ".repeat(5)
                    }
                    _ => "Playing a film".into(),
                };
                sleep.block = Some(Block {
                    app: letters("Lantern"),
                    why: letters(&why),
                });
            }
            ("counts", _) => {
                let seconds = numbers(value, ' ')[0];
                self.count(0, seconds);
            }
            // "30+30", or "30+30/45+0" if they are not the same when plugged in.
            ("idle", _) => {
                let lid = self.told.idle.map_or(Lid::Suspend, |it| it.lid);
                let (battery, plugged) = value.split_once('/').unwrap_or((value, value));
                self.told.idle = Some(Idle {
                    same: !value.contains('/'),
                    battery: span(battery),
                    plugged: span(plugged),
                    lid,
                });
            }
            ("lid", _) => {
                if let Some(idle) = &mut self.told.idle {
                    idle.lid = match value {
                        "both" => Lid::Both,
                        _ => Lid::Suspend,
                    };
                }
            }
            ("adding", _) => self.used = [Used::Adding, Used::Adding],
            ("no-history", _) => self.forgets = true,
            ("no-energy", _) => self.used = [Used::Failed, Used::Failed],
            // The sum, how sure it is, and what each application has, of seven days.
            ("week", _) => {
                let all: Vec<i64> = numbers(value, '/');
                if let Used::Apps { total, apps, .. } = &mut self.used[1] {
                    *total = all[0];
                    *apps = (all.iter().skip(1).enumerate())
                        .map(|(at, energy)| App {
                            name: apps.get(at).map_or_else(
                                || letters(&format!("Program {at}")),
                                |it| it.name.clone(),
                            ),
                            energy: *energy,
                        })
                        .collect();
                }
            }
            _ => return false,
        }
        true
    }

    /// Other words for its own names.
    pub(crate) fn rename(&mut self, say: &dyn Fn(&str) -> String) {
        let new = |text: &mut Vec<u32>| {
            *text = letters(&say(&kit_core::desk::words::string(text)));
        };
        if let Some(battery) = &mut self.told.battery {
            for pack in &mut battery.packs {
                new(&mut pack.maker);
                new(&mut pack.serial);
            }
        }
        if let Some(held) = self.told.modes.as_mut().and_then(|it| it.held.as_mut()) {
            new(&mut held.app);
        }
        if let Some(block) = &mut self.told.sleep.block {
            new(&mut block.app);
            new(&mut block.why);
        }
        for used in &mut self.used {
            if let Used::Apps { apps, .. } = used {
                for app in apps {
                    new(&mut app.name);
                }
            }
        }
    }
}
