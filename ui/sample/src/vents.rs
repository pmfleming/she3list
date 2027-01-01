//! A panel without a list: two fans and their curve.

use frame::Looks;
use frame::looks::{Block, CommandLook, FieldLook, HeadLook, Line, ListLook, PageLook};
use frame::parts::*;
use frame::words::{Instead, Words};
use gpui::{
    AnyElement, App, Bounds, InteractiveElement as _, IntoElement as _, ParentElement as _,
    PathBuilder, Pixels, Styled as _, canvas, div, point, px,
};
use kit::because;
use kit::declare::{Described, Kind, Reports};
use kit::head::Tile;
use kit::page::Gauge;
use kit::reason::Reason;
use kit::seam::{Part, Reporter, Spot};
use kit::status::Tone;
use kit::theme::{TextStyled as _, palette};
use kit::tokens::{Hue, TextSpec, text};
use kit::{Art, Icon, Sign};
use kit_core::core::engine::Engine;
use kit_core::core::field::{Control, Field, Layout, Value, Zone};
use kit_core::core::ids::{CommandId, FieldId, Label, OptionId, StateId};
use kit_core::core::input::{Act, Effect, Key};
use kit_core::core::say::{Tone as Says, spoken};
use kit_core::core::view::{Bar, Goto, Homes, Look, Panel, Place, Shape, StateFacts, View};
use kit_core::desk::Host;
use kit_core::desk::words::{self, Texts, letters, string};

use crate::ids::*;

/// Where the curve has its points, in degrees.
const DEGREES: [i64; 5] = [30, 45, 60, 75, 90];
/// The picture of the curve in its own units, and how wide it is drawn.
const WIDE: f32 = 410.;
const HIGH: f32 = 214.;
const DRAWN: f32 = 383.;

/// The panel's record.
pub struct Vents {
    words: Words,
    /// The speed at each of [`DEGREES`], in percent.
    curve: [i64; 5],
}

/// Where a point of the curve lies in the picture.
fn at(degrees: f32, speed: f32) -> (f32, f32) {
    (
        34. + (degrees - 25.) / 70. * 366.,
        184. - speed / 100. * 160.,
    )
}

fn read(value: &str) -> [i64; 5] {
    let mut parts = value.split(',').map(|part| part.parse().unwrap_or(0));
    std::array::from_fn(|_| parts.next().unwrap_or(0))
}

fn write(curve: &[i64; 5]) -> String {
    curve.map(|speed| speed.to_string()).join(",")
}

impl Texts for Vents {
    fn text(&self, label: Label) -> String {
        self.words.text(label)
    }
    fn title(&self) -> String {
        self.words.say("Vents")
    }
}

impl Vents {
    /// The panel as it begins. `instead` has other words for its own.
    pub fn new(instead: Instead) -> Self {
        let words = Words::new(instead);
        let usual = [20, 30, 50, 70, 100];
        let names = ["speed 1", "speed 2", "speed 3", "speed 4", "speed 5"];
        Self {
            curve: std::array::from_fn(|at| words.number(names[at], usual[at])),
            words,
        }
    }

    /// The panel's fixed facts.
    pub fn facts(&mut self) -> Panel {
        let states = [SOLO, LOG].map(|id| StateFacts {
            id,
            settings: false,
            service: false,
            laid_over: None,
            alone: false,
            stay: false,
            any: false,
            in_search: false,
        });
        Panel {
            states: states.into(),
            nothing: None,
            refresh: None,
            log: Some(LOG),
            log_tab: None,
            only: None,
            ranked: false,
            single: false,
            stays: false,
            hides: false,
            retry: 'r' as u32,
        }
    }

    /// Moves a point; the others give way, so that the curve never falls.
    fn set(&mut self, curve: &mut [i64; 5], held: usize, speed: i64) {
        let speed = ((speed + 2).div_euclid(5) * 5).clamp(0, 100);
        for (at, value) in curve.iter_mut().enumerate() {
            *value = match at.cmp(&held) {
                std::cmp::Ordering::Less => (*value).min(speed),
                std::cmp::Ordering::Equal => speed,
                std::cmp::Ordering::Greater => (*value).max(speed),
            };
        }
    }

