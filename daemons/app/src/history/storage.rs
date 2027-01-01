//! What the history reads and writes, as statements for the store.
//!
//! This process is the only one that writes these tables, and [`super::History`] is
//! borrowed for as long as something is planned and written. So reading first and
//! writing later needs no transaction around both.
use super::{
    Bucket, ENERGY_RETENTION_MILLISECONDS, EnergyHistoryPoint, HistoryPage, HistoryUnavailable,
    PendingEnergy, RETENTION_MILLISECONDS, ResourceHistoryPoint, aggregate, cursor, no_such_time,
    payload, summary,
};
use crate::{
    metrics::{merge_label, rounded},
    persistence::Storage,
    rates::Rate,
};
use anyhow::{Context, Result, ensure};
use app_api::params::HistoryCursor;
use shelllist_daemon_core::field_name;
use std::{
    collections::{HashMap, hash_map::Entry},
    sync::LazyLock,
};
use store::{Row, Statement, Value, sql};

pub(super) fn timestamp(value: u64) -> Result<i64> {
    value
        .try_into()
        .context("history timestamp exceeds signed 64-bit milliseconds")
}

/// What is known of one application while a batch is planned.
struct Target {
    epoch: Option<String>,
    latest: Option<u64>,
}

type Key = (String, u64);

/// The statements that store some buckets, and by what one sees that they are stored.
///
/// They say what each row is afterwards, and never "add this to it". So the same
/// statements can be sent again to the same database.
pub(super) struct Plan {
    pub(super) statements: Vec<Statement>,
    /// The epoch and the last point of each application afterwards. A new epoch is random,
    /// and without a new one there is a new last point.
    targets: Vec<(String, String, u64)>,
    energy: Vec<(Key, f64)>,
}

pub(super) async fn plan(storage: &Storage, buckets: &[Bucket]) -> Result<Plan> {
    let mut targets = targets(storage, buckets).await?;
    let (mut points, mut energy) = stored(storage, buckets, &targets).await?;
    let mut statements = Vec::with_capacity(buckets.len() + targets.len());
    for bucket in buckets {
        match bucket {
            Bucket::Resources(id, point, rate) => {
                let target = targets.get_mut(id).context("a planned application")?;
                let point = (**point).clone();
                statements.extend(put_point(id, point, *rate, target, &mut points)?);
            }
            Bucket::Energy(id, point) => {
                statements.push(put_energy(id, point, &mut energy)?);
            }
        }
    }
    let targets: Vec<_> = targets
        .into_iter()
        .filter_map(|(id, target)| Some((id, target.epoch?, target.latest?)))
        .collect();
    for (id, epoch, latest) in &targets {
        statements.push(sql!(
            "INSERT INTO apphistory__cursor_epochs(target_id,epoch,last_ms) VALUES (?1,?2,?3) \
             ON CONFLICT(target_id) DO UPDATE SET epoch=excluded.epoch, last_ms=excluded.last_ms",
            id.as_str(),
            epoch.as_str(),
            timestamp(*latest)?,
        ));
    }
    let energy = energy.into_iter();
    let energy = energy.map(|(key, point)| (key, point.energy_mwh)).collect();
    Ok(Plan {
        statements,
        targets,
        energy,
    })
}

/// Whether the database holds what this plan leaves behind. A write with an unknown outcome
/// may have been stored, and then its buckets must not be added once more.
pub(super) async fn is_stored(storage: &Storage, plan: &Plan) -> Result<bool> {
    let mut wanted = Vec::with_capacity(plan.targets.len() + plan.energy.len());
    for (id, epoch, latest) in &plan.targets {
        wanted.push(sql!(
            "SELECT 1 FROM apphistory__cursor_epochs WHERE target_id=?1 AND epoch=?2 AND last_ms=?3",
            id.as_str(),
            epoch.as_str(),
            timestamp(*latest)?,
        ));
    }
    for ((id, time), energy) in &plan.energy {
        wanted.push(sql!(
            "SELECT 1 FROM apphistory__energy_points \
             WHERE target_id=?1 AND timestamp_ms=?2 AND energy_mwh=?3",
            id.as_str(),
            timestamp(*time)?,
            *energy,
        ));
    }
    let found = read(storage, wanted).await?;
    Ok(found.iter().all(|rows| !rows.is_empty()))
}

