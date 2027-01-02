//! The panel in a GPUI window, worked with real keys, a real pointer and GPUI's
//! clock, in front of the made-up daemon. After every step [`Desk::check`] looks
//! whether the record, the engine and the screen say the same, and [`play`] works the
//! panel at random.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use audio_core::gate::Gate;
use audio_core::hand::By;
use audio_core::level::LEAP;
use audio_core::model::{Doing, Goes, Thing};
use audio_core::seam::{Ask, Goal, Kind, News, Reply, Setting, Want};
use audio_core::show::Stage;
use audio_core::text::Text;
use frame::Looks as _;
use frame::PanelView;
use frame::looks::ListLook;
use frame::unsaid::{nothing_unsaid, watch};
use gpui::{
    AnyWindowHandle, Bounds, Entity, Keystroke, Modifiers, MouseButton, Pixels, Point,
    TestAppContext, VisualTestContext, point, px, size,
};
use kit::Sign;
use kit::fan::Waves;
use kit::flow;
use kit::row::Fact;
use kit_core::core::engine::Focus;
use kit_core::core::field::{Field, Value};
use kit_core::core::ids::{CommandId, FieldId, StateId};
use kit_core::desk::words::{letters, sentence, string};

use crate::Instead;
use crate::ids::*;
use crate::panel::{Audio, Item};
use crate::picture;
use crate::pretend::Pretend;
use crate::said::Hears;
use crate::source::Source;

#[path = "../../../kit/tests/tree/mod.rs"]
mod tree;

/// The made-up daemon, and a list of what it was asked.
struct Watched {
    daemon: Rc<RefCell<Pretend>>,
    asked: Rc<RefCell<Vec<Ask>>>,
    /// The same, for [`Desk::check`].
    levels: Rc<RefCell<Vec<Ask>>>,
}

impl Source for Watched {
    fn ask(&mut self, now: u64, ask: Ask) {
        self.asked.borrow_mut().push(ask.clone());
        self.levels.borrow_mut().push(ask.clone());
        self.daemon.borrow_mut().ask(now, ask);
    }
    fn utc(&self, now: u64) -> i64 {
        self.daemon.borrow().utc(now)
    }
    fn minute(&self, now: u64) -> u32 {
        self.daemon.borrow().minute(now)
    }
    fn open_bluetooth(&mut self, key: Text) -> bool {
        self.daemon.borrow_mut().open_bluetooth(key)
    }
    fn due(&self) -> Option<u64> {
        self.daemon.borrow().due()
    }
    fn pass(&mut self, now: u64) -> Vec<News> {
        self.daemon.borrow_mut().pass(now)
    }
}

/// What the last check has seen of the levels: `audio.level.leap` is about what was asked
/// before.
#[derive(Default)]
struct Loud {
    /// The level that was asked for last of a thing, or told.
    last: HashMap<String, u32>,
    /// What the hand held, and the level that Escape brings back.
    hand: Option<(String, u32)>,
    /// What the hand has let go. It may be asked for only later.
    meant: HashMap<String, u32>,
    /// The pointer that is down on the waves.
    grip: Option<Grip>,
}

/// What the pointer has done since it went down on the waves, as a person sees it and not as
/// the record does.
#[derive(Clone, Copy)]
struct Grip {
    /// The wave it went down on.
    down: u32,
    /// The one it is on now, if it is not away from all of them.
    at: Option<u32>,
    /// It has gone away from there. Near the border of 3% this is so already.
    pulled: bool,
    /// It went down on what an earlier click has left waiting.
    again: bool,
    /// A key was pressed since it changed the level last.
    keyed: bool,
}

impl Grip {
    /// Does letting go set what waits?
    fn sets(self) -> bool {
        (self.pulled || self.again) && !self.keyed
    }

    /// Is this the level where it lets go?
    fn is_at(self, level: u32) -> bool {
        self.at.is_none_or(|at| level.abs_diff(at) <= 4)
    }
}

struct Desk {
    app: TestAppContext,
    window: AnyWindowHandle,
    view: Entity<PanelView<Audio>>,
    daemon: Rc<RefCell<Pretend>>,
    asked: Rc<RefCell<Vec<Ask>>>,
    levels: Rc<RefCell<Vec<Ask>>>,
    loud: Loud,
}

impl Drop for Desk {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            self.app.run_until_parked();
            self.app.quit();
        }
    }
}

impl Desk {
    /// The panel with a headset, a monitor and two programs.
    fn open() -> Self {
        Self::before(Pretend::full())
    }

