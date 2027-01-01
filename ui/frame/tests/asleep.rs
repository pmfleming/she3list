//! What sleeps says why, and the reason is that of the thing that sleeps.
//!
//! A shed with one of everything stands in a window. Each test puts something in it to
//! sleep, with a reason or without one, and asks what is told of it.

use frame::looks::{
    Block, CommandLook, Commands, EnterLook, FieldLook, HeadLook, ListLook, PageLook, StageLook,
};
use frame::parts::{Does as _, alt, command, field, named, pick, tab, text};
use frame::unsaid::{unsaid, watch};
use frame::words::{Instead, Words};
use frame::{Looks, PanelView, Pictured};
use gpui::{
    App, Entity, Modifiers, ParentElement as _, Styled as _, TestAppContext, VisualTestContext,
    div, px, size,
};
use kit::because;
use kit::button::Place as Seat;
use kit::chart::Area;
use kit::declare::{Described, Kind};
use kit::head::Tile;
use kit::reason::Reason;
use kit::seam::Reporter;
use kit::status::Enter;
use kit::tokens::Hue;
use kit::{Art, Sign};
use kit_core::core::engine::Engine;
use kit_core::core::field::{Control, Field, Layout, Zone};
use kit_core::core::find::Row;
use kit_core::core::ids::{CommandId, FieldId, Label, RowId, StateId, TabId};
use kit_core::core::input::{Act, Effect};
use kit_core::core::say::Tone;
use kit_core::core::view::{
    Bar, Chord, Homes, Look, Panel, Place, Role, SearchBox, Shape, StateFacts, View,
};
use kit_core::desk::Host;
use kit_core::desk::words::{Texts, letters};

const MAIN: StateId = StateId(0);
const LOOK: CommandId = CommandId(1);
const POWER: CommandId = CommandId(2);
const DIG: CommandId = CommandId(3);
const ADD: CommandId = CommandId(4);
const TREE: FieldId = FieldId(1);
const NOTE: FieldId = FieldId(2);

/// What a test changes before it is drawn.
type Change = fn(&mut Words, &mut View);

/// What the panel draws for a field of its own kind, with the reason it was given.
type Draws = fn(Option<Reason>) -> Pictured;

struct Shed {
    words: Words,
    change: Change,
    enter: fn() -> EnterLook,
    /// Why the button that digs looks asleep although it takes a press.
    dim: Option<Reason>,
    /// Whether the light is on. `None` if nobody can say.
    light: Option<bool>,
    own: Draws,
    /// What its picture is told of as, if that is not the name of its field.
    called: Option<&'static str>,
    /// The page is one picture, and this lies on it.
    stage: Option<StageLook>,
    /// The button that adds is drawn in that picture by the panel itself.
    draws_button: bool,
    /// The hand takes a field of its own kind at this place, and not at all without one.
    takes: Option<Area>,
    /// What it took.
    taken: Vec<FieldId>,
}

fn row(id: u32, name: &str) -> Row {
    Row {
        id: RowId(id),
        name: letters(name),
        text: letters(name),
        words: Vec::new(),
        kinds: Vec::new(),
        away: false,
        helper: false,
        allowed: true,
        leads_to: Some(MAIN),
        enter: None,
        heading: 0,
        place: 0,
        hidden: false,
    }
}

impl Shed {
    fn new(change: Change) -> Self {
        Self {
            words: Words::new(Instead::new()),
            change,
            enter: || EnterLook::Main(None),
            dim: None,
            light: Some(true),
            own: curve,
            called: None,
            stage: None,
            draws_button: false,
            takes: None,
            taken: Vec::new(),
        }
    }

    fn facts() -> Panel {
        Panel {
            states: vec![StateFacts {
                id: MAIN,
                settings: false,
                service: false,
                laid_over: None,
                alone: false,
                stay: false,
                any: false,
                in_search: false,
            }],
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
        }
    }
}

impl Texts for Shed {
    fn text(&self, label: Label) -> String {
        self.words.text(label)
    }

