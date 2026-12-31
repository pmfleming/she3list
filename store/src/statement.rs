//! Statements and rows as services see them.
use std::borrow::Cow;
use turso::Value;

/// One SQL statement with its values. Build it with [`crate::sql!`].
#[derive(Clone, Debug)]
pub struct Statement {
    pub sql: Cow<'static, str>,
    pub values: Vec<Value>,
}

impl Statement {
    pub fn new(sql: impl Into<Cow<'static, str>>, values: Vec<Value>) -> Self {
        Self {
            sql: sql.into(),
            values,
        }
    }

    pub(crate) fn bytes(&self) -> u64 {
        let values: usize = self
            .values
            .iter()
            .map(|value| {
                16 + match value {
                    Value::Text(text) => text.len(),
                    Value::Blob(blob) => blob.len(),
                    Value::Null | Value::Integer(_) | Value::Real(_) => 0,
                }
            })
            .sum();
        (self.sql.len() + values) as u64
    }
}

/// `sql!("INSERT INTO app__t(a, b) VALUES (?1, ?2)", 1, "two")`
#[macro_export]
macro_rules! sql {
    ($sql:expr $(, $value:expr)* $(,)?) => {
        $crate::Statement::new($sql, vec![$($crate::Value::from($value)),*])
    };
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row(pub Vec<Value>);

impl Row {
    pub fn integer(&self, index: usize) -> Option<i64> {
        self.0.get(index)?.as_integer().copied()
    }
    pub fn real(&self, index: usize) -> Option<f64> {
        self.0.get(index)?.as_real().copied()
    }
    pub fn text(&self, index: usize) -> Option<&str> {
        self.0.get(index)?.as_text().map(String::as_str)
    }
    pub fn blob(&self, index: usize) -> Option<&[u8]> {
        self.0.get(index)?.as_blob().map(Vec::as_slice)
    }
}
