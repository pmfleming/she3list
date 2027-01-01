//! The rules for what is in the kit, read from its sources. `ui/kit/WRITING.md` says what
//! each is for.
//!
//! A rule is a function from sources to what is wrong with them, so that it can be tried
//! on a source that breaks it. Every failure names the file and what to do.

mod source;

use std::collections::{BTreeMap, BTreeSet};

use kit::declare::{Declared, NO_COMPONENTS, components};
use source::{Outline, Token, end_of, files, named, reads, tokens, ui, without_tests};

/// A file of the kit.
struct Source {
    /// From `ui/kit/src`.
    file: String,
    outline: Outline,
}

impl Source {
    fn of(file: &str, code: &str) -> Self {
        Self {
            file: file.to_owned(),
            outline: Outline::of(code),
        }
    }

    /// The types in it for which one of these traits is implemented.
    fn with(&self, traits: &[&str]) -> Vec<&str> {
        let all = self.outline.implemented.iter();
        let found = all.filter(|(by, _)| traits.contains(&by.as_str()));
        found.map(|(_, on)| on.as_str()).collect()
    }
}

/// The files of the kit.
fn kit() -> Vec<Source> {
    let root = ui().join("kit/src");
    let files = files("kit/src").into_iter();
    let source = files.map(|(path, code)| {
        let file = path.strip_prefix(&root).unwrap();
        Source::of(&file.display().to_string(), &code)
    });
    source.collect()
}

