//! Types that hold a secret. [`quiet!`] gives such a type two things: a `Debug` with its name
//! only, and a `Deserialize` whose errors do not repeat what was sent.
//!
//! An error of `serde_json` quotes the value that it could not use (``invalid type: integer
//! `12345678`, expected a string``), and the daemon sends it back as a refusal. Here **every
//! field is closed** unless the type names it as an open one, so a field that is added later
//! is closed too. An error in a closed field names the field, the kind of what was sent and
//! what was expected. The same is said when something else stands in the place of the whole
//! object, and for a list, because a value in the wrong place of a list may be the secret.
//! An open field holds no secret, or has a type of its own that is quiet.
//! The name of a field that the type does not have is never said, because it may be a secret
//! that changed places with the name.
use std::{any::type_name, fmt};

use serde::{
    Deserialize,
    de::{
        self, DeserializeSeed, Deserializer, IntoDeserializer as _, MapAccess, SeqAccess,
        Unexpected, Visitor, value::StrDeserializer,
    },
};

type Names = &'static [&'static str];

/// `quiet! { Name { "field that may be repeated", … } … }`, for types that derive with
/// `#[serde(remote = "Self")]`. Without that there are two `Deserialize`; with it and
/// without this there is none. So a type has either both or does not compile.
macro_rules! quiet {
    ($($name:ident { $($open:literal),* $(,)? })+) => {$(
        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct(stringify!($name)).finish_non_exhaustive()
            }
        }
        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                Self::deserialize($crate::quiet::Quiet::fields(from, &[$($open),*]))
                    .map_err($crate::quiet::Unsaid::into_inner)
            }
        }
        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
                Self::serialize(self, to)
            }
        }
    )+};
}
pub(crate) use quiet;

/// Reads JSON as a type that is none of this crate and has a secret among its fields, such as
/// the request that a command reads from its standard input. An error quotes nothing of what
/// was sent, also not the name of an unknown field, except in the fields of `open`: those hold
/// no secret, or have a type of this crate.
///
/// # Errors
///
/// The text is not JSON, or not of this type.
pub fn read_quietly<'de, T: Deserialize<'de>>(
    text: &'de str,
    open: &'static [&'static str],
) -> serde_json::Result<T> {
    let mut from = serde_json::Deserializer::from_str(text);
    let read = T::deserialize(Quiet::fields(&mut from, open)).map_err(Unsaid::into_inner)?;
    from.end()?;
    Ok(read)
}

