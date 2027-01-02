//! Native ordered catalog, whole-catalog search and fenced bounded windows.
use super::{
    agenda_projection::{Projection, date},
    agenda_store::model::{ItemKind, Record},
    refusal::{check, wrong},
};
use anyhow::Result;
use bar_api::activity::agenda::{
    Cursor, EventSummary, ListRequest, ListResult, Marker, MarkersRequest, MarkersResult, NotRead,
    SourceDiagnostics, Summary, TaskSummary,
};
use chrono::{NaiveDate, TimeZone};
use sha2::{Digest, Sha256};
use shelllist_daemon_core::{
    field_name,
    socket::{FieldName, Rule},
};
use shelllist_daemon_tokio::frames::say;

fn summary(item: &Record) -> Summary {
    Summary {
        id: item.id.clone(),
        kind: item.kind,
        source_id: item.source_id.clone(),
        source_uid: item.source_uid.clone(),
        revision: item.revision,
        title: item.title.clone(),
        schedule: item.schedule.clone(),
        created_unix_ms: item.created_unix_ms,
        modified_unix_ms: item.modified_unix_ms,
        capabilities: item.capabilities.clone(),
        event: item.event.as_ref().map(|e| EventSummary {
            status: e.status.clone(),
            location: e.location.clone(),
        }),
        task: item.task.as_ref().map(|t| TaskSummary {
            priority: t.priority,
            status: t.status.clone(),
            completed: t.completed,
            completed_unix_ms: t.completed_unix_ms,
        }),
    }
}
pub(crate) fn bounded_diagnostic(text: &str, max_bytes: usize) -> String {
    let mut output = String::new();
    for character in text.chars() {
        let character = if character.is_control() {
            ' '
        } else {
            character
        };
        if output.len() + character.len_utf8() > max_bytes {
            while output.len() > max_bytes.saturating_sub(3) {
                output.pop();
            }
            if max_bytes >= 3 {
                output.push('…');
            }
            break;
        }
        output.push(character);
    }
    output
}

// Never echo raw calendar properties or JSON values from parser error strings.
// Only controlled categories and explicitly configured source labels reach UI.
pub(crate) fn source_error_cause(error: &str) -> &'static str {
    const CAUSES: &[(&str, &str)] = &[
        (
            "unsupported iCalendar recurrence",
            "unsupported iCalendar recurrence; previous import retained",
        ),
        (
            "unsupported iCalendar VTODO",
            "unsupported iCalendar VTODO import; previous import retained",
        ),
        (
            "nonexistent or ambiguous",
            "calendar time is nonexistent or ambiguous; use an explicit UTC instant",
        ),
        (
            "read iCalendar file",
            "calendar file cannot be read; previous import retained",
        ),
        (
            "read calendar directory",
            "calendar directory cannot be read; previous import retained",
        ),
        (
            "parse iCalendar date",
            "invalid calendar date; previous import retained",
        ),
        (
            "truncated iCalendar",
            "truncated iCalendar file; previous import retained",
        ),
        (
            "DTEND precedes DTSTART",
            "calendar end precedes start; previous import retained",
        ),
        (
            "exceeds 10000",
            "calendar source exceeds 10000 events; previous import retained",
        ),
    ];
    CAUSES
        .iter()
        .find_map(|(needle, summary)| error.contains(needle).then_some(*summary))
        .unwrap_or("calendar source load or validation failed; previous import retained")
}

pub(crate) fn source_diagnostics<'a>(
    failures: impl Iterator<Item = (&'a str, &'a str)>,
) -> SourceDiagnostics {
    let mut diagnostics = SourceDiagnostics::default();
    for (label, error) in failures {
        diagnostics.failing_source_count += 1;
        if diagnostics.source_error.is_none() {
            let label = bounded_diagnostic(label, 256);
            diagnostics.source_error = Some(bounded_diagnostic(
                &format!("{}: {label}", source_error_cause(error)),
                1024,
            ));
        }
    }
    diagnostics
}