    fn title(&self) -> String {
        "Shed".into()
    }
}

impl Host for Shed {
    fn draw(&mut self, _: StateId) -> View {
        let w = &mut self.words;
        let save = w.label("Save Rake");
        let trees = pick(w, &["Oak", "Elm"], 0, Layout::Line);
        let mut view = View {
            shape: Shape::Open,
            has_page: true,
            search: Some(SearchBox {
                asleep: false,
                why: None,
                text: Vec::new(),
            }),
            rows: vec![row(1, "Spade"), row(2, "Rake")],
            selected: Some(RowId(1)),
            no_selection: false,
            fields: vec![
                field(w, TREE, "Tree", Zone::Page, trees),
                field(w, NOTE, "Name", Zone::Page, text("Moss", false)),
            ],
            commands: vec![
                command(w, LOOK, Chord::F(5), Place::Top, "Look around").role(Role::Look),
                command(w, POWER, alt('w'), Place::Top, "Light"),
                command(w, DIG, alt('d'), Place::Page, "Dig here").main(),
                named(ADD, Chord::None, Place::Bar, save),
            ],
            tabs: vec![tab(w, TabId(1), Chord::None, "Tools", None)],
            open_tab: Some(TabId(1)),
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
        };
        (self.change)(w, &mut view);
        view
    }

    fn hear(&mut self, _: &Engine, effect: &Effect) -> Vec<Act> {
        if let Effect::Dragged { field, .. } = effect {
            self.taken.push(*field);
        }
        Vec::new()
    }
}

impl Looks for Shed {
    fn reason(&self, why: Label) -> Option<Reason> {
        self.words.reason(why)
    }

    fn search_hint(&self) -> gpui::SharedString {
        "Find a tool".into()
    }

    fn command(&self, id: CommandId) -> CommandLook {
        let mut look = CommandLook::from(Sign::Sun);
        look.switch = id == POWER;
        look.on = self.light.filter(|_| id == POWER);
        look.hidden = id == ADD;
        look.dim = self.dim.clone().filter(|_| id == DIG);
        look
    }

    fn adds(&self, row: &Row) -> Option<CommandId> {
        (row.id == RowId(2)).then_some(ADD)
    }

    fn page(&self, _: &Engine) -> PageLook {
        PageLook {
            head: Some(HeadLook {
                tile: Tile::Icon(Art::Fan.into(), Hue::Sage),
                name: "Spade".into(),
                state: None,
                lamp: None,
            }),
            blocks: self.stage.clone().map(Block::Stage).into_iter().collect(),
        }
    }

    fn list(&self, engine: &Engine) -> ListLook {
        match engine.view().rows.is_empty() {
            true => ListLook::None,
            false => ListLook::Rows(Vec::new()),
        }
    }

    fn field(&self, _: FieldId) -> FieldLook {
        FieldLook {
            page: self.stage.is_some(),
            ..FieldLook::default()
        }
    }

    fn told_as(&self, field: &Field) -> gpui::SharedString {
        let other = self.called.filter(|_| field.id == GROWTH);
        other.map_or_else(|| self.words.text(field.name).into(), Into::into)
    }

    fn own(
        &self,
        _: &Engine,
        field: &Field,
        asleep: Option<Reason>,
        reporter: &Reporter,
        _: &App,
    ) -> Pictured {
        let Some(place) = self.takes else {
            return (self.own)(asleep);
        };
        let kind = Kind::Picture {
            name: self.words.text(field.name).into(),
            value: None,
        };
        let says = Described::new(kind).asleep(asleep).with_places(field.id.0);
        Pictured::new(says, Some(reporter), move |own, _, _| {
            div().size_full().children(own.track_in([place]))
        })
    }

    fn scene(&self, _: &Engine, commands: &Commands, _: &App) -> Pictured {
        let button = commands
            .button(ADD, Seat::Seat)
            .filter(|_| self.draws_button);
        Pictured::new(Described::new(Kind::Holder), None, |_, _, _| {
            div().children(button)
        })
    }