    /// The panel before this daemon.
    fn before(daemon: Pretend) -> Self {
        let told = daemon.told();
        let daemon = Rc::new(RefCell::new(daemon));
        let asked = Rc::<RefCell<Vec<Ask>>>::default();
        let levels = Rc::<RefCell<Vec<Ask>>>::default();
        let source = Box::new(Watched {
            daemon: daemon.clone(),
            asked: asked.clone(),
            levels: levels.clone(),
        });
        watch();
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            let mut view = crate::audio(source, Instead::new(), cx);
            crate::tell(&mut view, &told, cx);
            crate::opened(&mut view, cx);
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
            levels,
            loud: Loud::default(),
        };
        desk.wait(1);
        desk
    }

    fn cx(&mut self) -> VisualTestContext {
        VisualTestContext::from_window(self.window, &self.app)
    }

    /// Reads something of the view.
    fn look<T>(&self, look: impl FnOnce(&PanelView<Audio>) -> T) -> T {
        self.app.read(|cx| look(self.view.read(cx)))
    }

    /// Keys, with spaces between them.
    fn keys(&mut self, keys: &str) -> &mut Self {
        for key in keys.split(' ') {
            let mut stroke = Keystroke::parse(key.to_owned().leak()).unwrap();
            if stroke.modifiers == Modifiers::default() && stroke.key.len() == 1 {
                stroke.key_char = Some(stroke.key.clone());
            }
            if let Some(grip) = &mut self.loud.grip {
                grip.keyed = true;
            }
            self.cx().update(|window, cx| {
                window.dispatch_keystroke(stroke, cx);
            });
            self.app.run_until_parked();
            self.check(key);
        }
        self
    }

    /// Lets so many milliseconds pass, in steps in which a daemon would notice.
    fn wait(&mut self, by: u64) -> &mut Self {
        let mut left = by;
        while left > 0 {
            let step = left.min(250);
            self.app
                .executor()
                .advance_clock(Duration::from_millis(step));
            self.app.run_until_parked();
            left -= step;
        }
        self.check("waiting");
        self
    }

    /// The daemon says this.
    fn tell(&mut self, news: &News) -> &mut Self {
        let view = self.view.clone();
        (self.app).update(|cx| view.update(cx, |view, cx| crate::tell(view, news, cx)));
        self.app.run_until_parked();
        self.check("news");
        self
    }

    /// The daemon changes its mind and says so.
    fn change(&mut self, change: impl FnOnce(&mut Pretend)) -> &mut Self {
        change(&mut self.daemon.borrow_mut());
        let told = self.daemon.borrow().told();
        self.tell(&told)
    }

    fn bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        // There are few, and a test is short.
        let selector = Box::leak(selector.to_owned().into_boxed_str());
        self.cx().debug_bounds(selector)
    }

    fn click(&mut self, selector: &str) -> &mut Self {
        let place = self.bounds(selector);
        let place = place.unwrap_or_else(|| panic!("{selector} is not drawn"));
        let at = if selector.starts_with("row-") {
            place.origin + point(px(120.), place.size.height / 2.)
        } else {
            place.center()
        };
        self.cx().simulate_click(at, Modifiers::default());
        self.app.run_until_parked();
        self.check(selector);
        self
    }

    /// Chooses a row by the name that stands in it.
    fn choose(&mut self, name: &str) -> &mut Self {
        let id = self.id(name);
        self.click(&format!("row-{id}"))
    }

    fn id(&self, name: &str) -> u32 {
        self.look(|it| {
            let mut things = it.panel().model.things.iter();
            let found = things.find(|it| string(&it.told.name) == name);
            found.unwrap_or_else(|| panic!("no {name}")).id.0
        })
    }

    /// The pointer goes to a place of a picture, in its own pixels.
    fn point(&mut self, field: FieldId, (x, y): (f32, f32)) -> &mut Self {
        let picture = self.bounds(&format!("track-{}", field.0));
        let at = picture.expect("the picture is drawn").origin + point(px(x), px(y));
        self.cx()
            .simulate_mouse_move(at, None, Modifiers::default());
        self.app.run_until_parked();
        self.check("pointing");
        self
    }

    /// Takes a picture at one place, goes to another, and lets go if that is wanted.
    fn pull(
        &mut self,
        field: FieldId,
        from: (f32, f32),
        to: (f32, f32),
        lets_go: bool,
    ) -> &mut Self {
        let picture = self.bounds(&format!("track-{}", field.0));
        let origin = picture.expect("the picture is drawn").origin;
        let at = |(x, y): (f32, f32)| origin + point(px(x), px(y));
        let half = ((from.0 + to.0) / 2., (from.1 + to.1) / 2.);
        let (left, none) = (MouseButton::Left, Modifiers::default());
        self.cx().simulate_mouse_move(at(from), None, none);
        self.goes_down(field, at(from));
        self.cx().simulate_mouse_down(at(from), left, none);
        if from != to {
            self.goes_on(at(half));
            self.goes_on(at(to));
        }
        self.app.run_until_parked();
        self.check("pulling");
        if lets_go {
            self.lets_go(field, to);
        }
        self
    }

    /// The wave under this place, and how far it is from there.
    fn under(&mut self, at: Point<Pixels>) -> Option<(u32, f32)> {
        let track = self.bounds(&format!("track-{}", LEVEL.0))?;
        let (_, width) = self.look(|it| it.panel().about()).level();
        let whole = |it: Pixels| f32::from(it).round();
        let grip = kit::seam::Grip {
            x: whole(at.x - track.origin.x) as i32,
            width: whole(track.size.width) as u32,
            y: whole(at.y - track.origin.y) as i32,
            beyond: 0,
            picture: true,
        };
        Some(kit::fan::under(width, grip))
    }

    fn goes_down(&mut self, field: FieldId, at: Point<Pixels>) {
        // The line may say something else by now.
        let waits = self.look(|it| it.panel().model.hand.filter(|it| it.by == By::Click));
        let waits = waits.and_then(|it| it.typed);
        let under = self.under(at).filter(|_| field == LEVEL);
        self.loud.grip = under.map(|(down, _)| Grip {
            down,
            at: Some(down),
            pulled: false,
            again: waits.is_some_and(|it| it.abs_diff(down) <= 3),
            keyed: false,
        });
    }

    /// The hand that holds something goes on. What a key has made of the level is the hand's again
    /// only if the level changes with it.
    fn goes_on(&mut self, at: Point<Pixels>) {
        let level = |desk: &Self| {
            desk.look(|it| {
                let hand = it.panel().model.hand;
                hand.map(|it| (it.level, it.typed))
            })
        };
        let (under, before) = (self.under(at), level(self));
        let (left, none) = (MouseButton::Left, Modifiers::default());
        self.cx().simulate_mouse_move(at, left, none);
        self.app.run_until_parked();
        let changed = level(self) != before;
        if let (Some(grip), Some((level, off))) = (&mut self.loud.grip, under) {
            grip.at = (off <= 30.).then_some(level);
            grip.pulled |= level.abs_diff(grip.down) >= 2 || off > 26.;
            grip.keyed &= !changed;
        }
    }

    fn lets_go(&mut self, field: FieldId, (x, y): (f32, f32)) -> &mut Self {
        let picture = self.bounds(&format!("track-{}", field.0));
        let at = picture.expect("the picture is drawn").origin + point(px(x), px(y));
        self.cx()
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        self.app.run_until_parked();
        self.check("letting go");
        self
    }

    /// The hand that holds something goes on to a place of the window.
    fn drags(&mut self, (x, y): (f32, f32)) -> &mut Self {
        self.goes_on(point(px(x), px(y)));
        self.check("dragging");
        self
    }

    /// It lets go there, whatever is there by now.
    fn drops(&mut self, (x, y): (f32, f32)) -> &mut Self {
        let none = Modifiers::default();
        self.cx()
            .simulate_mouse_up(point(px(x), px(y)), MouseButton::Left, none);
        self.app.run_until_parked();
        self.check("dropping");
        self
    }

    /// A press on a picture.
    fn press(&mut self, field: FieldId, at: (f32, f32)) -> &mut Self {
        self.pull(field, at, at, true)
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

    /// The names in the rows that are shown.
    fn rows(&self) -> Vec<String> {
        self.look(|it| {
            let model = &it.panel().model;
            let shown = it.engine().view().rows.iter().filter(|row| !row.hidden);
            shown
                .map(|row| {
                    let mut things = model.things.iter();
                    let thing = things.find(|it| it.id.0 == row.id.0);
                    string(&thing.expect("every row is a thing").told.name)
                })
                .collect()
        })
    }

    /// Whose page it is.
    fn chosen(&self) -> String {
        self.look(|it| {
            let thing = it.panel().model.this();
            thing.map_or_else(String::new, |it| string(&it.told.name))
        })
    }

    /// The level that is shown of a thing.
    fn level(&self, name: &str) -> Option<u32> {
        let id = self.id(name);
        self.look(|it| {
            let model = &it.panel().model;
            let thing = model.things.iter().find(|it| it.id.0 == id);
            model.level(thing.unwrap().id)
        })
    }

    /// Something of the chosen thing.
    fn this<T>(&self, look: impl FnOnce(&Thing) -> T) -> T {
        self.look(|it| look(it.panel().model.this().expect("something is chosen")))
    }

    /// The field that is open.
    fn open_field(&self) -> Option<FieldId> {
        self.look(|it| {
            let engine = it.engine();
            let field = engine.marked().map(|field| field.id);
            field.filter(|_| engine.edit().is_some() && engine.focus() == Focus::Field)
        })
    }

    /// What was asked since the last look, and about whom.
    fn asked(&self) -> Vec<(String, Want)> {
        let asked: Vec<_> = self.asked.borrow_mut().drain(..).collect();
        let asked = asked.into_iter().map(|it| (string(&it.key), it.want));
        asked.collect()
    }

    /// The levels that were asked for since the last look.
    fn levels(&self) -> Vec<u32> {
        let level = |(_, want)| match want {
            Want::Level { to, .. } => to,
            other => panic!("not a level: {other:?}"),
        };
        self.asked().into_iter().map(level).collect()
    }

    /// A place in the middle of a wave.
    fn wave(&self, level: u32) -> (f32, f32) {
        let (_, width) = self.look(|it| it.panel().about()).level();
        let x =
            kit::fan::place(width, level as f32 / 100., 0.).expect("the wave crosses the middle");
        (x, kit::fan::MIDDLE)
    }

    /// `audio.level.leap`: nothing is asked to be more than 30% louder than it was asked
    /// to be last, or told, unless Enter, Tab, a second click or the end of a pull has set it,
    /// or it is what was there before.
    fn check_levels(&mut self, step: &str) {
        let asked: Vec<_> = self.levels.borrow_mut().drain(..).collect();
        let mut loud = std::mem::take(&mut self.loud);
        let grip = match step {
            "letting go" | "dropping" => loud.grip.take().filter(|it| it.sets()),
            _ => None,
        };
        let sets = |level: u32| match step {
            "enter" | "tab" | "shift-tab" => true,
            _ => grip.is_some_and(|it| it.is_at(level)),
        };
        let (last, hand, waits) = self.look(|it| {
            let model = &it.panel().model;
            let key = |id| model.thing(id).map(|it| string(&it.told.key));
            let last = model.things.iter().filter_map(|it| {
                let told = model.told_level(it.id);
                let last = match model.wait(it.id) {
                    Some(wait) if wait.said && wait.told => told.map(|it| it.min(wait.sent)),
                    Some(wait) => Some(wait.sent),
                    None => told,
                };
                Some((string(&it.told.key), last?))
            });
            let hand = model.hand.and_then(|it| Some((key(it.id)?, it.was)));
            let waits = model.waits.iter();
            let waits = waits.filter_map(|it| Some((key(it.id)?, it.level)));
            (
                last.collect::<HashMap<_, _>>(),
                hand,
                waits.collect::<HashMap<_, _>>(),
            )
        });
        let brings_back = loud.hand.take();
        if let Some((key, was)) = &brings_back
            && hand.as_ref().is_none_or(|it| it.0 != *key)
        {
            let before = loud.meant.remove(key);
            let least = loud.last.get(key).map(|it| it + LEAP).max(before);
            if let Some(level) = waits.get(key)
                && (sets(*level) || level <= was || Some(*level) <= least)
            {
                loud.meant.insert(key.clone(), *level);
            }
        }
        for ask in asked {
            let key = string(&ask.key);
            let last = loud.last.get(&key).copied();
            let to = match ask.want {
                Want::Level { to, .. } => to,
                Want::Step(by) => (i64::from(last.unwrap()) + by).clamp(0, 100) as u32,
                _ => continue,
            };
            let last = last.expect("only a level that was told can be changed");
            let meant = loud.meant.remove(&key).is_some_and(|it| to <= it);
            let back = brings_back
                .as_ref()
                .is_some_and(|it| it.0 == key && to <= it.1);
            assert!(
                to <= last + LEAP || meant || back,
                "after {step}: {key} goes from {last}% to {to}%"
            );
            loud.last.insert(key, to);
        }
        (loud.last, loud.hand) = (last, hand);
        self.loud = loud;
    }

    /// `audio.mic.known`: all that is seen of a microphone says what `gate` says, and what
    /// is open is not called shut.
    fn check_microphones(&self, step: &str) {
        // As they really are.
        let daemon = self.daemon.borrow();
        let things = daemon.things.iter();
        let open: Vec<_> = things
            .filter(|it| it.kind == Kind::Microphone && it.muted == Some(false))
            .map(|it| it.key.clone())
            .collect();
        self.look(|it| {
            let audio = it.panel();
            let model = &audio.model;
            if model.stage() != Stage::Things {
                return;
            }
            let mut any = false;
            for thing in &model.things {
                let id = thing.id;
                let name = string(&thing.told.name);
                if thing.told.kind == Kind::Program {
                    let hears = audio.voice().heard_by(thing);
                    let gate = model
                        .hears(thing)
                        .map(|it| (model.gate(it), model.level(it)));
                    let silent = match gate {
                        Some((gate, level)) => {
                            gate == Gate::Shut || gate == Gate::Open && level == Some(0)
                        }
                        None => thing.told.hears.is_none(),
                    };
                    assert_eq!(hears == Hears::Nothing, silent, "after {step}: {name}");
                    continue;
                }
                if thing.told.kind != Kind::Microphone {
                    continue;
                }
                let shut = model.gate(id) == Gate::Shut;
                any |= !shut;
                let turning = model.turning.filter(|it| it.open && it.id == id);
                let may = turning.is_some() || open.contains(&thing.told.key);
                assert!(!shut || !may, "after {step}: {name} may be open");
                assert!(
                    !shut || thing.told.muted == Some(true),
                    "after {step}: {name}"
                );
                let turns = model.turning.is_some_and(|it| it.id == id);
                let end = audio.row_look(thing).fact;
                let says = matches!(&end, Fact::Told(Sign::MicOff, ..));
                assert_eq!(
                    says,
                    shut && !turns && !thing.told.empty,
                    "after {step}: {end:?}"
                );
                if model.chosen != Some(id) {
                    continue;
                }
                let scene = audio.scene_of(thing).gate.expect("a microphone has a gate");
                assert_eq!(scene.open == Some(false), shut, "after {step}: {name}");
                let waves = audio.fan(thing, LEVEL).waves;
                assert_eq!(waves == Waves::Quiet, shut, "after {step}: {name}");
            }
            if any {
                assert_ne!(audio.command(GATE).on, Some(false), "after {step}");
            }
        });
    }

    /// `audio.name.own`: no two things that a screen reader is told of go by one name.
    fn check_names(&mut self, step: &str) {
        let things = tree::named(&tree::tree(&mut self.cx()));
        // The line at the bottom is a sentence. It can be one name alone.
        let things = things
            .into_iter()
            .filter(|it| tree::said(&it.1, "role") != "Status");
        let mut names: Vec<_> = things.map(|it| it.0).collect();
        names.retain(|it| !it.is_empty());
        names.sort_unstable();
        let twice = names.windows(2).find(|it| it[0] == it[1]);
        assert_eq!(twice, None, "after {step}");
    }

    /// A field is called and explained as the record is now, also the one that has the
    /// marker. Only what is in the hand keeps the name that it was taken by.
    fn check_fields(&mut self, step: &str) {
        let (view, open) = (self.view.clone(), self.open_field());
        let apart = self.app.update(|cx| {
            view.update(cx, |view, _| {
                if view.engine().state() != MAIN {
                    return Vec::new();
                }
                let now = view.panel_mut().fields();
                let words = &view.panel().words;
                let said = |it: &Field| {
                    let more = [it.help, it.why].map(|it| it.map(|it| words.text(it)));
                    (it.id, words.text(it.name), more)
                };
                let there = view.engine().view().fields.iter();
                let pairs = there.map(said).zip(now.iter().map(said));
                let apart = pairs.filter(|(is, now)| is != now && open != Some(is.0));
                apart.collect::<Vec<_>>()
            })
        });
        assert!(apart.is_empty(), "after {step}: {apart:?}");
    }

    /// The record, the engine and the screen say the same.
    fn check(&mut self, step: &str) {
        // What sleeps says why, and what is told is what is there, each by a name of its own.
        nothing_unsaid(&format!("after {step}"));
        let apart = tree::apart(&mut self.cx());
        assert!(apart.is_empty(), "after {step}: {}", apart.join("\n"));
        self.check_names(step);
        // What is due stays ahead. Otherwise the panel would wake without an end, or say
        // at once that an answer did not come.
        self.app.read(|cx| {
            let view = self.view.read(cx);
            let due = view.panel().due();
            assert!(
                due.is_none_or(|due| due > view.now(cx)),
                "{step}: still due"
            );
        });
        let wrong = self.look(|it| {
            let (engine, panel) = (it.engine(), it.panel());
            let model = &panel.model;
            let mut wrong = Vec::new();
            let state = engine.state();
            let over = [PREFS, NOTHING].contains(&state);
            if !over && state != panel.home() {
                wrong.push(format!("state {state:?} is not {:?}", panel.home()));
            }
            if state == NOTHING && panel.home() != MAIN {
                wrong.push(format!("{state:?} without any thing"));
            }
            if state == NOTHING && engine.view().rows.iter().any(|row| !row.hidden) {
                wrong.push("nothing is found, and there are rows".into());
            }
            let chosen = model.chosen.map(|it| it.0);
            if state == MAIN && engine.selected().map(|it| it.0) != chosen {
                wrong.push(format!("{:?} is chosen, not {chosen:?}", engine.selected()));
            }
            if state != NOTHING && panel.home() == MAIN {
                let known: Vec<_> = model.listed().iter().map(|it| it.0).collect();
                let mut rows: Vec<_> = engine.view().rows.iter().map(|it| it.id.0).collect();
                rows.sort_by_key(|id| known.iter().position(|it| it == id));
                if rows != known {
                    wrong.push(format!("the rows are {rows:?}, not {known:?}"));
                }
            }
            // What the hand holds is open, and what is open is held. Behind the settings it
            // waits.
            let edits = engine.edit().is_some() && engine.focus() == Focus::Field;
            let open = engine.marked().map(|it| it.id).filter(|_| edits);
            let held = [
                (LEVEL, model.hand.is_some()),
                (PLAYS, model.look.is_some()),
                (ROUTE, model.aim.is_some()),
            ];
            for (field, held) in held {
                if !over && held != (open == Some(field)) {
                    wrong.push(format!("{field:?} is open: {open:?}, held: {held}"));
                }
            }
            // What is marked can be chosen.
            let marked = [model.look.map(Item::Program), model.aim.map(Item::Goal)];
            for item in marked.into_iter().flatten() {
                if state == MAIN && !panel.items().contains(&item) {
                    wrong.push(format!("{item:?} is marked and has no seat"));
                }
            }
            if let Some(pull) = panel.pull {
                let seats = panel.items();
                if open != Some(PLAYS) || engine.gesture().is_none() {
                    wrong.push("a program is pulled by no hand".into());
                }
                if !seats.contains(&Item::Program(pull.program)) {
                    wrong.push("a program is pulled that has no seat".into());
                }
            }
            if over && held.iter().filter(|it| it.1).count() > 1 {
                wrong.push("two things in one hand".into());
            }
            // The page has the fields that the thing has, and the switch stands as told.
            if state == MAIN
                && let Some(thing) = model.this()
            {
                let fields: Vec<_> = engine.view().fields.iter().map(|it| it.id).collect();
                let kind = thing.told.kind;
                if !fields.contains(&LEVEL) {
                    wrong.push(format!("{kind:?} without a level: {fields:?}"));
                }
                if fields.contains(&HEARD) == (kind == Kind::Microphone) {
                    wrong.push(format!("the switch of {kind:?}: {fields:?}"));
                }
                let mut all = engine.view().fields.iter();
                let heard = all.find(|it| it.id == HEARD).map(|it| it.control.value());
                // A change that is under way shows what it leads to.
                let muted = match model.errand.as_ref().map(|it| it.doing) {
                    Some(Doing::Muting(id, muted)) if id == thing.id => Some(muted),
                    _ => thing.told.muted,
                };
                let told = muted.map(|it| Value::Switch(!it));
                if let (Some(heard), Some(told)) = (heard, told)
                    && heard != told
                {
                    wrong.push(format!("the switch is {heard:?}, not {told:?}"));
                }
            }
            wrong
        });
        assert!(wrong.is_empty(), "after {step}: {}", wrong.join("; "));
        self.check_fields(step);
        self.check_levels(step);
        self.check_microphones(step);
        let says = self.says();
        let shown = self.look(|it| {
            let rows = it.engine().view().rows.iter();
            let rows = rows.map(|row| (row.id.0, !row.hidden));
            rows.collect::<Vec<_>>()
        });
        // A long list draws only what is in sight.
        let all = shown.iter().filter(|it| it.1).count() <= 7;
        for (id, shown) in shown {
            let drawn = self.bounds(&format!("row-{id}")).is_some();
            assert!(drawn == shown || shown && !all, "after {step}: row {id}");
        }
        let drawn = self.bounds(&format!("says-{says}")).is_some();
        assert!(drawn, "after {step}: \"{says}\" is not what is drawn");
    }
}

/// The middle of a seat, on its own field.
fn seat(count: usize, at: usize) -> (f32, f32) {
    (90., flow::seat(count, at, picture::MIDDLE - picture::TOP))
}

/// Everybody plays, so that there are more than fit.
fn crowd() -> Pretend {
    let mut all = Pretend::full();
    for key in ["lantern", "skiff", "cards", "halyard", "reader", "notices"] {
        all.plays(key);
    }
    all
}

const SPEAKER: &str = "Laptop speaker";
const MIC: &str = "Laptop microphone";
const BUDS: &str = "Plover buds";
const MONITOR: &str = "Desk monitor";

// ---- The list ----

#[test]
fn it_opens_as_a_list_with_the_output_in_use() {
    let desk = Desk::open();
    let names = [
        SPEAKER,
        BUDS,
        MONITOR,
        MIC,
        "Plover buds microphone",
        "Burrow",
        "Tidewater",
    ];
    assert_eq!(desk.rows(), names);
    assert!(desk.is_folded());
    assert_eq!(
        (desk.focus(), desk.chosen().as_str()),
        (Focus::List, SPEAKER)
    );
    assert_eq!(desk.says(), "Burrow and Tidewater play here");
    assert_eq!(desk.asked(), [], "opening asks for nothing");
}

#[test]
fn in_the_list_a_letter_first_shows_and_then_does() {
    for (key, level) in [("alt-q", 80), ("alt-l", 90)] {
        let mut desk = Desk::open();
        desk.keys(key);
        assert!(!desk.is_folded(), "{key} opens the page");
        assert_eq!(desk.asked(), [], "{key} changes nothing yet");
        desk.keys(key);
        assert_eq!(desk.levels(), [level], "{key}");
    }
    let mut desk = Desk::open();
    desk.keys("alt-u");
    assert_eq!((desk.is_folded(), desk.asked()), (false, Vec::new()));
    desk.keys("alt-u");
    assert_eq!(desk.asked(), [("speaker".into(), Want::Mute(true))]);
}

#[test]
fn the_switch_over_the_list_acts_at_once() {
    let mut desk = Desk::open();
    desk.keys("alt-w");
    assert_eq!(desk.asked(), [("mic".into(), Want::Open)]);
    assert!(desk.is_folded());
    assert_eq!(desk.says(), "Opening Laptop microphone");
    desk.wait(600);
    assert_eq!(desk.says(), "Laptop microphone open · Burrow hears you");
    desk.keys("alt-w");
    assert_eq!(desk.asked(), [(String::new(), Want::Shut)]);
    desk.wait(600);
    assert_eq!(desk.says(), "Laptop microphone shut");
}

/// What there is too much of is counted, and does not make the panel slow.
#[test]
fn ten_thousand_programs_are_counted_and_not_drawn() {
    let mut desk = Desk::open();
    let start = std::time::Instant::now();
    desk.change(|it| {
        let mut one = it.of("burrow").clone();
        for n in 0..10_000 {
            one.key = letters(&format!("boat {n}"));
            one.name = letters(&"Paper Boat ".repeat(400));
            it.things.push(one.clone());
        }
    });
    desk.keys("right escape");
    let took = start.elapsed();
    assert!(
        took.as_millis() < 5000,
        "{took:?} for one message and two keys"
    );
    assert_eq!(desk.rows().len(), 125);
    let ListLook::Rows(headings) = desk.look(|view| view.panel().list(view.engine())) else {
        panic!("no rows")
    };
    let counts: Vec<_> = headings
        .iter()
        .map(|it| it.count.clone().unwrap())
        .collect();
    assert_eq!(counts, ["3", "2", "120 of 10002"]);
}

