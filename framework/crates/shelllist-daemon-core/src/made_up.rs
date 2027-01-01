//! Values of a type that nobody wrote down, to see that the type crosses the socket.
//!
//! An example has one value for each field. The mistakes sit in the others: in the
//! `Option` that is empty, in the variant that no example has. Here `serde` itself asks for
//! every part of a type, as it does when it reads a body, and gets the smallest thing that
//! will do: an empty text, a zero, nothing. Wherever there is a choice, each of the others
//! is made once too. The bytes that a caller would have sent for the value are noted, and
//! the value has to be written as exactly these.
use std::{
    any::type_name,
    collections::{BTreeSet, HashMap, HashSet},
    fmt,
};

use serde::{
    Serialize,
    de::{self, DeserializeOwned, DeserializeSeed, IntoDeserializer, Visitor},
};

use crate::socket::{Body, as_codec};

/// What is tried where a type asks for a number, until it takes one.
const NUMBERS: [u8; 6] = [0, 1, 2, 10, 50, 100];
/// What is tried where a type asks for a text. What a type says it expects, and the texts
/// of the examples, come after these.
const TEXTS: [&str; 3] = ["", "a", "0"];
/// No message needs nearly as many values.
const MOST_VALUES: usize = 200_000;

/// What is wrong with a type, as one sentence for each fault. None: it crosses the socket.
///
/// `texts` are tried for a type that does not take every text.
pub(crate) fn faults<T: Serialize + DeserializeOwned>(texts: &[String]) -> BTreeSet<String> {
    let mut faults = BTreeSet::new();
    let mut known = Known::new(texts);
    let mut values = 0;
    while let Some(plan) = known.waiting.pop() {
        values += 1;
        if values > MOST_VALUES {
            faults.insert(format!("`{}` has too many forms to try", type_name::<T>()));
            break;
        }
        let mut maker = Maker {
            known: &mut known,
            plan: plan.clone(),
            choices: Vec::new(),
            inside: Vec::new(),
            bytes: Vec::new(),
        };
        let made = as_codec(|| T::deserialize(&mut maker));
        let Maker { choices, bytes, .. } = maker;
        match made {
            Ok(value) => {
                known.worked(&choices);
                faults.extend(written_as(&value, &bytes, &choices, plan.len()).err());
            }
            Err(Wrong::Fault(fault)) => {
                faults.insert(fault);
            }
            Err(refusal) => faults.extend(known.another(choices, &refusal)),
        }
    }
    faults
}

/// Whether a value is written as the bytes it was made from, and can be read again.
fn written_as<T: Serialize + DeserializeOwned>(
    value: &T,
    bytes: &[u8],
    choices: &[Choice],
    planned: usize,
) -> Result<(), String> {
    let name = type_name::<T>();
    let written =
        Body::write(value, u32::MAX).map_err(|_| format!("`{name}` cannot be written"))?;
    if written.bytes() != bytes {
        let pairs = written.bytes().iter().zip(bytes);
        let equal = pairs.take_while(|(written, read)| written == read).count();
        let near = choices.iter().rfind(|choice| choice.byte <= equal);
        let near = near.map_or_else(|| format!("`{name}`"), |it| it.place.to_string());
        // The choice that this value was made for.
        let new = choices[..planned].last();
        let new = new.map(|it| format!(" (seen with another choice for {})", it.place));
        let new = new.unwrap_or_default();
        return Err(format!(
            "{near}: here, or a little before, it is written otherwise than it is read{new}"
        ));
    }
    let again = written.read::<T>().ok();
    let again = again.and_then(|value| Body::write(&value, u32::MAX).ok());
    if again.is_none_or(|again| again.bytes() != bytes) {
        return Err(format!("`{name}` is not read as it was written"));
    }
    Ok(())
}

/// A place in a type where there is a choice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Place {
    inside: Frame,
    /// The type of what stands there.
    what: &'static str,
}

