//! Read-only inventory of everything that holds part of the system back or
//! away from its package set: fixed input commits, overrides and local patches,
//! recipes built from another package set, package pins and tool holds.
//!
//! An optional registry in the configuration (`update-locks.json`) records why
//! each lock exists and when to review it. Undeclared locks are listed as such
//! and never block a build; declarations that match nothing are listed too.
use crate::{config::Config, fs, policy::Policy, upstream, vendor::ToolState};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const REGISTRY: &str = "update-locks.json";
const MAX_FILES: usize = 2000;
const MAX_FILE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Declaration {
    /// The input, package or tool name the lock applies to.
    pub what: String,
    /// Optional kind, when one name has more than one lock.
    #[serde(default)]
    pub kind: Option<String>,
    pub why: String,
    #[serde(default)]
    pub added: Option<String>,
    #[serde(default)]
    pub review_by: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    schema_version: u32,
    locks: Vec<Declaration>,
}

fn text(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

/// The optional registry; absence is an empty registry, never an error.
pub fn registry(directory: &Path) -> Result<Vec<Declaration>> {
    let Some(bytes) = fs::optional_bounded(
        &directory.join(REGISTRY),
        256 * 1024,
        "lock registry too large",
    )?
    else {
        return Ok(Vec::new());
    };
    let registry: Registry = serde_json::from_slice(&bytes).context("invalid update-locks.json")?;
    ensure!(
        registry.schema_version == 1 && registry.locks.len() <= 256,
        "unsupported update-locks.json"
    );
    for lock in &registry.locks {
        ensure!(
            text(&lock.what, 160)
                && text(&lock.why, 1000)
                && [&lock.kind, &lock.added, &lock.review_by]
                    .iter()
                    .all(|v| v.as_deref().is_none_or(|v| text(v, 160))),
            "invalid update-locks.json entry"
        );
    }
    Ok(registry.locks)
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Lock {
    pub name: String,
    /// `pinned-commit`, `local-patch`, `override`, `custom-build`, `package-pin`
    /// or `tool-hold`; `declared` for a registry entry that matched nothing.
    pub kind: String,
    pub detail: String,
    pub file: Option<String>,
    pub line: Option<usize>,
    /// Since the pinned commit, hold or similar fixed point, when known.
    pub since: Option<u64>,
    pub declaration: Option<Declaration>,
    /// What the lock did to the last Update, when it blocked it.
    pub effect: Option<Effect>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Effect {
    pub summary: String,
    pub detail: String,
}
impl Lock {
    fn new(name: &str, kind: &str, detail: String) -> Self {
        Self {
            name: name.into(),
            kind: kind.into(),
            detail,
            file: None,
            line: None,
            since: None,
            declaration: None,
            effect: None,
        }
    }
}

/// The last name in an attribute path before `marker`, e.g. `pkgs.tuigreet`.
fn subject(source: &str, end: usize) -> Option<&str> {
    let path = source[..end]
        .rsplit(|c: char| !(c.is_ascii_alphanumeric() || "_.'-".contains(c)))
        .next()?
        .trim_end_matches('.');
    let name = path.rsplit('.').next()?;
    (!name.is_empty() && name.chars().next()?.is_ascii_alphabetic()).then_some(name)
}

/// At most `max` bytes from the start, without cutting a character in two.
fn capped(text: &str, max: usize) -> &str {
    &text[..text.floor_char_boundary(max)]
}

fn line(source: &str, at: usize) -> usize {
    source[..at].matches('\n').count() + 1
}

fn commented(source: &str, at: usize) -> bool {
    let start = source[..at].rfind('\n').map_or(0, |i| i + 1);
    source[start..at].trim_start().starts_with('#')
}

/// Overrides, patches and recipes taken from another package set in one file.
pub fn scan_source(file: &str, source: &str) -> Vec<Lock> {
    let mut found = Vec::new();
    for (at, _) in source.match_indices(".overrideAttrs") {
        let Some(name) = subject(source, at).filter(|_| !commented(source, at)) else {
            continue;
        };
        let window = capped(&source[at..], 600);
        let window = &window[..window.find("});").unwrap_or(window.len())];
        let (kind, detail) = if window.contains("patches") {
            ("local-patch", "Patch applied on top of its package set")
        } else {
            ("override", "Build attributes overridden")
        };
        found.push(Lock {
            file: Some(file.into()),
            line: Some(line(source, at)),
            ..Lock::new(name, kind, detail.into())
        });
    }
    for (at, _) in source.match_indices("callPackage (") {
        if commented(source, at) {
            continue;
        }
        let rest = &source[at + "callPackage (".len()..];
        let expression = capped(&rest[..rest.find(')').unwrap_or(rest.len())], 400);
        let Some((set, path)) = expression.split_once('+') else {
            continue;
        };
        let path = path.trim().trim_matches('"');
        let Some(recipe) = path.strip_prefix("/pkgs/") else {
            continue;
        };
        let mut parts = recipe.rsplit('/');
        let name = match parts.next() {
            Some("package.nix" | "default.nix") => parts.next(),
            other => other,
        };
        let Some(name) = name.filter(|n| !n.is_empty()) else {
            continue;
        };
        found.push(Lock {
            file: Some(file.into()),
            line: Some(line(source, at)),
            ..Lock::new(name, "custom-build", format!("Recipe from {}", set.trim()))
        });
    }
    found
}

/// `.nix` files below `relative`, skipping hidden entries and never following links.
fn nix_files(root: &Path, relative: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(root.join(relative))? {
        let entry = entry?;
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') || files.len() >= MAX_FILES {
            continue;
        }
        let path = relative.join(&name);
        let kind = entry.file_type()?;
        if kind.is_dir() {
            nix_files(root, &path, files)?;
        } else if kind.is_file() && path.extension().is_some_and(|e| e == "nix") {
            files.push(path);
        }
    }
    Ok(())
}

/// Every `.nix` file of the configuration.
fn scan_tree(root: &Path) -> Result<Vec<Lock>> {
    let mut files = Vec::new();
    nix_files(root, Path::new(""), &mut files)?;
    files.sort();
    let mut found = Vec::new();
    for relative in files {
        let Ok(bytes) = fs::read_bounded(&root.join(&relative), MAX_FILE_BYTES, "file too large")
        else {
            continue;
        };
        found.extend(scan_source(
            &relative.to_string_lossy(),
            &String::from_utf8_lossy(&bytes),
        ));
    }
    Ok(found)
}

/// Join detected locks with their declarations, then list unmatched declarations.
pub fn join(mut locks: Vec<Lock>, declarations: Vec<Declaration>) -> Vec<Lock> {
    let mut unused = Vec::new();
    for declaration in declarations {
        let target = locks.iter_mut().find(|lock| {
            lock.declaration.is_none()
                && lock.name == declaration.what
                && declaration.kind.as_ref().is_none_or(|k| *k == lock.kind)
        });
        match target {
            Some(lock) => lock.declaration = Some(declaration),
            None => unused.push(declaration),
        }
    }
    for declaration in unused {
        locks.push(Lock {
            declaration: Some(declaration.clone()),
            ..Lock::new(
                &declaration.what,
                "declared",
                "Declared, but not found in the configuration".into(),
            )
        });
    }
    locks
}

pub fn report(config: &Config, policies: &[Policy], tools: &[ToolState]) -> Result<Vec<Lock>> {
    let mut locks = Vec::new();
    let lock: Value = upstream::live_lock(config)?;
    for input in upstream::root_inputs(&lock, &config.manual_inputs)?
        .into_iter()
        .filter(upstream::RootInput::pinned)
    {
        let revision = input.original["rev"].as_str().unwrap_or_default();
        locks.push(Lock {
            file: Some("flake.nix".into()),
            since: input.locked["lastModified"].as_u64(),
            ..Lock::new(
                &input.name,
                "pinned-commit",
                format!("{}, fixed in flake.nix", capped(revision, 7)),
            )
        });
    }
    locks.extend(scan_tree(&config.flake_directory)?);
    for policy in policies {
        if let Some(pin) = &policy.pin {
            locks.push(Lock::new(
                &policy.package,
                "package-pin",
                format!("Pinned release {pin} from {}", policy.source),
            ));
        }
    }
    for tool in tools {
        if let Some(hold) = &tool.hold {
            locks.push(Lock {
                since: Some(hold.since),
                ..Lock::new(tool.tool.name(), "tool-hold", hold.reason.clone())
            });
        }
    }
    Ok(join(locks, registry(&config.flake_directory)?))
}

#[cfg(test)]
mod tests {
    use super::{Declaration, join, registry, scan_source};

    #[test]
    fn scan_finds_patches_overrides_and_foreign_recipes_but_not_comments() {
        let source = r#"
  cleanTuigreet = pkgs.tuigreet.overrideAttrs (oldAttrs: {
    patches = (oldAttrs.patches or [ ]) ++ [ ./x.patch ];
  });
  # pkgs.ignored.overrideAttrs (_: { patches = [ ]; });
  quiet = prev.obex_data_server.overrideAttrs (old: { doCheck = false; });
pkgs.callPackage (nixpkgsDisplay + "/pkgs/development/libraries/mesa") {
  mesa-libclc = toolsPkgs.callPackage (
    nixpkgsDisplay + "/pkgs/by-name/me/mesa-libclc/package.nix"
  ) { };
}"#;
        let found: Vec<_> = scan_source("configuration.nix", source)
            .into_iter()
            .map(|l| (l.name, l.kind, l.line.unwrap()))
            .collect();
        assert_eq!(
            found,
            [
                ("tuigreet".into(), "local-patch".into(), 2),
                ("obex_data_server".into(), "override".into(), 6),
                ("mesa".into(), "custom-build".into(), 7),
                ("mesa-libclc".into(), "custom-build".into(), 8),
            ]
        );
    }

    #[test]
    fn scan_reads_names_after_separators_of_more_than_one_byte() {
        for separator in ["\u{a0}", "»", "→", "🧊"] {
            let source = format!("x ={separator}pkgs.tuigreet.overrideAttrs (o: {{ }});");
            let found = scan_source("a.nix", &source);
            assert_eq!(found.len(), 1, "{separator:?}");
            assert_eq!(found[0].name, "tuigreet", "{separator:?}");
        }
    }

    #[test]
    fn scan_accepts_characters_that_straddle_its_size_caps() {
        for wide in ["é", "→", "🧊"] {
            // Every way the cap can fall on, inside or next to the character.
            for start in 595..=601 {
                let head = ".overrideAttrs (o: { patches = [ ]; # ";
                let padding = "x".repeat(start - head.len());
                let found = scan_source("a.nix", &format!("p.tuigreet{head}{padding}{wide}\n}});"));
                assert_eq!(found.len(), 1, "{wide} at {start}");
                assert_eq!(found[0].kind, "local-patch", "{wide} at {start}");
            }
            for start in 395..=401 {
                let head = "set + \"/pkgs/";
                let padding = "x".repeat(start - head.len());
                let found = scan_source(
                    "a.nix",
                    &format!("callPackage ({head}{padding}{wide}\") {{ }}"),
                );
                assert_eq!(found.len(), 1, "{wide} at {start}");
                assert_eq!(found[0].detail, "Recipe from set", "{wide} at {start}");
            }
        }
    }

    #[test]
    fn declarations_explain_locks_and_never_hide_undeclared_or_stale_ones() {
        let locks = scan_source(
            "a.nix",
            "x = pkgs.tuigreet.overrideAttrs (o: { patches = []; });",
        );
        let declare = |what: &str, kind: Option<&str>| Declaration {
            what: what.into(),
            kind: kind.map(Into::into),
            why: "reason".into(),
            added: None,
            review_by: Some("2027-01-01".into()),
        };
        let joined = join(
            locks.clone(),
            vec![
                declare("tuigreet", Some("override")),
                declare("crane", None),
            ],
        );
        // A declaration of another kind does not explain this lock.
        assert!(joined[0].declaration.is_none());
        assert_eq!(
            joined[1..]
                .iter()
                .map(|l| (l.name.as_str(), l.kind.as_str()))
                .collect::<Vec<_>>(),
            [("tuigreet", "declared"), ("crane", "declared")]
        );
        let joined = join(locks, vec![declare("tuigreet", None)]);
        assert_eq!(joined.len(), 1);
        assert_eq!(joined[0].declaration.as_ref().unwrap().why, "reason");

        let dir = tempfile::tempdir().unwrap();
        assert!(registry(dir.path()).unwrap().is_empty());
        std::fs::write(
            dir.path().join("update-locks.json"),
            r#"{"schema_version":1,"locks":[{"what":"crane","why":"API change","added":"2026-10-02"}]}"#,
        )
        .unwrap();
        assert_eq!(registry(dir.path()).unwrap()[0].what, "crane");
        std::fs::write(
            dir.path().join("update-locks.json"),
            r#"{"schema_version":1,"locks":[{"what":"crane","why":""}]}"#,
        )
        .unwrap();
        assert!(registry(dir.path()).is_err());
    }
}
