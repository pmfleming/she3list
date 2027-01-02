//! The panel in a GPUI window, worked with real keys, a real pointer and GPUI's
//! clock, in front of the made-up daemon. After every step [`Desk::check`] looks
//! whether the record, the engine and the screen say the same, and [`play`] works the
//! panel at random.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use frame::PanelView;
use frame::unsaid::{nothing_unsaid, watch};
use gpui::{
    AnyWindowHandle, Bounds, Entity, Keystroke, Modifiers, MouseButton, Pixels, TestAppContext,
    VisualTestContext, point, px, size,
};
use kit_core::core::engine::Focus;
use kit_core::core::ids::{FieldId, TabId};
use kit_core::desk::words::{letters, sentence, string};
use time_weather_core::model::Tab;
use time_weather_core::seam::{Ask, News, Want};
use time_weather_core::shift::Typed;

#[path = "../../../kit/tests/tree/mod.rs"]
mod tree;

use crate::ids::*;
use crate::panel::TimeWeather;
use crate::pretend::{MORNING, Pretend};
use crate::source::Source;
use crate::{Instead, ground};

/// The made-up daemon, and a list of what it was asked.
struct Watched {
    daemon: Rc<RefCell<Pretend>>,
    asked: Rc<RefCell<Vec<Want>>>,
}

impl Source for Watched {
    fn ask(&mut self, now: u64, ask: Ask) {
        self.asked.borrow_mut().push(ask.want.clone());
        self.daemon.borrow_mut().ask(now, ask);
    }
    fn utc(&self, now: u64) -> i64 {
        self.daemon.borrow().utc(now)
    }
    fn due(&self) -> Option<u64> {
        self.daemon.borrow().due()
    }
    fn pass(&mut self, now: u64) -> Vec<News> {
        self.daemon.borrow_mut().pass(now)
    }
}

struct Desk {
    app: TestAppContext,
    window: AnyWindowHandle,
    view: Entity<PanelView<TimeWeather>>,
    daemon: Rc<RefCell<Pretend>>,
    asked: Rc<RefCell<Vec<Want>>>,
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
    /// The panel on an ordinary morning.
    fn open() -> Self {
        Self::with(|_| {})
    }

