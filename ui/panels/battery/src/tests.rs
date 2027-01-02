//! The panel in a GPUI window, worked with real keys, a real pointer and GPUI's
//! clock, in front of the made-up daemon. After every step [`Desk::check`] looks
//! whether the record, the engine and the screen say the same, and [`play`] works the
//! panel at random. It looks too whether all that sleeps says why, and whether a screen
//! reader is told what the kit put on, and nothing else.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use battery_core::model::{GONE_MS, Kind, Page as Sheet, Row};
use battery_core::seam::{
    Ask, Block, Can, Does, Hold, Lid, Mode, News, PackId, Period, Phase, Point, Reply, Reserve,
    Rest, Span, Sure, Used, Want,
};
use battery_core::used::Sums;
use frame::looks;
use frame::unsaid::{nothing_unsaid, watch};
use frame::{Looks as _, PanelView};
use gpui::{
    AnyWindowHandle, Bounds, Entity, Keystroke, Modifiers, MouseButton, Pixels, TestAppContext,
    VisualTestContext, point, px, size,
};
use kit::tokens::DARK;
use kit_core::core::engine::{Focus, SPENT_MS};
use kit_core::core::field::{Choice, Control, Value};
use kit_core::core::ids::{FieldId, Label, RowId, StateId};
use kit_core::core::input::Act;
use kit_core::core::view::{Chord, View};
use kit_core::desk::words::{Texts as _, letters, sentence};

#[path = "../../../kit/tests/tree/mod.rs"]
mod tree;

use crate::ids::*;
use crate::levels::{self, Taken};
use crate::panel::{Battery, is_own, tab_of};
use crate::pretend::Pretend;
use crate::said::LIDS;
use crate::source::Source;
use crate::{Instead, energy, history, sleep};

/// The made-up daemon, and a list of what it was asked.
struct Watched {
    daemon: Rc<RefCell<Pretend>>,
    asked: Rc<RefCell<Vec<Want>>>,
}

impl Source for Watched {
    fn ask(&mut self, now: u64, ask: Ask) {
        self.asked.borrow_mut().push(ask.want);
        self.daemon.borrow_mut().ask(now, ask);
    }
    fn utc(&self, now: u64) -> i64 {
        self.daemon.borrow().utc(now)
    }
    fn offset(&self, now: u64) -> i32 {
        self.daemon.borrow().offset(now)
    }
    fn due(&self) -> Option<u64> {
        self.daemon.borrow().due()
    }
    fn pass(&mut self, now: u64) -> Vec<News> {
        self.daemon.borrow_mut().pass(now)
    }
}

type Panel = PanelView<Battery>;

struct Desk {
    app: TestAppContext,
    window: AnyWindowHandle,
    view: Entity<Panel>,
    daemon: Rc<RefCell<Pretend>>,
    asked: Rc<RefCell<Vec<Want>>>,
    onlooker: Onlooker,
    large: Large,
}

/// What has the marker.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Meant {
    Field(FieldId),
    Question(StateId),
    Row(Option<RowId>),
}

/// The same with what can be read there of what a key would do.
#[derive(Debug, Clone, PartialEq)]
struct Under(Meant, String);

/// So long after a loss, or after the last key that did nothing, a key is meant for what is
/// gone, in milliseconds. News that comes with the clock is seen up to a [`STEP`] later than
/// it came, so nothing is said about what is nearer to it than that.
const STILL: u64 = 2_000;
/// The clock goes on by so much at once.
const STEP: u64 = 250;

/// Somebody who looks over the owner's shoulder, sees the screen, the clock, and who does
/// what, and knows the promise `battery.key.meant`. It asks nothing of the frame's guard, so
/// that the two can contradict each other.
struct Onlooker {
    /// What the owner means.
    meant: Under,
    /// What there is, and since when.
    under: Under,
    since: u64,
    loss: Option<Loss>,
}

/// The same onlooker, with an eye on the large button: `battery.press.meant`.
#[derive(Default)]
struct Large {
    /// What the owner knows that it does, if anybody can say so.
    known: Option<Option<String>>,
    /// What it does, if it can be pressed at all.
    does: Option<String>,
    since: u64,
    /// When something else than the owner changed that last.
    news: Option<u64>,
    /// The hand has let go of something then. The engine takes no click right after that.
    let_go: Option<u64>,
}

impl Large {
    fn sees(&mut self, does: Option<String>, owner: bool, now: u64) {
        if does == self.does {
            return;
        }
        let there = now - self.since;
        if there >= STILL + STEP {
            self.known = Some(self.does.clone());
        } else if there + STEP >= STILL {
            self.known = None;
        }
        (self.does, self.since) = (does, now);
        if owner {
            self.known = Some(self.does.clone());
        }
        self.news = (!owner).then_some(now);
    }

    /// Must a press do nothing now?
    fn forbids(&self, now: u64) -> bool {
        let other = self.known.as_ref().and_then(Option::as_ref);
        other.is_some_and(|it| self.does.as_ref() != Some(it))
            && self.news.is_some_and(|at| now + STEP < at + STILL)
    }

    /// Must it do what the button says?
    fn allows(&self, now: u64) -> bool {
        let soon = |at, by| now < at + by;
        self.does.is_some()
            && !self.news.is_some_and(|at| soon(at, STILL))
            && !self.let_go.is_some_and(|at| soon(at, SPENT_MS))
    }
}

#[derive(Clone, Copy)]
struct Loss {
    /// When it was, or when the last key came that did nothing.
    at: u64,
    /// One of them was Enter, Space or Escape, and the owner has read the line.
    read: bool,
}

/// What a key says itself of what it is for.
#[derive(Clone, Copy, PartialEq)]
enum Stroke {
    /// All: Alt with a letter, and the F keys.
    Name,
    /// Nothing, and it is the last of several.
    Enter,
    /// The same, but in the search it is a letter.
    Space,
    /// The same, but it leaves what is still there, and closes the panel from a row.
    Escape,
    /// It goes to the search, or to the open field. So it may do something, but asks nothing.
    Letter,
    Other,
}

impl Stroke {
    fn of(stroke: &Keystroke) -> Self {
        let key = stroke.key.as_str();
        match key {
            _ if stroke.modifiers.alt || key.starts_with('f') && key.len() > 1 => Self::Name,
            "enter" => Self::Enter,
            "space" => Self::Space,
            "escape" => Self::Escape,
            _ if key.len() == 1 => Self::Letter,
            _ => Self::Other,
        }
    }
}

impl Onlooker {
    /// The owner knows what there is.
    fn sees(under: Under, now: u64) -> Self {
        Self {
            meant: under.clone(),
            under,
            since: now,
            loss: None,
        }
    }

    /// Must a key do nothing now that does not say what it is for?
    fn forbids(&self, now: u64) -> bool {
        self.loss
            .is_some_and(|it| !it.read || now + STEP < it.at + STILL)
    }

    /// Something has come, or time has passed.
    fn news(&mut self, is: Under, now: u64) {
        // Where a row was and none is for a moment, the row is still what the owner means.
        let none = matches!(self.meant.0, Meant::Row(_)) && self.under.0 == Meant::Row(None);
        if !self.forbids(now) && !(none && now - self.since < STILL) {
            (self.meant, self.loss) = (self.under.clone(), None);
        }
        if is == self.under {
            return;
        }
        // What has been there for long is what the owner means. If nobody can say whether that
        // was long enough, nothing is forbidden.
        let there = now - self.since;
        if there >= STILL {
            self.meant = self.under.clone();
        }
        let clear = there + STEP < STILL || there >= STILL + STEP;
        let row = matches!(self.meant.0, Meant::Row(_)) && is.0 == Meant::Row(None);
        let gone = self.meant != is && !row && clear;
        self.loss = gone.then_some(Loss {
            at: now,
            read: false,
        });
        if !clear {
            self.meant = is.clone();
        }
        (self.under, self.since) = (is, now);
    }

    /// The owner has pressed a key, and now this is there.
    fn key(&mut self, stroke: Stroke, focus: (bool, bool), is: Under, now: u64) {
        let (searched, edits) = focus;
        let Some(loss) = self.loss.filter(|_| self.forbids(now)) else {
            *self = Self::sees(is, now);
            return;
        };
        let soon = now + STEP < loss.at + STILL;
        let row = matches!(self.meant.0, Meant::Row(_));
        let passes = match stroke {
            Stroke::Letter => true,
            Stroke::Space => row && searched,
            Stroke::Escape => row || self.meant.0 == self.under.0,
            Stroke::Other => edits,
            _ => false,
        };
        let ends = match stroke {
            Stroke::Name => is.0 != self.under.0,
            Stroke::Enter | Stroke::Space | Stroke::Escape if !passes => {
                self.meant = is.clone();
                self.loss = Some(Loss {
                    at: now,
                    read: true,
                });
                false
            }
            _ if !soon => is != self.under,
            _ if passes => false,
            _ => {
                self.loss = Some(Loss { at: now, ..loss });
                false
            }
        };
        if ends {
            *self = Self::sees(is, now);
        } else if is != self.under {
            (self.under, self.since) = (is, now);
        }
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            self.app.run_until_parked();
            self.app.quit();
        }
    }
}

/// Reads only: it changes nothing on the battery.
fn only_reads(want: &Want) -> bool {
    matches!(want, Want::Read | Want::Past | Want::Used(_))
}

/// What a drawing says of its fields, tabs and commands, in words.
fn told(panel: &Battery, view: &View, open: Option<FieldId>) -> Vec<String> {
    let text = |label: Label| panel.text(label);
    let maybe = |label: Option<Label>| label.map(text);
    let fields = view.fields.iter().map(|it| {
        // Of one that is open only the hand knows the value.
        let open = open == Some(it.id);
        let value = match &it.control {
            Control::Pick {
                chosen, options, ..
            } => {
                let chosen = chosen.filter(|_| !open);
                let options = options.iter();
                let why = |it: &Choice| maybe(it.why).filter(|_| it.asleep);
                let options: Vec<_> = options.map(|it| (text(it.name), why(it))).collect();
                format!("{chosen:?} of {options:?}")
            }
            _ if open => String::new(),
            Control::Switch { on } => format!("{on}"),
            Control::Number { value, .. } => format!("{value:?}"),
            Control::Own { value, .. } => format!("{value:?}"),
            _ => String::new(),
        };
        let (name, off) = (text(it.name), maybe(it.why).filter(|_| it.off));
        format!("{:?} {name} = {value}, off {off:?}", it.id)
    });
    let tabs = view.tabs.iter().map(|it| {
        let why = maybe(it.asleep);
        format!("{:?} {} {why:?} {}", it.id, text(it.name), it.tells)
    });
    let commands = view.commands.iter().map(|it| {
        let why = maybe(it.why).filter(|_| it.asleep);
        format!("{:?} {} {:?} {why:?}", it.id, text(it.name), it.key)
    });
    fields.chain(tabs).chain(commands).collect()
}

impl Desk {
    /// The panel on an ordinary afternoon.
    fn open() -> Self {
        Self::with("")
    }

