//! How the fingerprint of an api is made. For the build script of an api crate.
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use super::Fingerprint;
use crate::manifest::Manifest;

macro_rules! sources {
    ($($path:literal),+ $(,)?) => {
        &[$(($path, include_str!(concat!("../", $path)))),+]
    };
}

/// All of this crate as it was when it was built: how a body and a frame are written, the
/// macro that gives the numbers, and the types that messages take from here. Nobody has to
/// know which file can change the bytes, so every one counts. A test compares the list with
/// the folder.
const CORE: &[(&str, &str)] = sources![
    "api.rs",
    "blocking_caller.rs",
    "call_shape.rs",
    "caller.rs",
    "contract.rs",
    "decimal.rs",
    "endpoint.rs",
    "envelope.rs",
    "file.rs",
    "jsonl_request.rs",
    "jsonl_wire.rs",
    "lib.rs",
    "made_up.rs",
    "manifest.rs",
    "operation.rs",
    "persistence.rs",
    "protocol.rs",
    "read_buffer.rs",
    "rules.rs",
    "socket/body.rs",
    "socket/event.rs",
    "socket/fingerprint.rs",
    "socket/frame.rs",
    "socket/mod.rs",
    "socket/opening.rs",
    "socket/reader.rs",
    "socket/refused.rs",
    "socket/secret.rs",
    "socket/writer.rs",
    "state.rs",
    "watch.rs",
    "wire.rs",
    "workspace_wire.rs",
];

/// The manifest has the encoder with its exact version.
const MANIFEST: &str = include_str!("../../Cargo.toml");

/// One file: the crate it belongs to, its path inside the folder, what is in it.
type File = (String, String, Vec<u8>);

/// The fingerprint of an api: of every file in the folders given, and of every file of
/// this crate, its manifest with the encoder's version included.
///
/// `crates` names each crate and its source folder: the api crate itself, and every
/// api crate whose types it uses. The order makes no difference. A folder that is
/// missing or empty, a crate named twice and a symbolic link are errors, because a
/// wrong path must not give a fingerprint that never changes.
///
/// [`build_script`] finds the crates by itself.
pub fn fingerprint<P: AsRef<Path>>(crates: &[(&str, P)]) -> io::Result<Fingerprint> {
    let mut files = Vec::new();
    for (at, (name, folder)) in crates.iter().enumerate() {
        if crates[..at].iter().any(|(other, _)| other == name) {
            return Err(wrong(folder.as_ref(), "the crate is named twice"));
        }
        let before = files.len();
        collect(name, folder.as_ref(), &mut files)?;
        if files.len() == before {
            return Err(wrong(folder.as_ref(), "there is no file in the folder"));
        }
    }
    Ok(of(files, CORE, MANIFEST))
}

/// All that the build script of an api crate has to do:
///
/// ```no_run
/// fn main() -> std::io::Result<()> {
///     shelllist_daemon_core::socket::build_script()
/// }
/// ```
///
/// It gives [`on_socket!`](crate::on_socket) the fingerprint of the crate, and has it made
/// again when a source changes. Which other crates count is read from the `Cargo.toml`: all
/// that are folders here, and what those use. So nobody can forget the one whose type a
/// message has.
pub fn build_script() -> io::Result<()> {
    let folder = env::var_os("CARGO_MANIFEST_DIR")
        .ok_or_else(|| io::Error::other("this is for a build script"))?;
    let crates = crates_of(Path::new(&folder))?;
    for (_, folder) in &crates {
        for read in [folder.join("src"), folder.join("Cargo.toml")] {
            println!("cargo::rerun-if-changed={}", read.display());
        }
    }
    let sources: Vec<_> = (crates.iter())
        .map(|(name, folder)| (name.as_str(), folder.join("src")))
        .collect();
    println!(
        "cargo::rustc-env=API_FINGERPRINT={}",
        fingerprint(&sources)?
    );
    Ok(())
}

/// The crate in a folder and every crate in a folder that it uses, without this one: that
/// counts always.
fn crates_of(folder: &Path) -> io::Result<Vec<(String, PathBuf)>> {
    let mut crates: Vec<(String, PathBuf)> = Vec::new();
    let mut waiting = vec![folder.to_owned()];
    while let Some(folder) = waiting.pop() {
        let folder = folder.canonicalize()?;
        let file = folder.join("Cargo.toml");
        let manifest = Manifest::read(&fs::read_to_string(&file)?);
        let known = crates.iter().any(|(_, known)| *known == folder);
        if known || manifest.name == env!("CARGO_PKG_NAME") {
            continue;
        }
        for used in manifest.depends {
            if used.of_workspace {
                let what = format!(
                    "say here where `{}` comes from, not in the workspace",
                    used.name
                );
                return Err(wrong(&file, &what));
            }
            waiting.extend(used.path.map(|path| folder.join(path)));
        }
        crates.push((manifest.name, folder));
    }
    Ok(crates)
}

fn wrong(path: &Path, what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("{what}: {}", path.display()),
    )
}