    /// The same, with a daemon that knows something else.
    fn with(change: impl FnOnce(&mut Pretend)) -> Self {
        let mut daemon = Pretend::morning();
        change(&mut daemon);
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
            let mut view = crate::time_weather(source, Instead::new(), cx);
            crate::tell(&mut view, &told, cx);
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
        };
        desk.wait(1);
        desk
    }

    fn cx(&mut self) -> VisualTestContext {
        VisualTestContext::from_window(self.window, &self.app)
    }

    /// Reads something of the view.
    fn look<T>(&self, look: impl FnOnce(&PanelView<TimeWeather>) -> T) -> T {
        self.app.read(|cx| look(self.view.read(cx)))
    }

    /// Keys, with spaces between them.
    fn keys(&mut self, keys: &str) -> &mut Self {
        for key in keys.split(' ') {
            let mut stroke = Keystroke::parse(key.to_owned().leak()).unwrap();
            if stroke.modifiers == Modifiers::default() && stroke.key.len() == 1 {
                stroke.key_char = Some(stroke.key.clone());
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
    fn tell(&mut self, news: &News) -> &mut Self {
        let view = self.view.clone();
        (self.app).update(|cx| view.update(cx, |view, cx| crate::tell(view, news, cx)));
        self.app.run_until_parked();
        self.check("news");
        self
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

    /// The daemon changes its mind and says so.
    fn change(&mut self, change: impl FnOnce(&mut Pretend)) -> &mut Self {
        change(&mut self.daemon.borrow_mut());
        let told = self.daemon.borrow().told();
        self.tell(&told)
    }

    /// The pointer goes to a place of the picture on the page, in its own pixels.
    fn point(&mut self, to: (f32, f32), held: bool) -> &mut Self {
        let id = if self.tab() == Some(TIME) {
            CLOCK
        } else {
            HOURS
        };
        let picture = self.bounds(&format!("track-{}", id.0));
        let at = picture.expect("the picture is drawn").origin + point(px(to.0), px(to.1));
        let button = held.then_some(MouseButton::Left);
        (self.cx()).simulate_mouse_move(at, button, Modifiers::default());
        self.app.run_until_parked();
        self.check("pointing");
        self
    }

    /// Takes the picture at one place, goes to another, and lets go if that is wanted.
    fn pull(&mut self, from: (f32, f32), to: (f32, f32), lets_go: bool) -> &mut Self {
        let id = if self.tab() == Some(TIME) {
            CLOCK
        } else {
            HOURS
        };
        let picture = self.bounds(&format!("track-{}", id.0));
        let origin = picture.expect("the picture is drawn").origin;
        let at = |(x, y): (f32, f32)| origin + point(px(x), px(y));
        let half = ((from.0 + to.0) / 2., (from.1 + to.1) / 2.);
        let (left, none) = (MouseButton::Left, Modifiers::default());
        self.cx().simulate_mouse_move(at(from), None, none);
        self.cx().simulate_mouse_down(at(from), left, none);
        if from != to {
            self.cx().simulate_mouse_move(at(half), left, none);
            self.cx().simulate_mouse_move(at(to), left, none);
        }
        self.app.run_until_parked();
        self.check("pulling");
        if lets_go {
            self.cx().simulate_mouse_up(at(to), left, none);
            self.app.run_until_parked();
            self.check("letting go");
        }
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

    fn state(&self) -> kit_core::core::ids::StateId {
        self.look(|it| it.engine().state())
    }

    fn tab(&self) -> Option<TabId> {
        self.look(|it| it.engine().view().open_tab)
    }

    /// The names in the rows that are shown.
    fn rows(&self) -> Vec<String> {
        self.look(|it| {
            let model = &it.panel().model;
            let shown = it.engine().view().rows.iter().filter(|row| !row.hidden);
            shown
                .map(|row| {
                    let mut cities = model.cities.iter().chain(&model.found);
                    let city = cities.find(|it| it.id.0 == row.id.0);
                    string(&city.expect("every row is a city").told.name)
                })
                .collect()
        })
    }

    /// Whose page it is.
    fn chosen(&self) -> String {
        self.look(|it| {
            let city = it.panel().model.this();
            city.map_or_else(String::new, |it| string(&it.told.name))
        })
    }

    /// What the page shows instead of now: so many minutes after the morning began.
    fn moved(&self) -> Option<i64> {
        self.look(|it| it.panel().model.shown().at.map(|at| at - MORNING))
    }

    /// The day the page shows, counted from today.
    fn day(&self) -> Option<i64> {
        let today = MORNING.div_euclid(1440);
        self.look(|it| it.panel().model.shown().day.map(|day| day - today))
    }

    /// The picture is open.
    fn is_open(&self) -> bool {
        self.look(|it| it.panel().model.before.is_some())
    }

    /// What was asked since the last look.
    fn asked(&self) -> Vec<Want> {
        self.asked.borrow_mut().drain(..).collect()
    }

    /// The record, the engine and the screen say the same, what sleeps says why, and what is
    /// told is what was put on.
    fn check(&mut self, step: &str) {
        nothing_unsaid(&format!("after {step}"));
        let apart = tree::apart(&mut self.cx());
        assert!(apart.is_empty(), "after {step}: {}", apart.join("\n"));
        let wrong = self.look(|it| {
            let (engine, panel) = (it.engine(), it.panel());
            let model = &panel.model;
            let mut wrong = Vec::new();
            let state = engine.state();
            let over = [PREFS, NOTHING, REMOVE].contains(&state);
            if !over && state != panel.home() {
                wrong.push(format!("state {state:?} is not {:?}", panel.home()));
            }
            if [NOTHING, REMOVE].contains(&state) && panel.home() != MAIN {
                wrong.push(format!("{state:?} without any city"));
            }
            if state == NOTHING && engine.view().rows.iter().any(|row| !row.hidden) {
                wrong.push("nothing is found, and there are rows".into());
            }
            let chosen = model.chosen.map(|it| it.0);
            if state == MAIN && engine.selected().map(|it| it.0) != chosen {
                wrong.push(format!("{:?} is chosen, not {chosen:?}", engine.selected()));
            }
            if state != NOTHING && panel.home() == MAIN {
                let all = model.cities.iter().chain(&model.found);
                let known: Vec<_> = all.map(|it| it.id.0).collect();
                let mut rows: Vec<_> = engine.view().rows.iter().map(|it| it.id.0).collect();
                rows.sort_by_key(|id| known.iter().position(|it| it == id));
                if rows != known {
                    wrong.push(format!("the rows are {rows:?}, not {known:?}"));
                }
            }
            if state == MAIN {
                let tab = if model.tab == Tab::Time {
                    TIME
                } else {
                    WEATHER
                };
                if engine.view().open_tab != Some(tab) {
                    wrong.push(format!("tab {:?}, not {tab:?}", engine.view().open_tab));
                }
            }
            let pictures = [CLOCK, HOURS];
            let edits = engine.edit().is_some()
                && engine.focus() == Focus::Field
                && engine
                    .marked()
                    .is_some_and(|field| pictures.contains(&field.id));
            // Behind the settings and the question it waits.
            if edits != model.before.is_some() && !over {
                let before = model.before.is_some();
                wrong.push(format!("the engine edits: {edits}, the record: {before}"));
            }
            if model.typed != Typed::nothing() && model.before.is_none() {
                wrong.push("digits that belong to nothing".into());
            }
            wrong
        });
        assert!(wrong.is_empty(), "after {step}: {}", wrong.join("; "));
        let says = self.says();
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

/// The rows of the made-up cities have these numbers.
const LISBON: &str = "row-1";
const BERLIN: &str = "row-2";
const TOKYO: &str = "row-5";
/// 15:00 in Lisbon.
const THREE: i64 = 15 * 60 - 432;

#[test]
fn it_opens_as_a_list_with_where_the_owner_is_on_top() {
    let desk = Desk::open();
    let names = ["Lisbon", "Berlin", "Mexico City", "Seoul", "Tokyo"];
    assert_eq!(desk.rows(), names);
    assert!(desk.is_folded());
    assert_eq!(
        (desk.focus(), desk.chosen().as_str()),
        (Focus::List, "Lisbon")
    );
    assert_eq!(desk.says(), "Sunrise in 38 min");
    assert_eq!(desk.asked(), [], "opening asks for nothing");
}

#[test]
fn enter_opens_the_page_then_the_picture_and_then_keeps_the_time() {
    let mut desk = Desk::open();
    desk.keys("enter");
    assert!(!desk.is_folded() && !desk.is_open());
    desk.keys("enter");
    assert!(desk.is_open());
    assert_eq!(desk.moved(), None, "nothing has moved yet");
    desk.keys("1 5 0 0");
    assert_eq!(desk.moved(), Some(THREE));
    desk.keys("enter");
    assert!(!desk.is_open());
    assert_eq!(desk.moved(), Some(THREE));
    assert_eq!(desk.says(), "15:00 in Lisbon, in 7 h 48");
    assert_eq!(desk.asked(), [], "the daemon has no part in it");
}

#[test]
fn escape_gives_back_what_was_there_before() {
    let mut desk = Desk::open();
    desk.keys("alt-t 1 5 0 0 escape");
    assert_eq!((desk.is_open(), desk.moved()), (false, None));
    desk.keys("alt-t 1 5 0 0 enter alt-t right right");
    assert_eq!(desk.moved(), Some(THREE + 30));
    desk.keys("escape");
    assert_eq!(desk.moved(), Some(THREE));
    // In the list Escape lets the moved time go before it does anything else.
    desk.keys("escape");
    assert_eq!((desk.moved(), desk.focus()), (Some(THREE), Focus::List));
    desk.keys("escape");
    assert_eq!((desk.moved(), desk.is_folded()), (None, false));
}

/// The line at the bottom calls the picture what its tab is called, and a screen reader is
/// told of it by a name that the tab does not have.
#[test]
fn a_time_that_is_left_open_is_said_to_be_unchanged() {
    let mut desk = Desk::open();
    desk.keys("alt-t 1 5 0 0 f7");
    assert_eq!(
        (desk.tab(), desk.says().as_str()),
        (Some(WEATHER), "Time unchanged")
    );
    let mut desk = Desk::open();
    desk.keys("alt-t 1 5 0 0").click(BERLIN);
    assert_eq!(desk.says(), "Time unchanged");
    let things = tree::things(&tree::tree(&mut desk.cx()));
    let called = |name| {
        let same = things.iter().filter(|it| tree::said(it, "label") == name);
        let roles = same.map(|it| tree::said(it, "role"));
        roles.collect::<Vec<_>>()
    };
    assert_eq!(called("Time"), ["Tab"]);
    assert_eq!(called("Time there"), ["Image"]);
}

#[test]
fn arrows_move_by_quarters_and_by_hours() {
    let mut desk = Desk::open();
    desk.keys("alt-t right");
    assert_eq!(desk.moved(), Some(3), "the next quarter is 07:15");
    desk.keys("right shift-right");
    assert_eq!(desk.moved(), Some(48), "the next whole hour is 08:00");
    desk.keys("up down left");
    assert_eq!(desk.moved(), Some(48 - 15));
    desk.keys("home");
    assert_eq!(desk.moved(), None);
    desk.keys("end");
    assert_eq!(desk.moved(), Some(24 * 60 - 1));
}

/// The engine hears of a moved time before the panel draws over what is open. Else it
/// would take the panel's own drawing for news, and what was typed for what was there.
#[test]
fn a_moved_time_is_a_change_to_the_engine() {
    let mut desk = Desk::open();
    desk.keys("enter enter");
    for keys in ["1 5 0 0", "up"] {
        desk.keys(keys);
        assert!(desk.look(|it| it.engine().is_changed()), "after {keys}");
    }
}

/// The field with the marker, and whether it is open.
fn marked(desk: &Desk) -> (Option<FieldId>, bool) {
    desk.look(|it| (it.engine().field_id(), it.engine().edit().is_some()))
}

/// `time.move.enter`: Tab and Shift Tab leave a picture at the time that it was moved to, as
/// Enter does. It is the only field of its tab, so the marker comes round to it.
#[test]
fn tab_keeps_the_time_a_picture_was_moved_to() {
    for (way, moves, picture) in [
        ("alt-t", "1 5 0 0", CLOCK),
        ("right f7 alt-t", "right right", HOURS),
        ("right f7 alt-t", "down right", HOURS),
    ] {
        let left = |key: &str| {
            let mut desk = Desk::open();
            desk.keys(way);
            assert_eq!(marked(&desk), (Some(picture), true), "{way}");
            desk.keys(moves).keys(key);
            let kept = (desk.moved(), desk.day());
            assert_eq!(marked(&desk), (Some(picture), false), "{picture:?}, {key}");
            (kept, desk.says(), desk.asked())
        };
        let kept = left("enter");
        assert_ne!(kept.0, (None, None), "{picture:?}");
        assert_eq!((left("tab"), left("shift-tab")), (kept.clone(), kept));
        assert_eq!(left("escape").0, (None, None), "{picture:?}");
    }
}

/// Tab past a picture that nobody has moved leaves it as it was: at now, or at the time that
/// was kept before.
#[test]
fn tab_past_a_picture_that_was_not_moved_changes_nothing() {
    for way in ["alt-t", "right f7 alt-t"] {
        for key in ["tab", "shift-tab"] {
            let mut desk = Desk::open();
            desk.keys(way).keys(key);
            assert_eq!((desk.moved(), desk.day()), (None, None), "{way}, {key}");
            desk.keys(way).keys("right enter");
            let kept = desk.moved();
            assert!(kept.is_some() && !desk.is_open());
            desk.keys("alt-t").keys(key);
            assert_eq!((desk.moved(), desk.is_open()), (kept, false));
            assert_eq!(desk.asked(), []);
        }
    }
}

/// Digits that are no time are not kept by Tab either: the picture stays open, and they can
/// be typed again. Escape gives back what was there before.
#[test]
fn tab_stays_at_a_time_that_there_is_not() {
    for key in ["enter", "tab", "shift-tab"] {
        let mut desk = Desk::open();
        desk.keys("alt-t 1 5 0 0 enter alt-t 1 2 7 5").keys(key);
        assert_eq!(marked(&desk), (Some(CLOCK), true), "{key}");
        desk.keys("escape");
        assert_eq!((desk.is_open(), desk.moved()), (false, Some(THREE)));
    }
}

#[test]
fn a_time_that_there_is_not_is_no_time() {
    let mut desk = Desk::open();
    desk.keys("alt-t 1 2 7 5 enter");
    assert!(desk.is_open(), "the digits can be typed again");
    desk.keys("1 2 1 5 enter");
    assert_eq!(
        (desk.is_open(), desk.moved()),
        (false, Some(12 * 60 + 15 - 432))
    );
}

#[test]
fn a_moved_time_is_the_same_moment_for_another_city_and_on_the_other_tab() {
    let mut desk = Desk::open();
    desk.keys("alt-t 1 5 0 0 enter").click(TOKYO);
    assert_eq!(desk.chosen(), "Tokyo");
    assert_eq!(desk.moved(), Some(THREE));
    desk.keys("right f7");
    assert_eq!((desk.tab(), desk.moved()), (Some(WEATHER), Some(THREE)));
    desk.keys("alt-n");
    assert_eq!(desk.moved(), None);
    desk.keys("alt-n");
    assert_eq!(desk.says(), "This is now");
}

#[test]
fn a_moved_time_ends_when_it_is_reached() {
    let mut desk = Desk::open();
    desk.keys("alt-t right enter");
    assert_eq!(desk.moved(), Some(3));
    desk.wait(170_000);
    assert_eq!(desk.moved(), Some(3));
    desk.wait(12_000);
    assert_eq!(desk.moved(), None);
}

#[test]
fn the_panel_wakes_with_the_minute() {
    let mut desk = Desk::open();
    desk.wait(59_000);
    assert_eq!(desk.says(), "Sunrise in 38 min");
    desk.wait(1100);
    assert_eq!(desk.says(), "Sunrise in 37 min");
}

#[test]
fn the_hand_pulls_the_day_and_lets_it_go() {
    let mut desk = Desk::open();
    desk.keys("right");
    let sky = (300., 470.);
    desk.pull(sky, (200., 470.), false);
    let moved = desk.moved().expect("the wave has moved");
    assert!((200..=260).contains(&moved), "{moved}");
    desk.pull(sky, sky, true);
    assert_eq!(desk.moved(), None, "let go, it is now again");
    assert!(!desk.is_open());
    // The time cannot go back.
    desk.pull(sky, (420., 470.), false);
    assert_eq!(desk.moved(), None);
}

#[test]
fn a_press_on_a_city_in_the_picture_chooses_it() {
    let mut desk = Desk::open();
    desk.keys("right");
    let tokyo = desk.look(|it| {
        let model = &it.panel().model;
        (0..554)
            .flat_map(|x| (160..500).map(move |y| (x as f32, y as f32)))
            .find(|at| it.panel().memory.city(*at) == model.cities.last().map(|it| it.id.0))
    });
    let tokyo = tokyo.expect("its name can be pressed");
    desk.point(tokyo, false);
    assert!(desk.says().starts_with("Tokyo"), "{}", desk.says());
    desk.pull(tokyo, tokyo, true);
    assert_eq!(desk.chosen(), "Tokyo");
    assert_eq!((desk.moved(), desk.is_open()), (None, false));
}

#[test]
fn the_pointer_shows_an_hour_and_a_press_holds_it() {
    let mut desk = Desk::open();
    desk.keys("right f7").point((200., 240.), false);
    let shown = desk.moved().expect("the pointer is over an hour");
    assert_eq!((shown + 432) % 60, 0, "a whole hour");
    assert!(desk.look(|it| it.panel().model.shift.is_now()));
    desk.point((200., 60.), false);
    assert_eq!(
        desk.moved(),
        None,
        "over the large number it is over no hour"
    );
    desk.pull((200., 240.), (200., 240.), true)
        .point((200., 60.), false);
    assert_eq!(desk.moved(), Some(shown));
    // The third day.
    desk.pull((180., 520.), (180., 520.), true)
        .point((200., 60.), false);
    assert_eq!((desk.moved(), desk.day()), (Some(shown), Some(2)));
    desk.keys("ctrl-tab");
    assert_eq!(
        (desk.tab(), desk.day()),
        (Some(TIME), None),
        "it knows no held day"
    );
}

#[test]
fn a_place_is_found_looked_at_and_saved() {
    let mut desk = Desk::open();
    desk.keys("t");
    assert_eq!(desk.asked(), [], "one letter is too few");
    desk.keys("o").wait(600);
    assert_eq!(desk.asked(), [Want::Search(letters("to"))]);
    assert!(desk.says().contains("looking"), "{}", desk.says());
    desk.wait(800);
    assert_eq!(desk.rows(), ["Tokyo", "Toronto", "Toulouse"]);
    desk.keys("down down");
    assert_eq!(desk.chosen(), "Toronto");
    assert_eq!(desk.asked(), [], "looking at it does not save it");
    desk.keys("alt-a");
    assert_eq!(desk.asked(), [Want::Save]);
    assert_eq!(desk.says(), "Saving Toronto");
    desk.wait(900);
    assert_eq!(desk.says(), "Toronto saved");
    assert_eq!(desk.chosen(), "Toronto");
    desk.keys("up up escape").wait(1000);
    assert_eq!(desk.rows().len(), 6);
    assert_eq!(desk.chosen(), "Toronto", "it stays the chosen one");
}

#[test]
fn enter_goes_from_the_search_to_the_found_city_and_saves_it_only_then() {
    let mut desk = Desk::open();
    desk.keys("right t o r o n t o").wait(1500);
    desk.asked();
    assert_eq!(
        (desk.focus(), desk.chosen().as_str()),
        (Focus::Search, "Toronto")
    );
    desk.keys("enter");
    assert_eq!(desk.asked(), [], "the first Enter only chooses");
    assert_eq!(desk.focus(), Focus::List);
    desk.keys("enter");
    assert_eq!(desk.asked(), [Want::Save]);
}

#[test]
fn the_plus_on_a_row_saves_that_city() {
    let mut desk = Desk::open();
    desk.keys("t o").wait(1500);
    desk.asked();
    let toulouse = desk.look(|it| it.panel().model.found[1].id.0);
    desk.click(&format!("adds-{toulouse}"));
    assert_eq!(desk.asked(), [Want::Save]);
    assert_eq!(desk.says(), "Saving Toulouse");
}

#[test]
fn a_search_that_finds_nothing_says_so_and_enter_clears_it() {
    let mut desk = Desk::open();
    desk.keys("right x q z").wait(1500);
    assert_eq!(desk.state(), NOTHING);
    assert_eq!(desk.says(), "Nothing found for xqz");
    desk.keys("enter");
    assert_eq!((desk.state(), desk.rows().len()), (MAIN, 5));
    assert_eq!(desk.chosen(), "Lisbon");
}

#[test]
fn a_city_is_removed_after_a_question() {
    let mut desk = Desk::open();
    desk.click(TOKYO).keys("right alt-d");
    assert_eq!(desk.state(), REMOVE);
    desk.keys("escape");
    assert_eq!((desk.state(), desk.asked()), (MAIN, Vec::new()));
    desk.keys("alt-d enter");
    assert_eq!(desk.asked(), [Want::Remove]);
    assert_eq!(desk.rows().len(), 5, "it is there until the daemon says so");
    desk.wait(900);
    assert_eq!(desk.says(), "Tokyo removed");
    assert_eq!(desk.rows(), ["Lisbon", "Berlin", "Mexico City", "Seoul"]);
    desk.click(BERLIN).keys("alt-d");
    assert_eq!(desk.state(), MAIN);
    assert_eq!(desk.says(), "Home cannot be removed");
    assert_eq!(desk.asked(), []);
}

#[test]
fn a_question_about_a_city_that_goes_by_itself_goes_too() {
    let mut desk = Desk::open();
    desk.click(TOKYO).keys("right alt-d");
    assert_eq!(desk.state(), REMOVE);
    desk.change(|daemon| daemon.cities.retain(|it| it.key != letters("tokyo")));
    assert_eq!(desk.state(), MAIN);
    desk.keys("enter");
    assert_eq!(desk.asked(), []);
}

#[test]
fn the_owners_place_is_set_by_hand_and_found_by_itself_again() {
    let mut desk = Desk::open();
    desk.click(BERLIN).keys("alt-c");
    assert_eq!(
        desk.asked(),
        [],
        "from the narrow list a letter first shows its page"
    );
    assert_eq!(desk.says(), "Set Berlin as my place · clock follows: Alt C");
    desk.keys("alt-c");
    assert_eq!(desk.asked(), [Want::Here]);
    assert_eq!(desk.says(), "Setting Berlin as your place");
    assert_eq!(
        desk.rows()[0],
        "Lisbon",
        "nothing changes before it is told"
    );
    desk.wait(1400);
    assert_eq!(desk.says(), "You are in Berlin · set by hand");
    assert_eq!(desk.rows()[0], "Berlin");
    desk.keys("alt-w");
    assert_eq!(desk.asked(), [Want::Find]);
    desk.wait(1400);
    assert_eq!(desk.says(), "You are in Lisbon · found by itself");
    assert_eq!(desk.rows()[..2], ["Lisbon", "Berlin"]);
}

#[test]
fn f5_reads_again() {
    let mut desk = Desk::open();
    desk.keys("f5");
    assert_eq!(desk.asked(), [Want::Read]);
    assert_eq!(desk.says(), "Reading the forecasts");
    desk.wait(1300);
    assert_eq!(desk.says(), "Forecasts read");
}

#[test]
fn an_open_picture_waits_behind_the_settings() {
    let mut desk = Desk::open();
    desk.keys("alt-t 1 5 0 0 alt-enter");
    assert_eq!(desk.state(), PREFS);
    desk.keys("escape");
    assert_eq!((desk.is_open(), desk.moved()), (true, Some(THREE)));
    desk.keys("escape");
    assert_eq!((desk.is_open(), desk.moved()), (false, None));
}

#[test]
fn a_city_with_another_place_in_the_list_keeps_the_picture_open() {
    let mut desk = Desk::open();
    desk.keys("alt-t 1 5 0 0");
    // A new city above it is a new drawing.
    desk.change(|daemon| daemon.add("prague"));
    assert_eq!(desk.rows().len(), 6);
    assert_eq!((desk.is_open(), desk.moved()), (true, Some(THREE)));
}

#[test]
fn on_a_low_screen_the_picture_is_small_and_the_hand_finds_its_way() {
    let mut far = Desk::open();
    far.keys("right").pull((300., 470.), (200., 470.), false);
    let mut desk = Desk::open();
    desk.cx().simulate_resize(size(px(1040.), px(656.)));
    desk.keys("right");
    let picture = desk.bounds("track-0").unwrap();
    let by = picture.size.height / px(ground::HEIGHT);
    assert!(by > 0.6 && by < 0.9, "{by}");
    assert!(picture.bottom() < px(656. - 52.), "it ends above the tabs");
    desk.pull((300. * by, 470. * by), (200. * by, 470. * by), false);
    let (large, small) = (far.moved().unwrap(), desk.moved().unwrap());
    assert!((large - small).abs() <= 5, "{large} and {small}");
}

#[test]
fn the_service_goes_away_and_comes_back() {
    let mut desk = Desk::open();
    let told = desk.daemon.borrow().told();
    desk.keys("right alt-t").tell(&News::Down);
    assert_eq!((desk.state(), desk.rows().len()), (DOWN, 0));
    assert_eq!(desk.says(), "The time service does not answer");
    desk.keys("alt-t alt-n alt-c alt-d 1 escape down");
    assert_eq!(desk.asked(), []);
    desk.tell(&told);
    assert_eq!((desk.state(), desk.rows().len()), (MAIN, 5));
}

#[test]
fn a_search_goes_on_when_the_service_is_back() {
    let mut desk = Desk::open();
    let told = desk.daemon.borrow().told();
    desk.keys("t o").tell(&News::Down).wait(2000);
    assert_eq!((desk.state(), desk.asked()), (DOWN, vec![]));
    desk.tell(&told).wait(2000);
    assert_eq!(desk.asked(), [Want::Search(letters("to"))]);
    assert_eq!(desk.rows(), ["Tokyo", "Toronto", "Toulouse"]);
}

#[test]
fn a_clock_that_changes_shows_no_time_afterwards() {
    let mut desk = Desk::with(|daemon| {
        for key in ["lisbon", "berlin"] {
            let clock = daemon.of(key).clock.as_mut().unwrap();
            clock.until = Some(MORNING + 60);
        }
    });
    desk.keys("alt-t end");
    assert_eq!(desk.moved(), Some(59), "not past the change");
    desk.keys("1 5 0 0");
    assert_ne!(desk.moved(), Some(THREE));
}

#[test]
fn letting_go_of_the_picture_outside_brings_the_time_back() {
    let mut desk = Desk::open();
    desk.keys("right")
        .pull((300., 470.), (200., ground::HEIGHT + 90.), false);
    assert_eq!(desk.moved(), None);
    assert!(desk.bounds(LISBON).is_some());
}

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
    "tab",
    "shift-tab",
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
    "t",
    "o",
    "alt-t",
    "alt-t",
    "alt-n",
    "alt-a",
    "alt-c",
    "alt-d",
    "alt-d",
    "alt-e",
    "alt-w",
    "alt-r",
    "alt-l",
    "alt-u",
    "alt-enter",
    "ctrl-tab",
    "f1",
    "f5",
    "f7",
    "f7",
    "shift-right",
];

const PARTS: &[&str] = &[
    "row-1",
    "row-2",
    "row-3",
    "row-5",
    "row-6",
    "row-7",
    "adds-6",
    "adds-7",
    "adds-8",
    "button-3",
    "button-7",
    "button-8",
    "button-9",
    "button-10",
    "button-11",
    "button-12",
    "tab-0",
    "tab-1",
    "switch-Command(1)",
    "switch-Field(2, Whole)",
    "search",
];

/// What a daemon can say of itself.
fn news(chance: &mut Chance, desk: &mut Desk) {
    let places = ["lisbon", "berlin", "tokyo", "prague"];
    let some = letters(chance.of(&places));
    let news = chance.below(9);
    println!("  news {news} {}", string(&some));
    match news {
        0 => {
            desk.tell(&News::Down);
        }
        1 | 2 => {
            desk.change(|_| {});
        }
        3 => {
            desk.change(|daemon| {
                let known = daemon.cities.iter().any(|it| it.key == some);
                if !known {
                    daemon.add(&string(&some));
                }
            });
        }
        4 => {
            desk.change(|daemon| {
                if daemon.place.here.as_ref() != Some(&some) {
                    daemon.cities.retain(|it| it.key != some);
                }
            });
        }
        5 => {
            desk.change(|daemon| {
                if daemon.cities.iter().any(|it| it.key == some) {
                    daemon.place.here = Some(some);
                }
            });
        }
        6 => {
            let known = desk.daemon.borrow().cities.iter().any(|it| it.key == some);
            desk.change(|daemon| {
                daemon.place.doubt = known.then_some(some);
                daemon.place.paused = !known;
            });
        }
        7 => {
            let minute = desk.look(|it| it.panel().model.minute());
            let until = minute + chance.below(300) as i64;
            desk.change(|daemon| {
                for city in &mut daemon.cities {
                    if city.key == some {
                        city.clock.as_mut().unwrap().until = Some(until);
                    }
                }
            });
        }
        _ => {
            let (off, mute) = (chance.below(3) == 0, chance.below(4) == 0);
            let mut daemon = desk.daemon.borrow_mut();
            (daemon.off, daemon.mute) = (off, mute);
        }
    }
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
        let mut desk = Desk::open();
        println!("round {round}");
        for _ in 0..60 {
            match chance.below(20) {
                0..=11 => {
                    let key = *chance.of(KEYS);
                    println!("  {key}");
                    desk.keys(key);
                }
                12 | 13 => {
                    let by = *chance.of(&[60, 300, 700, 1200, 5000, 61_000]);
                    println!("  wait {by}");
                    desk.wait(by);
                }
                14 => news(&mut chance, &mut desk),
                15 | 16 => {
                    let open = if desk.tab() == Some(TIME) {
                        "track-0"
                    } else {
                        "track-1"
                    };
                    if desk.bounds(open).is_none() {
                        continue;
                    }
                    let mut spot = || (chance.below(554) as f32, chance.below(700) as f32);
                    let (from, to) = (spot(), spot());
                    let from = (from.0, from.1.min(610.));
                    let still = chance.below(3) == 0;
                    let to = if still { from } else { to };
                    println!("  pull {from:?} to {to:?}");
                    desk.pull(from, to, true);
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