impl fmt::Display for Place {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { inside, what } = self;
        if inside.name.is_empty() {
            return write!(formatter, "`{what}`");
        }
        write!(formatter, "`{}`", inside.name)?;
        if let Some(variant) = inside.variant {
            write!(formatter, ", variant `{variant}`")?;
        }
        write!(formatter, ", part {}, a `{what}`", inside.part + 1)
    }
}

/// A type with parts, and which part is being made.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
struct Frame {
    name: &'static str,
    variant: Option<&'static str>,
    part: usize,
}

struct Choice {
    place: Place,
    chosen: usize,
    of: usize,
    /// How many bytes there were before it.
    byte: usize,
}

/// What was learned from the values so far.
struct Known {
    texts: Vec<String>,
    seen: HashSet<Place>,
    /// What was taken at a place, the first time that a whole value came of it.
    works: HashMap<Place, usize>,
    /// The values that are still to be made, each by its first choices.
    waiting: Vec<Vec<usize>>,
}

impl Known {
    fn new(texts: &[String]) -> Self {
        let mut known = Self {
            texts: TEXTS.map(str::to_owned).into(),
            seen: HashSet::new(),
            works: HashMap::new(),
            waiting: vec![Vec::new()],
        };
        for text in texts {
            known.text(text);
        }
        known
    }

    /// Where this text is among those to try.
    fn text(&mut self, text: &str) -> usize {
        let at = self.texts.iter().position(|known| known == text);
        at.unwrap_or_else(|| {
            self.texts.push(text.to_owned());
            self.texts.len() - 1
        })
    }

    fn worked(&mut self, choices: &[Choice]) {
        for choice in choices {
            self.works
                .entry(choice.place.clone())
                .or_insert(choice.chosen);
        }
    }

    /// A type did not take the value that was made last. So the next is tried there.
    /// Gives the fault when there is no next, and never was one that the type took.
    fn another(&mut self, mut choices: Vec<Choice>, refusal: &Wrong) -> Option<String> {
        let Some(last) = choices.pop() else {
            // There was nothing to choose: a type without a value, such as `Never`.
            let fault = || "a type refuses the only value it can have".to_owned();
            return matches!(refusal, Wrong::Refused).then(fault);
        };
        let next = match refusal {
            Wrong::Expected(words) if !words.is_empty() => {
                let first = self.text(words[0]);
                for word in &words[1..] {
                    self.text(word);
                }
                first
            }
            _ => last.chosen + 1,
        };
        let of = if last.of == TEXT {
            self.texts.len()
        } else {
            last.of
        };
        if next > last.chosen && next < of {
            let mut next_plan: Vec<usize> = choices.iter().map(|it| it.chosen).collect();
            next_plan.push(next);
            self.waiting.push(next_plan);
            return None;
        }
        let taken = self.works.contains_key(&last.place) || matches!(refusal, Wrong::Nothing);
        (!taken).then(|| {
            format!(
                "{}: it takes nothing that was made up. Put a value that it takes into an example",
                last.place
            )
        })
    }
}

/// For a choice among the texts, whose number grows.
const TEXT: usize = usize::MAX;

struct Maker<'a> {
    known: &'a mut Known,
    /// The first choices of this value. After them everything is as small as it can be.
    plan: Vec<usize>,
    choices: Vec<Choice>,
    inside: Vec<Frame>,
    bytes: Vec<u8>,
}

/// Why there is no value.
#[derive(Debug)]
enum Wrong {
    /// The type does not take what it was given.
    Refused,
    /// It takes only these texts.
    Expected(&'static [&'static str]),
    /// It is a type that has no value.
    Nothing,
    Fault(String),
}

impl fmt::Display for Wrong {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fault(fault) => formatter.write_str(fault),
            _ => formatter.write_str("not taken"),
        }
    }
}

impl std::error::Error for Wrong {}

