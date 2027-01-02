//! Finding rows: which are shown, in which order, and how many.

use super::ids::{KindId, RowId, StateId};
use super::plain::{at, digit, is, is_small_letter};
use super::text::{Letter, SPACE, Text, index_of, is_space, same, stands_at};
use super::view::Goto;
use tv_contract::contract;

/// One row of the list. All texts are in lower case already.
#[cfg_attr(feature = "desk", derive(Debug, PartialEq, Eq, Clone))]
pub struct Row {
    /// Its name in the panel's record.
    pub id: RowId,
    /// The name that is ranked.
    pub name: Text,
    /// Everything a word may be found in.
    pub text: Text,
    /// Further words; these count only from their beginning.
    pub words: Vec<Text>,
    /// The kinds it belongs to.
    pub kinds: Vec<KindId>,
    /// It is out of reach, and comes after all others in a ranking.
    pub away: bool,
    /// It does something (add, save) and is no thing: found, never counted.
    pub helper: bool,
    /// The panel's settings let it be seen.
    pub allowed: bool,
    /// The state that is drawn when it is chosen.
    pub leads_to: Option<StateId>,
    /// Where Enter leads, instead of the primary.
    pub enter: Option<Goto>,
    /// The heading it stands under, counted from 0.
    pub heading: u32,
    /// Its place in the panel's own order. The engine fills this in.
    pub place: usize,
    /// The search or a setting hides it. The engine decides this.
    pub hidden: bool,
}

/// What the list is asked for.
#[derive(Clone, Copy)]
pub struct Ask<'a> {
    /// The words of the search.
    pub words: &'a [Text],
    /// Only this kind.
    pub only: Option<KindId>,
    /// This row is shown in any case.
    pub keep: Option<RowId>,
}

/// Does one word of a search find this row?
pub fn word_finds(row: &Row, word: &[Letter]) -> bool {
    if index_of(&row.text, word).is_some() {
        return true;
    }
    let mut i = 0;
    while i < row.words.len() {
        if let Some(w) = row.words.get(i) {
            if stands_at(w, word, 0) {
                return true;
            }
        }
        i = i.saturating_add(1);
    }
    false
}

/// Do all words of a search find this row?
pub fn all_find(row: &Row, words: &[Text]) -> bool {
    let mut i = 0;
    while i < words.len() {
        if let Some(w) = words.get(i) {
            if !word_finds(row, w) {
                return false;
            }
        }
        i = i.saturating_add(1);
    }
    true
}

/// Is the row of this kind?
pub fn is_of(row: &Row, kind: KindId) -> bool {
    let mut i = 0;
    while i < row.kinds.len() {
        if let Some(k) = row.kinds.get(i) {
            if *k == kind {
                return true;
            }
        }
        i = i.saturating_add(1);
    }
    false
}

/// Is the row shown?
#[contract(
    id = "kit.find.shown",
    promise = "A row is shown if it is the one to keep, or if it is of the kind asked for, is not hidden by a setting, and every word is somewhere in its text or at the beginning of one of its extra words.",
    statement = r#"
        ∀ (r : core.find.Row) (a : core.find.Ask),
          ∃ b, core.find.is_shown r a = ok b ∧
            (b = true ↔ a.keep = some r.id ∨
              ((∀ k, a.only = some k → k ∈ r.kinds.val) ∧ r.allowed = true ∧
                ∀ w ∈ a.words.val, w.val <:+: r.text.val ∨ ∃ x ∈ r.words.val, w.val <+: x.val))
    "#,
    tier = T4,
)]
pub fn is_shown(row: &Row, ask: Ask) -> bool {
    if is(ask.keep, row.id) {
        return true;
    }
    let kind = match ask.only {
        Some(k) => is_of(row, k),
        None => true,
    };
    kind && row.allowed && all_find(row, ask.words)
}

/// Shows all rows, and numbers them in the panel's order.
pub fn show_all(rows: &mut [Row]) {
    let mut i = 0;
    while i < rows.len() {
        if let Some(r) = rows.get_mut(i) {
            r.place = i;
            r.hidden = false;
        }
        i = i.saturating_add(1);
    }
}

/// Hides and shows the rows. Returns how many are shown.
#[contract(
    id = "kit.find.sift",
    promise = "Looking for something only hides and shows rows, and the number is right.",
    statement = r#"
        ∀ (rows : Slice core.find.Row) (a : core.find.Ask),
          ∃ n rows', core.find.sift rows a = ok (n, rows') ∧
            rows'.val.length = rows.val.length ∧
            (∀ (k : Nat) (r : core.find.Row), rows.val[k]? = some r → ∃ b, core.find.is_shown r a = ok b ∧
              rows'.val[k]? = some (core.find.Row.mk r.id r.«name» r.text r.words r.kinds r.away r.helper
                r.allowed r.leads_to r.enter r.heading r.place (!b))) ∧
            n.val = rows'.val.countP (fun r => !r.hidden)
    "#,
    tier = T4,
)]
pub fn sift(rows: &mut [Row], ask: Ask) -> usize {
    let mut shown: usize = 0;
    let mut i = 0;
    while i < rows.len() {
        if let Some(r) = rows.get_mut(i) {
            let yes = is_shown(r, ask);
            r.hidden = !yes;
            if yes {
                shown = shown.saturating_add(1);
            }
        }
        i = i.saturating_add(1);
    }
    shown
}

