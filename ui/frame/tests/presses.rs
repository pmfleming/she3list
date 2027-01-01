//! A press is for what the button did when the hand was sent to it.
//!
//! A kiosk that sells by one large button. News can choose another ware, or put another
//! command into the place of the button, and the first press after that buys nothing.

use std::time::Duration;

use frame::looks::{CommandLook, HeadLook, ListLook, PageLook};
use frame::parts::{Does as _, alt, command};
use frame::words::{Instead, Words};
use frame::{Looks, Meant, PanelView};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use kit::because;
use kit::head::Tile;
use kit::reason::Reason;
use kit::tokens::Hue;
use kit::{Art, Sign};
use kit_core::core::engine::Engine;
use kit_core::core::find::Row;
use kit_core::core::ids::{CommandId, Label, RowId, StateId};
use kit_core::core::input::{Act, Effect};
use kit_core::core::say::{Say, Tone};
use kit_core::core::view::{
    Bar, Chord, Homes, Look, Panel, Place, SearchBox, Shape, StateFacts, View,
};
use kit_core::desk::Host;
use kit_core::desk::words::{Texts, letters};

const MAIN: StateId = StateId(0);
const BELL: CommandId = CommandId(1);
const BUY: CommandId = CommandId(2);
const SELL: CommandId = CommandId(3);
const WRAP: CommandId = CommandId(4);

struct Kiosk {
    words: Words,
    ware: u32,
    /// The command of the large button.
    large: CommandId,
    name: &'static str,
    shut: bool,
    /// It has an answer of its own for a press that is late.
    answers: bool,
    done: Vec<(CommandId, u32)>,
}

impl Texts for Kiosk {
    fn text(&self, label: Label) -> String {
        self.words.text(label)
    }

    fn title(&self) -> String {
        "Kiosk".into()
    }
}

impl Host for Kiosk {
    fn draw(&mut self, _: StateId) -> View {
        let row = |id, name| Row {
            id: RowId(id),
            name: letters(name),
            text: letters(name),
            words: Vec::new(),
            kinds: Vec::new(),
            quiet: false,
            helper: false,
            allowed: true,
            leads_to: Some(MAIN),
            enter: None,
            heading: 0,
            place: 0,
            hidden: false,
        };
        let w = &mut self.words;
        let why = self.shut.then(|| w.why(because!("The kiosk is shut")));
        View {
            shape: Shape::Open,
            has_page: true,
            search: Some(SearchBox {
                asleep: false,
                why: None,
                text: Vec::new(),
            }),
            rows: vec![row(1, "Apple"), row(2, "Pear")],
            selected: Some(RowId(self.ware)),
            no_selection: false,
            fields: Vec::new(),
            commands: vec![
                command(w, BELL, alt('b'), Place::Top, "Ring"),
                command(w, self.large, Chord::None, Place::Page, self.name)
                    .asleep(why)
                    .main(),
                command(w, WRAP, alt('w'), Place::Page, "Wrap it"),
            ],
            tabs: Vec::new(),
            open_tab: None,
            question: None,
            countdown: None,
            bar: Bar {
                says: w.label("All is quiet"),
                at_rest: true,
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
                after_settings: None,
                after_nothing: None,
            },
            start_on: None,
        }
    }

    fn hear(&mut self, engine: &Engine, effect: &Effect) -> Vec<Act> {
        if let Effect::Command { id, .. } = effect {
            self.done.push((*id, engine.selected().unwrap().0));
        }
        Vec::new()
    }
}

impl Looks for Kiosk {
    fn reason(&self, why: Label) -> Option<Reason> {
        self.words.reason(why)
    }

    fn command(&self, _: CommandId) -> CommandLook {
        Sign::Sun.into()
    }

    fn list(&self, _: &Engine) -> ListLook {
        ListLook::Rows(Vec::new())
    }

    fn page(&self, _: &Engine) -> PageLook {
        PageLook {
            head: Some(HeadLook {
                tile: Tile::Icon(Art::Fan.into(), Hue::Sage),
                name: "Kiosk".into(),
                state: None,
                lamp: None,
            }),
            blocks: Vec::new(),
        }
    }

    fn lost(&mut self, meant: Meant) -> Option<Vec<Act>> {
        let says = self.words.label("That was another ware");
        let Meant::Button(_) = meant else { return None };
        (self.answers).then(|| vec![Act::Say(Say::Own(says), Tone::Why, None)])
    }
}

struct Street<'a> {
    cx: VisualTestContext,
    view: Entity<PanelView<Kiosk>>,
    app: &'a mut TestAppContext,
}

impl<'a> Street<'a> {
    /// The kiosk, which has been looked at for so many milliseconds.
    fn new(app: &'a mut TestAppContext, looked: u64) -> Self {
        app.update(|cx| kit::init(cx).expect("the font"));
        let window = app.open_window(size(px(1040.), px(700.)), |_, cx| {
            let kiosk = Kiosk {
                words: Words::new(Instead::new()),
                ware: 1,
                large: BUY,
                name: "Buy it",
                shut: false,
                answers: false,
                done: Vec::new(),
            };
            let facts = StateFacts {
                id: MAIN,
                settings: false,
                service: false,
                laid_over: None,
                alone: false,
                stay: false,
                any: false,
                in_search: false,
            };
            let panel = Panel {
                states: vec![facts],
                nothing: None,
                refresh: None,
                log: None,
                log_tab: None,
                only: None,
                ranked: false,
                single: false,
                stays: false,
                hides: false,
                retry: 'r' as u32,
            };
            let mut view = PanelView::new(panel, kiosk, cx);
            view.act(Act::Reset, cx);
            view
        });
        let view = window.root(app).expect("the panel");
        let mut cx = VisualTestContext::from_window(window.into(), app);
        cx.simulate_accessibility_activation();
        cx.run_until_parked();
        let mut street = Self { cx, view, app };
        street.wait(looked);
        street
    }