impl de::Error for Wrong {
    fn custom<T: fmt::Display>(_: T) -> Self {
        Self::Refused
    }

    fn unknown_variant(_: &str, expected: &'static [&'static str]) -> Self {
        Self::Expected(expected)
    }
}

impl Maker<'_> {
    /// Chooses one of several things for a `V`. `explore` says that each of them matters,
    /// and not only one that the type takes.
    fn choose<V>(&mut self, of: usize, explore: bool) -> usize {
        let place = Place {
            inside: self.inside.last().cloned().unwrap_or_default(),
            what: type_name::<V>(),
        };
        let at = self.choices.len();
        let chosen = self.plan.get(at).or_else(|| self.known.works.get(&place));
        let chosen = chosen.copied().unwrap_or_default();
        if explore && at >= self.plan.len() && self.known.seen.insert(place.clone()) {
            for other in (0..of).filter(|other| *other != chosen) {
                let mut plan: Vec<usize> = self.choices.iter().map(|it| it.chosen).collect();
                plan.push(other);
                self.known.waiting.push(plan);
            }
        }
        self.choices.push(Choice {
            place,
            chosen,
            of,
            byte: self.bytes.len(),
        });
        chosen
    }

    fn note<T: Serialize + ?Sized>(&mut self, sent: &T) -> Result<(), Wrong> {
        let sent = Body::write(sent, u32::MAX).map_err(|_| Wrong::Refused)?;
        self.bytes.extend(sent.bytes());
        Ok(())
    }

    fn text<V>(&mut self) -> Result<String, Wrong> {
        let chosen = self.choose::<V>(TEXT, false);
        let text = self.known.texts[chosen].clone();
        self.note(&text)?;
        Ok(text)
    }

    /// This type, or what stands here, does not go through the socket.
    fn cannot<V>(&self, why: &str) -> Wrong {
        let place = Place {
            inside: self.inside.last().cloned().unwrap_or_default(),
            what: type_name::<V>(),
        };
        Wrong::Fault(format!("{place}: it {why}"))
    }

    /// Goes into a type with parts.
    fn enter<V>(&mut self, variant: Option<&'static str>) -> Result<(), Wrong> {
        let name = type_name::<V>();
        if self.inside.iter().any(|frame| frame.name == name) {
            return Err(Wrong::Fault(format!(
                "`{name}` contains itself: nothing limits how deep it goes, and a deep one \
                 ends the program that reads it"
            )));
        }
        self.inside.push(Frame {
            name,
            variant,
            part: 0,
        });
        Ok(())
    }

    /// What `work` makes is the value of a type with parts.
    fn within<'de, V: Visitor<'de>>(
        &mut self,
        work: impl FnOnce(&mut Self) -> Result<V::Value, Wrong>,
    ) -> Result<V::Value, Wrong> {
        self.enter::<V::Value>(None)?;
        let value = work(self)?;
        self.inside.pop();
        Ok(value)
    }
}

macro_rules! numbers {
    ($($read:ident $visit:ident $number:ty,)+) => {$(
        fn $read<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
            let chosen = self.choose::<V::Value>(NUMBERS.len(), false);
            let number = NUMBERS[chosen] as $number;
            self.note(&number)?;
            visitor.$visit(number)
        }
    )+};
}