async fn targets(storage: &Storage, buckets: &[Bucket]) -> Result<HashMap<String, Target>> {
    let mut ids: Vec<&String> = buckets
        .iter()
        .filter_map(|bucket| match bucket {
            Bucket::Resources(id, ..) => Some(id),
            Bucket::Energy(..) => None,
        })
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let wanted = ids
        .iter()
        .map(|id| {
            sql!(
                "SELECT epoch,last_ms FROM apphistory__cursor_epochs WHERE target_id=?1",
                id.as_str()
            )
        })
        .collect();
    let found = read(storage, wanted).await?;
    Ok(ids
        .into_iter()
        .zip(found)
        .map(|(id, rows)| {
            let row = rows.first();
            let target = Target {
                epoch: row.and_then(|row| row.text(0)).map(str::to_owned),
                latest: row.and_then(|row| row.integer(1)).map(i64::cast_unsigned),
            };
            (id.clone(), target)
        })
        .collect())
}

fn begins(point: &ResourceHistoryPoint) -> u64 {
    point.timestamp_ms.saturating_sub(point.duration_ms)
}

/// Where a point ends that is the piece of this one's bucket before it, if there is one.
fn piece_before(point: &ResourceHistoryPoint, rate: Rate) -> Option<u64> {
    let end = begins(point);
    let inside = !end.is_multiple_of(rate.point_ms());
    (inside && aggregate::in_one_bucket(end, point.timestamp_ms, rate)).then_some(end)
}

/// Every stored row that these buckets change. An ordinary pass only adds points, and
/// then this reads nothing but the energy of the minute.
async fn stored(
    storage: &Storage,
    buckets: &[Bucket],
    targets: &HashMap<String, Target>,
) -> Result<(
    HashMap<Key, ResourceHistoryPoint>,
    HashMap<Key, EnergyHistoryPoint>,
)> {
    let mut keys = Vec::new();
    let mut wanted = Vec::new();
    for bucket in buckets {
        match bucket {
            Bucket::Resources(id, point, rate) => {
                let latest = targets.get(id).and_then(|target| target.latest);
                let times = [Some(point.timestamp_ms), piece_before(point, *rate)];
                for time in times.into_iter().flatten() {
                    if latest.is_some_and(|latest| time <= latest) {
                        keys.push((id.clone(), time));
                        wanted.push(sql!(
                            "SELECT payload,timestamp_ms,start_ms FROM apphistory__resource_points \
                             WHERE target_id=?1 AND timestamp_ms=?2",
                            id.as_str(),
                            timestamp(time)?,
                        ));
                    }
                }
            }
            Bucket::Energy(id, point) => {
                keys.push((id.clone(), point.timestamp_ms));
                wanted.push(sql!(
                    "SELECT energy_mwh,energy_source,energy_confidence FROM apphistory__energy_points \
                     WHERE target_id=?1 AND timestamp_ms=?2",
                    id.as_str(),
                    timestamp(point.timestamp_ms)?,
                ));
            }
        }
    }
    let (mut points, mut energy) = (HashMap::new(), HashMap::new());
    for (key, rows) in keys.into_iter().zip(read(storage, wanted).await?) {
        match rows.first() {
            Some(row) if row.text(0).is_some() => {
                // One that cannot be read is replaced by what is known now.
                match decode_point(row) {
                    Ok(point) => drop(points.insert(key, point)),
                    Err(error) => tracing::error!(%error, id = key.0, "a stored point is lost"),
                }
            }
            Some(row) => {
                let point = EnergyHistoryPoint {
                    timestamp_ms: key.1,
                    energy_mwh: row.real(0).unwrap_or_default(),
                    energy_source: row.text(1).unwrap_or_default().into(),
                    energy_confidence: row.text(2).unwrap_or_default().into(),
                };
                energy.insert(key, point);
            }
            None => {}
        }
    }
    Ok((points, energy))
}

