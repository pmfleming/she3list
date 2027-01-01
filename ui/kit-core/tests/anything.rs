//! What must hold on any panel at all: random but repeatable drawings that no
//! sensible panel would hand in, with few names so that they meet often, and
//! random steps on them. `KIT_RUNS` asks for more runs, `KIT_SEED` for others.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use kit_core::core::engine::{Edit, Engine, Focus};
use kit_core::core::field::*;
use kit_core::core::find::Row;
use kit_core::core::ids::*;
use kit_core::core::input::*;
use kit_core::core::memory::Carried;
use kit_core::core::ruler::{Point, Stop};
use kit_core::core::say::{Say, Tone};
use kit_core::core::text::Selection;
use kit_core::core::view::*;

/// SplitMix64.
struct R(u64);
impl R {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn p(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
    fn of<T: Copy>(&mut self, l: &[T]) -> T {
        l[self.below(l.len() as u64) as usize]
    }
    fn opt<T>(&mut self, percent: u64, f: impl FnOnce(&mut R) -> T) -> Option<T> {
        if self.p(percent) { Some(f(self)) } else { None }
    }
}
/// The states of a panel. Now and then one more is asked for.
const STATES: u64 = 4;
fn state(r: &mut R) -> StateId {
    StateId(r.below(STATES + u64::from(r.0 % 13 == 0)) as u32)
}
fn goto(r: &mut R) -> Goto {
    if r.p(20) {
        Goto::Back
    } else {
        Goto::State(state(r))
    }
}
fn label(r: &mut R) -> Label {
    Label(r.below(4) as u32)
}
fn fid(r: &mut R) -> FieldId {
    FieldId(r.below(4) as u32)
}
fn rid(r: &mut R) -> RowId {
    RowId(r.below(4) as u32)
}
fn cid(r: &mut R) -> CommandId {
    CommandId(r.below(5) as u32)
}
fn tid(r: &mut R) -> TabId {
    TabId(r.below(3) as u32)
}
fn text(r: &mut R) -> Vec<u32> {
    (0..r.below(3)).map(|_| 97 + r.below(2) as u32).collect()
}
fn sel(r: &mut R) -> Selection {
    let a = r.below(3) as usize;
    let b = a + r.below(3) as usize;
    Selection {
        start: a,
        end: b,
        backward: r.p(30),
    }
}
fn letter(r: &mut R) -> u32 {
    r.of(&[97, 98, 114, 122, 0x20, 0x30, 0x35, 0x2e, 0x2f])
}
fn chord(r: &mut R) -> Chord {
    match r.below(10) {
        0..4 => Chord::Alt(r.of(&[97, 98, 114, 122])),
        4 | 5 => Chord::Ctrl(r.of(&[97, 98])),
        6 => Chord::F(r.of(&[1, 5, 2])),
        7 => Chord::Del,
        8 => Chord::AltEnter,
        _ => Chord::None,
    }
}
fn tone(r: &mut R) -> Tone {
    r.of(&[
        Tone::Plain,
        Tone::Ok,
        Tone::Warn,
        Tone::Err,
        Tone::Busy,
        Tone::Why,
    ])
}
fn value(r: &mut R) -> Value {
    match r.below(8) {
        0 => Value::Switch(r.p(50)),
        1 => Value::Pick(r.opt(80, |r| OptionId(r.below(3) as u32))),
        2 => Value::Amount(r.below(6) as i64),
        3 => Value::Number(r.opt(80, |r| r.below(12) as i64)),
        4 => Value::Pair(r.below(6) as i64, r.below(6) as i64),
        5 => Value::Address([
            Some(r.below(300) as u32),
            Some(1),
            Some(1),
            Some(1),
            Some(8),
        ]),
        6 => Value::Words(text(r)),
        _ => Value::Own(text(r)),
    }
}
fn stops(r: &mut R) -> Vec<Stop> {
    if r.p(60) {
        vec![]
    } else {
        vec![
            Stop {
                value: 0,
                percent: 0,
            },
            Stop {
                value: 5,
                percent: 100,
            },
        ]
    }
}
fn control(r: &mut R) -> Control {
    match r.below(8) {
        0 => Control::Switch { on: r.p(50) },
        1 => Control::Pick {
            options: (0..r.below(4))
                .map(|i| Choice {
                    id: OptionId(i as u32),
                    name: label(r),
                    asleep: r.p(15),
                    why: r.opt(50, label),
                })
                .collect(),
            chosen: r.opt(70, |r| OptionId(r.below(4) as u32)),
            layout: r.of(&[Layout::Line, Layout::Grid(2), Layout::Reel]),
        },
        2 => Control::Slider {
            value: r.below(6) as i64,
            min: 0,
            max: 5,
            step: r.of(&[1, 0, 2]),
            big: 0,
            stops: stops(r),
        },
        3 => Control::Number {
            value: r.opt(80, |r| r.below(9) as i64),
            min: 0,
            max: 6,
            step: 1,
        },
        4 => Control::Pair {
            lower: 1,
            upper: 3,
            min: 0,
            max: 5,
            gap: 1,
            editing: r.of(&[End::Lower, End::Upper]),
            stops: stops(r),
        },
        5 => Control::Address {
            parts: [
                Some(1),
                r.opt(90, |r| r.below(300) as u32),
                Some(1),
                Some(1),
                Some(8),
            ],
            editing: r.below(5) as usize,
            moved_on: r.p(20),
        },
        6 => {
            let t = text(r);
            let n = t.len();
            {
                let a = r.below(n as u64 + 1) as usize;
                Control::Words {
                    text: t,
                    chosen: Selection {
                        start: a,
                        end: n,
                        backward: false,
                    },
                    note: r.p(30),
                }
            }
        }
        _ => Control::Own {
            value: text(r),
            editing: 0,
            up_down: r.p(50),
            left_right: r.p(50),
            said: None,
        },
    }
}
fn zone(r: &mut R, q: bool) -> Zone {
    if r.p(if q { 60 } else { 10 }) {
        Zone::Question
    } else if r.p(70) {
        Zone::Page
    } else {
        Zone::Tab(tid(r))
    }
}
fn field(r: &mut R, q: bool, id: FieldId) -> Field {
    Field {
        id,
        name: label(r),
        zone: zone(r, q),
        control: control(r),
        wording: Wording {
            unit: Label(0),
            zero: None,
            format: 0,
        },
        help: None,
        rule: None,
        off: r.p(8),
        why: r.opt(20, label),
        wait: r.opt(8, label),
        acts: r.p(8),
        tab_keeps: r.p(50),
        view_only: r.p(8),
        secret: r.p(8),
        first: r.p(10),
        tells: r.p(5),
        looks: r.p(5),
        invalid: r.p(8),
        mixed: r.p(8),
        saving: r.p(5),
        waits: r.p(3),
        failed: r.opt(8, failed),
        good: r.opt(5, value),
        fresh: r.p(5),
        leads_to: r.opt(8, state),
        does: None,
    }
}
fn failed(r: &mut R) -> Failed {
    Failed {
        says: None,
        wanted: r.opt(70, value),
        theirs: r.opt(50, value),
    }
}
fn command(r: &mut R, q: bool, id: CommandId) -> Command {
    Command {
        id,
        key: chord(r),
        name: label(r),
        place: match r.below(10) {
            0..3 => Place::Top,
            3 => Place::Row(rid(r)),
            4 | 5 => Place::Page,
            6 => Place::Tab(tid(r)),
            7 => Place::Bar,
            _ => {
                if q {
                    Place::Question
                } else {
                    Place::Page
                }
            }
        },
        role: match r.below(14) {
            0 | 1 => Role::Settings,
            2 => Role::Look,
            3 => Role::ClearSearch,
            4 => Role::Reveal(fid(r)),
            5 => Role::Copy,
            _ => Role::Plain,
        },
        asleep: r.p(10),
        why: r.opt(40, label),
        done: r.opt(20, label),
        done_off: r.opt(10, label),
        goto: r.opt(55, goto),
        holding: r.opt(15, |r| Holding {
            on: r.p(50),
            name_on: None,
        }),
        primary: r.p(25),
        direct: r.p(10),
        on_esc: r.p(8),
        on_space: r.p(8),
    }
}
fn row(r: &mut R, id: RowId) -> Row {
    Row {
        id,
        name: text(r),
        text: text(r),
        words: vec![],
        kinds: if r.p(50) { vec![KindId(1)] } else { vec![] },
        away: r.p(10),
        helper: r.p(10),
        allowed: !r.p(10),
        leads_to: r.opt(30, state),
        enter: r.opt(15, goto),
        heading: 0,
        place: 0,
        hidden: false,
    }
}
fn view(r: &mut R, dup: bool) -> View {
    let q = r.p(25);
    let mut ids: Vec<u32> = (0..4).collect();
    let mut take = |r: &mut R, n: u64| -> Vec<u32> {
        if dup {
            (0..n).map(|_| r.below(4) as u32).collect()
        } else {
            for i in (1..ids.len()).rev() {
                ids.swap(i, r.below(i as u64 + 1) as usize);
            }
            ids[..n as usize].to_vec()
        }
    };
    let n = r.below(4);
    let fs = take(r, n);
    let n = r.below(4);
    let cs = take(r, n);
    let n = if r.p(30) { 0 } else { r.below(4) };
    let rs = take(r, n);
    View {
        shape: match r.below(4) {
            0 | 1 => Shape::Open,
            2 => Shape::Narrow,
            _ => {
                if r.p(50) {
                    Shape::Alone
                } else {
                    Shape::Wide
                }
            }
        },
        has_page: r.p(85),
        search: r.opt(75, |r| SearchBox {
            asleep: r.p(20),
            why: r.opt(50, label),
            text: if r.p(80) { vec![] } else { text(r) },
        }),
        rows: rs.into_iter().map(|i| row(r, RowId(i))).collect(),
        selected: r.opt(60, rid),
        no_selection: r.p(15),
        fields: fs.into_iter().map(|i| field(r, q, FieldId(i))).collect(),
        commands: cs
            .into_iter()
            .map(|i| command(r, q, CommandId(i)))
            .collect(),
        tabs: (0..r.below(3))
            .map(|i| Tab {
                id: TabId(i as u32),
                name: label(r),
                key: chord(r),
                asleep: r.opt(15, label),
                tells: false,
                leads_to: r.opt(15, state),
            })
            .collect(),
        open_tab: r.opt(60, tid),
        question: if q {
            Some(Question {
                says: label(r),
                esc: goto(r),
                firm: r.opt(10, label),
            })
        } else {
            None
        },
        countdown: r.opt(if q { 60 } else { 5 }, |r| Countdown {
            seconds: r.below(4) as u32 + u32::from(r.0 % 5 == 0) * 2,
            in_bar: r.p(20),
        }),
        bar: Bar {
            says: label(r),
            at_rest: r.p(50),
            tone: tone(r),
            holds: r.p(10),
            runs: r.p(10),
            told: r.p(10),
            look: Look {
                asleep: r.p(30),
                why: None,
                goto: r.opt(30, goto),
            },
            own_keys: false,
        },
        context: r.opt(50, |r| r.below(2) as u32),
        homes: Homes {
            after_settings: r.opt(20, state),
            after_nothing: r.opt(20, state),
        },
        start_on: r.opt(8, fid),
    }
}
fn panel(r: &mut R) -> Panel {
    let settings = r.opt(60, |r| r.below(STATES) as u32);
    Panel {
        states: (0..STATES as u32)
            .map(|i| StateFacts {
                id: StateId(i),
                settings: settings == Some(i),
                service: r.p(10),
                laid_over: r.opt(8, |r| Service {
                    says: label(r),
                    tone: tone(r),
                    goto: r.opt(30, goto),
                }),
                alone: r.p(5),
                stay: r.p(10),
                any: r.p(10),
                in_search: r.p(20),
            })
            .collect(),
        nothing: r.opt(50, state),
        refresh: r.opt(30, state),
        log: r.opt(50, state),
        log_tab: r.opt(40, tid),
        only: r.opt(20, fid),
        ranked: r.p(30),
        single: r.p(30),
        stays: r.p(30),
        hides: r.p(20),
        retry: 114,
    }
}
fn act(r: &mut R) -> Act {
    match r.below(28) {
        0..3 => Act::Go(goto(r)),
        3 => Act::Show(state(r)),
        4 => Act::Say(Say::Own(label(r)), tone(r), r.opt(20, |r| r.below(3000))),
        5 => Act::Fold(r.p(50)),
        6 => Act::Put(fid(r), value(r)),
        7 => Act::Set(fid(r), value(r)),
        8 => Act::Remember(rid(r), fid(r), value(r)),
        9 | 10 => Act::Edit(fid(r), r.p(70)),
        11 => Act::Save,
        12 => Act::Invalid(fid(r), r.p(50)),
        13 => Act::Failed(fid(r), r.opt(70, failed)),
        14 => Act::EditPart(fid(r), r.below(6) as u32),
        15 => Act::Sleep(cid(r), r.p(50)),
        16 => Act::Tab(tid(r)),
        17 | 18 => Act::Settings(r.opt(50, tid)),
        19 => Act::Settle(r.opt(50, |_| Say::UpToDate), r.opt(50, label)),
        20 => {
            if r.p(50) {
                Act::Quiet
            } else {
                Act::KeyUsed
            }
        }
        21 => Act::Forget,
        22 => Act::Context(r.opt(50, |r| r.below(2) as u32)),
        23 => Act::Homes(Homes {
            after_settings: r.opt(50, state),
            after_nothing: r.opt(50, state),
        }),
        24 => Act::Rows((0..r.below(4)).map(|i| row(r, RowId(i as u32))).collect()),
        25 => Act::Follow(Box::new(view(r, false)), r.p(50)),
        26 => {
            if r.p(50) {
                Act::Keep(rid(r))
            } else {
                Act::Stay
            }
        }
        _ => {
            if r.p(70) {
                Act::Again
            } else {
                Act::Reset
            }
        }
    }
}
fn grip(r: &mut R) -> Grip {
    Grip {
        point: Point {
            x: r.below(300) as i32 - 50,
            width: 200,
        },
        y: 0,
        beyond: r.of(&[0, 0, 61]),
        picture: r.p(20),
    }
}
fn press(r: &mut R) -> Press {
    let key = match r.below(26) {
        0 | 1 => Key::Enter,
        2 | 3 => Key::Escape,
        4 | 5 => Key::Tab,
        6 => Key::Backspace,
        7 => Key::Delete,
        8 => Key::Up,
        9 | 10 => Key::Down,
        11 => Key::Left,
        12 => Key::Right,
        13 => Key::Home,
        14 => Key::End,
        15 => r.of(&[Key::PageUp, Key::Modifier, Key::Other]),
        16..19 => Key::F(r.of(&[1, 5, 2])),
        _ => Key::Char(letter(r)),
    };
    let m = r.below(10);
    Press {
        key,
        shift: m == 0,
        ctrl: m == 1 || m == 2,
        alt: (3..6).contains(&m),
        meta: m == 6,
    }
}
fn user(r: &mut R) -> Input {
    match r.below(30) {
        0..3 => Input::Press(Target::Command(cid(r))),
        3 => Input::Press(Target::Tab(tid(r))),
        4 | 5 => Input::Press(Target::Row(rid(r))),
        6..10 => {
            let s = [
                Spot::Whole,
                Spot::Less,
                Spot::More,
                Spot::Option(OptionId(r.below(3) as u32)),
                Spot::Part(r.below(6) as u32),
            ];
            Input::Press(Target::Field(fid(r), r.of(&s)))
        }
        10 => {
            if r.p(50) {
                Input::Press(Target::Leads(goto(r)))
            } else {
                Input::Press(Target::Tick(rid(r)))
            }
        }
        11 => Input::Point(r.opt(50, |r| Pointed::Field(fid(r)))),
        12 => Input::DragStart(fid(r), grip(r)),
        13 => Input::DragMove(grip(r)),
        14 => Input::DragEnd,
        15 => Input::IntoSearch,
        16 => Input::Chosen(sel(r)),
        17 => Input::Alt(r.p(50)),
        18 | 19 => {
            let t = text(r);
            Input::Search {
                folded: t.clone(),
                text: t,
                chosen: sel(r),
            }
        }
        20..=22 => Input::Typed {
            text: text(r),
            chosen: sel(r),
        },
        _ => Input::Key(press(r)),
    }
}
/// Something the user does to what is there.
fn aimed(r: &mut R, e: &Engine) -> Input {
    let v = e.view();
    if e.edit().is_some() && r.p(45) {
        return match r.below(8) {
            0..3 => Input::Typed {
                text: text(r),
                chosen: sel(r),
            },
            3 => Input::DragStart(e.field_id().unwrap_or(FieldId(0)), grip(r)),
            _ => Input::Key(Press {
                key: r.of(&[
                    Key::Up,
                    Key::Down,
                    Key::Left,
                    Key::Right,
                    Key::Char(0x35),
                    Key::Backspace,
                    Key::Enter,
                    Key::Tab,
                ]),
                shift: r.p(10),
                ctrl: false,
                alt: false,
                meta: false,
            }),
        };
    }
    let n = |r: &mut R, n: usize| r.below(n as u64) as usize;
    match r.below(12) {
        0..3 if !v.fields.is_empty() => {
            let s = [
                Spot::Whole,
                Spot::Whole,
                Spot::Less,
                Spot::More,
                Spot::Option(OptionId(r.below(3) as u32)),
                Spot::Part(r.below(6) as u32),
            ];
            Input::Press(Target::Field(v.fields[n(r, v.fields.len())].id, r.of(&s)))
        }
        3 | 4 if !v.commands.is_empty() => {
            let c = v.commands[n(r, v.commands.len())];
            if r.p(70) {
                Input::Press(Target::Command(c.id))
            } else {
                Input::Key(match c.key {
                    Chord::Alt(l) => Press {
                        key: Key::Char(l),
                        alt: true,
                        ctrl: false,
                        shift: false,
                        meta: false,
                    },
                    Chord::Ctrl(l) => Press {
                        key: Key::Char(l),
                        alt: false,
                        ctrl: true,
                        shift: false,
                        meta: false,
                    },
                    Chord::F(n) => Press {
                        key: Key::F(n),
                        alt: false,
                        ctrl: false,
                        shift: false,
                        meta: false,
                    },
                    _ => press(r),
                })
            }
        }
        5 if !v.rows.is_empty() => Input::Press(Target::Row(v.rows[n(r, v.rows.len())].id)),
        6 => Input::Key(Press {
            key: r.of(&[
                Key::F(1),
                Key::F(1),
                Key::F(5),
                Key::Enter,
                Key::Tab,
                Key::Escape,
            ]),
            alt: false,
            ctrl: false,
            shift: false,
            meta: false,
        }),
        _ => user(r),
    }
}

/// A panel's way to draw. The same state always looks the same, or never.
enum Draw {
    Fixed(Vec<View>),
    Any,
}

impl Draw {
    fn any(r: &mut R, dup: bool, fixed: bool) -> Draw {
        if fixed || r.p(30) {
            Draw::Fixed((0..=STATES).map(|_| view(r, dup)).collect())
        } else {
            Draw::Any
        }
    }

