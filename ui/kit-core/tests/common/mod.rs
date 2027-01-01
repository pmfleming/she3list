//! Reads what `tests/oracle` has written down about the original engine.

#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};

use kit_core::core::engine::{Engine, Focus};
use kit_core::core::field::*;
use kit_core::core::find::Row;
use kit_core::core::ids::*;
use kit_core::core::input::*;
use kit_core::core::ruler::{Point, Stop};
use kit_core::core::say::{Source, Tone};
use kit_core::core::text::Selection;
use kit_core::core::view::*;
use kit_core::desk::words::{self, Texts};

/// Names and texts, by number.
#[derive(Clone, Default)]
pub struct Names {
    list: Vec<String>,
    index: HashMap<String, u32>,
    pub title: String,
}

impl Names {
    pub fn id(&mut self, name: &str) -> u32 {
        if let Some(n) = self.index.get(name) {
            return *n;
        }
        let n = self.list.len() as u32;
        self.list.push(name.into());
        self.index.insert(name.into(), n);
        n
    }
    pub fn name(&self, id: u32) -> &str {
        &self.list[id as usize]
    }
    fn some(&mut self, name: &str) -> Option<u32> {
        if name.is_empty() {
            None
        } else {
            Some(self.id(name))
        }
    }
    fn label(&mut self, name: &str) -> Option<Label> {
        self.some(name).map(Label)
    }
    fn state(&mut self, name: &str) -> Option<StateId> {
        self.some(name).map(StateId)
    }
    fn goto(&mut self, name: &str) -> Option<Goto> {
        match name {
            "" => None,
            "back" => Some(Goto::Back),
            s => Some(Goto::State(StateId(self.id(s)))),
        }
    }
}

impl Texts for Names {
    fn text(&self, label: Label) -> String {
        self.name(label.0).into()
    }
    fn number(&self, format: u32, value: i64) -> Option<String> {
        match self.name(format) {
            "pct" => Some(format!("{value}%")),
            _ => None,
        }
    }
    fn title(&self) -> String {
        self.title.clone()
    }
}

pub use kit_core::desk::words::{letters as text, string};

fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match chars.next() {
            Some('p') => '|',
            Some('n') => '\n',
            Some('t') => '~',
            Some(c) => c,
            None => '\\',
        });
    }
    out
}
pub fn cells(line: &str) -> Vec<String> {
    line.split('|').map(plain).collect()
}
fn parts(cell: &str) -> Vec<String> {
    cell.split('~').map(plain).collect()
}
fn int(s: &str) -> i64 {
    s.parse().unwrap_or_else(|_| panic!("not a number: {s:?}"))
}

pub fn chord(key: &str) -> Chord {
    let one = |s: &str| s.chars().next().unwrap().to_ascii_lowercase() as u32;
    match key {
        "" => Chord::None,
        "Alt↵" => Chord::AltEnter,
        "Esc" => Chord::Esc,
        "Enter" => Chord::Enter,
        "Del" => Chord::Del,
        k if k.starts_with("Ctrl+") => Chord::Ctrl(one(&k[5..])),
        k if k.len() > 1 && k.starts_with('F') => Chord::F(k[1..].parse().unwrap()),
        k => Chord::Alt(one(k)),
    }
}

fn tone(s: &str) -> Tone {
    match s {
        "ok" => Tone::Ok,
        "warn" => Tone::Warn,
        "err" => Tone::Err,
        "busy" => Tone::Busy,
        "why" => Tone::Why,
        _ => Tone::Plain,
    }
}

pub fn address(s: &str) -> Address {
    let mut out: Address = [None; 5];
    for (i, p) in s.split(['.', '/']).enumerate() {
        out[i] = p.parse().ok();
    }
    out
}

fn stops(s: &str) -> Vec<Stop> {
    s.split(',')
        .filter(|x| !x.is_empty())
        .map(|x| {
            let (v, p) = x.split_once(':').unwrap();
            Stop {
                value: int(v),
                percent: p.parse().unwrap(),
            }
        })
        .collect()
}

/// A trace: what the panel is, everything it drew, and what happened.
pub struct Trace {
    pub names: Names,
    pub views: HashMap<u32, View>,
    /// The panel's own numbers beside its headings.
    pub heads: HashMap<u32, Vec<String>>,
    pub lines: Vec<String>,
    pub panel: Panel,
}