    fn enter(&self, _: &Engine) -> EnterLook {
        (self.enter)()
    }
}

/// A curve that says what it should.
fn curve(asleep: Option<Reason>) -> Pictured {
    called("Growth", asleep)
}

/// A picture with this name.
fn called(name: &'static str, asleep: Option<Reason>) -> Pictured {
    let kind = Kind::Picture {
        name: name.into(),
        value: Some("Slow".into()),
    };
    Pictured::new(Described::new(kind).asleep(asleep), None, |_, _, _| div())
}

/// The shed in a window, and everything that is told of it: role, name, description.
fn told(
    cx: &mut TestAppContext,
    shed: Shed,
    acts: Vec<Act>,
) -> (Entity<PanelView<Shed>>, Vec<[String; 3]>) {
    cx.update(|cx| kit::init(cx).expect("the font"));
    watch();
    unsaid();
    let window = cx.open_window(size(px(1040.), px(700.)), |_, cx| {
        let mut view = PanelView::new(Shed::facts(), shed, cx);
        for act in acts {
            view.act(act, cx);
        }
        view
    });
    let view = window.root(cx).expect("the panel");
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.simulate_accessibility_activation();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let tree = cx.update(|window, _| window.debug_a11y_tree_json());
    let tree: serde_json::Value = serde_json::from_str(&tree.expect("a tree")).unwrap();
    let nodes = tree["nodes"].as_object().unwrap().values();
    let said = |it: &serde_json::Value, key| it["aria"][key].as_str().unwrap_or("").to_owned();
    let told = nodes.map(|it| ["role", "label", "description"].map(|key| said(it, key)));
    (view, told.collect())
}

/// What is told of the thing with this role and name, beside both.
#[track_caller]
fn description(told: &[[String; 3]], role: &str, name: &str) -> String {
    let found = told.iter().find(|it| it[0] == role && it[1] == name);
    found.unwrap_or_else(|| panic!("no {role} {name:?} in {told:#?}"))[2].clone()
}

fn put_to_sleep(view: &mut View, id: CommandId, why: Option<Label>) {
    let at = view.command_place(id).unwrap();
    (view.commands[at].asleep, view.commands[at].why) = (true, why);
}

// ---- Enter ----

fn cannot_dig() -> Reason {
    because!("The ground is frozen").into()
}

/// Folded away, Enter opens the page. That the button there cannot dig is another matter.
#[gpui::test]
fn enter_has_the_reason_of_what_it_does(cx: &mut TestAppContext) {
    let mut shed = Shed::new(|_, _| {});
    shed.dim = Some(cannot_dig());
    shed.enter = || {
        EnterLook::Own(Enter {
            name: "Open".into(),
            asleep: None,
        })
    };
    let (_, told) = told(cx, shed, vec![Act::Fold(true)]);
    assert_eq!(description(&told, "Note", "Enter: Open"), "");
}

#[gpui::test]
fn enter_that_presses_the_main_button_has_its_reason(cx: &mut TestAppContext) {
    let mut shed = Shed::new(|_, _| {});
    shed.dim = Some(cannot_dig());
    shed.enter = || EnterLook::Main(Some("Dig".into()));
    let (_, all) = told(cx, shed, Vec::new());
    assert_eq!(
        description(&all, "Note", "Enter: Dig"),
        "The ground is frozen"
    );
    assert_eq!(
        description(&all, "Button", "Dig here"),
        "The ground is frozen"
    );
    let (_, awake) = told(cx, Shed::new(|_, _| {}), Vec::new());
    assert_eq!(description(&awake, "Note", "Enter: Dig here"), "");
}

// ---- Commands ----

