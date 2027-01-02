//! A panel that does not exist: a list of garden things with a page. Every
//! name and value in it is made up. It plays the panel's part for the checks
//! and the property tests.
#![allow(dead_code)]

use kit_core::core::engine::{Engine, Focus};
use kit_core::core::field::*;
use kit_core::core::find::Row;
use kit_core::core::ids::*;
use kit_core::core::input::*;
use kit_core::core::ruler::{Point, Stop};
use kit_core::core::say::{Say, Tone};
use kit_core::core::text::Selection;
use kit_core::core::view::*;
use kit_core::desk::words::{Texts, letters, sentence, string};
use kit_core::desk::{Host, begin, drive};

pub const STATES: [&str; 18] = [
    "main", "shut", "prefs", "none", "ask", "form", "many", "count", "old", "fresh", "off", "down",
    "empty", "loading", "broken", "runs", "solo", "log",
];
pub const FIELDS: [&str; 20] = [
    "auto", "level", "mode", "idle", "goes", "slow", "name", "pass", "note", "span", "addr",
    "curve", "code", "label", "trust", "only", "hide", "keep", "reel", "gone",
];
pub const COMMANDS: [&str; 21] = [
    "gear", "look", "water", "dig", "pick", "sound", "bell", "hold", "power", "all", "stop",
    "clear", "yes", "no", "start", "scan", "send", "eye", "tick", "later", "news",
];
pub const TABS: [&str; 6] = ["one", "two", "info", "general", "more", "messages"];
pub const ROWS: [&str; 5] = ["fan", "lamp", "pump", "mist", "soil"];

fn place(list: &[&str], name: &str) -> u32 {
    let at = list.iter().position(|n| *n == name);
    at.unwrap_or_else(|| panic!("no {name}")) as u32
}
pub fn state(name: &str) -> StateId {
    StateId(place(&STATES, name))
}
pub fn field(name: &str) -> FieldId {
    FieldId(place(&FIELDS, name))
}
pub fn command(name: &str) -> CommandId {
    CommandId(place(&COMMANDS, name))
}
pub fn tab(name: &str) -> TabId {
    TabId(place(&TABS, name))
}
pub fn row(name: &str) -> RowId {
    RowId(place(&ROWS, name))
}

/// The panel's record.
#[derive(Clone)]
pub struct Garden {
    /// What the engine has told since this was last emptied.
    pub heard: Vec<Effect>,
    texts: Vec<String>,
    solo: bool,
    pub row: usize,
    pub off: bool,
    pub empty: bool,
    pub looking: bool,
    pub picks: Vec<u32>,
    pub gone: Vec<u32>,
    pub hide: bool,
    /// The level of the fan could not be saved.
    pub broken: bool,
    pub names: [String; 5],
    pub curve: u32,
    /// The name is being edited in "broken" only when that is opened.
    pub started: bool,
    /// Spoils a drawing in ways a panel may, for the property tests.
    pub spoil: Option<fn(&mut View, &mut Garden)>,
    pub seed: u64,
}

impl Texts for Garden {
    fn text(&self, label: Label) -> String {
        self.texts[label.0 as usize].clone()
    }
    fn title(&self) -> String {
        "Garden".into()
    }
}

const PLAIN: Wording = Wording {
    unit: Label(0),
    zero: None,
    format: 0,
};

impl Garden {
    pub fn new(solo: bool) -> Garden {
        Garden {
            heard: vec![],
            texts: vec![String::new()],
            solo,
            row: 0,
            off: false,
            empty: false,
            looking: false,
            picks: vec![],
            gone: vec![],
            hide: false,
            broken: true,
            names: ["Fan", "Lamp", "Long pump", "Mist", "Soil"].map(String::from),
            curve: 5,
            started: false,
            spoil: None,
            seed: 1,
        }
    }

    pub fn label(&mut self, text: &str) -> Label {
        let at = self.texts.iter().position(|t| t == text);
        Label(at.unwrap_or_else(|| {
            self.texts.push(text.into());
            self.texts.len() - 1
        }) as u32)
    }

    /// The text behind a label changes.
    pub fn reword(&mut self, label: Label, text: &str) {
        self.texts[label.0 as usize] = text.into();
    }

