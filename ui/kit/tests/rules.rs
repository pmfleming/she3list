//! The rules for what is in the kit that neither the compiler nor Clippy can hold, read
//! from its sources. `ui/kit/WRITING.md` says what each is for.
//!
//! A rule is a function from sources to what is wrong with them, so that it can be tried
//! on a source that breaks it. Every failure names the file and what to do.

mod sources;

use std::collections::{BTreeMap, BTreeSet};

use kit::declare::{Declared, components};
use syn::ext::IdentExt as _;
use syn::visit::{self, Visit};
use syn::{Attribute, Ident, Type, Visibility};

/// What is asked of a file. Its tests are left out.
#[derive(Default)]
struct Source {
    /// From `ui/kit/src`.
    file: String,
    /// It says at its head that it holds no component, and what else.
    says_none: bool,
    /// The traits that are implemented in it, with the type.
    implemented: Vec<(String, String)>,
    /// The fields that others can name.
    fields: Vec<Field>,
    /// The functions that others can call on a type.
    functions: Vec<Function>,
}

struct Field {
    /// `Strip::buttons`, or `Kind::Button::name` for one of an enum.
    whole: String,
    name: String,
    of: Type,
}

struct Function {
    on: String,
    name: String,
    /// What it takes, with the type.
    takes: Vec<(String, Type)>,
}

/// A name without the `r#` that lets it be a word of the language.
fn plain(name: &Ident) -> String {
    name.unraw().to_string()
}

/// The last name of a path: `RenderOnce` of `gpui::RenderOnce`.
fn last(path: &syn::Path) -> String {
    path.segments
        .last()
        .map_or_else(String::new, |it| plain(&it.ident))
}

fn is_public(of: &Visibility) -> bool {
    matches!(of, Visibility::Public(_))
}

fn is_for_tests(attributes: &[Attribute]) -> bool {
    attributes.iter().any(|it| {
        it.path().is_ident("cfg") && it.parse_args::<Ident>().is_ok_and(|what| what == "test")
    })
}

impl Source {
    fn of(file: &str, code: &str) -> Self {
        let parsed = syn::parse_file(code).unwrap_or_else(|wrong| panic!("{file}: {wrong}"));
        let mut source = Self {
            file: file.to_owned(),
            says_none: code
                .lines()
                .take_while(|line| line.starts_with("//!"))
                .any(|line| line.starts_with("//! No component: it holds ")),
            ..Self::default()
        };
        source.visit_file(&parsed);
        source
    }

    /// The types in it for which one of these traits is implemented.
    fn with(&self, traits: &[&str]) -> Vec<&str> {
        let all = self.implemented.iter();
        let found = all.filter(|(by, _)| traits.contains(&by.as_str()));
        found.map(|(_, on)| on.as_str()).collect()
    }

    fn add_fields(&mut self, on: &str, fields: &syn::Fields, all: bool) {
        for field in fields.iter().filter(|it| all || is_public(&it.vis)) {
            let Some(name) = field.ident.as_ref().map(plain) else {
                continue;
            };
            self.fields.push(Field {
                whole: format!("{on}::{name}"),
                name,
                of: field.ty.clone(),
            });
        }
    }
}

impl<'a> Visit<'a> for Source {
    fn visit_item_mod(&mut self, it: &'a syn::ItemMod) {
        if !is_for_tests(&it.attrs) {
            visit::visit_item_mod(self, it);
        }
    }

    fn visit_item_struct(&mut self, it: &'a syn::ItemStruct) {
        if is_public(&it.vis) {
            self.add_fields(&plain(&it.ident), &it.fields, false);
        }
    }

    fn visit_item_enum(&mut self, it: &'a syn::ItemEnum) {
        for variant in it.variants.iter().filter(|_| is_public(&it.vis)) {
            let on = format!("{}::{}", plain(&it.ident), plain(&variant.ident));
            self.add_fields(&on, &variant.fields, true);
        }
    }