impl Trace {
    pub fn read(source: &str) -> Trace {
        let mut names = Names::default();
        // Option 0 of the field "only" shows everything.
        names.id("");
        let mut views = HashMap::new();
        let mut heads = HashMap::new();
        let mut lines: Vec<String> = Vec::new();
        let mut panel = None;
        let mut all = source.lines();
        while let Some(line) = all.next() {
            if let Some(n) = line.strip_prefix("V|") {
                let body: Vec<Vec<String>> = all
                    .by_ref()
                    .take_while(|l| *l != "end")
                    .map(cells)
                    .collect();
                let n: u32 = n.parse().unwrap();
                let own = body.iter().filter(|c| c[0] == "head").map(|c| c[1].clone());
                heads.insert(n, own.collect());
                views.insert(n, view(&mut names, &body));
            } else if line.starts_with("panel|") {
                let c = cells(line);
                names.title = c[8].clone();
                panel = Some(Panel {
                    states: Vec::new(),
                    nothing: names.state(&c[1]),
                    refresh: names.state(&c[2]),
                    log: names.state(&c[3]),
                    log_tab: names.some(&c[4]).map(TabId),
                    only: names.some(&c[5]).map(FieldId),
                    ranked: c[6].contains('r'),
                    single: c[6].contains('s'),
                    stays: c[6].contains('t'),
                    hides: c[6].contains('h'),
                    retry: c[7].chars().next().unwrap().to_ascii_lowercase() as u32,
                });
            } else if line.starts_with("state|") {
                let c = cells(line);
                let over = parts(&c[3]);
                let laid_over = if c[3].is_empty() {
                    None
                } else {
                    Some(Service {
                        says: Label(names.id(&over[0])),
                        tone: tone(&over[1]),
                        goto: names.goto(&over[2]),
                    })
                };
                let has = |f: char| c[2].contains(f);
                let facts = StateFacts {
                    id: StateId(names.id(&c[1])),
                    settings: has('p'),
                    service: has('s'),
                    laid_over,
                    alone: has('a'),
                    stay: has('y'),
                    any: has('n'),
                    in_search: has('i'),
                };
                panel.as_mut().unwrap().states.push(facts);
            } else {
                lines.push(line.into());
            }
        }
        Trace {
            names,
            views,
            heads,
            lines,
            panel: panel.unwrap(),
        }
    }
}

fn control(names: &mut Names, kind: &str, d: &[String]) -> Control {
    match kind {
        "toggle" => Control::Switch { on: d[0] == "1" },
        "seg" | "reel" => Control::Pick {
            layout: match d[0].split_at(1) {
                ("R", _) => Layout::Reel,
                ("G", n) => Layout::Grid(n.parse().unwrap()),
                _ => Layout::Line,
            },
            chosen: if d[1] == "\u{1}" {
                None
            } else {
                Some(OptionId(names.id(&d[1])))
            },
            options: d[2]
                .split(',')
                .map(|o| {
                    let p: Vec<&str> = o.split(':').collect();
                    Choice {
                        id: OptionId(names.id(p[0])),
                        name: Label(names.id(p[1])),
                        asleep: p[2] == "1",
                        why: None,
                    }
                })
                .collect(),
        },
        "slider" => Control::Slider {
            value: int(&d[0]),
            min: int(&d[1]),
            max: int(&d[2]),
            step: int(&d[3]),
            big: int(&d[4]),
            stops: stops(&d[5]),
        },
        "num" => Control::Number {
            value: d[0].parse().ok(),
            min: int(&d[1]),
            max: int(&d[2]),
            step: int(&d[3]),
        },
        "range" => Control::Pair {
            lower: int(&d[0]),
            upper: int(&d[1]),
            min: int(&d[2]),
            max: int(&d[3]),
            gap: int(&d[4]),
            held: if d[5] == "a" {
                Mark::Lower
            } else {
                Mark::Upper
            },
            stops: stops(&d[6]),
        },
        "ip" => Control::Address {
            parts: address(&d[0]),
            held: d[1].parse().unwrap(),
            moved_on: false,
        },
        "text" => Control::Words {
            text: text(&d[0]),
            // Where a browser puts the caret of a box nobody has touched.
            chosen: Selection::at(0),
            note: d[1] == "1",
        },
        "custom" => Control::Own {
            value: text(&d[0]),
            up_down: d[1] == "1",
            left_right: d[2] == "1",
            said: names.label(&d[3]),
            held: d[4].parse().unwrap_or(0),
        },
        other => panic!("no such field: {other}"),
    }
}