    fn draw(&self, r: &mut R, dup: bool, state: StateId) -> View {
        match self {
            Draw::Fixed(all) => all[state.0 as usize].clone(),
            Draw::Any => view(r, dup),
        }
    }
}

/// One panel with its engine.
struct Run {
    r: R,
    draw: Draw,
    /// Whether names may repeat within a drawing.
    dup: bool,
    engine: Engine,
    now: u64,
}

impl Run {
    /// None if the panel answers every drawing with another request.
    fn new(seed: u64, fixed: bool) -> Option<Run> {
        let mut r = R(seed.wrapping_mul(0x1234_5678_9abc_def1));
        let engine = Engine::new(panel(&mut r));
        let dup = r.p(25);
        let draw = Draw::any(&mut r, dup, fixed);
        let mut run = Run {
            r,
            draw,
            dup,
            engine,
            now: 0,
        };
        let first = run.draw.draw(&mut run.r, dup, StateId(0));
        let mut e = run.engine.clone();
        run.turn(&mut e, 0, Input::Drawn(Box::new(first)), true)?;
        run.engine = e;
        Some(run)
    }

    /// One input and all that follows from it. None if that does not end.
    fn turn(&mut self, e: &mut Engine, now: u64, input: Input, acts: bool) -> Option<Vec<Effect>> {
        let mut told = vec![];
        let mut next = input;
        for _ in 0..60 {
            let mut out = e.handle(now, next);
            told.append(&mut out.effects);
            next = match out.awaits {
                Awaits::Nothing => return Some(told),
                Awaits::Drawing(s) => {
                    Input::Drawn(Box::new(self.draw.draw(&mut self.r, self.dup, s)))
                }
                Awaits::Answer if acts && self.r.p(15) => Input::Act(act(&mut self.r)),
                Awaits::Answer => Input::Answered,
            };
        }
        None
    }
}

/// How many runs were asked for. A build with checks is some thirty times
/// slower than one without.
fn runs(usual: u64) -> std::ops::Range<u64> {
    let of = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok());
    let from = of("KIT_SEED").unwrap_or(0);
    from..from + of("KIT_RUNS").unwrap_or(usual)
}