    pub fn panel(&mut self) -> Panel {
        let facts = |name: &str| StateFacts {
            id: state(name),
            settings: name == "prefs",
            service: matches!(name, "old" | "fresh"),
            laid_over: None,
            alone: matches!(name, "off" | "down"),
            stay: matches!(name, "off" | "down" | "prefs"),
            any: false,
            in_search: false,
        };
        let names: &[&str] = if self.solo {
            &["solo", "log"]
        } else {
            &STATES[..16]
        };
        let mut states: Vec<StateFacts> = names.iter().map(|n| facts(n)).collect();
        if !self.solo {
            states[9].laid_over = Some(Service {
                says: self.label("Looking around"),
                tone: Tone::Busy,
                goto: None,
            });
        }
        Panel {
            states,
            nothing: (!self.solo).then(|| state("none")),
            refresh: (!self.solo).then(|| state("fresh")),
            log: self.solo.then(|| state("log")),
            log_tab: (!self.solo).then(|| tab("messages")),
            only: Some(field("only")),
            ranked: false,
            single: false,
            stays: false,
            hides: true,
            retry: 'r' as u32,
        }
    }

    fn field(&mut self, name: &str, zone: Zone, control: Control) -> Field {
        let mut said = name.to_string();
        said[..1].make_ascii_uppercase();
        Field {
            id: field(name),
            name: self.label(&said),
            zone,
            control,
            wording: PLAIN,
            help: Some(self.label(&format!("About {name}"))),
            rule: None,
            off: false,
            why: None,
            wait: None,
            acts: false,
            tab_keeps: false,
            view_only: false,
            secret: false,
            first: false,
            tells: false,
            looks: false,
            invalid: false,
            mixed: false,
            saving: false,
            waits: false,
            failed: None,
            good: None,
            fresh: false,
            leads_to: None,
            does: None,
        }
    }

    fn pick(&mut self, names: &[&str], from: u32, layout: Layout) -> Control {
        let options = names.iter().zip(from..).map(|(n, i)| Choice {
            id: OptionId(i),
            name: self.label(n),
            asleep: false,
            why: None,
        });
        Control::Pick {
            options: options.collect(),
            chosen: Some(OptionId(from)),
            layout,
        }
    }

    fn number(value: i64, min: i64, max: i64) -> Control {
        Control::Number {
            value: Some(value),
            min,
            max,
            step: 1,
        }
    }

    fn words(text: &str, note: bool) -> Control {
        let text = letters(text);
        Control::Words {
            chosen: Selection::at(text.len()),
            text,
            note,
        }
    }

    fn page(&mut self) -> Vec<Field> {
        let (one, two) = (Zone::Tab(tab("one")), Zone::Tab(tab("two")));
        let stops = |v: &[(i64, i32)]| -> Vec<Stop> {
            let stop = |(value, percent): &(i64, i32)| Stop {
                value: *value,
                percent: *percent,
            };
            v.iter().map(stop).collect()
        };
        let mut all = vec![self.field("auto", one, Control::Switch { on: true })];
        let slider = Control::Slider {
            value: 40,
            min: 0,
            max: 100,
            step: 5,
            big: 0,
            stops: vec![],
        };
        let mut level = self.field("level", one, slider);
        level.wording.unit = self.label("%");
        level.wording.zero = Some(self.label("Never"));
        if self.broken && self.row == 0 {
            level.failed = Some(Failed {
                says: None,
                wanted: Some(Value::Amount(70)),
                theirs: None,
            });
        }
        all.push(level);
        let mode = self.pick(&["Low", "Fast", "Calm", "Deep"], 1, Layout::Line);
        all.push(self.field("mode", one, mode));
        let mut idle = self.field("idle", one, Self::number(15, 5, 60));
        idle.rule = Some(self.label("Takes 5 to 60"));
        idle.wording.unit = self.label(" min");
        all.push(idle);
        let mut goes = self.field("goes", one, Self::number(3, 0, 9));
        goes.leads_to = Some(state("count"));
        all.push(goes);
        let mut slow = self.field("slow", one, Self::number(3, 0, 9));
        slow.wait = Some(self.label("The service is busy"));
        all.push(slow);
        let mut gone = self.field("gone", one, Self::number(1, 0, 9));
        gone.off = true;
        gone.why = Some(self.label("It is not here"));
        all.push(gone);
        let name = self.names[self.row].clone();
        all.push(self.field("name", one, Self::words(&name, false)));
        let mut pass = self.field("pass", two, Self::words("moss", false));
        pass.secret = true;
        all.push(pass);
        all.push(self.field("note", two, Self::words("one two", true)));
        let pair = Control::Pair {
            lower: 75,
            upper: 80,
            min: 0,
            max: 100,
            gap: 5,
            editing: End::Upper,
            stops: stops(&[(0, 0), (100, 100)]),
        };
        let mut span = self.field("span", two, pair);
        span.wording.unit = self.label("%");
        all.push(span);
        let address = Control::Address {
            parts: [Some(192), Some(0), Some(2), Some(7), Some(24)],
            editing: 0,
            moved_on: false,
        };
        all.push(self.field("addr", two, address));
        let reel = self.pick(&["North", "East", "South"], 1, Layout::Reel);
        all.push(self.field("reel", two, reel));
        all
    }