    /// The same, with something else about the computer, see `Pretend::with`.
    fn with(change: &str) -> Self {
        let mut daemon = Pretend::afternoon();
        daemon.with(change);
        let told = daemon.told();
        let daemon = Rc::new(RefCell::new(daemon));
        let asked = Rc::<RefCell<Vec<Want>>>::default();
        let source = Box::new(Watched {
            daemon: daemon.clone(),
            asked: asked.clone(),
        });
        watch();
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            let mut view = crate::battery(source, Instead::new(), cx);
            crate::tell(&mut view, told, cx);
            view
        });
        cx.simulate_resize(size(px(1040.), px(815.)));
        let window = cx.update(|window, _| {
            window.activate_window();
            window.window_handle()
        });
        let mut desk = Self {
            app,
            window,
            view,
            daemon,
            asked,
            onlooker: Onlooker::sees(Under(Meant::Row(None), String::new()), 0),
            large: Large::default(),
        };
        desk.looks_at_large(false);
        // The owner has seen it from the beginning.
        desk.onlooker = Onlooker::sees(desk.under(), 0);
        // The history and the energy have come.
        desk.wait(400);
        desk.asked();
        desk
    }

    fn cx(&mut self) -> VisualTestContext {
        VisualTestContext::from_window(self.window, &self.app)
    }

    /// Reads something of the view.
    fn look<T>(&self, look: impl FnOnce(&Panel) -> T) -> T {
        self.app.read(|cx| look(self.view.read(cx)))
    }

    /// Keys, with spaces between them.
    fn keys(&mut self, keys: &str) -> &mut Self {
        for key in keys.split(' ') {
            let mut stroke = Keystroke::parse(key.to_owned().leak()).unwrap();
            if stroke.modifiers == Modifiers::default() && stroke.key.len() == 1 {
                stroke.key_char = Some(stroke.key.clone());
            }
            let kind = Stroke::of(&stroke);
            let searched = self.focus() == Focus::Search;
            let now = self.now();
            let forbids = self.onlooker.forbids(now) && kind != Stroke::Name;
            let before = self.asked.borrow().len();
            self.cx().update(|window, cx| {
                window.dispatch_keystroke(stroke, cx);
            });
            self.app.run_until_parked();
            self.check(key);
            if forbids {
                // `battery.key.meant`
                let (was, is) = (&self.onlooker.meant, &self.onlooker.under);
                let asked: Vec<_> = self.asked.borrow()[before..].to_vec();
                let asks = asked.iter().any(|it| !only_reads(it));
                assert!(
                    !asks,
                    "{key} was meant for {was:?}, and there is {is:?}: {asked:?}"
                );
                if key.ends_with("enter") {
                    assert!(
                        self.says().contains(" · nothing "),
                        "{key}: {}",
                        self.says()
                    );
                }
            }
            self.looks_at_large(true);
            let (is, edits) = (self.under(), self.edits().is_some());
            self.onlooker.key(kind, (searched, edits), is, now);
        }
        self
    }

    /// What has the marker now.
    fn means(&self) -> Meant {
        self.look(|it| {
            let engine = it.engine();
            match (engine.view().question.is_some(), engine.focus()) {
                (true, _) => Meant::Question(engine.state()),
                (_, Focus::Field) => match engine.field_id() {
                    Some(id) => Meant::Field(id),
                    None => Meant::Row(None),
                },
                _ => Meant::Row(engine.selected()),
            }
        })
    }

    /// The same with what the owner reads there of what a key would do. What a drawing says
    /// is taken from the engine, as it is on the screen.
    fn under(&mut self) -> Under {
        let means = self.means();
        let edits = self.edits().is_some();
        let view = self.view.clone();
        let reads = self.app.update(|cx| {
            view.update(cx, |it, _| {
                let (state, pack) = (it.engine().state(), it.panel().model.pack);
                let fresh = it.panel_mut().fresh(state);
                let (panel, view) = (it.panel(), it.engine().view());
                let name = |id| {
                    let command = view.commands.iter().find(|it| it.id == id);
                    command.map(|it| panel.text(it.name)).unwrap_or_default()
                };
                match means {
                    // Of one pack it does not say which.
                    Meant::Question(CALIBRATE) => format!("{pack:?}"),
                    Meant::Question(_) => {
                        // "Counts down at once: 18% now": the number is only news.
                        let says = panel.text(view.question.unwrap().says);
                        let says = says.split(':').next().unwrap_or_default();
                        format!("{says}, {}", name(YES))
                    }
                    Meant::Row(_) if state == PREFS => "the settings".into(),
                    Meant::Row(Some(row)) if row_of(row) == Row::Battery => {
                        let charges = name(GO).starts_with("Charge");
                        format!("{pack:?} {charges}")
                    }
                    Meant::Row(_) => name(GO),
                    Meant::Field(id) => {
                        let shown = |view: &View| {
                            let field = &view.fields[view.any_field(id)?];
                            Some((panel.text(field.name), field.control.value()))
                        };
                        match (shown(view), edits) {
                            (Some((_, Value::Switch(false))), _) if id == RESERVE_ON => {
                                "a question".into()
                            }
                            // The level is a part of what this one asks for. "Tell me at 80%"
                            // follows the limits, and asks for the same.
                            (Some((name, Value::Switch(on))), _) if id == RESERVE_ON => {
                                format!("{name}: {on}")
                            }
                            (Some((_, Value::Switch(on))), _) => format!("{on}"),
                            (_, false) if id == LIMITS => format!("the limits of {pack:?}"),
                            (_, false) => "opens".into(),
                            (_, true) if [MOMENT, APPS].contains(&id) => "is read".into(),
                            (_, true) if is_own(id) => format!("{:?}", panel.model.draft_want()),
                            // Enter on what holds already does nothing.
                            (now, true) if now == shown(&fresh) => "nothing".into(),
                            (now, true) => format!("{now:?}"),
                        }
                    }
                }
            })
        });
        Under(means, reads)
    }

    fn now(&self) -> u64 {
        self.app.read(|cx| self.view.read(cx).now(cx))
    }

    /// The onlooker sees what came without the owner.
    fn looks_on(&mut self) {
        let (is, now) = (self.under(), self.now());
        self.onlooker.news(is, now);
        self.looks_at_large(false);
    }

    /// What the large button says by now, or what lies in its place.
    fn looks_at_large(&mut self, owner: bool) {
        let drawn = self.bounds("button-3").is_some();
        let clears = self.bounds("button-23").is_some();
        let (state, now) = (self.state(), self.now());
        let does = self.look(|it| {
            let (view, panel) = (it.engine().view(), it.panel());
            if clears {
                // It empties the search, and lies in the same place.
                return Some("clears".into());
            }
            let go = &view.commands[view.command_place(GO)?];
            let name = panel.text(go.name);
            let pack = panel.model.pack;
            match panel.model.row {
                _ if view.question.is_some() => Some(format!("{state:?}")),
                _ if !drawn || go.asleep => None,
                // Which pack is told only if there are two.
                Row::Battery if state == MAIN => {
                    Some(format!("{pack:?} {}", name.starts_with("Charge")))
                }
                _ => Some(name),
            }
        });
        self.large.sees(does, owner, now);
    }

    /// Presses the large button, and judges what comes of it.
    fn press_large(&mut self) {
        let (now, state) = (self.now(), self.state());
        let before = self.asked.borrow().len();
        // Without the daemon it only asks again, and that does no harm.
        let forbids = self.large.forbids(now) && state == MAIN && self.large.does.is_some();
        let allows = self.large.allows(now) && state == MAIN;
        let (known, does) = (self.large.known.clone(), self.large.does.clone());
        self.click("button-3");
        let asked = self.asked.borrow()[before..].to_vec();
        let says = self.says();
        let nothing = says.ends_with(" · nothing done");
        if forbids {
            let asks = asked.iter().any(|it| !only_reads(it));
            assert!(
                !asks && nothing,
                "{known:?}, now {does:?}: {asked:?}, {says}"
            );
            self.large.known = Some(does.clone());
            self.large.news = None;
        }
        assert!(!(allows && nothing), "{does:?} did nothing: {says}");
    }

    /// The hand has done something with what there is.
    fn hand_did(&mut self) {
        self.looks_at_large(true);
        self.onlooker = Onlooker::sees(self.under(), self.now());
    }

    /// Lets so many milliseconds pass, in steps in which a daemon would notice.
    fn wait(&mut self, by: u64) -> &mut Self {
        let mut left = by;
        while left > 0 {
            let step = left.min(STEP);
            let clock = self.app.executor();
            clock.advance_clock(Duration::from_millis(step));
            self.app.run_until_parked();
            self.looks_on();
            left -= step;
        }
        // What is due stays ahead. Otherwise the panel would wake without an end.
        self.app.read(|cx| {
            let view = self.view.read(cx);
            let due = view.panel().due();
            assert!(due.is_none_or(|due| due > view.now(cx)), "still due");
        });
        self.check("waiting");
        self
    }

    /// The daemon says this.
    fn tell(&mut self, news: News) -> &mut Self {
        let view = self.view.clone();
        (self.app).update(|cx| view.update(cx, |view, cx| crate::tell(view, news, cx)));
        self.app.run_until_parked();
        self.looks_on();
        self.check("news");
        self
    }

    /// The daemon changes its mind and says so.
    fn change(&mut self, change: impl FnOnce(&mut Pretend)) -> &mut Self {
        change(&mut self.daemon.borrow_mut());
        let told = self.daemon.borrow().told();
        self.tell(told)
    }

    /// The daemon's answer to what was asked last.
    fn answer(&mut self, reply: Reply) -> &mut Self {
        let ask = self.look(|it| it.panel().model.last);
        self.tell(News::Answer { ask, reply })
    }

    fn bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        // There are few, and a test is short.
        let selector = Box::leak(selector.to_owned().into_boxed_str());
        self.cx().debug_bounds(selector)
    }

    fn drawn(&mut self, selector: &str) -> Bounds<Pixels> {
        let place = self.bounds(selector);
        place.unwrap_or_else(|| panic!("{selector} is not drawn"))
    }

    fn click(&mut self, selector: &str) -> &mut Self {
        let place = self.drawn(selector);
        let at = if selector.starts_with("row-") {
            place.origin + point(px(120.), place.size.height / 2.)
        } else {
            place.center()
        };
        self.cx().simulate_click(at, Modifiers::default());
        self.app.run_until_parked();
        self.check(selector);
        self.hand_did();
        self
    }

    /// Tab until the marker is on this field.
    fn mark(&mut self, id: FieldId) -> &mut Self {
        for _ in 0..20 {
            if self.focus() == Focus::Field && self.look(|it| it.engine().field_id()) == Some(id) {
                return self;
            }
            self.keys("tab");
        }
        panic!("the marker does not come to {id:?}");
    }

    /// The pointer goes to a place of a picture, in its own pixels.
    fn point(&mut self, id: FieldId, to: (f32, f32)) -> &mut Self {
        let picture = self.drawn(&format!("track-{}", id.0));
        let at = picture.origin + point(px(to.0), px(to.1));
        (self.cx()).simulate_mouse_move(at, None, Modifiers::default());
        self.app.run_until_parked();
        self.check("pointing");
        self
    }

    /// Takes something in its middle, moves it by so much, and lets go.
    fn pull(&mut self, selector: &str, by: (f32, f32)) -> &mut Self {
        self.pull_from(selector, None, by)
    }

    /// The same, but taken at a place counted from its corner.
    fn pull_from(&mut self, selector: &str, from: Option<(f32, f32)>, by: (f32, f32)) -> &mut Self {
        let place = self.drawn(selector);
        let from = match from {
            Some((x, y)) => place.origin + point(px(x), px(y)),
            None => place.center(),
        };
        let at = |share: f32| from + point(px(by.0 * share), px(by.1 * share));
        let (left, none) = (MouseButton::Left, Modifiers::default());
        self.cx().simulate_mouse_move(from, None, none);
        self.cx().simulate_mouse_down(from, left, none);
        for share in [0.5, 1.] {
            self.cx().simulate_mouse_move(at(share), left, none);
        }
        self.app.run_until_parked();
        self.check("pulling");
        self.cx().simulate_mouse_up(at(1.), left, none);
        self.app.run_until_parked();
        self.check("letting go");
        self.large.let_go = Some(self.now());
        self.hand_did();
        self
    }

    fn resize(&mut self, wide: f32, high: f32) -> &mut Self {
        self.cx().simulate_resize(size(px(wide), px(high)));
        self.app.run_until_parked();
        self.check("another size");
        self
    }

    // ---- What there is to see ----

    /// The line at the bottom.
    fn says(&self) -> String {
        self.look(|it| sentence(it.panel(), &it.engine().line().say))
    }

    fn focus(&self) -> Focus {
        self.look(|it| it.engine().focus())
    }

    fn is_folded(&self) -> bool {
        self.look(|it| !it.engine().page_seen())
    }

    fn state(&self) -> StateId {
        self.look(|it| it.engine().state())
    }

    /// Whose page is open, and which.
    fn place(&self) -> (Row, Sheet) {
        self.look(|it| (it.panel().model.row, it.panel().model.page))
    }

    /// The field that is being edited.
    fn edits(&self) -> Option<FieldId> {
        self.look(|it| {
            it.engine()
                .field_id()
                .filter(|_| it.engine().edit().is_some())
        })
    }

    /// The number of the option that a choice shows.
    fn chosen(&self, id: FieldId) -> usize {
        self.look(|it| {
            let view = it.engine().view();
            match view.fields[view.any_field(id).unwrap()].control {
                Control::Pick { chosen, .. } => chosen.unwrap().0 as usize,
                _ => panic!("{id:?} is no choice"),
            }
        })
    }

    fn is_busy(&self, kind: Kind) -> bool {
        self.look(|it| it.panel().model.is_busy(kind))
    }

    /// The rows that are shown.
    fn rows(&self) -> Vec<Row> {
        self.look(|it| {
            let rows = it.engine().view().rows.iter();
            let shown = rows.filter(|row| !row.hidden);
            shown.map(|row| row_of(row.id)).collect()
        })
    }

    /// What was asked since the last look, apart from what only reads.
    fn asked(&self) -> Vec<Want> {
        let mut all: Vec<_> = self.asked.borrow_mut().drain(..).collect();
        all.retain(|it| !only_reads(it));
        all
    }

    /// The record, the engine and the screen say the same: `battery.page.same`.
    fn check(&mut self, step: &str) {
        nothing_unsaid(&format!("after {step}"));
        let apart = tree::apart(&mut self.cx());
        assert!(apart.is_empty(), "after {step}: {}", apart.join("\n"));
        let view = self.view.clone();
        let wrong = self.app.update(|cx| {
            view.update(cx, |it, _| {
                let state = it.engine().state();
                let open = it.engine().field_id();
                let open = open.filter(|_| it.engine().edit().is_some());
                let has = told(it.panel(), it.engine().view(), open);
                let bar = it.engine().view().bar;
                let fresh = it.panel_mut().fresh(state);
                let mut wrong = Vec::new();
                let wants = told(it.panel(), &fresh, open);
                if state != NOTHING {
                    let missing = wants.iter().filter(|it| !has.contains(it));
                    wrong.extend(missing.map(|it| format!("not drawn: {it}")));
                    let old = has.iter().filter(|it| !wants.contains(it));
                    wrong.extend(old.map(|it| format!("drawn, but old: {it}")));
                }
                if bar.tone != fresh.bar.tone || bar.told != fresh.bar.told {
                    wrong.push(format!("the bar is {bar:?}, not {:?}", fresh.bar));
                }
                let (engine, panel) = (it.engine(), it.panel());
                let model = &panel.model;
                let over = [PREFS, NOTHING, CALIBRATE, RESERVE].contains(&state);
                if !over && state != panel.home() {
                    wrong.push(format!("state {state:?} is not {:?}", panel.home()));
                }
                if [NOTHING, CALIBRATE, RESERVE].contains(&state) && panel.home() != MAIN {
                    wrong.push(format!("{state:?} without any battery"));
                }
                if state == MAIN {
                    if engine.selected() != Some(row_id(model.row)) {
                        let row = model.row;
                        wrong.push(format!("{:?} is chosen, not {row:?}", engine.selected()));
                    }
                    if engine.view().open_tab != Some(tab_of(model.page)) {
                        let tab = engine.view().open_tab;
                        wrong.push(format!("tab {tab:?}, not {:?}", model.page));
                    }
                }
                if state != NOTHING && panel.home() == MAIN {
                    let rows = engine.view().rows.iter().map(|it| it.id);
                    let mut rows: Vec<_> = rows.map(|it| it.0).collect();
                    rows.sort_unstable();
                    let known: Vec<_> = model.rows().into_iter().map(|it| row_id(it).0).collect();
                    if rows != known {
                        wrong.push(format!("the rows are {rows:?}, not {known:?}"));
                    }
                }
                if panel.open != open {
                    wrong.push(format!("open is {open:?}, the panel has {:?}", panel.open));
                }
                let rests = panel
                    .voice()
                    .at_rest(Row::Rest(Rest::Hibernate), Sheet::First);
                if rests.contains("low battery: not known") && model.battery.is_none() {
                    wrong.push("a level is missed without a battery".into());
                }
                let edits = engine.edit().is_some()
                    && engine.focus() == Focus::Field
                    && engine.field_id().is_some_and(crate::panel::is_own);
                // Behind the settings and a question it waits.
                if edits != model.draft.is_some() && !over {
                    let draft = &model.draft;
                    wrong.push(format!("the engine edits: {edits}, the record: {draft:?}"));
                }
                wrong
            })
        });
        assert!(wrong.is_empty(), "after {step}: {}", wrong.join("\n  "));
        let says = self.says();
        assert!(!says.is_empty(), "after {step}: nothing at the bottom");
        let shown = self.look(|it| {
            let rows = it.engine().view().rows.iter();
            let rows = rows.map(|row| (row.id.0, !row.hidden));
            rows.collect::<Vec<_>>()
        });
        for (id, shown) in shown {
            let drawn = self.bounds(&format!("row-{id}")).is_some();
            assert_eq!(drawn, shown, "after {step}: row {id}");
        }
        let drawn = self.bounds(&format!("says-{says}")).is_some();
        assert!(drawn, "after {step}: \"{says}\" is not what is drawn");
    }
}

