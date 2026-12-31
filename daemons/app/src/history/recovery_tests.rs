use super::{
    ENERGY_BUCKET_MILLISECONDS, History, RETENTION_MILLISECONDS, ResourceUsage, cursor,
    now_milliseconds,
};
use crate::persistence::testing::Fixture;

fn usage(cpu: f64, energy: f64) -> ResourceUsage {
    let mut usage = ResourceUsage::default();
    usage.compute.cpu_percent = cpu;
    usage.energy.energy_mwh = energy;
    usage.energy.energy_source = "rapl".into();
    usage.energy.energy_confidence = "low".into();
    usage.measurement.coverage = 1.0;
    usage
}

#[tokio::test]
async fn indexed_windows_match_linear_selection_including_late_overlaps() -> anyhow::Result<()> {
    use crate::model::{HistoricalResourceUsage, ResourceAvailability, ResourceHistoryPoint};
    let base = now_milliseconds() + 60_000;
    let points: Vec<_> = [
        (1000, 1000),
        (2000, 500),
        (3000, 3000),
        (4000, 500),
        (5000, 5000),
    ]
    .into_iter()
    .map(|(end, duration)| ResourceHistoryPoint {
        timestamp_ms: base + end,
        duration_ms: duration,
        resources: HistoricalResourceUsage {
            availability: Some(ResourceAvailability {
                cpu: true,
                ..Default::default()
            }),
            ..Default::default()
        },
    })
    .collect();
    let fixture = Fixture::new().await;
    let mut store = History::new(fixture.storage.clone());
    store
        .insert_points("app".into(), points.iter().cloned())
        .await?;
    let rows = fixture
        .sql("SELECT epoch FROM apphistory__cursor_epochs")
        .await;
    let epoch = rows[0].text(0).unwrap();
    for (since, until, after, limit) in [
        (0, 2500, None, 1),
        (2000, 4500, Some(1000), 2),
        (2500, 2500, Some(3000), 2),
        (0, 5000, Some(5000), 1),
        (0, 5000, None, 0),
    ] {
        let cursor = after
            .map(|after| cursor::write("app", base + after, epoch))
            .transpose()?;
        let page = store
            .query_window(
                "app",
                Some(base + since),
                Some(base + until),
                cursor.as_deref(),
                limit,
            )
            .await?;
        let expected: Vec<_> = points
            .iter()
            .filter(|p| {
                p.timestamp_ms >= base + since
                    && p.timestamp_ms <= base + until
                    && after.is_none_or(|after| p.timestamp_ms > base + after)
            })
            .map(|p| p.timestamp_ms)
            .collect();
        assert_eq!(
            page.points
                .iter()
                .map(|p| p.timestamp_ms)
                .collect::<Vec<_>>(),
            expected
                .iter()
                .copied()
                .take(limit.max(1))
                .collect::<Vec<_>>()
        );
        assert_eq!(page.has_more, expected.len() > limit.max(1));
        let observed: u64 = points
            .iter()
            .filter(|p| p.timestamp_ms >= base + since)
            .map(|p| {
                p.timestamp_ms
                    .min(base + until)
                    .saturating_sub((p.timestamp_ms - p.duration_ms).max(base + since))
            })
            .sum();
        assert_eq!(
            page.summary.metrics["cpu_percent_of_machine"].observed_ms,
            observed
        );
    }
    Ok(())
}

#[test]
fn cursors_preserve_escaped_targets_and_name_one_kept_point() -> anyhow::Result<()> {
    for target in ["app", "app\"escaped\n"] {
        let text = cursor::write(target, 42, "epoch")?;
        let read = cursor::read(&text, target)?;
        assert_eq!(read.timestamp_ms, 42);
        assert!(read.check("epoch", 42, true).is_ok());
        assert!(read.check("other", 42, true).is_err());
        assert!(read.check("epoch", 43, true).is_err());
        assert!(read.check("epoch", 42, false).is_err());
    }
    Ok(())
}