    fn command(&mut self, name: &str, key: Chord, place: Place) -> Command {
        Command {
            id: command(name),
            key,
            name: self.label(&format!("The {name}")),
            place,
            role: Role::Plain,
            asleep: false,
            why: None,
            done: None,
            done_off: None,
            goto: None,
            holding: None,
            primary: false,
            direct: false,
            on_esc: false,
            on_space: false,
        }
    }

    fn asleep(&mut self, mut c: Command, why: &str) -> Command {
        c.asleep = true;
        c.why = Some(self.label(why));
        c
    }

    fn rows(&mut self) -> Vec<Row> {
        let about: [(&[&str], u32, u32); 5] = [
            (&["motor"], 1, 0),
            (&["light", "warm"], 2, 0),
            (&["motor"], 1, 0),
            (&["water"], 3, 1),
            (&["headlight", "blocked"], 0, 1),
        ];
        let mut out = vec![];
        for (i, (words, kind, heading)) in about.into_iter().enumerate() {
            if self.empty || self.gone.contains(&(i as u32)) {
                continue;
            }
            let name = letters(&self.names[i].to_lowercase());
            out.push(Row {
                id: RowId(i as u32),
                text: name.clone(),
                name,
                words: words.iter().map(|w| letters(w)).collect(),
                kinds: vec![KindId(kind)],
                away: false,
                helper: false,
                allowed: !(self.hide && ROWS[i] == "soil"),
                leads_to: Some(self.home()),
                enter: None,
                heading,
                place: 0,
                hidden: false,
            });
        }
        out
    }

    /// The state that shows the record as it is.
    fn home(&self) -> StateId {
        state(if self.solo {
            "solo"
        } else if self.off {
            "off"
        } else if self.looking {
            "loading"
        } else if self.empty {
            "empty"
        } else if !self.picks.is_empty() {
            "many"
        } else {
            "main"
        })
    }