const FIRST_PACK: PackId = PackId(0);

/// The place where the hand takes a line of the battery: its knob, the line, its number.
fn grip(id: FieldId, at: usize) -> String {
    format!("track-{}-{at}", id.0)
}

fn field(id: FieldId) -> String {
    format!("field-{}", id.0)
}

#[test]
fn it_opens_as_a_list_with_the_battery_on_top() {
    let desk = Desk::open();
    assert_eq!(desk.rows().len(), 7);
    assert!(desk.is_folded());
    assert_eq!(desk.focus(), Focus::List);
    assert_eq!(desk.place(), (Row::Battery, Sheet::First));
    assert_eq!(desk.says(), "12.4 W out · empty at 19:02");
}

#[test]
fn enter_protects_and_the_battery_has_to_say_so() {
    let mut desk = Desk::with("charge=74 plugged flow=0");
    desk.keys("enter");
    assert_eq!(desk.asked(), [Want::Protect(FIRST_PACK, true)]);
    assert_eq!(desk.says(), "Setting 70 to 80%");
    // It is asked for once, however often the key is pressed.
    desk.keys("alt-b");
    assert_eq!(desk.asked(), []);
    assert_eq!(desk.says(), "The battery is still busy");
    desk.wait(1_300);
    assert_eq!(desk.says(), "Protected: 70 to 80%");
    desk.keys("alt-b").wait(1_300);
    assert_eq!(desk.asked(), [Want::Protect(FIRST_PACK, false)]);
}

/// `battery.sure.asked`
#[test]
fn it_calibrates_only_after_a_question() {
    let mut desk = Desk::with("charge=74 plugged flow=0");
    desk.keys("right alt-c");
    assert_eq!((desk.state(), desk.asked().len()), (CALIBRATE, 0));
    desk.keys("escape");
    assert_eq!((desk.state(), desk.asked().len()), (MAIN, 0));
    desk.keys("alt-c enter");
    assert_eq!(desk.state(), MAIN);
    assert_eq!(desk.asked(), [Want::Calibrate(FIRST_PACK, true)]);
    // To stop it nobody is asked.
    desk.wait(1_300).keys("alt-c");
    assert_eq!(desk.asked(), [Want::Calibrate(FIRST_PACK, false)]);
}

/// `battery.sure.asked`
#[test]
fn it_hibernates_by_itself_only_after_a_question() {
    let mut desk = Desk::with("reserve=4:60:off");
    desk.keys("f7").click(&field(RESERVE_ON));
    assert_eq!((desk.state(), desk.asked().len()), (RESERVE, 0));
    desk.keys("escape");
    assert_eq!((desk.state(), desk.asked().len()), (MAIN, 0));
    desk.click(&field(RESERVE_ON)).keys("enter");
    let asked = desk.asked();
    assert!(matches!(asked[..], [Want::Reserve(it)] if it.on && it.at == 4));
    desk.wait(700);
    // To switch it off nobody is asked.
    desk.click(&field(RESERVE_ON));
    let asked = desk.asked();
    assert!(matches!(asked[..], [Want::Reserve(it)] if !it.on));
}

/// `battery.count.cancel`
#[test]
fn a_countdown_is_cancelled_from_everywhere_with_the_same_key() {
    for wide in [1040., 460.] {
        for row in 0..7 {
            for way in ["", "right", "f7", "right tab"] {
                let mut desk = Desk::open();
                desk.resize(wide, 815.);
                for _ in 0..row {
                    desk.keys("down");
                }
                if !way.is_empty() {
                    desk.keys(way);
                }
                desk.asked();
                desk.change(|it| {
                    it.battery().percent = 3;
                    it.count(400, 60);
                });
                assert!(desk.says().starts_with("Hibernating in"), "{}", desk.says());
                desk.keys("alt-c");
                assert_eq!(desk.asked(), [Want::Spare], "{wide}, row {row}, {way}");
                desk.wait(400);
                assert!(!desk.says().starts_with("Hibernating"), "{}", desk.says());
            }
        }
    }
}

/// `battery.count.cancel`, for a panel that opens by itself when the countdown begins: at
/// the row that hibernates, without anybody having pressed a key.
#[test]
fn a_panel_that_opens_for_a_countdown_cancels_it_from_where_it_stands() {
    for narrow in [false, true] {
        let mut desk = Desk::open();
        desk.change(|it| {
            it.battery().percent = 4;
            it.count(400, 60);
        });
        let view = desk.view.clone();
        (desk.app).update(|cx| {
            view.update(cx, |view, cx| {
                crate::opened(view, cx);
                view.act(Act::Fold(narrow), cx);
                view.choose(row_id(Row::Rest(Rest::Hibernate)), cx);
            });
        });
        desk.app.run_until_parked();
        assert_eq!(desk.place().0, Row::Rest(Rest::Hibernate));
        assert_eq!(desk.is_folded(), narrow);
        assert!(desk.says().starts_with("Hibernating in"), "{}", desk.says());
        desk.asked();
        desk.keys("alt-c");
        assert_eq!(desk.asked(), [Want::Spare], "{narrow}");
        desk.wait(400);
        assert!(!desk.says().starts_with("Hibernating"), "{}", desk.says());
    }
}

/// The ways out stand in the line at the bottom only once something has failed. They
/// were not there when the page was drawn.
#[test]
fn what_was_refused_can_be_tried_again_or_left() {
    let mut desk = Desk::with("charge=74 plugged flow=0 limits=70-80");
    desk.daemon.borrow_mut().mute = true;
    desk.keys("right alt-b").answer(Reply::Refused);
    let bar = |desk: &Desk| {
        desk.look(|it| {
            let commands = it.engine().view().commands.iter();
            let hints = commands.filter(|it| it.id == AGAIN_HINT || it.id == LEAVE_HINT);
            hints.map(|it| it.key).collect::<Vec<_>>()
        })
    };
    assert_eq!(desk.says(), "The limits was refused");
    assert_eq!(bar(&desk), [Chord::Alt('r' as u32), Chord::Alt('z' as u32)]);
    desk.asked();
    desk.keys("alt-r");
    assert_eq!(desk.asked(), [Want::Protect(FIRST_PACK, false)]);
    assert_eq!(bar(&desk), [Chord::None, Chord::None]);
    desk.answer(Reply::Refused).keys("alt-z");
    assert_eq!((desk.asked(), bar(&desk)), (vec![], vec![Chord::None; 2]));
    assert!(!desk.says().contains("refused"));
}

/// The energy comes after the page was drawn without it.
#[test]
fn the_energy_can_come_while_its_page_is_open() {
    let mut desk = Desk::with("adding");
    desk.keys("f8");
    assert!(desk.bounds(&field(PERIOD)).is_none());
    assert_eq!(desk.says(), "Adding it up");
    let used = Pretend::afternoon().used;
    desk.daemon.borrow_mut().used = used;
    // It asks again by itself after a minute.
    desk.wait(61_000);
    assert!(
        desk.says().starts_with("7 days · Paper Boat"),
        "{}",
        desk.says()
    );
    assert!(desk.bounds(&field(PERIOD)).is_some());
    desk.point(APPS, (200., energy::apps_at(618.)[3] / 2.));
    assert!(desk.says().starts_with("Tidewater"), "{}", desk.says());
}

/// `battery.down.moment`
#[test]
fn a_daemon_that_is_only_started_again_is_not_seen() {
    let mut desk = Desk::open();
    desk.keys("f7");
    let says = desk.says();
    desk.tell(News::Down);
    assert_eq!((desk.state(), desk.says()), (MAIN, says.clone()));
    desk.wait(GONE_MS - 200);
    assert_eq!((desk.state(), desk.says()), (MAIN, says.clone()));
    desk.change(|_| {}).wait(GONE_MS + 200);
    assert_eq!((desk.state(), desk.says()), (MAIN, says));
    desk.tell(News::Down).wait(GONE_MS + 200);
    assert_eq!(desk.state(), DOWN);
    assert_eq!(desk.says(), "The power service does not answer");
    desk.change(|_| {});
    assert_eq!(desk.state(), MAIN);
}

#[test]
fn a_limit_is_dragged_on_the_battery() {
    for high in [815., 720.] {
        let mut desk = Desk::with("charge=74 plugged flow=0 limits=70-80");
        desk.resize(1040., high).keys("f7");
        // 5.4 pixels are one per cent, less on a low screen.
        let one = if high == 815. {
            5.4
        } else {
            (high - 197. - 78.) / 100.
        };
        desk.pull(&grip(LIMITS, 0), (0., -one * 10.));
        assert_eq!(desk.asked(), [Want::Limits(FIRST_PACK, 70, 90)], "{high}");
        desk.wait(1_300);
        assert_eq!(desk.says(), "Limits are 70 to 90%");
        // The lower one is not pushed over the upper one.
        desk.pull(&grip(LIMITS, 3), (0., -one * 50.));
        assert_eq!(desk.asked(), [Want::Limits(FIRST_PACK, 89, 90)]);
        desk.wait(1_300);
        // Far to the side it is let go.
        desk.pull(&grip(LIMITS, 0), (300., one * 20.));
        assert_eq!((desk.asked(), desk.edits()), (vec![], None));
    }
}

/// Each line can be dragged by its knob, also where several knobs stand beside each other.
#[test]
fn a_knob_is_a_knob_in_every_column() {
    let mut desk = Desk::with(
        "charge=74 plugged flow=0 limits=14-15 low=13:saver critical=12:saver reserve=11:60",
    );
    desk.keys("f7").pull(&grip(CRITICAL, 0), (0., 27.));
    let asked = desk.asked();
    assert!(
        matches!(asked[..], [Want::Levels(it)] if it.critical.at == 7),
        "{asked:?}"
    );
    desk.wait(700)
        .change(|it| it.battery().levels.critical.at = 12);
    desk.pull(&grip(RESERVE_AT, 0), (0., 27.));
    let asked = desk.asked();
    assert!(
        matches!(asked[..], [Want::Reserve(it)] if it.at == 6),
        "{asked:?}"
    );
    desk.wait(700);
    // Whatever the levels are, the middle of a place is what is drawn there.
    let mut chance = Chance(7);
    for _ in 0..200 {
        let mut near = |low: u64, high: u64| (low + chance.below(high - low)) as u32;
        let low = near(0, 101);
        let (critical, reserve) = (near(0, u64::from(low) + 1), near(1, 21));
        desk.change(|it| {
            let levels = &mut it.battery().levels;
            (levels.low.at, levels.critical.at) = (low, critical);
            it.told.sleep.reserve.as_mut().unwrap().at = reserve;
        });
        desk.look(|it| {
            let model = &it.panel().model;
            for id in [LIMITS, LOW, CRITICAL, RESERVE_AT] {
                for (at, (line, area)) in levels::places(model, id, 618.).iter().enumerate() {
                    let middle = ((area.left + area.right) / 2., (area.top + area.bottom) / 2.);
                    let taken = levels::taken(model, id, middle, 618.);
                    let number = matches!(taken, Some(Taken::Number(it)) if it == *line);
                    let held = matches!(taken, Some(Taken::Line(it, _)) if it == *line);
                    // A knob, the line if it has room, and the number.
                    let boxed = levels::number_box(*line, &levels::rows(false, 618.));
                    let right = if area.left == boxed[0] { number } else { held };
                    assert!(right, "{low} {critical} {reserve}: {id:?} {at}: {taken:?}");
                }
            }
        });
    }
}

#[test]
fn a_number_is_typed_after_a_press_on_it() {
    let mut desk = Desk::with("charge=74 plugged flow=0 limits=70-80");
    desk.keys("f7").click(&grip(LIMITS, 2));
    assert_eq!(desk.edits(), Some(LIMITS));
    desk.keys("9 5 enter");
    assert_eq!(desk.asked(), [Want::Limits(FIRST_PACK, 70, 95)]);
    desk.wait(1_300).keys("alt-v 6 0 escape");
    assert_eq!((desk.asked(), desk.edits()), (vec![], None));
    // Not over 100.
    desk.keys("alt-v 1 2 0 enter");
    assert_eq!((desk.asked(), desk.edits()), (vec![], Some(LIMITS)));
    desk.keys("escape");
}

#[test]
fn what_a_level_does_is_chosen_with_the_pointer() {
    let mut desk = Desk::open();
    desk.keys("f7");
    desk.click(&format!("option-{}-1", LOW_DOES.0));
    let asked = desk.asked();
    assert!(
        matches!(asked[..], [Want::Levels(it)] if it.low.does
            == battery_core::seam::Does::Use(Mode::Saver)),
        "{asked:?}"
    );
    desk.wait(700).click(&field(LOW_ON));
    let asked = desk.asked();
    assert!(matches!(asked[..], [Want::Levels(it)] if !it.low.on));
}

#[test]
fn the_idle_times_are_moved_with_keys_and_with_the_hand() {
    let mut desk = Desk::open();
    desk.click("row-5").keys("right");
    assert_eq!(desk.place().0, Row::Rest(Rest::Suspend));
    desk.keys("alt-v");
    assert_eq!(desk.says(), "Type the minutes");
    desk.keys("4 5");
    assert!(desk.says().contains("45"), "{}", desk.says());
    desk.keys("enter");
    let more = |suspend, more| Span { suspend, more };
    let of = |asked: Vec<Want>| match asked[..] {
        [Want::Idle(it)] => it.battery,
        _ => panic!("{asked:?}"),
    };
    assert_eq!(of(desk.asked()), more(45, 15), "{}", desk.says());
    // While that is saved the next one waits in the hand, until it is saved too.
    desk.keys("alt-v 2 0 enter");
    assert_eq!(desk.says(), "Still saving · Enter again soon");
    assert_eq!((desk.asked(), desk.edits()), (vec![], Some(ON_BATTERY)));
    desk.wait(700).keys("enter");
    assert_eq!(of(desk.asked()).suspend, 20);
    desk.wait(700).keys("alt-v 4 5 enter").wait(700);
    assert_eq!(of(desk.asked()).suspend, 45);
    // From 45 minutes to the left end, which is five.
    let from = Some((sleep::RULER.at(45), 70.));
    desk.pull_from(&format!("track-{}", ON_BATTERY.0), from, (-160., 0.));
    assert_eq!(of(desk.asked()).suspend, 5);
}