/// A text without anything that was sent.
struct Clean(String);
impl fmt::Display for Clean {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// An error that was made without what was sent. The error in it is that of the reader below,
/// which adds the place in the text.
#[derive(Debug)]
pub(crate) struct Unsaid<E>(E);
impl<E> Unsaid<E> {
    pub(crate) fn into_inner(self) -> E {
        self.0
    }
}
impl<E: fmt::Display> fmt::Display for Unsaid<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl<E: std::error::Error> std::error::Error for Unsaid<E> {}
impl<E: de::Error> Unsaid<E> {
    fn clean(text: String) -> Self {
        Self(E::custom(Clean(text)))
    }
    fn wrong(what: &str, sent: Unexpected<'_>, expected: &dyn de::Expected) -> Self {
        let sent = match sent {
            Unexpected::Bool(_) => "boolean",
            Unexpected::Unsigned(_) | Unexpected::Signed(_) => "integer",
            Unexpected::Float(_) => "floating point",
            Unexpected::Char(_) | Unexpected::Str(_) => "string",
            Unexpected::Unit => "null",
            Unexpected::Seq => "sequence",
            Unexpected::Map => "map",
            _ => "value",
        };
        Self::clean(format!("invalid {what}: {sent}, expected {expected}"))
    }
}
impl<E: de::Error> de::Error for Unsaid<E> {
    /// The text is of a type's own making and may quote the value, unless it comes from here,
    /// out of a quiet type within another. If the names of types were ever not reliable, less
    /// would be said and not more.
    fn custom<T: fmt::Display>(text: T) -> Self {
        let clean = type_name::<T>() == type_name::<Clean>();
        Self::clean(if clean {
            text.to_string()
        } else {
            "invalid value".to_owned()
        })
    }
    fn invalid_type(sent: Unexpected<'_>, expected: &dyn de::Expected) -> Self {
        Self::wrong("type", sent, expected)
    }
    fn invalid_value(sent: Unexpected<'_>, expected: &dyn de::Expected) -> Self {
        Self::wrong("value", sent, expected)
    }
    fn unknown_variant(_: &str, expected: Names) -> Self {
        Self::clean(format!(
            "unknown variant, expected one of `{}`",
            expected.join("`, `")
        ))
    }
    /// A name that is none of the type may be the secret.
    fn unknown_field(_: &str, expected: Names) -> Self {
        Self::clean(unknown_field(expected))
    }
    // These name fields of the type, and quote no value.
    fn invalid_length(length: usize, expected: &dyn de::Expected) -> Self {
        Self(E::invalid_length(length, expected))
    }
    fn missing_field(name: &'static str) -> Self {
        Self(E::missing_field(name))
    }
    fn duplicate_field(name: &'static str) -> Self {
        Self(E::duplicate_field(name))
    }
}

/// As `serde` says it, without the name that was sent.
fn unknown_field(expected: Names) -> String {
    let names = expected.join("`, `");
    match expected {
        [] => "unknown field, there are no fields".to_owned(),
        [name] => format!("unknown field, expected `{name}`"),
        [one, other] => format!("unknown field, expected `{one}` or `{other}`"),
        _ => format!("unknown field, expected one of `{names}`"),
    }
}

/// An error that says all but the name of an unknown field.
#[derive(Debug)]
pub(crate) struct Nameless<E>(E);
impl<E> Nameless<E> {
    pub(crate) fn into_inner(self) -> E {
        self.0
    }
}
impl<E: fmt::Display> fmt::Display for Nameless<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl<E: std::error::Error> std::error::Error for Nameless<E> {}
impl<E: de::Error> de::Error for Nameless<E> {
    fn custom<T: fmt::Display>(text: T) -> Self {
        Self(E::custom(text))
    }
    fn invalid_type(sent: Unexpected<'_>, expected: &dyn de::Expected) -> Self {
        Self(E::invalid_type(sent, expected))
    }
    fn invalid_value(sent: Unexpected<'_>, expected: &dyn de::Expected) -> Self {
        Self(E::invalid_value(sent, expected))
    }
    fn invalid_length(length: usize, expected: &dyn de::Expected) -> Self {
        Self(E::invalid_length(length, expected))
    }
    fn unknown_variant(word: &str, expected: Names) -> Self {
        Self(E::unknown_variant(word, expected))
    }
    fn unknown_field(_: &str, expected: Names) -> Self {
        Self(E::custom(Clean(unknown_field(expected))))
    }
    fn missing_field(name: &'static str) -> Self {
        Self(E::missing_field(name))
    }
    fn duplicate_field(name: &'static str) -> Self {
        Self(E::duplicate_field(name))
    }
}

#[derive(Clone, Copy)]
enum Rule {
    /// Open fields, and those that the type has, for their names.
    Fields { open: Names, all: Names },
    /// See [`struct@Outside`].
    Outside,
}
const CLOSED: Rule = Rule::Fields {
    open: &[],
    all: &[],
};

/// Reads, or visits, by the rule. It always asks the reader below for *whatever is there*: asked
/// for a string, `serde_json` would refuse a number itself, and quote it.
pub(crate) struct Quiet<T> {
    it: T,
    rule: Rule,
}

impl<T> Quiet<T> {
    pub(crate) const fn fields(it: T, open: Names) -> Self {
        let rule = Rule::Fields { open, all: &[] };
        Self { it, rule }
    }
}

/// For an enum with a tag. Only what stands in the place of the object is closed, and the name
/// of an unknown field: the fields of its variants are read as ever, and one with a secret has
/// a type of its own.
pub(crate) struct Outside<D>(pub(crate) D);
impl<'de, D: Deserializer<'de>> Deserializer<'de> for Outside<D> {
    type Error = Nameless<D::Error>;
    fn deserialize_any<V: Visitor<'de>>(self, it: V) -> Result<V::Value, Self::Error> {
        let rule = Rule::Outside;
        let read = self.0.deserialize_any(Quiet { it, rule });
        read.map_err(Nameless)
    }
    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        option unit unit_struct newtype_struct seq tuple tuple_struct map struct enum
        identifier ignored_any
    }
}

