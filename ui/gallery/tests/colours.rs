//! `design/tokens.toml` is the only source of colours: the frame, the kit and the Battery
//! panel write none of their own. The other two panels still have a few for their pictures.

use std::fs;
use std::path::Path;

/// How many colours a line has that are written as numbers, `0xd09a90` or `rgb(0xd0, …`.
fn written(line: &str) -> usize {
    let code = line.split("//").next().unwrap_or_default();
    let numbers = code.split("0x").skip(1).filter(|rest| {
        let digit = |it: &char| it.is_ascii_hexdigit() || *it == '_';
        let number = rest.chars().take_while(digit).filter(|it| *it != '_');
        matches!(number.count(), 6 | 8)
    });
    numbers.count() + code.matches("rgb(0x").count()
}

fn look(folder: &Path, found: &mut Vec<String>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            look(&path, found);
        } else if path.extension().is_some_and(|it| it == "rs") {
            let text = fs::read_to_string(&path).unwrap();
            let lines = text.lines().enumerate().filter(|it| written(it.1) > 0);
            found.extend(lines.map(|(at, line)| format!("{}:{}: {line}", path.display(), at + 1)));
        }
    }
}

#[test]
fn every_colour_is_a_token() {
    assert_eq!(written("flat(0x9a99_9eff); rgb(0x14, 0x16, 0x1b)"), 2);
    assert_eq!(written("rgba(0), 0x9e37_79b9_7f4a_7c15 // 0xd09a90"), 0);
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
