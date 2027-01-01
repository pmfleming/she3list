//! How the fingerprint of an api is made. For the build script of an api crate.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use super::Fingerprint;

/// This module as it was when this crate was built. A new file of it belongs here
/// too: a test compares the list with the folder.
const SOCKET: &[(&str, &str)] = &[
    ("body.rs", include_str!("body.rs")),
    ("event.rs", include_str!("event.rs")),
    ("fingerprint.rs", include_str!("fingerprint.rs")),
    ("frame.rs", include_str!("frame.rs")),
    ("mod.rs", include_str!("mod.rs")),
    ("opening.rs", include_str!("opening.rs")),
    ("reader.rs", include_str!("reader.rs")),
    ("refused.rs", include_str!("refused.rs")),
    ("secret.rs", include_str!("secret.rs")),
    ("writer.rs", include_str!("writer.rs")),
];

/// The line of this crate's manifest that names the encoder with its exact version.
fn encoder() -> &'static str {
    include_str!("../../Cargo.toml")
        .lines()
        .find(|line| line.starts_with("postcard = "))
        .unwrap_or_default()
}

/// One file: the crate it belongs to, its path inside the folder, what is in it.
type File = (String, String, Vec<u8>);

/// The fingerprint of an api: of every file in the folders given, of this socket
/// module, and of the encoder's version.
///
/// `crates` names each crate and its source folder: the api crate itself, and every
/// api crate whose types it uses. The order makes no difference. A folder that is
/// missing or empty, a crate named twice and a symbolic link are errors, because a
/// wrong path must not give a fingerprint that never changes.
///
/// A build script calls it like this:
///
/// ```no_run
/// # // build.rs of the crate `bar-api`, which uses types of `app-api`
/// use shelllist_daemon_core::socket::fingerprint;
///
/// fn main() -> std::io::Result<()> {
///     let crates = [("bar-api", "src"), ("app-api", "../app/src")];
///     for (_, folder) in crates {
///         println!("cargo::rerun-if-changed={folder}");
///     }
///     println!("cargo::rustc-env=API_FINGERPRINT={}", fingerprint(&crates)?);
///     Ok(())
/// }
/// ```
///
/// and the crate has it as a constant:
///
/// ```ignore
/// pub const OPENING: Opening = Opening {
///     name: ApiName::new("bar-api"),
///     fingerprint: Fingerprint::from_hex(env!("API_FINGERPRINT")),
/// };
/// ```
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
    Ok(of(files, SOCKET, encoder()))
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
fn of(mut files: Vec<File>, socket: &[(&str, &str)], encoder: &str) -> Fingerprint {
    files.sort();
    let mut sum = Sha256::new();
    let mut add = |part: &[u8]| {
        sum.update((part.len() as u64).to_be_bytes());
        sum.update(part);
    };
    add(encoder.as_bytes());
    add(&(socket.len() as u64).to_be_bytes());
    for (path, text) in socket {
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
    fn every_file_of_this_module_counts() -> io::Result<()> {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/socket");
        let mut found = Vec::new();
        collect("", &folder, &mut found)?;
        found.sort();
        let listed: Vec<File> = SOCKET
            .iter()
            .map(|(path, text)| (String::new(), (*path).into(), (*text).into()))
            .collect();
        assert!(
            found == listed,
            "`SOCKET` lists the files of src/socket, sorted"
        );
        Ok(())
    }

    #[test]
    fn the_encoder_has_an_exact_version() {
        assert!(encoder().contains("version = \"="), "{}", encoder());
    }

    #[test]
    fn the_frames_and_the_encoder_count_too() {
        let files = || vec![("a".into(), "lib.rs".into(), b"one".to_vec())];
        let first = of(files(), &[("frame.rs", "1")], "encoder 1");
        assert_eq!(first, of(files(), &[("frame.rs", "1")], "encoder 1"));
        assert_ne!(first, of(files(), &[("frame.rs", "2")], "encoder 1"));
        assert_ne!(first, of(files(), &[("frame.rs", "1")], "encoder 2"));
    }

    #[test]
    fn the_order_of_reading_makes_no_difference() {
        let mut files: Vec<File> = ["b.rs", "a.rs", "deep/c.rs", "a/b.rs"]
            .map(|path| ("x".into(), path.into(), path.as_bytes().to_vec()))
            .into();
        let first = of(files.clone(), SOCKET, encoder());
        for _ in 0..files.len() {
            files.rotate_left(1);
            assert_eq!(first, of(files.clone(), SOCKET, encoder()));
            files.reverse();
            assert_eq!(first, of(files.clone(), SOCKET, encoder()));
        }
    }
}
