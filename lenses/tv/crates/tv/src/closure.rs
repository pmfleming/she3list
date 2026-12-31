//! What a code hash covers: the item and everything it may use.
//!
//! Without compiling, a call cannot be resolved exactly, so this follows
//! names. A piece is included when the item, or anything already included,
//! mentions one of the piece's names; an impl also when its type or trait is
//! mentioned. That includes too much rather than too little. The cost is an
//! extra check after an unrelated change; the gain is that a changed callee is
//! never missed.

use std::collections::{BTreeSet, HashMap};

use anyhow::{Context, Result};
use tv_ledger::hashing;
use tv_policy::documents::{self, Part};

use crate::source::{Piece, Source, Subject, read_include};
use crate::tokens::Summary;
use crate::workspace::{Package, Target, TargetKind, Workspace};

/// The sources of every product target, by package index.
pub struct Sources {
    pub targets: Vec<(usize, Target, Source)>,
}

/// Everything one target is built from.
pub struct Closure<'a> {
    pieces: Vec<&'a Piece>,
    by_name: HashMap<&'a str, Vec<usize>>,
    /// The first piece of the target itself.
    own: usize,
    own_len: usize,
    build_scripts: Vec<Part>,
    packages: Vec<String>,
}

impl<'a> Closure<'a> {
    pub fn new(
        workspace: &Workspace,
        sources: &'a Sources,
        package: &Package,
        target: &Target,
    ) -> Result<Self> {
        let (locals, packages) = workspace.build_closure(package);
        let mut pieces: Vec<&Piece> = Vec::new();
        let (mut own, mut own_len) = (0, 0);
        for (index, candidate, source) in &sources.targets {
            let is_own =
                workspace.packages[*index].id == package.id && candidate.label() == target.label();
            if is_own {
                (own, own_len) = (pieces.len(), source.pieces.len());
            }
            if is_own || (candidate.kind == TargetKind::Lib && locals.contains(index)) {
                pieces.extend(&source.pieces);
            }
        }
        let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
        for (index, piece) in pieces.iter().enumerate() {
            for name in &piece.names {
                by_name.entry(name).or_default().push(index);
            }
        }
        let mut build_scripts = Vec::new();
        for index in locals {
            let package = &workspace.packages[index];
            for script in package
                .targets
                .iter()
                .filter(|t| t.kind == TargetKind::BuildScript)
            {
                let bytes = std::fs::read(&script.source)
                    .with_context(|| format!("cannot read {}", script.source.display()))?;
                build_scripts.push(Part {
                    label: format!("build script of {}", package.name),
                    digest: hashing::digest(&bytes),
                });
            }
        }
        Ok(Self {
            pieces,
            by_name,
            own,
            own_len,
            build_scripts,
            packages,
        })
    }

    /// The code document of one item. `mentioned` are the names that its claim
    /// speaks about: a statement about two functions depends on both.
    pub fn document(
        &self,
        item: &str,
        subject: &Subject,
        mentioned: &BTreeSet<String>,
    ) -> Result<String> {
        let own = self.own..self.own + self.own_len;
        let mut queue: Vec<usize> = match subject {
            Subject::Piece(index) => vec![self.own + index],
            Subject::Module(path) => own
                .filter(|i| self.pieces[*i].module.starts_with(path))
                .collect(),
        };
        queue.extend(self.named(mentioned));
        queue.sort_unstable();
        queue.dedup();
        let mut reached: BTreeSet<usize> = queue.iter().copied().collect();
        let mut parts = self.build_scripts.clone();
        while let Some(index) = queue.pop() {
            let piece = self.pieces[index];
            parts.push(Part {
                label: piece.label.clone(),
                digest: piece.summary.digest(),
            });
            let mut names = piece.summary.names.clone();
            for include in &piece.summary.includes {
                let (path, bytes, is_source) = read_include(piece, include)?;
                parts.push(Part {
                    label: format!("file {path} included by {}", piece.label),
                    digest: hashing::digest(&bytes),
                });
                if is_source {
                    let text =
                        String::from_utf8(bytes).with_context(|| format!("{path} is not UTF-8"))?;
                    let tokens = text
                        .parse()
                        .map_err(|e| anyhow::anyhow!("{path} is not Rust source: {e}"))?;
                    names.extend(Summary::of(tokens).names);
                }
            }
            let mentioned = self.named(&names);
            let headers = (0..self.pieces.len()).filter(|i| {
                let header = self.pieces[*i];
                header.header
                    && self.same_crate(*i, index)
                    && piece.module.starts_with(&header.module)
            });
            for next in mentioned.chain(headers) {
                if reached.insert(next) {
                    queue.push(next);
                }
            }
        }
        Ok(documents::code(item, &parts, &self.packages))
    }

    /// The pieces that any of the names may use.
    fn named(&self, names: &BTreeSet<String>) -> impl Iterator<Item = usize> {
        names
            .iter()
            .filter_map(|name| self.by_name.get(name.as_str()))
            .flatten()
            .copied()
    }

    /// Everything that only Kani compiles and that these harnesses use, the
    /// harnesses included, with the names all of it mentions. The indices count
    /// from the start of the target.
    pub fn harness_code(&self, harnesses: &[usize]) -> (Vec<&'a Piece>, BTreeSet<String>) {
        let mut queue: Vec<usize> = harnesses.iter().map(|i| self.own + i).collect();
        let mut reached: BTreeSet<usize> = queue.iter().copied().collect();
        let mut names = BTreeSet::new();
        while let Some(index) = queue.pop() {
            let piece = self.pieces[index];
            for next in self.named(&piece.summary.names) {
                if self.pieces[next].kani.is_some() && reached.insert(next) {
                    queue.push(next);
                }
            }
            names.extend(piece.summary.names.iter().cloned());
        }
        let pieces = reached.into_iter().map(|i| self.pieces[i]).collect();
        (pieces, names)
    }

    /// Labels start with the crate's name after the kind.
    fn same_crate(&self, a: usize, b: usize) -> bool {
        fn root(label: &str) -> &str {
            let path = label.split_once(' ').map_or(label, |(_, path)| path);
            path.split("::").next().unwrap_or(path)
        }
        root(&self.pieces[a].label) == root(&self.pieces[b].label)
    }
}