/// The switch, the row, the picture and the search all say the same: nobody knows yet.
#[test]
fn nothing_shows_a_microphone_as_shut_while_it_opens() {
    let mut desk = Desk::open();
    desk.choose("Laptop microphone").keys("enter alt-w");
    desk.look(|view| {
        let audio = view.panel();
        assert_eq!(audio.command(GATE).on, None);
        let gate = audio.scene_of(audio.model.this().unwrap()).gate.unwrap();
        assert_eq!((gate.open, &gate.word[..]), (None, "Opening"));
        assert_eq!(picture::through(&gate), flow::Flow::Unsure);
        let waves = audio.fan(audio.model.this().unwrap(), LEVEL).waves;
        assert_ne!(waves, Waves::Quiet, "grey is what is shut");
    });
    desk.wait(600);
    assert_eq!(desk.look(|view| view.panel().model.is_open()), Some(true));
    // Nor after nobody has answered.
    let mut desk = Desk::open();
    desk.daemon.borrow_mut().reply = None;
    desk.choose("Laptop microphone")
        .keys("enter alt-w")
        .wait(6000);
    desk.look(|view| {
        let audio = view.panel();
        let mic = audio.model.this().unwrap();
        assert_eq!(audio.model.gate(mic.id), Gate::Unsure);
        assert_ne!(audio.fan(mic, LEVEL).waves, Waves::Quiet);
    });
}

/// A program that listens to a microphone without a row is not said to hear nothing.
#[test]
fn a_listener_may_be_heard_by_a_microphone_that_is_not_listed() {
    for key in ["k".repeat(1001), "gone".into()] {
        let mut desk = Desk::open();
        desk.change(|it| {
            let mut mic = it.of("mic").clone();
            (mic.key, mic.muted) = (letters(&key), Some(false));
            if key.len() > 1000 {
                it.things.push(mic);
            }
            let burrow = it.of("burrow");
            (burrow.listens, burrow.plays) = (true, false);
            burrow.hears = Some(letters(&key));
        });
        desk.choose("Burrow");
        assert_eq!(desk.says(), "May hear you");
        desk.look(|view| {
            let audio = view.panel();
            let caption = audio.scene_of(audio.model.this().unwrap()).caption;
            assert_eq!(caption[0].1, "May hear you");
        });
        desk.choose(MIC)
            .keys("right")
            .pull(PLAYS, seat(1, 0), seat(1, 0), false);
        let burrow = desk.look(|it| {
            let id = it.panel().model.look.unwrap();
            it.panel().voice().beside(id)
        });
        assert_eq!(burrow, "Burrow may hear you");
        let note = desk.look(|view| {
            let audio = view.panel();
            let places = audio.scene_of(audio.model.this().unwrap()).column;
            places[0].seat.value.clone()
        });
        assert_eq!(&note[..], "May hear you");
    }
}

/// `audio.list.empty`: an open microphone is never without a row, whatever its socket says.
#[test]
fn an_open_microphone_in_an_empty_socket_is_in_the_list() {
    let line = "Microphone socket";
    let mut desk = Desk::open();
    assert!(!desk.rows().contains(&line.into()));
    for (muted, end) in [(Some(false), "Open"), (None, "Open?")] {
        desk.change(|it| it.of("line").muted = muted);
        assert!(desk.rows().contains(&line.into()), "{end}");
        assert_eq!(described(&mut desk, line), end);
        let id = desk.id(line);
        let away = desk.look(|it| {
            let audio = it.panel();
            let mut things = audio.model.things.iter();
            audio
                .row_look(things.find(|it| it.id.0 == id).unwrap())
                .away
        });
        assert!(!away, "it is not pale");
    }
    desk.change(|it| it.of("line").muted = Some(false));
    desk.keys("m i c r o p h o n e space s o c k");
    assert_eq!(desk.rows(), [line], "the search finds it");
    desk.keys("escape").choose(line).keys("alt-w").wait(800);
    assert!(!desk.rows().contains(&line.into()));
    assert_eq!(desk.chosen(), SPEAKER);
}

/// The setting is one of the panel. The daemon hears nothing of it.
#[test]
fn empty_sockets_are_listed_if_the_owner_wants_them() {
    let (plug, line) = ("Headphone socket", "Microphone socket");
    let mut desk = Desk::open();
    let before = desk.rows();
    assert!(!before.contains(&plug.into()));
    desk.keys("alt-enter");
    desk.look(|it| assert_eq!(it.engine().view().fields.len(), 5));
    desk.click("switch-Field(8, Whole)");
    assert_eq!(desk.asked(), []);
    assert_eq!(desk.says(), "Empty sockets are listed");
    desk.keys("escape");
    let rows = desk.rows();
    assert_eq!(
        (rows.len(), &rows[3], &rows[6]),
        (9, &plug.into(), &line.into())
    );
    // It can be looked at, and used: it may not know what is in it.
    desk.choose(plug);
    assert_eq!(desk.says(), "The socket says that it is empty");
    desk.keys("right alt-o").wait(1000);
    assert_eq!(desk.asked(), [("wired".into(), Want::Use)]);
    desk.look(|it| assert!(it.panel().model.is_used(it.panel().model.chosen.unwrap())));
    // Something is plugged in, and out again.
    desk.change(|it| it.comes("wired"));
    assert!(desk.rows().contains(&"Wired headphones".into()));
    desk.change(|it| it.goes("wired"));
    assert!(
        desk.says().starts_with("Wired headphones went"),
        "{}",
        desk.says()
    );
}

#[test]
fn only_what_is_connected_has_a_row() {
    let mut desk = Desk::open();
    desk.change(|it| it.goes("monitor"));
    assert!(!desk.rows().contains(&MONITOR.into()));
    desk.change(|it| it.goes("buds"));
    assert_eq!(desk.rows(), [SPEAKER, MIC, "Burrow", "Tidewater"]);
    desk.change(|it| it.comes("wired"));
    assert_eq!(desk.rows()[..2], [SPEAKER, "Wired headphones"]);
}

#[test]
fn a_search_finds_by_what_a_thing_is_and_nothing_says_so() {
    let mut desk = Desk::open();
    desk.keys("p l o v");
    assert_eq!(desk.rows(), [BUDS, "Plover buds microphone"]);
    desk.keys("escape x q z");
    assert_eq!(desk.state(), NOTHING);
    assert_eq!(desk.says(), "Nothing found for xqz");
    desk.keys("enter");
    assert_eq!((desk.state(), desk.rows().len()), (MAIN, 7));
    assert_eq!(desk.asked(), []);
}

// ---- The level ----

#[test]
fn enter_opens_the_page_then_takes_the_level_and_then_keeps_it() {
    let mut desk = Desk::open();
    desk.keys("enter");
    assert_eq!((desk.is_folded(), desk.open_field()), (false, None));
    desk.keys("enter");
    assert_eq!(desk.open_field(), Some(LEVEL));
    assert_eq!(desk.asked(), [], "it is only taken");
    desk.keys("down");
    assert_eq!(desk.levels(), [80]);
    assert_eq!(desk.says(), "Heard at once · was 85%");
    desk.wait(200).keys("enter");
    assert_eq!((desk.open_field(), desk.asked()), (None, Vec::new()));
    assert_eq!(desk.level(SPEAKER), Some(80));
}

#[test]
fn escape_gives_the_level_back() {
    let mut desk = Desk::open();
    desk.keys("alt-t down").wait(200).keys("shift-up").wait(200);
    assert_eq!(desk.levels(), [80, 81]);
    desk.keys("escape").wait(200);
    assert_eq!((desk.open_field(), desk.levels()), (None, vec![85]));
    assert_eq!(desk.level(SPEAKER), Some(85));
}

/// Tab and Shift Tab keep the level, as Enter does, and go on to another field. Only Escape
/// gives the old one back.
#[test]
fn tab_keeps_the_level_and_goes_on() {
    for key in ["tab", "shift-tab"] {
        let mut desk = Desk::open();
        desk.keys("alt-t down").wait(200).keys(key).wait(200);
        assert_eq!(desk.levels(), [80], "{key}");
        assert_eq!(desk.level(SPEAKER), Some(80));
        assert_ne!(desk.look(|it| it.engine().field_id()), Some(LEVEL), "{key}");
        // What is much louder is asked for, and so is a level that was typed.
        for (keys, level) in [("home", 0), ("end", 100), ("4 2", 42)] {
            let mut desk = Desk::open();
            desk.keys("alt-t").keys(keys).wait(200);
            desk.levels();
            desk.keys(key).wait(200);
            assert_eq!(desk.level(SPEAKER), Some(level), "{keys}, {key}");
        }
    }
    // Nobody has moved it: nothing is asked for.
    let mut desk = Desk::open();
    desk.keys("alt-t tab").wait(200);
    assert_eq!(desk.asked(), []);
}

/// Tab past a goal or past the programs still does nothing: that would send a program
/// somewhere, or open the page of one.
#[test]
fn tab_past_a_goal_sends_nothing() {
    let mut desk = Desk::open();
    desk.choose("Burrow").keys("alt-e down");
    assert_eq!(desk.open_field(), Some(ROUTE));
    desk.keys("tab").wait(200);
    assert_eq!(desk.asked(), []);
    // A program that the marker is on: Enter would open its page.
    for key in ["tab", "shift-tab"] {
        let mut desk = Desk::open();
        desk.keys("right tab tab enter down down");
        assert_eq!(desk.open_field(), Some(PLAYS));
        let (chosen, look) = desk.look(|it| (it.panel().model.chosen, it.panel().model.look));
        assert!(look.is_some(), "a program is marked");
        desk.keys(key).wait(200);
        let now = desk.look(|it| (it.panel().model.chosen, it.panel().model.look));
        assert_eq!((now, desk.asked()), ((chosen, None), vec![]), "{key}");
        assert_ne!(desk.open_field(), Some(PLAYS), "{key}");
    }
}

/// The pointer still holds a goal, a program or the waves when a key saves what is in the
/// hand, gives it up, or goes on. What the pointer does then is not for them any more.
#[test]
fn a_hand_that_goes_on_after_enter_moves_nothing() {
    let at = |desk: &mut Desk, field: FieldId, (x, y): (f32, f32)| {
        let picture = desk.bounds(&format!("track-{}", field.0)).unwrap().origin;
        (f32::from(picture.x) + x, f32::from(picture.y) + y)
    };
    for key in ["enter", "tab", "shift-tab", "escape"] {
        let mut desk = Desk::open();
        desk.choose("Tidewater").keys("right");
        desk.pull(ROUTE, seat(4, 2), seat(4, 2), false);
        assert!(desk.look(|it| it.panel().model.aim.is_some()));
        desk.keys(key).wait(1000);
        let asked = desk.asked();
        assert_eq!(asked.len(), usize::from(key == "enter"), "{key}");
        let to = at(&mut desk, ROUTE, seat(4, 1));
        desk.drags(to);
        assert!(desk.look(|it| it.panel().model.aim.is_none()), "{key}");
        desk.drops(to).wait(1000);
        assert_eq!(desk.asked(), [], "{key}");

        let mut desk = Desk::open();
        desk.keys("right");
        let (from, to, more) = (desk.wave(85), desk.wave(60), desk.wave(30));
        desk.pull(LEVEL, from, to, false)
            .wait(300)
            .keys(key)
            .wait(300);
        desk.asked();
        let level = desk.level(SPEAKER);
        let more = at(&mut desk, LEVEL, more);
        desk.drags(more).wait(300).drops(more).wait(300);
        assert_eq!(
            (desk.asked(), desk.level(SPEAKER)),
            (vec![], level),
            "{key}"
        );
    }
}

/// `audio.level.click`, while the button is still down: the line says that Enter sets it, so
/// the key does. What the pointer does then is not for the level any more.
#[test]
fn a_key_sets_a_click_that_is_still_held() {
    for key in ["enter", "tab", "shift-tab", "escape"] {
        let mut desk = Desk::open();
        desk.change(|it| it.of("speaker").level = Some(20));
        let far = desk.keys("right").wave(90);
        desk.pull(LEVEL, far, far, false).wait(300);
        let waits = "Much louder · Enter or click again sets 90%";
        assert_eq!((desk.asked(), desk.says()), (vec![], waits.into()));
        desk.keys(key).wait(300);
        let (asked, level) = match key {
            "escape" => (vec![], 20),
            _ => (vec![90], 90),
        };
        assert_eq!(desk.levels(), asked, "{key}");
        assert_ne!(desk.open_field(), Some(LEVEL), "{key}");
        desk.lets_go(LEVEL, far).wait(300);
        assert_eq!(
            (desk.asked(), desk.level(SPEAKER)),
            (vec![], Some(level)),
            "{key}"
        );
    }
}

/// A speaker, a microphone or a program at 20%, with the marker on its level.
fn quiet(name: &str) -> Desk {
    let mut desk = Desk::open();
    let key = match name {
        SPEAKER => "speaker",
        MIC => "mic",
        _ => "tidewater",
    };
    desk.change(|it| it.of(key).level = Some(20));
    if name != SPEAKER {
        desk.choose(name);
    }
    desk.keys("right").wait(600);
    desk.asked();
    desk
}

/// Where this wave is in the window.
fn at(desk: &mut Desk, level: u32) -> (f32, f32) {
    let picture = desk.bounds(&format!("track-{}", LEVEL.0)).unwrap().origin;
    let (x, y) = desk.wave(level);
    (f32::from(picture.x) + x, f32::from(picture.y) + y)
}

/// `audio.level.click`: a key that changes the level while the button is down makes no pull
/// of the click. What the key has made waits for Enter when the button goes up, as it does
/// if the button went up first.
#[test]
fn a_key_makes_no_pull_of_a_held_click() {
    let cases: [(u32, &[u32], &str, u32); 8] = [
        (90, &[], "right", 95),
        (90, &[], "shift-right", 91),
        (90, &[], "left", 85),
        (90, &[], "end", 100),
        (25, &[25], "9 9", 99),
        (25, &[25], "end", 100),
        // It took hold of the bright wave, and is no click at all.
        (20, &[], "end", 100),
        (20, &[], "9 0", 90),
    ];
    for name in [SPEAKER, MIC, "Tidewater"] {
        for (at, first, keys, level) in cases {
            let case = format!("{name}: {at}% and {keys}");
            let mut desk = quiet(name);
            let place = desk.wave(at);
            desk.pull(LEVEL, place, place, false).wait(300);
            assert_eq!(desk.levels(), first, "{case}");
            let waits = format!("Much louder · Enter sets {level}%");
            desk.keys(keys).wait(300);
            assert_eq!(
                (desk.asked(), desk.says()),
                (vec![], waits.clone()),
                "{case}"
            );
            desk.lets_go(LEVEL, place).wait(5000);
            assert_eq!((desk.asked(), desk.says()), (vec![], waits), "{case}");
            assert_eq!(desk.open_field(), Some(LEVEL), "{case}");
            desk.keys("enter").wait(300);
            assert_eq!(desk.levels(), [level], "{case}");
        }
    }
}