#[tokio::test]
async fn cursor_lifecycle_survives_restart_but_rejects_expiry_rewrites_and_backfills()
-> anyhow::Result<()> {
    let t = now_milliseconds() / ENERGY_BUCKET_MILLISECONDS * ENERGY_BUCKET_MILLISECONDS - 120_000;
    let fixture = Fixture::new().await;
    let mut store = History::new(fixture.storage.clone());
    store
        .record(
            "app",
            t - RETENTION_MILLISECONDS + 600_000,
            1.0,
            &usage(10.0, 1.0),
        )
        .await?;
    let oldest = store.query_window("app", None, None, None, 1).await?;
    let old_cursor = oldest.next_cursor.as_deref().unwrap();
    store
        .record("app", t + 1000, 1.0, &usage(10.0, 1.0))
        .await?;
    let recent = store
        .query_window("app", None, None, Some(old_cursor), 1)
        .await?;
    assert_eq!(recent.points.len(), 1, "normal appends preserve cursors");
    assert_eq!(
        store
            .query_window("app", Some(t), Some(t + 2000), Some(old_cursor), 1)
            .await?
            .points,
        recent.points,
        "an anchor outside the requested window remains valid"
    );
    assert!(
        store
            .query_window("other-app", None, None, Some(old_cursor), 1)
            .await
            .is_err()
    );
    // As the store does with it a day later.
    fixture
        .put("DELETE FROM apphistory__resource_points WHERE timestamp_ms=(SELECT MIN(timestamp_ms) FROM apphistory__resource_points)")
        .await;
    assert!(
        store
            .query_window("app", None, None, Some(old_cursor), 1)
            .await
            .unwrap_err()
            .to_string()
            .contains("cursor expired")
    );
    let cursor = recent.next_cursor;
    let incremental = store
        .query_window("app", None, None, cursor.as_deref(), 1)
        .await?;
    assert!(incremental.points.is_empty());
    assert_eq!(incremental.next_cursor, cursor);
    store.flush(false).await?;
    drop(store);

    let fixture = Fixture::again(fixture.close().await).await;
    let mut restarted = History::new(fixture.storage.clone());
    assert!(
        restarted
            .query_window("app", None, None, Some(old_cursor), 1)
            .await
            .is_err()
    );
    assert!(
        restarted
            .query_window("app", None, None, cursor.as_deref(), 1)
            .await?
            .points
            .is_empty(),
        "normal restart preserves retained cursors"
    );
    restarted
        .record("app", t + 3000, 2.0, &usage(40.0, 2.0))
        .await?;
    restarted.flush(true).await?;
    assert!(
        restarted
            .query_window("app", None, None, cursor.as_deref(), 1)
            .await
            .is_err(),
        "rewritten buckets require an explicit resync"
    );
    let page = restarted.query_window("app", None, None, None, 1).await?;
    assert_eq!(page.points.len(), 1);
    assert!(!page.has_more);
    let point = &page.points[0];
    assert_eq!(point.duration_ms, 3000);
    assert_eq!(point.resources.sample_count, 2);
    assert_eq!(point.resources.compute.cpu_percent, 30.0);
    assert_eq!(point.resources.peaks.cpu_percent, 40.0);
    assert_eq!(point.resources.energy_mwh, 3.0);
    assert_eq!(
        restarted.energy_totals(t, now_milliseconds()).await?[0].energy_mwh,
        3.0
    );
    restarted
        .record("app", t + 6000, 1.0, &usage(20.0, 1.0))
        .await?;
    restarted.flush(true).await?;
    drop(restarted);
    let fixture = Fixture::again(fixture.close().await).await;
    let mut restarted = History::new(fixture.storage.clone());
    let gap = restarted
        .query_window("app", Some(t + 3000), Some(t + 5000), None, 10)
        .await?;
    assert_eq!(gap.summary.metrics["cpu_percent_of_machine"].observed_ms, 0);
    // The 6000 endpoint contributes 500ms to the summary but not to pagination.
    let clipped = restarted
        .query_window("app", Some(t), Some(t + 5500), None, 1)
        .await?;
    assert_eq!(clipped.points.len(), 1);
    assert!(!clipped.has_more);
    assert_eq!(
        clipped.summary.metrics["cpu_percent_of_machine"].observed_ms,
        3500
    );
    let exhausted = restarted
        .query_window(
            "app",
            Some(t),
            Some(t + 5500),
            clipped.next_cursor.as_deref(),
            1,
        )
        .await?;
    assert!(exhausted.points.is_empty());
    assert_eq!(exhausted.next_cursor, clipped.next_cursor);
    assert_eq!(exhausted.summary, clipped.summary);
    let cursor = restarted
        .query_window("app", None, None, None, 10)
        .await?
        .next_cursor;
    restarted
        .record("app", t - 30_000, 1.0, &usage(20.0, 1.0))
        .await?;
    assert!(
        restarted
            .query_window("app", None, None, cursor.as_deref(), 10)
            .await
            .is_err()
    );
    let points = restarted
        .query_window("app", None, None, None, 10)
        .await?
        .points;
    assert_eq!(points.len(), 3);
    assert!(
        points
            .windows(2)
            .all(|pair| pair[0].timestamp_ms < pair[1].timestamp_ms)
    );
    Ok(())
}
