//! Review cards: what each proof, harness and test covers, in plain language,
//! its category, and who reviewed it.
//!
//! A card helps a person to read. It is never evidence, it is not signed, and
//! the gate does not look at it.

use std::collections::BTreeMap;
use std::fmt::Write;

use anyhow::{Context, Result, bail, ensure};
use tv_ledger::{CategorySource, Ledger, Review, ReviewState, SubjectKind, hashing};
use tv_policy::{Category, ContentHash, Standing, Tier, categorise};

use crate::record;
use crate::scan::{Scan, SpecNow, TestKey};

/// A proof, harness or test as it is now.
#[derive(Clone, Debug)]
pub struct Subject {
    pub kind: SubjectKind,
    pub name: String,
    /// What the card is about. A proof card is about the statement and the
    /// proof file, so a change to either asks for a new look.
    pub hash: ContentHash,
    pub category: Category,
    pub source: CategorySource,
    /// The specifications it supports.
    pub specs: Vec<String>,
    /// How it exercises the code, or what is known about it.
    pub note: String,
}

/// A subject with its card, if the ledger has one for this version.
pub struct Entry {
    pub subject: Subject,
    pub card: Option<Review>,
    /// The newest review of another version.
    pub earlier: Option<Review>,
}

impl Entry {
    pub fn category(&self) -> Category {
        self.card
            .as_ref()
            .map_or(self.subject.category, |c| c.category)
    }

    pub fn state(&self) -> ReviewState {
        self.card
            .as_ref()
            .map_or(ReviewState::Unreviewed, |c| c.state)
    }

    pub fn explanation(&self) -> Option<&str> {
        self.card.as_ref()?.explanation.as_deref()
    }
}

pub fn proof_hash(now: &SpecNow, document: ContentHash) -> ContentHash {
    ContentHash(hashing::fields_digest(&[
        &now.spec.statement.to_string(),
        &document.to_string(),
    ]))
}

/// Every proof, harness and test of the code as it is now. Nothing has to have
/// run for this: a test without a result is listed too.
pub async fn all(scan: &Scan, ledger: &Ledger) -> Result<Vec<Entry>> {
    let mut subjects = Vec::new();
    for now in scan.specs.iter().filter(|s| s.spec.tier == Tier::T4) {
        let proofs = ledger.proofs(&now.spec.id).await?;
        let mut newest_first = proofs.iter().rev().map(|p| &p.row.1);
        let proof = newest_first.find(|p| p.hashes.statement == now.spec.statement);
        // Without a proof there is only the statement to look at.
        let document = proof.map_or(ContentHash::from(now.spec.statement), |p| p.document);
        subjects.push(Subject {
            kind: SubjectKind::Proof,
            name: now.spec.id.clone(),
            hash: proof_hash(now, document),
            category: categorise(&now.spec.id, None),
            source: CategorySource::Rule,
            specs: vec![now.spec.id.clone()],
            note: proof.map_or("no proof is recorded for this statement".to_owned(), |p| {
                p.location.clone()
            }),
        });
    }
    for harness in &scan.harnesses {
        let (category, source) = harness.category();
        subjects.push(Subject {
            kind: SubjectKind::Harness,
            name: harness.subject(),
            hash: harness.hash,
            category,
            source,
            specs: harness.specs.clone(),
            note: "a bounded check with Kani".to_owned(),
        });
    }
    let mut keys: Vec<TestKey> = scan.tests.keys().cloned().collect();
    // Tests that only a run can name, such as documentation tests.
    for test in ledger.tests().await? {
        let test = test.row;
        let key = (test.package, test.target, test.name);
        if !keys.contains(&key) && record::card(scan, &key).hash == test.test {
            keys.push(key);
        }
    }
    keys.sort();
    for key in keys {
        let card = record::card(scan, &key);
        let (package, target, name) = key;
        subjects.push(Subject {
            kind: SubjectKind::Test,
            name: format!("{package} {target} {name}"),
            hash: card.hash,
            category: card.category,
            source: card.source,
            specs: card.specs,
            note: format!("a {} test", card.kind),
        });
    }

    let reviews = ledger.reviews().await?;
    let entries = subjects.into_iter().map(|subject| {
        let mine = reviews
            .iter()
            .filter(|r| r.subject_kind == subject.kind && r.subject == subject.name);
        let (mut card, mut earlier) = (None, None::<&Review>);
        for review in mine {
            if review.subject_hash == subject.hash {
                card = Some(review.clone());
            } else if review.reviewed_at > earlier.and_then(|e| e.reviewed_at.clone()) {
                earlier = Some(review);
            }
        }
        Entry {
            subject,
            card,
            earlier: earlier.cloned(),
        }
    });
    Ok(entries.collect())
}