/// Tries `check` on random steps of random panels. It gets the engine before
/// and after, the input, and what was told. The panel does nothing by itself
/// in the steps that are checked.
fn walk(
    usual: u64,
    check: impl Fn(&Engine, &Engine, &Input, &[Effect]) -> Result<(), String> + Sync,
) {
    let all = runs(usual);
    std::thread::scope(|s| {
        for part in 0..4 {
            let (all, check) = (all.clone(), &check);
            s.spawn(move || {
                for seed in all.filter(|n| n % 4 == part) {
                    one_run(seed, check);
                }
            });
        }
    });
}

fn one_run(seed: u64, check: &impl Fn(&Engine, &Engine, &Input, &[Effect]) -> Result<(), String>) {
    let Some(mut run) = Run::new(seed, false) else {
        return;
    };
    for step in 0..1 + run.r.below(12) {
        if run.r.p(50) {
            run.now += run.r.of(&[1, 100, 450, 600, 1000, 1500, 3000, 9000]);
        }
        let before = run.engine.clone();
        let input = match run.r.below(10) {
            0 => Input::Tick,
            1 | 2 => Input::Act(act(&mut run.r)),
            _ => aimed(&mut run.r, &before),
        };
        let checked = run.r.p(70);
        let mut after = before.clone();
        let Some(told) = run.turn(&mut after, run.now, input.clone(), !checked) else {
            return;
        };
        if checked {
            if let Err(why) = check(&before, &after, &input, &told) {
                panic!("seed {seed}, step {step}: {why}\n{input:?}\n{told:?}");
            }
        }
        run.engine = after;
    }
}