/// `audio.level.typed`, `audio.level.click`: the same after a pull, after a second click, and
/// for a typed level that is no jump. The pointer that moves on has the level again.
#[test]
fn letting_go_sets_only_what_the_pointer_has_pulled() {
    let waits = |desk: &mut Desk, says: &str| {
        desk.wait(300);
        assert_eq!((desk.asked(), desk.says()), (vec![], says.into()));
    };
    for (keys, level) in [("right", 75), ("end", 100), ("3", 3), ("9 9", 99)] {
        let mut desk = quiet(SPEAKER);
        let (from, to) = (desk.wave(90), desk.wave(70));
        desk.pull(LEVEL, from, to, false);
        waits(&mut desk, "Much louder · let go to set 70%");
        desk.keys(keys);
        let says = match level {
            // No jump.
            3 => "Enter sets 3%".into(),
            _ => format!("Much louder · Enter sets {level}%"),
        };
        waits(&mut desk, &says);
        desk.lets_go(LEVEL, to);
        waits(&mut desk, &says);
        desk.keys("enter").wait(300);
        assert_eq!(desk.levels(), [level], "{keys}");

        let mut desk = quiet(SPEAKER);
        desk.pull(LEVEL, from, to, false).keys(keys);
        let on = at(&mut desk, 80);
        desk.drags(on);
        waits(&mut desk, "Much louder · let go to set 80%");
        desk.drops(on).wait(300);
        assert_eq!(desk.levels(), [80], "{keys}");
    }
    // A second click sets what the first one was on, and not what a key has made of it.
    let mut desk = quiet(SPEAKER);
    let far = desk.wave(90);
    desk.press(LEVEL, far).pull(LEVEL, far, far, false);
    waits(&mut desk, "Much louder · let go to set 90%");
    desk.keys("right");
    waits(&mut desk, "Much louder · Enter sets 95%");
    desk.lets_go(LEVEL, far);
    waits(&mut desk, "Much louder · Enter sets 95%");
    // A hand that trembles after the key is still no pull.
    for first in [90, 20] {
        let mut desk = quiet(SPEAKER);
        let far = desk.wave(first);
        desk.pull(LEVEL, far, far, false).keys("end");
        let near = at(&mut desk, first + 1);
        desk.drags(near).wait(300);
        desk.drops(near).wait(300);
        let asked = desk.levels();
        assert!(asked.iter().all(|it| *it <= 50), "{first}: {asked:?}");
    }
}

/// `audio.level.click`: the keyboard repeats a key that is held, and asks once.
#[test]
fn a_key_that_is_held_sets_a_held_click_once() {
    for name in [SPEAKER, MIC, "Tidewater"] {
        for key in ["enter", "tab", "shift-tab", "escape"] {
            let mut desk = quiet(name);
            let far = desk.wave(90);
            let up = at(&mut desk, 90);
            desk.pull(LEVEL, far, far, false).wait(300).keys(key);
            let asked = desk.levels();
            assert_eq!(asked, if key == "escape" { vec![] } else { vec![90] });
            desk.keys(&[key; 3].join(" ")).wait(300);
            desk.drops(up).wait(300);
            assert_eq!(desk.asked(), [], "{name}: {key}");
        }
    }
}

/// `audio.level.click`: the settings or the log while the button is down. The hold is over, and
/// what waits is as if the button had gone up before.
#[test]
fn a_held_click_waits_behind_another_page() {
    for (there, back) in [("alt-enter", "escape"), ("f1", "f1")] {
        for then in ["enter", "tab", "escape", "click"] {
            for lets_go_there in [true, false] {
                let case = format!("{there} and {then}, {lets_go_there}");
                let mut desk = quiet(SPEAKER);
                let far = desk.wave(90);
                let up = at(&mut desk, 90);
                desk.pull(LEVEL, far, far, false).wait(300);
                desk.keys(there).wait(300);
                if lets_go_there {
                    desk.drags((620., 300.)).drops((600., 300.)).wait(300);
                }
                desk.keys(back).wait(300);
                if !lets_go_there {
                    desk.drops(up).wait(300);
                }
                assert_eq!(
                    (desk.asked(), desk.open_field()),
                    (vec![], Some(LEVEL)),
                    "{case}"
                );
                match then {
                    "click" => desk.press(LEVEL, far),
                    key => desk.keys(key),
                };
                desk.wait(300);
                let asked = if then == "escape" { vec![] } else { vec![90] };
                assert_eq!(desk.levels(), asked, "{case}");
            }
        }
    }
}

/// `audio.level.click`: another tab while the button is down. That leaves the level unchanged,
/// and nothing waits when its page comes back, whether the button has gone up by then or not.
#[test]
fn another_tab_gives_a_held_click_up() {
    for lets_go_there in [true, false] {
        for then in ["enter", "tab", "escape", "click"] {
            let case = format!("{then}, {lets_go_there}");
            let mut desk = quiet(SPEAKER);
            let far = desk.wave(90);
            let up = at(&mut desk, 90);
            desk.pull(LEVEL, far, far, false).wait(300);
            desk.keys("ctrl-tab").wait(300);
            assert_eq!(desk.open_field(), None, "{case}");
            if lets_go_there {
                desk.drags((620., 300.)).drops((600., 300.)).wait(300);
            }
            desk.keys("ctrl-tab ctrl-tab").wait(300);
            if !lets_go_there {
                desk.drops(up).wait(300);
            }
            assert_eq!((desk.asked(), desk.open_field()), (vec![], None), "{case}");
            // A click is a first one again.
            match then {
                "click" => desk.press(LEVEL, far),
                key => desk.keys(key),
            };
            desk.wait(300);
            assert_eq!(desk.asked(), [], "{case}");
        }
    }
}

/// `audio.level.click`, `audio.level.leap`: another page while the button is down, and back
/// before it goes up. The hold is over. Letting go sets nothing, neither the click nor what a
/// key has made, and both go on waiting.
#[test]
fn letting_go_after_another_page_sets_nothing() {
    let pages = [
        ("alt-enter", "escape"),
        ("alt-enter", "alt-enter"),
        ("f1", "f1"),
        ("f1", "escape"),
    ];
    for name in [SPEAKER, MIC, "Tidewater"] {
        for (there, back) in pages {
            for (down, key, level) in [(90, None, 90), (20, Some("end"), 100)] {
                let case = format!("{name}: {down}%, {key:?}, {there}, {back}");
                let mut desk = quiet(name);
                let place = desk.wave(down);
                let up = at(&mut desk, down);
                desk.pull(LEVEL, place, place, false).wait(300);
                if let Some(key) = key {
                    desk.keys(key).wait(300);
                }
                desk.keys(there).wait(300).keys(back).wait(300);
                assert_eq!(desk.open_field(), Some(LEVEL), "{case}");
                desk.drops(up).wait(300);
                assert_eq!(desk.asked(), [], "{case}");
                assert_eq!(desk.open_field(), Some(LEVEL), "{case}");
                // The pointer holds nothing any more, and Enter sets what waits.
                let near = at(&mut desk, 60);
                desk.drags(near).drops(near).wait(300);
                assert_eq!(desk.asked(), [], "{case}");
                desk.keys("enter").wait(300);
                assert_eq!(desk.levels(), [level], "{case}");
            }
        }
    }
}

/// The same after a pull. What the pointer had pulled waits for Enter.
#[test]
fn a_pull_ends_with_its_page() {
    let mut desk = quiet(SPEAKER);
    let (from, to) = (desk.wave(90), desk.wave(70));
    let up = at(&mut desk, 70);
    desk.pull(LEVEL, from, to, false);
    assert_eq!(desk.says(), "Much louder · let go to set 70%");
    desk.keys("alt-enter escape").wait(300);
    assert_eq!(desk.says(), "Much louder · Enter sets 70%");
    desk.drops(up).wait(300);
    assert_eq!((desk.asked(), desk.open_field()), (vec![], Some(LEVEL)));
    desk.keys("enter").wait(300);
    assert_eq!(desk.levels(), [70]);
}

/// `audio.level.leap`: the hold is over while the button is still down, for whatever reason. The
/// level that is taken into the hand after that is not the pointer's, and letting go does not
/// set it.
#[test]
fn letting_go_sets_nothing_of_a_level_that_was_taken_since() {
    for name in [SPEAKER, MIC, "Tidewater"] {
        for over in [
            "enter",
            "tab",
            "shift-tab",
            "escape",
            "ctrl-tab",
            "elsewhere",
        ] {
            for down in [20, 60] {
                let case = format!("{name}: {down}%, {over}");
                let mut desk = quiet(name);
                let place = desk.wave(down);
                let up = at(&mut desk, down);
                desk.pull(LEVEL, place, place, false).wait(300);
                let key = match name {
                    SPEAKER => "speaker",
                    MIC => "mic",
                    _ => "tidewater",
                };
                match over {
                    "elsewhere" => desk.change(|it| it.of(key).level = Some(10)),
                    keys => desk.keys(keys),
                };
                desk.wait(300);
                desk.change(|it| it.of(key).level = Some(10)).wait(300);
                desk.asked();
                desk.keys("alt-t end").wait(300);
                // Tab has left another field unchanged, and that is still said.
                if !matches!(over, "tab" | "shift-tab") {
                    assert_eq!(desk.says(), "Much louder · Enter sets 100%", "{case}");
                }
                desk.drops(up).wait(300);
                assert_eq!(desk.asked(), [], "{case}");
                assert_eq!(desk.open_field(), Some(LEVEL), "{case}");
                desk.keys("enter").wait(300);
                assert_eq!(desk.levels(), [100], "{case}");
            }
        }
    }
}

/// `audio.level.leap`: the buttons for a step, by their keys and by a press, while a jump waits.
/// They change what waits by 5%, and a second click does not set that.
#[test]
fn the_buttons_for_a_step_change_a_jump_and_set_none() {
    for (press, level) in [
        ("alt-l", 95),
        ("alt-q", 85),
        ("louder", 95),
        ("quieter", 85),
    ] {
        for held in [true, false] {
            let case = format!("{press}, held: {held}");
            if held && !press.starts_with("alt") {
                continue;
            }
            let mut desk = quiet(SPEAKER);
            let far = desk.wave(90);
            desk.pull(LEVEL, far, far, !held).wait(300);
            match press {
                "louder" => desk.click(&format!("button-{}", LOUDER.0)),
                "quieter" => desk.click(&format!("button-{}", QUIETER.0)),
                keys => desk.keys(keys),
            };
            desk.wait(300);
            let says = format!("Much louder · Enter sets {level}%");
            assert_eq!(
                (desk.asked(), desk.says()),
                (vec![], says.clone()),
                "{case}"
            );
            if held {
                desk.lets_go(LEVEL, far).wait(300);
                assert_eq!((desk.asked(), desk.says()), (vec![], says), "{case}");
            }
            let there = desk.wave(level);
            desk.press(LEVEL, there).wait(300);
            assert_eq!(desk.asked(), [], "{case}");
            desk.keys("enter").wait(300);
            assert_eq!(desk.levels(), [level], "{case}");
        }
    }
}

/// The engine hears of a moved level before the panel draws over what is open. Else it would
/// take the panel's own drawing for news, and what the hand has done for what was there.
#[test]
fn a_moved_level_is_a_change_to_the_engine() {
    let changed = |desk: &Desk| desk.look(|it| it.engine().is_changed());
    for keys in ["down", "4", "end"] {
        let mut desk = Desk::open();
        desk.keys("right alt-t");
        assert!(!changed(&desk));
        desk.keys(keys);
        assert!(changed(&desk), "after {keys}");
        desk.wait(300);
        assert!(changed(&desk), "after {keys} and its answer");
    }
    // By the pointer, which holds it.
    let mut desk = Desk::open();
    desk.keys("right");
    let (from, to) = (desk.wave(85), desk.wave(50));
    desk.pull(LEVEL, from, to, false).wait(300);
    assert!(changed(&desk));
    // The marker on a program, and on a place to send it to.
    let mut desk = Desk::open();
    desk.choose("Burrow").keys("alt-e down");
    assert_eq!(desk.open_field(), Some(ROUTE));
    assert!(changed(&desk));
}

/// What Escape gives: the level from before, or the one that somebody else has set since. The
/// engine's field and the panel say the same of it, before and after.
#[test]
fn escape_gives_what_the_engine_gives() {
    let held = |desk: &Desk| {
        desk.look(|it| {
            let before = it.engine().edit().expect("open").before.clone();
            let Value::Own(text) = before else {
                panic!("{before:?}")
            };
            string(&text)
        })
    };
    let shows = |desk: &Desk| {
        desk.look(|it| {
            let mut all = it.engine().view().fields.iter();
            let level = all.find(|it| it.id == LEVEL).unwrap().control.value();
            let Value::Own(text) = level else {
                panic!("{level:?}")
            };
            string(&text)
        })
    };
    for (keys, moved) in [("down", "80%"), ("4", "4%"), ("end", "100%")] {
        let mut desk = Desk::open();
        desk.keys("right alt-t").keys(keys).wait(300);
        assert_eq!((held(&desk), shows(&desk)), ("85%".into(), moved.into()));
        // Somebody else sets it: what the hand has done stays, and Escape gives the news.
        desk.change(|it| it.of("speaker").level = Some(70));
        assert_eq!((held(&desk), shows(&desk)), ("70%".into(), moved.into()));
        desk.keys("escape").wait(300);
        assert_eq!(
            (desk.level(SPEAKER), shows(&desk)),
            (Some(70), "70%".into())
        );
    }
    // One that was only taken follows, and is no change.
    let mut desk = Desk::open();
    desk.keys("right alt-t");
    desk.change(|it| it.of("speaker").level = Some(70));
    assert_eq!((held(&desk), shows(&desk)), ("70%".into(), "70%".into()));
    assert!(!desk.look(|it| it.engine().is_changed()));
    // It waits behind the settings, and comes back as it is then.
    desk.keys("alt-enter");
    assert_eq!(desk.look(|it| it.engine().state()), PREFS);
    desk.change(|it| it.of("speaker").level = Some(60));
    desk.keys("escape");
    assert_eq!((held(&desk), shows(&desk)), ("60%".into(), "60%".into()));
    assert_eq!(desk.asked(), []);
}

#[test]
fn a_leap_upwards_waits_for_enter_or_for_the_hand_to_let_go() {
    let quiet = || {
        let mut desk = Desk::open();
        desk.change(|it| it.of("speaker").level = Some(20));
        desk.keys("right");
        desk
    };
    let mut desk = quiet();
    desk.keys("alt-t end");
    assert_eq!(desk.asked(), []);
    assert_eq!(desk.says(), "Much louder · Enter sets 100%");
    desk.keys("escape").wait(200);
    assert_eq!((desk.asked(), desk.level(SPEAKER)), (vec![], Some(20)));
    desk.keys("alt-t end enter").wait(200);
    assert_eq!((desk.levels(), desk.level(SPEAKER)), (vec![100], Some(100)));
    // A press far away on the waves.
    let mut desk = quiet();
    let (from, to) = (desk.wave(20), desk.wave(90));
    let less = desk.wave(80);
    let again = "Much louder · Enter or click again sets 90%";
    desk.pull(LEVEL, to, to, false);
    assert_eq!((desk.asked(), desk.says()), (vec![], again.into()));
    let at = desk.bounds(&format!("track-{}", LEVEL.0)).unwrap().origin;
    let at = |(x, y): (f32, f32)| (f32::from(at.x) + x, f32::from(at.y) + y);
    desk.drags(at(from)).drops(at(from)).wait(200);
    assert_eq!((desk.asked(), desk.level(SPEAKER)), (vec![], Some(20)));
    // A pull sets it when it lets go.
    desk.pull(LEVEL, to, less, false);
    assert_eq!(desk.says(), "Much louder · let go to set 80%");
    desk.lets_go(LEVEL, less).wait(200);
    assert_eq!((desk.levels(), desk.level(SPEAKER)), (vec![80], Some(80)));
}

