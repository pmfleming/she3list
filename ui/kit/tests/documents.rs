//! `ui/kit/COMPONENTS.md` is written here, from the declarations and the sources.
//!
//! ```sh
//! KIT_KEEP=1 ./dev cargo test --locked -p kit --test documents
//! ```
//!
//! writes it again. Without `KIT_KEEP` the test fails if the file is not what would be
//! written.

mod source;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::ops::Range;

use kit::declare::{Declared, components};
use source::outline::{Function, Type};
use source::{Outline, Token, end_of, line, reads, ui};

const HEAD: &str = "\
# The components of the kit

This file is written from the sources. Nothing is changed here by hand: change the
comments, the `describe` or the `SCENES` of a component, and run

```sh
KIT_KEEP=1 ./dev cargo test --locked -p kit --test documents
```

How a component is written is in [WRITING.md](WRITING.md), and which words it takes in
[WORDS.md](WORDS.md). `Id`, `Part`, `Spot`, `Event` and `Reporter` are in
[seam.rs](src/seam.rs), `Sign`, `Art` and `Icon` in [icons.rs](src/icons.rs), and `Hue` in
[tokens.rs](src/tokens.rs). `nix run .#gallery -- <scene>` shows a scene.
";

/// Everything that is written from.
struct Kit {
    components: Vec<Declared>,
    /// By the name from `ui/kit/src`.
    files: BTreeMap<String, Outline>,
}

/// A kind in a `describe`, with what is said of it.
#[derive(Default)]
struct Said {
    kind: String,
    states: Vec<String>,
    sleeps: bool,
    reports: Option<String>,
}

/// A comment as it stands in a document.
fn plain(doc: &str) -> String {
    let doc = doc.replace("\n\n", "\n").replace('\n', " ");
    let doc = doc.replace("[`crate::", "[`");
    doc.replace("[`", "`").replace("`]", "`")
}

/// The same in a table.
fn cell(doc: &str) -> String {
    plain(doc).replace('|', "\\|")
}

/// What a comment says first.
fn first_sentence(doc: &str) -> String {
    let doc = plain(doc);
    match doc.split_once(". ") {
        Some((first, _)) => format!("{first}."),
        None => doc,
    }
}

/// `code` between backticks, or nothing.
fn code(code: &str) -> String {
    let code = code.trim().replace('|', "\\|");
    if code.is_empty() {
        code
    } else {
        format!("`{code}`")
    }
}

/// `[a, b]` between backticks each.
fn listed(names: &[String]) -> String {
    let names = names.iter().map(|it| code(it));
    names.collect::<Vec<_>>().join(", ")
}

/// The functions of a file that this one calls, and itself, in the order of their calls.
fn with_called<'a>(outline: &'a Outline, from: &'a Function) -> Vec<&'a Function> {
    let mut found = vec![from];
    let mut at = 0;
    while let Some(function) = found.get(at) {
        let body = outline.body(function);
        for at in 1..body.len().saturating_sub(1) {
            let Token::Word(name) = &body[at] else {
                continue;
            };
            let elsewhere = body[at - 1] == Token::Mark(':');
            let mine = at >= 3 && body[at - 3].is("Self");
            if body[at + 1] != Token::Mark('(') || elsewhere && !mine {
                continue;
            }
            let called = outline.functions.iter();
            let called = called.filter(|it| it.by.is_none() && it.name == *name);
            for it in called {
                if !found.iter().any(|known| known.body == it.body) {
                    found.push(it);
                }
            }
        }
        at += 1;
    }
    found
}

/// The names after `State::`, `Spot::` and the like, each once.
fn after(tokens: &[Token], of: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for at in 0..tokens.len().saturating_sub(3) {
        if reads(tokens, at, &[of, ":", ":"]) {
            let name = line(&tokens[at + 3..at + 4]);
            if !found.contains(&name) {
                found.push(name);
            }
        }
    }
    found
}

/// What is given to `.name(…)`.
fn given(tokens: &[Token], name: &str) -> Option<Range<usize>> {
    let at = (0..tokens.len()).find(|at| reads(tokens, *at, &[".", name, "("]))?;
    Some(at + 3..end_of(tokens, at + 3, &[]))
}

/// `data.id` as `id`.
fn without_owner(tokens: &[Token]) -> Vec<Token> {
    let is_owner = |at: &usize| {
        matches!(tokens[*at], Token::Word(_)) && tokens.get(at + 1) == Some(&Token::Mark('.'))
    };
    let after_owner = |at: &usize| *at > 0 && is_owner(&(at - 1));
    let kept = (0..tokens.len()).filter(|at| !is_owner(at) && !after_owner(at));
    kept.map(|at| tokens[at].clone()).collect()
}

