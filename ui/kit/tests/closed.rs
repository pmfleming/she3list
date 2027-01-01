//! What `ui/clippy.toml` closes is closed: every path in it is one that Clippy knows, and
//! only the files named here may open one.
//!
//! Clippy does not say that a path is misspelt. So each of them is called once below, where
//! it has to fire: an `expect` that nothing meets is a fault for Clippy.

mod sources;

use std::collections::BTreeSet;
use std::path::Path;

use gpui::{
    AccessibleAction, App, Div, ElementInputHandler, EntityInputHandler, InteractiveElement as _,
    Interactivity, KeyDownEvent, MouseMoveEvent, Render, Stateful, StatefulInteractiveElement as _,
    Window, div,
};
use kit::declare::{Described, Kind};
use kit::reason::{Because, Fault, Reason};
use syn::visit::{self, Visit};

/// Calls each of them where Clippy has to say no, and keeps what was called.
macro_rules! closed {
    ($($path:literal => $call:expr;)*) => {
        const CALLED: &[(&str, &str)] = &[$(($path, stringify!($call))),*];

        #[expect(dead_code, deprecated, reason = "it is only to be read by Clippy")]
        fn never<V: Render + EntityInputHandler>() {
            $({
                #[expect(clippy::disallowed_methods, reason = "to see that the path is right")]
                let _ = $call;
            })*
        }
    };
}

fn any<T>() -> T {
    unreachable!("nobody calls it")
}

fn window() -> &'static mut Window {
    any()
}

fn cx() -> &'static mut App {
    any()
}

fn it() -> Div {
    div()
}

fn with_id() -> Stateful<Div> {
    any()
}

fn input<V: EntityInputHandler>() -> ElementInputHandler<V> {
    any()
}

fn inner() -> &'static mut Interactivity {
    any()
}