fn so(what: bool, why: &str) -> Result<(), String> {
    if what { Ok(()) } else { Err(why.into()) }
}

// ---- drafts ----

/// Every edit that waits: in hand, behind a question, the settings or the log.
/// Only the first two can be hidden behind another one in `carried`.
fn waiting(e: &Engine) -> Vec<&Carried> {
    let memory = e.memory();
    let log = memory.log.as_ref().and_then(|b| b.open.as_ref());
    let first = e.carried().into_iter().chain(e.covered());
    first.chain(&memory.settings.open).chain(log).collect()
}

/// Every changed value that nobody has saved.
fn drafts(e: &Engine) -> Vec<(FieldId, Label, Value)> {
    let mut all = vec![];
    if let (false, Some(edit), Some(place)) = (e.asks(), e.edit(), e.field_place()) {
        let f = &e.view().fields[place];
        if !f.mixed && f.control.value() != edit.before {
            all.push((f.id, f.name, f.control.value()));
        }
    }
    let kept = waiting(e).into_iter();
    for c in kept.filter(|c| c.draft != c.before && !c.mixed) {
        all.push((c.field, c.name, c.draft.clone()));
    }
    for (i, f) in e.view().fields.iter().enumerate() {
        if e.field_place() != Some(i) && f.good.is_some() && f.zone != Zone::Question {
            all.push((f.id, f.name, f.control.value()));
        }
    }
    all
}