/// `audio.level.muted`: the pointer and the keys, when something else mutes the speaker.
#[test]
fn a_mute_from_elsewhere_ends_a_pull_and_what_waits_for_enter() {
    let says = "Laptop speaker muted elsewhere · take hold again to change it";
    let muted = |desk: &mut Desk| {
        assert_eq!(desk.open_field(), Some(LEVEL));
        desk.asked();
        desk.change(|it| it.of("speaker").muted = Some(true));
        assert_eq!((desk.open_field(), desk.says()), (None, says.into()));
        // A screen reader is told the same.
        let all = tree::named(&tree::tree(&mut desk.cx()));
        let mut line = all
            .iter()
            .filter(|it| tree::said(&it.1, "role") == "Status");
        assert!(line.any(|it| it.0.contains(says)), "{all:?}");
    };
    let stays = |desk: &mut Desk| {
        assert_eq!(desk.asked(), []);
        let told = desk.daemon.borrow_mut().of("speaker").muted;
        assert_eq!((told, desk.open_field()), (Some(true), None));
        assert_eq!(desk.says(), says);
    };
    // The pointer, which has not moved or has pulled.
    for pulls in [85, 50] {
        let mut desk = Desk::open();
        desk.keys("right");
        let (from, to) = (desk.wave(85), desk.wave(pulls));
        desk.pull(LEVEL, from, to, false).wait(200);
        muted(&mut desk);
        let track = desk.bounds(&format!("track-{}", LEVEL.0)).unwrap().origin;
        let at = |(x, y): (f32, f32)| (f32::from(track.x) + x, f32::from(track.y) + y);
        desk.drags(at(desk.wave(30))).wait(200);
        desk.drops(at(desk.wave(30))).wait(200);
        stays(&mut desk);
        // Taken again it is pulled, and sounds.
        let (bright, to) = (desk.wave(pulls), desk.wave(40));
        desk.wait(600).pull(LEVEL, bright, to, true);
        desk.wait(300);
        assert_eq!(desk.level(SPEAKER), Some(40));
        assert_eq!(desk.daemon.borrow_mut().of("speaker").muted, Some(false));
    }
    // The keys: moved, typed, or a jump that waits. What was on its way to the level is not
    // done to what has the marker now.
    for keys in ["down", "4 0", "4"] {
        let mut desk = Desk::open();
        desk.keys("right alt-t").keys(keys).wait(300);
        muted(&mut desk);
        for key in ["0", "up", "down", "space", "enter"] {
            desk.keys(key).wait(20);
            stays(&mut desk);
        }
        // Enter has read the line by now, and takes the level again.
        desk.wait(2500).keys("enter");
        assert_eq!((desk.open_field(), desk.asked()), (Some(LEVEL), vec![]));
        // What is lost for another reason after that is not said to be muted.
        desk.wait(2500).change(|it| it.goes("speaker"));
        desk.wait(800).keys("up");
        assert!(!desk.says().contains("muted elsewhere"), "{}", desk.says());
    }
}

/// Where a command is drawn. That of the microphones is the switch over the list.
fn button(id: CommandId) -> String {
    if id == GATE {
        format!("switch-Command({})", id.0)
    } else {
        format!("button-{}", id.0)
    }
}

/// The frame keeps the first press on a button that news has changed.
#[test]
fn a_press_is_for_what_the_button_did() {
    let kept = |desk: &mut Desk, id: CommandId, says: &str, want: Want| {
        desk.asked();
        desk.click(&button(id));
        assert_eq!(desk.asked(), [], "{id:?}");
        assert_eq!(desk.says(), says, "{id:?}");
        desk.click(&button(id));
        let asked: Vec<_> = desk.asked().into_iter().map(|it| it.1).collect();
        assert_eq!(asked, [want], "{id:?}");
    };
    let open = || {
        let mut desk = Desk::open();
        desk.keys("right").wait(3000);
        desk
    };
    let changed = "This button has just changed · nothing done";
    let quiet = "Muted elsewhere just now · press again";
    let sounds = |to| Want::Level {
        to,
        muted: Some(false),
    };
    // Somebody else mutes it: each of these would let it sound again. `later`: the panel's own
    // rule for that is over by then, and that of the frame is not.
    for (later, says) in [(0, quiet), (1000, changed)] {
        for (id, want) in [
            (MUTE, Want::Mute(false)),
            (QUIETER, sounds(80)),
            (LOUDER, sounds(90)),
        ] {
            let mut desk = open();
            desk.change(|it| it.of("speaker").muted = Some(true));
            desk.wait(later);
            kept(&mut desk, id, says, want);
        }
    }
    // Another output is used now: the large button would bring the sound back to this one.
    for (later, says) in [(0, "Changed just now: press again"), (800, changed)] {
        let mut desk = open();
        desk.change(|it| it.output = Some("monitor".into()))
            .wait(later);
        kept(&mut desk, GO, says, Want::Use);
    }
    // The chosen device goes, and the page is that of another.
    let mut desk = open();
    desk.choose(MONITOR).wait(3000);
    desk.change(|it| it.goes("monitor")).wait(800);
    kept(&mut desk, MUTE, changed, Want::Mute(true));
    // The microphone is shut elsewhere: the switch over the list would open it.
    let quiet = "Shut a moment ago · press again to open";
    for (later, says) in [(0, quiet), (1000, changed)] {
        let mut desk = open();
        desk.click(&button(GATE)).wait(3000);
        desk.change(|it| it.of("mic").muted = Some(true))
            .wait(later);
        kept(&mut desk, GATE, says, Want::Open);
    }
    // The microphone that would bring music quality back goes, and another one would do it.
    let mut all = Pretend::full();
    let mut other = all.of("mic").clone();
    (other.key, other.name) = (letters("desk-mic"), letters("Desk microphone"));
    all.things.push(other);
    all.microphone = Some("buds-mic".into());
    all.changed();
    let mut desk = Desk::before(all);
    desk.choose(BUDS).keys("right").wait(3000);
    desk.change(|it| it.goes("mic")).wait(800);
    kept(&mut desk, MUSIC, changed, Want::Use);
}

/// But it keeps none that follows what the owner did, and none that shuts a microphone.
#[test]
fn a_press_after_an_own_change_acts() {
    let wants = |desk: &mut Desk| {
        let asked = desk.asked().into_iter().map(|it| it.1);
        asked.collect::<Vec<_>>()
    };
    let mut desk = Desk::open();
    desk.keys("right").wait(3000);
    for muted in [true, false, true] {
        desk.click(&button(MUTE)).wait(500);
        assert_eq!(wants(&mut desk), [Want::Mute(muted)]);
    }
    desk.click(&button(LOUDER)).wait(300);
    assert_eq!(desk.levels(), [90]);
    desk.asked();
    // Another output by the button, and back.
    for name in [MONITOR, SPEAKER] {
        desk.choose(name).click(&button(GO)).wait(2000);
        assert_eq!(wants(&mut desk), [Want::Use], "{name}");
    }
    // While the sound goes to another output, the button on the page of the one before is read.
    desk.choose(MONITOR).click(&button(GO)).wait(200);
    desk.asked();
    desk.choose(SPEAKER).wait(800);
    desk.click(&button(GO)).wait(2000);
    assert_eq!(wants(&mut desk), [Want::Use]);
    // What was refused can be asked for again at once.
    for (id, want) in [(GO, Want::Use), (GATE, Want::Open)] {
        desk.choose(MONITOR);
        desk.daemon.borrow_mut().reply = Some(Reply::Refused);
        desk.click(&button(id)).wait(1000);
        desk.daemon.borrow_mut().reply = Some(Reply::Done);
        desk.click(&button(id)).wait(3000);
        assert_eq!(wants(&mut desk), [want.clone(), want], "{}", desk.says());
    }
    desk.click(&button(GATE)).wait(3000);
    desk.asked();
    // Opened by the owner, shut, opened and shut. What was shut is not opened by the very next
    // press, which is a rule of the panel's own and over by then.
    for want in [Want::Open, Want::Shut, Want::Open, Want::Shut] {
        desk.click(&button(GATE)).wait(1500);
        assert_eq!(wants(&mut desk), [want], "{}", desk.says());
    }
    // Somebody else opens it: to shut it is never kept.
    desk.change(|it| it.of("mic").muted = Some(false));
    desk.click(&button(GATE));
    assert_eq!(wants(&mut desk), [Want::Shut]);
}

/// A click that is a jump waits, and news changes a button. A press on that is the frame's to
/// keep, and the click waits on.
#[test]
fn a_waiting_click_outlives_a_press_that_was_kept() {
    let mut desk = Desk::before({
        let mut all = Pretend::full();
        all.of("speaker").level = Some(20);
        all
    });
    desk.keys("right").wait(3000);
    let far = desk.wave(90);
    desk.press(LEVEL, far).wait(300);
    let waits = "Much louder · Enter or click again sets 90%";
    assert_eq!(desk.says(), waits);
    desk.change(|it| it.output = Some("monitor".into()))
        .wait(800);
    assert_eq!(desk.open_field(), Some(LEVEL));
    desk.click(&button(GO)).wait(300);
    assert_eq!(desk.says(), "This button has just changed · nothing done");
    assert_eq!((desk.asked(), desk.open_field()), (vec![], Some(LEVEL)));
    desk.press(LEVEL, far).wait(300);
    assert_eq!(desk.levels(), [90]);
    // Without a change the press acts, and the click waits on as well.
    desk.press(LEVEL, desk.wave(20)).wait(300);
    desk.press(LEVEL, far).wait(3000);
    desk.asked();
    desk.click(&button(GO)).wait(2000);
    assert_eq!(desk.asked(), [("speaker".into(), Want::Use)]);
    assert_eq!(desk.open_field(), Some(LEVEL));
    desk.press(LEVEL, far).wait(300);
    assert_eq!(desk.levels(), [90]);
}

/// `audio.level.click`: a click that is a jump waits for a second one, or for Enter.
#[test]
fn a_click_far_away_waits_for_another_one() {
    let clicked = || {
        let mut desk = Desk::open();
        desk.change(|it| it.of("speaker").level = Some(20));
        let to = desk.keys("right").wave(90);
        desk.press(LEVEL, to).wait(5000);
        let again = "Much louder · Enter or click again sets 90%";
        assert_eq!((desk.asked(), desk.says()), (vec![], again.into()));
        assert_eq!(desk.open_field(), Some(LEVEL));
        assert_eq!(desk.level(SPEAKER), Some(20));
        (desk, to)
    };
    let (mut desk, to) = clicked();
    desk.press(LEVEL, to).wait(300);
    assert_eq!((desk.levels(), desk.level(SPEAKER)), (vec![90], Some(90)));
    assert_eq!(desk.open_field(), None);
    for key in ["enter", "tab", "shift-tab"] {
        let (mut desk, _) = clicked();
        desk.keys(key).wait(300);
        assert_eq!((desk.levels(), desk.level(SPEAKER)), (vec![90], Some(90)));
    }
    let (mut desk, _) = clicked();
    desk.keys("escape").wait(300);
    assert_eq!((desk.asked(), desk.open_field()), (vec![], None));
    // Something else is pressed: it is forgotten.
    let (mut desk, _) = clicked();
    let row = format!("row-{}", desk.id(MONITOR));
    desk.click(&row).wait(300);
    assert_eq!((desk.asked(), desk.chosen()), (vec![], MONITOR.into()));
    // Another wave is another level, and waits itself.
    let (mut desk, _) = clicked();
    let other = desk.wave(70);
    desk.press(LEVEL, other).wait(300);
    let again = "Much louder · Enter or click again sets 70%";
    assert_eq!((desk.asked(), desk.says()), (vec![], again.into()));
    // One that is near is heard at once.
    let near = desk.wave(40);
    desk.press(LEVEL, near).wait(300);
    assert_eq!((desk.levels(), desk.open_field()), (vec![40], None));
}

/// `audio.level.leap`: another key makes it much quieter while the level is in the hand.
#[test]
fn a_level_that_others_made_much_quieter_is_marked_as_a_jump() {
    let lowered = || {
        let mut desk = Desk::open();
        desk.keys("right alt-t down").wait(300);
        assert_eq!(desk.levels(), [80]);
        desk.change(|it| it.of("speaker").level = Some(20));
        assert_eq!(desk.says(), "Much louder · Enter sets 80%");
        let fan = desk.look(|it| {
            let audio = it.panel();
            audio.fan(audio.model.this().unwrap(), LEVEL)
        });
        assert_eq!((fan.share, fan.typed), (Some(0.2), Some(0.8)));
        assert_eq!(&fan.value[..], "80%");
        desk
    };
    let mut desk = lowered();
    desk.keys("enter").wait(300);
    assert_eq!((desk.levels(), desk.level(SPEAKER)), (vec![80], Some(80)));
    let mut desk = lowered();
    desk.keys("escape").wait(300);
    assert_eq!((desk.levels(), desk.level(SPEAKER)), (vec![], Some(20)));
}

/// `audio.level.range`, `audio.level.leap`: while such a jump waits, something else goes above
/// 100%. The bright wave stands at 100%, for that is heard, and the dashed one where the keys
/// were. The panel asks for nothing by itself, and for no more than 100% with any key.
#[test]
fn a_jump_waits_while_others_go_above_100() {
    let above = || {
        let mut desk = Desk::open();
        desk.keys("right alt-t down").wait(300);
        for level in [20, 101] {
            desk.change(|it| it.of("speaker").level = Some(level));
        }
        desk.wait(2000);
        assert_eq!((desk.levels(), desk.level(SPEAKER)), (vec![80], Some(101)));
        assert_eq!(desk.says(), "Enter sets 80%");
        let fan = desk.look(|it| {
            let audio = it.panel();
            audio.fan(audio.model.this().unwrap(), LEVEL)
        });
        assert_eq!((fan.share, fan.typed), (Some(1.), Some(0.8)));
        desk
    };
    let cases: [(&str, &[u32], u32); 7] = [
        ("enter", &[80], 80),
        ("tab", &[80], 80),
        ("escape", &[], 101),
        ("right", &[85], 85),
        ("left", &[75], 75),
        ("end", &[100], 100),
        ("backspace backspace enter", &[], 101),
    ];
    for (keys, asked, level) in cases {
        let mut desk = above();
        desk.keys(keys).wait(300);
        let now = (desk.levels(), desk.level(SPEAKER));
        assert_eq!(now, (asked.to_vec(), Some(level)), "{keys}");
    }
    // The pointer takes the bright wave and lets go: it stays as it is.
    let mut desk = above();
    let most = desk.wave(100);
    desk.press(LEVEL, most).wait(300);
    assert_eq!((desk.levels(), desk.level(SPEAKER)), (vec![], Some(101)));
}

#[test]
fn a_typed_level_is_asked_for_only_with_enter() {
    let mut desk = Desk::open();
    desk.keys("alt-t 4 0");
    assert_eq!(desk.says(), "Enter sets 40%");
    assert_eq!(desk.asked(), []);
    desk.keys("enter");
    assert_eq!(desk.levels(), [40]);
    desk.wait(200);
    assert_eq!(desk.level(SPEAKER), Some(40));
}

#[test]
fn only_one_level_is_on_its_way_and_the_last_one_arrives() {
    let mut desk = Desk::open();
    desk.keys("alt-t down down down down");
    assert_eq!(desk.levels(), [80], "the others wait for the answer");
    desk.wait(300);
    assert_eq!(desk.levels(), [65]);
    assert_eq!(desk.level(SPEAKER), Some(65));
}