fn collect(name: &str, folder: &Path, files: &mut Vec<File>) -> io::Result<()> {
    let mut waiting = vec![PathBuf::new()];
    while let Some(inside) = waiting.pop() {
        for entry in fs::read_dir(folder.join(&inside))? {
            let entry = entry?;
            let path = inside.join(entry.file_name());
            let kind = entry.file_type()?;
            if kind.is_dir() {
                waiting.push(path);
            } else if kind.is_file() {
                let text = path
                    .to_str()
                    .ok_or_else(|| wrong(&entry.path(), "the name is not UTF-8"))?;
                files.push((name.into(), text.into(), fs::read(entry.path())?));
            } else {
                return Err(wrong(&entry.path(), "neither a file nor a folder"));
            }
        }
    }
    Ok(())
}

/// Every part has its length in front, so that no two sets of files run together
/// into the same bytes.
fn of(mut files: Vec<File>, core: &[(&str, &str)], manifest: &str) -> Fingerprint {
    files.sort();
    let mut sum = Sha256::new();
    let mut add = |part: &[u8]| {
        sum.update((part.len() as u64).to_be_bytes());
        sum.update(part);
    };
    add(manifest.as_bytes());
    add(&(core.len() as u64).to_be_bytes());
    for (path, text) in core {
        add(path.as_bytes());
        add(text.as_bytes());
    }
    for (name, path, content) in &files {
        add(name.as_bytes());
        add(path.as_bytes());
        add(content);
    }
    Fingerprint::from_bytes(sum.finalize().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_of_this_crate_counts() -> io::Result<()> {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = Vec::new();
        collect("", &folder, &mut found)?;
        for (_, path, content) in &found {
            let listed = CORE
                .iter()
                .any(|(listed, text)| listed == path && text.as_bytes() == content);
            assert!(listed, "src/{path} can change and the fingerprint does not");
        }
        assert_eq!(found.len(), CORE.len(), "a file is listed twice");
        Ok(())
    }

    /// Crates in a folder of their own, each with its manifest.
    fn with_crates(
        crates: &[(&str, &str)],
        check: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        let directory = crate::file::tests::Directory::new();
        for (name, depends) in crates {
            let folder = directory.0.join(name);
            fs::create_dir_all(folder.join("src"))?;
            fs::write(folder.join("src/lib.rs"), name)?;
            let manifest = format!("[package]\nname = \"{name}\"\n[dependencies]\n{depends}");
            fs::write(folder.join("Cargo.toml"), manifest)?;
        }
        check(&directory.0)
    }

    #[test]
    fn the_crates_that_an_api_uses_are_found() -> io::Result<()> {
        let crates = [
            (
                "bar-api",
                "app-api = { path = \"../app-api\" }\nserde = \"1\"\n\
                 shelllist-daemon-core = { path = \"../shelllist-daemon-core\" }",
            ),
            ("app-api", "words = { path = \"../words\" }"),
            ("words", "app-api = { path = \"../app-api\" }"),
            ("other-api", ""),
            (
                "shelllist-daemon-core",
                "other-api = { path = \"../other-api\" }",
            ),
        ];
        with_crates(&crates, |all| {
            let found = crates_of(&all.join("bar-api"))?;
            let names: Vec<_> = found.iter().map(|(name, _)| name.as_str()).collect();
            assert_eq!(names, ["bar-api", "app-api", "words"]);
            Ok(())
        })
    }

    #[test]
    fn a_crate_that_cannot_be_found_is_an_error() -> io::Result<()> {
        let crates = [
            ("first", "app-api.workspace = true"),
            ("second", "app-api = { path = \"../app-api\" }"),
        ];
        with_crates(&crates, |all| {
            let error = crates_of(&all.join("first")).unwrap_err();
            assert!(
                error.to_string().starts_with("say here where `app-api`"),
                "{error}"
            );
            let error = crates_of(&all.join("second")).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::NotFound);
            Ok(())
        })
    }

    #[test]
    fn the_encoder_has_an_exact_version() {
        let encoder = MANIFEST
            .lines()
            .find(|line| line.starts_with("postcard = "));
        assert!(encoder.is_some_and(|line| line.contains("version = \"=")));
    }

    #[test]
    fn this_crate_and_its_manifest_count_too() {
        let files = || vec![("a".into(), "lib.rs".into(), b"one".to_vec())];
        let first = of(files(), &[("frame.rs", "1")], "manifest 1");
        assert_eq!(first, of(files(), &[("frame.rs", "1")], "manifest 1"));
        assert_ne!(first, of(files(), &[("frame.rs", "2")], "manifest 1"));
        assert_ne!(first, of(files(), &[("frame.rs", "1")], "manifest 2"));
    }

    #[test]
    fn the_order_of_reading_makes_no_difference() {
        let mut files: Vec<File> = ["b.rs", "a.rs", "deep/c.rs", "a/b.rs"]
            .map(|path| ("x".into(), path.into(), path.as_bytes().to_vec()))
            .into();
        let first = of(files.clone(), CORE, MANIFEST);
        for _ in 0..files.len() {
            files.rotate_left(1);
            assert_eq!(first, of(files.clone(), CORE, MANIFEST));
            files.reverse();
            assert_eq!(first, of(files.clone(), CORE, MANIFEST));
        }
    }
}