/// The tile of a row is a command like any other.
#[gpui::test]
fn the_tile_that_adds_is_the_command_of_the_panel(cx: &mut TestAppContext) {
    let (_, awake) = told(cx, Shed::new(|_, _| {}), Vec::new());
    assert_eq!(description(&awake, "Button", "Save Rake"), "");
    let asleep = Shed::new(|words, view| {
        let why = words.why(because!("The shed is full"));
        put_to_sleep(view, ADD, Some(why));
    });
    let (_, asleep) = told(cx, asleep, Vec::new());
    let why = description(&asleep, "Button", "Save Rake");
    assert_eq!(why, "The shed is full");
    assert!(unsaid().is_empty());
}

/// Also when it was put to sleep later, and nobody said why.
#[gpui::test]
fn the_tile_that_adds_is_found_without_a_reason(cx: &mut TestAppContext) {
    told(cx, Shed::new(|_, _| {}), vec![Act::Sleep(ADD, true)]);
    let unsaid = unsaid();
    assert_eq!(unsaid.len(), 1, "{unsaid:?}");
    assert!(unsaid[0].contains("\"Save Rake\""), "{unsaid:?}");
}

/// A switch is asked once, and under the name that it has now.
#[gpui::test]
fn a_switch_is_asked_once(cx: &mut TestAppContext) {
    let shed = Shed::new(|words, view| {
        let on = words.label("Turn the light off");
        let at = view.command_place(POWER).unwrap();
        view.commands[at] = view.commands[at].holds(on, on);
        view.commands[at].holding.as_mut().unwrap().on = true;
        put_to_sleep(view, POWER, None);
    });
    let (_, told) = told(cx, shed, Vec::new());
    let why = description(&told, "Switch", "Turn the light off");
    assert_eq!(why, "Turn the light off is not available");
    let unsaid = unsaid();
    assert_eq!(unsaid.len(), 1, "{unsaid:?}");
}

/// Nobody can say whether it is on. Only where it could be used is that a warning.
#[gpui::test]
fn a_switch_in_doubt_says_so_while_it_is_awake(cx: &mut TestAppContext) {
    let mut doubt = Shed::new(|_, _| {});
    doubt.light = None;
    let (_, doubt) = told(cx, doubt, Vec::new());
    let says = description(&doubt, "Switch", "Light");
    assert_eq!(says, "Not known, it may be on");
    let mut asleep = Shed::new(|words, view| {
        let why = words.why(because!("There is no lamp"));
        put_to_sleep(view, POWER, Some(why));
    });
    asleep.light = None;
    let (_, asleep) = told(cx, asleep, Vec::new());
    let says = description(&asleep, "Switch", "Light");
    assert_eq!(says, "Not known · There is no lamp");
}

/// The engine asks the bar whether it may look again, and not the command.
#[gpui::test]
fn a_look_that_is_awake_needs_no_reason(cx: &mut TestAppContext) {
    let shed = Shed::new(|_, view| put_to_sleep(view, LOOK, None));
    let (_, told) = told(cx, shed, Vec::new());
    assert_eq!(description(&told, "Button", "Look around"), "");
    assert!(unsaid().is_empty());
}

/// Only while the service looks is that the reason.
#[gpui::test]
fn still_looking_is_said_while_it_looks(cx: &mut TestAppContext) {
    let looks = Shed::new(|_, view| (view.bar.look.asleep, view.bar.tone) = (true, Tone::Busy));
    let (_, looks) = told(cx, looks, Vec::new());
    let why = description(&looks, "Button", "Look around");
    assert_eq!(why, "Busy · Still looking");
    assert!(unsaid().is_empty());
    let rests = Shed::new(|_, view| view.bar.look.asleep = true);
    let (_, rests) = told(cx, rests, Vec::new());
    let why = description(&rests, "Button", "Look around");
    assert_eq!(why, "Look around is not available");
    assert_eq!(unsaid().len(), 1);
}

// ---- Fields and the search ----

/// The engine answers a press on such a field in its own words, so they are drawn. The
/// panel's are missing all the same.
#[gpui::test]
fn a_field_without_a_reason_says_what_the_engine_says(cx: &mut TestAppContext) {
    let shed = Shed::new(|_, view| view.fields[0].off = true);
    let (_, told) = told(cx, shed, Vec::new());
    let why = description(&told, "RadioGroup", "Tree");
    assert_eq!(why, "Tree is not available");
    assert!(unsaid().iter().any(|it| it.contains("\"Tree\" sleeps")));
}