closed! {
    "gpui::StatefulInteractiveElement::role" => with_id().role(any());
    "gpui::StatefulInteractiveElement::aria_label" => with_id().aria_label("");
    "gpui::StatefulInteractiveElement::aria_description" => with_id().aria_description("");
    "gpui::StatefulInteractiveElement::aria_keyshortcuts" => with_id().aria_keyshortcuts("");
    "gpui::StatefulInteractiveElement::aria_active_descendant" => with_id().aria_active_descendant();
    "gpui::StatefulInteractiveElement::aria_selected" => with_id().aria_selected(any());
    "gpui::StatefulInteractiveElement::aria_expanded" => with_id().aria_expanded(any());
    "gpui::StatefulInteractiveElement::aria_toggled" => with_id().aria_toggled(any());
    "gpui::StatefulInteractiveElement::aria_numeric_value" => with_id().aria_numeric_value(any());
    "gpui::StatefulInteractiveElement::aria_numeric_value_step" => with_id().aria_numeric_value_step(any());
    "gpui::StatefulInteractiveElement::aria_value" => with_id().aria_value("");
    "gpui::StatefulInteractiveElement::aria_placeholder" => with_id().aria_placeholder("");
    "gpui::StatefulInteractiveElement::aria_min_numeric_value" => with_id().aria_min_numeric_value(any());
    "gpui::StatefulInteractiveElement::aria_max_numeric_value" => with_id().aria_max_numeric_value(any());
    "gpui::StatefulInteractiveElement::aria_orientation" => with_id().aria_orientation(any());
    "gpui::StatefulInteractiveElement::aria_level" => with_id().aria_level(any());
    "gpui::StatefulInteractiveElement::aria_position_in_set" => with_id().aria_position_in_set(any());
    "gpui::StatefulInteractiveElement::aria_size_of_set" => with_id().aria_size_of_set(any());
    "gpui::StatefulInteractiveElement::aria_row_index" => with_id().aria_row_index(any());
    "gpui::StatefulInteractiveElement::aria_column_index" => with_id().aria_column_index(any());
    "gpui::StatefulInteractiveElement::aria_row_count" => with_id().aria_row_count(any());
    "gpui::StatefulInteractiveElement::aria_column_count" => with_id().aria_column_count(any());
    "gpui::StatefulInteractiveElement::a11y_synthetic_children" => with_id().a11y_synthetic_children(|_| {});
    "gpui::StatefulInteractiveElement::on_a11y_action" => with_id().on_a11y_action(AccessibleAction::Click, |_, _, _| {});
    "gpui::StatefulInteractiveElement::on_click" => with_id().on_click(|_, _, _| {});
    "gpui::StatefulInteractiveElement::on_aux_click" => with_id().on_aux_click(|_, _, _| {});
    "gpui::Interactivity::on_click" => inner().on_click(|_, _, _| {});
    "gpui::Interactivity::on_aux_click" => inner().on_aux_click(|_, _, _| {});
    "gpui::InteractiveElement::on_mouse_down" => it().on_mouse_down(any(), |_, _, _| {});
    "gpui::Interactivity::on_mouse_down" => inner().on_mouse_down(any(), |_, _, _| {});
    "gpui::InteractiveElement::on_any_mouse_down" => it().on_any_mouse_down(|_, _, _| {});
    "gpui::Interactivity::on_any_mouse_down" => inner().on_any_mouse_down(|_, _, _| {});
    "gpui::InteractiveElement::capture_any_mouse_down" => it().capture_any_mouse_down(|_, _, _| {});
    "gpui::Interactivity::capture_any_mouse_down" => inner().capture_any_mouse_down(|_, _, _| {});
    "gpui::InteractiveElement::on_mouse_up" => it().on_mouse_up(any(), |_, _, _| {});
    "gpui::Interactivity::on_mouse_up" => inner().on_mouse_up(any(), |_, _, _| {});
    "gpui::Interactivity::on_any_mouse_up" => inner().on_any_mouse_up(|_, _, _| {});
    "gpui::InteractiveElement::capture_any_mouse_up" => it().capture_any_mouse_up(|_, _, _| {});
    "gpui::Interactivity::capture_any_mouse_up" => inner().capture_any_mouse_up(|_, _, _| {});
    "gpui::InteractiveElement::on_mouse_pressure" => it().on_mouse_pressure(|_, _, _| {});
    "gpui::Interactivity::on_mouse_pressure" => inner().on_mouse_pressure(|_, _, _| {});
    "gpui::InteractiveElement::capture_mouse_pressure" => it().capture_mouse_pressure(|_, _, _| {});
    "gpui::Interactivity::capture_mouse_pressure" => inner().capture_mouse_pressure(|_, _, _| {});
    "gpui::InteractiveElement::on_mouse_down_out" => it().on_mouse_down_out(|_, _, _| {});
    "gpui::Interactivity::on_mouse_down_out" => inner().on_mouse_down_out(|_, _, _| {});
    "gpui::InteractiveElement::on_mouse_up_out" => it().on_mouse_up_out(any(), |_, _, _| {});
    "gpui::Interactivity::on_mouse_up_out" => inner().on_mouse_up_out(any(), |_, _, _| {});
    "gpui::InteractiveElement::on_mouse_move" => it().on_mouse_move(|_, _, _| {});
    "gpui::Interactivity::on_mouse_move" => inner().on_mouse_move(|_, _, _| {});
    "gpui::InteractiveElement::on_mouse_exit" => it().on_mouse_exit(|_, _, _| {});
    "gpui::Interactivity::on_mouse_exit" => inner().on_mouse_exit(|_, _, _| {});
    "gpui::InteractiveElement::on_file_drop_exit" => it().on_file_drop_exit(|_, _, _| {});
    "gpui::Interactivity::on_file_drop_exit" => inner().on_file_drop_exit(|_, _, _| {});
    "gpui::InteractiveElement::on_drag_move" => it().on_drag_move::<()>(|_, _, _| {});
    "gpui::Interactivity::on_drag_move" => inner().on_drag_move::<()>(|_, _, _| {});
    "gpui::InteractiveElement::on_scroll" => it().on_scroll(|_, _, _| {});
    "gpui::Interactivity::on_scroll" => inner().on_scroll(|_, _, _| {});
    "gpui::InteractiveElement::on_scroll_wheel" => it().on_scroll_wheel(|_, _, _| {});
    "gpui::Interactivity::on_scroll_wheel" => inner().on_scroll_wheel(|_, _, _| {});
    "gpui::InteractiveElement::on_pinch" => it().on_pinch(|_, _, _| {});
    "gpui::Interactivity::on_pinch" => inner().on_pinch(|_, _, _| {});
    "gpui::InteractiveElement::capture_pinch" => it().capture_pinch(|_, _, _| {});
    "gpui::Interactivity::capture_pinch" => inner().capture_pinch(|_, _, _| {});
    "gpui::InteractiveElement::on_back_gesture" => it().on_back_gesture(|_, _, _| {});
    "gpui::Interactivity::on_back_gesture" => inner().on_back_gesture(|_, _, _| {});
    "gpui::InteractiveElement::on_drop" => it().on_drop::<()>(|_, _, _| {});
    "gpui::Interactivity::on_drop" => inner().on_drop::<()>(|_, _, _| {});
    "gpui::InteractiveElement::can_drop" => it().can_drop(|_, _, _| true);
    "gpui::Interactivity::can_drop" => inner().can_drop(|_, _, _| true);
    "gpui::StatefulInteractiveElement::on_drag" => with_id().on_drag::<(), V>((), |_, _, _, _| any());
    "gpui::Interactivity::on_drag" => inner().on_drag::<(), V>((), |_, _, _, _| any());
    "gpui::StatefulInteractiveElement::external_drag_payload" => with_id().external_drag_payload::<()>(|_, _, _| None);
    "gpui::Interactivity::external_drag_payload" => inner().external_drag_payload::<()>(|_, _, _| None);
    "gpui::StatefulInteractiveElement::on_hover" => with_id().on_hover(|_, _, _| {});
    "gpui::Interactivity::on_hover" => inner().on_hover(|_, _, _| {});
    "gpui::StatefulInteractiveElement::hover_listener_mode" => with_id().hover_listener_mode(any());
    "gpui::Interactivity::hover_listener_mode" => inner().hover_listener_mode(any());
    "gpui::StatefulInteractiveElement::accessibility_id" => with_id().accessibility_id("");
    "gpui::Window::on_mouse_event" => window().on_mouse_event::<MouseMoveEvent>(|_, _, _, _| {});
    "gpui::Window::on_a11y_action" => window().on_a11y_action(any(), AccessibleAction::Click, |_, _, _| {});
    "gpui::Window::capture_pointer" => window().capture_pointer(any());
    "gpui::Window::capture_long_press" => window().capture_long_press::<V>(any());
    "gpui::InteractiveElement::on_key_down" => it().on_key_down(|_, _, _| {});
    "gpui::Interactivity::on_key_down" => inner().on_key_down(|_, _, _| {});
    "gpui::InteractiveElement::capture_key_down" => it().capture_key_down(|_, _, _| {});
    "gpui::Interactivity::capture_key_down" => inner().capture_key_down(|_, _, _| {});
    "gpui::InteractiveElement::on_key_up" => it().on_key_up(|_, _, _| {});
    "gpui::Interactivity::on_key_up" => inner().on_key_up(|_, _, _| {});
    "gpui::InteractiveElement::capture_key_up" => it().capture_key_up(|_, _, _| {});
    "gpui::Interactivity::capture_key_up" => inner().capture_key_up(|_, _, _| {});
    "gpui::InteractiveElement::on_modifiers_changed" => it().on_modifiers_changed(|_, _, _| {});
    "gpui::Interactivity::on_modifiers_changed" => inner().on_modifiers_changed(|_, _, _| {});
    "gpui::InteractiveElement::track_focus" => it().track_focus(any());
    "gpui::StatefulInteractiveElement::focusable" => with_id().focusable();
    "gpui::Window::on_key_event" => window().on_key_event::<KeyDownEvent>(|_, _, _, _| {});
    "gpui::Window::on_modifiers_changed" => window().on_modifiers_changed(|_, _, _| {});
    "gpui::Window::handle_input" => window().handle_input(any(), input::<V>(), cx());
    "kit::declare::Described::of_a_panel" => Described::new(Kind::Panel).of_a_panel();
    "kit::reason::Because::read_by_the_macro" => Because::<0>::read_by_the_macro("");
    "kit::reason::Reason::of_the_engine" => Reason::of_the_engine("", &[]);
    "kit::reason::Reason::missing" => Reason::missing("", Fault::Plain);
}