    fn moved(
        &mut self,
        engine: &Engine,
        speed: impl Fn(&[i64; 5], usize) -> i64,
        held: Option<usize>,
    ) -> Vec<Act> {
        let Some((value, part)) = drawn(engine) else {
            return Vec::new();
        };
        let held = held.unwrap_or(part);
        let mut curve = value;
        let speed = speed(&curve, held);
        self.set(&mut curve, held, speed);
        vec![
            Act::KeyUsed,
            Act::Hold(CURVE, held as u32),
            Act::Put(CURVE, Value::Own(letters(&write(&curve)))),
        ]
    }
}

/// The curve as it stands on the page, and the point that is held.
fn drawn(engine: &Engine) -> Option<([i64; 5], usize)> {
    let view = engine.view();
    let field = view.fields.get(view.any_field(CURVE)?)?;
    match &field.control {
        Control::Own { value, held, .. } => Some((read(&string(value)), *held as usize)),
        _ => None,
    }
}

impl Host for Vents {
    fn draw(&mut self, state: StateId) -> View {
        let curve = self.curve;
        let w = &mut self.words;
        let zone = Zone::Page;
        let log = state == LOG;
        let says = if log {
            "3 lines today"
        } else {
            "The core has 51°, the fans run at 34%"
        };
        let mut view = View {
            shape: Shape::Alone,
            has_page: false,
            search: None,
            rows: Vec::new(),
            selected: None,
            no_selection: true,
            fields: Vec::new(),
            commands: Vec::new(),
            tabs: Vec::new(),
            open_tab: None,
            question: None,
            countdown: None,
            bar: Bar {
                says: w.label(says),
                at_rest: true,
                tone: Says::Plain,
                holds: false,
                runs: false,
                told: false,
                look: Look {
                    asleep: true,
                    why: Some(w.why(because!("The fans are read all the time"))),
                    goto: None,
                },
                own_keys: log,
            },
            context: None,
            homes: Homes {
                after_settings: None,
                after_nothing: None,
            },
            start_on: None,
        };
        if log {
            let key = kit_core::core::view::Chord::Esc;
            let back = command(w, NO, key, Place::Bar, "back")
                .to(Goto::Back)
                .on_esc();
            let all = command(w, LOG_ALL, alt('l'), Place::Page, "What all panels said");
            let done = w.label("What all panels said is open");
            view.commands = vec![back, all.done(done)];
            return view;
        }
        let boosted = w.label("Full speed for 5 minutes");
        let (runs, still) = (w.label("The fans run"), w.label("Still up to 60°"));
        let (let_run, usual) = (
            w.label("Let them run"),
            w.label("The curve is as it was built"),
        );
        view.commands = vec![
            command(w, BOOST, alt('b'), Place::Page, "Full speed for 5 minutes")
                .main()
                .done(boosted),
            command(w, MUTE, alt('u'), Place::Page, "Make them still")
                .holds(let_run, runs)
                .done(still),
            command(w, UNDO, alt('t'), Place::Page, "As it was built").done(usual),
        ];
        let said = format!("{}%", curve.map(|speed| speed.to_string()).join(", "));
        let own = Control::Own {
            value: letters(&write(&curve)),
            held: 2,
            up_down: true,
            left_right: true,
            said: Some(w.keep(said)),
        };
        let modes = pick(w, &["Still", "Free", "Full"], 1, Layout::Line);
        view.fields = vec![
            field(w, CURVE, "Curve", zone, own).help(w, "How fast it turns at each heat"),
            field(w, MODE, "Drive", zone, modes).help(w, "Still keeps it at half"),
            field(w, STOP, "Rest below", zone, number(35, 20, 50, 1))
                .unit(w, "°")
                .help(w, "The fans stand still below this")
                .rule(w, "It takes 20 to 50°"),
            field(w, ALARM, "Ring at 90°", zone, switch(true))
                .help(w, "Rings when the core is hot"),
        ];
        view
    }