#[test]
fn the_history_is_read_with_keys_and_with_the_pointer() {
    let mut desk = Desk::open();
    desk.keys("right");
    let rest = desk.says();
    let [_, _, _, high] = history::chart_at(618.);
    desk.point(MOMENT, (200., high / 2.));
    let there = desk.says();
    assert!(there != rest && there.contains('%'), "{there}");
    desk.point(MOMENT, (200., high + 25.));
    assert_eq!(desk.says(), rest);
    // The marker goes to it, and the arrows walk.
    desk.keys("tab");
    let marked = desk.look(|it| it.engine().field_id());
    if marked != Some(MOMENT) {
        desk.keys("tab");
    }
    desk.keys("enter home");
    assert_eq!(desk.edits(), Some(MOMENT));
    let first = desk.says();
    desk.keys("right");
    assert_ne!(desk.says(), first);
    desk.keys("escape");
    assert_eq!(desk.edits(), None);
    assert_eq!(desk.says(), "← the past · → what comes");
    assert_eq!(desk.asked(), []);
}

/// `battery.past.window`: a week as the daemon will keep it, with a point each minute of the
/// last day, is drawn whole, and more is thinned.
#[test]
fn a_dense_history_is_drawn() {
    let spots = |scene: &str, range| {
        let app = TestAppContext::single();
        let view = app.update(|cx| crate::open(scene, Instead::new(), cx));
        let count = app.update(|cx| {
            view.update(cx, |view, _| {
                view.panel_mut().model.look_back(range);
                view.panel().model.spots().len()
            })
        });
        app.quit();
        count
    };
    // 2,017 points, and the times in which it was off.
    let week = spots("pastweek", battery_core::past::Range::Week);
    assert!((2_010..=2_025).contains(&week), "{week}");
    assert_eq!(spots("pastminutes", battery_core::past::Range::Hours), 361);
    let thinned = spots("pastthinned", battery_core::past::Range::Week);
    assert!(
        (1_500..=battery_core::thin::MOST).contains(&thinned),
        "{thinned}"
    );
}

/// A week as the daemon records it is drawn whole, and is read point by point. More is
/// thinned, and an energy or a battery without end does not make the panel longer.
#[test]
fn a_week_is_drawn_and_no_list_is_without_end() {
    let mut desk = Desk::with("past=-168:10,-100:90,0:68");
    desk.keys("right")
        .mark(RANGE)
        .keys("enter right right enter");
    let drawn = |desk: &Desk| {
        desk.look(|it| {
            let marks = history::ground(it.panel().voice(), None, false, &DARK, &|_, _| 1.);
            (it.panel().model.spots().len(), marks.len())
        })
    };
    let (spots, marks) = drawn(&desk);
    assert_eq!(spots, 168 * 4 + 1);
    // A computer that writes a point every second for a week.
    desk.change(|it| {
        let last = *it.points.last().unwrap();
        it.points = (0..604_800)
            .map(|at| battery_core::seam::Point {
                at: last.at - (604_800 - at) * 1_000,
                used: at * 1_000,
                follows: at > 0,
                ..last
            })
            .collect();
        it.battery().newest = last.at - 1_000;
        for id in 1..90 {
            let mut pack = it.battery().packs[0].clone();
            pack.id = battery_core::seam::PackId(id);
            pack.key = letters(&format!("BAT{}", id + 10));
            it.battery().packs.push(pack);
        }
    })
    .wait(400);
    let (many, more) = drawn(&desk);
    assert!(many <= battery_core::thin::MOST + 2, "{many}");
    assert!(more <= marks * 3, "{more} marks, not {marks}");
    desk.keys("f9");
    assert!(
        desk.says().ends_with("88 more batteries"),
        "{}",
        desk.says()
    );
}

/// The room that the frame says a page has is the room between its head and its tabs.
#[test]
fn a_page_ends_where_the_frame_says() {
    let mut desk = Desk::open();
    desk.keys("right");
    for high in [815., 656.] {
        desk.resize(1040., high);
        let chart = desk.drawn(&format!("track-{}", MOMENT.0));
        let page = high - frame::AROUND_BODY;
        let [_, over, _, tall] = history::chart_at(page);
        // The line around, the head and the air over the cards.
        assert_eq!(f32::from(chart.origin.y), 1. + 122. + 2. + over);
        // The air under them, what is free, the tabs and the line around.
        let under = page - over - tall;
        assert_eq!(
            f32::from(chart.bottom()) + under,
            high - 1. - 52. - 7. - 12.
        );
    }
}

/// No time that a daemon tells is so odd that the panel falls over it.
#[test]
fn a_history_from_before_all_time_can_be_read() {
    let mut desk = Desk::open();
    desk.keys("right").change(|it| {
        let last = *it.points.last().unwrap();
        let first = Point {
            at: i64::MIN,
            used: last.used - 3_600_000,
            ..last
        };
        let last = Point {
            follows: false,
            ..last
        };
        it.points = vec![first, last];
        it.battery().newest += 1;
    });
    desk.wait(400);
    assert_eq!(desk.look(|it| it.panel().model.spots().len()), 4);
    desk.keys("tab");
    if desk.look(|it| it.engine().field_id()) != Some(MOMENT) {
        desk.keys("tab");
    }
    desk.keys("enter home right right left");
    assert!(desk.says().starts_with("Off "), "{}", desk.says());
}

#[test]
fn a_word_finds_the_row_that_is_about_it() {
    let mut desk = Desk::open();
    desk.keys("l i d");
    let sleeps = [Rest::Suspend, Rest::Hibernate].map(Row::Rest);
    assert_eq!(desk.rows(), sleeps);
    desk.keys("q");
    assert_eq!((desk.state(), desk.rows()), (NOTHING, vec![]));
    desk.keys("escape");
    assert_eq!((desk.state(), desk.rows().len()), (MAIN, 7));
}

#[test]
fn a_press_on_what_sleeps_says_why() {
    let mut desk = Desk::open();
    desk.keys("alt-o");
    assert_eq!(desk.says(), "Plug in first");
    desk.change(|it| {
        it.told.sleep.block = Some(Block {
            app: letters("Lantern"),
            why: letters("Playing a film"),
        });
    });
    desk.keys("alt-u");
    assert_eq!(desk.says(), "Lantern blocks it");
    assert_eq!(desk.asked(), []);
}

/// `battery.page.told`: words that stand in a drawing are no words for a screen reader.
#[test]
fn what_only_stands_in_a_drawing_is_told_too() {
    let blocked = |desk: &mut Desk| {
        desk.change(|it| {
            it.told.sleep.block = Some(Block {
                app: letters("Lantern"),
                why: letters("Playing a film"),
            });
        });
    };
    let nothing = |_: &mut Desk| ();
    type Change = fn(&mut Desk);
    let all: [(&str, &str, Change, &str, &str); 7] = [
        (
            "charge=62 flow=-9000",
            "right",
            nothing,
            "Charge over time",
            "62%",
        ),
        ("charge=62", "f7", nothing, "Charge", "62%"),
        (
            "",
            "f8",
            nothing,
            "Energy used in all",
            " Wh · Estimated · ",
        ),
        (
            "holds=42000-56000 cycles=1",
            "f9",
            nothing,
            "Battery health",
            "Holds 75% of what it held new · 42.0 / 56.0 Wh · 1 cycle",
        ),
        (
            "holds=42000-56000 two=42000/56000/19800/26000",
            "f9",
            nothing,
            "Health of BAT1",
            "19.8 / 26.0 Wh",
        ),
        (
            "low=20 critical=10",
            "down right",
            nothing,
            "Power mode at each charge",
            " from 100%",
        ),
        (
            "",
            "down down down down down right",
            blocked,
            "What keeps it awake",
            "Lantern · Playing a film",
        ),
    ];
    for (with, keys, change, name, words) in all {
        let mut desk = Desk::with(with);
        // The sum of the energy takes a moment.
        desk.keys(keys).wait(2_000);
        change(&mut desk);
        let told = tree::named(&tree::tree(&mut desk.cx()));
        let found = told.iter().find(|it| it.0 == name);
        let (_, thing) = found.unwrap_or_else(|| panic!("{name} is not told: {told:#?}"));
        assert_eq!(tree::said(thing, "role"), "Image");
        let value = tree::said(thing, "value");
        assert!(value.contains(words), "{name}: {value}");
    }
}

/// `battery.page.told`, in the list: what a sign says, and what stands at the right end.
#[test]
fn a_row_is_told_with_its_signs_and_its_right_end() {
    let mut desk = Desk::with("charge=74 plugged flow=0 limits=70-80");
    let told = tree::named(&tree::tree(&mut desk.cx()));
    let rows: Vec<_> = told
        .iter()
        .filter(|it| tree::said(&it.1, "role") == "ListItem")
        .map(|(name, it)| (name.as_str(), tree::said(it, "description")))
        .collect();
    let of = |name| {
        let row = rows.iter().find(|it| it.0 == name);
        row.unwrap_or_else(|| panic!("{name} is not told: {rows:?}"))
            .1
    };
    let battery = of("Battery");
    assert!(battery.starts_with("Plugged in · Protected"), "{battery}");
    assert!(battery.ends_with("74%"), "{battery}");
    let used = rows.iter().filter(|it| it.1 == "In use").count();
    assert_eq!(used, 1, "{rows:?}");
}

#[test]
fn with_two_packs_a_limit_goes_to_the_one_that_is_shown() {
    let mut desk = Desk::with("plugged flow=0 limits=70-80 two=24100/26000/19800/26000");
    desk.keys("f7").click(&format!("option-{}-1", PACK.0));
    desk.pull(&grip(LIMITS, 0), (0., -54.));
    assert_eq!(desk.asked(), [Want::Limits(PackId(1), 60, 85)]);
}

/// What is said of a request is about its pack, also when the other one is shown by then.
#[test]
fn what_is_said_is_about_the_pack_that_was_asked() {
    for reply in [Reply::Done, Reply::Refused, Reply::Unknown] {
        let mut desk = Desk::with("plugged flow=0 limits=70-80 two=24100/26000/19800/26000");
        desk.keys("f7").click(&format!("option-{}-1", PACK.0));
        desk.pull(&grip(LIMITS, 0), (0., -54.));
        assert_eq!(desk.asked(), [Want::Limits(PackId(1), 60, 85)]);
        desk.click(&format!("option-{}-0", PACK.0));
        assert_eq!(desk.says(), "BAT1: setting 60 to 85% · 60 to 75% now");
        if reply == Reply::Done {
            desk.wait(1_300);
            assert_eq!(desk.says(), "BAT1 limits are 60 to 85%");
        } else {
            desk.daemon.borrow_mut().mute = true;
            desk.answer(reply);
            let says = ["Not set · still 60 to 75%", "The limits: no answer"];
            assert_eq!(desk.says(), says[usize::from(reply == Reply::Unknown)]);
        }
    }
    // The same with the switch for the limits, and with a battery that took others.
    let mut desk = Desk::with("plugged flow=0 limits=70-80 two=24100/26000/19800/26000");
    desk.keys("f7").click(&format!("option-{}-1", PACK.0));
    desk.keys("alt-b").click(&format!("option-{}-0", PACK.0));
    assert_eq!(desk.says(), "Taking the limits off: BAT1");
    desk.wait(1_300);
    assert_eq!(desk.says(), "BAT1 charges to 100% now");
    desk.daemon.borrow_mut().mute = true;
    desk.click(&format!("option-{}-1", PACK.0)).keys("alt-b");
    desk.click(&format!("option-{}-0", PACK.0));
    desk.answer(Reply::Done).change(|it| {
        it.battery().packs[1].limits.as_mut().unwrap().on = true;
    });
    assert_eq!(desk.says(), "BAT1 protected: 60 to 75%");
}

/// On a low screen the pictures are smaller, and every control is in sight.
#[test]
fn a_low_screen_shows_every_control() {
    // The panel on a screen that is 720 high, one that is 768, and one that is 800.
    for high in [656., 704., 736.] {
        for change in ["blocked", "two=24100/26000/19800/26000"] {
            every_control_is_seen(change, high);
        }
    }
}

fn every_control_is_seen(change: &str, high: f32) {
    let ways = ["right", "f7", "f8", "f9"];
    for (row, way) in (0..7).flat_map(|row| ways.map(|way| (row, way))) {
        if row > 0 && way != "right" {
            continue;
        }
        let mut desk = Desk::with(change);
        desk.resize(1040., high);
        desk.click(&format!("row-{row}")).keys(way);
        desk.wait(400);
        let fields = desk.look(|it| {
            let engine = it.engine();
            let all = 0..engine.view().fields.len();
            let seen = all.filter(|at| engine.field_seen(*at));
            let ids: Vec<_> = seen.map(|at| engine.view().fields[at].id).collect();
            ids
        });
        let foot = f32::from(desk.drawn("status").top());
        for id in fields {
            let names = ["field-{}", "track-{}", "option-{}-0"];
            let names = names.map(|it| it.replace("{}", &id.0.to_string()));
            let places = names.iter().filter_map(|it| desk.bounds(it));
            let places: Vec<_> = places.collect();
            assert!(!places.is_empty() || crate::panel::is_own(id), "{id:?}");
            for place in places {
                let end = f32::from(place.bottom());
                assert!(end <= foot, "{row} {way}: {id:?} ends at {end} of {foot}");
            }
        }
    }
}

#[test]
fn a_page_that_is_open_follows_what_the_daemon_tells() {
    let mut desk = Desk::open();
    desk.keys("f7");
    // The battery is taken out, and put in again.
    let battery = desk.daemon.borrow().told.battery.clone();
    desk.change(|it| it.told.battery = None);
    assert_eq!(desk.rows().len(), 3);
    desk.change(|it| it.told.battery = battery);
    assert_eq!(desk.rows().len(), 7);
    desk.click("row-3").keys("right");
    let modes = desk.daemon.borrow().told.modes.clone();
    desk.change(|it| it.told.modes = None);
    desk.change(|it| it.told.modes = modes);
    desk.change(|it| {
        let modes = it.told.modes.as_mut().unwrap();
        modes.held = Some(Hold {
            app: letters("Paper Boat"),
            mode: Mode::Performance,
        });
    });
    assert_eq!(desk.says(), "Paper Boat holds Performance");
}