/// A value as the trace writes it, for this kind of field.
pub fn value_for(names: &mut Names, control: &Control, s: &str) -> Value {
    match control {
        Control::Switch { .. } => Value::Switch(s == "true"),
        Control::Pick { .. } => Value::Pick(Some(OptionId(names.id(s)))),
        Control::Slider { .. } => Value::Amount(int(s)),
        Control::Number { .. } => Value::Number(s.parse().ok()),
        Control::Address { .. } => Value::Address(address(s)),
        Control::Words { .. } => Value::Words(text(s)),
        Control::Own { .. } => Value::Own(text(s)),
        Control::Pair { .. } => {
            let (a, b) = s.split_once('-').unwrap();
            Value::Pair(int(a), int(b))
        }
    }
}

fn zone(names: &mut Names, s: &str) -> Zone {
    match s.split_once(':') {
        Some(("T", t)) => Zone::Tab(TabId(names.id(t))),
        _ if s == "Q" => Zone::Question,
        _ => Zone::Page,
    }
}

fn view(names: &mut Names, body: &[Vec<String>]) -> View {
    let head = &body[0];
    let search = parts(&head[3]);
    let question = parts(&head[7]);
    let count = parts(&head[8]);
    let mut v = View {
        shape: match head[1].as_str() {
            "A" => Shape::Alone,
            "W" => Shape::Wide,
            "N" => Shape::Narrow,
            _ => Shape::Open,
        },
        has_page: head[2] == "1",
        search: if head[3].is_empty() {
            None
        } else {
            Some(SearchBox {
                asleep: search[0] == "1",
                why: None,
                text: text(&search[1]),
            })
        },
        rows: Vec::new(),
        selected: names.some(&head[4]).map(RowId),
        no_selection: head[5] == "1",
        fields: Vec::new(),
        commands: Vec::new(),
        tabs: Vec::new(),
        open_tab: names.some(&head[6]).map(TabId),
        question: if head[7].is_empty() {
            None
        } else {
            Some(Question {
                says: Label(names.id(&question[0])),
                esc: names.goto(&question[1]).unwrap(),
                firm: names.label(&question[2]),
            })
        },
        countdown: if head[8].is_empty() {
            None
        } else {
            Some(Countdown {
                seconds: count[0].parse().unwrap(),
                in_bar: count[1] == "1",
            })
        },
        bar: Bar {
            says: Label(0),
            at_rest: false,
            tone: Tone::Plain,
            holds: false,
            runs: false,
            told: false,
            look: Look {
                asleep: false,
                why: None,
                goto: None,
            },
            own_keys: false,
        },
        context: None,
        homes: Homes {
            after_settings: names.state(&head[9]),
            after_nothing: names.state(&head[10]),
        },
        start_on: names.some(&head[11]).map(FieldId),
    };
    for c in &body[1..] {
        let has = |i: usize, f: char| c[i].contains(f);
        match c[0].as_str() {
            "row" => v.rows.push(Row {
                id: RowId(names.id(&c[1])),
                name: text(&c[2]),
                text: text(&c[3]),
                words: c[4]
                    .split(' ')
                    .filter(|w| !w.is_empty())
                    .map(text)
                    .collect(),
                kinds: c[5]
                    .split(' ')
                    .filter(|w| !w.is_empty())
                    .map(|k| KindId(names.id(k)))
                    .collect(),
                quiet: has(6, 'q'),
                helper: has(6, 'h'),
                allowed: has(6, 'a'),
                leads_to: names.state(&c[7]),
                enter: names.goto(&c[8]),
                heading: c[9].parse().unwrap(),
                place: 0,
                hidden: false,
            }),
            "field" => {
                let failed = parts(&c[14]);
                let control = control(names, &c[4], &parts(&c[5]));
                v.fields.push(Field {
                    id: FieldId(names.id(&c[1])),
                    name: Label(names.id(&c[2])),
                    zone: zone(names, &c[3]),
                    wording: Wording {
                        unit: Label(names.id(&c[6])),
                        zero: names.label(&c[7]),
                        format: names.id(&c[8]),
                    },
                    help: names.label(&c[9]),
                    rule: names.label(&c[10]),
                    off: has(11, 'o'),
                    why: names.label(&c[12]),
                    wait: names.label(&c[13]),
                    acts: has(11, 'a'),
                    tab_keeps: false,
                    view_only: has(11, 'v'),
                    secret: has(11, 's'),
                    first: has(11, 'f'),
                    tells: has(11, 't'),
                    looks: has(11, 'l'),
                    marked_wrong: has(11, 'b'),
                    mixed: has(11, 'm'),
                    saving: has(11, 'g'),
                    waits: false,
                    failed: if c[14].is_empty() {
                        None
                    } else {
                        Some(Failed {
                            says: names.label(&failed[1]),
                            wanted: if failed[2].is_empty() {
                                None
                            } else {
                                Some(value_for(names, &control, &failed[2]))
                            },
                            theirs: if failed[3].is_empty() {
                                None
                            } else {
                                Some(value_for(names, &control, &failed[3]))
                            },
                        })
                    },
                    good: None,
                    fresh: false,
                    leads_to: names.state(&c[15]),
                    does: names.label(&c[16]),
                    control,
                });
            }
            "cmd" => v.commands.push(Command {
                id: CommandId(names.id(&c[1])),
                key: chord(&c[2]),
                name: Label(names.id(&c[3])),
                place: match c[4].split_once(':') {
                    Some(("R", r)) => Place::Row(RowId(names.id(r))),
                    Some((_, t)) => Place::Tab(TabId(names.id(t))),
                    None => match c[4].as_str() {
                        "Q" => Place::Question,
                        "B" => Place::Bar,
                        "U" => Place::Top,
                        _ => Place::Page,
                    },
                },
                role: match c[5].split_once(':') {
                    Some((_, f)) => Role::Reveal(FieldId(names.id(f))),
                    None => match c[5].as_str() {
                        "look" => Role::Look,
                        "settings" => Role::Settings,
                        "clear" => Role::ClearSearch,
                        "copy" => Role::Copy,
                        _ => Role::Plain,
                    },
                },
                asleep: has(6, 'a'),
                primary: has(6, 'p'),
                direct: has(6, 'd'),
                on_esc: has(6, 'E'),
                on_space: has(6, 'S'),
                why: names.label(&c[7]),
                done: names.label(&c[8]),
                done_off: names.label(&c[9]),
                goto: names.goto(&c[10]),
                holding: if has(6, 'h') {
                    Some(Holding {
                        on: has(6, 'o'),
                        name_on: names.label(&c[11]),
                    })
                } else {
                    None
                },
            }),
            "tab" => v.tabs.push(Tab {
                id: TabId(names.id(&c[1])),
                name: Label(names.id(&c[2])),
                key: chord(&c[3]),
                asleep: names.label(&c[4]),
                marked: c[5] == "1",
                leads_to: names.state(&c[6]),
            }),
            "bar" => {
                v.bar = Bar {
                    says: Label(names.id(&c[1])),
                    at_rest: c[2] == "1",
                    tone: tone(&c[3]),
                    holds: has(4, 'h'),
                    runs: has(4, 'r'),
                    told: has(4, 't'),
                    own_keys: has(4, 'o'),
                    look: Look {
                        asleep: has(4, 'a'),
                        why: names.label(&c[5]),
                        goto: names.goto(&c[6]),
                    },
                };
            }
            "head" => {}
            other => panic!("no such line: {other}"),
        }
    }
    v
}