/// The same for the types.
const TYPES: &[(&str, &str)] = &[
    ("gpui::InteractiveText", "gpui::InteractiveText"),
    ("accesskit::Role", "gpui::Role"),
];

#[expect(
    dead_code,
    clippy::disallowed_types,
    reason = "to see that the path is right"
)]
fn never_a_text(_: gpui::InteractiveText) {}

#[expect(
    dead_code,
    clippy::disallowed_types,
    reason = "to see that the path is right"
)]
fn never_a_role(_: gpui::Role) {}

/// The files that may open what is closed, from `ui`, and for what.
const OPEN: &[(&str, &str)] = &[
    (
        "frame/src/pictured.rs",
        "what a panel says of its own picture",
    ),
    ("frame/src/unsaid.rs", "what the engine says, as a reason"),
    ("gallery/examples/stand.rs", "a bar to try the shell with"),
    ("gallery/tests/canary.rs", "what GPUI itself does"),
    ("kit/src/declare.rs", "what a component says, and the press"),
    ("kit/src/reason.rs", "how a reason is made"),
    ("kit/src/seam.rs", "the hand and the keys for the engine"),
    (
        "kit/src/text_field.rs",
        "letters, and the hand between them",
    ),
    ("kit/tests/closed.rs", "that each path is right"),
    (
        "platform/src/hyprland/mod.rs",
        "what is made from a protocol, without GPUI",
    ),
];

