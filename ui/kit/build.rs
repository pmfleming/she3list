//! Turns the design's data into Rust: `design/tokens.toml` becomes
//! `kit::tokens`, the files under `design/icons` become `kit::Sign` and
//! `kit::Art`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tokens {
    colour: BTreeMap<String, BTreeMap<String, String>>,
    hue: BTreeMap<String, String>,
    battery: BTreeMap<String, String>,
    mix: BTreeMap<String, f32>,
    #[serde(rename = "type")]
    text: Text,
    radius: BTreeMap<String, f32>,
    space: BTreeMap<String, f32>,
    elevation: BTreeMap<String, BTreeMap<String, f32>>,
    motion: BTreeMap<String, u64>,
    size: BTreeMap<String, f32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Text {
    family: String,
    style: BTreeMap<String, [f32; 3]>,
}

fn main() {
    let design = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../design");
    let design = design.canonicalize().expect("design folder");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let file = design.join("tokens.toml");
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed={}", file.display());
    println!("cargo::rerun-if-changed={}", design.join("icons").display());

    let text = fs::read_to_string(&file).expect("tokens.toml");
    let tokens: Tokens = toml::from_str(&text).unwrap_or_else(|error| panic!("tokens: {error}"));
    fs::write(out.join("tokens.rs"), tokens_source(&tokens)).unwrap();

    let mut icons = String::new();
    let signs = design.join("icons/sign");
    icon_enum(
        &mut icons,
        "Sign",
        "sign",
        "A line sign, drawn in the text colour.",
        &signs,
    );
    let art = design.join("icons/art");
    icon_enum(
        &mut icons,
        "Art",
        "art",
        "A small picture with its own colours.",
        &art,
    );
    fs::write(out.join("icons.rs"), icons).unwrap();
}

fn colour(text: &str) -> String {
    let hex = text.strip_prefix('#').unwrap_or_default();
    let value = u32::from_str_radix(hex, 16).unwrap_or_else(|_| panic!("bad colour {text:?}"));
    let value = match hex.len() {
        6 => value << 8 | 0xff,
        8 => value,
        _ => panic!("bad colour {text:?}"),
    };
    let [r, g, b, a] = value.to_be_bytes().map(|byte| f32::from(byte) / 255.);
    format!("Rgba {{ r: {r:?}, g: {g:?}, b: {b:?}, a: {a:?} }}")
}

fn tokens_source(tokens: &Tokens) -> String {
    let mut out = String::new();
    let dark = tokens.colour.get("dark").expect("[colour.dark]");
    let line = &mut out;
    writeln!(line, "/// The colour roles of the design.").unwrap();
    writeln!(
        line,
        "#[derive(Debug, Clone, Copy, PartialEq)]\npub struct Palette {{"
    )
    .unwrap();
    for name in dark.keys() {
        writeln!(
            line,
            "/// `{name}` in `design/tokens.toml`.\npub {name}: Rgba,"
        )
        .unwrap();
    }
    writeln!(line, "}}").unwrap();
    for (scheme, colours) in &tokens.colour {
        assert!(
            colours.keys().eq(dark.keys()),
            "[colour.{scheme}] must have the same names as [colour.dark]"
        );
        let constant = scheme.to_uppercase();
        writeln!(
            line,
            "/// `[colour.{scheme}]`.\npub const {constant}: Palette = Palette {{"
        )
        .unwrap();
        for (name, value) in colours {
            writeln!(line, "{name}: {},", colour(value)).unwrap();
        }
        writeln!(line, "}};").unwrap();
    }

    writeln!(line, "/// Muted colours for tiles and pictures.").unwrap();
    writeln!(
        line,
        "#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub enum Hue {{"
    )
    .unwrap();
    for name in tokens.hue.keys() {
        writeln!(line, "/// `{name}`\n{},", pascal(name)).unwrap();
    }
    writeln!(
        line,
        "}}\nimpl Hue {{\n/// Every hue.\npub const ALL: &'static [Self] = &["
    )
    .unwrap();
    for name in tokens.hue.keys() {
        writeln!(line, "Self::{},", pascal(name)).unwrap();
    }
    writeln!(
        line,
        "];\n/// Its colour.\npub const fn rgba(self) -> Rgba {{ match self {{"
    )
    .unwrap();
    for (name, value) in &tokens.hue {
        writeln!(line, "Self::{} => {},", pascal(name), colour(value)).unwrap();
    }
    writeln!(line, "}} }}\n}}").unwrap();

    writeln!(
        line,
        "/// The one font family.\npub const FAMILY: &str = {:?};",
        tokens.text.family
    )
    .unwrap();
    module(
        line,
        "text",
        "The type scale.",
        &tokens.text.style,
        |[size, height, weight]| {
            format!(
                "TextSpec = TextSpec {{ size: px({size:?}), line: px({height:?}), weight: {weight:?} }}"
            )
        },
    );
    let pixels = |value: &f32| format!("Pixels = px({value:?})");
    module(line, "radius", "Corners.", &tokens.radius, pixels);
    module(line, "space", "Distances.", &tokens.space, pixels);
    module(
        line,
        "size",
        "Sizes of the frame's parts.",
        &tokens.size,
        pixels,
    );
    module(
        line,
        "mix",
        "Shares of one colour laid over another, 0 to 1.",
        &tokens.mix,
        |value| format!("f32 = {:?}", value / 100.),
    );
    module(
        line,
        "battery",
        "The colours of a drawn battery.",
        &tokens.battery,
        |value| format!("Rgba = {}", colour(value)),
    );
    module(line, "motion", "Durations.", &tokens.motion, |value| {
        format!("Duration = Duration::from_millis({value})")
    });
    for (name, values) in &tokens.elevation {
        module(
            line,
            &format!("elevation_{name}"),
            "A shadow.",
            values,
            pixels,
        );
    }
    out
}

