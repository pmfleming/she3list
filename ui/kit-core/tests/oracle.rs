//! The Rust engine against the original `kit.js`, step by step.
//!
//! The traces in `tests/oracle/traces` were written by the original, on a
//! made-up panel, with random keys, clicks, drags and pauses. Every step here
//! must give the same events, ask for the same drawings and look the same. The
//! traces reach two departures: Escape in the list, which the original keeps, and
//! Tab at a wrong value. There the original goes on and opens the next field, and the engine
//! only does so when it is asked once more.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use common::*;
use kit_core::core::engine::{Engine, Focus};
use kit_core::core::field::Value;
use kit_core::core::ids::StateId;
use kit_core::core::input::*;
use kit_core::core::view::View;
use kit_core::desk::{Host, begin, drive};

/// Reads the panel's part from the trace.
struct Reader {
    trace: Trace,
    at: usize,
    /// The number of the present drawing.
    drawn: u32,
    /// Whether the original used the last key.
    used: Option<bool>,
    /// Whether the engine has refused a wrong value in this step.
    refused: bool,
    wrong: Vec<String>,
}

impl Reader {
    fn next(&mut self) -> &str {
        // What was put off until a key was done comes after this line.
        while let Some(u) = self
            .trace
            .lines
            .get(self.at)
            .and_then(|l| l.strip_prefix("u|"))
        {
            self.used = Some(u == "1");
            self.at += 1;
        }
        self.trace
            .lines
            .get(self.at)
            .map(String::as_str)
            .unwrap_or("")
    }
    fn complain(&mut self, what: String) {
        self.wrong.push(what);
    }
}

impl Host for Reader {
    fn draw(&mut self, state: StateId) -> View {
        let name = self.trace.names.name(state.0).to_string();
        let line = cells(self.next());
        if line[0] == "s" && line[1] == name {
            self.at += 1;
            self.drawn = line[2].parse().unwrap();
            return self.trace.views[&self.drawn].clone();
        }
        self.complain(format!("drew {name}, the original did {}", line.join("|")));
        // Any drawing of that state, so that the run can go on to its report.
        let found = self
            .trace
            .lines
            .iter()
            .map(|l| cells(l))
            .find(|c| c[0] == "s" && c[1] == name);
        let n = found.map(|c| c[2].parse::<u32>().unwrap()).unwrap_or(1);
        self.trace.views[&n].clone()
    }

    fn hear(&mut self, engine: &Engine, effect: &Effect) -> Vec<Act> {
        self.refused |= matches!(effect, Effect::Invalid(_));
        let Some(told) = event(&self.trace.names, effect) else {
            return Vec::new();
        };
        let line = cells(self.next());
        if line[0] == "e" && line[1..].join("|") == told {
            self.at += 1;
        } else {
            self.complain(format!("told {told}, the original did {}", line.join("|")));
        }
        let mut acts = Vec::new();
        // The original asks the panel which rows may be seen; the engine is told.
        if let (true, Effect::Save(id, Value::Switch(hide))) = (engine.panel().hides, effect) {
            if self.trace.names.name(id.0) == "hide" {
                let mut rows = engine.view().rows.clone();
                rows.sort_by_key(|r| r.place);
                for r in &mut rows {
                    r.allowed = !hide || self.trace.names.name(r.id.0) != "soil";
                }
                acts.push(Act::Rows(rows));
            }
        }
        while self.next().starts_with("a|") {
            let c = cells(self.next());
            acts.push(act(&mut self.trace.names, engine, &c[1..]));
            self.at += 1;
        }
        acts
    }
}