impl Kit {
    fn read() -> Self {
        let components = components();
        let mut files = BTreeMap::new();
        let from_declare = ["declare.rs".to_owned()];
        for file in components.iter().map(Declared::file).chain(from_declare) {
            let text = std::fs::read_to_string(ui().join("kit/src").join(&file)).unwrap();
            files.insert(file, Outline::of(&text));
        }
        Self { components, files }
    }

    fn outline(&self, of: &Declared) -> &Outline {
        &self.files[&of.file()]
    }

    fn function(&self, of: &Declared, name: &str) -> Option<&Function> {
        let functions = &self.outline(of).functions;
        let is_it = |it: &&Function| {
            it.name == name && it.by.is_some() && it.on.as_deref() == Some(of.type_name())
        };
        functions.iter().find(is_it)
    }

    /// What it is for: the first sentence over its type.
    fn purpose(&self, of: &Declared) -> String {
        let (file, name) = (of.file(), of.type_name());
        let doc = first_sentence(&self.outline(of).named(name).unwrap().doc);
        assert!(
            !doc.is_empty() && !doc.starts_with("Draws a `") && !doc.starts_with("Draws an `"),
            "ui/kit/src/{file}: the comment over `{name}` has to begin with a sentence that says \
             what the component is for. What it is drawn from comes after it."
        );
        doc
    }

    /// What its `describe` says: the kinds of its parts in their order, and its own last.
    fn said(&self, of: &Declared) -> Vec<Said> {
        let outline = self.outline(of);
        let describe = self.function(of, "describe").unwrap();
        let bodies = with_called(outline, describe);
        let body: Vec<Token> = bodies
            .iter()
            .flat_map(|it| outline.body(it))
            .cloned()
            .collect();
        let begins = |at: &usize| reads(&body, *at, &["Kind", ":", ":"]);
        let starts: Vec<usize> = (0..body.len()).filter(begins).collect();
        let ends = starts.iter().skip(1).copied().chain([body.len()]);
        let pieces = starts.iter().zip(ends);
        let said: Vec<Said> = pieces
            .map(|(from, to)| said(&body[*from..to], &body))
            .collect();
        assert!(
            !said.is_empty(),
            "ui/kit/src/{}: the `describe` of `{}` names no `Kind`.",
            of.file(),
            of.type_name()
        );
        said
    }

    /// The types of its file that somebody who uses it has to know, in the order in which
    /// they are met.
    fn types(&self, of: &Declared) -> Vec<&Type> {
        let outline = self.outline(of);
        let describe = self.function(of, "describe").unwrap();
        let data = describe.takes[0].1.trim_start_matches('&');
        let data = if data == "Self" { of.type_name() } else { data };
        let mut found: Vec<&Type> = Vec::new();
        let mut names = vec![of.type_name().to_owned(), data.to_owned()];
        names.extend(emitted(outline, of.type_name()));
        let mut at = 0;
        while at < names.len() {
            let it = outline.named(&names[at]).filter(|it| it.public);
            at += 1;
            let Some(it) = it.filter(|it| !found.iter().any(|known| known.name == it.name)) else {
                continue;
            };
            let fields = it.fields.iter().filter(|field| it.is_enum || field.public);
            let mut uses: Vec<&str> = fields.map(|field| field.of.as_str()).collect();
            for call in calls(outline, &it.name) {
                uses.extend(call.takes.iter().map(|(_, of)| of.as_str()));
            }
            let words = uses.iter().flat_map(|of| source::tokens(of));
            names.extend(words.filter_map(|it| match it {
                Token::Word(word) => Some(word),
                _ => None,
            }));
            found.push(it);
        }
        found
    }

    /// The line of the index.
    fn entry(&self, of: &Declared) -> String {
        let (file, name) = (of.file(), of.type_name());
        let said = self.said(of);
        let scenes: Vec<String> = of.scenes.iter().map(|it| (*it).to_owned()).collect();
        format!(
            "| [`{name}`](#{}) | {} | {} | [{file}](src/{file}) | {} |\n",
            name.to_lowercase(),
            said.last().unwrap().kind,
            self.purpose(of).replace('|', "\\|"),
            listed(&scenes),
        )
    }