/// Finds one subject by its whole name or by the last part of it, such as the
/// path of a test.
pub fn find<'e>(entries: &'e [Entry], wanted: &str) -> Result<&'e Entry> {
    let matching = |fits: &dyn Fn(&str) -> bool| -> Vec<&'e Entry> {
        entries.iter().filter(|e| fits(&e.subject.name)).collect()
    };
    let mut found = matching(&|name| name == wanted);
    if found.is_empty() {
        found = matching(&|name| {
            name.strip_suffix(wanted)
                .is_some_and(|rest| rest.ends_with(' ') || rest.ends_with("::"))
        });
    }
    match found.as_slice() {
        [] => bail!("no proof, harness or test is called {wanted}; `tv cards` lists them all"),
        [one] => Ok(one),
        many => {
            let names: Vec<&str> = many.iter().map(|e| e.subject.name.as_str()).collect();
            bail!("{wanted} could be any of these:\n{}", names.join("\n"))
        }
    }
}

/// `tv cards`: one line for each subject. `standings` says what the ledger
/// supports for the item of each proof.
pub fn list(
    entries: &[Entry],
    unreviewed_only: bool,
    standings: &BTreeMap<String, Standing>,
) -> Result<String> {
    let mut out = String::new();
    for entry in entries {
        let state = entry.state();
        if unreviewed_only && state == ReviewState::Reviewed {
            continue;
        }
        let who = entry.card.as_ref().and_then(|c| c.reviewer.as_deref());
        write!(
            out,
            "{:<8} {:<21} {}",
            entry.subject.kind.as_str(),
            entry.category().as_str(),
            state
        )?;
        if let Some(who) = who {
            write!(out, " by {who}")?;
        } else if entry.explanation().is_none() {
            write!(out, ", unexplained")?;
        }
        write!(out, "  {}", entry.subject.name)?;
        if let Some(standing) = standing_of(&entry.subject, standings) {
            write!(out, ": {standing}")?;
        }
        writeln!(out)?;
    }
    out.push_str(&counts(entries)?);
    Ok(out)
}

/// A review and an approval are two things, so a proof also shows whether its
/// item is proved.
fn standing_of(subject: &Subject, standings: &BTreeMap<String, Standing>) -> Option<Standing> {
    (subject.kind == SubjectKind::Proof)
        .then(|| standings.get(&subject.name).copied())
        .flatten()
}

/// How many subjects there are, by kind and category, and how many still need
/// a person.
pub fn counts(entries: &[Entry]) -> Result<String> {
    let mut out = String::new();
    for (kind, name) in [
        (SubjectKind::Proof, "Proofs"),
        (SubjectKind::Harness, "Harnesses"),
        (SubjectKind::Test, "Tests"),
    ] {
        let mine: Vec<&Entry> = entries.iter().filter(|e| e.subject.kind == kind).collect();
        if mine.is_empty() {
            continue;
        }
        let mut categories: BTreeMap<&str, usize> = BTreeMap::new();
        for entry in &mine {
            *categories.entry(entry.category().as_str()).or_default() += 1;
        }
        let count = |fits: &dyn Fn(&Entry) -> bool| mine.iter().filter(|e| fits(e)).count();
        writeln!(
            out,
            "{name}: {}; {} unreviewed, {} flagged, {} without an explanation",
            mine.len(),
            count(&|e| e.state() == ReviewState::Unreviewed),
            count(&|e| e.state() == ReviewState::Flagged),
            count(&|e| e.explanation().is_none()),
        )?;
        for (category, number) in categories {
            writeln!(out, "    {category}: {number}")?;
        }
    }
    Ok(out)
}