/// A value as the original shows it.
pub fn shown(names: &Names, v: &Value) -> String {
    match v {
        Value::Switch(on) => on.to_string(),
        Value::Pick(Some(id)) => names.name(id.0).into(),
        Value::Pick(None) => "\u{1}".into(),
        Value::Amount(n) => n.to_string(),
        Value::Number(n) => n.map(|n| n.to_string()).unwrap_or_default(),
        Value::Pair(a, b) => format!("{a}-{b}"),
        Value::Address(_) => words::value(
            names,
            &match v {
                Value::Address(a) => kit_core::core::say::Spoken::Address(*a),
                _ => unreachable!(),
            },
        ),
        Value::Words(t) | Value::Own(t) => string(t),
    }
}

/// Everything that can be seen, named as in `recorder.js`.
pub fn look(names: &Names, heads: &[String], e: &Engine) -> BTreeMap<String, String> {
    let mut o = BTreeMap::new();
    let mut put = |k: &str, v: String| {
        o.insert(k.to_string(), v);
    };
    let v = e.view();
    let bit = |b: bool| if b { "1" } else { "0" }.to_string();
    put("st", names.name(e.state().0).into());
    put(
        "at",
        match e.focus() {
            Focus::Search => "s".into(),
            Focus::List => "l".into(),
            Focus::Field => format!(
                "f{}{}",
                e.field_id().map(|f| names.name(f.0)).unwrap_or("-"),
                if e.edit().is_some() { "*" } else { "" }
            ),
        },
    );
    put("shut", bit(e.is_shut()));
    put(
        "sel",
        e.selected().map(|r| names.name(r.0)).unwrap_or("-").into(),
    );
    let rows: Vec<&str> = v
        .rows
        .iter()
        .filter(|r| !r.hidden)
        .map(|r| names.name(r.id.0))
        .collect();
    put("rows", rows.join(","));
    put(
        "tab",
        v.open_tab.map(|t| names.name(t.0)).unwrap_or("-").into(),
    );
    let (search, chosen) = e.search();
    put(
        "q",
        if v.search.is_some() {
            string(search)
        } else {
            "-".into()
        },
    );
    put(
        "caret",
        match (e.focus(), e.edit().and(e.marked()).map(|f| &f.control)) {
            (Focus::Search, _) if e.search_open() => format!("{}-{}", chosen.start, chosen.end),
            (Focus::Field, Some(Control::Words { chosen, .. })) => {
                format!("{}-{}", chosen.start, chosen.end)
            }
            _ => "-".into(),
        },
    );
    for f in &v.fields {
        let asks = if f.zone == Zone::Question { "?" } else { "" };
        let mut flags = String::new();
        for (on, c) in [
            (f.wrong(), 'b'),
            (f.failed.is_some(), 'x'),
            (f.saving, 'g'),
            (f.mixed, 'm'),
        ] {
            if on {
                flags.push(c);
            }
        }
        put(
            &format!("v.{}{asks}", names.name(f.id.0)),
            format!("{}/{flags}", shown(names, &f.control.value())),
        );
    }
    let line = e.line();
    let left = e
        .seconds_left()
        .map(|n| n.to_string())
        .unwrap_or("-".into());
    let mut says = words::sentence(names, &line.say).replace('\u{2}', &left);
    if let Some(total) = says.strip_prefix('\u{3}') {
        let n: usize = total.split(' ').next().unwrap().parse().unwrap();
        says = match e.counted(n) {
            Some(shown) => format!("{shown} of {n}"),
            None => total.into(),
        };
    }
    put("bar", says);
    put(
        "tone",
        match (line.source, line.service, line.tone) {
            (Source::Rest, true, _) => "svc",
            (_, _, Tone::Plain | Tone::Why) => "",
            (_, _, Tone::Ok) => "ok",
            (_, _, Tone::Warn) => "warn",
            (_, _, Tone::Err) => "err",
            (_, _, Tone::Busy) => "busy",
        }
        .into(),
    );
    let hints: Vec<String> = line
        .hints
        .iter()
        .map(|h| {
            let (key, does) = words::hint(names, *h);
            format!("{key} {does}").trim_end().to_string()
        })
        .collect();
    put("keys", hints.join(","));
    put(
        "way",
        match line.offer.map(words::offer) {
            Some((a, b)) => format!("{a},{b}"),
            None => String::new(),
        },
    );
    let f5 = v.bar.look;
    let to = match f5.goto {
        Some(Goto::State(s)) => names.name(s.0).to_string(),
        Some(Goto::Back) => "back".into(),
        None => String::new(),
    };
    put(
        "f5",
        format!("{} {to}", if f5.asleep { "off" } else { "on" }),
    );
    put("lit", bit(e.keys_are_lit()));
    let marks: Vec<&str> = v
        .tabs
        .iter()
        .filter(|t| e.tab_is_marked(t.id))
        .map(|t| names.name(t.id.0))
        .collect();
    put("marks", marks.join(","));
    let held: Vec<String> = v
        .commands
        .iter()
        .filter(|c| !matches!(c.role, Role::Reveal(_)))
        .filter_map(|c| {
            let h = c.holding?;
            let key = names.name(c.id.0).split('@').next().unwrap();
            Some(format!("{key}{}", if h.on { 1 } else { 0 }))
        })
        .collect();
    put("held", held.join(","));
    put("left", left);
    let heads: Vec<String> = heads
        .iter()
        .zip(1..)
        .map(|(own, i)| match e.heading(i, false) {
            h if h.hidden => "-".into(),
            h => h.number.map(|n| n.to_string()).unwrap_or(own.clone()),
        })
        .collect();
    put("heads", heads.join(","));
    o
}

