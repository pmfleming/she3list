//! Keeps a statement inside its namespace.
//!
//! Every table, index, trigger and view of namespace `x` is named `x__...`, and
//! a statement may name nothing else that contains `__`. That is enough to stop
//! one service from touching another's tables, to stop a statement from joining
//! two namespaces (so that they could live in separate files one day), and to
//! stop a service from ending a transaction the store has opened.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Allowed {
    Read,
    Write,
    Migrate,
}

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Name(String),
    Semicolon,
    Other,
}

/// Names (quoted or not) in lower case, semicolons, and everything else.
/// String literals and comments are skipped.
fn tokens(sql: &str) -> Result<Vec<Token>, String> {
    let mut characters = sql.chars().peekable();
    let mut result = Vec::new();
    while let Some(character) = characters.next() {
        match character {
            _ if character.is_whitespace() => {}
            '-' if characters.peek() == Some(&'-') => {
                for skipped in characters.by_ref() {
                    if skipped == '\n' {
                        break;
                    }
                }
            }
            '/' if characters.peek() == Some(&'*') => {
                characters.next();
                let mut previous = ' ';
                loop {
                    match characters.next() {
                        Some('/') if previous == '*' => break,
                        Some(next) => previous = next,
                        None => return Err("unfinished comment".into()),
                    }
                }
            }
            '\'' | '"' | '`' | '[' => {
                let end = if character == '[' { ']' } else { character };
                let mut name = String::new();
                loop {
                    match characters.next() {
                        Some(next) if next == end => {
                            if end != ']' && characters.peek() == Some(&end) {
                                characters.next();
                                name.push(end);
                            } else {
                                break;
                            }
                        }
                        Some(next) => name.push(next),
                        None => return Err("unfinished quotation".into()),
                    }
                }
                result.push(if character == '\'' {
                    Token::Other
                } else {
                    Token::Name(name.to_lowercase())
                });
            }
            ';' => result.push(Token::Semicolon),
            _ if character.is_alphanumeric() || character == '_' => {
                let mut name = String::from(character);
                while let Some(next) = characters.peek().copied() {
                    if next.is_alphanumeric() || next == '_' || next == '$' {
                        name.push(next);
                        characters.next();
                    } else {
                        break;
                    }
                }
                result.push(if character.is_numeric() {
                    Token::Other
                } else {
                    Token::Name(name.to_lowercase())
                });
            }
            _ => result.push(Token::Other),
        }
    }
    Ok(result)
}

pub(crate) fn check(sql: &str, namespace: &str, allowed: Allowed) -> Result<(), String> {
    let tokens = tokens(sql)?;
    let Some(Token::Name(first)) = tokens.first() else {
        return Err("the statement does not start with a keyword".into());
    };
    let reads = ["select", "with", "values"];
    let writes = ["insert", "update", "delete", "replace"];
    let defines = ["create", "alter", "drop"];
    let keyword = first.as_str();
    let fits = match allowed {
        Allowed::Read => reads.contains(&keyword),
        Allowed::Write => reads.contains(&keyword) || writes.contains(&keyword),
        Allowed::Migrate => writes.contains(&keyword) || defines.contains(&keyword),
    };
    if !fits {
        return Err(format!("`{keyword}` statements are not allowed here"));
    }
    let prefix = format!("{namespace}__");
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Token::Name(name) => {
                if name.contains("__") && !name.starts_with(&prefix) {
                    return Err(format!("`{name}` is outside the namespace `{namespace}`"));
                }
                if name.starts_with("sqlite_") || name.starts_with("pragma_") {
                    return Err(format!("`{name}` belongs to the engine"));
                }
                if allowed == Allowed::Migrate && name == "deferrable" {
                    return Err("deferred constraints would make COMMIT itself fail".into());
                }
            }
            // A migration arrives here one statement at a time, and a trigger
            // has semicolons inside.
            Token::Semicolon if allowed != Allowed::Migrate && index + 1 < tokens.len() => {
                return Err("only one statement at a time".into());
            }
            Token::Semicolon | Token::Other => {}
        }
    }
    Ok(())
}

/// Lower-case letters and digits, starting with a letter. No underscore, so a
/// prefix can never be mistaken for another namespace's.
pub(crate) fn valid_namespace(name: &str) -> bool {
    name.len() <= 32
        && name != "store"
        && name.starts_with(|first: char| first.is_ascii_lowercase())
        && name
            .chars()
            .all(|next| next.is_ascii_lowercase() || next.is_ascii_digit())
}

/// A table or column name that can be put into SQL as it is.
pub(crate) fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(|first: char| first.is_ascii_digit())
        && name
            .chars()
            .all(|next| next.is_ascii_alphanumeric() || next == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_statement_stays_in_its_namespace() {
        for sql in [
            "SELECT * FROM app__points WHERE note = 'bar__secret; COMMIT'",
            "select a.x from \"app__points\" a -- bar__x\n",
            "WITH n AS (SELECT 1) SELECT * FROM n;",
        ] {
            assert_eq!(check(sql, "app", Allowed::Read), Ok(()), "{sql}");
        }
        for sql in [
            "SELECT * FROM bar__points",
            "SELECT * FROM \"BAR__points\"",
            "SELECT * FROM [bar__points]",
            "SELECT * FROM app__a JOIN `bar__b`",
            "SELECT * FROM sqlite_schema",
            "SELECT * FROM pragma_table_info('app__a')",
            "SELECT * FROM store__namespaces",
            "SELECT 1; SELECT 2",
            "DELETE FROM app__points",
            "PRAGMA query_only=0",
            "",
            "SELECT 'unfinished",
        ] {
            assert!(check(sql, "app", Allowed::Read).is_err(), "{sql}");
        }
    }

    #[test]
    fn nobody_else_ends_the_transaction() {
        for allowed in [Allowed::Read, Allowed::Write, Allowed::Migrate] {
            for sql in [
                "COMMIT",
                "END",
                "ROLLBACK",
                "BEGIN",
                "SAVEPOINT a",
                "RELEASE a",
                "PRAGMA synchronous=OFF",
                "ATTACH 'x' AS y",
                "DETACH y",
                "VACUUM",
                "EXPLAIN SELECT 1",
                "/* x */ COMMIT",
                ";COMMIT",
            ] {
                assert!(check(sql, "app", allowed).is_err(), "{sql}");
            }
        }
        assert!(check("DELETE FROM app__a; COMMIT", "app", Allowed::Write).is_err());
    }

    #[test]
    fn migrations_may_define_triggers_but_not_reach_out() {
        let trigger = "CREATE TRIGGER app__t AFTER INSERT ON app__a BEGIN DELETE FROM app__b; END;";
        assert_eq!(check(trigger, "app", Allowed::Migrate), Ok(()));
        assert!(
            check(
                &trigger.replace("app__b", "bar__b"),
                "app",
                Allowed::Migrate
            )
            .is_err()
        );
        assert!(check(trigger, "app", Allowed::Write).is_err());
        let deferred = "CREATE TABLE app__c(a REFERENCES app__a DEFERRABLE INITIALLY DEFERRED)";
        assert!(check(deferred, "app", Allowed::Migrate).is_err());
    }

    #[test]
    fn names() {
        assert!(valid_namespace("nmlog2") && plain_name("timestamp_ms"));
        for bad in ["", "store", "a_b", "A", "2a", "é"] {
            assert!(!valid_namespace(bad), "{bad}");
        }
        assert!(!plain_name("a b") && !plain_name("1a") && !plain_name("a\"b"));
    }
}