    fn hear(&mut self, engine: &Engine, effect: &Effect) -> Vec<Act> {
        match effect {
            Effect::Save(CURVE, Value::Own(value)) => self.curve = read(&string(value)),
            Effect::Command { id: UNDO, .. } => {
                self.curve = [20, 30, 50, 70, 100];
                let value = Value::Own(letters(&write(&self.curve)));
                return vec![Act::Set(CURVE, value)];
            }
            Effect::OwnKey {
                field: CURVE, key, ..
            } => {
                let held = drawn(engine).map_or(0, |(_, held)| held);
                let hold = |held: usize| vec![Act::KeyUsed, Act::Hold(CURVE, held as u32)];
                return match key {
                    Key::Left => hold(held.saturating_sub(1)),
                    Key::Right => hold((held + 1).min(4)),
                    Key::Up => self.moved(engine, |it, held| it[held] + 5, None),
                    Key::Down => self.moved(engine, |it, held| it[held] - 5, None),
                    _ => Vec::new(),
                };
            }
            Effect::Dragged {
                field: CURVE,
                grip,
                first,
            } => {
                let scale = WIDE / grip.point.width.max(1) as f32;
                let (x, y) = (grip.point.x as f32 * scale, grip.y as f32 * scale);
                let near = |degrees: &i64| (at(*degrees as f32, 0.).0 - x).abs();
                let nearest =
                    (0..5).min_by(|a, b| near(&DEGREES[*a]).total_cmp(&near(&DEGREES[*b])));
                let held = if *first { nearest } else { None };
                let speed = ((184. - y) / 160. * 100.) as i64;
                return self.moved(engine, |_, _| speed, held);
            }
            _ => {}
        }
        Vec::new()
    }
}

impl Looks for Vents {
    fn reason(&self, why: Label) -> Option<Reason> {
        self.words.reason(why)
    }

    fn field(&self, id: FieldId) -> FieldLook {
        match id {
            CURVE => FieldLook {
                height: HIGH * DRAWN / WIDE,
                ..Sign::Gauge.into()
            },
            MODE => Sign::Gauge.into(),
            STOP => Sign::Moon.into(),
            _ => Sign::Bell.into(),
        }
    }

    fn option(&self, field: FieldId, option: OptionId) -> Option<Icon> {
        match (field, option.0) {
            (MODE, 0) => Some(Sign::Leaf.into()),
            (MODE, 2) => Some(Sign::Bolt.into()),
            _ => None,
        }
    }

    fn command(&self, id: CommandId) -> CommandLook {
        match id {
            BOOST => Sign::Boost.into(),
            MUTE => Sign::Mute.into(),
            UNDO => Sign::Undo.into(),
            _ => Sign::LinesTo.into(),
        }
    }

    fn list(&self, _: &Engine) -> ListLook {
        ListLook::None
    }