fn module<T>(
    out: &mut String,
    name: &str,
    about: &str,
    values: &BTreeMap<String, T>,
    constant: impl Fn(&T) -> String,
) {
    writeln!(
        out,
        "/// {about}\n#[allow(unused_imports)]\npub mod {name} {{\nuse super::*;"
    )
    .unwrap();
    for (key, value) in values {
        let upper = key.to_uppercase();
        writeln!(out, "/// `{key}`\npub const {upper}: {};", constant(value)).unwrap();
    }
    writeln!(out, "}}").unwrap();
}

/// `n-off` becomes `NOff`.
fn pascal(name: &str) -> String {
    name.split(['-', '_'])
        .flat_map(|part| {
            let (first, rest) = part.split_at(1);
            [first.to_uppercase(), rest.to_owned()]
        })
        .collect()
}

fn icon_enum(out: &mut String, name: &str, folder: &str, about: &str, path: &Path) {
    let mut files: Vec<String> = fs::read_dir(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .filter_map(|entry| entry.unwrap().file_name().into_string().ok())
        .filter_map(|file| file.strip_suffix(".svg").map(str::to_owned))
        .collect();
    files.sort();
    let mut list = |head: &str, item: &dyn Fn(&str) -> String, tail: &str| {
        writeln!(out, "{head}").unwrap();
        for file in &files {
            writeln!(out, "{}", item(file)).unwrap();
        }
        writeln!(out, "{tail}").unwrap();
    };
    list(
        &format!(
            "/// {about} One per file in `design/icons/{folder}`.\n\
             #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]\npub enum {name} {{"
        ),
        &|file| format!("/// `{file}.svg`\n{},", pascal(file)),
        "}",
    );
    list(
        &format!(
            "impl {name} {{\n/// Every one, by file name.\npub const ALL: &'static [Self] = &["
        ),
        &|file| format!("Self::{},", pascal(file)),
        "];",
    );
    list(
        "/// Its path in the kit's asset source.\npub const fn path(self) -> &'static str { match self {",
        &|file| format!("Self::{} => \"{folder}/{file}.svg\",", pascal(file)),
        "} }",
    );
    list(
        "pub(crate) const fn bytes(self) -> &'static [u8] { match self {",
        &|file| {
            let file_path = path.join(format!("{file}.svg"));
            format!("Self::{} => include_bytes!({:?}),", pascal(file), file_path)
        },
        "} }\n}",
    );
}