#[test]
fn the_hand_pulls_the_level() {
    let mut desk = Desk::open();
    desk.keys("right");
    let (from, to) = (desk.wave(85), desk.wave(50));
    desk.pull(LEVEL, from, from, false);
    assert_eq!(desk.asked(), [], "taking hold moves nothing");
    desk.lets_go(LEVEL, from);
    assert_eq!((desk.asked(), desk.open_field()), (Vec::new(), None));
    desk.pull(LEVEL, from, to, false).wait(200);
    assert_eq!(desk.level(SPEAKER), Some(50));
    assert_eq!(desk.levels().last(), Some(&50));
    desk.lets_go(LEVEL, to);
    assert_eq!((desk.open_field(), desk.level(SPEAKER)), (None, Some(50)));
}

#[test]
fn a_press_after_a_long_rest_waits_for_its_answer() {
    let mut desk = Desk::open();
    desk.keys("right").wait(6000);
    desk.daemon.borrow_mut().reply = None;
    let to = desk.wave(50);
    desk.press(LEVEL, to).wait(4500);
    assert_eq!(
        (desk.levels(), desk.says()),
        (vec![50], "Asking for 50%".into())
    );
    desk.wait(600);
    assert!(desk.says().contains("onfirmed"), "{}", desk.says());
}

#[test]
fn a_press_on_a_wave_sets_that_level() {
    let mut desk = Desk::open();
    desk.keys("right");
    let to = desk.wave(30);
    desk.press(LEVEL, to).wait(200);
    assert_eq!(desk.levels(), [30]);
    assert_eq!(desk.level(SPEAKER), Some(30));
}

#[test]
fn what_the_daemon_tells_does_not_move_the_level_in_the_hand() {
    let mut desk = Desk::open();
    desk.keys("alt-t down").wait(200);
    desk.change(|it| it.of("speaker").level = Some(60));
    assert_eq!(desk.level(SPEAKER), Some(80));
}

/// `audio.level.hold`: the pointer is down on the bright wave, or has pulled it, and something
/// else sets the level.
#[test]
fn the_pointer_holds_nothing_when_somebody_else_sets_the_level() {
    let says = "Laptop speaker set to 20% elsewhere · take hold again to change it";
    for (pulls, asked) in [(85, None), (50, Some(50))] {
        let mut desk = Desk::open();
        desk.keys("right");
        let (from, to, other) = (desk.wave(85), desk.wave(pulls), desk.wave(40));
        desk.pull(LEVEL, from, to, false).wait(200);
        assert_eq!(desk.open_field(), Some(LEVEL));
        assert_eq!(desk.levels().last().copied(), asked);
        desk.change(|it| it.of("speaker").level = Some(20));
        assert_eq!((desk.level(SPEAKER), desk.open_field()), (Some(20), None));
        assert_eq!(desk.says(), says);
        // A screen reader is told the same.
        let all = tree::named(&tree::tree(&mut desk.cx()));
        let mut line = all
            .iter()
            .filter(|it| tree::said(&it.1, "role") == "Status");
        assert!(line.any(|it| it.0.contains(says)), "{all:?}");
        // The button is still down.
        let track = desk.bounds(&format!("track-{}", LEVEL.0)).unwrap().origin;
        let at = |(x, y): (f32, f32)| (f32::from(track.x) + x, f32::from(track.y) + y);
        for place in [other, from, desk.wave(20), other] {
            desk.drags(at(place)).wait(200);
        }
        desk.drops(at(other)).wait(200);
        assert_eq!((desk.levels(), desk.asked()), (vec![], vec![]));
        assert_eq!((desk.level(SPEAKER), desk.open_field()), (Some(20), None));
        assert_eq!(desk.says(), says);
        // Taken again it is pulled.
        let bright = desk.wave(20);
        desk.pull(LEVEL, bright, other, false).wait(200);
        desk.lets_go(LEVEL, other).wait(200);
        assert_eq!(desk.level(SPEAKER), Some(40));
    }
}

#[test]
fn moving_a_muted_level_ends_the_mute() {
    let mut desk = Desk::open();
    desk.change(|it| it.of("speaker").muted = Some(true));
    assert!(desk.says().starts_with("Muted, keeps 85%"));
    desk.wait(800).keys("alt-t down");
    let level = Want::Level {
        to: 80,
        muted: Some(false),
    };
    assert_eq!(desk.asked(), [("speaker".into(), level)]);
}

#[test]
fn the_switch_under_the_waves_mutes_and_keeps_the_level() {
    let mut desk = Desk::open();
    desk.keys("right").click("switch-Field(3, Whole)");
    assert_eq!(desk.asked(), [("speaker".into(), Want::Mute(true))]);
    desk.wait(500);
    assert_eq!(desk.says(), "Laptop speaker muted");
    assert_eq!(desk.level(SPEAKER), Some(85));
    desk.click("switch-Field(3, Whole)").wait(500);
    assert_eq!(desk.says(), "Laptop speaker sounds again · 85%");
    // What the switch says of itself turns with it, and the marker stays on it.
    for says in ["Muted · keeps its 85%", "On · off mutes everything here"] {
        desk.keys("space").wait(500);
        let help = desk.look(|it| {
            let marked = it.engine().marked().filter(|it| it.id == HEARD);
            marked.and_then(|field| Some(it.panel().words.text(field.help?)))
        });
        assert_eq!(help.as_deref(), Some(says));
    }
}

#[test]
fn the_switch_can_be_pressed_while_the_level_is_in_the_hand() {
    let mut desk = Desk::open();
    desk.keys("alt-t 1").click("switch-Field(3, Whole)");
    assert_eq!(desk.asked(), [("speaker".into(), Want::Mute(true))]);
    assert_eq!(desk.open_field(), None);
    desk.wait(500);
    assert_eq!(desk.level(SPEAKER), Some(85), "the digit was dropped");
}

#[test]
fn a_level_that_nobody_told_is_not_0() {
    let mut desk = Desk::open();
    desk.change(|it| it.of("speaker").level = None);
    assert_eq!(desk.level(SPEAKER), None);
    desk.wait(800).keys("right alt-q");
    assert_eq!(desk.says(), "No level known");
    desk.change(|it| it.of("speaker").level = Some(-4));
    assert_eq!(desk.level(SPEAKER), None);
    assert_eq!(desk.asked(), []);
}

#[test]
fn a_level_that_was_not_confirmed_says_so_and_can_be_checked() {
    let mut desk = Desk::open();
    desk.daemon.borrow_mut().reply = None;
    desk.keys("right alt-q").wait(5200);
    assert_eq!(desk.levels(), [80]);
    assert!(desk.says().contains("onfirmed"), "{}", desk.says());
    desk.wait(5000);
    assert_eq!(desk.says(), "Not confirmed · Laptop speaker was 85%");
    desk.daemon.borrow_mut().reply = Some(Reply::Done);
    desk.keys("alt-k");
    assert_eq!(desk.asked(), [(String::new(), Want::Read)]);
    desk.wait(1500);
    assert!(desk.look(|it| it.panel().model.unsure_levels.is_empty()));
}

// ---- Devices ----

#[test]
fn a_device_is_used_and_moves_to_the_top_when_the_daemon_says_so() {
    let mut desk = Desk::open();
    desk.choose(BUDS).keys("enter enter");
    assert_eq!(desk.asked(), [("buds".into(), Want::Use)]);
    assert_eq!(desk.says(), "Moving sound to Plover buds");
    assert_eq!(desk.rows()[0], SPEAKER, "nothing changes before it is told");
    desk.wait(1000);
    assert_eq!(desk.says(), "Sound on Plover buds · 75%");
    assert_eq!(desk.rows()[..2], [BUDS, SPEAKER]);
    assert_eq!(desk.chosen(), BUDS);
}

#[test]
fn when_the_output_goes_the_panel_says_where_the_sound_is() {
    let mut desk = Desk::open();
    desk.change(|it| {
        it.output = Some("buds".into());
        it.changed();
    });
    desk.wait(1000).change(|it| it.goes("buds"));
    assert_eq!(desk.says(), "Plover buds went · sound on Laptop speaker");
    assert_eq!(desk.chosen(), SPEAKER);
    // A key that was meant for the headset does nothing to the speaker.
    desk.keys("right alt-l");
    assert_eq!(desk.asked(), []);
    desk.wait(800).keys("alt-l");
    assert_eq!(desk.levels(), [90]);
}

#[test]
fn a_level_in_the_hand_is_let_go_when_its_thing_goes() {
    let mut desk = Desk::open();
    desk.choose("Burrow").keys("right alt-t down").wait(200);
    assert_eq!(desk.open_field(), Some(LEVEL));
    desk.asked();
    desk.change(|it| it.ends("burrow"));
    assert_eq!((desk.open_field(), desk.asked()), (None, Vec::new()));
    assert!(!desk.rows().contains(&"Burrow".into()));
}

#[test]
fn a_microphone_that_brings_call_quality_says_so_first() {
    let mut desk = Desk::open();
    desk.choose("Plover buds microphone").keys("right");
    assert_eq!(
        desk.says(),
        "Plover buds drops to call quality at once · starts shut"
    );
    desk.keys("alt-o").wait(1000);
    assert_eq!(desk.asked(), [], "the first press only says it");
    let warns = "Plover buds drops to call quality";
    assert!(desk.says().starts_with(warns), "{}", desk.says());
    desk.keys("alt-o").wait(1000);
    assert_eq!(desk.asked(), [("buds-mic".into(), Want::Use)]);
    desk.choose(BUDS).keys("alt-n");
    assert_eq!(desk.asked(), [("mic".into(), Want::Use)]);
    desk.wait(1000);
    assert!(
        desk.says().starts_with("Music quality back"),
        "{}",
        desk.says()
    );
}

#[test]
fn what_is_outside_the_panel_says_whether_it_opens() {
    let mut desk = Desk::open();
    // Alt A was the full mixer. There is none.
    let before = desk.says();
    desk.keys("alt-a right alt-a");
    assert_eq!((desk.says(), desk.asked()), (before, vec![]));
    desk.choose(BUDS).keys("alt-b");
    assert_eq!(desk.says(), "There is no Bluetooth panel yet");
    desk.daemon.borrow_mut().opens = true;
    desk.keys("alt-b");
    assert_eq!(desk.says(), "Bluetooth opens at Plover buds");
    desk.choose(SPEAKER).keys("alt-b");
    assert_eq!(desk.says(), "Not a Bluetooth device");
    assert_eq!(desk.asked(), []);
}

// ---- Two of one name ----

/// `audio.name.own`: a program that plays twice, and two monitors of one make.
#[test]
fn two_of_one_name_are_told_apart_wherever_they_are_named() {
    let mut all = Pretend::morning();
    for key in ["monitor", "monitor-2"] {
        all.comes(key);
    }
    for key in ["burrow", "burrow-2"] {
        all.plays(key);
    }
    let mut desk = Desk::before(all);
    let notes = desk.look(|it| {
        let things = it.panel().model.things.iter();
        let notes = things.map(|thing| it.panel().row_look(thing).note.to_string());
        notes.collect::<Vec<_>>()
    });
    let own = [
        "",
        "HDMI or DisplayPort",
        "USB",
        "",
        "A talk about tides",
        "Weekly round",
    ];
    assert_eq!(notes.iter().filter(|it| !it.is_empty()).count(), 4);
    assert!(own.iter().all(|it| notes.iter().any(|note| note == it)));
    let both = "Burrow, A talk about tides and Burrow, Weekly round play here";
    assert_eq!(desk.says(), both);

    let named = |desk: &mut Desk, role: &str| {
        let things = tree::named(&tree::tree(&mut desk.cx()));
        let of = things
            .into_iter()
            .filter(|it| tree::said(&it.1, "role") == role);
        of.map(|it| it.0).collect::<Vec<_>>()
    };
    let id = desk.look(|it| {
        let mut things = it.panel().model.things.iter();
        let usb = things.find(|it| string(&it.told.key) == "monitor-2");
        usb.unwrap().id.0
    });
    desk.click(&format!("row-{id}")).keys("enter");
    for (role, name) in [
        ("ListItem", "Desk monitor, USB"),
        ("ListItem", "Desk monitor, HDMI or DisplayPort"),
        ("Button", "Play on Desk monitor, USB"),
        ("Slider", "Level of Desk monitor, USB"),
        ("Switch", "Sound of Desk monitor, USB"),
        ("ListBox", "What plays, beside Desk monitor, USB"),
    ] {
        let all = named(&mut desk, role);
        assert!(all.iter().any(|it| it == name), "no {role} {name}: {all:?}");
    }
    // One of them alone needs no more than its name.
    desk.change(|it| it.goes("monitor"));
    assert!(named(&mut desk, "ListItem").contains(&"Desk monitor".to_owned()));
}

/// `audio.name.own`: what has the marker changes its name with its thing.
#[test]
fn a_field_with_the_marker_takes_the_new_name_of_its_thing() {
    let mut all = Pretend::morning();
    for key in ["monitor", "monitor-2"] {
        all.comes(key);
    }
    let mut desk = Desk::before(all);
    let id = desk.look(|it| {
        let mut things = it.panel().model.things.iter();
        let usb = things.find(|it| string(&it.told.key) == "monitor-2");
        usb.unwrap().id.0
    });
    let told = |desk: &mut Desk, name: &str| {
        let things = tree::named(&tree::tree(&mut desk.cx()));
        things.iter().any(|it| it.0 == name)
    };
    desk.click(&format!("row-{id}")).keys("alt-t");
    assert_eq!(desk.look(|it| it.engine().focus()), Focus::Field);
    assert!(told(&mut desk, "Level of Desk monitor, USB"));
    // In the hand it keeps its name, and the hand is not disturbed.
    desk.keys("down").wait(200);
    assert_eq!(desk.open_field(), Some(LEVEL));
    desk.change(|it| it.goes("monitor"));
    assert_eq!(desk.open_field(), Some(LEVEL));
    assert!(told(&mut desk, "Level of Desk monitor, USB"));
    desk.keys("enter").wait(200);
    assert!(told(&mut desk, "Level of Desk monitor"));
    // The marker stays where it is.
    desk.change(|it| it.comes("monitor"));
    assert!(told(&mut desk, "Level of Desk monitor, USB"));
    let (focus, field) = desk.look(|it| (it.engine().focus(), it.engine().field_id()));
    assert_eq!((focus, field), (Focus::Field, Some(LEVEL)));
}

/// The pages of an output, of a microphone and of a program, and the settings, one after the
/// other.
fn leaf(desk: &mut Desk, mut look: impl FnMut(&mut Desk)) {
    for key in ["buds", "mic", "burrow"] {
        let id = desk.look(|it| {
            let mut things = it.panel().model.things.iter();
            things.find(|it| string(&it.told.key) == key).unwrap().id.0
        });
        desk.click(&format!("row-{id}")).keys("right");
        look(desk);
        desk.keys("escape");
    }
    desk.keys("alt-enter");
    look(desk);
    desk.keys("ctrl-tab");
    look(desk);
}