    fn page(&self, engine: &Engine) -> PageLook {
        let w = &self.words;
        let log = engine.state() == LOG;
        let (state, dot) = if log {
            ("What was said", None)
        } else {
            ("They mind themselves", Some(Tone::Ok))
        };
        let head = Some(HeadLook {
            tile: Tile::Icon(Art::Fan.into(), Hue::Sand),
            name: w.show("Vents"),
            state: Some((w.show(state), dot)),
        });
        if log {
            let said = [
                (Tone::Ok, Sign::Check, "11:15", "On the curve again at 72°"),
                (Tone::Warn, Sign::Warn, "11:12", "Core at 92°, full speed"),
                (Tone::Plain, Sign::Leaf, "07:40", "Still up to 60°"),
            ];
            let lines = said.map(|(tone, sign, time, text)| Line::Log {
                sign,
                tone,
                time: w.show(time),
                text: w.show(text),
            });
            let blocks = vec![Block::Card(lines.into()), Block::Shelf(vec![LOG_ALL])];
            return PageLook { head, blocks };
        }
        let share = w.number("fan share", 34) as f32 / 100.;
        let gauge = |name: &str, turns, usual| Gauge {
            share: Some(share),
            art: Art::Blades,
            value: w.number(turns, usual).to_string().into(),
            name: Some(w.fill("{} · rpm", &[&w.say(name)]).into()),
            hue: Hue::Sand,
        };
        let gauges = vec![
            gauge("Core", "core turns", 1180),
            gauge("Hull", "hull turns", 760),
        ];
        PageLook {
            head,
            blocks: vec![
                Block::Gauges(gauges),
                Block::Card(vec![Line::Field(CURVE)]),
                Block::Card([MODE, STOP, ALARM].map(Line::Field).into()),
            ],
        }
    }

    // Its field always applies.
    fn own(
        &self,
        engine: &Engine,
        field: &Field,
        asleep: Option<Reason>,
        reporter: &Reporter,
        cx: &App,
    ) -> AnyElement {
        let kind = Kind::Picture {
            name: self.words.text(field.name).into(),
            value: Some(words::value(self, &spoken(field)).into()),
        };
        let said = Described::new(kind)
            .asleep(asleep)
            .reports(Reports::Press(Part::Field(CURVE.0, Spot::Whole)))
            .with_picture(CURVE.0);
        curve(&self.words, engine, &said, reporter, cx)
    }
}

/// The curve in its picture. A drawing for this sample only: the kit has no charts
/// yet.
fn curve(
    words: &Words,
    engine: &Engine,
    said: &Described,
    reporter: &Reporter,
    cx: &App,
) -> AnyElement {
    let Some((curve, held)) = drawn(engine) else {
        return gpui::Empty.into_any_element();
    };
    let colours = palette(cx);
    let hue = Hue::Sand.rgba();
    let heat = words.number("heat", 51) as f32;
    let now = (heat, speed_at(&curve, heat));
    let labels = labels(words, engine, (&curve, held), heat, cx);
    let picture = canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, (), window, _| {
            let scale = f32::from(bounds.size.width) / WIDE;
            let place = |(x, y): (f32, f32)| bounds.origin + point(px(x * scale), px(y * scale));
            let points: Vec<_> = DEGREES
                .iter()
                .zip(curve)
                .map(|(degrees, speed)| at(*degrees as f32, speed as f32))
                .collect();
            let ends = [(34., points[0].1), (400., points[4].1)];
            let line = || {
                std::iter::once(ends[0])
                    .chain(points.iter().copied())
                    .chain(std::iter::once(ends[1]))
            };
            for speed in [0., 50., 100.] {
                let y = at(25., speed).1;
                let mut path = PathBuilder::stroke(px(1.));
                path.move_to(place((34., y)));
                path.line_to(place((400., y)));
                if let Ok(path) = path.build() {
                    window.paint_path(path, colours.control);
                }
            }
            let mut ground = PathBuilder::fill();
            ground.move_to(place((34., 184.)));
            line().for_each(|it| ground.line_to(place(it)));
            ground.line_to(place((400., 184.)));
            ground.close();
            if let Ok(path) = ground.build() {
                window.paint_path(path, hue.opacity(0.18));
            }
            let mut path = PathBuilder::stroke(px(3. * scale));
            path.move_to(place(ends[0]));
            line().skip(1).for_each(|it| path.line_to(place(it)));
            if let Ok(path) = path.build() {
                window.paint_path(path, hue);
            }
            let (x, y) = at(now.0, now.1);
            for step in 0..24 {
                let top = 19. + step as f32 * 7.;
                let dot = Bounds::from_corners(place((x - 1., top)), place((x + 1., top + 2.)));
                window.paint_quad(gpui::fill(dot, colours.ink_soft));
            }
            let dot = Bounds::from_corners(place((x - 5., y - 5.)), place((x + 5., y + 5.)));
            window.paint_quad(gpui::fill(dot, colours.ink).corner_radii(px(5.)));
            for (at, (x, y)) in points.iter().enumerate() {
                let (half, ink) = if at == held {
                    (1.5, colours.accent_over)
                } else {
                    (0.5, colours.ink)
                };
                // The rim cuts the mark out of the line under it.
                for (rim, ink) in [(3., colours.tile), (0., ink)] {
                    let mark = Bounds::from_corners(
                        place((x - half - rim, y - 11.5 - rim)),
                        place((x + half + rim, y + 11.5 + rim)),
                    );
                    window.paint_quad(gpui::fill(mark, ink).corner_radii(px(half + rim)));
                }
            }
        },
    )
    .size_full();
    let shape = div()
        .id("curve")
        .relative()
        .size_full()
        .child(picture)
        .children(labels)
        .child(said.track(reporter));
    said.put_on(shape, Some(reporter)).into_any_element()
}