fn engine_error_detail(error: &turso::Error) -> String {
    match error {
        turso::Error::Corrupt(_) => "; database corruption".into(),
        turso::Error::NotAdb(_) => "; not a database".into(),
        turso::Error::DatabaseFull(_) => "; database full".into(),
        turso::Error::Busy(_) | turso::Error::BusySnapshot(_) => "; database busy".into(),
        turso::Error::Readonly(_) => "; database is read-only".into(),
        turso::Error::IoError(kind, _) => format!("; database I/O {kind:?}"),
        _ => "; database engine rejected initialization or validation".into(),
    }
}

pub(crate) fn store_unavailable(error: &anyhow::Error) -> String {
    const CAUSES: &[(&str, &str)] = &[
        (
            "parse legacy todo store",
            "legacy todo migration JSON invalid; original preserved",
        ),
        (
            "read legacy todo store",
            "legacy todo store cannot be read; writable mode blocked",
        ),
        (
            "invalid legacy todo",
            "legacy todo validation failed; migration blocked without dropping data",
        ),
        (
            "duplicate legacy todo id",
            "duplicate legacy todo id; migration blocked",
        ),
        (
            "changed after migration",
            "legacy todo changed after migration; explicit reconciliation required",
        ),
        (
            "legacy backup mismatch",
            "legacy backup mismatch; original preserved",
        ),
        (
            "legacy todo file too large",
            "legacy todo file exceeds migration size limit",
        ),
        (
            "legacy todo capacity exceeded",
            "legacy todo count exceeds migration limit",
        ),
        (
            "unsupported agenda schema",
            "unsupported agenda database schema; preserve for recovery",
        ),
        (
            "preexisting empty agenda",
            "preexisting empty agenda database; preserve for recovery",
        ),
        ("ownership lock busy", "agenda database ownership lock busy"),
        (
            "unsafe",
            "unsafe agenda storage ownership, permissions or path",
        ),
        (
            "integrity",
            "agenda database integrity validation failed; preserve for recovery",
        ),
        (
            "corrupt",
            "agenda database corruption detected; preserve for recovery",
        ),
        (
            "malformed",
            "agenda database corruption detected; preserve for recovery",
        ),
        (
            "not a database",
            "agenda file is not a valid database; preserve for recovery",
        ),
    ];
    let category = error
        .chain()
        .filter(|cause| !cause.is::<serde_json::Error>())
        .find_map(|cause| {
            let message = cause.to_string().to_ascii_lowercase();
            CAUSES
                .iter()
                .find_map(|(needle, summary)| message.contains(needle).then_some(*summary))
        })
        .unwrap_or(
            "agenda database initialization or validation failed; inspect daemon diagnostics",
        );
    let detail = error
        .chain()
        .find_map(|cause| {
            cause.downcast_ref::<serde_json::Error>().map(|json| {
                format!(
                    "; JSON {:?} at line {}, column {}",
                    json.classify(),
                    json.line(),
                    json.column()
                )
            })
        })
        .or_else(|| {
            error.chain().find_map(|cause| {
                cause
                    .downcast_ref::<std::io::Error>()
                    .map(|io| format!("; I/O {:?}", io.kind()))
            })
        })
        .or_else(|| {
            error.chain().find_map(|cause| {
                cause
                    .downcast_ref::<turso::Error>()
                    .map(engine_error_detail)
            })
        })
        .unwrap_or_default();
    bounded_diagnostic(
        &format!("Agenda store unavailable: {category}{detail}"),
        1024,
    )
}