/// `tv card`: one card in full.
pub fn show(scan: &Scan, entry: &Entry, standings: &BTreeMap<String, Standing>) -> Result<String> {
    let mut out = String::new();
    let subject = &entry.subject;
    writeln!(out, "{} ({})", subject.name, subject.kind)?;
    writeln!(out, "What it is:  {}", subject.note)?;
    if let Some(standing) = standing_of(subject, standings) {
        writeln!(out, "Standing:    {standing}")?;
    }
    if subject.specs.is_empty() {
        writeln!(out, "Covers:      no specification")?;
    }
    for id in &subject.specs {
        let promise = scan.spec(id).map_or("", |now| now.promise.as_str());
        writeln!(out, "Covers:      {id}: {promise}")?;
    }
    let source = entry
        .card
        .as_ref()
        .map_or(subject.source, |card| card.category_source);
    let source = match source {
        CategorySource::Rule => "suggested from its name",
        CategorySource::Declared => "declared in the code",
        CategorySource::Reviewer => "chosen by a person or agent with `tv card`",
    };
    writeln!(out, "Category:    {} ({source})", entry.category())?;
    match entry.card.as_ref().and_then(|c| c.explanation.as_deref()) {
        Some(text) => {
            writeln!(out, "Explanation: {text}")?;
            let by = entry.card.as_ref().and_then(|c| c.explained_by.as_deref());
            writeln!(
                out,
                "             written by {}",
                by.unwrap_or("nobody known")
            )?;
        }
        None => writeln!(out, "Explanation: none yet")?,
    }
    writeln!(out, "Review:      {}", review_text(entry.card.as_ref()))?;
    if let Some(earlier) = &entry.earlier
        && earlier.reviewer.is_some()
    {
        let text = review_text(Some(earlier));
        writeln!(out, "             an earlier version was {text}")?;
    }
    writeln!(out, "Version:     {}", subject.hash)?;
    Ok(out)
}

fn review_text(card: Option<&Review>) -> String {
    match card {
        Some(Review {
            state,
            reviewer: Some(reviewer),
            reviewed_at: Some(at),
            ..
        }) => format!("{state} by {reviewer} on {at}"),
        _ => "unreviewed".to_owned(),
    }
}

/// Text on a card stays readable in a list and in a terminal.
fn check_text(what: &str, text: &str) -> Result<()> {
    ensure!(!text.trim().is_empty(), "{what} is empty");
    ensure!(
        !text.chars().any(|c| c.is_control()),
        "{what} holds a line break or a control character"
    );
    Ok(())
}

/// The stored card of an entry, made first if there is none.
async fn stored(ledger: &Ledger, subject: &Subject) -> Result<Review> {
    ledger
        .add_card(
            subject.kind,
            &subject.name,
            subject.hash,
            subject.category,
            subject.source,
        )
        .await?;
    let reviews = ledger.reviews().await?;
    reviews
        .into_iter()
        .find(|r| {
            r.subject_kind == subject.kind
                && r.subject == subject.name
                && r.subject_hash == subject.hash
        })
        .context("the card was not stored")
}

/// Fills in a card. What a person reviewed must stay what they read, so a new
/// text or category makes the card unreviewed again.
pub async fn fill(
    ledger: &Ledger,
    subject: &Subject,
    explanation: Option<(&str, &str)>,
    category: Option<Category>,
) -> Result<()> {
    let mut card = stored(ledger, subject).await?;
    if let Some((text, by)) = explanation {
        check_text("the explanation", text)?;
        check_text("the name", by)?;
        card.explanation = Some(text.to_owned());
        card.explained_by = Some(by.to_owned());
    }
    if let Some(category) = category {
        card.category = category;
        card.category_source = CategorySource::Reviewer;
    }
    card.state = ReviewState::Unreviewed;
    card.reviewer = None;
    ledger.update_card(&card).await
}

/// Records that a person read the card and what it is about.
pub async fn review(
    ledger: &Ledger,
    subject: &Subject,
    reviewer: &str,
    state: ReviewState,
) -> Result<()> {
    check_text("the name", reviewer)?;
    let mut card = stored(ledger, subject).await?;
    ensure!(
        card.explanation.is_some(),
        "{} has no explanation yet, so there is nothing to review; write one with \
         `tv card --explain`",
        subject.name
    );
    card.state = state;
    card.reviewer = Some(reviewer.to_owned());
    ledger.update_card(&card).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str) -> Entry {
        Entry {
            subject: Subject {
                kind: SubjectKind::Test,
                name: name.into(),
                hash: hashing::content_hash(name.as_bytes()),
                category: Category::Behaviour,
                source: CategorySource::Rule,
                specs: vec![],
                note: String::new(),
            },
            card: None,
            earlier: None,
        }
    }

    #[test]
    fn finds_a_subject_by_its_name_or_the_end_of_it() {
        let entries = [
            entry("kit lib a::works"),
            entry("kit lib b::works"),
            entry("kit.a"),
        ];
        let name = |wanted: &str| find(&entries, wanted).map(|e| e.subject.name.clone()).ok();
        assert_eq!(name("kit.a").as_deref(), Some("kit.a"));
        assert_eq!(name("a::works").as_deref(), Some("kit lib a::works"));
        assert_eq!(name("works"), None, "two tests end like this");
        assert_eq!(name("orks"), None, "not a whole word");
    }
}
