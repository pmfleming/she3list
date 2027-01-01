//! The view: input to the engine, and the state of the screen that the engine does
//! not have.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, Bounds, ClipboardItem, Context, Entity, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, Pixels, Point, ScrollHandle, Subscription, Task, Window, WindowId, px,
};
use kit::scroll::reveal;
use kit::seam::{
    Event, Grip as KitGrip, Hand, Key as KitKey, KeyAnswer, KeyPress, Part, Spot as KitSpot, Track,
};
use kit::text_field::{TextField, TextFieldEvent};
use kit::tokens::{space, text as steps};
use kit_core::core::engine::{Engine, Focus};
use kit_core::core::field::{Control, Field, Layout, Zone};
use kit_core::core::ids::{CommandId, FieldId, OptionId, RowId, StateId, TabId};
use kit_core::core::input::{Act, Effect, Grip, Handled, Input, Key, Pointed, Press, Spot, Target};
use kit_core::core::say::{Say, Tone};
use kit_core::core::text::Selection;
use kit_core::core::view::{Panel, Role, View};
use kit_core::core::{layout, ruler};
use kit_core::desk::words::{letters, string};
use kit_core::desk::{Host, begin, drive};

use crate::buttons::Buttons;
use crate::looks::Looks;
use crate::meant::{Aim, By, Late, Marked, Meant};
use crate::text;
use crate::words;

/// What the frame tells the window it is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameEvent {
    /// Neither the engine nor an open text wanted this key. Escape closes the
    /// panel.
    Unused(KeyPress),
    /// The panel is this wide now.
    Width(Pixels),
    /// The log is asked for, which a panel without settings has outside.
    OpenLog,
    /// A changed draft was dropped and nobody was told, see question 1 in
    /// `ENGINE.md`.
    DraftLost(FieldId),
}

/// A text box: the number of its field, and whether it stands on a question.
type BoxId = (u32, bool);

/// What the hand holds.
struct Held {
    track: Track,
    last: Grip,
}

/// What was on the screen after the last input. What differs now decides what is
/// scrolled.
#[derive(Default, PartialEq, Clone)]
struct Seen {
    state: Option<StateId>,
    row: Option<RowId>,
    tab: Option<TabId>,
    marked: Option<usize>,
    /// The chosen option of every long list.
    reels: Vec<(u32, Option<OptionId>)>,
}

/// What is to be brought into view once it is drawn.
#[derive(Default, Clone, Copy)]
pub(crate) struct ToShow {
    pub row: bool,
    pub field: bool,
}

/// A panel in the shared frame. It fills the window it is in.
pub struct PanelView<P: Looks> {
    pub(crate) engine: Engine,
    pub(crate) panel: P,
    started: Instant,
    pub(crate) keys: FocusHandle,
    pub(crate) search: Entity<TextField>,
    boxes: HashMap<BoxId, Entity<TextField>>,
    /// The uppermost part under the pointer.
    under: Option<Part>,
    /// Which of them the engine was told last.
    pointed: Option<Part>,
    /// The engine had another input since. That may have ended what it knew about
    /// the pointer.
    pointed_is_old: bool,
    /// Where the pointer was seen last.
    pointer: Option<Point<Pixels>>,
    held: Option<Held>,
    /// The picture under the pointer, and where on it.
    over: Option<(FieldId, KitGrip)>,
    pub(crate) list: ScrollHandle,
    pub(crate) page: ScrollHandle,
    reels: HashMap<u32, ScrollHandle>,
    /// Where the fields of the page were drawn.
    pub(crate) places: Rc<RefCell<HashMap<u32, Bounds<Pixels>>>>,
    pub(crate) revealed: HashSet<u32>,
    seen: Seen,
    aim: Aim,
    buttons: Buttons,
    pub(crate) to_show: ToShow,
    width: Pixels,
    timer: Option<Task<()>>,
    /// The window it is drawn in. A panel that is opened again gets a new one.
    window: Option<(WindowId, Subscription)>,
}

impl<P: Looks> EventEmitter<FrameEvent> for PanelView<P> {}

