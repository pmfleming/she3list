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
    /// The variants that others can name: `Piece`, `Away`.
    variants: Vec<(String, String)>,
    /// The functions that others can call on a type.
    functions: Vec<Function>,
    /// The functions, called by others or by this file, that give back something to draw,
    /// each with the types that it is given.
    drawing: Vec<(String, Vec<String>)>,
    /// What its head says of something that no one sees as a component: its name, and the
    /// component that draws it.
    drawn_by: Vec<(String, String)>,
    /// What is written so that this reader, and others, do not see it.
    hidden: Vec<String>,
}

/// The traits with which something is drawn.
const DRAWS: [&str; 4] = ["RenderOnce", "Render", "Element", "IntoElement"];

/// What a function that draws gives back, or makes of it.
const DRAWN: [&str; 8] = [
    "IntoElement",
    "AnyElement",
    "Div",
    "Stateful",
    "Svg",
    "Img",
    "Mark",
    "Drawing",
];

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

/// A type that is given by reference, without that.
fn bare(of: &Type) -> &Type {
    match of {
        Type::Reference(it) => bare(&it.elem),
        Type::Paren(it) => bare(&it.elem),
        Type::Group(it) => bare(&it.elem),
        of => of,
    }
}

/// Every name that is in a type.
fn names_in(of: &Type) -> Vec<String> {
    #[derive(Default)]
    struct Names(Vec<String>);
    impl<'a> Visit<'a> for Names {
        fn visit_ident(&mut self, it: &'a Ident) {
            self.0.push(plain(it));
        }
    }
    let mut names = Names::default();
    names.visit_type(of);
    names.0
}