fn put_point(
    id: &str,
    mut point: ResourceHistoryPoint,
    rate: Rate,
    target: &mut Target,
    known: &mut HashMap<Key, ResourceHistoryPoint>,
) -> Result<Vec<Statement>> {
    let mut statements = Vec::with_capacity(1);
    let mut rewrite = target
        .latest
        .is_some_and(|latest| point.timestamp_ms <= latest);
    // One that began before this bucket was kept at the other rate, and stays as it is.
    let same_bucket = |before: &ResourceHistoryPoint| {
        aggregate::in_one_bucket(begins(before), point.timestamp_ms, rate)
    };
    let before = piece_before(&point, rate).map(|end| (id.to_owned(), end));
    let before = before.filter(|key| known.get(key).is_some_and(same_bucket));
    if let Some(before) = before.and_then(|key| known.remove(&key)) {
        statements.push(sql!(
            "DELETE FROM apphistory__resource_points WHERE target_id=?1 AND timestamp_ms=?2",
            id,
            timestamp(before.timestamp_ms)?,
        ));
        point = aggregate::PendingPoint::merge_finished(&before, point);
        rewrite = true;
    }
    let key = (id.to_owned(), point.timestamp_ms);
    if let Some(same) = known.get(&key) {
        point = aggregate::PendingPoint::merge_finished(same, point);
    }
    point.resources.metric_availability = crate::model::MetricAvailability::empty();
    statements.push(upsert(id, &point)?);
    // Rewriting retained points invalidates outstanding cursors.
    if rewrite || target.epoch.is_none() {
        target.epoch = Some(cursor::new_epoch());
    }
    target.latest = target.latest.max(Some(point.timestamp_ms));
    known.insert(key, point);
    Ok(statements)
}

fn upsert(id: &str, point: &ResourceHistoryPoint) -> Result<Statement> {
    // This shape depends only on the fixed schema, never on row values.
    static UPSERT: LazyLock<String> = LazyLock::new(|| {
        let names = summary::sql_column_names();
        let columns = names.join(",");
        let placeholders = vec!["?"; 5 + names.len()].join(",");
        let updates = ["start_ms", "payload", "energy_confidence"]
            .into_iter()
            .chain(names.iter().map(String::as_str))
            .map(|name| format!("{name}=excluded.{name}"))
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "INSERT INTO apphistory__resource_points(target_id,timestamp_ms,start_ms,payload,energy_confidence,{columns}) \
             VALUES ({placeholders}) ON CONFLICT(target_id,timestamp_ms) DO UPDATE SET {updates}"
        )
    });
    let start = point.timestamp_ms.saturating_sub(point.duration_ms);
    let mut values = vec![
        Value::from(id),
        Value::from(timestamp(point.timestamp_ms)?),
        Value::from(timestamp(start)?),
        Value::from(payload::encode(point)?),
    ];
    values.extend(summary::sql_values(point));
    Ok(Statement::new(UPSERT.as_str(), values))
}

/// The energy of a minute with this piece added. Labels keep the known value; distinct
/// known values become "mixed".
fn put_energy(
    id: &str,
    point: &EnergyHistoryPoint,
    known: &mut HashMap<Key, EnergyHistoryPoint>,
) -> Result<Statement> {
    ensure!(
        point.energy_mwh.is_finite() && point.energy_mwh >= 0.0,
        "invalid energy history value"
    );
    let total = match known.entry((id.to_owned(), point.timestamp_ms)) {
        Entry::Vacant(entry) => entry.insert(point.clone()),
        Entry::Occupied(entry) => {
            let total = entry.into_mut();
            total.energy_mwh = rounded(total.energy_mwh + point.energy_mwh, 4);
            for (label, next) in [
                (&mut total.energy_source, &point.energy_source),
                (&mut total.energy_confidence, &point.energy_confidence),
            ] {
                if label == "unavailable" {
                    label.clone_from(next);
                } else {
                    merge_label(label, next);
                }
            }
            total
        }
    };
    Ok(sql!(
        "INSERT INTO apphistory__energy_points(target_id,timestamp_ms,energy_mwh,energy_source,energy_confidence) \
         VALUES (?1,?2,?3,?4,?5) ON CONFLICT(target_id,timestamp_ms) DO UPDATE SET \
         energy_mwh=excluded.energy_mwh, energy_source=excluded.energy_source, energy_confidence=excluded.energy_confidence",
        id,
        timestamp(point.timestamp_ms)?,
        total.energy_mwh,
        total.energy_source.as_str(),
        total.energy_confidence.as_str(),
    ))
}