impl<'de, D: Deserializer<'de>> Deserializer<'de> for Quiet<D> {
    type Error = Unsaid<D::Error>;

    fn deserialize_any<V: Visitor<'de>>(self, it: V) -> Result<V::Value, Self::Error> {
        let rule = self.rule;
        self.it.deserialize_any(Quiet { it, rule }).map_err(Unsaid)
    }
    fn deserialize_struct<V: Visitor<'de>>(
        mut self,
        _: &'static str,
        fields: Names,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        if let Rule::Fields { all, .. } = &mut self.rule {
            *all = fields;
        }
        self.deserialize_any(visitor)
    }
    fn deserialize_option<V: Visitor<'de>>(self, it: V) -> Result<V::Value, Self::Error> {
        let rule = self.rule;
        let visitor = Quiet { it, rule };
        self.it.deserialize_option(visitor).map_err(Unsaid)
    }
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_newtype_struct(self)
    }
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: Names,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        self.deserialize_any(Word(visitor))
    }
    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        unit unit_struct seq tuple tuple_struct map identifier ignored_any
    }
}

/// A closed enum is a word; one with data is refused like any other wrong type.
struct Word<V>(V);
impl<'de, V: Visitor<'de>> Visitor<'de> for Word<V> {
    type Value = V::Value;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.expecting(f)
    }
    fn visit_str<E: de::Error>(self, word: &str) -> Result<V::Value, E> {
        let word: StrDeserializer<'_, E> = word.into_deserializer();
        self.0.visit_enum(word)
    }
}

macro_rules! visit {
    ($($visit:ident: $type:ty,)+) => {$(
        fn $visit<E: de::Error>(self, value: $type) -> Result<V::Value, E> {
            self.it.$visit::<Unsaid<E>>(value).map_err(Unsaid::into_inner)
        }
    )+};
}
impl<'de, V: Visitor<'de>> Visitor<'de> for Quiet<V> {
    type Value = V::Value;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.it.expecting(f)
    }
    visit! {
        visit_bool: bool,
        visit_i64: i64,
        visit_i128: i128,
        visit_u64: u64,
        visit_u128: u128,
        visit_f64: f64,
        visit_str: &str,
        visit_borrowed_str: &'de str,
        visit_string: String,
        visit_bytes: &[u8],
        visit_borrowed_bytes: &'de [u8],
        visit_byte_buf: Vec<u8>,
    }
    fn visit_none<E: de::Error>(self) -> Result<V::Value, E> {
        let read = self.it.visit_none::<Unsaid<E>>();
        read.map_err(Unsaid::into_inner)
    }
    fn visit_unit<E: de::Error>(self) -> Result<V::Value, E> {
        let read = self.it.visit_unit::<Unsaid<E>>();
        read.map_err(Unsaid::into_inner)
    }
    fn visit_some<D: Deserializer<'de>>(self, it: D) -> Result<V::Value, D::Error> {
        let rule = self.rule;
        let read = self.it.visit_some(Quiet { it, rule });
        read.map_err(Unsaid::into_inner)
    }
    fn visit_newtype_struct<D: Deserializer<'de>>(self, it: D) -> Result<V::Value, D::Error> {
        let rule = self.rule;
        let read = self.it.visit_newtype_struct(Quiet { it, rule });
        read.map_err(Unsaid::into_inner)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, it: A) -> Result<V::Value, A::Error> {
        match self.rule {
            Rule::Outside => self.it.visit_seq(it),
            Rule::Fields { all, .. } => {
                let read = self.it.visit_seq(Items::new(it, &[], all));
                read.map_err(Unsaid::into_inner)
            }
        }
    }
    fn visit_map<A: MapAccess<'de>>(self, it: A) -> Result<V::Value, A::Error> {
        match self.rule {
            Rule::Outside => self.it.visit_map(it),
            Rule::Fields { open, all } => {
                let read = self.it.visit_map(Items::new(it, open, all));
                read.map_err(Unsaid::into_inner)
            }
        }
    }
}