/// The speed that the curve has at `heat`.
fn speed_at(curve: &[i64; 5], heat: f32) -> f32 {
    let speed = |at: usize| curve[at] as f32;
    let above = DEGREES.iter().position(|it| *it as f32 >= heat);
    match above {
        None => speed(4),
        Some(0) => speed(0),
        Some(at) => {
            let (from, to) = (DEGREES[at - 1] as f32, DEGREES[at] as f32);
            speed(at - 1) + (speed(at) - speed(at - 1)) * (heat - from) / (to - from)
        }
    }
}

/// The figures around the curve, and the speed at the point that is held.
fn labels(
    words: &Words,
    engine: &Engine,
    (curve, held): (&[i64; 5], usize),
    heat: f32,
    cx: &App,
) -> Vec<gpui::Div> {
    let colours = palette(cx);
    let scale = DRAWN / WIDE;
    // Around the middle of `x`, its line of writing at `y`.
    let label = |x: f32, y: f32, ink, text: String| {
        let (width, line) = (60., 14.);
        div()
            .absolute()
            .left(px(x * scale - width / 2.))
            .top(px(y * scale - 11.))
            .w(px(width))
            .text(TextSpec {
                size: px(11. * scale),
                line: px(line),
                ..text::STATUS
            })
            .text_center()
            .text_color(ink)
            .child(text)
    };
    let edited = engine.edit().is_some() && engine.marked().is_some_and(|it| it.id == CURVE);
    let mut labels: Vec<_> = [(0, 21.), (100, 14.)]
        .into_iter()
        .map(|(speed, x)| (x, at(0., speed as f32).1 + 4., speed.to_string()))
        .chain(
            DEGREES
                .into_iter()
                .enumerate()
                .filter_map(|(nth, degrees)| {
                    let shown = edited || nth == 0 || nth == 4;
                    shown.then(|| (at(degrees as f32, 0.).0, 208., format!("{degrees}°")))
                }),
        )
        .map(|(x, y, text)| label(x, y, colours.ink_soft, text))
        .collect();
    let now = words.fill("now {}°", &[&heat.to_string()]);
    labels.push(label(at(heat, 0.).0, 13., colours.ink, now));
    let (x, y) = at(DEGREES[held] as f32, curve[held] as f32);
    let top = if y < 60. { y + 16. } else { y - 38. };
    let pill = div()
        .absolute()
        .left(px((x - 21.) * scale))
        .top(px(top * scale))
        .w(px(42. * scale))
        .h(px(22. * scale))
        .rounded_full()
        .bg(colours.accent_over)
        .text(TextSpec {
            size: px(11. * scale),
            line: px(22. * scale),
            ..text::STATUS
        })
        .font_weight(gpui::FontWeight(650.))
        .text_center()
        .text_color(colours.on_accent)
        .child(format!("{}%", curve[held]));
    labels.push(pill);
    labels
}