    fn see(&mut self, now: StateId) -> View {
        let name = STATES[now.0 as usize];
        let asks = matches!(name, "ask" | "form" | "count");
        let alt = |c: char| Chord::Alt(c as u32);
        let rest = match name {
            "none" => "Nothing found".into(),
            "old" => "Old data".into(),
            "fresh" => "Looking around".into(),
            "loading" => "Looking for things".into(),
            "off" => "All is off".into(),
            "down" => "The service has stopped".into(),
            "empty" => "No thing yet".into(),
            "runs" => "Water runs".into(),
            "many" => format!("{} picked", self.picks.len()),
            "prefs" => "Settings".into(),
            _ => format!("{} rests", self.names[self.row]),
        };
        let stopped = matches!(name, "off" | "down" | "empty" | "loading");
        let mut v = View {
            shape: match name {
                "shut" => Shape::Narrow,
                "solo" | "log" => Shape::Alone,
                _ => Shape::Open,
            },
            has_page: !self.solo,
            search: (!self.solo).then(|| SearchBox {
                asleep: matches!(name, "off" | "down"),
                why: None,
                text: vec![],
            }),
            rows: if self.solo || stopped {
                vec![]
            } else {
                self.rows()
            },
            selected: Some(RowId(self.row as u32)),
            no_selection: matches!(name, "none" | "prefs"),
            fields: vec![],
            commands: vec![],
            tabs: vec![],
            open_tab: None,
            question: None,
            countdown: None,
            bar: Bar {
                says: self.label(&rest),
                at_rest: true,
                tone: match name {
                    "old" => Tone::Warn,
                    "off" | "down" => Tone::Err,
                    "fresh" | "runs" | "loading" => Tone::Busy,
                    _ => Tone::Plain,
                },
                holds: matches!(name, "off" | "down" | "runs"),
                runs: name == "runs",
                told: false,
                look: Look {
                    asleep: matches!(name, "off" | "down" | "loading") || self.off,
                    why: None,
                    goto: Some(Goto::State(state(if name == "empty" {
                        "loading"
                    } else {
                        "fresh"
                    }))),
                },
                own_keys: false,
            },
            context: None,
            homes: Homes {
                after_settings: Some(self.home()),
                after_nothing: Some(self.home()),
            },
            start_on: (name == "broken" && !self.started).then(|| field("name")),
        };
        if name == "off" || self.off {
            v.bar.look.why = Some(self.label("It is off"));
        }
        if name == "down" {
            v.bar.look.why = Some(self.label("The service has stopped"));
        }
        if let Some(search) = &mut v.search {
            search.why = v.bar.look.why;
        }
        if self.solo {
            if name == "solo" {
                let own = Control::Own {
                    value: letters(&self.curve.to_string()),
                    editing: 0,
                    up_down: true,
                    left_right: true,
                    said: Some(self.label("The curve")),
                };
                let curve = self.field("curve", Zone::Page, own);
                v.fields = vec![
                    self.field("auto", Zone::Page, Control::Switch { on: true }),
                    curve,
                ];
            }
            return v;
        }
        // The line above the list.
        let mut gear = self.command("gear", Chord::AltEnter, Place::Top);
        gear.role = Role::Settings;
        let mut look = self.command("look", Chord::F(5), Place::Top);
        look.role = Role::Look;
        v.commands = vec![gear, look];
        if name == "prefs" {
            let (general, more) = (Zone::Tab(tab("general")), Zone::Tab(tab("more")));
            let only = self.pick(&["All", "Motors", "Lights", "Water"], 0, Layout::Line);
            v.fields = vec![
                self.field("only", general, only),
                self.field("hide", general, Control::Switch { on: self.hide }),
                self.field("keep", more, Self::number(9, 0, 99)),
            ];
            for (t, k) in [("general", 2), ("more", 3), ("messages", 4)] {
                let tab = self.tab(t, Chord::F(k), None);
                v.tabs.push(tab);
            }
            v.open_tab = Some(tab("general"));
            return v;
        }
        if name == "none" {
            let mut clear = self.command("clear", Chord::Esc, Place::Top);
            clear.role = Role::ClearSearch;
            clear.on_esc = true;
            let mut scan = self.command("scan", alt('g'), Place::Page);
            scan.primary = true;
            scan.goto = Some(Goto::State(state("loading")));
            v.commands.extend([clear, scan]);
            v.tabs = vec![];
            return v;
        }
        // The page.
        let why = match name {
            "off" => Some("All is off"),
            "down" => Some("The service has stopped"),
            "empty" => Some("No thing yet"),
            "loading" => Some("Still looking for things"),
            "many" => Some("Pick one thing"),
            _ => None,
        };
        for (t, k) in [("one", 2), ("two", 3), ("info", 4)] {
            let tab = self.tab(t, Chord::F(k), why);
            v.tabs.push(tab);
        }
        v.open_tab = Some(tab("one"));
        let mut power = self.command("power", alt('w'), Place::Page);
        power.goto = Some(Goto::State(state("off")));
        let mut sound = self.command("sound", alt('o'), Place::Page);
        if let Some(why) = why {
            sound = self.asleep(sound, why);
        } else if self.row == 3 {
            sound = self.asleep(sound, "It makes no sound");
        }
        match name {
            "off" => {
                power.goto = Some(Goto::State(state("main")));
                power.primary = true;
            }
            "down" => {
                power = self.asleep(power, "The service has stopped");
                let mut start = self.command("start", alt('r'), Place::Page);
                start.primary = true;
                start.goto = Some(Goto::State(state("loading")));
                v.commands.push(start);
            }
            "empty" => {
                let mut scan = self.command("scan", alt('g'), Place::Page);
                scan.primary = true;
                scan.goto = Some(Goto::State(state("loading")));
                v.commands.push(scan);
            }
            "many" => {
                let mut tick = self.command("tick", alt('x'), Place::Page);
                tick.name = self.label("Pick this");
                let mut all = self.command("all", Chord::Ctrl('a' as u32), Place::Page);
                all.name = self.label("Pick all");
                let mut stop = self.command("stop", alt('k'), Place::Page);
                stop.on_esc = true;
                stop.goto = Some(Goto::State(state("main")));
                v.commands.extend([tick, all, stop]);
            }
            "loading" => {}
            _ => {
                v.fields = self.page();
                let mut water = self.command("water", alt('c'), Place::Page);
                water.primary = true;
                water.done = Some(self.label("Watered"));
                if self.row == 3 {
                    water = self.asleep(water, "Empty the mist first");
                }
                let mut pick = self.command("pick", alt('x'), Place::Page);
                pick.name = self.label("Pick several");
                pick.goto = Some(Goto::State(state("many")));
                let mut hold = self.command("hold", alt('b'), Place::Page);
                hold.holding = Some(Holding {
                    on: false,
                    name_on: Some(self.label("Let go")),
                });
                hold.done = Some(self.label("Held"));
                hold.done_off = Some(self.label("Let loose"));
                let here = RowId(self.row as u32);
                let mut bell = self.command("bell", alt('n'), Place::Row(here));
                bell.done = Some(self.label("Rung"));
                let mut later = self.command("later", alt('m'), Place::Tab(tab("info")));
                later.role = Role::Copy;
                v.commands.extend([water, pick, hold, bell, later]);
            }
        }
        if !stopped {
            let mut dig = self.command("dig", alt('d'), Place::Page);
            dig.goto = Some(Goto::State(state("ask")));
            v.commands.push(dig);
        }
        v.commands.extend([power, sound]);
        if asks {
            let mut yes = self.command("yes", Chord::Enter, Place::Question);
            yes.primary = true;
            yes.goto = Some(Goto::State(state("main")));
            let mut no = self.command("no", Chord::Esc, Place::Question);
            no.goto = Some(Goto::Back);
            v.commands.extend([yes, no]);
            let says = format!("{} cannot come back", self.names[self.row]);
            v.question = Some(Question {
                says: self.label(&says),
                esc: Goto::Back,
                firm: None,
            });
            if name == "count" {
                v.countdown = Some(Countdown {
                    seconds: 4,
                    in_bar: true,
                });
                v.bar.tone = Tone::Warn;
            }
            if name == "form" {
                let mut code = self.field("code", Zone::Question, Self::words("", false));
                code.first = true;
                let label = self.field("label", Zone::Question, Self::words("New", false));
                let trust = self.field("trust", Zone::Question, Control::Switch { on: true });
                v.fields.extend([code, label, trust]);
            }
        }
        v
    }