/// Replays a trace. Returns the number of steps, or a report of the first
/// step that differs.
fn replay(path: &Path) -> Result<usize, String> {
    let trace = Trace::read(&std::fs::read_to_string(path).unwrap());
    let mut engine = Engine::new(trace.panel.clone());
    let mut host = Reader {
        trace,
        at: 0,
        drawn: 0,
        used: None,
        refused: false,
        wrong: Vec::new(),
    };
    let mut now = 0;
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    let mut steps = 0;
    let mut before = false;
    let mut leaves = false;
    begin(&mut engine, &mut host, now);
    loop {
        // What can be seen now.
        let look = look(&host.trace.names, &host.trace.heads[&host.drawn], &engine);
        while host.next().starts_with("e|") {
            let line = host.next().to_string();
            host.complain(format!("did not tell {line}"));
            host.at += 1;
        }
        if let Some(used) = host.used.take() {
            if used != before && !(leaves && used) {
                host.complain(format!("used the key: {before}, the original: {used}"));
            }
        }
        let line = host.next().to_string();
        if !line.starts_with("o|") {
            host.complain(format!("nothing to compare with: {line}"));
        }
        for cell in line.split('|').skip(1).filter(|c| !c.is_empty()) {
            if let Some(gone) = cell.strip_prefix('-') {
                seen.remove(gone);
            } else if let Some((k, v)) = cell.split_once('=') {
                seen.insert(k.into(), cells(v).remove(0));
            }
        }
        host.at += 1;
        for (k, v) in &seen {
            let mine = look.get(k).map(String::as_str).unwrap_or("(nothing)");
            if mine != v {
                host.wrong
                    .push(format!("{k}: {mine:?}, the original {v:?}"));
            }
        }
        for k in look.keys().filter(|k| !seen.contains_key(*k)) {
            host.wrong
                .push(format!("{k}: {:?}, the original has none", look[k]));
        }
        if !host.wrong.is_empty() {
            let from = host.at.saturating_sub(45);
            return Err(format!(
                "{} step {steps}, line {}\n  {}\n--- the trace up to here\n{}",
                path.display(),
                host.at,
                host.wrong
                    .iter()
                    .take(9)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n  "),
                host.trace.lines[from..host.at].join("\n")
            ));
        }
        if host.at >= host.trace.lines.len() {
            return Ok(steps);
        }
        // The next step.
        let c = cells(host.next());
        host.at += 1;
        steps += 1;
        if c[1] == "tick" {
            now += c[2].parse::<u64>().unwrap();
        }
        leaves = c[1] == "key" && c[2] == "Escape" && engine.focus() == Focus::List;
        host.refused = false;
        for i in input(&mut host.trace.names, &engine, &c) {
            before = drive(&mut engine, &mut host, now, i.clone()) == Handled::Used;
            if host.refused && c[1] == "key" && c[2] == "Tab" {
                drive(&mut engine, &mut host, now, i);
                if let Some(next) = engine.field_id() {
                    let open = Input::Act(Act::Edit(next, true));
                    drive(&mut engine, &mut host, now, open);
                }
            }
        }
    }
}

/// All traces of a folder, a few at a time.
fn replay_all(folder: &Path) {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no traces in {}", folder.display());
    let mut failed = Vec::new();
    let mut steps = 0;
    for some in paths.chunks(4) {
        let done: Vec<_> = std::thread::scope(|s| {
            let all: Vec<_> = some.iter().map(|p| s.spawn(move || replay(p))).collect();
            all.into_iter().map(|t| t.join().unwrap()).collect()
        });
        for r in done {
            match r {
                Ok(n) => steps += n,
                Err(e) => failed.push(e),
            }
        }
    }
    println!("{} traces, {steps} steps", paths.len());
    assert!(
        failed.is_empty(),
        "{} of {} traces differ\n{}\n{}",
        failed.len(),
        paths.len(),
        failed
            .iter()
            .map(|f| f.split("---").next().unwrap())
            .collect::<String>(),
        failed.iter().min_by_key(|f| f.len()).unwrap()
    );
}

#[test]
fn the_engine_does_what_the_original_did() {
    let folder = match std::env::var_os("KIT_TRACES") {
        Some(f) => PathBuf::from(f),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/oracle/traces"),
    };
    replay_all(&folder);
}
