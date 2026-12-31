//! How a sentence is made to fit into the status bar, which has one line.
//!
//! The engine cannot measure text. It gives a ladder of ways to write the
//! sentence, best first; whoever draws takes the first one that fits, or the
//! last one if none does.

use super::text::{
    ELLIPSIS, MIDDLE_DOT, SPACE, Text, copy, is_space, joined, part, same, stands_at,
};
use tv_contract::contract;

/// The size of the letters.
#[derive(Clone, Copy)]
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq))]
pub struct Size {
    /// Height, in tenths of a pixel.
    pub height: u32,
    /// Width, in percent.
    pub width: u32,
}

/// The sizes, in the order they are tried.
pub const SIZES: [Size; 6] = [
    Size {
        height: 130,
        width: 100,
    },
    Size {
        height: 130,
        width: 92,
    },
    Size {
        height: 130,
        width: 84,
    },
    Size {
        height: 125,
        width: 80,
    },
    Size {
        height: 120,
        width: 76,
    },
    Size {
        height: 115,
        width: 72,
    },
];

/// The first size a long name is shortened at.
const SMALL: usize = 3;
/// The last size.
const SMALLEST: usize = 5;

/// A part of the sentence. The parts stand with " · " between them.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
pub struct Part {
    /// Its words.
    pub text: Text,
    /// It may go before a name is shortened.
    pub least: bool,
}

/// One way to write the sentence.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
pub struct Way {
    /// The words.
    pub text: Text,
    /// The size of the letters.
    pub size: Size,
    /// The hint "Tab next" at the right end goes.
    pub tight: bool,
}

/// The first `count` parts, with " · " between them.
fn sentence(parts: &[Part], count: usize) -> Text {
    let mut out: Text = Vec::new();
    let mut i = 0;
    while i < count && i < parts.len() {
        if let Some(p) = parts.get(i) {
            if i > 0 {
                out.push(SPACE);
                out.push(MIDDLE_DOT);
                out.push(SPACE);
            }
            out = joined(out, &p.text);
        }
        i = i.saturating_add(1);
    }
    out
}

/// Adds a text in every size from `from` on.
fn in_sizes(out: &mut Vec<Way>, text: &Text, from: usize, tight: bool) {
    let mut i = from;
    while i < SIZES.len() {
        if let Some(size) = SIZES.get(i) {
            out.push(Way {
                text: copy(text),
                size: *size,
                tight,
            });
        }
        i = i.saturating_add(1);
    }
}

/// A text without the spaces at its end.
fn trimmed(text: Text) -> Text {
    let mut n = text.len();
    while n > 0 {
        match text.get(n.saturating_sub(1)) {
            Some(c) if is_space(*c) => n = n.saturating_sub(1),
            _ => return part(&text, 0, n),
        }
    }
    Vec::new()
}

/// A text without the spaces at its beginning.
fn begun(text: Text) -> Text {
    let mut n = 0;
    while n < text.len() {
        match text.get(n) {
            Some(c) if is_space(*c) => n = n.saturating_add(1),
            _ => return part(&text, n, text.len()),
        }
    }
    Vec::new()
}

/// Shortens the name at `at` in `text` at its end, letter by letter, in the
/// small sizes. An outcome is worth more than the end of a name: in the last
/// size only its first two letters must stay.
fn shorter_names(out: &mut Vec<Way>, text: &Text, name: &Text, at: usize) {
    let before = part(text, 0, at);
    let after = part(text, at.saturating_add(name.len()), text.len());
    let mut i = SMALL;
    while i < SIZES.len() {
        if let Some(size) = SIZES.get(i) {
            let least = if i == SMALLEST { 1 } else { 8 };
            let mut k = name.len().saturating_sub(1);
            while k > least {
                let mut short = joined(copy(&before), &trimmed(part(name, 0, k)));
                short.push(ELLIPSIS);
                out.push(Way {
                    text: joined(short, &after),
                    size: *size,
                    tight: true,
                });
                k = k.saturating_sub(1);
            }
        }
        i = i.saturating_add(1);
    }
}

