//! Things of one name. A headset and its microphone are often called the same, a program can
//! play twice, and two devices can be of one make. Who reads the list, or hears it read,
//! has to know which is which.

use crate::model::{Model, Thing};
use crate::seam::{Link, Told};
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

/// Does this tell every one of these from every other?
fn tells_all(by: Twin, things: &[Thing], all: &[usize]) -> bool {
    let mut i = 0;
    while i < all.len() {
        let one = match all.get(i) {
            Some(at) => things.get(*at),
            None => None,
        };
        let Some(one) = one else {
            return false;
        };
        if !is_told(by, &one.told) {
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

/// What tells all of these apart.
fn way(things: &[Thing], all: &[usize]) -> Twin {
    if all.len() < 2 {
        Twin::Alone
    } else if tells_all(Twin::Kind, things, all) {
        Twin::Kind
    } else if tells_all(Twin::Link, things, all) {
        Twin::Link
    } else if tells_all(Twin::Full, things, all) {
        Twin::Full
    } else {
        Twin::Number(0)
    }
}

impl Model {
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
                let way = way(&self.things, &all);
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