impl<'de> de::Deserializer<'de> for &mut Maker<'_> {
    type Error = Wrong;

    fn is_human_readable(&self) -> bool {
        false
    }

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Wrong> {
        Err(self.cannot::<V::Value>(
            "asks what comes next, and nothing in a body says it: `untagged`, `tag` and \
             untyped values do that",
        ))
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Wrong> {
        Err(self.cannot::<V::Value>(
            "passes over what it does not know, and nothing says how long that is",
        ))
    }

    fn deserialize_identifier<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Wrong> {
        Err(self.cannot::<V::Value>(
            "asks for the name of a field, and a body has no names: `flatten` does that",
        ))
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
        let value = self.choose::<V::Value>(2, true) == 1;
        self.note(&value)?;
        visitor.visit_bool(value)
    }

    numbers! {
        deserialize_i8 visit_i8 i8,
        deserialize_i16 visit_i16 i16,
        deserialize_i32 visit_i32 i32,
        deserialize_i64 visit_i64 i64,
        deserialize_i128 visit_i128 i128,
        deserialize_u8 visit_u8 u8,
        deserialize_u16 visit_u16 u16,
        deserialize_u32 visit_u32 u32,
        deserialize_u64 visit_u64 u64,
        deserialize_u128 visit_u128 u128,
        deserialize_f32 visit_f32 f32,
        deserialize_f64 visit_f64 f64,
    }

    fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
        self.note(&'a')?;
        visitor.visit_char('a')
    }

    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
        let text = self.text::<V::Value>()?;
        visitor.visit_str(&text)
    }

    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
        self.deserialize_str(visitor)
    }

    fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
        let text = self.text::<V::Value>()?;
        visitor.visit_bytes(text.as_bytes())
    }

    fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
        self.deserialize_bytes(visitor)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
        let there = self.choose::<V::Value>(2, true) == 1;
        self.note(&there)?;
        if !there {
            return visitor.visit_none();
        }
        self.within::<V>(|maker| visitor.visit_some(maker))
    }

    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
        visitor.visit_unit()
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, Wrong> {
        visitor.visit_unit()
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, Wrong> {
        self.within::<V>(|maker| visitor.visit_newtype_struct(maker))
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
        let left = self.choose::<V::Value>(2, true);
        self.note(&left)?;
        self.within::<V>(|maker| visitor.visit_seq(List { maker, left }))
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Wrong> {
        let left = self.choose::<V::Value>(2, true);
        self.note(&left)?;
        self.within::<V>(|maker| visitor.visit_map(List { maker, left }))
    }

    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        length: usize,
        visitor: V,
    ) -> Result<V::Value, Wrong> {
        self.within::<V>(|maker| {
            let left = length;
            visitor.visit_seq(Parts { maker, left })
        })
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        length: usize,
        visitor: V,
    ) -> Result<V::Value, Wrong> {
        self.deserialize_tuple(length, visitor)
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Wrong> {
        self.deserialize_tuple(fields.len(), visitor)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Wrong> {
        if variants.is_empty() {
            return Err(Wrong::Nothing);
        }
        let chosen = self.choose::<V::Value>(variants.len(), true);
        let number = u32::try_from(chosen).map_err(|_| Wrong::Refused)?;
        self.note(&number)?;
        self.enter::<V::Value>(Some(variants[chosen]))?;
        let value = visitor.visit_enum(Variant {
            maker: &mut *self,
            number,
        })?;
        self.inside.pop();
        Ok(value)
    }
}

/// The parts of a struct or a tuple. Their number is known, so no byte says it.
struct Parts<'a, 'b> {
    maker: &'a mut Maker<'b>,
    left: usize,
}

impl<'de> de::SeqAccess<'de> for Parts<'_, '_> {
    type Error = Wrong;

    fn next_element_seed<S: DeserializeSeed<'de>>(
        &mut self,
        seed: S,
    ) -> Result<Option<S::Value>, Wrong> {
        if self.left == 0 {
            return Ok(None);
        }
        self.left -= 1;
        let value = seed.deserialize(&mut *self.maker)?;
        if let Some(frame) = self.maker.inside.last_mut() {
            frame.part += 1;
        }
        Ok(Some(value))
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.left)
    }
}

/// The entries of a list or a map: none or one.
struct List<'a, 'b> {
    maker: &'a mut Maker<'b>,
    left: usize,
}

impl List<'_, '_> {
    /// Nothing in the body stands for an entry without bytes, so any number can be claimed.
    fn has_bytes<T>(&self, before: usize) -> Result<(), Wrong> {
        if self.maker.bytes.len() > before {
            return Ok(());
        }
        Err(self.maker.cannot::<T>(
            "takes no bytes and is in a list: a few bytes can claim any number of them",
        ))
    }
}