/// The tab that was open last on a row is only opened again if it is there.
#[test]
fn a_tab_that_is_gone_is_not_opened_again() {
    let mut desk = Desk::open();
    desk.click("row-4").keys("right f7");
    let lock = Row::Rest(Rest::Lock);
    assert_eq!(desk.place(), (lock, Sheet::Levels));
    let battery = desk.daemon.borrow().told.battery.clone();
    desk.change(|it| it.told.battery = None);
    desk.click("row-5").click("row-4");
    assert_eq!(desk.place(), (lock, Sheet::First));
    desk.change(|it| it.told.battery = battery);
    assert_eq!(desk.place(), (lock, Sheet::Levels));
    desk.click("row-5").click("row-4");
    assert_eq!(desk.place(), (lock, Sheet::Levels));
}

/// A level that no daemon can have set is shown as not known. The others go on.
#[test]
fn a_level_that_is_not_known_is_not_offered() {
    let mut desk = Desk::open();
    desk.keys("f7").change(|it| {
        let reserve = it.told.sleep.reserve.as_mut().unwrap();
        reserve.at = 150;
    });
    desk.click(&field(RESERVE_ON));
    assert_eq!(desk.says(), "Not known how it is set");
    let warns = desk.look(|it| {
        let view = it.engine().view();
        let field = &view.fields[view.any_field(WARN).unwrap()];
        matches!(field.control, Control::Number { value: Some(0), .. }) && field.off
    });
    assert!(warns);
    assert!(desk.bounds(&grip(RESERVE_AT, 0)).is_none());
    assert_eq!(desk.asked(), []);
    desk.pull(&grip(LOW, 0), (0., -54.));
    let asked = desk.asked();
    assert!(matches!(asked[..], [Want::Levels(it)] if it.low.at == 30));
    desk.wait(700).change(|it| {
        it.told.sleep.reserve.as_mut().unwrap().at = 5;
    });
    desk.click(&field(RESERVE_ON));
    let asked = desk.asked();
    assert!(matches!(asked[..], [Want::Reserve(it)] if !it.on && it.at == 5));
}

/// The lid is chosen and not saved when the computer cannot do it any more. What is shown
/// then is what holds, and nothing is open.
#[test]
fn a_choice_that_is_shut_shows_what_holds() {
    let lid = |desk: &Desk| LIDS[desk.chosen(LID)].0;
    let ways = [("enter", Lid::Suspend), ("enter right right", Lid::Both)];
    for (keys, there) in ways {
        let mut desk = Desk::open();
        desk.click("row-5").keys("right").mark(LID).keys(keys);
        assert_eq!((desk.edits(), lid(&desk)), (Some(LID), there));
        desk.change(|it| it.told.sleep.hibernate = Can::No);
        assert_eq!(desk.edits(), None, "{keys}");
        assert_eq!(desk.look(|it| it.panel().open), None, "{keys}");
        assert_eq!(desk.look(|it| it.engine().field_id()), Some(LID));
        assert_eq!(lid(&desk), Lid::Suspend, "{keys}");
        desk.change(|it| it.told.idle.as_mut().unwrap().lid = Lid::Lock);
        assert_eq!(lid(&desk), Lid::Lock, "{keys}");
        assert_eq!(desk.asked(), []);
    }
}

/// The same behind a question, which gives back what was open.
#[test]
fn a_choice_behind_a_question_offers_nothing_that_is_gone() {
    let mut desk = Desk::with("plugged");
    desk.keys("f7").mark(LOW_DOES).keys("enter right");
    assert_eq!(desk.chosen(LOW_DOES), 3);
    desk.keys("alt-c");
    assert_eq!(desk.state(), CALIBRATE);
    desk.change(|it| it.told.modes = None).keys("escape");
    assert_eq!((desk.edits(), desk.chosen(LOW_DOES)), (None, 2));
    // Without such news it is as it was left.
    let mut desk = Desk::with("plugged");
    desk.keys("f7")
        .mark(LOW_DOES)
        .keys("enter right alt-c escape");
    let still = (Some(LOW_DOES), 3);
    assert_eq!((desk.edits(), desk.chosen(LOW_DOES)), still);
}

/// The sentence about a sum changes when it is read again. The choice goes on.
#[test]
fn an_open_choice_stays_when_only_its_words_change() {
    let mut desk = Desk::open();
    desk.keys("right f8").wait(400);
    desk.mark(PERIOD).keys("enter left");
    let sure = |desk: &Desk| {
        desk.look(|it| match it.panel().model.sums() {
            Sums::Known(sum) => sum.sure,
            _ => panic!("no sums"),
        })
    };
    assert_eq!(sure(&desk), Sure::High);
    if let Used::Apps { sure, .. } = &mut desk.daemon.borrow_mut().used[1] {
        *sure = Sure::Medium;
    }
    desk.wait(battery_core::model::USED_MS + 1_000);
    assert_eq!(sure(&desk), Sure::Medium);
    assert_eq!(desk.edits(), Some(PERIOD));
    // It is saved as if nothing had been.
    desk.keys("enter");
    assert_eq!(desk.look(|it| it.panel().model.period), Period::Charge);
}

/// Without a battery there is no level to hibernate at.
#[test]
fn without_a_battery_no_level_is_missed() {
    for reserve in [true, false] {
        let mut desk = Desk::open();
        desk.change(|it| {
            it.told.battery = None;
            if !reserve {
                it.told.sleep.reserve = None;
            }
        });
        desk.click("row-6");
        assert_eq!(
            desk.says(),
            "Not at a low battery · after 1 h idle",
            "{reserve}"
        );
    }
}

/// What a choice offers changes while it is open: it is drawn anew, and offers no more.
#[test]
fn an_open_choice_offers_nothing_that_is_gone() {
    let mut desk = Desk::open();
    desk.click("row-5").keys("right");
    desk.mark(LID).keys("enter");
    assert_eq!(desk.edits(), Some(LID));
    desk.change(|it| it.told.sleep.hibernate = Can::No);
    assert_eq!(desk.look(|it| it.engine().field_id()), Some(LID));
    // Those with hibernating are the last two.
    desk.keys("enter right right enter escape");
    let asked = desk.asked();
    let slept =
        |it: &Want| matches!(it, Want::Idle(it) if matches!(it.lid, Lid::Hibernate | Lid::Both));
    assert!(!asked.iter().any(slept), "{asked:?}");

    let mut desk = Desk::open();
    desk.keys("f7").mark(LOW_DOES).keys("enter");
    assert_eq!(desk.edits(), Some(LOW_DOES));
    desk.change(|it| it.told.modes = None);
    desk.keys("enter right enter escape");
    let does = desk.look(|it| it.panel().model.levels().unwrap().low.does);
    let modes = |it: &Want| {
        matches!(it, Want::Levels(it) if it.low.does != does
        && it.low.does != Does::Keep)
    };
    let asked = desk.asked();
    assert!(!asked.iter().any(modes), "{asked:?}");
}

/// The time that was not saved is red on the line it was meant for, and on no other.
#[test]
fn a_refused_time_is_red_where_it_was_set() {
    let stands = ["20 min", "15 min"];
    for (plugged, id) in [(false, ON_BATTERY), (true, PLUGGED)] {
        let mut desk = Desk::with("idle=20+40/15+45");
        desk.click("row-5").keys("right");
        desk.daemon.borrow_mut().mute = true;
        desk.mark(id).keys("enter 4 5 enter");
        assert_eq!(desk.asked().len(), 1);
        desk.answer(Reply::Refused);
        let red = |on| {
            desk.look(|it| {
                let handles = sleep::handles(it.panel().voice(), on, &DARK).unwrap();
                (handles.first.invalid, handles.first.name.to_string())
            })
        };
        assert_eq!(red(plugged), (true, "45 min".into()));
        assert_eq!(red(!plugged), (false, stands[usize::from(!plugged)].into()));
        let still = ["20 min and 1 h", "15 min and 1 h"][usize::from(plugged)];
        assert_eq!(desk.says(), format!("Not saved · still {still}"));
    }
}

/// The page tells a history that did not come from one that is empty.
#[test]
fn a_history_that_did_not_come_is_not_an_empty_one() {
    let says = |desk: &Desk| {
        let marks =
            desk.look(|it| history::ground(it.panel().voice(), None, false, &DARK, &|_, _| 1.));
        let mut texts = marks.iter().filter_map(|mark| match mark {
            kit::chart::Mark::Words { text, .. } => Some(text.to_string()),
            _ => None,
        });
        texts.next_back().unwrap_or_default()
    };
    let mut desk = Desk::with("no-history");
    assert_eq!(says(&desk), "The history is not known");
    desk.daemon.borrow_mut().forgets = false;
    desk.wait(battery_core::model::PAST_MS + 1_000);
    assert!(!says(&desk).contains("history"));
    let mut desk = Desk::open();
    desk.daemon.borrow_mut().points.clear();
    desk.keys("f5")
        .change(|it| it.battery().newest += 1)
        .wait(400);
    assert_eq!(says(&desk), "Nothing recorded yet");
}

/// A battery whose parts nobody has told is not one without anything to say.
#[test]
fn a_battery_without_packs_is_not_known_but_there() {
    let mut desk = Desk::open();
    desk.keys("right f9")
        .change(|it| it.battery().packs.clear());
    assert_eq!(desk.says(), "Its health is not known");
    // The page says so too, and is not left empty.
    let page = desk.look(|it| it.panel().page(it.engine()).blocks);
    assert!(matches!(&page[..], [looks::Block::Nothing(_, Some(says))] if says == "Not available"));
    desk.keys("f7");
    assert_eq!(desk.says(), "No charge limits on this battery");
    desk.keys("alt-b");
    assert_eq!(desk.asked(), []);
}

/// A field that the daemon refuses goes back to what holds, also where the marker is.
#[test]
fn what_is_refused_goes_back() {
    let mut desk = Desk::open();
    desk.click("row-5").keys("right");
    desk.daemon.borrow_mut().mute = true;
    desk.click(&field(SAME));
    assert_eq!(desk.asked().len(), 1);
    assert!(desk.is_busy(Kind::Idle));
    desk.answer(Reply::Refused);
    assert_eq!(desk.says(), "Not saved · still 20 min and 1 h");
    let on = desk.look(|it| {
        let view = it.engine().view();
        let at = view.any_field(SAME).unwrap();
        view.fields[at].control == Control::Switch { on: true }
    });
    assert!(on);
}

/// A number that cannot be stays open, whatever the daemon tells then, and Escape brings
/// back the one that holds.
#[test]
fn a_number_that_is_refused_stays_in_the_hand() {
    let mut desk = Desk::with("reserve=4:60:on");
    desk.keys("f7").mark(WARN).keys("enter 4 enter");
    assert_eq!(desk.edits(), Some(WARN));
    assert_eq!(desk.says(), "Takes 30 to 300 seconds");
    desk.change(|it| it.told.modes = None);
    assert_eq!(desk.edits(), Some(WARN));
    desk.keys("4 0 enter");
    let reserve = Reserve {
        on: true,
        at: 4,
        warn: 40,
    };
    assert_eq!(desk.asked(), [Want::Reserve(reserve)]);
    desk.wait(400).keys("enter 4 enter escape");
    assert_eq!(desk.look(|it| it.panel().model.reserve()), Some(reserve));
    assert_eq!((desk.edits(), desk.asked()), (None, vec![]));
}

/// `battery.page.same`: a number that is entered while the service is away for a moment
/// stays in the hand, and Enter takes it when the service is back.
#[test]
fn a_number_stays_in_the_hand_while_the_service_is_away() {
    for (field, number) in [(LOW, "2 4"), (WARN, "4 0"), (LIMITS, "9 5")] {
        let mut desk = Desk::with("limits=70-80 reserve=4:60:on");
        desk.keys("f7").mark(field).keys("enter").tell(News::Down);
        desk.keys(number).keys("enter");
        assert_eq!(desk.says(), "The service is away · Enter again soon");
        assert_eq!((desk.asked(), desk.edits()), (vec![], Some(field)));
        let told = desk.look(|it| it.panel().model.is_down());
        assert!(!told);
        desk.change(|_| {});
        desk.keys("enter");
        assert_eq!((desk.asked().len(), desk.edits()), (1, None), "{number}");
    }
}

/// Tab and Shift Tab keep what is in the hand, as Enter does, and go on to the next field
/// or the one before. Only Escape puts the old value back.
#[test]
fn tab_keeps_what_is_in_the_hand_and_goes_on() {
    let all = [
        (LEVELS, LIMITS, "9 5"),
        (LEVELS, LOW, "2 4"),
        (LEVELS, LOW_DOES, "right"),
        (LEVELS, CRITICAL, "up"),
        (LEVELS, RESERVE_AT, "up"),
        (LEVELS, WARN, "up"),
        (FIRST, ON_BATTERY, "right"),
        (FIRST, LID, "right"),
    ];
    for (page, field, moved) in all {
        let left = |key: &str| {
            let mut desk = Desk::with("limits=70-80 reserve=4:60:on");
            match page {
                LEVELS => desk.keys("f7"),
                _ => desk.click("row-5").keys("right"),
            };
            desk.mark(field).keys("enter").keys(moved).keys(key);
            let marked = desk.look(|it| it.engine().field_id());
            (desk.asked(), marked)
        };
        let (kept, marked) = left("enter");
        assert_eq!((kept.len(), marked), (1, Some(field)), "{field:?}");
        for key in ["tab", "shift-tab"] {
            let (asked, marked) = left(key);
            assert_eq!(asked, kept, "{field:?}, {key}");
            assert_ne!(marked, Some(field), "{field:?}, {key}");
        }
        assert_eq!(left("escape"), (vec![], Some(field)), "{field:?}");
    }
}

/// Tab past a field that nobody has changed asks for nothing, and neither does Tab in a
/// picture that is only read.
#[test]
fn tab_past_what_nobody_has_changed_asks_for_nothing() {
    for field in [LIMITS, LOW, LOW_DOES, RESERVE_AT, WARN] {
        let mut desk = Desk::with("limits=70-80 reserve=4:60:on");
        desk.keys("f7").mark(field).keys("enter tab");
        assert_eq!(desk.asked(), vec![], "{field:?}");
    }
    let mut desk = Desk::open();
    desk.keys("right").mark(MOMENT).keys("enter left left tab");
    assert_eq!(desk.asked(), vec![]);
    assert_ne!(desk.edits(), Some(MOMENT));
}