    fn section(&self, of: &Declared) -> String {
        let (file, name) = (of.file(), of.type_name());
        let outline = self.outline(of);
        let own = outline.named(name).unwrap();
        let mut text = format!("\n## {name}\n\n{}\n\n", plain(&own.doc));
        let said = self.said(of);
        for (at, it) in said.iter().rev().enumerate() {
            let kind = &it.kind;
            text += &if at == 0 {
                format!("- It is a `Kind::{kind}`")
            } else {
                format!("- A part of it is a `Kind::{kind}`")
            };
            if let Some(reports) = &it.reports {
                write!(text, ", and reports {reports}").unwrap();
            }
            text += ".";
            if !it.states.is_empty() {
                write!(text, " States: {}.", listed(&it.states)).unwrap();
            }
            if it.sleeps {
                let asleep = outline.types.iter().flat_map(|it| &it.fields);
                let told = asleep
                    .filter(|it| it.name == "asleep")
                    .all(|it| it.of != "bool");
                text += if told {
                    " It can sleep, and says why."
                } else {
                    " It can sleep, but is not told why."
                };
            }
            text += "\n";
        }
        text += &self.hand(of);
        if let Some(event) = emitted(outline, name) {
            writeln!(text, "- It tells its owner of a `{event}`.").unwrap();
        }
        writeln!(
            text,
            "- In [{file}](src/{file}), and called \"{}\".",
            of.name
        )
        .unwrap();

        let (here, before): (Vec<&Type>, Vec<&Type>) = self
            .types(of)
            .into_iter()
            .partition(|it| self.is_under(&file, &it.name) == Some(name));
        for it in here {
            text += &self.table(&file, it, it.name == name, calls(outline, &it.name));
        }
        if let Some(first) = before.first() {
            let names: Vec<String> = before.iter().map(|it| it.name.clone()).collect();
            let section = self.is_under(&file, &first.name).unwrap();
            let at = section.to_lowercase();
            writeln!(text, "\nSee [{section}](#{at}) for {}.", listed(&names)).unwrap();
        }
        text
    }

    /// The component under which a type of this file is shown: the first that has it.
    fn is_under(&self, file: &str, name: &str) -> Option<&'static str> {
        let in_file = self.components.iter().filter(|it| it.file() == file);
        let mut having = in_file.filter(|it| self.types(it).iter().any(|it| it.name == name));
        having.next().map(Declared::type_name)
    }

    /// A type between backticks, as a link if what it is made of is shown elsewhere.
    fn link(&self, file: &str, of: &str) -> String {
        let text = code(of);
        let elsewhere = source::tokens(of).into_iter().find_map(|it| {
            let Token::Word(word) = it else { return None };
            let mut others: Vec<String> = self.components.iter().map(Declared::file).collect();
            others.dedup();
            // Two files may each have a type of this name, and then nobody knows which.
            let has = |it: &String| self.files[it].named(&word).is_some_and(|it| it.public);
            let found: Vec<&String> = others.iter().filter(|it| has(it)).collect();
            match found[..] {
                [only] if only != file => self.is_under(only, &word),
                _ => None,
            }
        });
        match elsewhere {
            Some(section) => format!("[{text}](#{})", section.to_lowercase()),
            None => text,
        }
    }

    /// A type with its fields and what can be called on it.
    fn table(&self, file: &str, it: &Type, is_component: bool, calls: Vec<&Function>) -> String {
        let name = &it.name;
        let mut text = String::new();
        if !is_component {
            write!(text, "\n**`{name}`** {}\n", plain(&it.doc)).unwrap();
        }
        let fields = it.fields.iter().filter(|field| it.is_enum || field.public);
        let mut rows = fields.peekable();
        if rows.peek().is_some() {
            text += if it.is_enum {
                "\n| Value | Holds | What it says |\n|---|---|---|\n"
            } else {
                "\n| Field | Type | What it says |\n|---|---|---|\n"
            };
        }
        for field in rows {
            let of = field.of.trim();
            let held = of.strip_prefix('(').and_then(|of| of.strip_suffix(')'));
            let of = held.filter(|_| it.is_enum).unwrap_or(of);
            writeln!(
                text,
                "| {} | {} | {} |",
                code(&field.name),
                self.link(file, of),
                cell(&field.doc)
            )
            .unwrap();
        }
        if !calls.is_empty() {
            text += "\n| Call | What it does |\n|---|---|\n";
        }
        for call in calls {
            let takes = call.takes.iter().map(|(name, of)| format!("{name}: {of}"));
            let takes = takes.collect::<Vec<_>>().join(", ");
            let call_it = code(&format!("{name}::{}({takes})", call.name));
            writeln!(text, "| {call_it} | {} |", cell(&call.doc)).unwrap();
        }
        text
    }

    /// What the hand can do on it beside a press.
    fn hand(&self, of: &Declared) -> String {
        let outline = self.outline(of);
        let Some(render) = self.function(of, "render") else {
            return String::new();
        };
        let called = with_called(outline, render);
        let tracks = called.iter().filter_map(|it| {
            let body = outline.body(it);
            Some(line(&body[given(body, "track")?]))
        });
        let tracks: BTreeSet<String> = tracks.collect();
        let mut text = String::new();
        for track in tracks {
            text += if track.ends_with("true") {
                "- The hand can drag on its picture and point at a place in it: it reports \
                 `Event::Grab` and `Event::Over`.\n"
            } else {
                "- The hand can drag on its line: it reports `Event::Grab`.\n"
            };
        }
        text
    }
}

