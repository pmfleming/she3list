//! Python v1 manifests/fingerprints use sorted, ASCII-escaped JSON with spaces.
//! This is NOT the compact encoding of native durable system approval records.
use anyhow::{Result, ensure};
use serde_json::Value;

pub fn python_json(value: &Value) -> Result<String> {
    Ok(match value {
        Value::Array(values) => format!(
            "[{}]",
            values
                .iter()
                .map(python_json)
                .collect::<Result<Vec<_>>>()?
                .join(", ")
        ),
        Value::Object(values) => {
            let mut pairs: Vec<_> = values.iter().collect();
            pairs.sort_by_key(|(key, _)| *key);
            format!(
                "{{{}}}",
                pairs
                    .into_iter()
                    .map(|(key, value)| Ok(format!("{}: {}", string(key)?, python_json(value)?)))
                    .collect::<Result<Vec<_>>>()?
                    .join(", ")
            )
        }
        Value::String(text) => string(text)?,
        Value::Number(number) => {
            ensure!(
                number.is_i64() || number.is_u64(),
                "non-integer identity input"
            );
            number.to_string()
        }
        _ => value.to_string(),
    })
}
fn string(text: &str) -> Result<String> {
    let encoded = serde_json::to_string(text)?;
    let mut ascii = String::new();
    for ch in encoded.chars() {
        if (' '..='~').contains(&ch) {
            ascii.push(ch);
        } else {
            for unit in ch.encode_utf16(&mut [0; 2]) {
                ascii.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    Ok(ascii)
}
pub fn fingerprint(value: &Value) -> Result<String> {
    Ok(crate::fs::hash(python_json(value)?.as_bytes()))
}