#[gpui::test]
fn an_option_in_a_field_that_is_off_has_the_reason_of_the_field(cx: &mut TestAppContext) {
    let shed = Shed::new(|words, view| {
        view.fields[0].off = true;
        view.fields[0].why = Some(words.why(because!("It is winter")));
        let Control::Pick { options, .. } = &mut view.fields[0].control else {
            unreachable!("the tree is a choice");
        };
        options[1].asleep = true;
        options[1].why = Some(words.why(because!("No elm is left")));
    });
    let (_, told) = told(cx, shed, Vec::new());
    assert_eq!(description(&told, "RadioButton", "Elm"), "It is winter");
    assert!(unsaid().is_empty());
}

/// A search that sleeps without a reason is called what the panel calls it.
#[gpui::test]
fn a_search_is_called_what_the_panel_calls_it(cx: &mut TestAppContext) {
    let shed = Shed::new(|_, view| view.search.as_mut().unwrap().asleep = true);
    told(cx, shed, Vec::new());
    let unsaid = unsaid();
    assert!(
        unsaid.iter().any(|it| it.contains("Find a tool")),
        "{unsaid:?}"
    );
}

/// A list without a search box still has the text for one. Nobody may type into it.
#[gpui::test]
fn nothing_is_typed_into_a_search_that_is_not_there(cx: &mut TestAppContext) {
    for (shed, typed) in [
        (Shed::new(|_, _| {}), "a"),
        (Shed::new(|_, view| view.search = None), ""),
    ] {
        let (view, _) = told(cx, shed, Vec::new());
        let window = cx.windows()[cx.windows().len() - 1];
        let mut cx = VisualTestContext::from_window(window, cx);
        let search = view.read_with(&cx, |view, _| view.search_box().clone());
        cx.update(|window, cx| {
            let focus = gpui::Focusable::focus_handle(&search, cx);
            window.focus(&focus, cx);
            search.update(cx, |search, cx| search.insert("a", window, cx));
        });
        let text = search.read_with(&cx, |search, _| search.text().to_owned());
        assert_eq!(text, typed);
    }
}

// ---- A panel's own picture ----

const GROWTH: FieldId = FieldId(3);

/// A shed with a picture of its own among its fields.
fn grows(own: Draws) -> Shed {
    let mut shed = Shed::new(|words, view| {
        let control = Control::Own {
            value: letters("slow"),
            editing: 0,
            up_down: true,
            left_right: true,
            said: None,
        };
        let growth = field(words, GROWTH, "Growth", Zone::Page, control);
        view.fields.push(growth);
        // Nobody may take the tab for the picture.
        view.tabs[0].name = words.label("Growth");
    });
    shed.own = own;
    shed
}

/// The same while its field does not apply.
fn grows_not(own: Draws) -> Shed {
    let mut shed = grows(own);
    shed.change = |words, view| {
        (grows(curve).change)(words, view);
        view.fields[2].off = true;
        view.fields[2].why = Some(words.why(because!("It is winter")));
    };
    shed
}

#[gpui::test]
fn a_picture_that_says_what_its_field_is_passes(cx: &mut TestAppContext) {
    let (_, awake) = told(cx, grows(curve), Vec::new());
    assert_eq!(description(&awake, "Image", "Growth"), "");
    assert!(unsaid().is_empty());
    let (_, asleep) = told(cx, grows_not(curve), Vec::new());
    assert_eq!(description(&asleep, "Image", "Growth"), "It is winter");
    assert!(unsaid().is_empty());
}