    fn tab(&mut self, name: &str, key: Chord, why: Option<&str>) -> Tab {
        let mut said = name.to_string();
        said[..1].make_ascii_uppercase();
        Tab {
            id: tab(name),
            name: self.label(&said),
            key,
            asleep: why.map(|w| self.label(w)),
            tells: false,
            leads_to: None,
        }
    }
}

impl Host for Garden {
    fn draw(&mut self, now: StateId) -> View {
        let mut view = self.see(now);
        self.started = view.start_on.is_some() || self.started;
        if let Some(spoil) = self.spoil {
            spoil(&mut view, self);
        }
        view
    }

    fn hear(&mut self, engine: &Engine, effect: &Effect) -> Vec<Act> {
        self.heard.push(effect.clone());
        match effect {
            Effect::Row(id) => {
                self.row = id.0 as usize;
            }
            Effect::Save(id, value) => match (FIELDS[id.0 as usize], value) {
                ("name", Value::Words(t)) => self.names[self.row] = string(t),
                ("level", _) => self.broken = self.broken && self.row != 0,
                ("hide", Value::Switch(on)) => {
                    self.hide = *on;
                    let mut rows = engine.view().rows.clone();
                    for r in &mut rows {
                        r.allowed = !(self.hide && r.id == row("soil"));
                    }
                    return vec![Act::Rows(rows)];
                }
                _ => {}
            },
            Effect::LaidOver(_) if self.empty => {
                // From now on the panel is at home where it looks.
                self.looking = true;
                return vec![Act::Homes(Homes {
                    after_settings: Some(self.home()),
                    after_nothing: Some(self.home()),
                })];
            }
            Effect::Dropped(_) => self.broken = false,
            Effect::Cancelled if engine.state() == state("count") => {
                let back = self.label("All is as before");
                return vec![Act::Say(Say::Own(back), Tone::Ok, None)];
            }
            Effect::Command { id, .. } => match COMMANDS[id.0 as usize] {
                "yes" if engine.state() == state("ask") => {
                    self.gone.push(self.row as u32);
                    self.row = (0..5).find(|r| !self.gone.contains(r)).unwrap_or(0) as usize;
                }
                "pick" => self.picks = vec![self.row as u32],
                "all" => {
                    self.picks = engine.view().rows.iter().map(|r| r.id.0).collect();
                    return vec![Act::Go(Goto::State(state("many")))];
                }
                "tick" => {
                    let here = self.row as u32;
                    if self.picks.contains(&here) {
                        self.picks.retain(|p| *p != here);
                    } else {
                        self.picks.push(here);
                    }
                    return vec![Act::Go(Goto::State(self.home()))];
                }
                "stop" => self.picks.clear(),
                "power" => self.off = engine.state() != state("off"),
                "scan" | "start" => self.looking = true,
                _ => {}
            },
            Effect::LookAgain if engine.state() == state("empty") => self.looking = true,
            Effect::OwnKey { field, key, .. } => {
                let step = match key {
                    Key::Up => 1,
                    Key::Left => return vec![Act::KeyUsed, Act::EditPart(*field, 3)],
                    _ => return vec![],
                };
                self.curve += step;
                let value = Value::Own(letters(&self.curve.to_string()));
                return vec![Act::KeyUsed, Act::Put(*field, value)];
            }
            _ => {}
        }
        vec![]
    }
}