/// Fails with everything that is wrong.
fn nothing(wrong: Vec<String>) {
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Checks that a rule finds something wrong, and says these words about it.
fn says(wrong: &[String], words: &[&str]) {
    let all = wrong.join("\n");
    for words in words {
        assert!(all.contains(words), "{words:?} is not in: {all:?}");
    }
}

/// What is drawn and not declared, and what is declared and not there.
fn undeclared(
    kit: &[Source],
    declared: &[Declared],
    no_components: &[(&str, &str)],
) -> Vec<String> {
    let mut wrong = Vec::new();
    for source in kit {
        let file = &source.file;
        let says = source.with(&["Component"]);
        let drawn = source.with(&["RenderOnce", "Render"]);
        for name in drawn.iter().filter(|it| !says.contains(it)) {
            wrong.push(format!(
                "ui/kit/src/{file}: `{name}` is drawn and does not say what it is. Write `impl \
                 Component for {name}` beside its `render`, draw it with `Described::put_on`, \
                 and add `Declared::of::<…::{name}>()` to `components()` in \
                 ui/kit/src/declare.rs. ui/kit/WRITING.md names the component to copy."
            ));
        }
        for name in &says {
            let is_it = |it: &&Declared| it.type_name() == *name && it.file() == *file;
            if !declared.iter().any(|it| is_it(&it)) {
                wrong.push(format!(
                    "ui/kit/src/{file}: `{name}` is a component that is not in the list. Add \
                     `Declared::of::<…::{name}>()` to `components()` in ui/kit/src/declare.rs."
                ));
            }
        }
        let listed = no_components.iter().any(|(it, _)| it == file);
        let holds = !drawn.is_empty() || !says.is_empty();
        if !holds && !listed {
            wrong.push(format!(
                "ui/kit/src/{file}: it holds no component. If that is right, add `(\"{file}\", \
                 \"what it holds\")` to `NO_COMPONENTS` in ui/kit/src/declare.rs. If it is to \
                 hold one, write `impl Component` for what it draws, see ui/kit/WRITING.md."
            ));
        }
        if holds && listed {
            wrong.push(format!(
                "ui/kit/src/{file}: it holds a component. Take it out of `NO_COMPONENTS` in \
                 ui/kit/src/declare.rs."
            ));
        }
    }
    for (file, _) in no_components {
        if !kit.iter().any(|it| it.file == *file) {
            wrong.push(format!(
                "ui/kit/src/{file}: there is no such file. Take it out of `NO_COMPONENTS` in \
                 ui/kit/src/declare.rs."
            ));
        }
    }
    let mut names = BTreeMap::new();
    for it in declared {
        if let Some(other) = names.insert(it.name, it) {
            wrong.push(format!(
                "ui/kit/src/{}: `{}` and `{}` of ui/kit/src/{} are both called {:?}. Give one of \
                 them another `NAME`.",
                it.file(),
                it.type_name(),
                other.type_name(),
                other.file(),
                it.name
            ));
        }
    }
    wrong
}

#[test]
fn every_component_is_declared() {
    nothing(undeclared(&kit(), &components(), NO_COMPONENTS));
}

/// As it is when a component arrives that was written before there was the rule.
#[test]
fn a_component_that_is_not_declared_is_found() {
    let fan = "pub struct Fan; impl RenderOnce for Fan { fn render(self) {} }";
    let wrong = undeclared(&[Source::of("fan.rs", fan)], &[], &[]);
    says(
        &wrong,
        &[
            "ui/kit/src/fan.rs: `Fan` is drawn and does not say what it is.",
            "Write `impl Component for Fan`",
        ],
    );
    assert_eq!(wrong.len(), 1);

    let said = format!("{fan} impl Component for Fan {{}}");
    let wrong = undeclared(&[Source::of("fan.rs", &said)], &[], &[]);
    says(&wrong, &["`Fan` is a component that is not in the list"]);

    let flow = Source::of("chart/flow.rs", "pub fn flow() -> Vec<Mark> { vec![] }");
    let wrong = undeclared(&[flow], &[], &[("gone.rs", "")]);
    says(
        &wrong,
        &[
            "ui/kit/src/chart/flow.rs: it holds no component. If that is right, add \
             `(\"chart/flow.rs\", \"what it holds\")`",
            "ui/kit/src/gone.rs: there is no such file",
        ],
    );
}

/// Where something else than `declare.rs` says what a thing is, or hears a press.
fn told_elsewhere(file: &str, code: &[Token]) -> Vec<String> {
    // The engine's commands have a `.role(…)` too, for their job in a panel.
    let gpui = (0..code.len()).any(|at| {
        let uses = reads(code, at, &["use", "gpui", ":", ":"]);
        let brought = &code[at..end_of(code, at, &[';'])];
        uses && brought.iter().any(|it| it.is("Role"))
            || reads(code, at, &["gpui", ":", ":", "Role"])
    });
    let may_mean_gpui = gpui || file.starts_with("ui/kit/");
    let mut wrong = Vec::new();
    for at in 0..code.len() {
        let Some(Token::Word(call)) = code.get(at + 1) else {
            continue;
        };
        if !reads(code, at, &[".", call, "("]) {
            continue;
        }
        if call == "role" && may_mean_gpui || call.starts_with("aria_") {
            wrong.push(format!(
                "{file}: `.{call}(…)` is called. Only ui/kit/src/declare.rs tells assistive \
                 technology what a thing is. Say it in `describe`, with a `Kind` and a `State`, \
                 and draw with `Self::describe(&data).put_on(element, Some(&reporter))`."
            ));
        }
        if call == "attach" || call == "on_click" {
            wrong.push(format!(
                "{file}: `.{call}(…)` is called. A press is reported by what says of itself \
                 what it is. Give it `.reports(Part::…)` in `describe`, and draw with \
                 `Self::describe(&data).put_on(element, Some(&reporter))`."
            ));
        }
    }
    wrong
}

/// The kit, and everything that is built from it.
#[test]
fn only_declare_rs_says_what_a_thing_is() {
    let folders = [
        "kit/src",
        "frame/src",
        "gallery/src",
        "panels",
        "sample/src",
        "shell/src",
    ];
    let mut wrong = Vec::new();
    for (path, code) in folders.iter().flat_map(|it| files(it)) {
        let file = named(&path);
        // Here `attach` and `put_on` are made.
        if !["ui/kit/src/declare.rs", "ui/kit/src/seam.rs"].contains(&file.as_str()) {
            wrong.extend(told_elsewhere(&file, &without_tests(&tokens(&code))));
        }
    }
    nothing(wrong);
}

#[test]
fn a_role_that_is_set_by_hand_is_found() {
    let by_hand = "fn render() { div().role(Role::Slider).aria_label(name) }";
    let wrong = told_elsewhere("ui/kit/src/fan.rs", &tokens(by_hand));
    says(&wrong, &["fan.rs: `.role(…)`", "fan.rs: `.aria_label(…)`"]);
    let panel = format!("use gpui::{{Role, div}}; {by_hand}");
    let wrong = told_elsewhere("ui/panels/fan/src/lib.rs", &tokens(&panel));
    says(&wrong, &["lib.rs: `.role(…)`"]);
    let wrong = told_elsewhere("ui/kit/src/fan.rs", &tokens("reporter.attach(it, part)"));
    says(&wrong, &["fan.rs: `.attach(…)`", ".reports(Part::…)"]);
}

/// Where a reason is made in another way than with `because!`.
fn reasons_of_its_own(file: &str, code: &[Token]) -> Vec<String> {
    let calls = [("Reason", "counted"), ("Because", "new")];
    let calls = calls
        .iter()
        .filter(|(of, call)| (0..code.len()).any(|at| reads(code, at, &[of, ":", ":", call])));
    calls
        .map(|(of, call)| {
            format!(
                "{file}: `{of}::{call}` is called, so nobody counts the words of that reason. \
                 Write the sentence out as `because!(\"…\")`, with `{{}}` where a name goes."
            )
        })
        .collect()
}

/// `ui/frame` passes on sentences that are counted elsewhere.
#[test]
fn a_reason_is_made_with_because_only() {
    let folders = [
        "kit/src",
        "gallery/src",
        "panels",
        "sample/src",
        "shell/src",
    ];
    let files = folders.iter().flat_map(|it| files(it));
    let files = files.map(|(path, code)| (named(&path), code));
    let others = files.filter(|(file, _)| file != "ui/kit/src/reason.rs");
    nothing(
        others
            .flat_map(|(file, code)| reasons_of_its_own(&file, &tokens(&code)))
            .collect(),
    );
    let fan = tokens("fn why(name: &str) -> Reason { Reason::counted(name, 1) }");
    let wrong = reasons_of_its_own("ui/panels/fan/src/lib.rs", &fan);
    says(&wrong, &["fan/src/lib.rs: `Reason::counted`", "because!"]);
}

/// Where something is described outside of a `describe`.
fn described_elsewhere(kit: &[Source]) -> Vec<String> {
    let mut wrong = Vec::new();
    for source in kit.iter().filter(|it| it.file != "declare.rs") {
        for function in &source.outline.functions {
            let body = source.outline.body(function);
            let makes = |at: usize| reads(body, at, &["Described", ":", ":", "new"]);
            if function.name != "describe" && (0..body.len()).any(makes) {
                wrong.push(format!(
                    "ui/kit/src/{}: `{}` makes a `Described`. Make it in `describe`, where \
                     ui/kit/COMPONENTS.md is written from; what is drawn takes it from there.",
                    source.file, function.name
                ));
            }
        }
    }
    wrong
}

#[test]
fn a_component_says_all_of_itself_in_describe() {
    nothing(described_elsewhere(&kit()));
    let render = "fn render() { Described::new(Kind::Ornament).put_on(div(), None) }";
    let wrong = described_elsewhere(&[Source::of("fan.rs", render)]);
    says(&wrong, &["ui/kit/src/fan.rs: `render` makes a `Described`"]);
}

/// What `WORDS.md` lays down.
#[derive(Default)]
struct Words {
    /// A word and its type.
    types: BTreeMap<String, String>,
    /// A word that is not used, and what is said instead.
    instead: BTreeMap<String, String>,
    /// Fields that have another type: `Strip::buttons`.
    other: BTreeMap<String, String>,
}

impl Words {
    fn read() -> Self {
        let text = std::fs::read_to_string(ui().join("kit/WORDS.md")).unwrap();
        let mut words = Self::default();
        let mut section = "";
        for line in text.lines() {
            if let Some(title) = line.strip_prefix("## ") {
                section = title;
            }
            // The head of a table has nothing between backticks.
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            let [_, first, second, ..] = cells[..] else {
                continue;
            };
            let first = first.split('`').skip(1).step_by(2).map(str::to_owned);
            let second = second.to_owned();
            match section {
                "Words" => words
                    .types
                    .extend(first.map(|it| (it, second.replace('`', "")))),
                "Words that are not used" => {
                    words.instead.extend(first.map(|it| (it, second.clone())));
                }
                "Where a word has another type" => {
                    words
                        .other
                        .extend(first.map(|it| (it, second.replace('`', ""))));
                }
                _ => {}
            }
        }
        words
    }
}

/// The fields and the methods that do not keep to the words.
fn other_words(kit: &[Source], words: &Words) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut used = BTreeSet::new();
    for source in kit {
        let file = &source.file;
        let components = source.with(&["Component"]);
        let types = source.outline.types.iter();
        for it in types.filter(|it| it.public && !it.is_enum) {
            for field in it.fields.iter().filter(|it| it.public) {
                let (name, of) = (&field.name, &field.of);
                let whole = format!("{}::{name}", it.name);
                if let Some(instead) = words.instead.get(name) {
                    wrong.push(format!(
                        "ui/kit/src/{file}: the field `{whole}` has a word that the kit does not \
                         use. Call it {instead}, see ui/kit/WORDS.md."
                    ));
                }
                // What is no component has types of its own, such as the key of a `KeyPress`.
                let Some(right) = words.types.get(name).filter(|_| !components.is_empty()) else {
                    continue;
                };
                used.insert(name.clone());
                let fits = of == right || *of == format!("Option<{right}>");
                match words.other.get(&whole) {
                    Some(other) if other == of && !fits => {
                        used.insert(whole);
                    }
                    Some(_) => wrong.push(format!(
                        "ui/kit/WORDS.md: `{whole}` is now `{of}`. Change or take away its line \
                         under \"Where a word has another type\"."
                    )),
                    None if fits => {}
                    None => wrong.push(format!(
                        "ui/kit/src/{file}: `{whole}` is `{of}`, but `{name}` is `{right}` in the \
                         whole kit. Give it that type, or another name if it says something else, \
                         see ui/kit/WORDS.md."
                    )),
                }
            }
        }
        for it in source.outline.functions.iter().filter(|it| it.public) {
            let on = it.on.as_deref().unwrap_or_default();
            if !components.contains(&on) {
                continue;
            }
            let takes = it.takes.iter().map(|(name, _)| name);
            for name in takes.chain([&it.name]) {
                if let Some(instead) = words.instead.get(name) {
                    wrong.push(format!(
                        "ui/kit/src/{file}: `{on}::{}` says `{name}`, a word that the kit does \
                         not use. Say {instead}, see ui/kit/WORDS.md.",
                        it.name
                    ));
                }
            }
        }
    }
    for word in words.types.keys().chain(words.other.keys()) {
        if !used.contains(word) {
            wrong.push(format!(
                "ui/kit/WORDS.md: no public field is called `{word}` any more. Take away its line."
            ));
        }
    }
    wrong
}

