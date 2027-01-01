//! Reads one record of a caller.
//!
//! A refusal goes back to the caller and may get into a log, and a record can carry a
//! password. So a refusal says which field is wrong and what belongs there, never what
//! came: the errors of `serde_json` quote it, and do not leave this file.
//!
//! `params` can have up to 128 MiB. It stays text and is not looked at here.
use super::{ClientMessage, ClientRequest, ClientRoute};
use serde::de::{DeserializeOwned, Error, MapAccess, Visitor, value::MapAccessDeserializer};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use std::fmt;

/// The fields of every operation. Which of them count, `op` decides.
#[derive(Deserialize)]
struct Record {
    #[serde(default, deserialize_with = "text")]
    op: Option<Box<RawValue>>,
    #[serde(default, deserialize_with = "text")]
    id: Option<Box<RawValue>>,
    #[serde(default, deserialize_with = "text")]
    method: Option<Box<RawValue>>,
    #[serde(default, deserialize_with = "text")]
    params: Option<Box<RawValue>>,
    #[serde(default, deserialize_with = "text")]
    streams: Option<Box<RawValue>>,
    #[serde(default, deserialize_with = "text")]
    request_id: Option<Box<RawValue>>,
    #[serde(default, deserialize_with = "text")]
    route: Option<Box<RawValue>>,
}

/// Also of `null`, which is not the same as a field that is missing.
fn text<'de, D: Deserializer<'de>>(value: D) -> Result<Option<Box<RawValue>>, D::Error> {
    Box::deserialize(value).map(Some)
}

fn read<T: DeserializeOwned, E: Error>(
    field: &'static str,
    kind: &str,
    value: Option<Box<RawValue>>,
) -> Result<T, E> {
    let value = value.ok_or_else(|| E::missing_field(field))?;
    serde_json::from_str(value.get())
        .map_err(|_| E::custom(format_args!("the field `{field}` is not {kind}")))
}

impl Record {
    fn request<E: Error>(self) -> Result<ClientRequest, E> {
        const TEXT: &str = "a text";
        const OPS: &str = "one of `call`, `subscribe`, `cancel`, `release`, `shutdown`";
        let op: String = read("op", OPS, self.op)?;
        let id = || read("id", TEXT, self.id);
        Ok(match op.as_str() {
            "call" => ClientRequest::Call {
                id: id()?,
                method: read("method", TEXT, self.method)?,
                params: self.params.unwrap_or_else(|| RawValue::NULL.to_owned()),
            },
            "subscribe" => ClientRequest::Subscribe {
                id: id()?,
                streams: match self.streams {
                    None => Vec::new(),
                    streams => read("streams", "a list of names", streams)?,
                },
            },
            "cancel" => ClientRequest::Cancel {
                id: id()?,
                request_id: read("request_id", TEXT, self.request_id)?,
            },
            "release" => ClientRequest::Release { id: id()? },
            "shutdown" => ClientRequest::Shutdown { id: id()? },
            _ => return Err(E::custom(format_args!("the field `op` is not {OPS}"))),
        })
    }
}

impl<'de> Deserialize<'de> for ClientMessage {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut is_record = false;
        let message = deserializer.deserialize_map(Fields(&mut is_record));
        // Before the first field, the error is about the whole line and quotes it.
        message.map_err(|error| match is_record {
            true => error,
            false => D::Error::custom("the line is not a JSON record"),
        })
    }
}

struct Fields<'a>(&'a mut bool);

impl<'de> Visitor<'de> for Fields<'_> {
    type Value = ClientMessage;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a record")
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<ClientMessage, A::Error> {
        *self.0 = true;
        let mut record = Record::deserialize(MapAccessDeserializer::new(map))?;
        let route = match record.route.take() {
            None => None,
            route => read::<Option<ClientRoute>, _>("route", "a route", route)?,
        };
        Ok(ClientMessage {
            request: record.request()?,
            route,
        })
    }
}
