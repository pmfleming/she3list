//! `design/tokens.toml` is the only source of colours: the frame, the kit and the Battery
//! panel write none of their own. The other two panels still have a few for their pictures.
//!
//! One is allowed, for it is none: what draws nothing is written `gpui::rgba(0)`, and only
//! so.
//!
//! This reads the code and does not run it, so a number that becomes a colour far from where
//! it is written is not seen: parts with small names, `let r = 0.82; Rgba { r, .. }`, a
//! function that returns one, or `13_671_056.into()`.

use std::fs;
use std::path::Path;

/// The last letter there can be is no colour, though it has as many digits as one.
const LAST_LETTER: &str = "10ffff";
/// What makes a colour of numbers. Whatever is given to them, it is no token.
const MAKES: [&str; 4] = ["rgb", "rgba", "hsl", "hsla"];
/// What is a colour by its name.
const NAMED: [&str; 11] = [
    "black",
    "white",
    "red",
    "green",
    "blue",
    "yellow",
    "opaque_grey",
    "transparent_black",
    "transparent_white",
    "solid_black",
    "solid_white",
];
/// The parts of a colour. How much of it is seen is none: a token can be made paler.
const PARTS: [&str; 6] = ["r", "g", "b", "h", "s", "l"];

/// A piece of code. Comments are none.
#[derive(Debug, Clone, PartialEq)]
enum Piece {
    Word(String),
    Number(String),
    /// What stands in a text.
    Text(String),
    Sign(char),
}

/// The letters of a text that begins at `at`, which is where its first mark is, and where
/// it is over. Nothing is hidden in one with `raw` hashes around it.
fn text(all: &[char], at: usize, raw: Option<usize>) -> (String, usize) {
    let hashes = raw.unwrap_or(0);
    let mut i = at + 1;
    while i < all.len() {
        let closes = || (1..=hashes).all(|n| all.get(i + n) == Some(&'#'));
        match all[i] {
            '\\' if raw.is_none() => i += 1,
            '"' if closes() => break,
            _ => {}
        }
        i += 1;
    }
    let end = i.min(all.len());
    (all[at + 1..end].iter().collect(), end + 1 + hashes)
}

/// Where a comment that begins at `at` is over. One in signs can hold others.
fn comment(all: &[char], at: usize) -> usize {
    let two = |i: usize| (all.get(i).copied(), all.get(i + 1).copied());
    let mut i = at;
    if two(at) == (Some('/'), Some('/')) {
        while i < all.len() && all[i] != '\n' {
            i += 1;
        }
        return i;
    }
    let mut deep = 0;
    while i < all.len() {
        match two(i) {
            (Some('/'), Some('*')) => (deep, i) = (deep + 1, i + 2),
            (Some('*'), Some('/')) => (deep, i) = (deep - 1, i + 2),
            _ => i += 1,
        }
        if deep == 0 {
            break;
        }
    }
    i
}

/// The pieces of some code, each with its line.
fn pieces(code: &str) -> Vec<(usize, Piece)> {
    let all: Vec<char> = code.chars().collect();
    let next = |i: usize| all.get(i).copied().unwrap_or(' ');
    let word = |it: char| it.is_alphanumeric() || it == '_';
    let (mut i, mut line, mut found) = (0, 1, Vec::new());
    while i < all.len() {
        let from = i;
        let piece = match all[i] {
            '/' if matches!(next(i + 1), '/' | '*') => {
                i = comment(&all, i);
                None
            }
            '"' => {
                let (text, end) = text(&all, i, None);
                i = end;
                Some(Piece::Text(text))
            }
            // One letter, and not the name of a lifetime.
            '\'' if next(i + 1) == '\\' || next(i + 2) == '\'' => {
                i += if next(i + 1) == '\\' { 3 } else { 2 };
                while i < all.len() && all[i] != '\'' {
                    i += 1;
                }
                i += 1;
                None
            }
            it if it.is_ascii_digit() => {
                while word(next(i)) || next(i) == '.' && next(i + 1).is_ascii_digit() {
                    i += 1;
                }
                Some(Piece::Number(all[from..i].iter().collect()))
            }
            it if word(it) => {
                while word(next(i)) {
                    i += 1;
                }
                let name: String = all[from..i].iter().collect();
                let hashes = all[i..].iter().take_while(|it| **it == '#').count();
                if matches!(&*name, "r" | "br" | "cr") && next(i + hashes) == '"' {
                    let (text, end) = text(&all, i + hashes, Some(hashes));
                    i = end;
                    Some(Piece::Text(text))
                } else {
                    Some(Piece::Word(name))
                }
            }
            it => {
                i += 1;
                (!it.is_whitespace()).then_some(Piece::Sign(it))
            }
        };
        found.extend(piece.map(|it| (line, it)));
        line += all[from..i.min(all.len())]
            .iter()
            .filter(|it| **it == '\n')
            .count();
    }
    found
}