/// `audio.name.own`: a device or a program can be called as a part of the panel is, such as
/// the heading over it. This tries every name that the panel has of its own.
#[test]
fn what_is_called_as_a_part_of_the_panel_is_told_apart() {
    let mut parts = std::collections::BTreeSet::new();
    let mut desk = Desk::open();
    let all = desk.look(|it| {
        let things = it.panel().model.things.iter();
        things.map(|it| string(&it.told.name)).collect::<Vec<_>>()
    });
    leaf(&mut desk, |desk| {
        for (name, thing) in tree::named(&tree::tree(&mut desk.cx())) {
            // What is only read is a sentence, and what has a name in it has that.
            let read = ["Status", "Note"].contains(&tree::said(&thing, "role"));
            if read || all.iter().any(|it| name.contains(it.as_str())) {
                continue;
            }
            // A heading is told with how many stand under it.
            let name = name.split(", ").next().unwrap();
            parts.insert(name.to_owned());
        }
    });
    parts.remove("");
    // The heading over one alone, and a place on the picture.
    parts.extend(["Microphone", "Follows"].map(str::to_owned));
    for part in ["Outputs", "Programs", "Messages", "Sound settings"] {
        assert!(parts.contains(part), "no {part}: {parts:?}");
    }
    for part in &parts {
        for key in ["buds", "mic", "burrow"] {
            let mut desk = Desk::open();
            desk.change(|it| it.of(key).name = letters(part));
            leaf(&mut desk, |desk| {
                desk.check_names(&format!("{key} is called {part}"));
                let row = desk.look(|it| {
                    let audio = it.panel();
                    let mut things = audio.model.things.iter();
                    let thing = things.find(|it| string(&it.told.key) == key).unwrap();
                    audio.row_look(thing).note
                });
                assert!(!row.is_empty(), "{key} is called {part}");
            });
        }
    }
    let mut desk = Desk::open();
    desk.change(|it| {
        it.of("mic").name = letters("Microphones");
        it.of("burrow").name = letters("Programs");
        it.of("burrow").full = letters("");
    });
    let names = tree::named(&tree::tree(&mut desk.cx()));
    for name in ["Microphones, Built in", "Programs, No. 1"] {
        assert!(names.iter().any(|it| it.0 == name), "no {name}: {names:?}");
    }
}

/// `audio.name.own`: the place that a program waits for is not one that is here.
#[test]
fn a_place_that_is_not_here_is_told_from_one_of_its_name() {
    let mut desk = Desk::open();
    desk.change(|it| {
        it.of("burrow").goal = Some(Goal {
            key: letters("gone"),
            name: letters(MONITOR),
        });
        it.changed();
    });
    desk.choose("Burrow").keys("right").check_names("it waits");
    let names = tree::named(&tree::tree(&mut desk.cx()));
    for name in ["Desk monitor", "Desk monitor, Not here"] {
        let name = format!("Where Burrow plays: {name}");
        assert!(names.iter().any(|it| it.0 == name), "no {name}: {names:?}");
    }
}

// ---- What is told of the picture ----

/// What is told of the thing with this name, beside it.
fn described(desk: &mut Desk, name: &str) -> String {
    let all = tree::named(&tree::tree(&mut desk.cx()));
    let found = all.iter().find(|it| it.0 == name);
    let (_, thing) = found.unwrap_or_else(|| panic!("no {name}: {all:?}"));
    tree::said(thing, "description").to_owned()
}

/// `audio.told.marker`: where the marker is changes with every step, so it is heard.
#[test]
fn a_marker_that_moves_is_told() {
    let mut desk = Desk::open();
    let route = "Where Burrow plays";
    desk.choose("Burrow").keys("right");
    assert_eq!(described(&mut desk, route), "", "the marker is on none");
    desk.keys("alt-e");
    for (key, place) in [
        ("home", "At Follows, 1 of 4"),
        ("down", "At Laptop speaker, 2 of 4"),
        ("down", "At Plover buds, 3 of 4"),
        ("end", "At Desk monitor, 4 of 4"),
    ] {
        desk.keys(key);
        assert_eq!(described(&mut desk, route), place);
    }
    desk.keys("escape");
    assert_eq!(described(&mut desk, route), "");

    // Also beside a device, and with more programs than are seen.
    let mut desk = Desk::before(crowd());
    desk.keys("right");
    desk.press(PLAYS, (90., picture::COLUMN - 10.));
    let all = desk.look(|it| {
        let audio = it.panel();
        let all = audio.model.beside().into_iter();
        all.map(|id| audio.voice().name(id)).collect::<Vec<_>>()
    });
    let count = all.len();
    assert!(count > flow::MOST);
    for (key, at) in [("home", 1), ("down", 2), ("end", count), ("up", count - 1)] {
        desk.keys(key);
        let says = described(&mut desk, "What plays, beside Laptop speaker");
        let marker = format!("At {}, {at} of {count}", all[at - 1]);
        assert!(says.starts_with(&marker), "{says}, not {marker}");
    }
}

/// `audio.told.seen`: what a line, a colour or a sign shows of a seat is told in words, and
/// nothing is said twice.
#[test]
fn what_only_a_look_shows_is_told() {
    let mut desk = Desk::open();
    desk.change(|it| {
        it.of("burrow").goal = Some(Goal {
            key: letters("buds"),
            name: letters(BUDS),
        });
        it.of("tidewater").muted = Some(true);
        it.changed();
    });
    desk.choose(MONITOR).keys("right");
    let beside = |name: &str, place: &str| format!("What plays, beside {name}: {place}");
    for (name, says) in [
        ("Burrow", "Plover buds · Stays there"),
        ("Tidewater", "On Laptop speaker · Would move here"),
    ] {
        assert_eq!(described(&mut desk, &beside(MONITOR, name)), says);
    }
    desk.keys("escape").choose(SPEAKER).keys("right");
    let muted = beside(SPEAKER, "Tidewater");
    assert_eq!(described(&mut desk, &muted), "Muted");
    desk.keys("escape").choose("Burrow").keys("right");
    let there = format!("Where Burrow plays: {BUDS}");
    assert_eq!(described(&mut desk, &there), "Stays there");
    for (row, says) in [
        (
            "Burrow",
            "Stays on Plover buds · Listens, hears nothing · 100%",
        ),
        ("Tidewater", "Muted"),
        (SPEAKER, "In use · 85%"),
    ] {
        assert_eq!(described(&mut desk, row), says);
    }
}

// ---- Programs ----

#[test]
fn a_program_is_sent_only_with_enter() {
    let mut desk = Desk::open();
    desk.choose("Burrow").keys("right enter");
    assert_eq!(desk.open_field(), Some(ROUTE));
    desk.keys("end");
    assert_eq!(desk.says(), "Stays on Desk monitor then");
    desk.keys("escape");
    assert_eq!((desk.open_field(), desk.asked()), (None, Vec::new()));
    desk.keys("alt-e end enter");
    let to = Want::Send(Some(letters("monitor")));
    assert_eq!(desk.asked(), [("burrow".into(), to)]);
    assert_eq!(desk.says(), "Sending Burrow to Desk monitor");
    desk.wait(800);
    assert_eq!(desk.says(), "Burrow stays on Desk monitor");
    let monitor = desk.id(MONITOR);
    let goes = desk.look(|it| {
        let model = &it.panel().model;
        model.goes(model.this().unwrap())
    });
    assert!(matches!(goes, Goes::To(id) if id.0 == monitor));
    desk.keys("alt-e home enter").wait(800);
    assert_eq!(desk.asked(), [("burrow".into(), Want::Send(None))]);
    assert_eq!(desk.says(), "Burrow follows Laptop speaker");
}

#[test]
fn a_press_on_a_place_sends_the_program_there() {
    let mut desk = Desk::open();
    desk.choose("Tidewater").keys("right");
    // It follows; the laptop, the headset and the monitor stand under that.
    desk.press(ROUTE, seat(4, 2));
    let to = Want::Send(Some(letters("buds")));
    assert_eq!(desk.asked(), [("tidewater".into(), to)]);
}

#[test]
fn a_program_is_pulled_onto_an_output() {
    let mut desk = Desk::open();
    desk.choose(MONITOR).keys("right");
    let burrow = seat(2, 0);
    let left = picture::places(picture::About::Output)[1].1[0];
    let tile = (
        picture::heart(picture::About::Output) - left,
        burrow.1 + 30.,
    );
    desk.pull(PLAYS, burrow, tile, false);
    assert!(desk.look(|it| it.panel().pull.is_some_and(|it| it.is_over())));
    assert_eq!(desk.asked(), []);
    desk.lets_go(PLAYS, tile);
    let to = Want::Send(Some(letters("monitor")));
    assert_eq!(desk.asked(), [("burrow".into(), to)]);
    desk.wait(800);
    // Let go anywhere else it stays where it is.
    let tidewater = seat(2, 1);
    desk.pull(PLAYS, tidewater, (tidewater.0 + 50., 500.), true);
    assert_eq!(desk.says(), "Let go beside it · nothing changed");
    assert_eq!((desk.asked(), desk.open_field()), (Vec::new(), None));
}

/// A program is over the output, and the hand still holds it.
fn pulled(name: &str) -> Desk {
    let mut desk = Desk::open();
    desk.change(|it| it.of("burrow").name = letters(name));
    desk.choose(MONITOR).keys("right");
    let burrow = seat(2, 0);
    let left = picture::places(picture::About::Output)[1].1[0];
    let tile = picture::heart(picture::About::Output) - left;
    desk.pull(PLAYS, burrow, (tile, burrow.1 + 30.), false);
    assert!(desk.look(|it| it.panel().pull.is_some_and(|it| it.is_over())));
    desk
}

/// The engine tells of a draft that a new page has dropped, but not of one that looks as
/// it did before: that of a program without a name.
#[test]
fn a_pull_ends_with_its_page_or_its_program() {
    for name in ["Burrow", ""] {
        for goes in ["monitor", "burrow"] {
            let mut desk = pulled(name);
            desk.change(|it| match goes {
                "monitor" => it.goes(goes),
                _ => it.ends(goes),
            });
            assert!(desk.look(|it| it.panel().pull.is_none()), "{name} {goes}");
            let says = desk.says();
            desk.drags((620., 300.)).drops((600., 300.));
            assert_eq!((desk.asked(), desk.says()), (Vec::new(), says));
        }
        // Another program is no reason to let go.
        let mut desk = pulled(name);
        let from = desk.look(|it| it.panel().pull.map(|it| it.from));
        desk.change(|it| it.plays("cards"));
        let now = desk.look(|it| it.panel().pull.map(|it| it.from));
        assert!(now.is_some() && now != from, "the line begins at its seat");
    }
}

#[test]
fn a_pull_does_not_wait_behind_the_settings() {
    let mut desk = pulled("Burrow");
    desk.keys("alt-enter").drops((600., 300.)).keys("escape");
    assert_eq!(
        desk.open_field(),
        Some(PLAYS),
        "the program is still marked"
    );
    // Enter goes to its page, as it does without a hand.
    desk.keys("enter");
    assert_eq!((desk.asked(), desk.chosen()), (Vec::new(), "Burrow".into()));
}

#[test]
fn a_hand_does_not_go_on_with_another_page() {
    let mut daemon = Pretend::morning();
    daemon.plays("burrow");
    daemon.listens("burrow");
    daemon.of("burrow").name = letters("");
    daemon.goes("speaker");
    let mut desk = Desk::before(daemon);
    desk.choose(MIC).keys("right");
    let (x, y) = seat(1, 0);
    desk.pull(PLAYS, (x, y), (x + 9., y), false);
    // The next page has the places of a program where this one had the programs.
    desk.change(|it| it.goes("mic"));
    assert_eq!(desk.this(|it| it.told.kind), Kind::Program);
    desk.drags((300., 300.)).drags((310., 340.));
    desk.drops((310., 340.));
    assert_eq!((desk.asked(), desk.open_field()), (Vec::new(), None));
}

#[test]
fn a_level_that_is_dropped_leaves_the_hand_that_pulls_it() {
    // It is refused.
    let mut desk = Desk::open();
    desk.keys("right");
    let (from, to) = (desk.wave(85), desk.wave(50));
    desk.daemon.borrow_mut().reply = Some(Reply::Refused);
    desk.pull(LEVEL, from, to, false).wait(300);
    assert_eq!(desk.open_field(), None);
    desk.asked();
    desk.drags((700., 400.)).drops((700., 400.));
    assert_eq!(desk.asked(), []);
    // The headset drops to call quality, which has a level of its own.
    let mut desk = Desk::open();
    desk.choose(BUDS).keys("right");
    let (from, to) = (desk.wave(75), desk.wave(50));
    desk.pull(LEVEL, from, to, false).wait(300);
    desk.asked();
    desk.change(|it| {
        it.microphone = Some("buds-mic".into());
        it.changed();
    });
    assert_eq!(desk.open_field(), None);
    desk.drags((700., 400.)).drops((700., 400.));
    assert_eq!(desk.asked(), []);
}

#[test]
fn a_press_on_a_program_goes_to_its_page() {
    let mut desk = Desk::open();
    desk.keys("right").point(PLAYS, seat(2, 1));
    assert!(desk.says().starts_with("Tidewater"), "{}", desk.says());
    desk.press(PLAYS, seat(2, 1));
    assert_eq!(desk.chosen(), "Tidewater");
    assert_eq!(desk.this(|it| it.told.kind), Kind::Program);
    assert_eq!(desk.asked(), []);
}

#[test]
fn a_press_on_the_count_brings_the_others() {
    let mut desk = Desk::before(crowd());
    desk.keys("right");
    let first = |desk: &Desk| desk.look(|it| it.panel().model.from);
    assert_eq!(first(&desk), 0);
    desk.press(PLAYS, (90., picture::COLUMN - 10.));
    assert!(first(&desk) > 0);
    assert_eq!(desk.open_field(), Some(PLAYS), "the marker is on a program");
    desk.press(PLAYS, (90., 10.));
    assert_eq!(first(&desk), 0);
    desk.keys("end");
    assert!(first(&desk) > 0, "the marked one is always seen");
    desk.keys("enter");
    assert_eq!(desk.chosen(), "Notification sounds");
}

#[test]
fn a_program_waits_for_an_output_that_is_not_here() {
    let mut desk = Desk::open();
    desk.change(|it| {
        it.of("burrow").goal = Some(Goal {
            key: letters("band"),
            name: letters("Sorrel"),
        });
        it.changed();
    });
    desk.choose("Burrow");
    assert_eq!(
        desk.says(),
        "On Laptop speaker · waits for Sorrel · hears nothing"
    );
    desk.change(|it| it.comes("band"));
    let at = desk.this(|it| it.told.at.as_deref().map(string));
    assert_eq!(at.as_deref(), Some("band"));
}

// ---- The rest ----

#[test]
fn a_level_in_the_hand_waits_behind_the_settings() {
    let mut desk = Desk::open();
    desk.keys("alt-t down").wait(200).keys("alt-enter");
    assert_eq!(desk.state(), PREFS);
    desk.keys("escape");
    assert_eq!((desk.state(), desk.open_field()), (MAIN, Some(LEVEL)));
    desk.asked();
    desk.keys("escape").wait(200);
    assert_eq!(desk.levels(), [85]);
}

#[test]
fn a_search_from_the_settings_ends_what_waited_behind_them() {
    let mut desk = Desk::open();
    desk.choose(MIC).keys("right alt-t alt-enter t i d e w");
    assert_eq!((desk.state(), desk.open_field()), (MAIN, None));
    assert_eq!(desk.chosen(), "Tidewater");
    assert_eq!(desk.asked(), []);
}

#[test]
fn a_setting_is_kept_by_the_daemon() {
    let mut desk = Desk::open();
    desk.keys("alt-enter").click("switch-Field(4, Whole)");
    let off = Want::Set(Setting::Calls, false);
    assert_eq!(desk.asked(), [(String::new(), off)]);
    desk.wait(600);
    assert_eq!(desk.says(), "Call quality for earbuds off");
    desk.keys("escape").choose("Plover buds microphone");
    assert_eq!(desk.says(), "Call quality is off in the settings");
}

