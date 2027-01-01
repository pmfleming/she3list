//! The panel in a window, worked by hand and by key, with the bare engine beside
//! it.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use frame::unsaid::{nothing_unsaid, watch};
use frame::{FrameEvent, PanelView, text};
use gpui::{
    AnyWindowHandle, Bounds, Entity, EntityInputHandler as _, Focusable as _, Keystroke, Modifiers,
    MouseButton, Pixels, TestAppContext, VisualTestContext, point, px, size,
};
use kit::seam::Track;
use kit_core::core::engine::{Engine, Focus};
use kit_core::core::field::{Control, Field, Value, Zone};
use kit_core::core::ids::{CommandId, FieldId, OptionId};
use kit_core::core::input::{Act, Effect, Grip, Handled, Input, Key, Pointed, Press, Spot, Target};
use kit_core::core::ruler;
use kit_core::core::say::{Say, spoken};
use kit_core::core::text::Selection;
use kit_core::core::view::{Goto, Place};
use kit_core::desk::drive;
use kit_core::desk::words::{self, letters, string};

use crate::garden::{self, Garden};
use crate::looks::is_choice;
use crate::tree;

type View = Entity<PanelView<Garden>>;

/// The panel in a window. Speaks the small language of `garden::Desk`, and more of
/// the hand: `click:tab/…`, `click:field/+`, `/-`, `/2` for an option, `/.1` for a
/// part, `hold` keeps the pointer where it is after a click.
pub struct Desk {
    app: TestAppContext,
    window: AnyWindowHandle,
    view: View,
    /// The bare engine.
    model: garden::Desk,
    /// Where the pointer is.
    pointer: Option<gpui::Point<Pixels>>,
    /// A drag that is on its way: the line, and the field.
    held: Option<(Track, FieldId)>,
    /// A key came while the hand held something. GPUI makes no click of it then,
    /// unless the pointer has moved again.
    disturbed: bool,
    unused: Rc<RefCell<usize>>,
    /// What was not as it should be, by step.
    pub wrong: Vec<String>,
}

impl Drop for Desk {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            self.app.run_until_parked();
            self.app.quit();
        }
    }
}