impl<P: Looks> Focusable for PanelView<P> {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.keys.clone()
    }
}

/// The panel, with a list of what the engine told it.
struct Heard<'a, P> {
    panel: &'a mut P,
    effects: Vec<Effect>,
}

impl<P: Host> Host for Heard<'_, P> {
    fn draw(&mut self, state: StateId) -> View {
        self.panel.draw(state)
    }

    fn hear(&mut self, engine: &Engine, effect: &Effect) -> Vec<Act> {
        self.effects.push(effect.clone());
        self.panel.hear(engine, effect)
    }
}

fn press(press: KeyPress) -> Press {
    let key = match press.key {
        KitKey::Char(letter) => Key::Char(letter.into()),
        KitKey::Enter => Key::Enter,
        KitKey::Escape => Key::Escape,
        KitKey::Tab => Key::Tab,
        KitKey::Backspace => Key::Backspace,
        KitKey::Delete => Key::Delete,
        KitKey::Up => Key::Up,
        KitKey::Down => Key::Down,
        KitKey::Left => Key::Left,
        KitKey::Right => Key::Right,
        KitKey::Home => Key::Home,
        KitKey::End => Key::End,
        KitKey::PageUp => Key::PageUp,
        KitKey::PageDown => Key::PageDown,
        KitKey::F(number) => Key::F(number),
        KitKey::Other => Key::Other,
    };
    Press {
        key,
        shift: press.shift,
        ctrl: press.ctrl,
        alt: press.alt,
        meta: press.meta,
    }
}

fn grip(track: &Track, at: Point<Pixels>) -> Grip {
    let grip = track.grip(at);
    Grip {
        point: ruler::Point {
            x: grip.x,
            width: grip.width,
        },
        y: grip.y,
        beyond: grip.beyond,
        picture: grip.picture,
    }
}

fn on_question(field: &Field) -> bool {
    field.zone == Zone::Question
}

impl<P: Looks> PanelView<P> {
    /// Opens the panel on its first state. `facts` are its fixed ones.
    pub fn new(facts: Panel, panel: P, cx: &mut Context<Self>) -> Self {
        let hint = panel.search_hint();
        let search = cx.new(|cx| {
            TextField::new(cx)
                .placeholder(hint.clone())
                .label(hint)
                .spec(steps::SEARCH)
        });
        cx.subscribe(&search, |view, _, event, cx| view.on_search(*event, cx))
            .detach();
        let mut view = Self {
            engine: Engine::new(facts),
            panel,
            started: cx.background_executor().now(),
            keys: cx.focus_handle(),
            search,
            boxes: HashMap::new(),
            under: None,
            pointed: None,
            pointed_is_old: false,
            pointer: None,
            held: None,
            over: None,
            list: ScrollHandle::new(),
            page: ScrollHandle::new(),
            reels: HashMap::new(),
            places: Rc::default(),
            revealed: HashSet::new(),
            seen: Seen::default(),
            aim: Aim::default(),
            buttons: Buttons::default(),
            to_show: ToShow::default(),
            width: px(0.),
            timer: None,
            window: None,
        };
        begin(&mut view.engine, &mut view.panel, 0);
        view.follow(Vec::new(), cx);
        view
    }

    /// The engine, to read.
    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// The panel, to read.
    pub fn panel(&self) -> &P {
        &self.panel
    }

    /// The panel. What is changed here is seen once the engine draws it again,
    /// after an [`Self::act`] such as [`Act::Show`].
    pub fn panel_mut(&mut self) -> &mut P {
        &mut self.panel
    }

    /// The search box, for tests.
    pub fn search_box(&self) -> &Entity<TextField> {
        &self.search
    }

    /// The box of a text field, once it was on the screen.
    pub fn text_box(&self, field: FieldId, question: bool) -> Option<&Entity<TextField>> {
        self.boxes.get(&(field.0, question))
    }

    /// The text box that is open now, for tests.
    pub fn open_text(&self) -> Option<Entity<TextField>> {
        self.open_box().map(|(open, _)| open)
    }

