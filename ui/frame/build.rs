//! Copies the tables of the engine's own checks for `tests/parity.rs`, which runs
//! them once more through a real window. There they mean a desk of the same name
//! that is made of the frame.

use std::path::PathBuf;
use std::{env, fs};

fn main() {
    let source = "../kit-core/tests/checks.rs";
    println!("cargo::rerun-if-changed={source}");
    println!("cargo::rerun-if-changed=build.rs");
    let text = fs::read_to_string(source).expect("the checks of kit-core are beside this crate");
    let begin = "use garden::Desk;\n";
    // The last check is about the words of the panel, not about a table.
    let end = "/// 3.45:";
    let cut = |at: Option<usize>, what: &str| {
        at.unwrap_or_else(|| panic!("{source} has no longer a line with {what:?}"))
    };
    let from = cut(text.find(begin), begin) + begin.len();
    let to = cut(text.find(end), end);
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo says where")).join("checks.rs");
    fs::write(out, &text[from..to]).expect("the output folder can be written");
}
