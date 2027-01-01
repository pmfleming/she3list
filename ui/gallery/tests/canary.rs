//! Canaries: tests that pass while GPUI lacks something and fail on the day it
//! has it. A failure here is good news. The message says which code of ours has
//! become unnecessary; remove it together with the canary.
//!
//! Most of them read the source of the GPUI version in `Cargo.lock`, because
//! there is no other way to test for something that is not there. The ones that
//! need a compositor are in `ui/nested`, marked "canary".

mod headless;

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use gpui::{
    AppContext as _, Context, Entity, Focusable as _, Font, FontWeight, InteractiveElement as _,
    IntoElement, Modifiers, ParentElement as _, Render, StatefulInteractiveElement as _,
    Styled as _, TestAppContext, TextRun, Window, div, font, point, px,
};
use kit::text_field::TextField;

/// The folder of a package that is part of this build.
fn package(name: &str) -> PathBuf {
    static METADATA: OnceLock<serde_json::Value> = OnceLock::new();
    let metadata = METADATA.get_or_init(|| {
        let output = Command::new(env!("CARGO"))
            .args(["metadata", "--format-version=1", "--offline", "--locked"])
            // Crates for other systems need not have been downloaded.
            .args(["--filter-platform", "x86_64-unknown-linux-gnu"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("cargo metadata");
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "cargo metadata: {errors}");
        serde_json::from_slice(&output.stdout).expect("cargo metadata")
    });
    let packages = metadata["packages"].as_array().unwrap();
    let found = packages.iter().find(|it| it["name"] == name);
    let found = found.unwrap_or_else(|| panic!("GPUI no longer uses {name}; look again"));
    let manifest = Path::new(found["manifest_path"].as_str().unwrap());
    manifest.parent().unwrap().to_owned()
}

/// All Rust code of a package.
fn source(name: &str) -> String {
    fn read(folder: &Path, code: &mut String) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                read(&path, code);
            } else if path.extension().is_some_and(|it| it == "rs") {
                *code += &std::fs::read_to_string(&path).unwrap();
            }
        }
    }
    let mut code = String::new();
    read(&package(name).join("src"), &mut code);
    code
}

/// Fails with `then` if `code` has any of `words`.
fn lacks(code: &str, words: &[&str], then: &str) {
    for word in words {
        assert!(
            !code.contains(word),
            "GPUI now has {word:?}. If it does what we need: {then}"
        );
    }
}

/// The search itself must be able to find something.
#[test]
fn the_search_finds_what_is_there() {
    assert!(source("gpui_platform_linux").contains("zwlr_layer_shell_v1"));
    assert!(source("gpui").contains("pub fn set_input_region"));
}

#[test]
fn no_focus_grab() {
    lacks(
        &source("gpui_platform_linux"),
        &["hyprland_focus_grab", "HyprlandFocusGrab"],
        "remove ui/platform/src/hyprland/{grab,foreign}.rs and use it in panel.rs",
    );
}

#[test]
fn no_global_shortcuts() {
    lacks(
        &source("gpui_platform_linux"),
        &["global_shortcut", "GlobalShortcut"],
        "remove ui/platform/src/shortcuts.rs and hyprland/shortcuts.rs",
    );
}

#[test]
fn layer_options_stay_fixed() {
    lacks(
        &source("gpui"),
        &[
            "pub fn set_layer(",
            "pub fn set_anchor(",
            "pub fn set_margin(",
            "pub fn set_keyboard_interactivity(",
        ],
        "let ui/platform/src/surface.rs change it in place instead of Change::Reopen",
    );
}

#[test]
fn input_methods_are_not_told_about_passwords() {
    lacks(
        &source("gpui_platform_linux"),
        &["ContentPurpose::Password", "ContentHint::SensitiveData"],
        "say so in accepts_text_input of ui/kit/src/text_field.rs instead of switching the input method off",
    );
}

#[test]
fn input_methods_cannot_see_the_text_around() {
    lacks(
        &source("gpui_platform_linux"),
        &["set_surrounding_text", "DeleteSurroundingText"],
        "test it with a real input method and drop the gap from ui/README.md; ui/nested/tests/text.sh has the behaviour",
    );
}

#[test]
fn monitors_keep_their_names_private() {
    let code = source("gpui");
    let display = code.split("pub trait PlatformDisplay").nth(1).unwrap();
    let display = display.split("\n}").next().unwrap();
    lacks(
        display,
        &["fn name", "fn connector"],
        "match monitors by it in ui/platform/src/monitors.rs instead of by UUID",
    );
}

#[test]
fn clipping_is_square() {
    let code = source("gpui");
    let mask = code.split("pub struct ContentMask").nth(1).unwrap();
    lacks(
        mask.split("\n}").next().unwrap(),
        &["corner"],
        "clip ui/kit/src/frame.rs to its corners and drop Status::rounded_right",
    );
}