/// What is only read has nothing to keep. So Tab goes on from it, also if nobody could take a
/// value now.
#[test]
fn tab_goes_on_from_what_is_only_read_while_the_service_is_away() {
    for keys in ["enter left tab", "enter left shift-tab"] {
        let mut desk = Desk::open();
        desk.keys("right").mark(MOMENT).tell(News::Down).keys(keys);
        assert_eq!(desk.asked(), vec![], "{keys}");
        assert_ne!(desk.edits(), Some(MOMENT), "{keys}");
    }
}

/// A number that cannot be is not kept by Tab either. It stays in the hand, as after Enter,
/// and so does one that nobody can take now.
#[test]
fn tab_stays_with_a_number_that_cannot_be_kept() {
    for key in ["enter", "tab", "shift-tab"] {
        let mut desk = Desk::with("limits=70-80 reserve=4:60:on");
        desk.keys("f7").mark(RESERVE_AT).keys("enter 9 9").keys(key);
        assert_eq!((desk.asked(), desk.edits()), (vec![], Some(RESERVE_AT)));
        desk.keys("escape");

        let mut desk = Desk::with("limits=70-80 reserve=4:60:on");
        desk.keys("f7").mark(LOW).keys("enter");
        desk.tell(News::Down).keys("2 4").keys(key);
        assert_eq!(desk.says(), "The service is away · Enter again soon");
        assert_eq!((desk.asked(), desk.edits()), (vec![], Some(LOW)), "{key}");
    }
}

/// The last field of the page too, from which Tab goes round to the first: what was typed
/// stays, and the line says what the field takes.
#[test]
fn tab_does_not_go_round_from_a_number_that_cannot_be() {
    for key in ["enter", "tab", "shift-tab"] {
        let mut desk = Desk::with("limits=70-80 reserve=4:60:on");
        desk.keys("f7").mark(WARN).keys("enter 9 9 9").keys(key);
        assert_eq!((desk.asked(), desk.edits()), (vec![], Some(WARN)), "{key}");
        assert_eq!(desk.says(), "Takes 30 to 300 seconds", "{key}");
        let shown = desk.look(|it| {
            let view = it.engine().view();
            view.fields[view.any_field(WARN).unwrap()].control.value()
        });
        assert_eq!(shown, Value::Number(Some(999)), "{key}");
        desk.keys("escape").check("giving it up");
    }
}

/// `kit.draft.untouched`, `kit.draft.enter`: a field that was only opened is not one in which
/// something was typed. It hears what the daemon tells, Escape shows that, and Enter asks for
/// nothing.
#[test]
fn a_field_that_was_only_opened_hears_the_news() {
    type Change = fn(&mut Pretend);
    let all: [(FieldId, Change, &str); 3] = [
        (LOW, |it| it.battery().levels.low.at = 25, "25%"),
        (
            LIMITS,
            |it| {
                let limits = it.battery().packs[0].limits.as_mut().unwrap();
                (limits.resume, limits.stop) = (60, 90);
            },
            "60–90%",
        ),
        (
            RESERVE_AT,
            |it| it.told.sleep.reserve.as_mut().unwrap().at = 3,
            "3%",
        ),
    ];
    for (field, news, now) in all {
        for key in ["escape", "enter", "tab"] {
            let mut desk = Desk::with("limits=70-80 reserve=4:60:on");
            desk.keys("f7").mark(field).keys("enter");
            let edit = |desk: &Desk| desk.look(|it| it.engine().edit().cloned());
            assert!(edit(&desk).is_some_and(|it| !it.typed), "{field:?}");
            desk.change(news);
            let heard = edit(&desk).unwrap();
            let now = Value::Own(letters(now));
            assert_eq!((heard.before, heard.typed), (now.clone(), false));
            desk.keys(key);
            assert_eq!(desk.asked(), vec![], "{field:?}, {key}");
            let shown = desk.look(|it| {
                let view = it.engine().view();
                view.fields[view.any_field(field).unwrap()].control.value()
            });
            assert_eq!(shown, now, "{field:?}, {key}");
        }
    }
}

/// What the hand has done stays over the news, and Escape gives the news.
#[test]
fn a_moved_number_stays_over_the_news() {
    let mut desk = Desk::with("limits=70-80 reserve=4:60:on");
    desk.keys("f7").mark(LOW).keys("enter up");
    desk.change(|it| it.battery().levels.low.at = 25);
    let edit = desk.look(|it| it.engine().edit().cloned()).unwrap();
    assert_eq!(
        (edit.before, edit.typed),
        (Value::Own(letters("25%")), true)
    );
    let held = desk.look(|it| it.panel().voice().draft()).unwrap();
    assert!(held.starts_with("Low at 21%"), "{held}");
    desk.keys("escape");
    assert_eq!(desk.look(|it| it.panel().value_of(LOW)), "25%");
}

/// The engine knows a number that was moved for one that was typed: it is not drawn as if
/// the service held it.
#[test]
fn a_moved_number_is_a_change_to_the_engine() {
    let changed = |desk: &Desk| desk.look(|it| it.engine().is_changed());
    for (field, moved) in [(LIMITS, "up"), (LOW, "2 4"), (RESERVE_AT, "up")] {
        let mut desk = Desk::with("limits=70-80 reserve=4:60:on");
        desk.keys("f7").mark(field).keys("enter");
        assert!(!changed(&desk), "{field:?}");
        desk.keys(moved);
        assert!(changed(&desk), "{field:?}");
        desk.change(|_| {});
        assert!(changed(&desk), "{field:?} after news of something else");
    }
}

/// The reason for not sleeping is another one with each film, and the time that is left with
/// each minute: a shell that runs for weeks does not keep them all.
#[test]
fn what_was_said_long_ago_is_forgotten() {
    let mut desk = Desk::open();
    desk.keys("f7");
    let block = |app: &str, why: &str| Block {
        app: letters(app),
        why: letters(why),
    };
    for n in 0..1_200 {
        let why = format!("Playing film {n}");
        desk.change(|it| it.told.sleep.block = Some(block("Lantern", &why)));
    }
    let count = desk.look(|it| it.panel().words.count());
    assert!(count < 1_100, "{count} texts");
    // What is on the page and in the line is still there.
    let names: Vec<String> = desk.look(|it| {
        let view = it.engine().view();
        let fields = view.fields.iter().map(|it| it.name);
        let commands = view.commands.iter().map(|it| it.name);
        let tabs = view.tabs.iter().map(|it| it.name);
        let all = fields.chain(commands).chain(tabs);
        all.map(|name| it.panel().words.text(name)).collect()
    });
    assert!(
        names.len() > 8 && names.iter().all(|it| !it.is_empty()),
        "{names:?}"
    );
}

/// A text of others that is too long is cut after a whole letter, and not between it and its
/// accent.
#[test]
fn a_long_text_is_cut_between_letters() {
    // The core cuts after 199 characters. That is within each of these: they have two
    // characters, seven, and three, one of them after two others.
    let family = "\u{1f469}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}";
    let all = [("e\u{301}", 0), (family, 0), ("a\u{301}\u{323}", 2)];
    // The daemon tells it by itself, or in answer to a question, when the clock brings it.
    for ((letter, extra), asked) in all.into_iter().flat_map(|it| [(it, false), (it, true)]) {
        let mut desk = Desk::open();
        let why = "x".repeat(extra) + &letter.repeat(150);
        let end = why.chars().nth(199).unwrap();
        assert!(letter.chars().skip(1).any(|it| it == end), "{letter}");
        let block = |it: &mut Pretend| {
            it.told.sleep.block = Some(Block {
                app: letters("Lantern"),
                why: letters(&why),
            });
        };
        if asked {
            block(&mut desk.daemon.borrow_mut());
            desk.keys("f5").wait(3_000);
        } else {
            desk.change(block);
        }
        let sleep = |it: &Panel| {
            let sleep = it.panel().model.sleep.as_ref().unwrap();
            kit_core::desk::words::string(&sleep.block.as_ref().unwrap().why)
        };
        let shown = desk.look(sleep);
        let bare = shown.strip_suffix('…').unwrap();
        let count = bare.trim_start_matches('x').len();
        assert_eq!(count % letter.len(), 0, "{shown}");
        assert!(shown.chars().count() > 190 && shown.chars().count() <= 200);
    }
}

/// A number that cannot be says its rule while it is typed, and not only that it is wrong.
#[test]
fn what_cannot_be_says_its_rule() {
    let mut desk = Desk::with("limits=70-80");
    desk.keys("f7");
    for (field, number, rule) in [
        (LIMITS, "6 0", "Resume stays below stop"),
        (LIMITS, "1 2 0", "Stop takes 1 to 100%"),
        (LOW, "5", "Critical is at 10%"),
        (CRITICAL, "3 0", "Low is at 20%"),
        (RESERVE_AT, "3 0", "Takes 1 to 20%"),
    ] {
        desk.mark(field).keys("enter").keys(number);
        assert_eq!(desk.says(), rule);
        desk.keys("enter");
        assert_eq!(desk.says(), rule);
        assert_eq!((desk.asked(), desk.edits()), (vec![], Some(field)));
        desk.keys("escape");
        assert_eq!(desk.edits(), None);
    }
}

/// What is not known is no mistake of the owner.
#[test]
fn a_level_that_is_not_known_is_not_wrong() {
    for change in [
        "no-reserve",
        "no-hibernating",
        "no-times",
        "no-packs",
        "nothing",
    ] {
        let desk = Desk::with(if change == "nothing" { "" } else { change });
        let marked = desk.look(|it| [LEVELS, FIRST].map(|tab| it.engine().tab_tells(tab)));
        assert_eq!(marked, [false, false], "{change}");
    }
}

/// `battery.page.same`: a field that is open and not changed follows what the daemon tells;
/// after Escape every one does. Tab keeps what was chosen, as Enter does.
#[test]
fn an_open_field_gives_back_what_holds_now() {
    let lid = |desk: &Desk| LIDS[desk.chosen(LID)].0;
    for (moved, leaves) in [
        ("enter", "escape"),
        ("enter right", "escape"),
        ("enter", "tab"),
        ("enter right", "tab"),
    ] {
        let mut desk = Desk::open();
        desk.click("row-5").keys("right").mark(LID).keys(moved);
        desk.change(|it| it.told.idle.as_mut().unwrap().lid = Lid::Lock);
        assert_eq!(desk.edits(), Some(LID));
        if moved == "enter" {
            assert_eq!(lid(&desk), Lid::Lock, "nobody has changed it");
        }
        desk.keys(leaves);
        let asked = desk.asked().len();
        let after = match (moved, leaves) {
            ("enter right", "tab") => (Lid::Hibernate, 1),
            _ => (Lid::Lock, 0),
        };
        assert_eq!((lid(&desk), asked), after, "{moved}, {leaves}");
    }

    let warn = |desk: &Desk| {
        desk.look(|it| {
            let view = it.engine().view();
            view.fields[view.any_field(WARN).unwrap()].control.value()
        })
    };
    for typed in ["enter", "enter up", "enter 4", "enter 4 enter"] {
        let mut desk = Desk::with("reserve=4:60:on");
        desk.keys("f7").mark(WARN).keys(typed);
        desk.change(|it| it.told.sleep.reserve.as_mut().unwrap().warn = 90);
        desk.keys("escape");
        assert_eq!(warn(&desk), Value::Number(Some(90)), "{typed}");
    }

    // Enter on what was not changed asks for nothing, least of all for what was before.
    let mut desk = Desk::with("plugged");
    desk.keys("f7").mark(LOW_DOES).keys("enter");
    desk.change(|it| it.battery().levels.low.does = Does::Use(Mode::Performance));
    desk.keys("enter");
    assert_eq!(desk.asked(), []);

    // Left with a press on another row: that does not count against the next change.
    let mut desk = Desk::open();
    desk.click("row-5").keys("right").mark(LID).keys("enter");
    desk.click("row-0").click("row-5").mark(LID);
    let was = desk.chosen(LID);
    desk.keys("enter right enter");
    let asked = desk.asked();
    assert!(
        matches!(asked[..], [Want::Idle(idle)] if idle.lid == LIDS[was + 1].0),
        "{asked:?}"
    );

    // A press on another option leaves the one that was moved, and is the one that counts.
    let mut desk = Desk::open();
    desk.keys("right").mark(RANGE).keys("enter right right");
    desk.click(&format!("option-{}-1", RANGE.0));
    assert_eq!(desk.chosen(RANGE), 1);
}

/// The pack whose limit is in the hand is taken out: the limit goes with it.
#[test]
fn a_limit_goes_with_its_pack() {
    let mut desk = Desk::with("charge=74 plugged flow=0 two=24100/26000/19800/26000");
    desk.keys("f7").mark(PACK).keys("enter right enter");
    desk.mark(LIMITS).keys("enter up");
    assert_eq!((desk.edits(), desk.asked()), (Some(LIMITS), vec![]));
    desk.change(|it| it.battery().packs.truncate(1));
    assert_eq!(desk.says(), "Another battery is shown · nothing saved");
    desk.keys("enter");
    assert_eq!(desk.asked(), []);
}