/// The panel with its engine, a clock, and a text box that behaves like a
/// browser's.
#[derive(Clone)]
pub struct Desk {
    pub engine: Engine,
    pub garden: Garden,
    pub now: u64,
    pub handled: Handled,
    /// The last input.
    pub last: Option<Input>,
}

impl Desk {
    /// A panel that has just been opened in this state.
    pub fn open(name: &str) -> Desk {
        Desk::with(name, false)
    }

    /// The same; the service of a `single` panel takes one save after another.
    pub fn with(name: &str, single: bool) -> Desk {
        let mut garden = Garden::new(matches!(name, "solo" | "log"));
        garden.broken = name == "broken";
        garden.off = name == "off";
        garden.empty = matches!(name, "empty" | "loading");
        garden.looking = name == "loading";
        if name == "many" {
            garden.picks = vec![0, 1, 2];
        }
        let mut panel = garden.panel();
        panel.single = single;
        let mut engine = Engine::new(panel);
        begin(&mut engine, &mut garden, 0);
        let mut desk = Desk {
            engine,
            garden,
            now: 1000,
            handled: Handled::Used,
            last: None,
        };
        if name != "main" && name != "solo" {
            desk.act(Act::Reset);
            desk.act(Act::Show(state(name)));
        }
        desk
    }

    pub fn input(&mut self, input: Input) -> Handled {
        self.last = Some(input.clone());
        self.handled = drive(&mut self.engine, &mut self.garden, self.now, input);
        self.handled
    }

    pub fn act(&mut self, act: Act) {
        self.input(Input::Act(act));
    }

    /// The text box that has the marker: its text, and its chosen part.
    pub fn text_box(&self) -> Option<(Vec<u32>, Selection)> {
        if self.engine.focus() == Focus::Search {
            let (text, chosen) = self.engine.search();
            return Some((text.clone(), chosen));
        }
        self.engine.edit()?;
        match &self.engine.marked()?.control {
            Control::Words { text, chosen, .. } => Some((text.clone(), *chosen)),
            _ => None,
        }
    }

    /// The text box holds this now.
    pub fn typed(&mut self, text: Vec<u32>, chosen: Selection) {
        self.input(if self.engine.focus() == Focus::Search {
            Input::Search {
                folded: letters(&string(&text).to_lowercase()),
                text,
                chosen,
            }
        } else {
            Input::Typed { text, chosen }
        });
    }

    /// A key, and what the text box does with it if it is the box's.
    pub fn key(&mut self, press: Press) {
        if self.input(Input::Key(press)) != Handled::ToText {
            return;
        }
        let Some((mut text, at)) = self.text_box() else {
            return;
        };
        match press.key {
            Key::Char(c) if !press.ctrl && !press.alt => {
                text.splice(at.start..at.end, [c]);
                self.typed(text, Selection::at(at.start + 1));
            }
            Key::Backspace if at.end > 0 => {
                let from = if at.start == at.end {
                    at.start - 1
                } else {
                    at.start
                };
                text.splice(from..at.end, []);
                self.typed(text, Selection::at(from));
            }
            _ => {}
        }
    }