/// What the head of a file says in lines such as "`Line` is drawn by `TextField`."
fn drawn_by(code: &str) -> Vec<(String, String)> {
    let head = code.lines().map_while(|line| line.strip_prefix("//!"));
    let head: Vec<&str> = head.collect();
    let head = head.join(" ");
    let parts: Vec<&str> = head.split('`').collect();
    let says = parts.windows(3).filter(|it| it[1].trim() == "is drawn by");
    says.map(|it| (it[0].to_owned(), it[2].to_owned()))
        .collect()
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
            drawn_by: drawn_by(code),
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

    fn add_drawing(
        &mut self,
        name: &str,
        visible: &Visibility,
        of: &syn::Signature,
        on: Option<&str>,
    ) {
        let syn::ReturnType::Type(_, gives) = &of.output else {
            return;
        };
        let draws = names_in(gives);
        let draws = draws.iter().any(|it| DRAWN.contains(&it.as_str()));
        if matches!(visible, Visibility::Inherited) || !draws {
            return;
        }
        let takes = of.inputs.iter().flat_map(|it| match it {
            syn::FnArg::Typed(it) => names_in(&it.ty),
            syn::FnArg::Receiver(_) => on.map(str::to_owned).into_iter().collect(),
        });
        self.drawing.push((name.to_owned(), takes.collect()));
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

    /// A trait under another name.
    fn visit_use_rename(&mut self, it: &'a syn::UseRename) {
        let (name, other) = (plain(&it.ident), plain(&it.rename));
        if DRAWS.contains(&name.as_str()) && other != "_" {
            self.hidden.push(format!("`{name}` is called `{other}`"));
        }
    }

    fn visit_item_fn(&mut self, it: &'a syn::ItemFn) {
        if !is_for_tests(&it.attrs) {
            self.add_drawing(&plain(&it.sig.ident), &it.vis, &it.sig, None);
            visit::visit_item_fn(self, it);
        }
    }

    /// A macro that writes what draws, and one that is told to.
    fn visit_item_macro(&mut self, it: &'a syn::ItemMacro) {
        let code = it.mac.tokens.to_string();
        let mut names = code.split(|it: char| !it.is_alphanumeric() && it != '_');
        if let Some(name) = names.find(|it| DRAWS.contains(it)) {
            self.hidden.push(format!("`{name}` is given to a macro"));
        }
    }

    fn visit_item_struct(&mut self, it: &'a syn::ItemStruct) {
        if is_public(&it.vis) {
            self.add_fields(&plain(&it.ident), &it.fields, false);
        }
    }

    fn visit_item_enum(&mut self, it: &'a syn::ItemEnum) {
        for variant in it.variants.iter().filter(|_| is_public(&it.vis)) {
            let (of, name) = (plain(&it.ident), plain(&variant.ident));
            let on = format!("{of}::{name}");
            self.variants.push((of, name));
            self.add_fields(&on, &variant.fields, true);
        }
    }

    fn visit_item_impl(&mut self, it: &'a syn::ItemImpl) {
        if is_for_tests(&it.attrs) {
            return;
        }
        let on = match bare(&it.self_ty) {
            Type::Path(on) => last(&on.path),
            _ => "a type without a name".into(),
        };
        if let Some((_, by, _)) = &it.trait_ {
            self.implemented.push((last(by), on.clone()));
        }
        for item in &it.items {
            let syn::ImplItem::Fn(function) = item else {
                continue;
            };
            let name = plain(&function.sig.ident);
            self.add_drawing(&name, &function.vis, &function.sig, Some(&on));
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
    // What holds something that others can set.
    let fields = kit.iter().flat_map(|it| &it.fields);
    let data = fields.filter_map(|it| it.whole.split_once("::"));
    let data = data.filter(|(_, name)| !name.contains("::"));
    let data: BTreeSet<&str> = data.map(|(on, _)| on).collect();
    for source in kit {
        let file = &source.file;
        let says = source.with(&["Component"]);
        let drawn: BTreeSet<&str> = source.with(&DRAWS).into_iter().collect();
        for hidden in &source.hidden {
            wrong.push(format!(
                "ui/kit/src/{file}: {hidden}. Write the trait out under its own name, so that \
                 what is drawn is found."
            ));
        }
        let draws = source.drawing.iter().filter(|_| says.is_empty());
        let draws = draws.filter(|(_, takes)| takes.iter().any(|it| data.contains(it.as_str())));
        let draws: BTreeSet<&str> = draws.map(|(name, _)| name.as_str()).collect();
        let by = |name: &str| source.drawn_by.iter().any(|(it, _)| it == name);
        for name in draws.iter().filter(|it| !by(it)) {
            wrong.push(format!(
                "ui/kit/src/{file}: `{name}` draws something from data, and nobody says what it \
                 is. Make a component of it, or say at the head of the file which one puts on \
                 what it is: \"`{name}` is drawn by `…`.\""
            ));
        }
        for (name, by) in &source.drawn_by {
            let is_there = drawn.contains(name.as_str()) || draws.contains(name.as_str());
            if !is_there || !declared.iter().any(|it| it.type_name() == by) {
                wrong.push(format!(
                    "ui/kit/src/{file}: its head says that `{name}` is drawn by `{by}`. There is \
                     no such thing to draw in the file, or no such component. Take it away."
                ));
            }
        }
        for name in drawn.iter().filter(|it| !says.contains(it) && !by(it)) {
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
        let holds = drawn.iter().any(|it| !by(it)) || !says.is_empty();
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
    // With data it is a picture of something.
    let data = "pub struct FlowData { pub share: f32 }";
    let wrong = undeclared(
        &[
            Source::of("flow.rs", &flow.replace("flow()", "flow(data: &FlowData)")),
            Source::of(
                "fan.rs",
                &format!("//! No component: it holds data.\n{data}"),
            ),
        ],
        &[],
    );
    says(
        &wrong,
        &["ui/kit/src/flow.rs: `flow` draws something from data, and nobody says what it is."],
    );
    assert_eq!(wrong.len(), 1);
    let of = "//! No component: it holds lines. `marks` is drawn by `Address`.
         pub struct Flow { pub share: f32 } impl Flow { pub(super) fn marks(&self) -> Vec<Mark> {} }";
    nothing(undeclared(&[Source::of("flow.rs", of)], &components()));
    let gone = of.replace("Address", "Nobody");
    says(
        &undeclared(&[Source::of("flow.rs", &gone)], &components()),
        &["its head says that `marks` is drawn by `Nobody`. There is no such thing"],
    );
    let both = Source::of("fan.rs", &format!("{flow} {fan}"));
    let wrong = undeclared(&[both], &[]);
    says(
        &wrong,
        &["ui/kit/src/fan.rs: it holds a component. Take away the line"],
    );
}

/// Each of these is drawn, and the last two hide it.
#[test]
fn a_component_that_is_written_another_way_is_found() {
    let drawn = [
        "impl gpui::IntoElement for Fan { fn into_element(self) {} }",
        "impl<T> gpui::Element for Fan<T> { fn paint(&mut self) {} }",
        "impl RenderOnce for &Fan { fn render(self) {} }",
        "impl RenderOnce for &'static mut (Fan) { fn render(self) {} }",
    ];
    for code in drawn {
        let wrong = undeclared(&[Source::of("fan.rs", code)], &[]);
        says(&wrong, &["`Fan` is drawn and does not say what it is."]);
    }
    let named = "use gpui::{App, RenderOnce as Drawn}; impl Drawn for Fan {}";
    let made = "macro_rules! draws { ($on:ty) => { impl gpui::RenderOnce for $on {} } }";
    let told = "draws!(RenderOnce, Fan);";
    for code in [named, made, told] {
        let wrong = undeclared(&[Source::of("fan.rs", code)], &[]);
        says(&wrong, &["Write the trait out under its own name"]);
    }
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
    assert_eq!(source.with(&DRAWS), ["Fan", "Blade"]);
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
    /// A name that no variant has, and what is said instead.
    no_variant: BTreeMap<String, String>,
    /// A word that is not used for one type: that type, and what is said instead.
    instead_for: BTreeMap<String, (String, String)>,
    /// Fields that have another type: `Strip::buttons`.
    other: BTreeMap<String, String>,
    /// Fields that are called as a share can be, and are none: `Area::left`.
    no_share: BTreeSet<String>,
    /// Fields and what methods take that have a word that is not used, and say something
    /// else with it: `Hand::Moved::held`, `Drawing::new::marks`.
    elsewhere: BTreeSet<String>,
    /// Fields that are a `bool` with a word of their own: `RowData::live`.
    bare: BTreeSet<String>,
    /// Fields of the engine that have a word that the kit does not use: `Bar::told`.
    engine: BTreeSet<String>,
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
                "Names that no variant has" => {
                    let all = first.map(|it| (it, second.clone()));
                    words.no_variant.extend(all);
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
                "Where a word that is not used says something else" => {
                    words.elsewhere.extend(first);
                }
                "Where a `bool` has a word of its own" => words.bare.extend(first),
                "Where the engine has a word that is not used" => words.engine.extend(first),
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
            let elsewhere = words.elsewhere.contains(whole);
            let instead = words.instead.get(name);
            if elsewhere && instead.is_some() {
                used.insert(whole.clone());
            }
            let has_line = elsewhere || words.is_bool(name) || words.other.contains_key(whole);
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
            if let Some(instead) = instead.filter(|_| !elsewhere) {
                wrong.push(format!(
                    "ui/kit/src/{file}: the field `{whole}` has a word that the kit does not \
                     use. Call it {instead}, see ui/kit/WORDS.md. If it says something else, \
                     say what there, under \"Where a word that is not used says something \
                     else\"."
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
        for (of, name) in &source.variants {
            if let Some(instead) = words.no_variant.get(name) {
                wrong.push(format!(
                    "ui/kit/src/{file}: `{of}::{name}` has a name that the kit does not use. \
                     Say {instead}, see ui/kit/WORDS.md."
                ));
            }
        }
        for it in &source.functions {
            if !components.contains(&it.on.as_str()) {
                continue;
            }
            let takes = (it.takes.iter()).map(|(name, of)| (name, words.instead_for(name, of)));
            for (name, for_it) in takes.chain([(&it.name, None)]) {
                let whole = match *name == it.name {
                    true => format!("{}::{name}", it.on),
                    false => format!("{}::{}::{name}", it.on, it.name),
                };
                let instead = words.instead.get(name);
                if instead.is_some() && words.elsewhere.contains(&whole) {
                    used.insert(whole);
                    continue;
                }
                if let Some(instead) = instead.or(for_it) {
                    wrong.push(format!(
                        "ui/kit/src/{file}: `{}::{}` says `{name}`, a word that the kit does \
                         not use. Say {instead}, see ui/kit/WORDS.md.",
                        it.on, it.name
                    ));
                }
            }
        }
    }
    let fields = (words.other.keys().chain(&words.no_share)).chain(&words.elsewhere);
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
    assert_eq!(words.no_variant["Running"], "`Busy`");
    assert_eq!(words.other["Strip::buttons"], "Vec<(Sign, bool)>");
    nothing(other_words(&kit(), &words));
}

/// The public fields and the variants of the engine that have a word that was put aside.
/// Its types are its own, so only the names are asked of.
fn engine_words(engine: &[Source], words: &Words) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut gone = words.engine.clone();
    for source in engine {
        let file = &source.file;
        for Field { whole, name, .. } in &source.fields {
            let Some(instead) = words.instead.get(name) else {
                continue;
            };
            if !gone.remove(whole) && !words.engine.contains(whole) {
                wrong.push(format!(
                    "ui/kit-core/src/core/{file}: the field `{whole}` has a word that the kit \
                     does not use. Call it {instead}. If it says something else, say what in \
                     ui/kit/WORDS.md, under \"Where the engine has a word that is not used\"."
                ));
            }
        }
        for (of, name) in &source.variants {
            if let Some(instead) = words.no_variant.get(name) {
                wrong.push(format!(
                    "ui/kit-core/src/core/{file}: `{of}::{name}` has a name that the kit does \
                     not use. Say {instead}, see ui/kit/WORDS.md."
                ));
            }
        }
    }
    wrong.extend(gone.iter().map(|whole| {
        format!(
            "ui/kit/WORDS.md: the engine has no public field `{whole}` with a word that is not \
             used. Take away its line."
        )
    }));
    wrong
}

#[test]
fn the_engine_keeps_to_the_words() {
    let core = sources::kit().join("../kit-core/src/core");
    let core = sources::files(&core, ".rs").into_iter();
    let engine: Vec<Source> = (core.map(|(file, code)| Source::of(&file, &code))).collect();
    // It is found, and so is its largest file.
    assert!(engine.iter().any(|it| it.file == "engine/mod.rs"));
    nothing(engine_words(&engine, &Words::read()));
}

#[test]
fn a_word_of_the_engine_that_was_put_aside_is_found() {
    let code = "pub enum Control { Pair { held: u8 }, Own { said: u8 } }
         pub struct Row { pub quiet: bool } pub struct Bar { pub told: bool }
         struct Inner { held: u8 } pub enum Work { Running }
         pub enum Act { Wrong(u8), Hold(u8) } pub enum Source { Held }
         pub enum Say { HeldMark { end: u8 } }";
    let words = Words {
        engine: ["Bar::told".into(), "Bar::dead".into()].into(),
        ..Words::read()
    };
    let wrong = engine_words(&[Source::of("field.rs", code)], &words);
    says(
        &wrong,
        &[
            "ui/kit-core/src/core/field.rs: the field `Control::Pair::held` has a word that the \
             kit does not use. Call it `editing`",
            "`Row::quiet` has a word that the kit does not use. Call it `away`",
            "`Work::Running` has a name that the kit does not use. Say `Busy`",
            "`Act::Wrong` has a name that the kit does not use. Say `Invalid`",
            "`Act::Hold` has a name that the kit does not use. Say `EditPart`",
            "`Source::Held` has a name that the kit does not use. Say `Editing`",
            "`Say::HeldMark` has a name that the kit does not use. Say `EditingEnd`",
            "the engine has no public field `Bar::dead`",
        ],
    );
    assert_eq!(wrong.len(), 8);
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

/// The words that the owner has put aside: a component that comes with one is found. Some are
/// found by their name, and some by a type that the word does not have.
#[test]
fn a_word_that_was_put_aside_is_found() {
    let fan = "pub struct FanData {
             pub title: SharedString, pub label: SharedString, pub marker: bool,
             pub held: Option<usize>, pub searching: bool, pub wrong: Option<usize>,
             pub quiet: bool, pub blocked: bool, pub faded: bool, pub dead: bool,
             pub picture: Vec<Piece>, pub things: Vec<Piece>, pub marks: Vec<Sign>,
             pub below: Vec<(f64, SharedString)>, pub told: Vec<(f64, SharedString)>,
             pub part: Part, pub locked: bool, pub mark: Option<SharedString>,
             pub parts: Vec<KeyPart>, pub state: Option<(SharedString, Option<Tone>)>,
         }
         pub enum Turns { Looking, Running, Lit, Dead, Blocked, Busy }";
    let wrong = other_words(&[Source::of("fan.rs", fan)], &Words::read());
    let by_name = [
        "title",
        "label",
        "marker",
        "held",
        "searching",
        "wrong",
        "quiet",
        "blocked",
        "faded",
        "dead",
        "picture",
        "things",
        "marks",
        "below",
        "told",
        "part",
    ];
    let by_name = by_name.map(|it| format!("the field `FanData::{it}` has a word that the kit"));
    let by_type = ["locked", "mark", "parts", "state"].map(|it| format!("`FanData::{it}` is no `"));
    let variants = ["Looking", "Running", "Lit", "Dead", "Blocked"];
    let variants = variants.map(|it| format!("`Turns::{it}` has a name that the kit does not use"));
    for asked in by_name.iter().chain(&by_type).chain(&variants) {
        says(&wrong, &[asked]);
    }
    assert!(!wrong.iter().any(|it| it.contains("Turns::Busy")));
}

/// One that says something else has a line, and a line is there for a field only.
#[test]
fn a_word_that_says_something_else_has_a_line() {
    let hand = "pub enum Hand { Moved { held: bool } } pub struct Fan { pub held: bool }";
    let hand = [Source::of("hand.rs", hand)];
    let words = Words {
        instead: [("held".into(), "`editing`".into())].into(),
        elsewhere: ["Hand::Moved::held".into()].into(),
        ..Words::default()
    };
    let wrong = other_words(&hand, &words);
    says(
        &wrong,
        &["the field `Fan::held` has a word that the kit does not use. Call it `editing`"],
    );
    assert!(!wrong.iter().any(|it| it.contains("Hand::Moved")));
    says(
        &other_words(&[], &words),
        &["no public field is called `Hand::Moved::held` any more"],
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

/// What the tests make or ask: `Fan::describe(…)`, `Fan::new(…)`, `Fan { … }`, `Fan(…)`, and
/// `words::<Fan>(…)` if that is a function for any component. Not what they only name.
#[derive(Default)]
struct Used {
    /// The functions that take the component as a type.
    asking: BTreeSet<String>,
    found: BTreeSet<String>,
}

impl Used {
    /// The type that this path begins with, if it is one and not a variant such as
    /// `Kind::Track`.
    fn add_type(&mut self, path: &syn::Path) {
        let mut names = path.segments.iter().map(|it| plain(&it.ident));
        let of = names.find(|it| it.starts_with(char::is_uppercase));
        self.found.extend(of);
    }
}

/// The functions of a test that are for any component.
#[derive(Default)]
struct Asking(BTreeSet<String>);

impl<'a> Visit<'a> for Asking {
    fn visit_signature(&mut self, it: &'a syn::Signature) {
        let bounds = it.generics.type_params().flat_map(|it| &it.bounds);
        let mut traits = bounds.filter_map(|it| match it {
            syn::TypeParamBound::Trait(it) => Some(last(&it.path)),
            _ => None,
        });
        if traits.any(|it| it == "Component") {
            self.0.insert(plain(&it.ident));
        }
    }
}

impl<'a> Visit<'a> for Used {
    fn visit_expr_call(&mut self, it: &'a syn::ExprCall) {
        if let syn::Expr::Path(called) = &*it.func {
            self.add_type(&called.path);
            let end = called.path.segments.last();
            let end = end.filter(|it| self.asking.contains(&plain(&it.ident)));
            if let Some(syn::PathArguments::AngleBracketed(given)) = end.map(|it| &it.arguments) {
                for given in &given.args {
                    if let syn::GenericArgument::Type(Type::Path(of)) = given {
                        self.found.insert(last(&of.path));
                    }
                }
            }
        }
        visit::visit_expr_call(self, it);
    }

    fn visit_expr_struct(&mut self, it: &'a syn::ExprStruct) {
        self.add_type(&it.path);
        visit::visit_expr_struct(self, it);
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
    let tests: Vec<_> = tests
        .iter()
        .map(|it| syn::parse_file(it).unwrap())
        .collect();
    let mut asking = Asking::default();
    tests.iter().for_each(|it| asking.visit_file(it));
    let mut used = Used {
        asking: asking.0,
        ..Used::default()
    };
    tests.iter().for_each(|it| used.visit_file(it));
    let missing = declared
        .iter()
        .filter(|it| !used.found.contains(it.type_name()));
    let wrong = missing.map(|it| {
        let (file, name) = (it.file(), it.type_name());
        // All charts are asked in one file.
        let of = file.split('/').next().unwrap_or(&file);
        let of = of.strip_suffix(".rs").unwrap_or(of);
        format!(
            "ui/kit/src/{file}: no test asks or draws `{name}`. Add one to \
             ui/kit/tests/declared/{of}.rs that asks `{name}::describe` what it says of itself, \
             and one to ui/kit/tests/components.rs if it reports something."
        )
    });
    wrong.collect()
}

#[test]
fn every_component_has_a_test() {
    let tests = files("tests");
    let tests: Vec<&str> = tests.iter().map(|(_, code)| code.as_str()).collect();
    nothing(untested(&components(), &tests));
}

#[test]
fn a_component_that_a_test_only_names_is_found() {
    let address = &components()[..1];
    let named = [
        "use kit::address::Address; fn none() {}",
        "fn size() { size_of::<Address>(); }",
        "fn of(it: &Address) {}",
        "fn kind() { Kind::Address { name, value }; Kind::Address(1); }",
    ];
    for test in named {
        says(
            &untested(address, &[test]),
            &[
                "ui/kit/src/address.rs: no test asks or draws `Address`. Add one to \
               ui/kit/tests/declared/address.rs",
            ],
        );
    }
    let asked = [
        "fn asks() { assert_eq!(Address::describe(&it).kind, 1); }",
        "fn draws() { Address::new(it) }",
        "fn draws() { kit::address::Address { of: 1 } }",
        "fn of<C: Component>(it: &C::Data) {} fn asks() { of::<Address>(&it) }",
    ];
    for test in asked {
        nothing(untested(address, &[test]));
    }
}