/// `n` percent of `whole`, rounded up.
fn percent_up(whole: usize, n: usize) -> usize {
    let hundredfold = whole.checked_mul(n).unwrap_or(usize::MAX);
    hundredfold.saturating_add(99).checked_div(100).unwrap_or(0)
}

/// Cuts a text in its middle, letter by letter.
fn cut_in_the_middle(out: &mut Vec<Way>, text: &Text) {
    let Some(size) = SIZES.get(SMALLEST) else {
        return;
    };
    let mut k = text.len().saturating_sub(1);
    while k > 8 {
        let head = percent_up(k, 55);
        let tail = k.saturating_sub(head);
        let mut short = trimmed(part(text, 0, head));
        short.push(ELLIPSIS);
        let end = begun(part(text, text.len().saturating_sub(tail), text.len()));
        out.push(Way {
            text: joined(short, &end),
            size: *size,
            tight: true,
        });
        k = k.saturating_sub(1);
    }
}

/// Where a name stands in a text.
fn find(text: &Text, name: &Text) -> Option<usize> {
    if name.is_empty() {
        return None;
    }
    let mut at = 0;
    while at < text.len() {
        if stands_at(text, name, at) {
            return Some(at);
        }
        at = at.saturating_add(1);
    }
    None
}

/// How many parts must stay before the name itself is shortened. If a thing is
/// named, parts go only when its name is a part of its own, and one part
/// stays beside it.
fn least_parts(parts: &[Part], name: &Text, all: &Text) -> usize {
    if find(all, name).is_none() {
        return 1;
    }
    match parts.get(0) {
        Some(p) if same(&p.text, name) => 2,
        _ => parts.len(),
    }
}

/// May the last of the first `count` parts go early?
fn may_go(parts: &[Part], count: usize) -> bool {
    match parts.get(count.saturating_sub(1)) {
        Some(p) => p.least && count > 1,
        None => false,
    }
}

/// The text of the last way.
fn last_text(ways: &[Way]) -> Text {
    match ways.get(ways.len().saturating_sub(1)) {
        Some(w) => copy(&w.text),
        None => Vec::new(),
    }
}

/// All ways to write the sentence, best first. `name` is the longest name of
/// a thing that stands in it; empty for none. The list is never empty.
#[contract(
    id = "kit.fit.ways",
    promise = "There is always a way to write a sentence, and the first is the whole sentence in full size.",
    statement = r#"
        ∀ (parts : Slice core.fit.Part) (longest : alloc.vec.Vec Std.U32),
          core.fit.ways parts longest = fail maximumSizeExceeded ∨
          ∃ ways whole, core.fit.ways parts longest = ok ways ∧
            core.fit.sentence parts (Slice.len parts) = ok whole ∧
            ways.val[0]? = some (core.fit.Way.mk whole (core.fit.Size.mk 130#u32 100#u32) false)
    "#,
    tier = T4,
)]
pub fn ways(parts: &[Part], name: &Text) -> Vec<Way> {
    let mut out: Vec<Way> = Vec::new();
    let all = sentence(parts, parts.len());
    in_sizes(&mut out, &all, 0, false);
    in_sizes(&mut out, &all, 0, true);
    let mut count = parts.len();
    let keep = least_parts(parts, name, &all);
    while count > keep {
        count = count.saturating_sub(1);
        in_sizes(&mut out, &sentence(parts, count), 0, true);
    }
    if may_go(parts, count) {
        count = count.saturating_sub(1);
        in_sizes(&mut out, &sentence(parts, count), 0, true);
    }
    // Then the end of a long name, twice: the second time with one part less.
    let mut again: u32 = 2;
    while again > 0 {
        again = again.saturating_sub(1);
        let text = sentence(parts, count);
        match find(&text, name) {
            Some(at) if !same(&text, name) => {
                shorter_names(&mut out, &text, name, at);
                if count > 1 {
                    count = count.saturating_sub(1);
                    in_sizes(&mut out, &sentence(parts, count), 0, true);
                } else {
                    again = 0;
                }
            }
            _ => again = 0,
        }
    }
    // At last the middle of what is left.
    let left = last_text(&out);
    cut_in_the_middle(&mut out, &left);
    out
}