    /// The width the panel wants now.
    pub fn width(&self) -> Pixels {
        self.width
    }

    /// The engine's time: milliseconds since the panel was made.
    pub fn now(&self, cx: &App) -> u64 {
        let passed = cx.background_executor().now() - self.started;
        passed.as_millis() as u64
    }

    /// The panel's own part: something happened to its record.
    pub fn act(&mut self, act: Act, cx: &mut Context<Self>) {
        self.input(Input::Act(act), cx);
    }

    /// Looks for these words, as if they had been typed into the search.
    pub fn look_for(&mut self, words: &str, cx: &mut Context<Self>) {
        let text = letters(words);
        let input = Input::Search {
            folded: text::folded_letters(words),
            chosen: Selection::at(text.len()),
            text,
        };
        self.input(input, cx);
    }

    /// Chooses a row, as if it had been pressed.
    pub fn choose(&mut self, row: RowId, cx: &mut Context<Self>) {
        self.input(Input::Press(Target::Row(row)), cx);
    }

    /// Hands an input to the engine and brings the screen up to its answer.
    fn input(&mut self, input: Input, cx: &mut Context<Self>) -> Handled {
        self.pointed_is_old = !matches!(input, Input::Point(_));
        let by = By::of(&input);
        let now = self.now(cx);
        self.panel.clock(now);
        let mut heard = Heard {
            panel: &mut self.panel,
            effects: Vec::new(),
        };
        let handled = drive(&mut self.engine, &mut heard, now, input);
        let effects = heard.effects;
        let meant = Meant::of(&self.engine);
        let asks = self.panel.asks(&self.engine, meant);
        self.aim.after(by, now, Marked { meant, asks });
        let asks = |meant| self.panel.asks(&self.engine, meant);
        self.buttons.after(by, now, &self.engine, asks);
        self.follow(effects, cx);
        handled
    }

    /// Does the panel keep this key, as what it was meant for is gone?
    fn is_kept(&mut self, press: Press, cx: &mut Context<Self>) -> bool {
        let now = self.now(cx);
        let late = self.aim.is_late(now, press, &self.engine);
        let (Late::More(meant) | Late::Last(meant)) = late else {
            return false;
        };
        self.panel.clock(now);
        let Some(acts) = self.panel.lost(meant) else {
            return false;
        };
        for act in acts {
            self.input(Input::Act(act), cx);
        }
        self.aim.kept(late, now);
        true
    }

    /// Is this press kept, as its button did something else until just now?
    fn is_press_kept(&mut self, id: CommandId, cx: &mut Context<Self>) -> bool {
        let now = self.now(cx);
        let late = self.buttons.is_late(now, id, &self.engine);
        self.buttons.pressed(id, &self.engine);
        if !late {
            return false;
        }
        self.panel.clock(now);
        let acts = self.panel.lost(Meant::Button(id));
        let acts = acts.unwrap_or_else(|| {
            let say = Say::Own(words::CHANGED);
            vec![Act::Say(say, Tone::Why, None)]
        });
        for act in acts {
            self.input(Input::Act(act), cx);
        }
        true
    }

    // ---- Keys and texts ----

    /// A key, before any text box sees it.
    pub(crate) fn on_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> KeyAnswer {
        let key = KeyPress::from(event);
        self.over(None, cx);
        let press = press(key);
        if self.is_kept(press, cx) {
            return KeyAnswer::Used;
        }
        let handled = self.input(Input::Key(press), cx);
        let to_shell = match handled {
            Handled::Used | Handled::NotNow => return KeyAnswer::Used,
            Handled::ToText => false,
            Handled::ToShell => true,
        };
        // A key that is nobody's still belongs to an open text, such as Ctrl C.
        let taken = self.open_box().is_some_and(|(field, note)| {
            field.update(cx, |field, cx| {
                if note && key.key == KitKey::Enter && !to_shell {
                    field.insert(&text::line_end(), window, cx);
                    return true;
                }
                field.take_key(event, window, cx)
            })
        });
        if to_shell && !taken {
            cx.emit(FrameEvent::Unused(key));
        }
        // The text box has had it. It must not come by a second time.
        KeyAnswer::Used
    }