/// For names that are made while the test runs; there are few.
fn leaked(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

impl Desk {
    /// The panel in this state.
    pub fn open(name: &str) -> Self {
        watch();
        let mut app = TestAppContext::single();
        let model = garden::Desk::open(name);
        // The panel as it is before anything was shown.
        let mut garden = Garden::new(matches!(name, "solo" | "log"));
        garden.broken = name == "broken";
        garden.off = name == "off";
        garden.empty = matches!(name, "empty" | "loading");
        garden.looking = name == "loading";
        if name == "many" {
            garden.picks = vec![0, 1, 2];
        }
        let facts = garden.panel();
        let unused = Rc::new(RefCell::new(0));
        let heard = unused.clone();
        let (view, cx) = app.add_window_view(|_, cx| {
            let view = PanelView::new(facts, garden, cx);
            cx.subscribe(&cx.entity(), move |_, _, event, _| {
                if matches!(event, FrameEvent::Unused(_)) {
                    *heard.borrow_mut() += 1;
                }
            })
            .detach();
            view
        });
        cx.simulate_resize(size(px(1040.), px(815.)));
        let window = cx.update(|window, _| {
            window.activate_window();
            window.window_handle()
        });
        app.executor().advance_clock(Duration::from_millis(1000));
        let mut desk = Self {
            app,
            window,
            view,
            model,
            pointer: None,
            held: None,
            disturbed: false,
            unused,
            wrong: Vec::new(),
        };
        if name != "main" && name != "solo" {
            desk.act(Act::Reset, false);
            desk.act(Act::Show(garden::state(name)), false);
        }
        desk.compare(&format!("open {name}"));
        desk.hear(&format!("open {name}"));
        desk
    }

    fn cx(&mut self) -> VisualTestContext {
        VisualTestContext::from_window(self.window, &self.app)
    }

    fn bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        self.cx().debug_bounds(leaked(selector.to_owned()))
    }

    /// The panel's own part. The model gets it too unless it has had it.
    fn act(&mut self, act: Act, both: bool) {
        if both {
            self.model.act(act.clone());
        }
        let view = self.view.clone();
        self.app
            .update(|cx| view.update(cx, |view, cx| view.act(act, cx)));
        self.app.run_until_parked();
    }

    /// Steps separated by spaces, and a comparison after each.
    pub fn run(&mut self, steps: &str) {
        for step in steps.split_whitespace() {
            self.step(step);
            self.compare(step);
            self.hear(step);
        }
    }

    /// What sleeps says why, and what is told is what was put on.
    fn hear(&mut self, step: &str) {
        nothing_unsaid(step);
        let apart = tree::apart(&mut self.cx());
        assert!(apart.is_empty(), "{step}: {}", apart.join("\n"));
    }

    fn step(&mut self, step: &str) {
        let (what, with) = match step.split_once(':') {
            Some((a, b)) if !b.is_empty() => (a, b.replace('_', " ")),
            _ if matches!(step, "fold" | "settle" | "drop" | "away") => (step, String::new()),
            _ => ("key", step.to_string()),
        };
        match what {
            "key" => self.key(&with),
            "type" => {
                for c in with.chars() {
                    let name = if c == ' ' {
                        "Space".into()
                    } else {
                        c.to_string()
                    };
                    self.key(&name);
                }
            }
            "text" => self.retype(&with),
            "caret" => self.caret(&with),
            "wait" => self.wait(with.parse().unwrap()),
            "row" => {
                let id = garden::row(&with);
                let place = self.bounds(&format!("row-{}", id.0));
                // The buttons of the chosen row stand at its right end.
                let at = place.map(|place| place.origin + point(px(90.), place.size.height / 2.));
                self.click(at, None, Target::Row(id));
            }
            "click" => {
                let (target, over, selector) = self.target(&with);
                let place = self.bounds(&selector);
                let at = place.map(|place| match target {
                    Target::Field(_, Spot::Whole) if selector.starts_with("field-") => {
                        // On its name, not on what it holds.
                        place.origin + point(px(40.), px(20.))
                    }
                    _ => place.center(),
                });
                self.click(at, over, target);
            }
            "point" => {
                let (_, over, selector) = self.target(&with);
                let place = self.bounds(&selector);
                let place = place.unwrap_or_else(|| panic!("{selector} is not drawn"));
                let at = if selector.starts_with("field-") {
                    place.origin + point(px(40.), px(20.))
                } else {
                    place.center()
                };
                self.move_to(at, over);
            }
            "alt" => {
                let alt = with == "down";
                let modifiers = Modifiers {
                    alt,
                    ..Modifiers::default()
                };
                self.cx().simulate_modifiers_change(modifiers);
                self.model.input(Input::Alt(alt));
            }
            "away" => self.away(),
            "drag" => self.drag(&with),
            "drop" => self.drop_it(),
            "edit" => self.act(Act::Edit(garden::field(&with), true), true),
            "tab" => self.act(Act::Tab(garden::tab(&with)), true),
            "show" => self.act(Act::Show(garden::state(&with)), true),
            "go" => self.act(Act::Go(Goto::State(garden::state(&with))), true),
            "fold" => self.act(Act::Fold(true), true),
            "settle" => {
                let view = self.view.clone();
                let settle = |garden: &mut Garden| {
                    let rest = format!("{} rests", garden.names[garden.row]);
                    Act::Settle(Some(Say::UpToDate), Some(garden.label(&rest)))
                };
                let act = settle(&mut self.model.garden);
                let theirs = self
                    .app
                    .update(|cx| view.update(cx, |view, _| settle(view.panel_mut())));
                assert_eq!(act, theirs, "both panels keep the same words");
                self.act(act, true);
            }
            _ => panic!("no step {step}"),
        }
        self.app.run_until_parked();
    }

    // ---- Keys and texts ----

    fn key(&mut self, name: &str) {
        self.disturbed = self.held.is_some();
        let press = garden::press(name);
        let before = *self.unused.borrow();
        let taken = self.model_key(press);
        let keystroke = keystroke(name);
        self.cx().update(|window, cx| {
            window.dispatch_keystroke(keystroke, cx);
        });
        self.app.run_until_parked();
        // What nobody wanted is told once, and nothing else is.
        let told = *self.unused.borrow() - before;
        let nobodys = usize::from(self.model.handled == Handled::ToShell && !taken);
        if told != nobodys {
            self.wrong.push(format!(
                "{name}: the shell heard {told} keys, not {nobodys}"
            ));
        }
    }

    /// A key for the model. Whether its text box took it.
    fn model_key(&mut self, press: Press) -> bool {
        let handled = self.model.input(Input::Key(press));
        if !matches!(handled, Handled::ToText | Handled::ToShell) {
            return false;
        }
        let Some((mut text, at)) = self.model.text_box() else {
            return false;
        };
        let len = text.len();
        let caret = if at.backward { at.start } else { at.end };
        let anchor = if at.backward { at.end } else { at.start };
        let go = |to: usize| {
            if press.shift {
                Selection {
                    start: to.min(anchor),
                    end: to.max(anchor),
                    backward: to < anchor,
                }
            } else {
                Selection::at(to)
            }
        };
        let empty = at.start == at.end;
        if press.alt || press.ctrl || press.meta {
            let all = press.key == Key::Char('a'.into()) && press.ctrl;
            if all && !press.alt {
                self.model.input(Input::Chosen(Selection::all(len)));
                self.model.handled = handled;
            }
            return all;
        }
        let input = match press.key {
            // The end of a line in a note.
            Key::Enter if handled == Handled::ToText => {
                text.splice(at.start..at.end, ['\n'.into()]);
                Some((text, Selection::at(at.start + 1)))
            }
            Key::Char(c) => {
                text.splice(at.start..at.end, [c]);
                Some((text, Selection::at(at.start + 1)))
            }
            Key::Backspace | Key::Delete => {
                let (from, to) = match press.key {
                    _ if !empty => (at.start, at.end),
                    Key::Backspace => (caret.saturating_sub(1), caret),
                    _ => (caret, (caret + 1).min(len)),
                };
                if from == to {
                    return true;
                }
                text.splice(from..to, []);
                Some((text, Selection::at(from)))
            }
            Key::Left if !empty && !press.shift => {
                self.model.input(Input::Chosen(Selection::at(at.start)));
                None
            }
            Key::Right if !empty && !press.shift => {
                self.model.input(Input::Chosen(Selection::at(at.end)));
                None
            }
            Key::Left => {
                self.model.input(Input::Chosen(go(caret.saturating_sub(1))));
                None
            }
            Key::Right => {
                self.model.input(Input::Chosen(go((caret + 1).min(len))));
                None
            }
            Key::Home => {
                self.model.input(Input::Chosen(go(0)));
                None
            }
            Key::End => {
                self.model.input(Input::Chosen(go(len)));
                None
            }
            _ => return false,
        };
        if let Some((text, chosen)) = input {
            self.model.typed(text, chosen);
        }
        self.model.handled = handled;
        true
    }

    /// Everything in the open text is replaced, the way an input method does it.
    fn retype(&mut self, words: &str) {
        let end = letters(words).len();
        self.model.typed(letters(words), Selection::at(end));
        let view = self.view.clone();
        self.cx().update(|window, cx| {
            let field = view.read(cx).open_text();
            if let Some(field) = field {
                field.update(cx, |field, cx| {
                    let all = 0..field.text().encode_utf16().count();
                    field.replace_text_in_range(Some(all), words, window, cx);
                });
            }
        });
        self.app.run_until_parked();
    }

    /// Chooses a part of the open text with the keys. `1-4<` has its caret at 1.
    fn caret(&mut self, span: &str) {
        let (a, b) = span.split_once('-').unwrap();
        let back = b.ends_with('<');
        let (a, b): (usize, usize) = (a.parse().unwrap(), b.trim_end_matches('<').parse().unwrap());
        let (first, then, name) = if back {
            (b, b - a, "Shift+Left")
        } else {
            (a, b - a, "Shift+Right")
        };
        self.key("Home");
        for _ in 0..first {
            self.key("Right");
        }
        for _ in 0..then {
            self.key(name);
        }
    }

    // ---- The hand ----

    /// What a word of the small language means: for the engine when it is pressed,
    /// for the engine when it is pointed at, and on the screen.
    fn target(&self, with: &str) -> (Target, Option<Pointed>, String) {
        let Some((name, spot)) = with.split_once('/') else {
            let id = garden::command(with);
            let view = self.model.engine.view();
            let place = view.command_place(id);
            let holds = place.is_some_and(|at| {
                let command = view.commands[at];
                command.holding.is_some() && command.place == Place::Top
            });
            let selector = if holds {
                format!("switch-Command({})", id.0)
            } else {
                format!("button-{}", id.0)
            };
            return (Target::Command(id), Some(Pointed::Command(id)), selector);
        };
        if name == "tab" {
            let id = garden::tab(spot);
            return (
                Target::Tab(id),
                Some(Pointed::Tab(id)),
                format!("tab-{}", id.0),
            );
        }
        let id = garden::field(name);
        let is_switch = || {
            let fields = &self.model.engine.view().fields;
            let found = fields.iter().find(|field| field.id == id);
            matches!(found.map(|it| &it.control), Some(Control::Switch { .. }))
        };
        let (spot, selector) = match spot {
            "" if is_switch() => (Spot::Whole, format!("switch-Field({}, Whole)", id.0)),
            "" => (Spot::Whole, format!("field-{}", id.0)),
            "+" => (Spot::More, format!("More-{}", id.0)),
            "-" => (Spot::Less, format!("Less-{}", id.0)),
            part if part.starts_with('.') => {
                let part: u32 = part[1..].parse().unwrap();
                (Spot::Part(part), format!("part-{}-{part}", id.0))
            }
            option => {
                let option: u32 = option.parse().unwrap();
                let field = (self.model.engine.view().fields.iter()).find(|it| it.id == id);
                let is_chosen = field.is_some_and(|field| {
                    field.control.value() == Value::Pick(Some(OptionId(option)))
                });
                let which = if is_chosen { "chosen" } else { "option" };
                (
                    Spot::Option(OptionId(option)),
                    format!("{which}-{}-{option}", id.0),
                )
            }
        };
        (Target::Field(id, spot), Some(Pointed::Field(id)), selector)
    }

    /// Whether this row can be pressed now.
    pub fn has_row(&mut self, name: &str) -> bool {
        let selector = format!("row-{}", garden::row(name).0);
        self.bounds(&selector).is_some()
    }

    /// Whether it can be pressed now: it is drawn, and nothing lies over it.
    pub fn is_there(&mut self, with: &str) -> bool {
        let (target, _, selector) = self.target(with);
        let on_question = match target {
            Target::Command(CommandId(id)) => {
                let view = self.model.engine.view();
                let place = view.command_place(CommandId(id));
                place.is_some_and(|at| view.commands[at].place == Place::Question)
            }
            Target::Field(id, _) => {
                let view = self.model.engine.view();
                view.field_place(id, true).is_some()
            }
            _ => false,
        };
        (on_question || !self.model.engine.asks()) && self.bounds(&selector).is_some()
    }

    /// The pointer comes, presses, and goes away again, so that what it is on does
    /// not cover what the status line has to say.
    fn click(&mut self, at: Option<gpui::Point<Pixels>>, over: Option<Pointed>, target: Target) {
        let Some(at) = at else {
            // What is not drawn cannot be pressed, and the engine agrees.
            let before = self.model.engine.clone();
            self.model.input(Input::Press(target));
            if self.model.engine != before {
                self.wrong
                    .push(format!("{target:?} is not drawn, but means something"));
            }
            return;
        };
        let covered = self.model.engine.asks() && !self.belongs_to_question(&target);
        self.move_to(at, over.filter(|_| !covered));
        self.cx().simulate_click(at, Modifiers::default());
        self.model.input(Input::Press(target));
        self.app.run_until_parked();
        self.away();
    }

    fn belongs_to_question(&self, target: &Target) -> bool {
        let view = self.model.engine.view();
        match target {
            Target::Command(id) => (view.command_place(*id))
                .is_some_and(|at| view.commands[at].place == Place::Question),
            Target::Field(id, _) => view.field_place(*id, true).is_some(),
            _ => false,
        }
    }

    fn away(&mut self) {
        self.move_to(point(px(1.), px(1.)), None);
    }

    /// The pointer goes there, and is on this then.
    fn move_to(&mut self, at: gpui::Point<Pixels>, over: Option<Pointed>) {
        self.cx()
            .simulate_mouse_move(at, None, Modifiers::default());
        // One that stays where it is has nothing to say.
        if self.pointer.replace(at) != Some(at) {
            self.model.input(Input::Point(over));
        }
        self.app.run_until_parked();
    }

    /// `field/x/beyond`: the hand holds the line of the field at `x` of 200, so far
    /// above or below it.
    fn drag(&mut self, with: &str) {
        let (name, x) = with.split_once('/').unwrap();
        let (x, beyond) = x.split_once('/').unwrap_or((x, "0"));
        let (x, beyond): (f32, f32) = (x.parse().unwrap(), beyond.parse().unwrap());
        let id = garden::field(name);
        let first = self.held.is_none();
        let track = match self.held {
            Some((track, _)) => track,
            None => {
                let selector = format!("track-{}", id.0);
                let bounds = self.bounds(&selector);
                let bounds = bounds.unwrap_or_else(|| panic!("{selector} is not drawn"));
                Track {
                    bounds,
                    picture: false,
                }
            }
        };
        let line = track.bounds;
        let along = line.size.width * (x / 200.);
        let down = if beyond > 0. {
            line.size.height + px(beyond)
        } else {
            line.size.height / 2.
        };
        let at = line.origin + point(along, down);
        let grip = track.grip(at);
        let grip = Grip {
            point: ruler::Point {
                x: grip.x,
                width: grip.width,
            },
            y: grip.y,
            beyond: grip.beyond,
            picture: grip.picture,
        };
        if first {
            self.move_to(at, Some(Pointed::Field(id)));
            self.cx()
                .simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
            self.model.input(Input::DragStart(id, grip));
            self.held = Some((track, id));
        } else {
            self.cx()
                .simulate_mouse_move(at, MouseButton::Left, Modifiers::default());
            self.disturbed = false;
            self.model.input(Input::DragMove(grip));
        }
    }

    fn drop_it(&mut self) {
        let Some((track, id)) = self.held.take() else {
            return;
        };
        self.cx().simulate_mouse_up(
            track.bounds.center(),
            MouseButton::Left,
            Modifiers::default(),
        );
        self.model.input(Input::DragEnd);
        if !std::mem::take(&mut self.disturbed) {
            // The click that GPUI makes of it means nothing any more.
            self.model
                .input(Input::Press(Target::Field(id, Spot::Whole)));
        }
        self.app.run_until_parked();
        self.away();
    }

    // ---- Time ----

    fn wait(&mut self, by: u64) {
        let until = self.model.now + by;
        while let Some(due) = self.model.engine.next_due().filter(|due| *due <= until) {
            self.model.now = due.max(self.model.now + 1).min(until);
            self.model.input(Input::Tick);
            if self.model.now == until {
                break;
            }
        }
        self.model.now = until;
        self.model.input(Input::Tick);
        self.app.executor().advance_clock(Duration::from_millis(by));
        self.app.run_until_parked();
    }

    // ---- Comparing ----

    /// The engine behind the screen, and its panel.
    fn theirs(&self) -> (Engine, Garden, u64) {
        let view = self.view.clone();
        self.app.read(|cx| {
            let it = view.read(cx);
            (it.engine().clone(), it.panel().clone(), it.now(cx))
        })
    }

    fn compare(&mut self, step: &str) {
        let mut wrong = Vec::new();
        self.compare_engines(&mut wrong);
        self.compare_screen(&mut wrong);
        let wrong = wrong
            .into_iter()
            .map(|what| format!("after {step}: {what}"));
        self.wrong.extend(wrong);
    }

    fn compare_engines(&mut self, wrong: &mut Vec<String>) {
        let (mut theirs, mut garden, now) = self.theirs();
        let mut ours = self.model.clone();
        if now != ours.now {
            wrong.push(format!("it is {now}, not {}", ours.now));
        }
        // Time passes in the frame only when something is due.
        ours.input(Input::Tick);
        drive(&mut theirs, &mut garden, now, Input::Tick);
        if theirs != ours.engine {
            let (ours, theirs) = (format!("{:#?}", ours.engine), format!("{theirs:#?}"));
            let differ = ours.lines().zip(theirs.lines()).filter(|(a, b)| a != b);
            let differ: Vec<_> = differ
                .take(6)
                .map(|(a, b)| format!("{} is {}", a.trim(), b.trim()))
                .collect();
            wrong.push(format!("the engines differ: {}", differ.join("; ")));
        }
        if garden.heard != ours.garden.heard {
            let tail = |heard: &[Effect]| format!("{:?}", &heard[heard.len().saturating_sub(4)..]);
            wrong.push(format!(
                "the panels heard different things: {} is {}",
                tail(&ours.garden.heard),
                tail(&garden.heard)
            ));
        }
    }

    fn compare_screen(&mut self, wrong: &mut Vec<String>) {
        let (engine, garden, _) = self.theirs();
        let mut expect = |this: &mut Self, selector: String, there: bool| {
            if this.bounds(&selector).is_some() != there {
                let not = if there { "not " } else { "" };
                wrong.push(format!("{selector} is {not}drawn"));
            }
        };
        let mut said = words::sentence(&garden, &engine.line().say);
        if let Some(left) = engine.seconds_left() {
            said = said.replace("{left}", &left.to_string());
        }
        expect(self, format!("says-{said}"), true);

        // The list: its rows, the chosen one, and the marker on it.
        let has_list = engine.view().search.is_some();
        for id in 0..garden::ROWS.len() as u32 {
            let row = engine.view().rows.iter().find(|row| row.id.0 == id);
            let shown = has_list && row.is_some_and(|row| !row.hidden);
            let chosen = shown && engine.selected().is_some_and(|row| row.0 == id);
            let marked = chosen && engine.focus() == Focus::List && !engine.asks();
            expect(self, format!("row-{id}"), shown);
            expect(self, format!("chosen-row-{id}"), chosen);
            expect(
                self,
                format!("marker-row-{id}"),
                marked && !engine.in_settings(),
            );
        }

        // The page: its tab, its commands, its fields.
        let page = engine.page_seen();
        expect(self, "page".into(), page || !has_list);
        expect(self, "question".into(), engine.asks());
        for tab in &engine.view().tabs {
            let open = engine.view().open_tab == Some(tab.id);
            expect(self, format!("tab-{}", tab.id.0), page);
            expect(self, format!("open-tab-{}", tab.id.0), page && open);
        }
        for command in &engine.view().commands {
            let shown = match command.place {
                Place::Page => page,
                Place::Question => engine.asks(),
                Place::Tab(tab) => page && engine.view().open_tab == Some(tab),
                _ => continue,
            };
            expect(self, format!("button-{}", command.id.0), shown);
        }
        for (place, field) in engine.view().fields.iter().enumerate() {
            let id = field.id.0;
            let on_question = field.zone == Zone::Question;
            let shown = on_question || engine.field_seen(place);
            let here = engine.focus() == Focus::Field && engine.field_place() == Some(place);
            let open = here && engine.edit().is_some();
            // One field may stand on the page and on the question over it.
            if engine
                .view()
                .fields
                .iter()
                .filter(|it| it.id == field.id)
                .count()
                > 1
            {
                continue;
            }
            expect(self, format!("field-{id}"), shown);
            expect(self, format!("marker-{id}"), shown && here && !open);
            expect(self, format!("open-{id}"), shown && open);
            if !shown {
                continue;
            }
            for selector in shows(&garden, field) {
                expect(self, selector, true);
            }
        }
        self.compare_texts(&engine, wrong);
    }

    /// Every text box holds what the engine holds, and the right one has the
    /// keyboard.
    fn compare_texts(&mut self, engine: &Engine, wrong: &mut Vec<String>) {
        let view = self.view.clone();
        let open = match engine.focus() {
            Focus::Search if engine.view().search.is_some() => Some(None),
            Focus::Field if engine.edit().is_some() => (engine.marked())
                .filter(|field| field.control.is_words())
                .map(|field| Some((field.id, field.zone == Zone::Question))),
            _ => None,
        };
        self.cx().update(|window, cx| {
            let panel = view.read(cx);
            let mut boxes = vec![(None, panel.search_box().clone(), engine.search())];
            for field in &engine.view().fields {
                let Control::Words { text, chosen, .. } = &field.control else {
                    continue;
                };
                let key = (field.id, field.zone == Zone::Question);
                match panel.text_box(key.0, key.1) {
                    Some(it) => boxes.push((Some(key), it.clone(), (text, *chosen))),
                    None => wrong.push(format!("{key:?} has no text box")),
                }
            }
            for (key, field, (text, chosen)) in boxes {
                let name = format!("the text of {key:?}");
                let is_open = open == Some(key);
                let field = field.read(cx);
                if text::in_lines(field.text()) != string(text) {
                    wrong.push(format!(
                        "{name} is {:?}, not {:?}",
                        field.text(),
                        string(text)
                    ));
                }
                let focused = field.focus_handle(cx).is_focused(window);
                if focused != is_open {
                    wrong.push(format!("{name} has the keyboard: {focused}"));
                }
                if is_open {
                    let buffer = field.buffer();
                    let theirs =
                        text::selection(field.text(), buffer.selection(), buffer.is_reversed());
                    let ours = Selection {
                        backward: chosen.backward && chosen.start != chosen.end,
                        ..chosen
                    };
                    if theirs != ours {
                        wrong.push(format!("{name} has {theirs:?} chosen, not {ours:?}"));
                    }
                }
            }
            let keys = panel.focus_handle(cx).is_focused(window);
            if keys != open.is_none() {
                wrong.push(format!("the panel itself has the keyboard: {keys}"));
            }
        });
    }

    /// Facts that are not so, in the language of `garden::Desk`, about the engine
    /// behind the screen; and all that was wrong on the way here.
    pub fn wrong(&mut self, facts: &str) -> Vec<String> {
        let (engine, garden, now) = self.theirs();
        let desk = garden::Desk {
            engine,
            garden,
            now,
            handled: self.model.handled,
            last: None,
        };
        let mut wrong = std::mem::take(&mut self.wrong);
        wrong.extend(desk.wrong(facts));
        wrong
    }

    /// Fails with everything that was wrong.
    pub fn check(&mut self, facts: &str) {
        let wrong = self.wrong(facts);
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    /// Whether the keys are lit on the screen's side; the engines are the same.
    pub fn keys_are_lit(&self) -> bool {
        self.theirs().0.keys_are_lit()
    }

    /// The panel's window is not the active one any more.
    pub fn leave(&mut self) {
        self.cx().deactivate_window();
        self.model.input(Input::Alt(false));
        self.app.run_until_parked();
        self.compare("leave");
    }

    /// Redraws a state in both.
    pub fn reword(&mut self, old: &str, new: &str) {
        let view = self.view.clone();
        let reword = |garden: &mut Garden| {
            let label = garden.label(old);
            garden.reword(label, new);
        };
        reword(&mut self.model.garden);
        self.app.update(|cx| {
            view.update(cx, |view, cx| {
                reword(view.panel_mut());
                cx.notify();
            })
        });
        self.app.run_until_parked();
        self.compare("reword");
    }
}

/// The names under which the value of a field is on the screen.
fn shows(garden: &Garden, field: &Field) -> Vec<String> {
    let id = field.id.0;
    if field.mixed {
        return Vec::new();
    }
    match &field.control {
        control if is_choice(control) => {
            let Control::Pick {
                options, chosen, ..
            } = control
            else {
                return Vec::new();
            };
            let name = |option: OptionId| {
                let which = if Some(option) == *chosen {
                    "chosen"
                } else {
                    "option"
                };
                format!("{which}-{id}-{}", option.0)
            };
            options.iter().map(|option| name(option.id)).collect()
        }
        Control::Switch { on } => {
            let on = if *on { "On" } else { "Off" };
            vec![format!("shows-{id}-{on}")]
        }
        // Compared as texts.
        Control::Words { .. } => Vec::new(),
        Control::Address { parts, .. } => {
            let parts: Vec<_> = (parts.iter())
                .map(|part| part.map(|part| part.to_string()).unwrap_or_default())
                .collect();
            let (network, parts) = parts.split_last().unwrap();
            vec![format!("shows-{id}-{}/{network}", parts.join("."))]
        }
        _ => vec![format!(
            "shows-{id}-{}",
            words::value(garden, &spoken(field))
        )],
    }
}

/// A key as GPUI names it: `Alt+x` is `alt-x`.
fn keystroke(name: &str) -> Keystroke {
    let (held, key) = match name.rsplit_once('+') {
        Some((held, key)) if !key.is_empty() => (Some(held), key),
        _ => (None, name),
    };
    let mut modifiers = Modifiers::default();
    for one in held.unwrap_or_default().split('+') {
        match one {
            "Alt" => modifiers.alt = true,
            "Ctrl" => modifiers.control = true,
            "Shift" => modifiers.shift = true,
            _ => {}
        }
    }
    let capital = key.len() == 1 && key != key.to_lowercase();
    Keystroke {
        modifiers,
        key: key.to_lowercase(),
        key_char: capital.then(|| key.to_owned()),
    }
}