/// Is this draft still there, or does somebody hear what became of it?
fn is_accounted(e: &Engine, told: &[Effect], id: FieldId, name: Label, draft: &Value) -> bool {
    let tells = |say: &Say| match say {
        Say::Unchanged(l) => *l == name,
        Say::Saved { after, .. } | Say::Became { after, .. } => *after == Some(name),
        _ => false,
    };
    let word = e.message();
    (e.edit().is_some() && e.field_id() == Some(id))
        || waiting(e).iter().any(|c| c.field == id)
        || e.view()
            .fields
            .iter()
            .any(|f| f.id == id && f.good.is_some() && f.control.value() == *draft)
        || told.iter().any(|t| match t {
            Effect::Save(f, _) | Effect::Invalid(f) | Effect::DraftLost(f) => *f == id,
            Effect::Changed(f, v) => *f == id && v != draft,
            _ => false,
        })
        || word.is_some_and(|w| tells(&w.say) || w.left.is_some_and(|l| l.field == id))
        || e.held_back().is_some_and(tells)
}

/// Does this input throw a draft away on purpose, or change values?
fn is_on_purpose(e: &Engine, input: &Input) -> bool {
    match input {
        Input::Key(p) => p.key == Key::Escape,
        Input::DragEnd => e.gesture().is_some_and(|g| g.away),
        Input::Act(
            Act::Put(..)
            | Act::Set(..)
            | Act::Remember(..)
            | Act::Invalid(..)
            | Act::Failed(..)
            | Act::Forget
            | Act::Context(_)
            | Act::EditPart(..)
            | Act::Reset,
        ) => true,
        _ => false,
    }
}

