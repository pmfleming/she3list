//! Python v1 manifests/fingerprints use sorted, ASCII-escaped JSON with spaces.
//! This is NOT the compact encoding of native durable system approval records.
use anyhow::Result;
use serde::Serialize;
use serde_json::{Value, ser::Formatter};
use std::io::{self, Write};

struct Python;
impl Formatter for Python {
    fn begin_array_value<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        writer.write_all(if first { b"" } else { b", " })
    }
    fn begin_object_key<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        self.begin_array_value(writer, first)
    }
    fn begin_object_value<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        writer.write_all(b": ")
    }
    fn write_string_fragment<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        fragment: &str,
    ) -> io::Result<()> {
        for ch in fragment.chars() {
            if (' '..='~').contains(&ch) {
                writer.write_all(&[ch as u8])?;
                continue;
            }
            for unit in ch.encode_utf16(&mut [0; 2]) {
                write!(writer, "\\u{unit:04x}")?;
            }
        }
        Ok(())
    }
    fn write_f64<W: ?Sized + Write>(&mut self, _: &mut W, _: f64) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "non-integer identity input",
        ))
    }
}

pub fn python_json(value: &Value) -> Result<String> {
    // The keys are sorted here, because `preserve_order` of serde_json would keep the
    // order of insertion, and any package in the same Cargo call can turn it on.
    let mut value = value.clone();
    value.sort_all_objects();
    // Let serde handle JSON escaping and nesting; customize only the v1 wire rules.
    let mut serializer = serde_json::Serializer::with_formatter(Vec::new(), Python);
    value.serialize(&mut serializer)?;
    Ok(String::from_utf8(serializer.into_inner())?)
}
pub fn fingerprint(value: &Value) -> Result<String> {
    Ok(crate::fs::hash(python_json(value)?.as_bytes()))
}

#[cfg(test)]
#[expect(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    reason = "the encoding under test is JSON"
)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keys_are_sorted_at_every_level_whatever_order_they_were_inserted_in() {
        let value = json!({ "b": [{ "z": 1, "a": 2 }], "a": { "d": null, "c": "\u{e9}" } });
        assert_eq!(
            python_json(&value).unwrap(),
            r#"{"a": {"c": "\u00e9", "d": null}, "b": [{"a": 2, "z": 1}]}"#
        );
    }
}