impl<'de> de::SeqAccess<'de> for List<'_, '_> {
    type Error = Wrong;

    fn next_element_seed<S: DeserializeSeed<'de>>(
        &mut self,
        seed: S,
    ) -> Result<Option<S::Value>, Wrong> {
        if self.left == 0 {
            return Ok(None);
        }
        self.left -= 1;
        let before = self.maker.bytes.len();
        let value = seed.deserialize(&mut *self.maker)?;
        self.has_bytes::<S::Value>(before)?;
        Ok(Some(value))
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.left)
    }
}

impl<'de> de::MapAccess<'de> for List<'_, '_> {
    type Error = Wrong;

    fn next_key_seed<S: DeserializeSeed<'de>>(
        &mut self,
        seed: S,
    ) -> Result<Option<S::Value>, Wrong> {
        // A key without bytes is the only one of its kind, so it is as bad as an entry.
        de::SeqAccess::next_element_seed(self, seed)
    }

    fn next_value_seed<S: DeserializeSeed<'de>>(&mut self, seed: S) -> Result<S::Value, Wrong> {
        if let Some(frame) = self.maker.inside.last_mut() {
            frame.part = 1;
        }
        seed.deserialize(&mut *self.maker)
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.left)
    }
}

struct Variant<'a, 'b> {
    maker: &'a mut Maker<'b>,
    number: u32,
}

impl<'de> de::EnumAccess<'de> for Variant<'_, '_> {
    type Error = Wrong;
    type Variant = Self;

    fn variant_seed<S: DeserializeSeed<'de>>(self, seed: S) -> Result<(S::Value, Self), Wrong> {
        let number: de::value::U32Deserializer<Wrong> = self.number.into_deserializer();
        Ok((seed.deserialize(number)?, self))
    }
}

impl<'de> de::VariantAccess<'de> for Variant<'_, '_> {
    type Error = Wrong;

    fn unit_variant(self) -> Result<(), Wrong> {
        Ok(())
    }