#[test]
fn no_draft_is_lost_in_silence() {
    walk(600_000, |before, after, input, told| {
        // A question takes over what is in hand, so it never hides what lies
        // beneath the question.
        so(
            after.covered().is_none() || after.covered() == after.carried(),
            "an edit in hand hides the one beneath the question",
        )?;
        if is_on_purpose(before, input) {
            return Ok(());
        }
        for (id, name, draft) in drafts(before) {
            so(
                is_accounted(after, told, id, name, &draft),
                &format!("the draft {draft:?} of {id:?} is gone"),
            )?;
        }
        Ok(())
    });
}

/// The field of the open edit, its value and the edit, if it is the same edit in the
/// same drawing before and after.
fn same_edit<'a>(
    before: &'a Engine,
    after: &'a Engine,
    told: &[Effect],
) -> Option<[(&'a Field, &'a Edit); 2]> {
    let begun = |t: &Effect| matches!(t, Effect::Show(_) | Effect::Editing(_));
    if told.iter().any(begun) || before.field_place() != after.field_place() {
        return None;
    }
    let of = |e: &'a Engine| Some((e.view().fields.get(e.field_place()?)?, e.edit()?));
    Some([of(before)?, of(after)?])
}

#[test]
fn whatever_changes_an_open_edit_counts_as_typing() {
    walk(200_000, |before, after, input, told| {
        let Some([(was, _), (is, edit)]) = same_edit(before, after, told) else {
            return Ok(());
        };
        so(
            edit.typed
                || was.control.value() == is.control.value()
                || matches!(input, Input::Act(Act::Set(..))),
            "the value is another one, and nobody has typed",
        )
    });
}

