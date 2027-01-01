//! A stored point as text: the JSON of its type, without the fields that say nothing.
//!
//! A point has eighty fields and most are zero for most applications. Every field has a
//! default, so what is missing reads as it was.
use super::ResourceHistoryPoint;
use crate::model::HistoricalResourceUsage;
use serde_json::{Map, Value};
use std::sync::LazyLock;

static NOTHING: LazyLock<Value> =
    LazyLock::new(|| serde_json::to_value(HistoricalResourceUsage::default()).unwrap_or_default());

pub(super) fn encode(point: &ResourceHistoryPoint) -> serde_json::Result<String> {
    let mut value = serde_json::to_value(point)?;
    if let (Some(fields), Some(nothing)) = (value.as_object_mut(), NOTHING.as_object()) {
        shorten(fields, nothing);
    }
    Ok(value.to_string())
}

fn shorten(fields: &mut Map<String, Value>, nothing: &Map<String, Value>) {
    fields.retain(|name, value| match (value, nothing.get(name)) {
        (Value::Object(inner), Some(Value::Object(nothing))) => {
            shorten(inner, nothing);
            !inner.is_empty()
        }
        // Minus zero is equal to zero and is another text.
        (value, Some(nothing)) => {
            value != nothing || value.as_f64().is_some_and(f64::is_sign_negative)
        }
        (_, None) => true,
    });
}

pub(super) fn decode(text: &str) -> serde_json::Result<ResourceHistoryPoint> {
    serde_json::from_str(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_reads_back_as_it_was_and_an_idle_one_is_short() {
        for mut point in app_api::examples::history().points {
            point.resources.metric_availability = crate::model::MetricAvailability::empty();
            let text = encode(&point).unwrap();
            assert_eq!(
                serde_json::to_string(&decode(&text).unwrap()).unwrap(),
                serde_json::to_string(&point).unwrap()
            );
        }
        let idle = ResourceHistoryPoint {
            timestamp_ms: 15_000,
            duration_ms: 15_000,
            resources: HistoricalResourceUsage {
                coverage: -0.0,
                ..Default::default()
            },
        };
        let text = encode(&idle).unwrap();
        assert_eq!(
            text,
            r#"{"coverage":-0.0,"duration_ms":15000,"timestamp_ms":15000}"#
        );
        assert!(decode(&text).unwrap().resources.coverage.is_sign_negative());
    }
}