/// The engine knows of the field and of its reason. Nobody who cannot see it does.
#[gpui::test]
fn a_picture_that_says_nothing_is_found(cx: &mut TestAppContext) {
    let silent: [Draws; 3] = [
        |_| Pictured::nothing(),
        |asleep| called("Another one", asleep),
        |_| {
            let holder = Described::new(Kind::Holder);
            Pictured::new(holder, None, |_, _, _| div().child("Growth"))
        },
    ];
    for own in silent {
        for shed in [grows(own), grows_not(own)] {
            told(cx, shed, Vec::new());
            let unsaid = unsaid();
            assert_eq!(unsaid.len(), 1, "{unsaid:?}");
            let says = "\"Growth\" is on the screen, and nothing there is told by that name";
            assert_eq!(unsaid[0], says);
        }
    }
}

/// The panel says by which name, and it is missed if the picture has another one.
#[gpui::test]
fn a_picture_can_be_told_of_by_another_name_than_its_field(cx: &mut TestAppContext) {
    let shed = |own| {
        let mut shed = grows_not(own);
        shed.called = Some("Growth here");
        shed
    };
    let (_, all) = told(cx, shed(|asleep| called("Growth here", asleep)), Vec::new());
    assert_eq!(description(&all, "Image", "Growth here"), "It is winter");
    assert!(unsaid().is_empty());
    told(cx, shed(curve), Vec::new());
    let says = "\"Growth here\" is on the screen, and nothing there is told by that name";
    assert_eq!(unsaid(), [says]);
}

#[gpui::test]
fn a_picture_that_keeps_its_reason_to_itself_is_found(cx: &mut TestAppContext) {
    told(cx, grows_not(|_| called("Growth", None)), Vec::new());
    let unsaid = unsaid();
    assert_eq!(unsaid.len(), 1, "{unsaid:?}");
    assert!(unsaid[0].ends_with("its picture does not say why: \"It is winter\""));
}

/// What is not on the screen is not asked for: a page that is folded away, one that the window
/// has no room for, and one that lies behind a question.
#[gpui::test]
fn only_what_is_on_the_screen_has_to_say_it(cx: &mut TestAppContext) {
    told(cx, grows(|_| Pictured::nothing()), vec![Act::Fold(true)]);
    // Before it was folded away it was not drawn.
    assert!(unsaid().is_empty());
    let (view, _) = told(cx, grows(curve), Vec::new());
    let window = cx.windows()[cx.windows().len() - 1];
    let mut cx = VisualTestContext::from_window(window, cx);
    assert!(unsaid().is_empty());
    view.update(&mut cx, |view, _| {
        view.panel_mut().own = |_| Pictured::nothing()
    });
    cx.simulate_resize(size(px(500.), px(700.)));
    cx.run_until_parked();
    assert!(unsaid().is_empty());
    cx.simulate_resize(size(px(1040.), px(700.)));
    cx.run_until_parked();
    assert_eq!(unsaid().len(), 1);
}

/// Nor is it told of there: a picture says what it is when it is drawn, and not when the
/// panel makes it.
#[gpui::test]
fn a_picture_that_is_not_drawn_says_nothing(cx: &mut TestAppContext) {
    told(cx, grows(curve), Vec::new());
    let window = cx.windows()[0];
    let mut cx = VisualTestContext::from_window(window, cx);
    let told = |cx: &mut VisualTestContext, width| {
        kit::drawn::take();
        cx.simulate_resize(size(px(width), px(700.)));
        cx.run_until_parked();
        let drawn = kit::drawn::take();
        let mut pictures = drawn.iter().filter(|it| it.told);
        pictures.any(|it| matches!(it.said.kind, Kind::Picture { .. }))
    };
    assert!(!told(&mut cx, 500.), "there is no room for the page");
    assert!(told(&mut cx, 1040.));
}

// ---- A page that is one picture ----

fn stage(buttons: Vec<(CommandId, [f32; 4])>) -> StageLook {
    StageLook {
        size: (400., 300.),
        fields: vec![(GROWTH, [0., 0., 400., 90.])],
        buttons,
    }
}