#[test]
fn only_call_quality_has_to_do_with_the_microphone() {
    for (switch, setting, stays) in [(4, Setting::Calls, false), (5, Setting::Pause, true)] {
        let mut daemon = Pretend::full();
        daemon.microphone = Some("buds-mic".into());
        daemon.of("buds-mic").muted = Some(false);
        daemon.changed();
        let mut desk = Desk::before(daemon);
        let switch = format!("switch-Field({switch}, Whole)");
        desk.keys("alt-enter").click(&switch).wait(600);
        assert_eq!(desk.asked(), [(String::new(), Want::Set(setting, false))]);
        let used = desk.daemon.borrow().microphone.clone();
        assert_eq!(used.as_deref() == Some("buds-mic"), stays, "{used:?}");
        let open = desk.look(|it| it.panel().model.is_open());
        assert_eq!(open, Some(stays));
    }
}

#[test]
fn the_service_goes_away_and_comes_back() {
    let mut desk = Desk::open();
    let told = desk.daemon.borrow().told();
    desk.keys("right alt-t").tell(&News::Down);
    assert_eq!((desk.state(), desk.rows().len()), (MAIN, 7), "for a second");
    desk.keys("down alt-w");
    assert_eq!(desk.asked(), [], "nobody would hear it");
    desk.wait(1100);
    assert_eq!((desk.state(), desk.rows().len()), (DOWN, 0));
    assert_eq!(desk.says(), "Audio service unavailable");
    desk.keys("alt-t alt-q alt-e 1 escape down");
    assert_eq!(desk.asked(), []);
    desk.tell(&told);
    assert_eq!((desk.state(), desk.rows().len()), (MAIN, 7));
}

#[test]
fn a_press_on_a_wave_asks_nobody_who_is_gone() {
    let mut desk = Desk::open();
    desk.keys("right").tell(&News::Down);
    let to = desk.wave(50);
    desk.press(LEVEL, to);
    assert_eq!((desk.asked(), desk.open_field()), (Vec::new(), None));
    assert_eq!(desk.says(), "The sound service does not answer");
    desk.keys("f5");
    assert_eq!(desk.asked(), []);
    desk.wait(1100).keys("f5");
    assert_eq!(desk.asked(), [(String::new(), Want::Read)]);
}

#[test]
fn a_press_on_a_wave_waits_for_what_is_under_way() {
    let mut desk = Desk::open();
    desk.keys("right alt-u");
    let to = desk.wave(50);
    desk.press(LEVEL, to);
    assert_eq!(desk.asked(), [("speaker".into(), Want::Mute(true))]);
    assert_eq!(desk.open_field(), None);
}

#[test]
fn a_short_absence_is_not_seen() {
    let mut desk = Desk::open();
    let told = desk.daemon.borrow().told();
    desk.keys("right").tell(&News::Down).wait(600).tell(&told);
    desk.wait(2000);
    assert_eq!((desk.state(), desk.chosen().as_str()), (MAIN, SPEAKER));
}

#[test]
fn without_an_output_the_panel_warns() {
    let mut daemon = Pretend::morning();
    daemon.plays("burrow");
    daemon.goes("speaker");
    let mut desk = Desk::before(daemon);
    assert_eq!(desk.says(), "No output · nothing can be heard");
    desk.choose("Burrow").keys("right alt-e");
    assert_eq!((desk.open_field(), desk.asked()), (None, Vec::new()));
    assert_eq!(desk.says(), "No output is here");
}

#[test]
fn todays_daemon_has_steps_and_mutes() {
    let mut desk = Desk::before(Pretend::morning().of_today());
    assert_eq!(desk.rows(), [SPEAKER, MIC]);
    desk.keys("right alt-q");
    assert_eq!(desk.asked(), [("speaker".into(), Want::Step(-5))]);
    desk.wait(200);
    assert_eq!(desk.level(SPEAKER), Some(80));
    desk.keys("alt-t shift-up");
    assert_eq!(desk.asked(), [("speaker".into(), Want::Step(1))]);
    desk.wait(200).keys("enter alt-u").wait(500);
    assert_eq!(desk.asked(), [("speaker".into(), Want::Mute(true))]);
    desk.choose(MIC).keys("alt-q");
    assert_eq!(desk.says(), "The service gives no level for it");
    assert_eq!(desk.asked(), []);
}

#[test]
fn f5_reads_again_and_f1_shows_what_was_said() {
    let mut desk = Desk::open();
    desk.keys("f5");
    assert_eq!(desk.asked(), [(String::new(), Want::Read)]);
    assert_eq!(desk.says(), "Reading audio devices");
    desk.keys("f5");
    assert_eq!(desk.asked(), [], "it reads already");
    desk.wait(1400).keys("alt-w").wait(600).keys("f1");
    let tab = desk.look(|it| it.engine().view().open_tab);
    assert_eq!((desk.state(), tab), (PREFS, Some(MESSAGES)));
    let last = desk.look(|it| it.panel().notes.last().map(|it| it.text.clone()));
    assert_eq!(
        last.as_deref(),
        Some("Laptop microphone open · Burrow hears you")
    );
}

#[test]
fn on_a_low_screen_the_picture_is_small_and_the_hand_finds_its_way() {
    let mut desk = Desk::open();
    desk.cx().simulate_resize(size(px(1040.), px(656.)));
    desk.keys("right");
    let picture = desk.bounds("track-0").unwrap();
    let by = picture.size.height / px(kit::fan::HEIGHT);
    assert!(by > 0.6 && by < 0.9, "{by}");
    assert!(picture.bottom() < px(656. - 52.), "it ends above the tabs");
    let (from, to) = (desk.wave(85), desk.wave(40));
    let small = |(x, y): (f32, f32)| (x * by, y * by);
    desk.pull(LEVEL, small(from), small(to), true).wait(200);
    let level = desk.level(SPEAKER).unwrap();
    assert!((38..=42).contains(&level), "{level}");
    desk.press(PLAYS, small(seat(2, 1)));
    assert_eq!(desk.chosen(), "Tidewater");
}

// ---- At random ----

/// A small generator of numbers, good enough to pick a step.
struct Chance(u64);

impl Chance {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % limit
    }

    fn of<'a, T>(&mut self, list: &'a [T]) -> &'a T {
        &list[self.below(list.len())]
    }
}

const KEYS: &[&str] = &[
    "up",
    "down",
    "down",
    "left",
    "right",
    "right",
    "shift-up",
    "shift-down",
    "tab",
    "tab",
    "shift-tab",
    "enter",
    "enter",
    "enter",
    "escape",
    "escape",
    "space",
    "backspace",
    "home",
    "end",
    "1",
    "5",
    "0",
    "p",
    "b",
    "alt-a",
    "alt-b",
    "alt-e",
    "alt-e",
    "alt-k",
    "alt-l",
    "alt-n",
    "alt-o",
    "alt-q",
    "alt-r",
    "alt-t",
    "alt-t",
    "alt-u",
    "alt-w",
    "alt-enter",
    "ctrl-tab",
    "f1",
    "f5",
];

const PARTS: &[&str] = &[
    "row-1",
    "row-2",
    "row-3",
    "row-4",
    "row-5",
    "row-6",
    "row-7",
    "row-9",
    "button-3",
    "button-8",
    "button-9",
    "button-10",
    "button-11",
    "button-12",
    "button-13",
    "tab-0",
    "tab-1",
    "tab-2",
    "switch-Command(1)",
    "switch-Field(3, Whole)",
    "switch-Field(4, Whole)",
    "switch-Field(8, Whole)",
    "search",
];

/// What a daemon can say of itself.
fn news(chance: &mut Chance, desk: &mut Desk) {
    const DEVICES: [&str; 5] = ["speaker", "buds", "ears", "wired", "monitor"];
    const PROGRAMS: [&str; 5] = ["burrow", "tidewater", "cards", "skiff", "notices"];
    let (device, program) = (*chance.of(&DEVICES), *chance.of(&PROGRAMS));
    let (what, other) = (chance.below(13), chance.below(130) as i64);
    println!("  news {what} {device} {program} {other}");
    let has = |desk: &Desk, key: &str| {
        let daemon = desk.daemon.borrow();
        let mut things = daemon.things.iter();
        things.any(|it| string(&it.key) == key && !it.empty)
    };
    let (here, runs) = (has(desk, device), has(desk, program));
    match what {
        0 => {
            desk.tell(&News::Down);
        }
        1 => {
            desk.change(|_| {});
        }
        2 | 3 => {
            desk.change(|it| match here {
                true => it.goes(device),
                false => it.comes(device),
            });
        }
        4 | 5 => {
            desk.change(|it| match runs {
                true => it.ends(program),
                false => it.plays(program),
            });
        }
        6 if here => {
            desk.change(|it| {
                it.output = Some(device.into());
                it.changed();
            });
        }
        7 if here => {
            desk.change(|it| it.of(device).level = (other % 7 != 0).then_some(other - 5));
        }
        8 if here => {
            desk.change(|it| it.of(device).muted = Some(other % 2 == 0));
        }
        9 if runs => {
            desk.change(|it| match other % 6 {
                0 => it.listens(program),
                1 => it.of(program).paused ^= true,
                2 => it.of(program).muted = Some(true),
                // Without a name nothing on the page looks different. Or it is called as
                // something of the panel is.
                3 => {
                    let names = ["", "Programs", "Sound", "Follows"];
                    it.of(program).name = letters(names[other as usize % 4]);
                }
                4 => {
                    // It may only listen from now on, or only play.
                    let one = it.of(program);
                    (one.plays, one.listens) = (one.listens, one.plays);
                    it.changed();
                }
                _ => {
                    // The output need not be here.
                    it.of(program).goal = Some(Goal {
                        key: letters(device),
                        name: letters(if other % 4 == 0 { MONITOR } else { device }),
                    });
                    it.changed();
                }
            });
        }
        10 if has(desk, "mic") => {
            desk.change(|it| it.of("mic").muted = Some(other % 2 == 0));
        }
        11 => {
            let whole = other % 5 != 0;
            desk.change(|it| it.whole = whole);
        }
        _ => {
            desk.daemon.borrow_mut().reply = match other % 6 {
                0 => None,
                1 => Some(Reply::Refused),
                2 => Some(Reply::Unknown),
                _ => Some(Reply::Done),
            };
        }
    }
}

/// Something happens to the very thing that is in the hand, or to its page.
fn strikes(chance: &mut Chance, desk: &mut Desk) {
    let [page, hand] = desk.look(|it| {
        let model = &it.panel().model;
        let key = |id| model.thing(id).map(|it| string(&it.told.key));
        [model.chosen, model.look].map(|it| it.and_then(key))
    });
    let (Some(page), what) = (page, chance.below(5)) else {
        return;
    };
    let one = hand.unwrap_or_else(|| page.clone());
    println!("  strikes {what} {page} {one}");
    let is_program = |it: &Pretend| {
        it.things
            .iter()
            .any(|it| it.plays && it.key == letters(&one))
    };
    desk.change(|it| match what {
        0 => it.goes(&page),
        1 if is_program(it) => it.ends(&one),
        // It only listens from now on.
        2 if is_program(it) => {
            (it.of(&one).plays, it.of(&one).listens) = (false, true);
            it.changed();
        }
        3 => it.reply = Some(Reply::Refused),
        _ => it.of(&page).level = Some(40),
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
        let mut desk = match round % 3 {
            0 => Desk::before(crowd()),
            _ => Desk::open(),
        };
        println!("round {round}");
        if round % 4 == 1 {
            // Nobody has a name.
            desk.change(|it| {
                let programs = it.things.iter_mut().filter(|it| it.kind == Kind::Program);
                programs.for_each(|it| it.name = letters(""));
            });
        }
        if round % 4 == 2 {
            // Everybody has the same.
            desk.change(|it| {
                let things = it.things.iter_mut();
                things.for_each(|it| it.name = letters("Plover"));
            });
        }
        if round % 4 == 3 {
            // They are called as the parts of the panel are.
            desk.change(|it| {
                let names = ["Outputs", "Microphones", "Programs", "Sound", "Microphone"];
                let things = it.things.iter_mut().zip(names.into_iter().cycle());
                things.for_each(|(it, name)| it.name = letters(name));
            });
        }
        for _ in 0..60 {
            match chance.below(20) {
                0..=10 => {
                    let key = *chance.of(KEYS);
                    println!("  {key}");
                    desk.keys(key);
                }
                11 | 12 => {
                    let by = *chance.of(&[60, 300, 700, 1200, 5000, 11_000]);
                    println!("  wait {by}");
                    desk.wait(by);
                    if desk.open_field() == Some(LEVEL) {
                        println!("  and down");
                        desk.keys("down");
                    }
                }
                13 | 14 => news(&mut chance, &mut desk),
                15 | 16 => {
                    let field = *chance.of(&[LEVEL, PLAYS, PLAYS, ROUTE]);
                    if desk.bounds(&format!("track-{}", field.0)).is_none() {
                        continue;
                    }
                    let mut spot = |x, y| (chance.below(x) as f32, chance.below(y) as f32);
                    let (mut from, to) = (spot(170, 468), spot(420, 578));
                    let seats = desk.look(|it| it.panel().window().1.shown);
                    if field != LEVEL && seats > 0 && chance.below(4) > 0 {
                        from = seat(seats, chance.below(seats));
                    }
                    let still = chance.below(3) == 0;
                    let to = if still { from } else { to };
                    println!("  pull {field:?} {from:?} to {to:?}");
                    desk.pull(field, from, to, false);
                    // Onto the output, where letting go would send a program.
                    let picture = desk.bounds(&format!("track-{}", field.0)).unwrap();
                    let left = picture::places(picture::About::Output)[1].1[0];
                    let tile = picture::heart(picture::About::Output) - left;
                    let tile = picture.origin + point(px(tile), px(from.1));
                    let over = field == PLAYS && chance.below(4) > 0;
                    if over {
                        desk.drags((tile.x.into(), tile.y.into()));
                    }
                    // Meanwhile anything can happen.
                    for _ in 0..chance.below(4) {
                        desk.asked();
                        match chance.below(8) {
                            0 => news(&mut chance, &mut desk),
                            1 | 2 | 6 | 7 => strikes(&mut chance, &mut desk),
                            3 => {
                                let by = *chance.of(&[60, 300, 1200, 5000]);
                                println!("  wait {by}");
                                desk.wait(by);
                            }
                            4 => {
                                let key = *chance.of(KEYS);
                                println!("  {key}");
                                desk.keys(key);
                                desk.asked();
                            }
                            _ => {}
                        }
                        let sent = |(_, want): &(String, Want)| matches!(want, Want::Send(_));
                        assert!(!desk.asked().iter().any(sent), "the hand still holds it");
                        if !over || chance.below(3) == 0 {
                            let to = (chance.below(1040) as f32, chance.below(815) as f32);
                            println!("  on to {to:?}");
                            desk.drags(to);
                        }
                    }
                    println!("  let go");
                    desk.drops((chance.below(1040) as f32, chance.below(815) as f32));
                }
                _ => {
                    let part = *chance.of(PARTS);
                    if desk.bounds(part).is_some() {
                        println!("  {part}");
                        desk.click(part);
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