/// What makes Clippy silent of what is closed, by itself or among others.
const SILENT: [&str; 5] = [
    "clippy::disallowed_methods",
    "clippy::disallowed_types",
    "clippy::style",
    "clippy::all",
    "warnings",
];

/// The places of a file where one of them is allowed.
#[derive(Default)]
struct Allowed(usize);

impl Allowed {
    fn read(&mut self, tokens: &impl ToString) {
        let text: String = tokens.to_string().split_whitespace().collect();
        let opens = ["allow(", "expect("].iter().any(|it| text.contains(it));
        self.0 += usize::from(opens && SILENT.iter().any(|it| text.contains(it)));
    }
}

impl<'a> Visit<'a> for Allowed {
    fn visit_meta_list(&mut self, it: &'a syn::MetaList) {
        let tokens = &it.tokens;
        // `cfg_attr(…, allow(…))` holds the word inside.
        let name = it.path.get_ident().map(ToString::to_string);
        self.read(&format!("{}({tokens})", name.unwrap_or_default()));
    }

    /// What a macro makes is not read as attributes yet.
    fn visit_macro(&mut self, it: &'a syn::Macro) {
        self.read(&it.tokens);
        visit::visit_macro(self, it);
    }
}

fn allowed(file: &str, code: &str) -> usize {
    let parsed = syn::parse_file(code).unwrap_or_else(|wrong| panic!("{file}: {wrong}"));
    let mut allowed = Allowed::default();
    allowed.visit_file(&parsed);
    allowed.0
}

/// What opens something and is not named, and what is named and opens nothing.
fn opened(files: &[(String, String)], open: &[(&str, &str)]) -> Vec<String> {
    let opens = files.iter().filter(|(file, code)| allowed(file, code) > 0);
    let opens: BTreeSet<&str> = opens.map(|(file, _)| file.as_str()).collect();
    let named: BTreeSet<&str> = open.iter().map(|(file, _)| *file).collect();
    let mut wrong: Vec<_> = (opens.difference(&named))
        .map(|file| {
            format!(
                "ui/{file}: it opens what ui/clippy.toml closes. Say it in `describe`, or give \
                 the picture to the frame as a `Pictured`: see ui/kit/WRITING.md."
            )
        })
        .collect();
    let idle = named.difference(&opens);
    wrong.extend(idle.map(|file| format!("ui/{file}: it opens nothing. Take it out of `OPEN`.")));
    wrong
}