    /// The text box that gets what the engine leaves to a text, and whether it is
    /// that of a note.
    fn open_box(&self) -> Option<(Entity<TextField>, bool)> {
        match self.engine.focus() {
            Focus::Search if self.engine.view().search.is_some() => {
                Some((self.search.clone(), false))
            }
            Focus::Field if self.engine.edit().is_some() => {
                let field = self.engine.marked()?;
                let open = self.boxes.get(&(field.id.0, on_question(field)))?;
                Some((open.clone(), field.control.is_note()))
            }
            _ => None,
        }
    }

    /// What must have GPUI's focus now.
    pub(crate) fn wanted_focus(&self, cx: &App) -> FocusHandle {
        match self.open_box() {
            Some((field, _)) => field.focus_handle(cx),
            None => self.keys.clone(),
        }
    }

    fn on_search(&mut self, event: TextFieldEvent, cx: &mut Context<Self>) {
        let (words, chosen) = self.read(&self.search, false, cx);
        match event {
            TextFieldEvent::Changed => {
                let input = Input::Search {
                    folded: text::folded_letters(&words),
                    text: letters(&words),
                    chosen,
                };
                self.input(input, cx);
            }
            TextFieldEvent::Moved => {
                if self.engine.focus() == Focus::Search {
                    self.input(Input::Chosen(chosen), cx);
                }
            }
            TextFieldEvent::Pressed => {
                self.input(Input::IntoSearch, cx);
                if self.engine.focus() == Focus::Search {
                    self.input(Input::Chosen(chosen), cx);
                }
            }
        }
    }

    fn on_text(&mut self, id: BoxId, event: TextFieldEvent, cx: &mut Context<Self>) {
        let Some(field) = self.boxes.get(&id).cloned() else {
            return;
        };
        let open = |view: &Self| view.open_box().is_some_and(|(open, _)| open == field);
        let note = open(self) && self.open_box().is_some_and(|(_, note)| note);
        let (words, chosen) = self.read(&field, note, cx);
        match event {
            TextFieldEvent::Changed if open(self) => {
                let input = Input::Typed {
                    text: letters(&words),
                    chosen,
                };
                self.input(input, cx);
            }
            // Nobody may write into a text that is not open.
            TextFieldEvent::Changed => self.follow(Vec::new(), cx),
            TextFieldEvent::Moved if open(self) => {
                self.input(Input::Chosen(chosen), cx);
            }
            TextFieldEvent::Moved => {}
            TextFieldEvent::Pressed => {
                self.input(Input::Press(Target::Field(FieldId(id.0), Spot::Whole)), cx);
                if open(self) {
                    self.input(Input::Chosen(chosen), cx);
                }
            }
        }
    }

    /// The text in a box and what is selected of it, as the engine counts.
    fn read(&self, field: &Entity<TextField>, note: bool, cx: &App) -> (String, Selection) {
        let buffer = field.read(cx).buffer();
        let words = buffer.text().to_owned();
        let chosen = text::selection(&words, buffer.selection(), buffer.is_reversed());
        (if note { text::in_lines(&words) } else { words }, chosen)
    }

    // ---- The hand ----