/// One kind with what is said of it up to the next one. `body` is the whole of `describe`.
fn said(piece: &[Token], body: &[Token]) -> Said {
    let reports = given(piece, "reports").map(|given| {
        let given = without_owner(&piece[given]);
        let text = line(&given);
        if !text.starts_with("Part") {
            return format!("the `Part` in its `{text}`");
        }
        // Where the place is a variable, these are what it can be.
        let places = after(body, "Spot")
            .into_iter()
            .map(|it| format!("Spot::{it}"));
        let places: Vec<String> = places.collect();
        if given.iter().any(|it| it.is("spot")) {
            format!("`{text}` with {}", listed(&places))
        } else {
            format!("`{text}`")
        }
    });
    Said {
        kind: line(&piece[3..4]),
        states: after(piece, "State"),
        sleeps: given(piece, "asleep").is_some(),
        reports,
    }
}

/// The type of the events that an entity tells its owner of.
fn emitted(outline: &Outline, name: &str) -> Option<String> {
    let code = &outline.code;
    let at = (0..code.len()).find(|at| {
        reads(code, *at, &["EventEmitter", "<"]) && reads(code, at + 3, &[">", "for", name])
    })?;
    Some(line(&code[at + 2..at + 3]))
}

/// What can be called on a type.
fn calls<'a>(outline: &'a Outline, name: &str) -> Vec<&'a Function> {
    let all = outline.functions.iter();
    let its = all.filter(|it| it.public && it.by.is_none() && it.on.as_deref() == Some(name));
    its.collect()
}

/// The kinds with the roles that `Kind::role` gives them.
fn kinds(declare: &Outline) -> String {
    let role = declare
        .functions
        .iter()
        .find(|it| it.name == "role")
        .unwrap();
    let body = declare.body(role);
    let mut roles: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut waiting: Vec<String> = Vec::new();
    for at in 0..body.len() {
        let name = || line(&body[at + 3..at + 4]);
        if reads(body, at, &["Self", ":", ":"]) {
            waiting.push(name());
        } else if reads(body, at, &["Role", ":", ":"]) {
            for kind in waiting.drain(..) {
                roles.entry(kind).or_default().push(name());
            }
        }
    }
    let mut text = String::from(
        "\n## Kinds\n\nWhat a thing can be, what has to be known of it, and what assistive \
         technology is told\nthat it is. They are in [declare.rs](src/declare.rs).\n\n\
         | Kind | What it is | What is known of it | Role |\n|---|---|---|---|\n",
    );
    for kind in &declare.named("Kind").unwrap().fields {
        let role = roles.get(&kind.name).map(|it| listed(it));
        writeln!(
            text,
            "| {} | {} | {} | {} |",
            code(&kind.name),
            cell(&kind.doc),
            code(&kind.of),
            role.unwrap_or_else(|| "It is not told.".into()),
        )
        .unwrap();
    }
    text
}

fn states(declare: &Outline) -> String {
    let mut text = String::from(
        "\n## States\n\nWhat can be true of a thing beside what its kind holds.\n\n\
         | State | What it says |\n|---|---|\n",
    );
    for state in &declare.named("State").unwrap().fields {
        writeln!(text, "| {} | {} |", code(&state.name), cell(&state.doc)).unwrap();
    }
    text
}

fn written() -> String {
    let kit = Kit::read();
    let mut text = String::from(HEAD);
    text += "\n## Index\n\n| Component | Kind | What it is for | File | Scenes |\n\
             |---|---|---|---|---|\n";
    for it in &kit.components {
        text += &kit.entry(it);
    }
    let declare = &kit.files["declare.rs"];
    text += &kinds(declare);
    text += &states(declare);
    for it in &kit.components {
        text += &kit.section(it);
    }
    text
}

#[test]
fn components_md_is_what_the_sources_say() {
    let path = ui().join("kit/COMPONENTS.md");
    let text = written();
    if std::env::var_os("KIT_KEEP").is_some() {
        std::fs::write(&path, text).unwrap();
        return;
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_default();
    let (mut lines, mut kept_lines) = (text.lines(), kept.lines());
    let differs = (1..).find_map(|at| match (lines.next(), kept_lines.next()) {
        (None, None) => Some(None),
        (new, old) if new == old => None,
        (new, old) => Some(Some((at, new, old))),
    });
    if let Some((at, new, old)) = differs.flatten() {
        let none = "nothing";
        panic!(
            "ui/kit/COMPONENTS.md is not what the sources say. Run `KIT_KEEP=1 ./dev cargo test \
             --locked -p kit --test documents`, and commit the file. It differs first in line \
             {at}:\n  there: {}\n  new:   {}",
            old.unwrap_or(none),
            new.unwrap_or(none)
        );
    }
}