fn ui() -> &'static Path {
    sources::kit().parent().unwrap()
}

#[test]
fn only_the_named_files_open_what_is_closed() {
    let wrong = opened(&sources::files(ui(), ".rs"), OPEN);
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// The settings of a crate can open it as well, and a second file for Clippy would take the
/// place of the first.
#[test]
fn no_crate_has_settings_of_its_own_for_what_is_closed() {
    let others = sources::files(ui(), "clippy.toml").into_iter();
    let others: Vec<_> = others
        .map(|it| it.0)
        .filter(|it| it != "clippy.toml")
        .collect();
    assert!(
        others.is_empty(),
        "these take the place of ui/clippy.toml: {others:?}"
    );
    for (file, text) in sources::files(ui(), "Cargo.toml") {
        let read: toml::Table = text.parse().unwrap();
        let clippy = read.get("lints").and_then(|it| it.get("clippy"));
        for (lint, level) in clippy.and_then(toml::Value::as_table).into_iter().flatten() {
            let level = level.get("level").unwrap_or(level).as_str();
            let silent = SILENT.contains(&format!("clippy::{lint}").as_str());
            assert!(
                !(silent && level == Some("allow")),
                "ui/{file}: `{lint}` opens what ui/clippy.toml closes"
            );
        }
    }
}

#[test]
fn what_opens_is_found_however_it_is_written() {
    let opens = [
        "#![allow(clippy::disallowed_methods)]",
        "#[expect(unused, clippy :: disallowed_types, reason = \"no\")] fn a() {}",
        "#[cfg_attr(test, allow(clippy::all))] mod a {}",
        "fn a() { #[allow(warnings)] let b = 1; }",
        "macro_rules! a { () => { #[allow(clippy::style)] fn b() {} } }",
    ];
    for code in opens {
        let wrong = opened(&[("a.rs".into(), code.into())], &[]);
        assert_eq!(wrong.len(), 1, "{code}");
    }
    let closed = [
        "#![warn(clippy::all)]",
        "/// Not `allow(clippy::all)`.\n#[allow(dead_code)] fn a() {}",
    ];
    for code in closed {
        assert!(
            opened(&[("a.rs".into(), code.into())], &[]).is_empty(),
            "{code}"
        );
    }
    let idle = opened(&[("a.rs".into(), String::new())], &[("a.rs", "")]);
    assert!(idle[0].contains("it opens nothing"), "{idle:?}");
}

/// The paths of one list of `ui/clippy.toml`.
fn closes(list: &str) -> BTreeSet<String> {
    let text = std::fs::read_to_string(ui().join("clippy.toml")).unwrap();
    let read: toml::Table = text.parse().unwrap();
    let all = read[list].as_array().unwrap().iter();
    all.map(|it| it["path"].as_str().unwrap().to_owned())
        .collect()
}

/// Each path is called once, by its own name. Whether Clippy then says no, Clippy tells.
#[test]
fn every_closed_path_is_tried() {
    for (list, tried) in [("disallowed-methods", CALLED), ("disallowed-types", TYPES)] {
        let paths: BTreeSet<_> = tried.iter().map(|(path, _)| (*path).to_owned()).collect();
        assert_eq!(
            closes(list),
            paths,
            "`{list}` of ui/clippy.toml, and what is tried here"
        );
        assert_eq!(paths.len(), tried.len(), "one is tried twice");
        for (path, call) in tried {
            let name = path.rsplit("::").next().unwrap();
            let call: String = call.split_whitespace().collect();
            let called = [format!("{name}("), format!("{name}::<")];
            assert!(
                call.ends_with(name) || called.iter().any(|it| call.contains(it)),
                "{path} is not what is called: {call}"
            );
        }
    }
}
