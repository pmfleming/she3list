//! Rules for the fields of a contract, shared by the macro and the scanner.

/// A stable identifier: lowercase words separated by dots, such as
/// `kit.focus.next`. At least two words, so that every identifier has a scope.
pub fn check_id(id: &str) -> Result<(), &'static str> {
    const RULE: &str = "`id` must be lowercase words separated by dots, such as \"kit.focus.next\": \
         two or more words, each starting with a letter and holding only a-z, 0-9 and _";
    let mut words = 0;
    for word in id.split('.') {
        words += 1;
        let bytes = word.as_bytes();
        let starts_with_letter = bytes.first().is_some_and(u8::is_ascii_lowercase);
        let valid = bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_');
        if !starts_with_letter || !valid {
            return Err(RULE);
        }
    }
    if words < 2 { Err(RULE) } else { Ok(()) }
}

/// A one-sentence promise in plain language, on one line.
pub fn check_promise(promise: &str) -> Result<(), &'static str> {
    if promise.trim().is_empty() {
        Err("`promise` is empty: state in one plain sentence what the item guarantees")
    } else if promise.chars().any(char::is_control) {
        Err("`promise` must be one sentence on one line")
    } else if promise.trim() != promise {
        Err("`promise` must not start or end with spaces")
    } else if !promise.ends_with('.') {
        Err("`promise` must be a sentence that ends with a full stop")
    } else {
        Ok(())
    }
}

/// The formal statement.
pub fn check_statement(statement: &str) -> Result<(), &'static str> {
    if statement.trim().is_empty() {
        Err("the formal statement is empty")
    } else {
        Ok(())
    }
}

/// A path below the crate's directory, for a statement held in a sibling file.
pub fn check_statement_file(path: &str) -> Result<(), &'static str> {
    let inside = !path.is_empty()
        && !path.contains('\\')
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."));
    if inside {
        Ok(())
    } else {
        Err("`statement_file` must be a relative path below the crate's directory, without `..`")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers() {
        for good in ["kit.focus", "kit.focus_2.next", "a.b.c.d"] {
            assert!(check_id(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "kit",
            "Kit.focus",
            "kit..focus",
            ".kit.a",
            "kit.2a",
            "kit.a-b",
            "kit.a\n",
            "kit.é",
        ] {
            assert!(check_id(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn promises() {
        assert!(check_promise("Moving focus never leaves the list.").is_ok());
        for bad in ["", "  ", "No full stop", "Two\nlines.", " Padded."] {
            assert!(check_promise(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn statement_files_stay_in_the_crate() {
        assert!(check_statement_file("specs/focus.lean").is_ok());
        for bad in ["", "/etc/x", "../x", "a/../../x", "a//b", "./a", "a\\b"] {
            assert!(check_statement_file(bad).is_err(), "{bad:?}");
        }
    }
}