    fn visit_item_impl(&mut self, it: &'a syn::ItemImpl) {
        if is_for_tests(&it.attrs) {
            return;
        }
        let Type::Path(on) = &*it.self_ty else {
            return visit::visit_item_impl(self, it);
        };
        let on = last(&on.path);
        if let Some((_, by, _)) = &it.trait_ {
            self.implemented.push((last(by), on.clone()));
        }
        for item in &it.items {
            let syn::ImplItem::Fn(function) = item else {
                continue;
            };
            if !is_public(&function.vis) {
                continue;
            }
            let takes = function.sig.inputs.iter().filter_map(|it| match it {
                syn::FnArg::Typed(it) => match &*it.pat {
                    syn::Pat::Ident(name) => Some((plain(&name.ident), (*it.ty).clone())),
                    _ => None,
                },
                syn::FnArg::Receiver(_) => None,
            });
            self.functions.push(Function {
                on: on.clone(),
                name: plain(&function.sig.ident),
                takes: takes.collect(),
            });
        }
        visit::visit_item_impl(self, it);
    }
}

/// Every file with code below a folder of the kit, by its name from there.
fn files(below: &str) -> Vec<(String, String)> {
    sources::files(&sources::kit().join(below), ".rs")
}

/// The files of the kit.
fn kit() -> Vec<Source> {
    let files = files("src").into_iter();
    files.map(|(file, code)| Source::of(&file, &code)).collect()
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
fn undeclared(kit: &[Source], declared: &[Declared]) -> Vec<String> {
    let mut wrong = Vec::new();
    for source in kit {
        let file = &source.file;
        let says = source.with(&["Component"]);
        let drawn = source.with(&["RenderOnce", "Render"]);
        for name in drawn.iter().filter(|it| !says.contains(it)) {
            wrong.push(format!(
                "ui/kit/src/{file}: `{name}` is drawn and does not say what it is. Write `impl \
                 Component for {name}` beside its `render`, draw it with `Said::put_on`, \
                 and name it in the `COMPONENTS` of the file. ui/kit/WRITING.md names the \
                 component to copy."
            ));
        }
        for name in &says {
            let is_it = |it: &&Declared| it.type_name() == *name && it.file() == *file;
            if !declared.iter().any(|it| is_it(&it)) {
                wrong.push(format!(
                    "ui/kit/src/{file}: `{name}` is a component that is not in the list. Name \
                     it in the `COMPONENTS` of the file, and the file in `components()` in \
                     ui/kit/src/declare.rs."
                ));
            }
        }
        let holds = !drawn.is_empty() || !says.is_empty();
        if !holds && !source.says_none {
            wrong.push(format!(
                "ui/kit/src/{file}: it holds no component. If that is right, say at its head \
                 `//! No component: it holds …`. If it is to hold one, write `impl Component` \
                 for what it draws, see ui/kit/WRITING.md."
            ));
        }
        if holds && source.says_none {
            wrong.push(format!(
                "ui/kit/src/{file}: it holds a component. Take away the line at its head that \
                 says it does not."
            ));
        }
    }
    let mut names = BTreeMap::new();
    for it in declared {
        // They are told apart by the name of their type alone.
        if let Some(other) = names.insert(it.type_name(), it) {
            wrong.push(format!(
                "ui/kit/src/{}: there is a `{}` in ui/kit/src/{} too. Call one of them something \
                 else.",
                it.file(),
                it.type_name(),
                other.file(),
            ));
        }
    }
    wrong
}

#[test]
fn every_component_is_declared() {
    nothing(undeclared(&kit(), &components()));
}

/// As it is when a component arrives that was written before there was the rule.
#[test]
fn a_component_that_is_not_declared_is_found() {
    let fan = "pub struct Fan; impl RenderOnce for Fan { fn render(self) {} }";
    let wrong = undeclared(&[Source::of("fan.rs", fan)], &[]);
    says(
        &wrong,
        &[
            "ui/kit/src/fan.rs: `Fan` is drawn and does not say what it is.",
            "Write `impl Component for Fan`",
        ],
    );
    assert_eq!(wrong.len(), 1);

    let said = format!("{fan} impl Component for Fan {{}}");
    let wrong = undeclared(&[Source::of("fan.rs", &said)], &[]);
    says(&wrong, &["`Fan` is a component that is not in the list"]);

    let flow = "pub fn flow() -> Vec<Mark> { vec![] }";
    let wrong = undeclared(&[Source::of("chart/flow.rs", flow)], &[]);
    says(
        &wrong,
        &["ui/kit/src/chart/flow.rs: it holds no component. If that is right, say at its head"],
    );
    let flow = format!("//! A flow.\n//!\n//! No component: it holds lines.\n{flow}");
    nothing(undeclared(&[Source::of("flow.rs", &flow)], &[]));
    let both = Source::of("fan.rs", &format!("{flow} {fan}"));
    let wrong = undeclared(&[both], &[]);
    says(
        &wrong,
        &["ui/kit/src/fan.rs: it holds a component. Take away the line"],
    );
}

/// However it is written, and not what only looks like it.
#[test]
fn a_source_is_read_as_the_compiler_reads_it() {
    let written = "
        /* impl RenderOnce for Gone {} /* nor this */ */
        mod inner {
            impl<T: Into<Word>> gpui::RenderOnce for super::Fan<T> where T: Clone {
                fn render(self) { struct Blade; impl Render for Blade {} }
            }
        }
        const TEXT: &str = \"impl RenderOnce for Text {}\";
        pub struct Fan<T> { pub r#type: Option<T>, speed: u8 }
        #[cfg(test)]
        mod tests { impl RenderOnce for Stage {} }
    ";
    let source = Source::of("fan.rs", written);
    assert_eq!(source.with(&["RenderOnce", "Render"]), ["Fan", "Blade"]);
    let fields = source.fields.iter().map(|it| it.whole.as_str());
    assert_eq!(fields.collect::<Vec<_>>(), ["Fan::type"]);
}

/// What `WORDS.md` lays down.
#[derive(Default)]
struct Words {
    /// A word and its type.
    types: BTreeMap<String, String>,
    /// A word that is not used, and what is said instead.
    instead: BTreeMap<String, String>,
    /// A word that is not used for one type: that type, and what is said instead.
    instead_for: BTreeMap<String, (String, String)>,
    /// Fields that have another type: `Strip::buttons`.
    other: BTreeMap<String, String>,
    /// Fields that are called as a share can be, and are none: `Area::left`.
    no_share: BTreeSet<String>,
    /// Fields that are a `bool` with a word of their own: `RowData::gone`.
    bare: BTreeSet<String>,
}

impl Words {
    fn read() -> Self {
        let text = std::fs::read_to_string(sources::kit().join("WORDS.md")).unwrap();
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
            let third = cells.get(3).copied().unwrap_or_default();
            let first = first.split('`').skip(1).step_by(2).map(str::to_owned);
            let second = second.to_owned();
            match section {
                "Words" => words
                    .types
                    .extend(first.map(|it| (it, second.replace('`', "")))),
                "Words that are not used" => {
                    words.instead.extend(first.map(|it| (it, second.clone())));
                }
                "Words that are not used for a share" => {
                    let of = (second.replace('`', ""), third.to_owned());
                    words.instead_for.extend(first.map(|it| (it, of.clone())));
                }
                "Where a word has another type" => {
                    words
                        .other
                        .extend(first.map(|it| (it, second.replace('`', ""))));
                }
                "Where such a word is no share" => words.no_share.extend(first),
                "Where a `bool` has a word of its own" => words.bare.extend(first),
                _ => {}
            }
        }
        words
    }

    /// What is said instead of this word for something of this type, if it is one of
    /// those that are not used for that type.
    fn instead_for(&self, name: &str, of: &Type) -> Option<&String> {
        let (written, instead) = self.instead_for.get(name)?;
        is_or_may_be(of, written).then_some(instead)
    }

    /// Whether the kit has this word for a `bool`.
    fn is_bool(&self, name: &str) -> bool {
        self.types.get(name).is_some_and(|it| it == "bool")
    }
}

/// Whether a field has the type that is written so.
fn is_type(of: &Type, written: &str) -> bool {
    *of == syn::parse_str::<Type>(written).unwrap_or_else(|_| panic!("{written} is no type"))
}

/// The same for one that can be missing as well.
fn is_or_may_be(of: &Type, written: &str) -> bool {
    is_type(of, written) || is_type(of, &format!("Option<{written}>"))
}

/// The fields and the methods that do not keep to the words, in whichever file they are.
fn other_words(kit: &[Source], words: &Words) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut used = BTreeSet::new();
    for source in kit {
        let file = &source.file;
        let components = source.with(&["Component"]);
        for Field { whole, name, of } in &source.fields {
            let no_share = words.no_share.contains(whole);
            let for_it = words.instead_for(name, of);
            if no_share && for_it.is_some() {
                used.insert(whole.clone());
            }
            let for_it = for_it.filter(|_| !no_share);
            if for_it.is_some() {
                wrong.push(format!(
                    "ui/kit/src/{file}: the field `{whole}` has a word that the kit does not \
                     use for how much of a whole. If it is that, call it `share`. If it is \
                     something else, say what in ui/kit/WORDS.md, under \"Where such a word is \
                     no share\"."
                ));
            }
            let has_line = words.is_bool(name) || words.other.contains_key(whole);
            if is_or_may_be(of, "bool") && !has_line {
                if words.bare.contains(whole) {
                    used.insert(whole.clone());
                } else {
                    wrong.push(format!(
                        "ui/kit/src/{file}: `{whole}` is a `bool`. If it says that something \
                         cannot be used now, call it `asleep` and let it hold the `Reason`. \
                         Else say what it means in ui/kit/WORDS.md, under \"Where a `bool` has \
                         a word of its own\"."
                    ));
                }
            }
            if let Some(instead) = words.instead.get(name) {
                wrong.push(format!(
                    "ui/kit/src/{file}: the field `{whole}` has a word that the kit does not \
                     use. Call it {instead}, see ui/kit/WORDS.md."
                ));
            }
            let Some(right) = words.types.get(name) else {
                continue;
            };
            used.insert(name.clone());
            let fits = is_or_may_be(of, right);
            match words.other.get(whole) {
                Some(other) if is_type(of, other) && !fits => {
                    used.insert(whole.clone());
                }
                Some(_) => wrong.push(format!(
                    "ui/kit/WORDS.md: `{whole}` has another type now. Change or take away its \
                     line under \"Where a word has another type\"."
                )),
                None if fits => {}
                None => wrong.push(format!(
                    "ui/kit/src/{file}: `{whole}` is no `{right}`, as `{name}` is in the whole \
                     kit. Give it that type, or another name if it says something else, see \
                     ui/kit/WORDS.md."
                )),
            }
        }
        for it in &source.functions {
            if !components.contains(&it.on.as_str()) {
                continue;
            }
            let takes = (it.takes.iter()).map(|(name, of)| (name, words.instead_for(name, of)));
            for (name, for_it) in takes.chain([(&it.name, None)]) {
                if let Some(instead) = words.instead.get(name).or(for_it) {
                    wrong.push(format!(
                        "ui/kit/src/{file}: `{}::{}` says `{name}`, a word that the kit does \
                         not use. Say {instead}, see ui/kit/WORDS.md.",
                        it.on, it.name
                    ));
                }
            }
        }
    }
    let fields = words.other.keys().chain(&words.no_share);
    for word in words.types.keys().chain(fields).chain(&words.bare) {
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
    assert_eq!(words.instead_for["now"].1, "`share`");
    assert_eq!(words.other["Strip::buttons"], "Vec<(Sign, bool)>");
    nothing(other_words(&kit(), &words));
}

#[test]
fn a_word_that_is_not_used_is_found() {
    let fan = "pub struct FanData { pub letter: Option<SharedString>, pub asleep: bool }
         pub enum Blade { Still { reason: u8 }, Turns { asleep: bool, name: SharedString } }
         impl Component for Fan {}
         impl Fan { pub fn disabled(self, actions: Vec<ButtonData>) -> Self { self } }";
    let wrong = other_words(&[Source::of("fan.rs", fan)], &Words::read());
    says(
        &wrong,
        &[
            "ui/kit/src/fan.rs: the field `FanData::letter` has a word that the kit does not \
             use. Call it `key`",
            "`FanData::asleep` is no `Reason`",
            "the field `Blade::Still::reason` has a word",
            "`Blade::Turns::asleep` is no `Reason`",
            "`Fan::disabled` says `disabled`",
            "`Fan::disabled` says `actions`",
        ],
    );
}

/// Words that say something else as well are told apart by the type.
#[test]
fn a_share_with_another_name_is_found() {
    let fan = "pub struct FanData { pub left: f32, pub level: SharedString, pub at: usize }
         pub enum Blade { Turns { now: Option<f32>, share: Option<f32> }, Stands(f32) }
         pub struct Area { pub left: Pixels }";
    let drawn = "impl Component for Fan {}
         impl Fan { pub fn turned(self, progress: f32, now: u64) -> Self { self } }";
    let both = format!("{fan} {drawn}");
    let words = Words {
        instead_for: Words::read().instead_for,
        ..Words::default()
    };
    let wrong = other_words(&[Source::of("fan.rs", &both)], &words);
    says(
        &wrong,
        &[
            "the field `FanData::left` has a word that the kit does not use for how much of a \
             whole. If it is that, call it `share`. If it is something else, say what",
            "the field `Blade::Turns::now` has a word",
            "`Fan::turned` says `progress`",
        ],
    );
    assert_eq!(wrong.len(), 3);
    // Also in a file without a component, and not where a line says what it is.
    let words = Words {
        no_share: ["FanData::left", "Blade::Turns::now"]
            .map(Into::into)
            .into(),
        ..words
    };
    nothing(other_words(&[Source::of("area.rs", fan)], &words));
    says(
        &other_words(&[], &words),
        &["no public field is called `FanData::left` any more"],
    );
}

/// What sleeps could be a `bool` by any other name, and in a file without a component.
#[test]
fn a_bool_without_a_line_is_found() {
    let fan = "pub struct FanData { pub resting: bool, pub dimmed: Option<bool>, pub busy: bool }
         pub struct Blade { pub asleep: bool, turned: bool }";
    let words = Words {
        types: Words::read().types,
        ..Words::default()
    };
    let found = |words: &Words| -> Vec<String> {
        let wrong = other_words(&[Source::of("fan.rs", fan)], words).into_iter();
        wrong.filter(|it| it.contains("src/fan.rs")).collect()
    };
    let wrong = found(&words);
    says(
        &wrong,
        &[
            "`FanData::resting` is a `bool`. If it says that something cannot be used now, \
             call it `asleep` and let it hold the `Reason`.",
            "`FanData::dimmed` is a `bool`",
            "`Blade::asleep` is no `Reason`",
        ],
    );
    let bare = ["FanData::resting", "FanData::dimmed", "Blade::asleep"];
    let words = Words {
        bare: bare.map(Into::into).into(),
        ..words
    };
    says(&found(&words), &["`Blade::asleep` is no `Reason`"]);
    assert_eq!(found(&words).len(), 1, "a line does not let anything sleep");
}

/// The names that a test uses, without what it only brings in.
#[derive(Default)]
struct Used(BTreeSet<String>);

impl<'a> Visit<'a> for Used {
    fn visit_path(&mut self, path: &'a syn::Path) {
        let names = path.segments.iter().map(|it| plain(&it.ident));
        self.0.extend(names);
        visit::visit_path(self, path);
    }

    /// What a macro is given is read as well, if it is made of expressions.
    fn visit_macro(&mut self, it: &'a syn::Macro) {
        use syn::punctuated::Punctuated;
        let given = it.parse_body_with(Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated);
        for it in given.into_iter().flatten() {
            self.visit_expr(&it);
        }
    }
}

/// The components that no test draws or asks.
fn untested(declared: &[Declared], tests: &[&str]) -> Vec<String> {
    let mut used = Used::default();
    for test in tests {
        used.visit_file(&syn::parse_file(test).unwrap());
    }
    let missing = declared
        .iter()
        .filter(|it| !used.0.contains(it.type_name()));
    let wrong = missing.map(|it| {
        format!(
            "ui/kit/src/{}: no test has `{}` in it. Add one in ui/kit/tests/declared that \
             asks what it says of itself, and one to ui/kit/tests/components.rs if it reports \
             something.",
            it.file(),
            it.type_name()
        )
    });
    wrong.collect()
}

#[test]
fn every_component_has_a_test() {
    let tests = files("tests");
    let tests: Vec<&str> = tests.iter().map(|(_, code)| code.as_str()).collect();
    nothing(untested(&components(), &tests));
    let only_brought_in = "use kit::address::Address; fn none() {}";
    says(
        &untested(&components()[..1], &[only_brought_in]),
        &["ui/kit/src/address.rs: no test has `Address` in it."],
    );
}