/// Is it a number with as many digits as a colour?
fn is_long(number: &str) -> bool {
    let Some(digits) = number.strip_prefix("0x") else {
        return false;
    };
    let digits = digits.chars().filter(|it| *it != '_');
    let digits: String = digits.take_while(char::is_ascii_hexdigit).collect();
    matches!(digits.len(), 3 | 6 | 8) && !digits.eq_ignore_ascii_case(LAST_LETTER)
}

/// Is there a colour in a text, `#d09a90`? A short one, `#fff`, has to be all of it.
fn is_told(text: &str) -> bool {
    text.split('#').skip(1).any(|rest| {
        let digits = rest.chars().take_while(|it| it.is_ascii_alphanumeric());
        let digits: String = digits.collect();
        let short = matches!(digits.len(), 3 | 4) && text.len() == digits.len() + 1;
        let long = matches!(digits.len(), 6 | 8);
        (short || long) && digits.chars().all(|it| it.is_ascii_hexdigit())
    })
}

/// Does it have the name of a constant?
fn is_constant(name: &str) -> bool {
    name.starts_with(|it: char| it.is_ascii_uppercase())
        && !name.contains(|it: char| it.is_ascii_lowercase())
}

/// Is a part of the colour a number that is made here, `Rgba { r: 0.82, … }`, or one with a
/// name, `Rgba { r: RED, … }`?
fn is_made(rest: &[(usize, Piece)]) -> bool {
    let end = rest.iter().position(|it| it.1 == Piece::Sign('}'));
    let inside = &rest[..end.unwrap_or(rest.len())];
    inside.windows(3).any(|three| match three {
        [
            (_, Piece::Word(part)),
            (_, Piece::Sign(':')),
            (_, Piece::Number(_)),
        ] => PARTS.contains(&part.as_str()),
        [
            (_, Piece::Word(part)),
            (_, Piece::Sign(':')),
            (_, Piece::Word(name)),
        ] => PARTS.contains(&part.as_str()) && is_constant(name),
        _ => false,
    })
}

/// The lines at which some code writes a colour of its own.
fn colours(code: &str) -> Vec<usize> {
    let all = pieces(code);
    let sign = |at: usize, sign: char| all.get(at).is_some_and(|it| it.1 == Piece::Sign(sign));
    let mut lines = Vec::new();
    for (at, (line, piece)) in all.iter().enumerate() {
        let first = all.get(at + 2).map(|it| &it.1);
        let calls = sign(at + 1, '(');
        // It belongs to something else, `hue.rgba()`, or is made here.
        let before = at.checked_sub(1).map(|at| &all[at].1);
        let other =
            before == Some(&Piece::Sign('.')) || before == Some(&Piece::Word("fn".to_owned()));
        let is_colour = match piece {
            Piece::Number(number) => is_long(number),
            Piece::Text(text) => is_told(text),
            Piece::Word(name) if calls && MAKES.contains(&name.as_str()) => {
                let nothing = first == Some(&Piece::Number("0".to_owned()));
                !other && !(name == "rgba" && nothing && sign(at + 3, ')'))
            }
            Piece::Word(name) if calls && NAMED.contains(&name.as_str()) => {
                !other && sign(at + 2, ')')
            }
            Piece::Word(name) if name == "Rgba" || name == "Hsla" => {
                let from = all.get(at + 3).map(|it| &it.1);
                let from =
                    matches!(from, Some(Piece::Word(it)) if it == "from" || it == "try_from");
                let from = from && sign(at + 1, ':') && sign(at + 2, ':');
                from || sign(at + 1, '{') && is_made(&all[at + 2..])
            }
            _ => false,
        };
        if is_colour && lines.last() != Some(line) {
            lines.push(*line);
        }
    }
    lines
}

