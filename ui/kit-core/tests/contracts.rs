//! `SPECS.md` names every contract of the code, and no other.

use std::collections::BTreeSet;
use std::io::Result;
use std::path::Path;

/// What stands between `before` and the next `after`, wherever `before` is.
fn all(text: &str, before: &str, after: char) -> Vec<String> {
    text.split(before)
        .skip(1)
        .filter_map(|rest| Some(rest.split_once(after)?.0.to_owned()))
        .collect()
}

fn in_code(folder: &Path, found: &mut Vec<String>) -> Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            in_code(&path, found)?;
        } else {
            let text = std::fs::read_to_string(&path)?;
            found.extend(all(&text, " id = \"kit.", '"'));
        }
    }
    Ok(())
}

#[test]
fn the_index_names_every_contract() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut code = Vec::new();
    in_code(&root.join("src"), &mut code)?;
    let names: BTreeSet<_> = code.iter().cloned().collect();
    assert_eq!(names.len(), code.len(), "two contracts have one name");
    assert!(!names.is_empty());
    let text = std::fs::read_to_string(root.join("SPECS.md"))?;
    let (table, _) = text
        .split_once("\n## Three promises")
        .unwrap_or((&text, ""));
    let index: BTreeSet<_> = all(table, "\n| `kit.", '`').into_iter().collect();
    assert_eq!(names, index);
    Ok(())
}