async fn read(storage: &Storage, statements: Vec<Statement>) -> Result<Vec<Vec<Row>>> {
    if statements.is_empty() {
        return Ok(Vec::new());
    }
    storage
        .read(statements)
        .await
        .map_err(super::unavailable_for_reading)
}

/// What a page is asked for with; the window is not decided yet.
pub(super) struct Window<'a> {
    pub(super) id: &'a str,
    pub(super) since: Option<u64>,
    pub(super) until: Option<u64>,
    pub(super) cursor: Option<&'a HistoryCursor>,
    pub(super) limit: usize,
    pub(super) now: u64,
}

pub(super) async fn query_window(storage: &Storage, window: Window<'_>) -> Result<HistoryPage> {
    let Window {
        id,
        since,
        until,
        cursor,
        limit,
        now,
    } = window;
    if let Some(cursor) = cursor {
        cursor::of_target(cursor, id)?;
    }
    let cutoff = now.saturating_sub(RETENTION_MILLISECONDS);
    let lower = since.unwrap_or(0).max(cutoff);
    // Bounds and summaries are independent of the page/cursor.
    let upper = until.unwrap_or(i64::MAX as u64);
    let epoch_now = sql!(
        "SELECT epoch FROM apphistory__cursor_epochs WHERE target_id=?1 AND last_ms>=?2",
        id,
        timestamp(cutoff)?
    );
    let epoch_of = |rows: Option<&Vec<Row>>| {
        let row = rows.and_then(|rows| rows.first());
        row.and_then(|row| row.text(0))
            .unwrap_or_default()
            .to_owned()
    };
    let first = read(
        storage,
        vec![
            epoch_now.clone(),
            extent(id, "start_ms", "", lower, upper)?,
            extent(id, "timestamp_ms", " DESC", lower, upper)?,
            sql!(
                "SELECT 1 FROM apphistory__resource_points WHERE target_id=?1 AND timestamp_ms=?2",
                id,
                cursor.map_or(Ok(-1), |cursor| timestamp(cursor.after_ms)
                    .map_err(|_| no_such_time(field_name!("cursor"))))?,
            ),
        ],
    )
    .await?;
    let epoch = epoch_of(first.first());
    if let Some(cursor) = cursor {
        cursor::check(
            cursor,
            &epoch,
            cutoff,
            first.get(3).is_some_and(|rows| !rows.is_empty()),
        )?;
    }
    let bound = |index: usize| {
        let row = first.get(index).and_then(|rows| rows.first());
        row.and_then(|row| row.integer(0)).map(i64::cast_unsigned)
    };
    let end = until.unwrap_or_else(|| now.max(bound(2).unwrap_or(0)));
    let start = since.unwrap_or_else(|| bound(1).unwrap_or(end));
    let after = cursor.map(|cursor| cursor.after_ms);
    // Use a range constraint rather than an OR around the cursor so the
    // composite index can seek directly, including deep pagination.
    let page_lower = lower.max(after.map_or(0, |after| after.saturating_add(1)));
    let mut second = read(
        storage,
        vec![
            epoch_now,
            summary::statement(id, lower, start, end)?,
            page_statement(id, page_lower, upper, limit)?,
        ],
    )
    .await?;
    // The database can have been replaced between the two reads, and nothing else can
    // have changed it.
    ensure!(
        epoch_of(second.first()) == epoch,
        HistoryUnavailable("the database was replaced during this request".into())
    );
    let rows = second.pop().unwrap_or_default();
    let summarized = second.pop().unwrap_or_default();
    let mut page = HistoryPage {
        points: Vec::with_capacity(rows.len().min(limit)),
        summary: summary::from_row(
            summarized.first().context("missing history summary")?,
            start,
            end,
            &epoch,
        )?,
        has_more: rows.len() > limit,
        next_cursor: cursor.cloned(),
    };
    for row in rows.iter().take(limit) {
        page.points.push(summary::normalize(decode_point(row)?));
    }
    if let Some(point) = page.points.last() {
        page.next_cursor = Some(HistoryCursor {
            target_id: id.to_owned(),
            after_ms: point.timestamp_ms,
            epoch,
        });
    }
    Ok(page)
}