/// Its name and its reason are those of the command, and it has no other button.
#[gpui::test]
fn a_button_on_a_picture_is_the_command_of_the_panel(cx: &mut TestAppContext) {
    let mut shed = Shed::new(|words, view| {
        (grows(curve).change)(words, view);
        view.fields.drain(..2);
        let why = words.why(because!("The ground is frozen"));
        put_to_sleep(view, DIG, Some(why));
    });
    shed.stage = Some(stage(vec![(DIG, [100., 100., 200., 44.])]));
    let (_, told) = told(cx, shed, Vec::new());
    let why = description(&told, "Button", "Dig here");
    assert_eq!(why, "The ground is frozen");
    let digs = told.iter().filter(|it| it[1] == "Dig here");
    assert_eq!(digs.count(), 1);
    assert!(unsaid().is_empty());
}

/// The panel says only which command it is.
#[gpui::test]
fn a_button_that_the_panel_draws_has_the_name_and_the_reason(cx: &mut TestAppContext) {
    let mut shed = Shed::new(|words, view| {
        (grows(curve).change)(words, view);
        view.fields.drain(..2);
        view.rows.clear();
        let why = words.why(because!("The shed is full"));
        put_to_sleep(view, ADD, Some(why));
    });
    shed.stage = Some(stage(Vec::new()));
    shed.draws_button = true;
    let (_, told) = told(cx, shed, Vec::new());
    let why = description(&told, "Button", "Save Rake");
    assert_eq!(why, "The shed is full");
    assert!(unsaid().is_empty());
}

/// A field that the engine shows and that the picture leaves out.
#[gpui::test]
fn a_field_that_is_not_on_the_picture_is_found(cx: &mut TestAppContext) {
    let mut shed = grows(curve);
    shed.stage = Some(stage(Vec::new()));
    told(cx, shed, Vec::new());
    let unsaid = unsaid();
    assert_eq!(unsaid.len(), 2, "{unsaid:?}");
    assert!(unsaid[0].starts_with("\"Name\" is on the screen"));
}

/// Two fields of a picture can have places that touch.
#[gpui::test]
fn the_hand_takes_the_uppermost_of_two_fields(cx: &mut TestAppContext) {
    const LEAF: FieldId = FieldId(4);
    let mut shed = Shed::new(|words, view| {
        (grows(curve).change)(words, view);
        view.fields.drain(..2);
        let control = view.fields[0].control.clone();
        let leaf = field(words, LEAF, "Leaf", Zone::Page, control);
        view.fields.push(leaf);
    });
    let whole = [0., 0., 400., 300.];
    shed.stage = Some(StageLook {
        size: (400., 300.),
        fields: vec![(GROWTH, whole), (LEAF, whole)],
        buttons: Vec::new(),
    });
    shed.takes = Some(Area {
        left: 20.,
        top: 20.,
        right: 60.,
        bottom: 60.,
    });
    let (view, _) = told(cx, shed, Vec::new());
    let window = cx.windows()[0];
    let mut cx = VisualTestContext::from_window(window, cx);
    let place = cx.debug_bounds("track-4-0").expect("the place of the leaf");
    cx.simulate_click(place.center(), Modifiers::default());
    cx.run_until_parked();
    let taken = view.update(&mut cx, |view, _| view.panel_mut().taken.clone());
    assert_eq!(taken, [LEAF]);
    assert!(unsaid().is_empty());
}

// ---- Secrets ----

/// A note that holds a secret, with letters that nothing else here has.
fn secret_note(_: &mut Words, view: &mut View) {
    view.fields[1].secret = true;
    view.fields[1].control = text("Qüx7\nZw9k", true);
}

/// Neither what assistive technology is told nor what a test may print has a letter of it.
#[gpui::test]
fn a_secret_note_gives_no_letter_away(cx: &mut TestAppContext) {
    let (_, told) = told(cx, Shed::new(secret_note), Vec::new());
    let drawn = format!("{:?}", kit::drawn::take());
    for all in [format!("{told:?}"), drawn] {
        assert!(all.contains("Name"), "the note is there: {all}");
        assert!(!all.contains("Qüx7") && !all.contains("Zw9k"), "{all}");
    }
}
