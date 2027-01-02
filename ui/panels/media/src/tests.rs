//! The panel in a GPUI window, worked with real keys, a real pointer and GPUI's
//! clock, in front of the made-up daemon.
//!
//! `ui/frame/tests/parity` has shown that the frame does with any panel what the bare
//! engine does. What this panel adds is a record of its own, in `media-core`. So here
//! is checked that the record, the engine and the screen say the same: [`Desk::check`]
//! runs after every step, and [`chance`] plays at random.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use frame::PanelView;
use frame::unsaid::{nothing_unsaid, watch};
use frame::words::{Instead, Words};
use gpui::{
    AnyWindowHandle, Bounds, Entity, Keystroke, Modifiers, MouseButton, Pixels, TestAppContext,
    VisualTestContext, point, px, size,
};
use kit::picture::Picture;
use kit_core::core::engine::Focus;
use kit_core::core::field::Value;
use kit_core::core::ids::{FieldId, TabId};
use kit_core::desk::words::{sentence, string};
use media_core::seam::{Ask, Buttons, News, Rules, Want};
use media_core::show::OnBar;

#[path = "../../../kit/tests/tree/mod.rs"]
mod tree;

use crate::ids::*;
use crate::panel::Media;
use crate::pretend::{Pretend, Who};
use crate::source::Source;

/// The made-up daemon, and a list of what it was asked.
struct Watched {
    daemon: Pretend,
    asked: Rc<RefCell<Vec<Want>>>,
}

impl Source for Watched {
    fn ask(&mut self, now: u64, ask: Ask) {
        self.asked.borrow_mut().push(ask.want);
        self.daemon.ask(now, ask);
    }
    fn minute(&self, now: u64) -> u32 {
        self.daemon.minute(now)
    }
    fn picture(&self, name: &str) -> Option<Picture> {
        self.daemon.picture(name)
    }
    fn due(&self) -> Option<u64> {
        self.daemon.due()
    }
    fn pass(&mut self, now: u64) -> Vec<News> {
        self.daemon.pass(now)
    }
}