/// A character that is part of a word, for the beginning of a word in a name.
fn in_word(c: Letter) -> bool {
    is_small_letter(c) || digit(c).is_some()
}

/// How well a name matches: 0 is best, 4 is not at all. `whole` is the whole
/// search, `word` its first word.
pub fn score(name: &[Letter], whole: &[Letter], word: &[Letter]) -> u32 {
    match index_of(name, word) {
        Some(0) => {
            if same(name, whole) {
                0
            } else {
                1
            }
        }
        Some(at) => match name.get(at.saturating_sub(1)) {
            Some(c) if !in_word(*c) => 2,
            _ => 3,
        },
        None => 4,
    }
}

/// The rank of a row; lower comes first.
fn rank_of(row: &Row, whole: &[Letter], word: &[Letter]) -> u32 {
    let base = score(&row.name, whole, word);
    if row.away {
        base.saturating_add(9)
    } else {
        base
    }
}

/// The rank of a row in a search; without one all are the same.
fn rank_in(row: &Row, whole: &[Letter], words: &[Text]) -> u32 {
    match words.get(0) {
        Some(first) => rank_of(row, whole, first),
        None => 0,
    }
}

/// The search with one space between its words.
pub fn whole_search(words: &[Text]) -> Text {
    let mut out: Text = Vec::new();
    let mut i = 0;
    while i < words.len() {
        if let Some(w) = words.get(i) {
            if i > 0 {
                out.push(SPACE);
            }
            out = super::text::joined(out, w);
        }
        i = i.saturating_add(1);
    }
    out
}

/// A rank, and the place in the panel's own order.
type Rank = (u32, usize);

/// Does the first come after the second?
fn after(a: Rank, b: Rank) -> bool {
    a.0 > b.0 || (a.0 == b.0 && a.1 > b.1)
}

/// The rank of every row.
fn ranks_of(rows: &[Row], words: &[Text]) -> Vec<Rank> {
    let whole = whole_search(words);
    let mut ranks: Vec<Rank> = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        if let Some(r) = rows.get(i) {
            ranks.push((rank_in(r, &whole, words), r.place));
        }
        i = i.saturating_add(1);
    }
    ranks
}

/// Must the entries at `i` and before it change places?
fn out_of_order(ranks: &[Rank], i: usize) -> bool {
    match (at(ranks, i.saturating_sub(1)), at(ranks, i)) {
        (Some(a), Some(b)) => after(a, b),
        _ => false,
    }
}

/// Moves the row at `from` up to where it belongs among those before it,
/// which are in order already.
fn move_up(rows: &mut [Row], ranks: &mut [Rank], from: usize) {
    let mut i = from;
    while i > 0 && i < rows.len() && i < ranks.len() && out_of_order(ranks, i) {
        rows.swap(i, i.saturating_sub(1));
        ranks.swap(i, i.saturating_sub(1));
        i = i.saturating_sub(1);
    }
}

/// Puts the rows in order, best match first. Equal ones keep the panel's
/// order. Without a search all of them stand in the panel's order.
#[contract(
    id = "kit.find.rank",
    promise = "The order is by rank, equal ones in the panel's order, and no row is lost or doubled.",
    statement = r#"
        ∀ (rows : Slice core.find.Row)
          (words : Slice (alloc.vec.Vec Std.U32)),
          core.find.rank rows words = fail maximumSizeExceeded ∨
          ∃ rows' whole, core.find.rank rows words = ok rows' ∧
            core.find.whole_search words = ok whole ∧ rows'.val.Perm rows.val ∧
            rows'.val.Pairwise (fun a b => ∃ x y : Std.U32,
              core.find.rank_in a (alloc.vec.Vec.deref whole) words = ok x ∧
              core.find.rank_in b (alloc.vec.Vec.deref whole) words = ok y ∧
              (x.val < y.val ∨ (x.val = y.val ∧ a.place.val ≤ b.place.val)))
    "#,
    tier = T4,
)]
pub fn rank(rows: &mut [Row], words: &[Text]) {
    let mut ranks = ranks_of(rows, words);
    let mut i = 0;
    while i < rows.len() {
        move_up(rows, &mut ranks, i);
        i = i.saturating_add(1);
    }
}

/// How many things and how many helper rows are shown under a heading.
pub fn under(rows: &[Row], heading: u32) -> (usize, usize) {
    let mut things: usize = 0;
    let mut helpers: usize = 0;
    let mut i = 0;
    while i < rows.len() {
        if let Some(r) = rows.get(i) {
            if r.heading == heading && !r.hidden {
                if r.helper {
                    helpers = helpers.saturating_add(1);
                } else {
                    things = things.saturating_add(1);
                }
            }
        }
        i = i.saturating_add(1);
    }
    (things, helpers)
}

/// Does the search hold anything but spaces?
pub fn has_words(text: &[Letter]) -> bool {
    let mut i = 0;
    while i < text.len() {
        if let Some(c) = text.get(i) {
            if !is_space(*c) {
                return true;
            }
        }
        i = i.saturating_add(1);
    }
    false
}