#[test]
fn fields_keep_to_the_words() {
    let words = Words::read();
    // The tables are found.
    assert_eq!(words.types["asleep"], "Reason");
    assert_eq!(words.instead["letter"], "`key`");
    assert_eq!(words.other["Strip::buttons"], "Vec<(Sign, bool)>");
    nothing(other_words(&kit(), &words));
}

#[test]
fn a_word_that_is_not_used_is_found() {
    let fan = "pub struct FanData { pub letter: Option<SharedString>, pub asleep: bool }
         impl Component for Fan {}
         impl Fan { pub fn disabled(self, actions: Vec<ButtonData>) -> Self { self } }";
    let wrong = other_words(&[Source::of("fan.rs", fan)], &Words::read());
    says(
        &wrong,
        &[
            "ui/kit/src/fan.rs: the field `FanData::letter` has a word that the kit does not \
             use. Call it `key`",
            "`FanData::asleep` is `bool`, but `asleep` is `Reason`",
            "`Fan::disabled` says `disabled`",
            "`Fan::disabled` says `actions`",
        ],
    );
}

/// The components that no test draws or asks.
fn untested(declared: &[Declared], tests: &[Vec<Token>]) -> Vec<String> {
    let mut wrong = Vec::new();
    for it in declared {
        let folder = it.path.split("::").nth(1).unwrap();
        let is_tested = |code: &Vec<Token>| {
            let brings = |at: usize| {
                let end = end_of(code, at, &[';']);
                let names = &code[at..end];
                reads(code, at, &["use", "kit", ":", ":", folder, ":", ":"])
                    && names.iter().any(|name| name.is(it.type_name()))
            };
            let times = code.iter().filter(|name| name.is(it.type_name())).count();
            (0..code.len()).any(brings) && times > 1
        };
        if !tests.iter().any(is_tested) {
            wrong.push(format!(
                "ui/kit/src/{}: no test has `{}` in it. Add one to ui/kit/tests/declared.rs that \
                 asks what it says of itself, and one to ui/kit/tests/components.rs if it \
                 reports something.",
                it.file(),
                it.type_name()
            ));
        }
    }
    wrong
}

#[test]
fn every_component_has_a_test() {
    let tests = files("kit/tests").into_iter();
    let tests: Vec<_> = tests.map(|(_, code)| tokens(&code)).collect();
    nothing(untested(&components(), &tests));
    says(
        &untested(&components()[..1], &[]),
        &["ui/kit/src/address.rs: no test has `Address` in it."],
    );
}
