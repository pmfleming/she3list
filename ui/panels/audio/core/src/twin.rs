//! Things of one name. A headset and its microphone are often called the same, a program can
//! play twice, and two devices can be of one make. Who reads the list, or hears it read,
//! has to know which is which. A thing can also be called as something of the panel is.

use crate::model::{Model, Thing};
use crate::seam::{Kind, Link, Told};
use crate::text::{Text, same, short_copy};

/// What tells a thing from the others of its name.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Twin {
    /// It has its name for itself.
    Alone,
    /// What it is: [`Told::kind`].
    Kind,
    /// How it is connected: [`Told::link`].
    Link,
    /// What it plays, or its whole name: [`Told::full`].
    Full,
    /// Nothing that was told. It is the first, the second and so on that came.
    Number(u32),
}

/// A name that the panel has given to something of its own.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Taken {
    /// The name.
    pub name: Text,
    /// It stands over things of this kind, as the heading of a list does.
    pub over: Option<Kind>,
}

/// What a thing is called. If no name was told, it is the whole name, and at last the
/// daemon's name for it, which no other thing of its kind has.
pub fn called(told: &Told) -> Text {
    if !told.name.is_empty() {
        short_copy(&told.name)
    } else if !told.full.is_empty() {
        short_copy(&told.full)
    } else {
        short_copy(&told.key)
    }
}

/// The same of an output that may not be here.
pub fn called_goal(key: &Text, name: &Text) -> Text {
    if name.is_empty() {
        short_copy(key)
    } else {
        short_copy(name)
    }
}

/// Can these two be told apart in this way?
fn differ(by: Twin, a: &Told, b: &Told) -> bool {
    match by {
        Twin::Alone => false,
        Twin::Kind => a.kind != b.kind,
        Twin::Link => a.link != b.link,
        Twin::Full => !same(&a.full, &b.full),
        Twin::Number(_) => true,
    }
}

/// Does this say anything of it at all?
fn is_told(by: Twin, told: &Told) -> bool {
    match by {
        Twin::Link => told.link != Link::Unknown,
        Twin::Full => !told.full.is_empty() && !same(&told.full, &told.name),
        _ => true,
    }
}

/// The places of those that have the name of the one at `first`, itself included.
fn namesakes(things: &[Thing], first: &Thing) -> Vec<usize> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < things.len() {
        if let Some(one) = things.get(i) {
            if same(&one.told.name, &first.told.name) {
                out.push(i);
            }
        }
        i = i.saturating_add(1);
    }
    out
}

/// Has the panel something of this name?
fn is_taken(taken: &[Taken], name: &Text) -> bool {
    let mut i = 0;
    while i < taken.len() {
        if let Some(one) = taken.get(i) {
            if same(&one.name, name) {
                return true;
            }
        }
        i = i.saturating_add(1);
    }
    false
}

/// Does this tell a thing from what the panel has of that name? That it is a microphone does
/// not tell it from the heading of the microphones.
fn tells_from(by: Twin, told: &Told, taken: &[Taken]) -> bool {
    if by != Twin::Kind {
        return true;
    }
    let mut i = 0;
    while i < taken.len() {
        if let Some(one) = taken.get(i) {
            if one.over == Some(told.kind) && same(&one.name, &told.name) {
                return false;
            }
        }
        i = i.saturating_add(1);
    }
    true
}

/// Does this tell every one of these from every other, and from what the panel has?
fn tells_all(by: Twin, things: &[Thing], all: &[usize], taken: &[Taken]) -> bool {
    let mut i = 0;
    while i < all.len() {
        let one = match all.get(i) {
            Some(at) => things.get(*at),
            None => None,
        };
        let Some(one) = one else {
            return false;
        };
        if !is_told(by, &one.told) || !tells_from(by, &one.told, taken) {
            return false;
        }
        let mut k = 0;
        while k < i {
            if let Some(at) = all.get(k) {
                if let Some(other) = things.get(*at) {
                    if !differ(by, &one.told, &other.told) {
                        return false;
                    }
                }
            }
            k = k.saturating_add(1);
        }
        i = i.saturating_add(1);
    }
    true
}

/// How many of these came before this one, and itself.
fn number(things: &[Thing], all: &[usize], one: &Thing) -> u32 {
    let mut count = 0u32;
    let mut i = 0;
    while i < all.len() {
        if let Some(at) = all.get(i) {
            if let Some(other) = things.get(*at) {
                if other.id.0 <= one.id.0 {
                    count = count.saturating_add(1);
                }
            }
        }
        i = i.saturating_add(1);
    }
    count
}

/// What tells all of these apart. `alone`: nothing else has their name.
fn way(things: &[Thing], all: &[usize], taken: &[Taken], alone: bool) -> Twin {
    if alone {
        Twin::Alone
    } else if tells_all(Twin::Kind, things, all, taken) {
        Twin::Kind
    } else if tells_all(Twin::Link, things, all, taken) {
        Twin::Link
    } else if tells_all(Twin::Full, things, all, taken) {
        Twin::Full
    } else {
        Twin::Number(0)
    }
}

impl Model {
    /// The panel has these names for what it shows itself. Said once, before anything is told.
    pub fn take_names(&mut self, taken: Vec<Taken>) {
        self.taken = taken;
    }

    /// Looks who has the name of another one.
    pub(crate) fn find_twins(&mut self) {
        let mut i = 0;
        while i < self.things.len() {
            let all = match self.things.get(i) {
                Some(thing) => namesakes(&self.things, thing),
                None => Vec::new(),
            };
            // The first of them speaks for all.
            if all.first() == Some(&i) {
                let taken = match self.things.get(i) {
                    Some(thing) => is_taken(&self.taken, &thing.told.name),
                    None => false,
                };
                let alone = all.len() < 2 && !taken;
                let way = way(&self.things, &all, &self.taken, alone);
                self.tell_apart(&all, way);
            }
            i = i.saturating_add(1);
        }
    }

    fn tell_apart(&mut self, all: &[usize], way: Twin) {
        let mut i = 0;
        while i < all.len() {
            if let Some(at) = all.get(i) {
                let twin = match (way, self.things.get(*at)) {
                    (Twin::Number(_), Some(one)) => Twin::Number(number(&self.things, all, one)),
                    _ => way,
                };
                if let Some(one) = self.things.get_mut(*at) {
                    one.twin = twin;
                }
            }
            i = i.saturating_add(1);
        }
    }
}