/// An effect as the original's event, or `None` if it has none.
pub fn event(names: &Names, e: &Effect) -> Option<String> {
    let key = |id: &CommandId| names.name(id.0).split('@').next().unwrap().to_string();
    let n = |id: u32| names.name(id).to_string();
    Some(match e {
        Effect::Row(r) => format!("row|{}", n(r.0)),
        Effect::Tick(r) => format!("check|{}", n(r.0)),
        Effect::Tab(t) => format!("tab|{}", n(t.0)),
        Effect::Save(f, v) => format!("save|{}={}", n(f.0), shown(names, v)),
        Effect::Command { id, on } => match on {
            Some(on) => format!("command|{}:{}", key(id), if *on { 1 } else { 0 }),
            None => format!("command|{}", key(id)),
        },
        Effect::LookAgain | Effect::LaidOver(_) => "command|F5".into(),
        Effect::Cancelled => "cancel|".into(),
        Effect::TimeUp => "timeout|".into(),
        Effect::Discarded(f) => format!("discard|{}", n(f.0)),
        Effect::Invalid(f) => format!("invalid|{}", n(f.0)),
        Effect::Dropped(f) => format!("dropped|{}", n(f.0)),
        Effect::TheirsKept(f) => format!("theirs|{}", n(f.0)),
        Effect::Editing(f) => format!("start|{}", n(f.0)),
        Effect::Refused(c) => format!("refused|{}", key(c)),
        Effect::Sifted(shown) => format!("sift|{shown}"),
        Effect::IsShown { now, was } => format!("state|{}<{}", n(now.0), n(was.0)),
        Effect::Dragged { field, first, .. } => {
            format!("drag|{}:{}", n(field.0), if *first { 1 } else { 0 })
        }
        Effect::OwnKey { field, key, .. } => format!("key|{}:{}", n(field.0), key_name(*key)),
        Effect::Show(_)
        | Effect::Changed(..)
        | Effect::DraftLost(_)
        | Effect::OpenLog
        | Effect::Reveal(..)
        | Effect::ScrollPage(_) => return None,
    })
}