struct Desk {
    app: TestAppContext,
    window: AnyWindowHandle,
    view: Entity<PanelView<Media>>,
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
    /// The panel on an ordinary morning, with one more player.
    fn open(more: &[Who]) -> Self {
        let words = Words::new(Instead::new());
        let mut daemon = Pretend::morning(&words);
        daemon.add(&words, more);
        let told = daemon.told();
        let asked = Rc::<RefCell<Vec<Want>>>::default();
        let source = Box::new(Watched {
            daemon,
            asked: asked.clone(),
        });
        watch();
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            let mut view = crate::media(source, Instead::new(), cx);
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
            asked,
        };
        desk.wait(1);
        desk
    }

    fn cx(&mut self) -> VisualTestContext {
        VisualTestContext::from_window(self.window, &self.app)
    }

    /// Reads something of the view.
    fn look<T>(&self, look: impl FnOnce(&PanelView<Media>) -> T) -> T {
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
            place.origin + point(px(90.), place.size.height / 2.)
        } else {
            place.center()
        };
        self.cx().simulate_click(at, Modifiers::default());
        self.app.run_until_parked();
        self.check(selector);
        self
    }

    /// Takes the line of time at this share of its width and lets go at another, so
    /// far below it.
    fn pull(&mut self, from: f32, to: f32, below: f32) -> &mut Self {
        let line = self.bounds("seek-0").expect("the line is drawn");
        let at = |share: f32, below: f32| {
            let along = px(16.) + (line.size.width - px(32.)) * share;
            line.origin + point(along, px(22. + below))
        };
        let (left, none) = (MouseButton::Left, Modifiers::default());
        self.cx().simulate_mouse_move(at(from, 0.), None, none);
        self.cx().simulate_mouse_down(at(from, 0.), left, none);
        self.cx()
            .simulate_mouse_move(at((from + to) / 2., below / 2.), left, none);
        self.cx().simulate_mouse_move(at(to, below), left, none);
        self.app.run_until_parked();
        self.check("pulling");
        self.cx().simulate_mouse_up(at(to, below), left, none);
        self.app.run_until_parked();
        self.check("letting go");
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

    fn tab(&self) -> Option<TabId> {
        self.look(|it| it.engine().view().open_tab)
    }

    /// The titles of the rows that are shown.
    fn rows(&self) -> Vec<String> {
        self.look(|it| {
            let model = &it.panel().model;
            let shown = it.engine().view().rows.iter().filter(|row| !row.hidden);
            shown
                .map(|row| {
                    let mut players = model.players.iter();
                    let player = players.find(|it| it.id.0 == row.id.0);
                    string(&player.expect("every row is a player").title)
                })
                .collect()
        })
    }

    /// The second at which the mark stands.
    fn aim(&self) -> Option<u64> {
        self.look(|it| it.panel().model.aim.map(|aim| aim.to))
    }

    /// What was asked since the last look.
    fn asked(&self) -> Vec<Want> {
        self.asked.borrow_mut().drain(..).collect()
    }

    fn plays(&self, title: &str) -> bool {
        self.look(|it| {
            let mut players = it.panel().model.players.iter();
            players.any(|it| string(&it.title) == title && it.plays)
        })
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
            if state != PREFS && state != NOTHING && state != panel.home() {
                wrong.push(format!("state {state:?} is not {:?}", panel.home()));
            }
            let chosen = model.chosen.map(|it| it.0);
            if state == MAIN && engine.selected().map(|it| it.0) != chosen {
                wrong.push(format!("{:?} is chosen, not {chosen:?}", engine.selected()));
            }
            if state == MAIN && !model.searching {
                for row in &engine.view().rows {
                    let player = model.players.iter().find(|it| it.id.0 == row.id.0);
                    if player.is_some_and(|it| model.is_shown(it) == row.hidden) {
                        wrong.push(format!("row {:?} is hidden: {}", row.id, row.hidden));
                    }
                }
            }
            if state != NOTHING && matches!(panel.home(), MAIN | HIDDEN) {
                let known: Vec<_> = model.players.iter().map(|it| it.id.0).collect();
                let mut rows: Vec<_> = engine.view().rows.iter().map(|it| it.id.0).collect();
                rows.sort_by_key(|id| known.iter().position(|it| it == id));
                if rows != known {
                    wrong.push(format!("the rows are {rows:?}, not {known:?}"));
                }
            }
            let edits = engine.edit().is_some()
                && engine.focus() == Focus::Field
                && engine.marked().is_some_and(|field| field.id == PLACE);
            // Behind the settings it waits.
            if edits != model.aim.is_some() && state != PREFS {
                wrong.push(format!("open: {edits}, a mark: {}", model.aim.is_some()));
            }
            for player in &model.players {
                if !player.closed && model.place(player) > player.length && player.length.is_some()
                {
                    wrong.push("a place after the end".into());
                }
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

const REED: &str = "Paper Lanterns";
const CAST: &str = "Where the ferry stops";
const CHIME: &str = "New message";

#[test]
fn it_opens_as_a_list_on_what_has_the_bar() {
    let desk = Desk::open(&[]);
    assert_eq!(desk.rows(), [REED, CAST, CHIME]);
    assert!(desk.is_folded());
    assert_eq!(desk.focus(), Focus::List);
    assert_eq!(desk.says(), "Salt Harbour · Low Tide Letters");
    assert!(desk.asked().is_empty(), "opening asks for nothing");
}

#[test]
fn enter_plays_and_pauses() {
    let mut desk = Desk::open(&[]);
    desk.keys("enter");
    assert_eq!(desk.asked(), [Want::Play]);
    assert_eq!(desk.says(), format!("Starting {REED}"));
    desk.wait(600);
    assert!(desk.plays(REED));
    assert_eq!(desk.says(), format!("{REED} plays"));
    desk.wait(5000);
    assert_eq!(desk.asked(), []);
    desk.keys("enter").wait(600);
    assert_eq!(desk.asked(), [Want::Pause]);
    assert_eq!(desk.says(), format!("{REED} paused at 1:16"));
}

#[test]
fn a_place_is_chosen_with_keys_from_the_narrow_list() {
    let mut desk = Desk::open(&[]);
    desk.keys("alt-t");
    assert!(!desk.is_folded());
    assert_eq!(desk.aim(), Some(71));
    desk.keys("right shift-right left");
    assert_eq!(desk.aim(), Some(101));
    desk.keys("2 0 0");
    assert_eq!(desk.aim(), Some(120), "2:00");
    desk.keys("backspace");
    assert_eq!(desk.aim(), Some(20));
    desk.keys("end");
    assert_eq!(desk.aim(), Some(286), "a second before the end");
    desk.keys("escape");
    assert_eq!(desk.aim(), None);
    assert_eq!((desk.is_folded(), desk.focus()), (true, Focus::List));
    assert_eq!(desk.asked(), [], "Escape goes nowhere");

    desk.keys("alt-t 2 0 0 enter");
    let (to, by) = (120_000, Some(49));
    assert_eq!(desk.asked(), [Want::Go { to, by }]);
    assert_eq!(desk.says(), "Going to 2:00");
    assert_eq!((desk.is_folded(), desk.focus()), (true, Focus::List));
    desk.wait(1000);
    assert_eq!(desk.says(), format!("{REED} at 2:00"));
}

#[test]
fn escape_brings_back_the_tab_from_which_a_place_was_chosen() {
    let mut desk = Desk::open(&[]);
    desk.keys("right f7");
    assert_eq!(desk.tab(), Some(ON_BAR));
    desk.keys("alt-t");
    assert_eq!(desk.tab(), Some(PLAYER));
    desk.keys("escape");
    assert_eq!(desk.tab(), Some(ON_BAR));
}

/// The engine hears of a moved mark before the panel draws over what is open. Else it
/// would take the panel's own drawing for news, and what was typed for what was there.
#[test]
fn a_moved_mark_is_a_change_to_the_engine() {
    let mut desk = Desk::open(&[]);
    desk.keys("alt-t");
    for keys in ["1 0", "right", "alt-r", "alt-f"] {
        desk.keys(keys);
        assert!(desk.look(|it| it.engine().is_changed()), "after {keys}");
    }
}

#[test]
fn a_place_is_chosen_with_the_hand() {
    let mut desk = Desk::open(&[]);
    desk.keys("right").pull(0.25, 0.5, 0.);
    let half = desk.aim().unwrap();
    assert!((142..=145).contains(&half), "{half}");
    // Too far away it goes back to where it was taken.
    desk.pull(0.5, 0.9, 120.);
    assert_eq!(desk.aim(), Some(half));
    assert_eq!(desk.asked(), []);
    desk.keys("enter");
    assert_eq!(desk.asked().len(), 1);
}

#[test]
fn a_choice_waits_behind_the_settings() {
    let mut desk = Desk::open(&[]);
    desk.keys("alt-t right alt-enter");
    assert_eq!(desk.look(|it| it.engine().state()), PREFS);
    desk.keys("escape");
    assert_eq!(desk.aim(), Some(76));
    assert_eq!(desk.focus(), Focus::Field);
    desk.keys("escape");
    assert_eq!((desk.aim(), desk.is_folded()), (None, true));
    // Whoever begins to search there has given it up.
    desk.keys("alt-t alt-enter l escape alt-enter escape");
    assert_eq!(desk.aim(), None);
}

#[test]
fn a_new_piece_ends_the_choice() {
    let mut desk = Desk::open(&[]);
    // Four seconds before its end another place is chosen.
    desk.keys("alt-t 4 4 3 enter").wait(1000);
    desk.keys("enter").wait(600);
    desk.asked();
    desk.keys("alt-t");
    assert!(desk.aim().is_some());
    desk.wait(6000);
    assert_eq!(desk.aim(), None);
    assert!(desk.plays("Gravel Road"));
    desk.keys("enter");
    assert_eq!(
        desk.asked(),
        [Want::Pause],
        "Enter is the large button again"
    );
}

#[test]
fn the_first_alt_i_shows_and_the_second_keeps() {
    let mut desk = Desk::open(&[]);
    desk.keys("down alt-i");
    assert_eq!((desk.is_folded(), desk.tab()), (false, Some(ON_BAR)));
    assert_eq!(desk.asked(), []);
    desk.keys("alt-i").wait(600);
    assert_eq!(desk.asked(), [Want::Keep]);
    let on_bar = |desk: &Desk| {
        desk.look(|it| {
            let model = &it.panel().model;
            model.on_bar(model.here().unwrap())
        })
    };
    assert!(on_bar(&desk) == OnBar::Kept);
    assert!(desk.bounds("shows-1-On").is_some(), "the switch says so");
    desk.wait(3000).click("switch-Field(1, Whole)").wait(600);
    assert_eq!(desk.asked(), [Want::Follow]);
    assert!(on_bar(&desk) == OnBar::No);
    assert!(desk.bounds("shows-1-Off").is_some());
}

#[test]
fn the_buttons_of_the_bar_are_chosen_by_their_pictures() {
    let mut desk = Desk::open(&[]);
    desk.keys("right f7").click("option-2-2").wait(600);
    assert_eq!(desk.asked(), [Want::Buttons(Buttons::Seconds)]);
    assert_eq!(desk.says(), "Always 30 seconds");
}

#[test]
fn alt_x_pauses_what_plays_and_says_when_nothing_does() {
    let mut desk = Desk::open(&[]);
    desk.keys("alt-x");
    assert_eq!(desk.says(), "Nothing plays");
    desk.keys("enter").wait(3000).keys("down enter").wait(3000);
    assert!(desk.plays(REED) && desk.plays(CAST));
    desk.asked();
    desk.keys("alt-x").wait(600);
    assert_eq!(desk.asked(), [Want::Pause, Want::Pause]);
    assert_eq!(desk.says(), "Both paused");
}

#[test]
fn f5_reads_again() {
    let mut desk = Desk::open(&[]);
    desk.keys("f5");
    assert_eq!(desk.asked(), [Want::Read]);
    assert_eq!(desk.says(), "Looking for media players");
    desk.wait(1600);
    assert_eq!(desk.says(), "Players read again");
}

#[test]
fn hidden_short_sounds_are_still_found() {
    let mut desk = Desk::open(&[]);
    desk.keys("alt-enter tab tab space");
    assert_eq!(desk.rows(), [REED, CAST]);
    assert_eq!(desk.says(), "Short sounds are hidden");
    desk.keys("escape");
    assert_eq!(desk.rows(), [REED, CAST]);
    desk.keys("m e s s");
    assert_eq!(desk.rows(), [CHIME]);
    desk.keys("escape");
    assert_eq!(desk.rows(), [REED, CAST, CHIME], "it is chosen now");
    desk.keys("down up");
    assert_eq!(desk.rows(), [REED, CAST]);
    // Found among others, not only alone.
    desk.keys("l a n t e r n");
    assert_eq!(desk.rows(), [REED, CHIME]);
    desk.keys("z z");
    assert_eq!(desk.look(|it| it.engine().state()), NOTHING);
    assert_eq!(desk.says(), "Nothing found");
}

/// The field with the marker, and whether it is open.
fn marked(desk: &Desk) -> (Option<FieldId>, bool) {
    desk.look(|it| (it.engine().field_id(), it.engine().edit().is_some()))
}

/// `media.jump.enter`: Tab and Shift Tab go to the chosen place, as Enter does. The line of time
/// is the only field of its tab, so the marker comes round to it.
#[test]
fn tab_goes_to_the_chosen_place() {
    for key in ["enter", "tab", "shift-tab"] {
        let mut desk = Desk::open(&[]);
        desk.keys("right tab enter 2 0 0").keys(key);
        let (to, by) = (120_000, Some(49));
        assert_eq!(desk.asked(), [Want::Go { to, by }], "{key}");
        assert_eq!(desk.says(), "Going to 2:00", "{key}");
        assert_eq!((desk.aim(), marked(&desk)), (None, (Some(PLACE), false)));
        desk.wait(1000);
        assert_eq!(desk.says(), format!("{REED} at 2:00"), "{key}");
        // After Alt T all of them lead back to what was seen before.
        let mut desk = Desk::open(&[]);
        desk.keys("alt-t 2 0 0").keys(key);
        assert_eq!(desk.asked(), [Want::Go { to, by }], "{key}");
        assert_eq!((desk.is_folded(), desk.focus()), (true, Focus::List));
    }
}

/// Tab past what nobody has changed asks for nothing.
#[test]
fn tab_past_what_nobody_has_changed_asks_for_nothing() {
    for (way, field) in [
        ("right tab", PLACE),
        ("right f7 tab tab", BUTTONS),
        ("alt-enter tab tab tab", SHORT),
    ] {
        for key in ["tab", "shift-tab"] {
            let mut desk = Desk::open(&[]);
            desk.keys(way).keys("enter");
            assert_eq!(marked(&desk), (Some(field), true), "{way}");
            desk.keys(key);
            assert_eq!(desk.asked(), [], "{field:?}, {key}");
            assert_ne!(marked(&desk), (Some(field), true), "{field:?}, {key}");
        }
    }
}

/// Tab and Shift Tab keep what was set, as Enter does, and go on. Only Escape puts the old
/// value back.
#[test]
fn tab_keeps_what_was_set_and_goes_on() {
    let rules = crate::pretend::RULES;
    let short = Want::Rules(Rules {
        short_s: 25,
        ..rules
    });
    let buttons = Want::Buttons(Buttons::Tracks);
    for (way, set, field, want) in [
        ("right f7 tab tab", "right", BUTTONS, buttons),
        ("alt-enter tab tab tab", "2 5", SHORT, short),
    ] {
        let left = |key: &str| {
            let mut desk = Desk::open(&[]);
            desk.keys(way).keys("enter").keys(set).keys(key);
            (desk.asked(), marked(&desk))
        };
        assert_eq!(left("enter"), (vec![want.clone()], (Some(field), false)));
        for key in ["tab", "shift-tab"] {
            let (asked, (at, _)) = left(key);
            assert_eq!(asked, [want.clone()], "{field:?}, {key}");
            assert_ne!(at, Some(field), "{field:?}, {key}");
        }
        assert_eq!(left("escape"), (vec![], (Some(field), false)));
    }
}

/// What a field shows.
fn shown(desk: &Desk, field: FieldId) -> Value {
    desk.look(|it| {
        let view = it.engine().view();
        view.fields[view.any_field(field).unwrap()].control.value()
    })
}

/// What may not be asked for now stays in the hand, after Tab as after Enter, and can be asked
/// for when that is over. Escape gives what held before.
#[test]
fn what_cannot_be_asked_for_now_stays_in_the_hand() {
    for (way, set, field) in [
        ("right f7 tab tab", "right", BUTTONS),
        ("alt-enter tab tab tab", "2 5", SHORT),
    ] {
        for key in ["enter", "tab", "shift-tab"] {
            let mut desk = Desk::open(&[]);
            desk.keys(way);
            let held = shown(&desk, field);
            desk.keys("enter").keys(set).keys("alt-a");
            assert_eq!(desk.asked().len(), 1, "something is under way");
            let wanted = shown(&desk, field);
            assert_ne!(wanted, held);
            desk.keys(key);
            assert_eq!((desk.asked(), marked(&desk)), (vec![], (Some(field), true)));
            assert_eq!(shown(&desk, field), wanted, "{field:?}, {key}");
            desk.keys(key).keys("escape");
            assert_eq!(shown(&desk, field), held, "{field:?}, {key}");
            desk.keys("enter").keys(set).wait(1000).keys(key);
            assert_eq!(desk.asked().len(), 1, "{field:?}, {key}");
        }
    }
}

/// A place is asked for after what is under way. Only a pause that waits already is more
/// important: then the place stays in the hand, and can be asked for later.
#[test]
fn a_place_that_cannot_be_asked_for_now_stays_in_the_hand() {
    for key in ["enter", "tab", "shift-tab"] {
        let mut desk = Desk::open(&[]);
        desk.keys("right tab enter 2 0 0 alt-p alt-x");
        assert_eq!(desk.asked(), [Want::Play]);
        desk.keys(key);
        assert_eq!(desk.says(), format!("Wait: starting {REED}"), "{key}");
        assert_eq!(
            (desk.aim(), marked(&desk)),
            (Some(120), (Some(PLACE), true))
        );
        desk.wait(2000);
        assert_eq!(desk.asked(), [Want::Pause]);
        desk.keys(key);
        assert!(matches!(desk.asked()[..], [Want::Go { to: 120_000, .. }]));
        assert_eq!(desk.aim(), None);
    }
}

#[test]
fn a_rule_that_the_daemon_changes_moves_the_switch_under_the_marker() {
    let mut desk = Desk::open(&[]);
    desk.keys("alt-enter tab");
    let mut rules = crate::pretend::RULES;
    rules.short_on_bar = true;
    desk.tell(&News::Rules(rules));
    assert!(desk.bounds("shows-4-On").is_some());
    desk.keys("space").wait(600);
    assert_eq!(desk.asked(), [Want::Rules(crate::pretend::RULES)]);
    assert!(desk.bounds("shows-4-Off").is_some());
}

#[test]
fn a_closed_player_stays_until_another_is_chosen() {
    let mut desk = Desk::open(&[]);
    desk.keys("right");
    let words = Words::new(Instead::new());
    let mut daemon = Pretend::morning(&words);
    daemon.close(Who::Reed);
    desk.tell(&daemon.told());
    assert_eq!(desk.rows().len(), 3);
    desk.wait(9000);
    assert_eq!(desk.says(), "Reedpipe was closed · it was at 1:11");
    desk.keys("enter").keys("alt-t");
    assert_eq!(desk.asked(), [], "nobody is there to be asked");
    desk.keys("down");
    assert_eq!(desk.rows(), [CAST, CHIME]);
}

#[test]
fn the_service_goes_away_and_comes_back() {
    let mut desk = Desk::open(&[]);
    let words = Words::new(Instead::new());
    let daemon = Pretend::morning(&words);
    desk.keys("right alt-t").tell(&News::Down);
    assert_eq!(desk.look(|it| it.engine().state()), DOWN);
    assert!(desk.rows().is_empty());
    desk.keys("alt-t alt-p alt-i 1 escape down");
    assert_eq!(desk.asked(), []);
    desk.tell(&daemon.told());
    assert_eq!(desk.rows(), [REED, CAST, CHIME]);
}

#[test]
fn a_time_that_waits_behind_the_settings_ends_with_the_same_row() {
    let mut desk = Desk::open(&[]);
    desk.keys("right alt-t right");
    assert!(desk.aim().is_some());
    desk.keys("alt-enter").click("row-1");
    assert_eq!(desk.aim(), None);
    desk.keys("alt-t");
    assert!(desk.aim().is_some(), "it can be opened again");
}

#[test]
fn a_short_sound_that_was_chosen_is_hidden_by_the_settings() {
    let mut desk = Desk::open(&[]);
    desk.keys("down down alt-enter");
    assert_eq!(desk.rows(), [REED, CAST, CHIME]);
    desk.click("switch-Field(5, Whole)").wait(300);
    assert_eq!(desk.rows(), [REED, CAST]);
    desk.keys("alt-enter");
    assert_eq!(desk.rows(), [REED, CAST]);
}

#[test]
fn words_that_were_typed_without_the_service_are_looked_for_when_it_is_back() {
    let mut desk = Desk::open(&[]);
    let words = Words::new(Instead::new());
    let daemon = Pretend::morning(&words);
    desk.tell(&News::Down).click("search").keys("l");
    desk.tell(&daemon.told());
    assert!(desk.look(|it| it.panel().model.searching));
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
    "4",
    "l",
    "alt-t",
    "alt-t",
    "alt-p",
    "alt-b",
    "alt-n",
    "alt-r",
    "alt-f",
    "alt-o",
    "alt-e",
    "alt-i",
    "alt-a",
    "alt-x",
    "alt-k",
    "alt-enter",
    "ctrl-tab",
    "f1",
    "f5",
    "f7",
    "shift-right",
];

const PARTS: &[&str] = &[
    "row-1",
    "row-2",
    "row-3",
    "row-4",
    "button-3",
    "button-4",
    "button-6",
    "button-9",
    "button-15",
    "seek-0",
    "seek-0",
    "tab-0",
    "tab-1",
    "option-2-1",
    "option-2-2",
    "switch-Field(1, Whole)",
    "switch-Field(3, Whole)",
    "switch-Field(4, Whole)",
    "switch-Field(5, Whole)",
    "switch-Command(1)",
    "More-6",
    "search",
];

/// What a daemon can say of itself.
fn news(chance: &mut Chance) -> News {
    let words = Words::new(Instead::new());
    let mut daemon = Pretend::morning(&words);
    match chance.below(6) {
        0 => return News::Down,
        1 => return News::Silent(540),
        2 => return News::Rules(crate::pretend::RULES),
        3 => daemon.close(*chance.of(&[Who::Reed, Who::Cast, Who::Chime])),
        4 => daemon.play(Who::Reed, Some(280)),
        _ => daemon.add(&words, &[Who::Clip]),
    }
    daemon.told()
}

/// A quarter of the rounds. `SHE3LIST_ROUNDS=5000,200` plays others: from which, and
/// how many in each quarter.
fn play(quarter: u64) {
    let wanted = std::env::var("SHE3LIST_ROUNDS").ok();
    let wanted = wanted.as_deref().and_then(|it| it.split_once(','));
    let (from, many) = match wanted {
        Some((from, many)) => (from.parse().unwrap(), many.parse().unwrap()),
        None => (0, 40),
    };
    let from: u64 = from + quarter * many;
    for round in from..from + many {
        let mut chance = Chance(round.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let mut desk = Desk::open(&[Who::Clip]);
        println!("round {round}");
        for _ in 0..60 {
            match chance.below(20) {
                0..=11 => {
                    let key = *chance.of(KEYS);
                    println!("  {key}");
                    desk.keys(key);
                }
                12 | 13 => {
                    let by = *chance.of(&[60, 300, 700, 1200, 5000]);
                    println!("  wait {by}");
                    desk.wait(by);
                }
                14 => {
                    println!("  news");
                    let news = news(&mut chance);
                    desk.tell(&news);
                }
                15 if desk.bounds("seek-0").is_some() => {
                    let (to, below) = (chance.below(100), chance.below(100));
                    println!("  pull to {to}, {below} below");
                    desk.pull(0.3, to as f32 / 100., below as f32);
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