/// One end of the stored points that touch the window. The primary key seeks by target
/// and endpoint; no other application's rows decode.
fn extent(id: &str, column: &str, order: &str, lower: u64, upper: u64) -> Result<Statement> {
    Ok(sql!(
        format!(
            "SELECT {column} FROM apphistory__resource_points WHERE target_id=?1 AND timestamp_ms>=?2 \
             AND (timestamp_ms<=?3 OR start_ms<?3) ORDER BY timestamp_ms{order} LIMIT 1"
        ),
        id,
        timestamp(lower)?,
        timestamp(upper)?,
    ))
}

pub(super) fn page_statement(id: &str, lower: u64, upper: u64, limit: usize) -> Result<Statement> {
    Ok(sql!(
        "SELECT payload,timestamp_ms,start_ms FROM apphistory__resource_points \
         WHERE target_id=?1 AND timestamp_ms>=?2 AND timestamp_ms<=?3 ORDER BY timestamp_ms LIMIT ?4",
        id,
        timestamp(lower)?,
        timestamp(upper)?,
        (limit + 1) as i64,
    ))
}

pub(super) async fn energy_totals(
    storage: &Storage,
    since: u64,
    until: u64,
    now: u64,
) -> Result<HashMap<String, PendingEnergy>> {
    static SQL: LazyLock<String> = LazyLock::new(|| {
        let label = |column: &str| {
            format!(
                "CASE COUNT(DISTINCT CASE WHEN {column} NOT IN ('','unavailable') THEN {column} END) WHEN 0 THEN '' WHEN 1 THEN MIN(CASE WHEN {column} NOT IN ('','unavailable') THEN {column} END) ELSE 'mixed' END"
            )
        };
        format!(
            "SELECT target_id,SUM(energy_mwh),{},{} FROM apphistory__energy_points \
             WHERE timestamp_ms>=?1 AND timestamp_ms<=?2 GROUP BY target_id",
            label("energy_source"),
            label("energy_confidence")
        )
    });
    let oldest = since.max(now.saturating_sub(ENERGY_RETENTION_MILLISECONDS));
    let statement = sql!(SQL.as_str(), timestamp(oldest)?, timestamp(until)?);
    let rows = read(storage, vec![statement]).await?.pop();
    let text = |row: &Row, index| row.text(index).unwrap_or_default().to_owned();
    Ok(rows
        .unwrap_or_default()
        .iter()
        .map(|row| {
            let total = PendingEnergy {
                energy_mwh: row.real(1).unwrap_or_default(),
                energy_source: text(row, 2),
                energy_confidence: text(row, 3),
                ..Default::default()
            };
            (text(row, 0), total)
        })
        .collect())
}

pub(super) fn decode_point(row: &Row) -> Result<ResourceHistoryPoint> {
    let point = payload::decode(row.text(0).unwrap_or_default())
        .context("invalid resource history row; database was not reset")?;
    ensure!(
        Some(timestamp(point.timestamp_ms)?) == row.integer(1)
            && Some(timestamp(
                point.timestamp_ms.saturating_sub(point.duration_ms)
            )?) == row.integer(2),
        "resource history payload disagrees with its indexed interval; database was not reset"
    );
    Ok(point)
}