fn look(folder: &Path, found: &mut Vec<String>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            look(&path, found);
        } else if path.extension().is_some_and(|it| it == "rs") {
            let text = fs::read_to_string(&path).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            let own = colours(&text).into_iter();
            found.extend(own.map(|at| format!("{}:{at}: {}", path.display(), lines[at - 1])));
        }
    }
}

#[test]
fn every_colour_is_a_token() {
    let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut found = Vec::new();
    for folder in ["frame/src", "kit/src", "panels/battery/src"] {
        look(&ui.join(folder), &mut found);
    }
    assert!(
        found.is_empty(),
        "colours beside the tokens:\n{}",
        found.join("\n")
    );
}

#[test]
fn a_colour_is_seen_however_it_is_written() {
    for line in [
        "flat(0x9a99_9eff)",
        "rgb(0xd09a90)",
        "rgb(0xd09a90u32)",
        "rgb(0x10ffff)",
        "rgb(0xfff)",
        "rgb(13_671_056)",
        "rgba(0x14)",
        "rgb(208, 154, 144)",
        "hsla(0.03, 0.4, 0.69, 1.)",
        "hsl(0.03, 0.4, 0.69)",
        "Rgba { r: 0.82, g: 0.6, b: 0.56, a: 1. }",
        "Rgba {\n    r: 0.82,\n    ..ink\n}",
        "Hsla { h: 0.03, s, l, a }",
        "gpui::red()",
        "white()",
        "gpui::transparent_black()",
        "Rgba::try_from(\"#d09a90\")",
        "ink(\"#fff\")",
        "ink(\"#D09A90CC\")",
        "r#\"<path fill='#d09a90'/>\"#",
        "const INK: u32 = 13_671_056; rgb(INK)",
        "rgb(0xd0 << 16 | 0x9a << 8 | 0x90)",
        "Rgba { r: R, g: G, b: B, a: 1. }",
        "Rgba { r: 1. - 0.18, ..ink }",
        "Rgba::from(13671056)",
        "Hsla::from(ink(3))",
        "gpui::Rgba::from(INK)",
        "link(\"https://example.org\", 0xd09a90)",
        "('\"', 0xd09a90, '\"')",
        "/* one */ 0xd09a90",
    ] {
        assert_eq!(colours(line), [1], "{line}");
    }
    for line in [
        // Nothing is drawn with it: that is how the clear colour is written.
        "gpui::rgba(0)",
        "char::from_u32(0x10FFFF)",
        "0x9e37_79b9_7f4a_7c15 // 0xd09a90",
        "/* 0xd09a90 /* gpui::red() */ \"#fff\" */",
        "mark(\"// no colour\")",
        "say(\"#12 of 200\")",
        "Hue::Sage.rgba()",
        "Rgba { a: 0.62, ..hue.rgba() }",
        "Rgba { r: part(ink.r, ground.r), g, b, a: 1. }",
        "fn white() -> Rgba { colours.ink }",
        "mask & 0xffff",
        "fn long<'a>(text: &'a str)",
    ] {
        assert!(colours(line).is_empty(), "{line}");
    }
    assert_eq!(colours("ink\n\"two\nlines\"\nrgb(1, 2, 3)"), [4]);
}