/// `battery.key.meant`: an open field goes, and the marker with it to the list, where Enter would press the
/// large button of the row.
#[test]
fn a_key_that_was_meant_for_a_field_that_is_gone_asks_nothing() {
    type Goes = fn(&mut Pretend);
    let dozes: Goes = |it| it.told.dozes = false;
    let idle: Goes = |it| it.told.idle = None;
    let hibernates: Goes = |it| it.told.sleep.hibernate = Can::No;
    let calibrates: Goes = |it| it.battery().packs[0].calibrates = Some(Phase::Draining);
    let used: Goes = |it| it.used = [Used::Failed, Used::Failed];
    let full = "charge=74 plugged flow=0";
    for (with, row, tab, id, typed, goes, wait) in [
        ("", "row-5", "right", ON_BATTERY, "enter left", dozes, 0),
        ("", "row-6", "right", ON_BATTERY, "enter left", idle, 0),
        (
            "reserve=4:60:on",
            "row-0",
            "f7",
            RESERVE_AT,
            "enter 6",
            hibernates,
            0,
        ),
        (full, "row-2", "f7", LIMITS, "enter up", calibrates, 0),
        ("", "row-0", "f8", APPS, "enter down", used, 61_000),
        // Not only an open one: a switch flips with the same key.
        (
            "reserve=4:60:on",
            "row-0",
            "f7",
            RESERVE_ON,
            "tab shift-tab",
            hibernates,
            0,
        ),
    ] {
        for key in ["enter", "space"] {
            let mut desk = Desk::with(with);
            desk.click(row).keys(tab).wait(400).mark(id).keys(typed);
            desk.asked();
            desk.change(goes).wait(wait);
            let why = desk.says();
            desk.keys(key);
            assert_eq!(desk.asked(), [], "{id:?}");
            assert!(
                desk.says().contains(" · nothing "),
                "{id:?}: {}",
                desk.says()
            );
            // A field that was open says so at once.
            let read = id == APPS || id == RESERVE_ON;
            assert!(read || desk.says() == why, "{id:?}: {why}");
        }
    }
}

/// Only what was on its way is kept: then the keys do again what they always do.
#[test]
fn only_the_keys_that_were_on_their_way_are_kept() {
    let suspend = || vec![Want::Rest(Rest::Suspend)];
    let gone = |keys: &str| {
        let mut desk = Desk::open();
        desk.click("row-5")
            .keys("right")
            .mark(ON_BATTERY)
            .keys(keys);
        desk.change(|it| it.told.dozes = false);
        assert_eq!(
            desk.says(),
            "Automatic sleep is not available · nothing saved"
        );
        desk
    };
    let mut desk = gone("enter 4");
    // The rest of the number does not look for a row, and Escape does not close the panel.
    desk.keys("5 backspace left").wait(1_500).keys("5 enter");
    assert_eq!((desk.rows().len(), desk.asked()), (7, vec![]));
    assert_eq!(desk.place().0, Row::Rest(Rest::Suspend));
    // Neither does one that is pressed twice, or held.
    desk.keys("enter").wait(1_900).keys("enter");
    assert_eq!(desk.asked(), []);
    desk.wait(2_100).keys("enter");
    assert_eq!(desk.asked(), suspend());

    // Later they are not a part of it any more.
    let mut desk = gone("enter 4");
    desk.wait(3_000).keys("up enter");
    assert_eq!(desk.asked(), [Want::Rest(Rest::Lock)]);

    // An Enter is, however long that takes.
    let mut desk = gone("enter 4");
    desk.wait(60_000).keys("enter");
    assert_eq!(desk.asked(), []);

    // Alt says by itself what it does.
    let mut desk = gone("enter 4");
    desk.keys("alt-u");
    assert_eq!(desk.asked(), suspend());

    // So does the hand.
    let mut desk = gone("enter 4");
    desk.click("row-5").keys("enter");
    assert_eq!(desk.asked(), suspend());
}

/// The same with the chosen row and with a question.
#[test]
fn an_enter_that_was_meant_for_a_row_or_a_question_that_is_gone_asks_nothing() {
    let mut desk = Desk::open();
    desk.change(|it| it.told.battery = None).keys("enter");
    assert_eq!(desk.asked(), []);
    assert_eq!(desk.says(), "Lock is chosen now · nothing done");
    desk.wait(2_100).keys("enter");
    assert_eq!(desk.asked(), [Want::Rest(Rest::Lock)]);

    // Whoever has looked at "Try again" for so long means that.
    let mut desk = Desk::open();
    desk.tell(News::Down).wait(GONE_MS + 3_000);
    assert_eq!(desk.state(), DOWN);
    desk.change(|_| {}).keys("enter");
    assert_eq!((desk.state(), desk.asked()), (MAIN, vec![]));
    assert_eq!(desk.says(), "Battery is chosen now · nothing done");

    let mut desk = Desk::with("charge=74 plugged flow=0");
    desk.keys("right alt-c");
    assert_eq!(desk.state(), CALIBRATE);
    desk.change(|it| it.battery().plugged = false);
    assert_eq!(
        (desk.state(), desk.says()),
        (MAIN, "Plug in first · nothing done".into())
    );
    desk.keys("enter");
    assert_eq!(
        (desk.asked(), desk.says()),
        (vec![], "Plug in first · nothing done".into())
    );
}

/// `battery.key.meant`: Ctrl+Enter answers a question and saves a field, so it is meant for
/// them like Enter alone.
#[test]
fn ctrl_enter_for_a_question_or_a_field_that_is_gone_asks_nothing() {
    for row in ["row-0", "row-5", "row-6"] {
        let mut desk = Desk::with("charge=74 plugged flow=0");
        desk.click(row).keys("right alt-c");
        assert_eq!(desk.state(), CALIBRATE);
        desk.change(|it| it.battery().plugged = false);
        desk.keys("ctrl-enter");
        assert_eq!(desk.asked(), [], "{row}");
        assert_eq!(desk.says(), "Plug in first · nothing done");
    }
    let mut desk = Desk::open();
    desk.click("row-6").keys("right").mark(ON_BATTERY);
    desk.keys("enter 4").change(|it| it.told.idle = None);
    desk.keys("ctrl-enter");
    assert_eq!(desk.asked(), []);
}

/// No key opens the way for an Enter that comes right after it, whether it moves the marker
/// or not.
#[test]
fn an_enter_after_another_key_is_meant_for_what_is_gone_too() {
    let first = [
        "tab",
        "shift-tab",
        "ctrl-tab",
        "down",
        "up",
        "left",
        "right",
        "home",
        "4",
        "tab down tab",
    ];
    for key in first {
        // A field.
        let mut desk = Desk::open();
        desk.click("row-6").keys("right").mark(ON_BATTERY);
        desk.keys("enter 4").change(|it| it.told.idle = None);
        desk.keys(key).keys("enter");
        assert_eq!(desk.asked(), [], "{key}");
        assert!(desk.says().contains(" · nothing "), "{}", desk.says());

        // The chosen row.
        let mut desk = Desk::open();
        desk.keys("right").change(|it| it.told.battery = None);
        desk.keys(key).keys("enter");
        assert_eq!(desk.asked(), [], "{key}");
        assert!(desk.says().contains(" · nothing "), "{}", desk.says());

        // A question.
        let mut desk = Desk::with("charge=74 plugged flow=0");
        desk.click("row-6").keys("right alt-c");
        desk.change(|it| it.battery().plugged = false);
        desk.keys(key).keys("enter");
        assert_eq!(desk.asked(), [], "{key}");
    }
}

/// A letter goes to the search, and what it finds is not what the next Enter was meant for,
/// nor is what comes back when the search is empty again.
#[test]
fn a_search_does_not_end_what_was_lost() {
    let mut desk = Desk::open();
    desk.keys("right").change(|it| it.told.battery = None);
    // The daemon tells it once more meanwhile.
    desk.keys("4").change(|_| {});
    assert_eq!(desk.says(), "Nothing found");
    desk.keys("enter enter enter").wait(1_000).keys("enter");
    assert_eq!(desk.asked(), []);
    assert_eq!(desk.says(), "Lock is chosen now · nothing done");
}

/// The question stays, but Enter would ask for something else.
#[test]
fn an_enter_for_a_question_that_news_has_rewritten_asks_nothing() {
    for enter in ["enter", "ctrl-enter"] {
        let mut desk = Desk::with("charge=18 reserve=4:60:off");
        desk.keys("f7").mark(RESERVE_ON).keys("enter");
        assert_eq!(desk.state(), RESERVE);
        desk.change(|it| it.told.sleep.reserve.as_mut().unwrap().at = 20);
        desk.keys(enter);
        assert_eq!((desk.state(), desk.asked()), (RESERVE, vec![]));
        assert_eq!(desk.says(), "It has changed · nothing done");
        // It has been read by now.
        desk.wait(2_100).keys(enter);
        let reserve = Reserve {
            on: true,
            at: 20,
            warn: 60,
        };
        assert_eq!(desk.asked(), [Want::Reserve(reserve)]);

        // The other pack.
        let mut desk = Desk::with("charge=74 plugged flow=0 two=24100/26000/19800/26000");
        desk.keys("f7").mark(PACK).keys("enter right enter alt-c");
        assert_eq!((desk.state(), desk.asked()), (CALIBRATE, vec![]));
        desk.change(|it| it.battery().packs.truncate(1));
        desk.keys(enter);
        assert_eq!((desk.state(), desk.asked()), (CALIBRATE, vec![]));
        assert_eq!(desk.says(), "It has changed · nothing done");
        // Escape does what it says.
        desk.keys("escape");
        assert_eq!((desk.state(), desk.asked()), (MAIN, vec![]));
    }
}

/// The marker stays where it is, but the key would do the contrary by now.
#[test]
fn a_key_for_a_switch_or_a_button_that_news_has_turned_asks_nothing() {
    for key in ["space", "enter"] {
        let mut desk = Desk::with("reserve=4:60:off");
        desk.keys("f7").mark(RESERVE_ON);
        desk.change(|it| it.told.sleep.reserve.as_mut().unwrap().on = true);
        desk.keys(key);
        assert_eq!((desk.asked(), desk.state()), (vec![], MAIN));
        assert_eq!(desk.says(), "It has changed · nothing saved");
    }
    let mut desk = Desk::with("limits=60-80:on");
    desk.change(|it| it.battery().packs[0].limits.as_mut().unwrap().on = false);
    desk.keys("enter");
    assert_eq!(desk.asked(), []);
    assert_eq!(desk.says(), "It has changed · nothing done");
}

/// Once a key does something again, the line does not say any more that nothing was done.
#[test]
fn the_line_does_not_say_nothing_done_when_something_is() {
    let mut desk = Desk::open();
    desk.change(|it| it.told.battery = None).keys("enter");
    assert_eq!(desk.says(), "Lock is chosen now · nothing done");
    desk.wait(2_100).keys("enter");
    assert_eq!(desk.asked(), [Want::Rest(Rest::Lock)]);
    assert!(!desk.says().contains("nothing done"), "{}", desk.says());
}

/// `battery.press.meant`: a click that was on its way to a button is not for what the button
/// does by now. The button has not moved, but another row is chosen.
#[test]
fn a_press_that_was_meant_for_another_act_of_the_button_asks_nothing() {
    let gone = || {
        let mut desk = Desk::open();
        desk.click("row-2").keys("right").wait(2_100);
        assert_eq!(desk.place().0, Row::Mode(Mode::Balanced));
        desk.change(|it| it.told.battery = None);
        assert_eq!(desk.place().0, Row::Rest(Rest::Lock));
        desk
    };
    let lock = || vec![Want::Rest(Rest::Lock)];
    let mut desk = gone();
    desk.click("button-3");
    assert_eq!(desk.asked(), []);
    assert_eq!(desk.says(), "Lock is chosen now · nothing done");
    // Whoever presses again has read that.
    desk.click("button-3");
    assert_eq!(desk.asked(), lock());

    // So has whoever takes so long.
    let mut desk = gone();
    desk.wait(1_900).click("button-3");
    assert_eq!(desk.asked(), []);
    let mut desk = gone();
    desk.wait(2_000).click("button-3");
    assert_eq!(desk.asked(), lock());

    // Whoever chooses a row knows what the button does from then on.
    let mut desk = gone();
    desk.click("row-5").click("button-3");
    assert_eq!(desk.asked(), [Want::Rest(Rest::Suspend)]);

    // It slept for a moment in between, and was pressed while it did.
    let mut desk = Desk::open();
    desk.keys("right").wait(2_100);
    desk.change(|it| it.battery().packs.clear())
        .click("button-3");
    assert_eq!(desk.asked(), []);
    desk.change(|it| it.told.battery = None).click("button-3");
    assert_eq!(desk.asked(), []);
}

/// The button has other words, but a press asks for the same.
#[test]
fn a_press_on_a_button_that_only_changed_its_words_acts() {
    let mut desk = Desk::with("limits=60-80:off two=24100/26000/19800/26000");
    desk.keys("right").wait(2_100);
    let name = |desk: &Desk| desk.look(|it| it.panel().voice().protects());
    let was = name(&desk);
    desk.change(|it| it.battery().packs.truncate(1));
    assert_ne!(was, name(&desk));
    desk.click("button-3");
    assert!(matches!(desk.asked()[..], [Want::Protect(_, true)]));
}

/// The same row and the same button, but it does the contrary by now.
#[test]
fn a_press_on_a_button_that_news_has_turned_asks_nothing() {
    let mut desk = Desk::with("limits=60-80:on");
    desk.keys("right").wait(2_100);
    desk.change(|it| it.battery().packs[0].limits.as_mut().unwrap().on = false);
    desk.click("button-3");
    assert_eq!(desk.asked(), []);
    assert_eq!(desk.says(), "It has changed · nothing done");
}

/// A question is taken away, and the large button of the page lies where its act was.
#[test]
fn a_press_that_was_meant_for_a_question_that_is_gone_asks_nothing() {
    let mut desk = Desk::with("charge=74 plugged flow=0");
    desk.click("row-6").keys("right alt-c");
    assert_eq!(desk.state(), CALIBRATE);
    desk.change(|it| it.battery().plugged = false);
    assert_eq!(desk.state(), MAIN);
    desk.click("button-3");
    assert_eq!(desk.asked(), []);
    assert_eq!(desk.says(), "Hibernate is chosen now · nothing done");
    desk.click("button-3");
    assert_eq!(desk.asked(), [Want::Rest(Rest::Hibernate)]);
}

/// `battery.count.cancel`: what stopped the calibration cancels the countdown at once.
#[test]
fn the_first_press_cancels_a_countdown_whatever_the_button_did_before() {
    let mut desk = Desk::with("charge=74 plugged flow=0");
    desk.change(|it| it.battery().packs[0].calibrates = Some(Phase::Draining));
    desk.keys("right").wait(3_000);
    desk.change(|it| it.count(3_400, 60));
    desk.click("button-11");
    assert_eq!(desk.asked(), [Want::Spare]);
}

/// What the daemon tells after a press is news, and has turned the button.
#[test]
fn a_second_press_within_two_seconds_does_not_undo_the_first() {
    let mut desk = Desk::open();
    desk.click("switch-Command(1)").wait(500);
    assert_eq!(desk.asked(), [Want::Awake(true)]);
    desk.click("switch-Command(1)");
    assert_eq!(desk.asked(), []);
    assert_eq!(desk.says(), "It has changed · nothing done");
    desk.click("switch-Command(1)");
    assert_eq!(desk.asked(), [Want::Awake(false)]);
}

