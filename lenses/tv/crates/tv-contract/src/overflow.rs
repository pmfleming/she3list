//! Whether the compiler that is running was told to check for overflow.
//!
//! `cfg(overflow_checks)` is unstable, and a build script is not told, so this
//! reads the command line by the same rules as `rustc`.

use std::ffi::OsString;
use std::path::Path;

const OFF: &str = "this crate is proved for builds with overflow checks, and they are off here. \
     Cargo reads profiles from the root of the workspace only: add `overflow-checks = true` there, \
     under `[profile.<name>.package.<this crate>]` or `[profile.<name>]`";
const UNREADABLE: &str = "cannot tell whether overflow checks are on: the command line of the \
     compiler is unreadable";

/// Why the crate must not be compiled, if it must not.
pub fn problem(args: impl Iterator<Item = OsString>) -> Option<&'static str> {
    let args: Option<Vec<String>> = args.map(|arg| arg.into_string().ok()).collect();
    let Some(args) = args.filter(|args| !args.is_empty()).and_then(expanded) else {
        return Some(UNREADABLE);
    };
    if !compiles(&args) || checks_overflow(&args) {
        None
    } else {
        Some(OFF)
    }
}

/// Replaces `@file` by the lines of the file, as `rustc` does.
fn expanded(args: Vec<String>) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for arg in args {
        match arg.strip_prefix('@') {
            Some(file) => out.extend(
                std::fs::read_to_string(file)
                    .ok()?
                    .lines()
                    .map(str::to_owned),
            ),
            None => out.push(arg),
        }
    }
    Some(out)
}

/// Whether this is a compiler that Cargo or a person started, and not an editor
/// or `rustdoc`, which make no program.
fn compiles(args: &[String]) -> bool {
    let rustdoc = args
        .first()
        .and_then(|program| Path::new(program).file_stem())
        .is_some_and(|name| name == "rustdoc");
    let names_a_crate = args
        .iter()
        .any(|a| a == "--crate-name" || a.starts_with("--crate-name="));
    names_a_crate && !rustdoc
}

/// `overflow-checks` decides; without it `debug-assertions`; without that, an
/// unoptimised build checks. The last mention of an option counts.
fn checks_overflow(args: &[String]) -> bool {
    let (mut overflow, mut debug, mut unoptimised) = (None, None, true);
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let option = match arg {
            "-O" => {
                unoptimised = false;
                continue;
            }
            "-C" | "--codegen" => args.next(),
            _ => arg
                .strip_prefix("--codegen=")
                .or_else(|| arg.strip_prefix("-C")),
        };
        let Some(option) = option else { continue };
        let (name, value) = match option.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (option, None),
        };
        match name.replace('_', "-").as_str() {
            "overflow-checks" => overflow = Some(is_yes(value)),
            "debug-assertions" => debug = Some(is_yes(value)),
            "opt-level" => unoptimised = value == Some("0"),
            _ => {}
        }
    }
    overflow.or(debug).unwrap_or(unoptimised)
}

/// `rustc` refuses every other value itself.
fn is_yes(value: Option<&str>) -> bool {
    matches!(value, None | Some("y" | "yes" | "on" | "true"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(line: &str) -> bool {
        problem(line.split(' ').map(OsString::from)).is_some()
    }

    #[test]
    fn follows_the_rules_of_the_compiler() {
        for (options, checked) in [
            ("", true),
            ("-C opt-level=0", true),
            ("-C opt-level=3", false),
            ("-Copt-level=s", false),
            ("-O", false),
            ("-C opt-level=3 -C debug-assertions=on", true),
            ("-C debug-assertions=off", false),
            ("-C opt-level=3 -C overflow-checks=on", true),
            ("-C opt-level=3 -C overflow-checks", true),
            ("--codegen opt-level=3 --codegen=overflow_checks=yes", true),
            ("-C debug-assertions=on -C overflow-checks=off", false),
            // RUSTFLAGS come after the options of the profile.
            ("-C overflow-checks=on -Coverflow-checks=no", false),
            ("--cfg overflow-checks=off", true),
        ] {
            let line = format!("rustc --crate-name x {options}");
            assert_eq!(refused(line.trim_end()), !checked, "{line}");
        }
    }

    #[test]
    fn only_a_compiler_is_judged() {
        assert!(!refused("/bin/rustdoc --crate-name x -C opt-level=3"));
        assert!(!refused("rust-analyzer-proc-macro-srv"));
        assert!(refused("/bin/clippy-driver rustc --crate-name=x -O"));
        assert!(problem(std::iter::empty()).is_some());
    }

    #[test]
    fn reads_an_argument_file() {
        let path = std::env::temp_dir().join(format!("tv-contract-args-{}", std::process::id()));
        std::fs::write(&path, "-C\noverflow-checks=off\n").expect("a file");
        let line = format!("rustc --crate-name x @{}", path.display());
        assert!(refused(&line));
        std::fs::remove_file(&path).expect("remove it");
        assert!(refused(&line), "a file that is gone cannot be judged");
    }
}