    fn wait(&mut self, by: u64) {
        let clock = self.app.executor();
        clock.advance_clock(Duration::from_millis(by));
        self.cx.run_until_parked();
    }

    /// The owner does nothing, and the kiosk is another one.
    fn news(&mut self, change: impl FnOnce(&mut Kiosk)) {
        self.view.update(&mut self.cx, |view, cx| {
            change(view.panel_mut());
            view.act(Act::Show(MAIN), cx);
        });
        self.cx.run_until_parked();
    }

    fn click(&mut self, selector: &'static str) {
        let place = self.cx.debug_bounds(selector).expect(selector);
        self.cx.simulate_click(place.center(), Modifiers::default());
        self.cx.run_until_parked();
    }

    /// What was done since the last look, and with which ware.
    fn done(&mut self) -> Vec<(CommandId, u32)> {
        let view = &self.view;
        self.cx
            .update(|_, cx| view.update(cx, |it, _| std::mem::take(&mut it.panel_mut().done)))
    }

    /// Is this told to somebody who cannot see it?
    fn tells(&mut self, words: &str) -> bool {
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
        let tree = self.cx.update(|window, _| window.debug_a11y_tree_json());
        tree.expect("a tree").contains(words)
    }
}

const LATE: &str = "This button has just changed · nothing done";

#[gpui::test]
fn the_first_press_after_news_has_chosen_another_row_does_nothing(cx: &mut TestAppContext) {
    let mut street = Street::new(cx, 3_000);
    street.news(|it| it.ware = 2);
    street.click("button-2");
    assert_eq!(street.done(), []);
    assert!(street.tells(LATE));
    street.click("button-2");
    assert_eq!(street.done(), [(BUY, 2)]);
    // The other button of the page is about the row as well, and has its own first press.
    street.click("button-4");
    assert_eq!(street.done(), []);
}

/// It stands in the same place and is as large, but is another button for the engine.
#[gpui::test]
fn the_first_press_on_another_command_in_the_same_place_does_nothing(cx: &mut TestAppContext) {
    let mut street = Street::new(cx, 3_000);
    street.news(|it| (it.large, it.name) = (SELL, "Sell it"));
    street.click("button-3");
    assert_eq!(street.done(), []);
    street.click("button-3");
    assert_eq!(street.done(), [(SELL, 1)]);
}

#[gpui::test]
fn a_press_two_seconds_later_acts(cx: &mut TestAppContext) {
    let mut street = Street::new(cx, 3_000);
    street.news(|it| it.ware = 2);
    street.wait(1_999);
    street.click("button-2");
    assert_eq!(street.done(), []);
    street.news(|it| it.ware = 1);
    street.wait(2_000);
    street.click("button-2");
    assert_eq!(street.done(), [(BUY, 1)]);
}

#[gpui::test]
fn a_press_acts_that_cannot_have_been_meant_for_anything_else(cx: &mut TestAppContext) {
    // Only the words are others.
    let mut street = Street::new(cx, 3_000);
    street.news(|it| it.name = "Take it");
    street.click("button-2");
    assert_eq!(street.done(), [(BUY, 1)]);

    // It is as it was again.
    street.news(|it| it.ware = 2);
    street.news(|it| it.ware = 1);
    street.click("button-2");
    assert_eq!(street.done(), [(BUY, 1)]);

    // It is not about a row.
    street.news(|it| it.ware = 2);
    street.click("button-1");
    assert_eq!(street.done(), [(BELL, 2)]);

    // The owner has chosen the row.
    street.click("row-1");
    street.click("button-2");
    assert_eq!(street.done(), [(BUY, 1)]);

    // It slept for long, and has woken up with something else to do.
    street.news(|it| it.shut = true);
    street.wait(2_000);
    street.news(|it| (it.shut, it.ware) = (false, 2));
    street.click("button-2");
    assert_eq!(street.done(), [(BUY, 2)]);
}

/// Nobody has read a panel that has just been opened.
#[gpui::test]
fn a_press_on_a_panel_that_was_opened_just_now_acts(cx: &mut TestAppContext) {
    let mut street = Street::new(cx, 500);
    street.news(|it| it.ware = 2);
    street.click("button-2");
    assert_eq!(street.done(), [(BUY, 2)]);
}

#[gpui::test]
fn a_panel_can_say_itself_why_a_press_did_nothing(cx: &mut TestAppContext) {
    let mut street = Street::new(cx, 3_000);
    street.news(|it| (it.ware, it.answers) = (2, true));
    street.click("button-2");
    assert_eq!(street.done(), []);
    assert!(street.tells("That was another ware"));
    assert!(!street.tells(LATE));
}