    fn newtype_variant_seed<S: DeserializeSeed<'de>>(self, seed: S) -> Result<S::Value, Wrong> {
        seed.deserialize(self.maker)
    }

    fn tuple_variant<V: Visitor<'de>>(self, length: usize, visitor: V) -> Result<V::Value, Wrong> {
        visitor.visit_seq(Parts {
            maker: self.maker,
            left: length,
        })
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Wrong> {
        self.tuple_variant(fields.len(), visitor)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::Cell, collections::BTreeMap, net::IpAddr, num::NonZeroU32, path::PathBuf,
        time::Duration,
    };

    use serde::Deserialize;

    use super::*;
    use crate::{
        field_name,
        socket::{Answer, Ended, Event, FieldName, Never, Secret, texts},
    };

    fn fault<T: Serialize + DeserializeOwned>(has: &str) {
        let faults = faults::<T>(&[]);
        let found = faults.iter().any(|fault| fault.contains(has));
        assert!(found, "{has:?} in {faults:#?}");
    }

    fn crosses<T: Serialize + DeserializeOwned>() {
        assert_eq!(faults::<T>(&[]), BTreeSet::new(), "{}", type_name::<T>());
    }

    #[derive(Serialize, Deserialize)]
    enum Shape {
        Nothing,
        Text(String),
        Pair(u8, Option<i128>),
        Named { secret: Secret<String>, part: f64 },
    }

    #[derive(Serialize, Deserialize)]
    struct Everything<T> {
        perhaps: Option<Option<T>>,
        many: Vec<Shape>,
        by_name: BTreeMap<String, Shape>,
        address: IpAddr,
        path: PathBuf,
        time: Duration,
        sign: char,
        three: [bool; 3],
        nothing: (),
        boxed: Box<(u64, Result<u8, String>)>,
        #[serde(default, rename = "other", alias = "skip_serializing_if")]
        named: u8,
        #[serde(skip)]
        #[expect(dead_code, reason = "nothing reads it")]
        never_sent: u8,
    }

    #[test]
    fn what_crosses_the_socket_has_no_fault() {
        crosses::<Everything<Shape>>();
        // What the framework itself puts around the types of an api.
        crosses::<Answer<Shape, Shape>>();
        crosses::<Answer<(), Never>>();
        crosses::<Event<Shape>>();
        crosses::<Ended<Never>>();
        crosses::<Ended<Shape>>();
        crosses::<crate::wire::Gap>();
        crosses::<crate::workspace_wire::Placement>();
    }

    /// Notes which of its variants were made.
    #[test]
    fn every_variant_is_made_however_deep_it_is() {
        thread_local!(static MADE: Cell<u8> = const { Cell::new(0) });
        struct Noted(Inner);
        #[derive(Clone, Copy, Serialize, Deserialize)]
        enum Inner {
            A,
            B { yes: bool },
            C(Option<bool>),
        }
        impl Serialize for Noted {
            fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
                self.0.serialize(to)
            }
        }
        impl<'de> Deserialize<'de> for Noted {
            fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                let inner = Inner::deserialize(from)?;
                let bit = match inner {
                    Inner::A => 0,
                    Inner::B { yes } => 1 + u8::from(yes),
                    Inner::C(None) => 3,
                    Inner::C(Some(yes)) => 4 + u8::from(yes),
                };
                MADE.set(MADE.get() | 1 << bit);
                Ok(Self(inner))
            }
        }
        crosses::<Vec<BTreeMap<u8, Result<u8, Option<Noted>>>>>();
        assert_eq!(MADE.get(), 0b11_1111);
    }

    #[derive(Serialize, Deserialize)]
    struct Skipping {
        #[serde(skip_serializing_if = "Option::is_none")]
        limit: Option<u8>,
        percent: u8,
    }

    /// Behind an `Option`, in the last variant, in a list: where no example has it empty.
    #[test]
    fn a_field_that_is_left_out_is_found_wherever_it_is() {
        #[derive(Serialize, Deserialize)]
        enum Kind {
            Plain,
            Deep { first: u8, inner: Option<Skipping> },
        }
        #[derive(Serialize, Deserialize)]
        struct Outer {
            kinds: Vec<Kind>,
            last: u8,
        }
        fault::<Outer>(
            "variant `Deep`, part 2, a `core::option::Option<shelllist_daemon_core::made_up",
        );
        fault::<Skipping>("otherwise than it is read");
    }

    #[test]
    fn a_field_that_only_one_side_has_is_found() {
        #[derive(Serialize, Deserialize)]
        struct NotWritten {
            #[serde(skip_serializing)]
            #[expect(dead_code, reason = "nothing reads it")]
            a: u8,
            b: u8,
        }
        #[derive(Serialize, Deserialize)]
        struct NotRead {
            #[serde(skip_deserializing)]
            a: u8,
            b: u8,
        }
        fault::<NotWritten>("otherwise than it is read");
        fault::<NotRead>("otherwise than it is read");
    }

    #[expect(clippy::disallowed_types, reason = "to see that it is found")]
    #[test]
    fn what_cannot_be_read_is_found() {
        #[derive(Serialize, Deserialize)]
        #[serde(untagged)]
        enum Untagged {
            One(u8),
        }
        #[derive(Serialize, Deserialize)]
        #[serde(tag = "kind")]
        enum Tagged {
            One { a: u8 },
        }
        #[derive(Serialize, Deserialize)]
        #[serde(tag = "kind", content = "data")]
        enum Beside {
            One { a: u8 },
        }
        #[derive(Serialize, Deserialize)]
        struct Flat {
            #[serde(flatten)]
            inner: BTreeMap<String, u8>,
        }
        #[derive(Serialize, Deserialize)]
        struct Holds<T> {
            first: u8,
            perhaps: Option<T>,
        }
        fault::<Holds<Untagged>>("asks what comes next");
        fault::<Holds<Tagged>>("asks what comes next");
        fault::<Holds<Beside>>("has no names");
        fault::<Holds<Flat>>("has no names");
        fault::<Holds<serde_json::Value>>("asks what comes next");
    }

    #[test]
    fn a_list_of_what_takes_no_bytes_is_found() {
        #[derive(Serialize, Deserialize)]
        struct Empty;
        #[derive(Serialize, Deserialize)]
        struct Around(Empty, ());
        #[derive(Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
        struct Key;
        fault::<Vec<()>>("takes no bytes");
        fault::<Option<Vec<Around>>>("takes no bytes");
        fault::<BTreeMap<Key, u8>>("takes no bytes");
        crosses::<Vec<(Empty, u8)>>();
        crosses::<[(); 3]>();
    }

    /// The message says what the rule is, and two forms of one type are not the same type.
    #[test]
    fn a_type_that_contains_itself_is_found() {
        #[derive(Serialize, Deserialize)]
        struct Tree {
            children: Vec<Self>,
        }
        #[derive(Serialize, Deserialize)]
        enum First {
            Again(Box<Self>),
            End,
        }
        #[derive(Serialize, Deserialize)]
        struct Here(Option<There>);
        #[derive(Serialize, Deserialize)]
        struct There {
            number: u8,
            back: Result<u8, Box<Here>>,
        }
        #[derive(Serialize, Deserialize)]
        struct Page<T>(Vec<T>);
        fault::<Tree>("Tree` contains itself");
        fault::<First>("First` contains itself");
        fault::<Here>("Here` contains itself");
        crosses::<Page<Page<u8>>>();
    }

    /// Takes only a few texts, and says which.
    struct Word(&'static str);
    const WORDS: &[&str] = &["on", "off"];
    impl Serialize for Word {
        fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
            to.serialize_str(self.0)
        }
    }
    impl<'de> Deserialize<'de> for Word {
        fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
            let text = String::deserialize(from)?;
            let word = WORDS.iter().find(|word| **word == text);
            word.map(|word| Self(word))
                .ok_or_else(|| de::Error::unknown_variant(&text, WORDS))
        }
    }

    /// A text with a form of its own.
    #[derive(Serialize)]
    struct Address(String);
    impl<'de> Deserialize<'de> for Address {
        fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
            let text = String::deserialize(from)?;
            if text.split(':').count() == 6 {
                return Ok(Self(text));
            }
            Err(de::Error::custom("no address"))
        }
    }

    #[derive(Serialize, Deserialize)]
    struct Device {
        name: FieldName,
        count: NonZeroU32,
        power: Word,
        address: Address,
        other: Option<Address>,
    }

    #[test]
    fn a_type_that_takes_few_values_gets_one_that_it_takes() {
        crosses::<(FieldName, NonZeroU32, Word, Option<Word>)>();
        fault::<Device>("part 4, a `alloc::string::String`: it takes nothing that was made up");
        let example = Device {
            name: field_name!("first"),
            count: NonZeroU32::MIN,
            power: Word("on"),
            address: Address("00:00:5E:00:53:01".into()),
            other: None,
        };
        let texts = texts(&example);
        assert!(texts.contains(&"00:00:5E:00:53:01".into()), "{texts:?}");
        assert_eq!(faults::<Device>(&texts), BTreeSet::new());
    }

    #[test]
    fn a_type_that_writes_something_else_is_found() {
        #[derive(Serialize)]
        struct Loud(String);
        impl<'de> Deserialize<'de> for Loud {
            fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                String::deserialize(from).map(|text| Self(text + "!"))
            }
        }
        fault::<Vec<Loud>>("otherwise than it is read");
    }
}