/// What a list is made of, as one number: with another one it is another list, and a cursor of it
/// has no place in it.
fn name_of(
    query: &str,
    day: Option<&str>,
    today: &str,
    timezone: &str,
    revision: u64,
    imports: &str,
) -> [u8; 32] {
    let mut name = Sha256::new();
    let revision = revision.to_string();
    for part in [
        Some(query),
        day,
        Some(today),
        Some(timezone),
        Some(&revision),
        Some(imports),
    ] {
        // With its length, so that two lists never have the same parts one after the other.
        let length = part.map_or(u64::MAX, |part| part.len() as u64);
        name.update(length.to_be_bytes());
        name.update(part.unwrap_or_default());
    }
    name.finalize().into()
}

/// A day that a caller names.
fn asked_day(value: &str, field: FieldName) -> Result<NaiveDate> {
    date(value).map_err(|error| wrong(field, Rule::Form, error.to_string()))
}

fn order<T: TimeZone>(item: &Record, p: &Projection<T>) -> (u8, i64) {
    use super::agenda_store::model::ScheduleMode;
    let (start, end) = p.stored_dates(&item.schedule);
    let (start_key, end_key) = match item.schedule.mode {
        ScheduleMode::Date => (
            start.and_then(|d| p.midnight(d)),
            // Civil ends are inclusive: compare their following day boundary
            // against timed exclusive ends, without discarding instant precision.
            end.and_then(|d| d.succ_opt()).and_then(|d| p.midnight(d)),
        ),
        ScheduleMode::Timed => (item.schedule.start_unix_ms, item.schedule.end_unix_ms),
    };
    if p.includes(&item.schedule, p.today) {
        return (0, start_key.or_else(|| p.midnight(p.today)).unwrap_or(0));
    }
    match start.or(end) {
        Some(d) if d > p.today => (1, start_key.or(end_key).unwrap_or(0)),
        Some(_) => (2, end_key.or(start_key).unwrap_or(0).saturating_neg()),
        None => (3, 0),
    }
}
fn search_text(item: &Record) -> String {
    let mut text = format!("{} {}", item.title, item.notes);
    if let Some(e) = &item.event {
        text.push_str(&format!(
            " {} {} {}",
            e.location,
            e.people.join(" "),
            e.status
        ));
    }
    if let Some(t) = &item.task {
        for s in &t.checklist {
            text.push(' ');
            text.push_str(&s.text);
        }
    }
    for link in &item.links {
        text.push_str(&format!(" {} {}", link.label, link.url));
    }
    text.to_lowercase()
}
pub(crate) struct Catalog {
    pub items: Vec<Record>,
    search: Vec<String>,
    membership: Vec<Option<super::agenda_projection::Membership>>,
    by_id: std::collections::HashMap<String, usize>,
}
impl Catalog {
    pub fn new<T: TimeZone>(mut items: Vec<Record>, p: &Projection<T>) -> Self {
        // Stable cached sorting preserves the ID tie-breaker while projecting
        // each schedule once, instead of on every comparator invocation.
        items.sort_by(|a, b| a.id.cmp(&b.id));
        items.sort_by_cached_key(|item| order(item, p));
        let search = items.iter().map(search_text).collect();
        let by_id = items
            .iter()
            .enumerate()
            .map(|(n, item)| (item.id.clone(), n))
            .collect();
        let membership = items
            .iter()
            .map(|item| p.membership(&item.schedule))
            .collect();
        Self {
            items,
            search,
            membership,
            by_id,
        }
    }
    pub fn get(&self, id: &str) -> Option<&Record> {
        self.by_id.get(id).map(|n| &self.items[*n])
    }
    pub fn on_day(
        &self,
        day: NaiveDate,
        bounds: Option<(i64, i64)>,
    ) -> impl Iterator<Item = &Record> {
        self.items
            .iter()
            .zip(&self.membership)
            .filter(move |(_, m)| m.is_some_and(|m| m.includes(day, bounds)))
            .map(|(item, _)| item)
    }
}
pub(crate) struct CachedCatalog {
    pub revision: u64,
    pub import_revision: u64,
    pub today: NaiveDate,
    pub timezone: String,
    pub imports: String,
    pub catalog: std::sync::Arc<Catalog>,
}
pub(crate) fn fingerprint(items: &[Record]) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(items).expect("record serialization"))
    )
}
pub(crate) fn list<T: TimeZone>(
    catalog: &Catalog,
    revision: u64,
    imports: &str,
    p: &Projection<T>,
    timezone: &str,
    request: ListRequest,
) -> Result<ListResult> {
    check(
        request.query.len() <= 4096,
        field_name!("query"),
        Rule::Length {
            least: 0,
            most: 4096,
        },
        "query too long",
    )?;
    let limit = request.limit.unwrap_or(100);
    check(
        (1..=100).contains(&limit),
        field_name!("limit"),
        Rule::Range {
            least: 1,
            most: 100,
        },
        "limit must be 1..100",
    )?;
    let day = (request.day.as_deref())
        .map(|day| asked_day(day, field_name!("day")))
        .transpose()?;
    let query = request.query.trim().to_lowercase();
    let today = p.today.to_string();
    let day_asked = request.day.as_deref();
    let name = name_of(&query, day_asked, &today, timezone, revision, imports);
    let offset = match request.cursor {
        Some(cursor) if cursor.list != name => {
            return Err(say(NotRead::Changed, "stale agenda cursor; restart query"));
        }
        Some(cursor) => cursor.after as usize,
        None => 0,
    };
    // Accepted catalog/search text is cached by revision + today + zone.
    // Keystrokes scan cached text, never re-read or re-sort stored history.
    let bounds = day.and_then(|d| p.bounds(d));
    let candidates: Vec<_> = catalog
        .items
        .iter()
        .zip(&catalog.search)
        .zip(&catalog.membership)
        .filter(|((_, text), membership)| {
            day.is_none_or(|d| membership.is_some_and(|m| m.includes(d, bounds)))
                && query.split_whitespace().all(|token| text.contains(token))
        })
        .map(|((item, _), _)| item)
        .collect();
    check(
        offset <= candidates.len(),
        field_name!("cursor"),
        Rule::Form,
        "invalid cursor offset",
    )?;
    let end = candidates.len().min(offset + limit as usize);
    let next_cursor = (end < candidates.len()).then(|| Cursor {
        list: name,
        after: end.try_into().unwrap_or(u32::MAX),
    });
    Ok(ListResult {
        diagnostics: SourceDiagnostics::default(),
        items: candidates[offset..end]
            .iter()
            .map(|item| summary(item))
            .collect(),
        next_cursor,
        catalog_revision: revision,
        today,
        timezone: timezone.into(),
    })
}
pub(crate) fn markers<T: TimeZone>(
    catalog: &Catalog,
    revision: u64,
    p: &Projection<T>,
    timezone: &str,
    request: MarkersRequest,
) -> Result<MarkersResult> {
    let first = asked_day(&request.from_date, field_name!("from_date"))?;
    let last = asked_day(&request.to_date, field_name!("to_date"))?;
    let length = (last - first).num_days() + 1;
    check(
        (1..=370).contains(&length),
        field_name!("to_date"),
        Rule::Against {
            other: field_name!("from_date"),
        },
        "marker range must be 1..370 inclusive days",
    )?;
    let days = (0..length)
        .map(|offset| {
            let day: NaiveDate = first + chrono::Duration::days(offset);
            let mut marker = Marker {
                date: day.to_string(),
                event: false,
                task: false,
            };
            for item in catalog.on_day(day, p.bounds(day)) {
                match item.kind {
                    ItemKind::Event => marker.event = true,
                    ItemKind::Task => marker.task = true,
                }
                if marker.event && marker.task {
                    break;
                }
            }
            marker
        })
        .collect();
    Ok(MarkersResult {
        diagnostics: SourceDiagnostics::default(),
        days,
        catalog_revision: revision,
        today: p.today.to_string(),
        timezone: timezone.into(),
    })
}