/// The fields of an object, or the items of a list.
struct Items<A> {
    it: A,
    open: Names,
    all: Names,
    /// How many of a list were read.
    read: usize,
    /// The field whose value comes next.
    field: Option<&'static str>,
}

impl<A> Items<A> {
    const fn new(it: A, open: Names, all: Names) -> Self {
        let (read, field) = (0, None);
        Self {
            it,
            open,
            all,
            read,
            field,
        }
    }
    /// The keys of a map are the caller's own words, so only a field of the type is named.
    /// Broken JSON, and an error that names a field already, stay as they are.
    fn in_field<E: de::Error>(&self, error: E) -> Unsaid<E> {
        const CLEAN: [&str; 5] = [
            "invalid type: ",
            "invalid value",
            "unknown variant, ",
            "unknown field, ",
            "`",
        ];
        let text = error.to_string();
        match self.field {
            Some(field) if CLEAN.iter().any(|start| text.starts_with(start)) => {
                Unsaid::clean(format!("`{field}`: {text}"))
            }
            _ => Unsaid(error),
        }
    }
}

impl<'de, A: MapAccess<'de>> MapAccess<'de> for Items<A> {
    type Error = Unsaid<A::Error>;
    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        let Some(key) = self.it.next_key::<String>().map_err(Unsaid)? else {
            return Ok(None);
        };
        self.field = self.all.iter().copied().find(|field| *field == key);
        seed.deserialize(key.into_deserializer()).map(Some)
    }
    fn next_value_seed<S: DeserializeSeed<'de>>(
        &mut self,
        seed: S,
    ) -> Result<S::Value, Self::Error> {
        if self.field.is_some_and(|field| self.open.contains(&field)) {
            return self.it.next_value_seed(seed).map_err(Unsaid);
        }
        let read = self.it.next_value_seed(Closed(seed));
        read.map_err(|error| self.in_field(error))
    }
    fn size_hint(&self) -> Option<usize> {
        self.it.size_hint()
    }
}

impl<'de, A: SeqAccess<'de>> SeqAccess<'de> for Items<A> {
    type Error = Unsaid<A::Error>;
    fn next_element_seed<S: DeserializeSeed<'de>>(
        &mut self,
        seed: S,
    ) -> Result<Option<S::Value>, Self::Error> {
        self.field = self.all.get(self.read).copied();
        self.read += 1;
        let read = self.it.next_element_seed(Closed(seed));
        read.map_err(|error| self.in_field(error))
    }
    fn size_hint(&self) -> Option<usize> {
        self.it.size_hint()
    }
}

struct Closed<S>(S);
impl<'de, S: DeserializeSeed<'de>> DeserializeSeed<'de> for Closed<S> {
    type Value = S::Value;
    fn deserialize<D: Deserializer<'de>>(self, it: D) -> Result<S::Value, D::Error> {
        let read = self.0.deserialize(Quiet { it, rule: CLOSED });
        read.map_err(Unsaid::into_inner)
    }
}