fn key_name(key: Key) -> String {
    match key {
        Key::Char(c) => string(&[c]),
        Key::Up => "ArrowUp".into(),
        Key::Down => "ArrowDown".into(),
        Key::Left => "ArrowLeft".into(),
        Key::Right => "ArrowRight".into(),
        k => format!("{k:?}"),
    }
}

pub fn key(name: &str) -> Key {
    match name {
        "Enter" => Key::Enter,
        "Escape" => Key::Escape,
        "Tab" => Key::Tab,
        "Backspace" => Key::Backspace,
        "Delete" => Key::Delete,
        "ArrowUp" => Key::Up,
        "ArrowDown" => Key::Down,
        "ArrowLeft" => Key::Left,
        "ArrowRight" => Key::Right,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "Shift" | "Alt" | "Control" | "Meta" => Key::Modifier,
        n if n.chars().count() == 1 => Key::Char(n.chars().next().unwrap() as u32),
        n if n.starts_with('F') => Key::F(n[1..].parse().unwrap()),
        _ => Key::Other,
    }
}

/// A step of a trace as inputs. `None` for one that only moves the clock.
pub fn input(names: &mut Names, e: &Engine, c: &[String]) -> Vec<Input> {
    let at = |i: usize| c.get(i).map(String::as_str).unwrap_or("");
    let grip = |i: usize| Grip {
        point: Point {
            x: at(i).parse().unwrap(),
            width: at(i + 1).parse().unwrap(),
        },
        y: 0,
        beyond: at(i + 2).parse().unwrap(),
        picture: at(i + 3) == "1",
    };
    let chosen = |i: usize| Selection {
        start: at(i).parse().unwrap(),
        end: at(i + 1).parse().unwrap(),
        backward: false,
    };
    let one = match at(1) {
        "key" => Input::Key(Press {
            key: key(at(2)),
            alt: at(3).contains('A'),
            ctrl: at(3).contains('C'),
            shift: at(3).contains('S'),
            meta: at(3).contains('M'),
        }),
        "text" if at(2) == "search" => Input::Search {
            text: text(at(3)),
            folded: text(&at(3).to_lowercase()),
            chosen: chosen(4),
        },
        "text" => Input::Typed {
            text: text(at(3)),
            chosen: chosen(4),
        },
        "caret" => Input::Chosen(chosen(2)),
        "search" => Input::IntoSearch,
        "press" => Input::Press(match at(2) {
            "cmd" => Target::Command(CommandId(names.id(at(3)))),
            "tab" => Target::Tab(TabId(names.id(at(3)))),
            "row" => Target::Row(RowId(names.id(at(3)))),
            _ => Target::Field(
                FieldId(names.id(at(3))),
                match at(4).split_at(at(4).len().min(1)) {
                    ("+", _) => Spot::More,
                    ("-", _) => Spot::Less,
                    ("p", n) => Spot::Part(n.parse().unwrap()),
                    ("v", o) => Spot::Option(OptionId(names.id(o))),
                    _ => Spot::Whole,
                },
            ),
        }),
        "point" => Input::Point(match at(2) {
            "cmd" => Some(Pointed::Command(CommandId(names.id(at(3))))),
            "tab" => Some(Pointed::Tab(TabId(names.id(at(3))))),
            "field" => Some(Pointed::Field(FieldId(names.id(at(3))))),
            _ => None,
        }),
        "dstart" => Input::DragStart(FieldId(names.id(at(2))), grip(3)),
        "dmove" => Input::DragMove(grip(2)),
        "dend" => Input::DragEnd,
        "alt" => Input::Alt(at(2) == "1"),
        "tick" => Input::Tick,
        "reset" => {
            return vec![
                Input::Act(Act::Reset),
                Input::Act(Act::Show(StateId(names.id(at(2))))),
            ];
        }
        "act" => Input::Act(act(names, e, &c[2..])),
        other => panic!("no such step: {other}"),
    };
    vec![one]
}

