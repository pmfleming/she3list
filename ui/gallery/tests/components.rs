//! The components of the kit and the scenes of the gallery belong together, and
//! `ui/kit/COMPONENTS.md` says so of each.

mod open;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use std::sync::LazyLock;

use gpui::TestAppContext;
use kit::declare::{Described, Kind, Reports, components};
use kit::drawn;
use open::open;

/// What was drawn of a component.
#[derive(Debug, Default)]
struct Shown {
    scenes: BTreeSet<String>,
    /// What it is.
    kinds: BTreeSet<String>,
    /// What its parts are.
    parts: BTreeSet<String>,
    /// What it and its parts report.
    reports: BTreeSet<&'static str>,
}

/// What every scene shows, by the component.
static SHOWN: LazyLock<BTreeMap<&str, Shown>> = LazyLock::new(|| {
    let mut shown: BTreeMap<_, Shown> = BTreeMap::new();
    for scene in gallery::scenes() {
        open(&scene);
        for it in drawn::take().iter().filter(|it| it.seen) {
            let of = shown.entry(it.said.component()).or_default();
            of.scenes.insert(scene.name.to_string());
            of.add(&it.said);
        }
    }
    shown
});

impl Shown {
    fn add(&mut self, said: &Described) {
        // Where the hand takes hold of it is no thing of its own.
        if said.kind != Kind::Track {
            let of = if said.is_part() {
                &mut self.parts
            } else {
                &mut self.kinds
            };
            of.insert(kind(&said.kind));
        }
        let reports = match said.reports {
            Reports::Nothing => None,
            Reports::Press(_) => Some("a press"),
            Reports::Line(_) => Some("the hand on its line"),
            Reports::Picture(_) => Some("the hand on its picture"),
            Reports::Piece { .. } => Some("the hand on its pieces of a picture"),
        };
        self.reports.extend(reports);
        for part in &said.parts {
            self.add(part);
        }
    }
}

/// The name of a kind, without what it holds.
fn kind(of: &Kind) -> String {
    let all = format!("{of:?}");
    let name = all.split(|it: char| !it.is_alphanumeric()).next();
    name.unwrap_or_default().to_owned()
}

#[test]
fn every_component_has_a_scene() {
    let scenes = gallery::scenes().into_iter();
    let scenes: BTreeSet<_> = scenes.map(|it| it.name.to_string()).collect();
    let mut wrong = Vec::new();
    for it in components() {
        let (file, name) = (it.file(), it.type_name());
        if it.scenes.is_empty() {
            wrong.push(format!(
                "ui/kit/src/{file}: `{name}` names no scene. Show it in a scene of \
                 ui/gallery/src/scenes.rs, and name that in its `SCENES`."
            ));
        }
        for scene in it.scenes.iter().filter(|it| !scenes.contains(**it)) {
            wrong.push(format!(
                "ui/kit/src/{file}: `{name}` names the scene {scene:?}, which is not in the \
                 gallery. Name one that `nix run .#gallery` lists, or add it to `scenes()` in \
                 ui/gallery/src/scenes.rs."
            ));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Who looks for an example of a component finds it in the scenes that it names.
#[gpui::test]
fn a_component_is_in_each_scene_that_it_names(_: &mut TestAppContext) {
    let mut wrong = Vec::new();
    for it in components() {
        let shown = SHOWN.get(it.type_name());
        let is_in = |scene: &str| shown.is_some_and(|it| it.scenes.contains(scene));
        for scene in it.scenes.iter().filter(|scene| !is_in(scene)) {
            wrong.push(format!(
                "ui/kit/src/{}: `{}` names the scene {scene:?}, and is not in it. Name one \
                 that shows it.",
                it.file(),
                it.type_name()
            ));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

const INTRO: &str = "\
# The components of the kit

What each of them says of itself, and what the scenes of the gallery show of it. Nothing is
changed here by hand: change the `PURPOSE`, the `SCENES` or the `describe` of the component,
and run

```sh
KIT_KEEP=1 ./dev cargo test --locked -p gallery --test components
```

The fields of their data are described where they are, in the file of the component. How a
component is written is in [WRITING.md](WRITING.md), and which words it takes in
[WORDS.md](WORDS.md). `nix run .#gallery -- <scene>` shows a scene.

A kind is one of `Kind` in [declare.rs](src/declare.rs). What is reported goes to the engine
as an `Event`, see [seam.rs](src/seam.rs). A `TextField` tells its owner with events of its
own. A `Holder`, an `Ornament` and `Words` are not told to assistive technology.

| Component | What it is for | Kind | Its parts | It reports | Scenes | File |
|---|---|---|---|---|---|---|
";

fn list<T: AsRef<str>>(of: impl IntoIterator<Item = T>) -> String {
    let all: Vec<_> = of.into_iter().collect();
    let all: Vec<&str> = all.iter().map(AsRef::as_ref).collect();
    all.join(", ")
}

fn written() -> String {
    let mut text = INTRO.to_owned();
    for it in components() {
        let shown = &SHOWN[it.type_name()];
        let (name, file) = (it.type_name(), it.file());
        let (kinds, parts) = (list(&shown.kinds), list(&shown.parts));
        let (reports, purpose) = (list(&shown.reports), it.purpose);
        let scenes = list(it.scenes.iter().map(|it| format!("`{it}`")));
        writeln!(
            text,
            "| `{name}` | {purpose} | {kinds} | {parts} | {reports} | {scenes} | \
             [{file}](src/{file}) |"
        )
        .unwrap();
    }
    // A cell with nothing in it.
    text.replace("|  |", "| |").replace("|  |", "| |")
}

#[gpui::test]
fn the_index_says_what_the_components_say(_: &mut TestAppContext) {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../kit/COMPONENTS.md");
    let text = written();
    if std::env::var_os("KIT_KEEP").is_some() {
        std::fs::write(&file, &text).unwrap();
    }
    assert!(
        std::fs::read_to_string(&file).unwrap() == text,
        "ui/kit/COMPONENTS.md is not what the components say. Run\n\
         KIT_KEEP=1 ./dev cargo test --locked -p gallery --test components\n\
         and commit it."
    );
}
