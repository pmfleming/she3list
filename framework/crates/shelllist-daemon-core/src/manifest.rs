//! What a `Cargo.toml` of this repository says of its dependencies. For build scripts and
//! tests, which should not need a reader of all of TOML for it.

/// The name of a crate, and what it is built with. Not what only its tests and its build
/// script use.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Manifest {
    pub(crate) name: String,
    pub(crate) depends: Vec<Dependency>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Dependency {
    /// The name of the crate, also where it is used under another.
    pub(crate) name: String,
    /// Where it is, when it is a folder.
    pub(crate) path: Option<String>,
    /// The `Cargo.toml` of the workspace says the rest.
    pub(crate) of_workspace: bool,
}

impl Manifest {
    pub(crate) fn read(text: &str) -> Self {
        let mut name = String::new();
        // Each dependency with all that is said of it, without spaces.
        let mut said: Vec<(String, String)> = Vec::new();
        let mut section = Section::Other;
        let mut open = 0;
        for line in text.lines().map(str::trim) {
            if line.starts_with('#') {
                continue;
            }
            if let Some(header) = line.strip_prefix('[').filter(|_| open == 0) {
                let header = header.split(']').next().unwrap_or_default();
                section = Section::of(header);
                if let Section::Dependency(name) = &section {
                    said.push((name.clone(), String::new()));
                }
                continue;
            }
            let line: String = line.split_whitespace().collect();
            match &section {
                Section::Package => {
                    if let Some(value) = value(&line, "name") {
                        name = value;
                    }
                }
                Section::Dependencies if open == 0 => {
                    if let Some((key, rest)) = line.split_once('=') {
                        let (key, more) = key.split_once('.').unwrap_or((key, ""));
                        let all = format!("{more}={rest}");
                        said.push((key.trim_matches('"').to_owned(), all));
                    }
                }
                Section::Dependencies | Section::Dependency(_) => {
                    if let Some((_, all)) = said.last_mut() {
                        all.push(',');
                        all.push_str(&line);
                    }
                }
                Section::Other => {}
            }
            open += line.matches(['[', '{']).count();
            open = open.saturating_sub(line.matches([']', '}']).count());
        }
        let depends = said.into_iter().map(|(key, all)| Dependency {
            name: value(&all, "package").unwrap_or(key),
            path: value(&all, "path"),
            of_workspace: all.contains("workspace=true"),
        });
        Self {
            name,
            depends: depends.collect(),
        }
    }
}

enum Section {
    Package,
    Dependencies,
    /// A dependency with a section of its own.
    Dependency(String),
    Other,
}

impl Section {
    fn of(header: &str) -> Self {
        if header == "package" {
            return Self::Package;
        }
        let inside = match header.strip_prefix("target.") {
            // `target.'cfg(unix)'.dependencies`
            Some(target) => target.find(".dependencies").map(|at| &target[at + 1..]),
            None => Some(header),
        };
        match inside.and_then(|inside| inside.strip_prefix("dependencies")) {
            Some("") => Self::Dependencies,
            Some(name) if name.starts_with('.') => {
                Self::Dependency(name[1..].trim_matches('"').to_owned())
            }
            _ => Self::Other,
        }
    }
}

/// The text that stands behind `key=`, in a line without spaces.
fn value(line: &str, key: &str) -> Option<String> {
    let found = line.match_indices(key).find_map(|(at, _)| {
        let begins = at == 0 || line[..at].ends_with(['{', ',']);
        let rest = line[at + key.len()..].strip_prefix('=')?;
        let quote = rest.chars().next().filter(|it| matches!(it, '"' | '\''))?;
        begins.then(|| rest[1..].split(quote).next())?
    });
    found.map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_to_name_a_dependency_is_read() {
        let manifest = Manifest::read(
            r#"
[package]
name = "bar-api"
edition.workspace = true

[dependencies]
# app-api = { path = "../wrong" }
app-api = { path = "../app" }
serde = { version = "1", features = [
  "derive",
], path="../serde" }
json = { package = "serde_json", version = "1" }
plain = "1"
anyhow = { workspace = true }
log.workspace = true

[dependencies.clip-api]
version = "0.1"
path = '../clip'

[target.'cfg(unix)'.dependencies]
unix = { default-features = false, path = "../unix" }

[dev-dependencies]
tests = { path = "../tests" }
[build-dependencies]
build = { path = "../build" }
[features]
path = ["plain"]
"#,
        );
        assert_eq!(manifest.name, "bar-api");
        let depends: Vec<_> = (manifest.depends.iter())
            .map(|it| (it.name.as_str(), it.path.as_deref(), it.of_workspace))
            .collect();
        let expected = [
            ("app-api", Some("../app"), false),
            ("serde", Some("../serde"), false),
            ("serde_json", None, false),
            ("plain", None, false),
            ("anyhow", None, true),
            ("log", None, true),
            ("clip-api", Some("../clip"), false),
            ("unix", Some("../unix"), false),
        ];
        assert_eq!(depends, expected);
    }
}