/// News that are laid over an open edit never touch its value, and Escape gives them.
#[test]
fn news_under_an_open_edit_are_what_escape_gives() {
    walk(600_000, |before, after, input, told| {
        let Input::Act(Act::Follow(view, _)) = input else {
            return Ok(());
        };
        let Some([(was, _), (is, edit)]) = same_edit(before, after, told) else {
            return Ok(());
        };
        let draft = is.control.value();
        so(draft == was.control.value(), "the value is another one")?;
        // A question is not drawn over.
        if is.zone == Zone::Question {
            return Ok(());
        }
        let same = |f: &&Field| f.id == is.id && f.zone != Zone::Question;
        let places = before.view().fields.iter().filter(same).count();
        let (Some(new), 1) = (view.fields.iter().rfind(same), places) else {
            return Ok(());
        };
        let saved = after.memory().value(after.owner(), is.id);
        let holds = saved.unwrap_or_else(|| new.control.value());
        // What the list shows is not saved like other values.
        so(
            edit.before == holds
                || (edit.typed && draft == holds)
                || after.panel().only == Some(is.id),
            &format!(
                "Escape gives {:?} and the field holds {holds:?}",
                edit.before
            ),
        )
    });
}

/// An open edit in which nothing was typed is never saved with another value than
/// the one its field holds, whatever the user or the panel does.
#[test]
fn nobody_saves_an_old_text_that_nobody_typed() {
    let old = std::sync::atomic::AtomicU64::new(0);
    walk(400_000, |before, _, _, _| {
        let (Some(edit), Some(place)) = (before.edit(), before.field_place()) else {
            return Ok(());
        };
        if edit.typed || before.awaits() != Awaits::Nothing {
            return Ok(());
        }
        let Some(field) = before.view().fields.get(place) else {
            return Ok(());
        };
        let holds = edit.mixed.clone().unwrap_or_else(|| edit.before.clone());
        if field.control.value() != holds {
            old.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        for input in [
            key(Key::Enter),
            key(Key::Tab),
            Input::DragEnd,
            Input::Act(Act::Save),
        ] {
            let told = before.clone().handle(0, input).effects;
            for effect in &told {
                let Effect::Save(id, value) = effect else {
                    continue;
                };
                so(
                    *id != field.id || *value == holds,
                    &format!("{value:?} was saved, and the field holds {holds:?}"),
                )?;
                so(
                    edit.mixed.is_none(),
                    "one value was saved for several, and nobody has typed",
                )?;
            }
        }
        Ok(())
    });
    assert!(old.into_inner() > 100, "no old text was ever in sight");
}

// ---- the marker ----

fn is_in_sight(e: &Engine) -> bool {
    match e.focus() {
        Focus::Search => e.search_open(),
        Focus::List => !e.asks(),
        Focus::Field => e.field_place().is_none_or(|k| e.field_seen(k)),
    }
}

#[test]
fn the_user_keeps_the_marker_in_sight() {
    walk(100_000, |before, after, input, _| {
        so(
            after.focus() != Focus::Search || (after.search_open() && !after.asks()),
            "the marker is in a search that is closed or covered",
        )?;
        let by_user = !matches!(input, Input::Act(_) | Input::Tick);
        let starts = by_user && !before.asks() && is_in_sight(before);
        so(
            !starts || after.view().start_on.is_some() || is_in_sight(after),
            "the marker is out of sight",
        )
    });
}

// ---- Escape ----

/// Escape in the list folds an open page away, or else is the shell's. What
/// waits, the search and what the bar says stay as they are.
#[test]
fn escape_in_the_list_always_leads_out() {
    let tried = std::sync::atomic::AtomicU64::new(0);
    walk(100_000, |before, _, _, _| {
        let at_rest = before.focus() == Focus::List && !before.asks();
        let covered = before.in_settings() || before.panel().log == Some(before.state());
        let own = before.view().commands.iter().any(|c| c.on_esc);
        if !at_rest || covered || own {
            return Ok(());
        }
        tried.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut e = before.clone();
        let mut handled = vec![];
        for _ in 0..2 {
            let out = e.handle(0, key(Key::Escape));
            so(out.effects.is_empty(), "Escape told something")?;
            handled.push(out.handled);
            if out.handled == Handled::ToShell {
                break;
            }
            so(
                e.is_shut() && !before.is_shut(),
                "Escape was used for nothing",
            )?;
        }
        so(handled.last() == Some(&Handled::ToShell), "Escape stays")?;
        let mut memory = before.memory().clone();
        if handled.len() == 2 {
            memory.shut = Some(true);
        }
        so(
            *e.memory() == memory
                && e.covered() == before.covered()
                && e.carried() == before.carried()
                && e.search() == before.search()
                && e.message() == before.message()
                && e.held_back() == before.held_back(),
            "Escape changed a waiting draft, the search or the bar's message",
        )
    });
    assert!(tried.into_inner() > 1000);
}

fn key(key: Key) -> Input {
    Input::Key(Press {
        key,
        shift: false,
        ctrl: false,
        alt: false,
        meta: false,
    })
}

// ---- time ----

/// Time arrives in one piece or in two: the engine and what it told are the
/// same.
#[test]
fn time_may_come_in_any_pieces() {
    let all = runs(60_000);
    for seed in all {
        let Some(mut run) = Run::new(seed, true) else {
            continue;
        };
        for step in 0..1 + run.r.below(8) {
            let first = run.now + run.r.below(4000);
            let last = match run.r.below(3) {
                0 => first + run.r.of(&[0, 450, 1000, 1600, 2000, 2600, 3000]),
                1 => first + run.r.below(6000),
                _ => {
                    let busy = run.engine.memory().busy.iter();
                    busy.map(|b| b.until).fold(first, u64::max)
                }
            };
            let (mut once, mut twice) = (run.engine.clone(), run.engine.clone());
            let whole = run.turn(&mut once, last, Input::Tick, false);
            let begun = run.turn(&mut twice, first, Input::Tick, false);
            let ended = run.turn(&mut twice, last, Input::Tick, false);
            if let (Some(whole), Some(mut begun), Some(ended)) = (whole, begun, ended) {
                begun.extend(ended);
                assert!(
                    whole == begun && once == twice,
                    "seed {seed}, step {step}: {first}, then {last}"
                );
            }
            if run.r.p(50) {
                run.now += run.r.of(&[1, 100, 450, 600, 1000, 1500, 3000]);
            }
            let input = aimed(&mut run.r, &run.engine);
            let mut next = run.engine.clone();
            if run.turn(&mut next, run.now, input, true).is_none() {
                break;
            }
            run.engine = next;
        }
    }
}