/// What a panel asks of the engine, as the trace writes it.
pub fn act(names: &mut Names, e: &Engine, c: &[String]) -> Act {
    use kit_core::core::say::Say;
    let at = |i: usize| c.get(i).map(String::as_str).unwrap_or("");
    let field = |names: &mut Names| {
        let id = FieldId(names.id(at(1)));
        let place = e.view().any_field(id).expect("no such field");
        let value = value_for(names, &e.view().fields[place].control, at(2));
        (id, value)
    };
    match at(0) {
        "go" => Act::Go(names.goto(at(1)).unwrap()),
        "show" => Act::Show(StateId(names.id(at(1)))),
        "say" => Act::Say(
            Say::Own(Label(names.id(at(1)))),
            tone(at(2)),
            at(3).parse().ok(),
        ),
        "settle" => Act::Settle(names.label(at(1)).map(Say::Own), None),
        "set" => {
            let (id, v) = field(names);
            Act::Set(id, v)
        }
        "put" => {
            let (id, v) = field(names);
            Act::Put(id, v)
        }
        "edit" => Act::Edit(FieldId(names.id(at(1))), at(2) == "1"),
        "fold" => Act::Fold(at(1) == "1"),
        "keep" => Act::Keep(RowId(names.id(at(1)))),
        "again" => Act::Again,
        "prefs" => Act::Settings(None),
        "quiet" => Act::Quiet,
        "forget" => Act::Forget,
        "save" => Act::Save,
        other => panic!("no such act: {other}"),
    }
}