    pub(crate) fn on_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Press(Part::Command(id)) if self.is_press_kept(CommandId(id), cx) => {}
            Event::Press(part) => {
                let input = match part {
                    Part::Search => Input::IntoSearch,
                    Part::Command(id) => Input::Press(Target::Command(CommandId(id))),
                    Part::Tab(id) => Input::Press(Target::Tab(TabId(id))),
                    Part::Row(id) => Input::Press(Target::Row(RowId(id))),
                    Part::Tick(id) => Input::Press(Target::Tick(RowId(id))),
                    Part::Field(id, spot) => {
                        let spot = match spot {
                            KitSpot::Whole => Spot::Whole,
                            KitSpot::Option(id) => Spot::Option(OptionId(id)),
                            KitSpot::Less => Spot::Less,
                            KitSpot::More => Spot::More,
                            KitSpot::Part(at) => Spot::Part(at),
                        };
                        Input::Press(Target::Field(FieldId(id), spot))
                    }
                };
                self.input(input, cx);
            }
            Event::Point(part) => {
                self.under.get_or_insert(part);
            }
            Event::Over(id, track, at) => {
                self.over.get_or_insert((FieldId(id), track.grip(at)));
            }
            // What lies above reports first, and the hand holds one thing.
            Event::Grab(..) if self.held.is_some() => {}
            Event::Grab(id, track, at) => {
                self.over(None, cx);
                let last = grip(&track, at);
                self.held = Some(Held { track, last });
                self.input(Input::DragStart(FieldId(id), last), cx);
            }
        }
    }

    pub(crate) fn on_hand(&mut self, hand: Hand, cx: &mut Context<Self>) {
        match (hand, &mut self.held) {
            (Hand::Moved { at, held: true }, Some(held)) => {
                let now = grip(&held.track, at);
                if now != held.last {
                    held.last = now;
                    self.input(Input::DragMove(now), cx);
                }
            }
            // Let go here, or before that outside the window.
            (Hand::LetGo | Hand::Moved { .. }, Some(_)) => {
                self.held = None;
                self.input(Input::DragEnd, cx);
            }
            (Hand::Moved { at, .. }, None) => {
                if self.pointer.replace(at) != Some(at) {
                    // What is here speaks after this.
                    self.under = None;
                    self.over = None;
                    self.point_soon(cx);
                }
            }
            (Hand::Left, _) => {
                self.under = None;
                self.over = None;
                self.pointer = None;
                self.point_soon(cx);
            }
            (Hand::LetGo, None) => {}
        }
    }

    pub(crate) fn on_alt(&mut self, down: bool, cx: &mut Context<Self>) {
        self.input(Input::Alt(down), cx);
    }

    /// Tells the engine what the pointer is on once every part has said whether it
    /// is under it. Only a pointer that moves has something to say: what is drawn
    /// under one that rests, or a key, must not make it speak.
    fn point_soon(&self, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, |view, cx| view.point(cx));
        });
    }

    fn over(&mut self, over: Option<(FieldId, KitGrip)>, cx: &mut Context<Self>) {
        if self.panel.over(over) {
            cx.notify();
        }
    }

    fn point(&mut self, cx: &mut Context<Self>) {
        if self.held.is_none() {
            self.over(self.over, cx);
        }
        let part = match self.under {
            // Every part of a field speaks for the field.
            Some(Part::Field(id, _)) => Some(Part::Field(id, KitSpot::Whole)),
            Some(part @ (Part::Command(_) | Part::Tab(_))) => Some(part),
            _ => None,
        };
        if self.held.is_some() || (part == self.pointed && !self.pointed_is_old) {
            return;
        }
        self.pointed = part;
        let pointed = part.and_then(|part| match part {
            Part::Command(id) => Some(Pointed::Command(CommandId(id))),
            Part::Tab(id) => Some(Pointed::Tab(TabId(id))),
            Part::Field(id, _) => Some(Pointed::Field(FieldId(id))),
            _ => None,
        });
        self.input(Input::Point(pointed), cx);
    }

    // ---- What follows from an input ----

    /// Does what the engine told, and gives the screen its new state.
    fn follow(&mut self, effects: Vec<Effect>, cx: &mut Context<Self>) {
        let mut fresh = false;
        for effect in effects {
            match effect {
                Effect::IsShown { .. } => {
                    fresh = true;
                    self.revealed.clear();
                }
                Effect::Reveal(field, shown) => {
                    if shown {
                        self.revealed.insert(field.0);
                    } else {
                        self.revealed.remove(&field.0);
                    }
                }
                Effect::ScrollPage(down) => self.scroll_page(down),
                Effect::OpenLog => cx.emit(FrameEvent::OpenLog),
                Effect::DraftLost(field) => cx.emit(FrameEvent::DraftLost(field)),
                Effect::Command { id, .. } => self.copy(id, cx),
                _ => {}
            }
        }
        self.panel.seen(&self.engine);
        self.fill_boxes(cx);
        self.scroll_for(fresh);
        let width = layout::width(self.engine.view().shape, self.engine.is_shut());
        let width = px(width as f32);
        if width != self.width {
            self.width = width;
            cx.emit(FrameEvent::Width(width));
        }
        self.wait(cx);
        cx.notify();
    }

    fn copy(&self, id: CommandId, cx: &App) {
        let view = self.engine.view();
        let command = view.command_place(id).map(|place| view.commands[place]);
        if command.is_some_and(|command| command.role == Role::Copy)
            && let Some(words) = self.panel.copied(id)
        {
            cx.write_to_clipboard(ClipboardItem::new_string(words));
        }
    }

    /// Gives every text box the text and the selection the engine has for it.
    fn fill_boxes(&mut self, cx: &mut Context<Self>) {
        let fill = |field: &Entity<TextField>, words: &str, chosen: Selection, cx: &mut App| {
            field.update(cx, |field, cx| {
                if field.text() != words {
                    field.set_text(words, cx);
                }
                field.choose(text::bytes(words, chosen), chosen.backward, cx);
            });
        };
        let (words, chosen) = self.engine.search();
        let words = string(words);
        let asleep = self.why_no_search();
        // A panel without a search still has the box for it, which nobody sees.
        let shown = self.engine.view().search.is_some();
        fill(&self.search, &words, chosen, cx);
        self.search.update(cx, |search, cx| {
            search.set_asleep(asleep, cx);
            search.set_shown(shown, cx);
        });

        let open = match self.engine.focus() {
            Focus::Field if self.engine.edit().is_some() => self.engine.field_place(),
            _ => None,
        };
        for (place, field) in self.engine.view().fields.iter().enumerate() {
            let Control::Words { text, chosen, note } = &field.control else {
                continue;
            };
            let id = (field.id.0, on_question(field));
            let asleep = self.why_off(field);
            let shown = self.revealed.contains(&field.id.0);
            let entry = self.boxes.entry(id).or_insert_with(|| {
                let look = self.panel.field(field.id);
                let name = self.panel.text(field.name);
                let made = cx.new(|cx| {
                    let made = TextField::new(cx).label(name).placeholder(look.placeholder);
                    let made = if *note {
                        made.spec(steps::STATUS)
                    } else {
                        made
                    };
                    let made = if field.secret { made.secret() } else { made };
                    if look.centred { made.centred() } else { made }
                });
                cx.subscribe(&made, move |view, _, event, cx| {
                    view.on_text(id, *event, cx)
                })
                .detach();
                made
            });
            entry.update(cx, |field, cx| field.set_asleep(asleep, cx));
            let words = string(text);
            let words = if *note {
                text::on_one_line(&words)
            } else {
                words
            };
            // At rest the beginning is seen.
            let chosen = if open == Some(place) {
                *chosen
            } else {
                Selection::at(0)
            };
            fill(entry, &words, chosen, cx);
            if field.secret {
                entry.update(cx, |field, cx| field.reveal(shown, cx));
            }
        }
    }

    /// Wakes up when the engine or the panel has something due.
    fn wait(&mut self, cx: &mut Context<Self>) {
        let due = [self.engine.next_due(), self.panel.next_due()];
        self.timer = due.into_iter().flatten().min().map(|due| {
            let left = due.saturating_sub(self.now(cx)).max(1);
            let timer = cx.background_executor().timer(Duration::from_millis(left));
            cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |view, cx| view.wake(cx));
            })
        });
    }

    fn wake(&mut self, cx: &mut Context<Self>) {
        self.input(Input::Tick, cx);
        let now = self.now(cx);
        for act in self.panel.wake(now) {
            self.input(Input::Act(act), cx);
        }
        self.wait(cx);
    }

    // ---- Scrolling ----

    fn scroll_page(&self, down: bool) {
        let step = px(if down { 1. } else { -1. } * layout::PAGE_STEP as f32);
        let mut offset = self.page.offset();
        let most = self.page.max_offset().y;
        offset.y = -(-offset.y + step).clamp(px(0.), most);
        self.page.set_offset(offset);
    }

    pub(crate) fn reel(&self, field: FieldId) -> ScrollHandle {
        self.reels.get(&field.0).cloned().unwrap_or_default()
    }

    /// Scrolls the long lists, and remembers what else has to come into view.
    /// `fresh`: there is a new drawing.
    fn scroll_for(&mut self, fresh: bool) {
        let mut now = Seen {
            state: Some(self.engine.state()),
            row: self.engine.selected(),
            tab: self.engine.view().open_tab,
            marked: match self.engine.focus() {
                Focus::Field => self.engine.field_place(),
                _ => None,
            },
            reels: Vec::new(),
        };
        for field in &self.engine.view().fields {
            let Control::Pick {
                options,
                chosen,
                layout: Layout::Reel,
            } = &field.control
            else {
                continue;
            };
            let id = field.id.0;
            now.reels.push((id, *chosen));
            let before = self.seen.reels.iter().find(|(other, _)| *other == id);
            let first = before.is_none() || (fresh && self.seen.row != now.row);
            if !first && before == Some(&(id, *chosen)) {
                continue;
            }
            let at = options.iter().position(|option| Some(option.id) == *chosen);
            let whole = |pixels: Pixels| f32::from(pixels) as u32;
            let (line, edge) = (whole(kit::choice::REEL_LINE), whole(kit::choice::REEL_EDGE));
            let lines = self.panel.field(field.id).lines as u32;
            let window = lines * line + 2 * edge;
            let content = options.len() as u32 * line + 2 * edge;
            let top = edge + at.unwrap_or(0) as u32 * line;
            let handle = self.reels.entry(id).or_default();
            let scroll = if first {
                layout::centred(top, line, window, content)
            } else {
                let now = whole(-handle.offset().y);
                layout::kept_in_view(top, window, now).min(content.saturating_sub(window))
            };
            handle.set_offset(gpui::point(px(0.), px(-(scroll as f32))));
        }
        let other_page =
            (now.state, now.row, now.tab) != (self.seen.state, self.seen.row, self.seen.tab);
        if other_page {
            self.page.set_offset(gpui::point(px(0.), px(0.)));
        }
        if other_page || fresh {
            self.to_show.row = true;
        }
        if now.marked.is_some() && (other_page || now.marked != self.seen.marked) {
            self.to_show.field = true;
        }
        self.seen = now;
    }

    /// Brings the marked field into view. Called after it was drawn.
    pub(crate) fn show_marked(&self) -> bool {
        let Some(field) = self.engine.marked().filter(|field| !on_question(field)) else {
            return false;
        };
        let places = self.places.borrow();
        let Some(place) = places.get(&field.id.0) else {
            return false;
        };
        let (seen, offset) = (self.page.bounds(), self.page.offset());
        let top = place.top() - seen.top() - offset.y - space::GAP;
        let bottom = top + place.size.height + space::GAP * 2.;
        let to = reveal(top.max(px(0.)), bottom, seen.size.height, -offset.y);
        let to = to.min(self.page.max_offset().y);
        if to == -offset.y {
            return false;
        }
        self.page.set_offset(gpui::point(offset.x, -to));
        true
    }

    /// Keeps up with the window: a panel that is opened again gets another one.
    pub(crate) fn settle_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = window.window_handle().window_id();
        if self.window.as_ref().is_none_or(|(known, _)| *known != id) {
            // Alt may be let go where the panel does not hear of it.
            let watch = cx.observe_window_activation(window, |view, window, cx| {
                if !window.is_window_active() {
                    view.on_alt(false, cx);
                }
            });
            self.window = Some((id, watch));
            self.under = None;
            self.held = None;
        }
        window.focus(&self.wanted_focus(cx), cx);
    }

    /// The box in which a text field is drawn.
    pub(crate) fn box_of(&self, field: &Field) -> Option<Entity<TextField>> {
        self.boxes.get(&(field.id.0, on_question(field))).cloned()
    }
}