    /// Steps in a small language, separated by spaces. `_` stands for a space.
    pub fn run(&mut self, steps: &str) {
        for step in steps.split_whitespace() {
            self.step(step);
        }
    }

    fn step(&mut self, step: &str) {
        let (what, with) = match step.split_once(':') {
            Some((a, b)) if !b.is_empty() => (a, b.replace('_', " ")),
            _ if matches!(step, "fold" | "settle" | "drop") => (step, String::new()),
            _ => ("key", step.to_string()),
        };
        let span = |s: &str| {
            let (a, b) = s.split_once('-').unwrap();
            let back = b.ends_with('<');
            Selection {
                start: a.parse().unwrap(),
                end: b.trim_end_matches('<').parse().unwrap(),
                backward: back,
            }
        };
        match what {
            "key" => self.key(press(&with)),
            "type" => {
                for c in with.chars() {
                    self.key(press(&if c == ' ' {
                        "Space".into()
                    } else {
                        c.to_string()
                    }));
                }
            }
            "text" => {
                let text = letters(&with);
                let end = Selection::at(text.len());
                self.typed(text, end);
            }
            "caret" => {
                self.input(Input::Chosen(span(&with)));
            }
            "wait" => {
                self.now += with.parse::<u64>().unwrap();
                self.input(Input::Tick);
            }
            "row" => {
                self.input(Input::Press(Target::Row(row(&with))));
            }
            "click" => {
                let spot = Input::Press(match with.split_once('/') {
                    None => Target::Command(command(&with)),
                    Some((f, "")) => Target::Field(field(f), Spot::Whole),
                    Some((f, "+")) => Target::Field(field(f), Spot::More),
                    Some((f, n)) => {
                        Target::Field(field(f), Spot::Option(OptionId(n.parse().unwrap())))
                    }
                });
                self.input(spot);
            }
            "point" => {
                let at = match with.split_once('/') {
                    None => Pointed::Command(command(&with)),
                    Some((f, _)) => Pointed::Field(field(f)),
                };
                self.input(Input::Point(Some(at)));
            }
            "drag" => {
                let (f, x) = with.split_once('/').unwrap();
                let (x, beyond) = x.split_once('/').unwrap_or((x, "0"));
                let grip = Grip {
                    point: Point {
                        x: x.parse().unwrap(),
                        width: 200,
                    },
                    y: 0,
                    beyond: beyond.parse().unwrap(),
                    picture: false,
                };
                self.input(if self.engine.gesture().is_some() {
                    Input::DragMove(grip)
                } else {
                    Input::DragStart(field(f), grip)
                });
            }
            "drop" => {
                self.input(Input::DragEnd);
            }
            "edit" => self.act(Act::Edit(field(&with), true)),
            "tab" => self.act(Act::Tab(tab(&with))),
            "show" => self.act(Act::Show(state(&with))),
            "go" => self.act(Act::Go(Goto::State(state(&with)))),
            "fold" => self.act(Act::Fold(true)),
            // The panel's own service has an answer.
            "settle" => {
                let rest = format!("{} rests", self.garden.names[self.garden.row]);
                let rest = self.garden.label(&rest);
                self.act(Act::Settle(Some(Say::UpToDate), Some(rest)));
            }
            _ => panic!("no step {step}"),
        }
    }

    /// The sentence in the bar.
    pub fn bar(&self) -> String {
        sentence(&self.garden, &self.engine.line().say)
    }