/// GPUI ships no text field, scrollbar, tabs or charts. Any new element may be
/// one of them.
#[test]
fn no_new_elements() {
    let folder = package("gpui").join("src/elements");
    let mut names: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    let known = [
        "anchored.rs",
        "animation.rs",
        "canvas.rs",
        "container_query.rs",
        "deferred.rs",
        "div.rs",
        "image_cache.rs",
        "img.rs",
        "list.rs",
        "mod.rs",
        "surface.rs",
        "svg.rs",
        "text.rs",
        "uniform_list.rs",
    ];
    assert_eq!(names, known, "does a new element replace one of the kit's?");
}

/// How wide a line is in one weight of the variable font.
fn width(weight: f32) -> f32 {
    let mut cx = headless::plain();
    let face = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../design/font/RobotoFlex.ttf"),
    );
    cx.update(|cx| {
        let text = cx.text_system();
        text.add_fonts(vec![Cow::Owned(face.unwrap())]).unwrap();
    });
    let text = cx.text_system().clone();
    let run = TextRun {
        len: 11,
        font: Font {
            weight: FontWeight(weight),
            ..font("Roboto Flex")
        },
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let system = gpui::WindowTextSystem::new(text);
    let line = system.shape_line("Handgloves!".into(), px(40.), &[run], None);
    line.width().into()
}

#[test]
fn variable_weights_are_still_ignored() {
    assert_eq!(
        width(400.),
        width(900.),
        "GPUI applies the weights of a variable font. Load RobotoFlex.ttf in \
         ui/kit/src/assets.rs and delete design/font/instances.sh and what it made"
    );
}

#[test]
fn pictures_cannot_be_mirrored() {
    let file = package("gpui").join("src/elements/img.rs");
    lacks(
        &std::fs::read_to_string(file).unwrap(),
        &["ransformation"],
        "delete design/icons/art/bud-right.svg and mirror `Art::Bud` where it is used",
    );
}

/// A part of the page, and how often GPUI said that the pointer is on it.
struct Moving {
    under_the_pointer: bool,
    heard: usize,
}

impl Render for Moving {
    #[expect(
        clippy::disallowed_methods,
        reason = "it is tried here what GPUI would do"
    )]
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let left = if self.under_the_pointer { 0. } else { 200. };
        let part = div()
            .id("part")
            .absolute()
            .left(px(left))
            .size(px(50.))
            .on_hover(cx.listener(|this, on: &bool, _, _| this.heard += usize::from(*on)));
        div().size_full().child(part)
    }
}

/// The engine must hear only of a pointer that moves. What a key scrolls under one
/// that rests must not speak.
#[gpui::test]
fn what_is_drawn_under_a_resting_pointer_is_hovered(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, _| Moving {
        under_the_pointer: false,
        heard: 0,
    });
    cx.simulate_mouse_move(point(px(25.), px(25.)), None, Modifiers::none());
    assert_eq!(view.read_with(cx, |it, _| it.heard), 0);
    view.update(cx, |it, cx| {
        it.under_the_pointer = true;
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(
        view.read_with(cx, |it, _| it.heard),
        1,
        "GPUI's on_hover waits for the pointer to move. Try it in `press` of \
         ui/kit/src/declare/attach.rs instead of on_mouse_move, and in `on_hand` of ui/frame"
    );
}

/// Two text fields. Any key puts the focus into the second.
struct Two(Entity<TextField>, Entity<TextField>);

impl Render for Two {
    #[expect(
        clippy::disallowed_methods,
        reason = "it is tried here what GPUI would do"
    )]
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let next = self.1.focus_handle(cx);
        div()
            .size_full()
            .capture_key_down(move |_, window, cx| window.focus(&next, cx))
            .child(self.0.clone())
            .child(self.1.clone())
    }
}

#[gpui::test]
fn a_character_goes_to_the_field_that_was_drawn_with_the_focus(cx: &mut TestAppContext) {
    cx.update(|cx| kit::init(cx).unwrap());
    let (view, cx) = cx.add_window_view(|window, cx| {
        let two = Two(cx.new(TextField::new), cx.new(TextField::new));
        window.focus(&two.0.focus_handle(cx), cx);
        two
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("x");
    let texts = view.read_with(cx, |two, cx| {
        let text = |field: &Entity<TextField>| field.read(cx).text().to_owned();
        (text(&two.0), text(&two.1))
    });
    assert_eq!(
        texts,
        ("x".to_owned(), String::new()),
        "a character follows the focus at once. Let GPUI bring it to the field instead of \
         `TextField::take_key` in `on_key` of ui/frame/src/view.rs"
    );
}