/// A field comes while the settings are open: the battery is put in, or the service goes and
/// it is not known any more that there is none.
#[test]
fn what_the_first_view_is_comes_to_open_settings() {
    let fields = |desk: &Desk| desk.look(|it| it.engine().view().fields.len());
    for keys in ["alt-enter", "alt-enter f1"] {
        let mut desk = Desk::open();
        desk.keys(keys).change(|it| it.told.battery = None);
        assert_eq!((desk.state(), fields(&desk)), (PREFS, 0));
        let battery = Pretend::afternoon().told.battery;
        let tab = desk.look(|it| it.engine().view().open_tab);
        desk.change(|it| it.told.battery = battery);
        assert_eq!((desk.state(), fields(&desk)), (PREFS, 2));
        assert_eq!(desk.look(|it| it.engine().view().open_tab), tab);

        desk.change(|it| it.told.battery = None).tell(News::Down);
        desk.wait(GONE_MS + 1_000);
        assert_eq!((desk.state(), fields(&desk)), (PREFS, 2));
        desk.keys("escape");
        assert_eq!(desk.state(), DOWN);
    }
}

// ---- At random ----

struct Chance(u64);

impl Chance {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, end: u64) -> u64 {
        self.next() % end
    }
    fn of<'a, T>(&mut self, all: &'a [T]) -> &'a T {
        &all[self.below(all.len() as u64) as usize]
    }
}

const KEYS: &[&str] = &[
    "up",
    "down",
    "left",
    "right",
    "home",
    "end",
    "enter",
    "enter",
    "enter",
    "ctrl-enter",
    "shift-enter",
    "4",
    "escape",
    "tab",
    "shift-tab",
    "shift-up",
    "shift-down",
    "shift-right",
    "space",
    "f5",
    "f7",
    "f8",
    "f9",
    "f1",
    "ctrl-tab",
    "alt-enter",
    "alt-a",
    "alt-b",
    "alt-c",
    "alt-h",
    "alt-k",
    "alt-l",
    "alt-m",
    "alt-o",
    "alt-p",
    "alt-r",
    "alt-u",
    "alt-v",
    "alt-w",
    "alt-x",
    "alt-z",
    "1",
    "4",
    "0",
    "5",
    "backspace",
    "l",
    "i",
    "q",
];

const PARTS: &[&str] = &[
    "row-0",
    "row-1",
    "row-2",
    "row-3",
    "row-4",
    "row-5",
    "row-6",
    "button-2",
    "button-3",
    "button-3",
    "button-9",
    "button-10",
    "button-11",
    "button-12",
    "button-13",
    "button-21",
    "button-22",
    "field-4",
    "field-6",
    "field-9",
    "field-12",
    "field-16",
    "field-18",
    "field-21",
    "option-1-1",
    "option-1-2",
    "option-2-0",
    "option-2-1",
    "option-7-1",
    "option-10-0",
    "option-14-0",
    "option-14-1",
    "option-23-2",
    "option-23-5",
    "track-3-2",
    "track-5-2",
    "track-8-2",
    "track-11-2",
    "tab-0",
    "tab-1",
    "tab-2",
    "tab-3",
];

const PULLS: &[&str] = &[
    "track-0",
    "track-15",
    "track-20",
    "track-22",
    "track-3-0",
    "track-3-1",
    "track-3-3",
    "track-5-0",
    "track-8-0",
    "track-8-1",
    "track-11-0",
];

/// A field of the open page is opened, moved, and perhaps the daemon tells something that
/// has to do with it. Enter comes then, and was meant for that field.
fn choose(chance: &mut Chance, desk: &mut Desk) {
    let fields = desk.look(|it| {
        let (engine, view) = (it.engine(), it.engine().view());
        let fields = view.fields.iter().enumerate();
        let fields = fields.filter(|(at, field)| !field.off && engine.field_seen(*at));
        fields.map(|(_, field)| field.id).collect::<Vec<_>>()
    });
    if fields.is_empty() {
        return;
    }
    let mut id = *chance.of(&fields);
    // What these show can become another value while they are open.
    let mut values = [LID, WARN, LOW_DOES].into_iter();
    let value = values.rfind(|it| fields.contains(it));
    let value = value.filter(|_| chance.below(3) == 0);
    id = value.unwrap_or(id);
    println!("  opens {id:?}");
    // The marker does not come out of a question, nor past something that is open.
    desk.keys("escape");
    for _ in 0..20 {
        if desk.look(|it| it.engine().field_id()) == Some(id) {
            break;
        }
        desk.keys("tab");
    }
    desk.keys("enter");
    for _ in 0..chance.below(4) {
        let key = *chance.of(&["left", "right", "up", "down", "4"]);
        println!("  {key}");
        desk.keys(key);
    }
    let about = *chance.of(&[5, 6, 7, 8, 10, 16, 17, 18, 18, 21, 22, 99]);
    let about = if value.is_some() { 23 } else { about };
    if about < 99 {
        hear(about, chance, desk);
    }
    if about == 10 || about == 21 {
        desk.wait(61_000);
    }
    let key = *chance.of(&["enter", "enter", "escape", "tab", "left"]);
    println!("  {key}");
    desk.keys(key);
}

/// Keys that were on their way when news came. None of them says what it is for.
const LATE: &[&str] = &[
    "enter",
    "enter",
    "enter",
    "ctrl-enter",
    "space",
    "tab",
    "shift-tab",
    "ctrl-tab",
    "down",
    "up",
    "left",
    "right",
    "4",
];

/// The owner is at a question, a switch, a number or a row, news comes that has to do with
/// it, and then some keys.
fn aim(chance: &mut Chance, desk: &mut Desk) {
    // Out of whatever is open.
    desk.keys("escape escape");
    let (keys, all): (&[&str], &[u64]) = match chance.below(5) {
        0 => (&["alt-c"], &[15, 16, 22, 5, 19]),
        1 => (&["f7", "field-12", "enter"], &[24, 24, 18, 5, 14]),
        2 => (&["f7", "field-12"], &[24, 24, 18]),
        3 => (&["f7", "field-11"], &[24, 18, 17, 5]),
        _ => (&["enter"], &[5, 25, 16, 6]),
    };
    for key in keys {
        match key.strip_prefix("field-") {
            Some(id) => {
                let id = FieldId(id.parse().unwrap());
                for _ in 0..12 {
                    if desk.look(|it| it.engine().field_id()) == Some(id) {
                        break;
                    }
                    desk.keys("tab");
                }
            }
            None => _ = desk.keys(key),
        }
    }
    hear(*chance.of(all), chance, desk);
    for _ in 0..=chance.below(3) {
        if chance.below(3) == 0 && desk.bounds("button-3").is_some() {
            println!("  late press");
            desk.press_large();
        } else {
            let key = *chance.of(LATE);
            println!("  late {key}");
            desk.keys(key);
        }
        if chance.below(4) == 0 {
            desk.wait(*chance.of(&[250, 1_500]));
        }
    }
}

/// Where a round begins: the computer, and what the owner has done. A panel that has just
/// been opened is far from most of what can be asked for.
const STARTS: &[(&str, &[&str])] = &[
    ("", &[]),
    ("", &["row-5", "right"]),
    ("charge=74 plugged flow=0", &["row-6", "right"]),
    ("charge=18 reserve=4:60:off", &["f7"]),
    (
        "charge=74 flow=-9000 reserve=4:60:on limits=60-80:on",
        &["f7"],
    ),
    (
        "charge=74 plugged flow=0 two=24100/26000/19800/26000",
        &["f7"],
    ),
];

/// Something the daemon tells at random.
fn news(chance: &mut Chance, desk: &mut Desk) {
    hear(chance.below(26), chance, desk);
}

fn hear(what: u64, chance: &mut Chance, desk: &mut Desk) {
    let afternoon = Pretend::afternoon();
    println!("  news {what}");
    let number = chance.below(101) as u32;
    match what {
        0 => {
            desk.tell(News::Down);
            return;
        }
        1 => {
            desk.answer(Reply::Refused);
            return;
        }
        2 => {
            desk.answer(Reply::Unknown);
            return;
        }
        3 => {
            desk.answer(Reply::Done);
            return;
        }
        4 => {
            let mut daemon = desk.daemon.borrow_mut();
            daemon.mute = !daemon.mute;
        }
        _ => {}
    }
    desk.change(|it| match what {
        5 => {
            it.told.battery = match it.told.battery {
                Some(_) => None,
                None => afternoon.told.battery,
            };
            // Without a battery there may be no level to hibernate at either.
            if it.told.battery.is_none() && number % 2 == 0 {
                it.told.sleep.reserve = None;
            }
        }
        6 => {
            it.told.modes = match it.told.modes {
                Some(_) => None,
                None => afternoon.told.modes,
            }
        }
        7 => it.told.dozes = !it.told.dozes,
        // Other values of what is known.
        23 => {
            if let Some(idle) = &mut it.told.idle {
                idle.lid = LIDS[number as usize % LIDS.len()].0;
            }
            if let Some(reserve) = &mut it.told.sleep.reserve {
                reserve.warn = 30 + number / 10 * 10;
            }
            if let Some(battery) = &mut it.told.battery {
                let modes = [Mode::Saver, Mode::Balanced, Mode::Performance];
                battery.levels.low.does = Does::Use(modes[number as usize % 3]);
            }
        }
        // Hibernating by itself is set by somebody else.
        24 => {
            if let Some(reserve) = &mut it.told.sleep.reserve {
                match number % 3 {
                    0 => reserve.at = 1 + number / 5,
                    _ => reserve.on = !reserve.on,
                }
            }
        }
        8 => {
            it.told.idle = match it.told.idle {
                Some(_) => None,
                None => afternoon.told.idle,
            }
        }
        9 => {
            it.told.sleep.block = match it.told.sleep.block {
                Some(_) => None,
                None => Some(Block {
                    app: letters("Lantern"),
                    why: letters("Playing a film that has a very long name, and then one more"),
                }),
            }
        }
        10 => it.used = [Used::Adding, Used::Failed],
        11 => it.used = afternoon.used,
        21 => {
            for used in &mut it.used {
                if let Used::Apps { sure, .. } = used {
                    *sure = [Sure::Low, Sure::Medium, Sure::High][number as usize % 3];
                }
            }
        }
        12 => it.points.clear(),
        13 => it.points = afternoon.points,
        17 => {
            it.told.sleep.reserve = match it.told.sleep.reserve {
                Some(_) => None,
                None => afternoon.told.sleep.reserve,
            }
        }
        18 => {
            let can = [Can::Yes, Can::Asks, Can::No];
            it.told.sleep.suspend = can[number as usize % 3];
            it.told.sleep.hibernate = can[number as usize / 3 % 3];
        }
        _ => {
            if let Some(battery) = &mut it.told.battery {
                match what {
                    14 => battery.percent = number,
                    25 => {
                        let limits = battery.packs.iter_mut().filter_map(|it| it.limits.as_mut());
                        limits.for_each(|it| it.on = !it.on);
                    }
                    19 => battery.packs.clear(),
                    20 => battery.flow = Some(i64::MAX),
                    22 => {
                        if let Some(pack) = battery.packs.first_mut() {
                            pack.calibrates = match pack.calibrates {
                                Some(_) => None,
                                None => Some(Phase::Draining),
                            };
                        }
                    }
                    15 => {
                        battery.plugged = !battery.plugged;
                        battery.flow = Some(if battery.plugged { 20_000 } else { -9_000 });
                    }
                    _ if battery.packs.len() > 1 => battery.packs.truncate(1),
                    _ => {
                        let mut other = afternoon.told.battery.unwrap().packs.remove(0);
                        if !battery.packs.is_empty() {
                            (other.id, other.key) = (PackId(1), letters("BAT1"));
                        }
                        battery.packs.push(other);
                    }
                }
            }
        }
    });
}

/// A quarter of the rounds. `SHE3LIST_ROUNDS=5000,200` plays others: from which, and
/// how many in each quarter.
fn play(quarter: u64) {
    let wanted = std::env::var("SHE3LIST_ROUNDS").ok();
    let wanted = wanted.as_deref().and_then(|it| it.split_once(','));
    let (from, many) = match wanted {
        Some((from, many)) => (from.parse().unwrap(), many.parse().unwrap()),
        None => (0, 30),
    };
    let from: u64 = from + quarter * many;
    for round in from..from + many {
        let mut chance = Chance(round.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let (with, first) = *chance.of(STARTS);
        let mut desk = Desk::with(with);
        println!("round {round}: {with:?}, {first:?}");
        for step in first {
            if step.starts_with("row-") {
                desk.click(step);
            } else {
                desk.keys(step);
            }
        }
        for _ in 0..60 {
            match chance.below(23) {
                20 => choose(&mut chance, &mut desk),
                21 | 22 => aim(&mut chance, &mut desk),
                0..=10 => {
                    let key = *chance.of(KEYS);
                    println!("  {key}");
                    desk.keys(key);
                }
                11 | 12 => {
                    let by = *chance.of(&[60, 300, 700, 1300, 5000, 61_000]);
                    println!("  wait {by}");
                    desk.wait(by);
                }
                13 | 14 => news(&mut chance, &mut desk),
                15 | 16 => {
                    let part = *chance.of(PULLS);
                    if desk.bounds(part).is_none() {
                        continue;
                    }
                    let mut by = |most: u64| chance.below(2 * most) as f32 - most as f32;
                    let by = (by(330), by(300));
                    println!("  pull {part} by {by:?}");
                    desk.pull(part, by);
                }
                17 => {
                    let (wide, high) = *chance.of(&[(1040., 815.), (1040., 656.), (460., 815.)]);
                    println!("  size {wide} {high}");
                    desk.resize(wide, high);
                }
                _ => {
                    let part = *chance.of(PARTS);
                    if desk.bounds(part).is_some() {
                        println!("  {part}");
                        match part {
                            "button-3" => desk.press_large(),
                            _ => _ = desk.click(part),
                        }
                    }
                }
            }
        }
    }
}

// In four parts, so that they run beside each other. A failure prints its steps.

#[test]
fn chance_1() {
    play(0);
}

#[test]
fn chance_2() {
    play(1);
}

#[test]
fn chance_3() {
    play(2);
}

#[test]
fn chance_4() {
    play(3);
}