    pub fn state(&self) -> &'static str {
        STATES[self.engine.state().0 as usize]
    }

    pub fn shown(&self) -> String {
        let rows = &self.engine.view().rows;
        let shown = rows.iter().filter(|r| !r.hidden);
        let names: Vec<&str> = shown.map(|r| ROWS[r.id.0 as usize]).collect();
        names.join(",")
    }

    /// The value of a field, as text.
    pub fn value(&self, name: &str) -> String {
        let fields = &self.engine.view().fields;
        let f = fields.iter().find(|f| f.id == field(name));
        match f.unwrap_or_else(|| panic!("no {name}")).control.value() {
            Value::Switch(on) => if on { "on" } else { "off" }.into(),
            Value::Pick(o) => o.map(|o| o.0.to_string()).unwrap_or_default(),
            Value::Amount(n) => n.to_string(),
            Value::Number(n) => n.map(|n| n.to_string()).unwrap_or_default(),
            Value::Pair(a, b) => format!("{a}-{b}"),
            Value::Address(a) => format!("{a:?}"),
            Value::Words(t) | Value::Own(t) => string(&t),
        }
    }

    /// What is so, in the same small language: `what=this`.
    pub fn fact(&self, what: &str) -> String {
        let e = &self.engine;
        let part = |s: Selection| {
            let back = if s.backward { "<" } else { "" };
            format!("{}-{}{back}", s.start, s.end)
        };
        match what {
            "state" => self.state().into(),
            "shut" => e.is_shut().to_string(),
            "bar" => self.bar(),
            "rest" => {
                let v = e.view().bar.says;
                self.garden.text(v)
            }
            "tone" => format!("{:?}", e.line().tone).to_lowercase(),
            "service" => e.line().service.to_string(),
            "offer" => e.line().offer.is_some().to_string(),
            "hints" => format!("{:?}", e.line().hints),
            "at" => match e.focus() {
                Focus::Search => "search".into(),
                Focus::List => "list".into(),
                Focus::Field => match e.field_id() {
                    Some(id) => FIELDS[id.0 as usize].into(),
                    None => "nothing".into(),
                },
            },
            "edit" => e.edit().is_some().to_string(),
            "caret" => self.text_box().map(|b| part(b.1)).unwrap_or_default(),
            "text" => self.text_box().map(|b| string(&b.0)).unwrap_or_default(),
            "rows" => self.shown(),
            "row" => match e.selected() {
                Some(id) => ROWS[id.0 as usize].into(),
                None => "none".into(),
            },
            "tab" => match e.view().open_tab {
                Some(id) => TABS[id.0 as usize].into(),
                None => "none".into(),
            },
            "look" => if e.look().asleep { "asleep" } else { "awake" }.into(),
            "turns" => e.look().turning.to_string(),
            "used" => format!("{:?}", self.handled).to_lowercase(),
            "picks" => self.garden.picks.len().to_string(),
            "failed" => e
                .view()
                .fields
                .iter()
                .any(|f| f.failed.is_some())
                .to_string(),
            "heads" => {
                let number = |h| e.heading(h, false).number;
                format!("{:?}", [number(0), number(1)])
            }
            "left" => format!("{:?}", e.seconds_left()),
            name => self.value(name),
        }
    }

    /// Is all of this so? `~` asks for a part, `!=` for the opposite. Facts
    /// are separated by "; ".
    pub fn wrong(&self, facts: &str) -> Vec<String> {
        let mut out = vec![];
        for fact in facts.split("; ") {
            let (ok, got) = if let Some((k, v)) = fact.split_once("!=") {
                let got = self.fact(k);
                (got != v, got)
            } else if let Some((k, v)) = fact.split_once('~') {
                let got = self.fact(k);
                (got.contains(v), got)
            } else {
                let (k, v) = fact.split_once('=').unwrap();
                let got = self.fact(k);
                (got == v, got)
            };
            if !ok {
                out.push(format!("wanted {fact}, got {got}"));
            }
        }
        out
    }
}

/// "Alt+X", "Shift+Tab", "a".
pub fn press(name: &str) -> Press {
    let mut p = Press {
        key: Key::Other,
        shift: false,
        ctrl: false,
        alt: false,
        meta: false,
    };
    let mut rest = name;
    while let Some((a, b)) = rest.split_once('+').filter(|(_, b)| !b.is_empty()) {
        match a {
            "Alt" => p.alt = true,
            "Ctrl" => p.ctrl = true,
            "Shift" => p.shift = true,
            _ => panic!("no key {name}"),
        }
        rest = b;
    }
    p.key = match rest {
        "Enter" => Key::Enter,
        "Escape" => Key::Escape,
        "Tab" => Key::Tab,
        "Backspace" => Key::Backspace,
        "Delete" => Key::Delete,
        "Up" => Key::Up,
        "Down" => Key::Down,
        "Left" => Key::Left,
        "Right" => Key::Right,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "Space" => Key::Char(' ' as u32),
        f if f.len() > 1 && f.starts_with('F') => Key::F(f[1..].parse().unwrap()),
        c if c.chars().count() == 1 => Key::Char(c.chars().next().unwrap() as u32),
        _ => panic!("no key {name}"),
    };
    p
}
