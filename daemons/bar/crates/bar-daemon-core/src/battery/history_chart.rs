//! Observed-time windowing and measurement validity belong to the battery domain.
//! The shell paints these segments and hit-tests them; it never decides which readings exist.
use crate::model::{BatteryHistoryPoint, BatteryHistoryState};
use bar_api::power::battery::{Break, Chart, Point, Series};

fn observed(point: &BatteryHistoryPoint) -> bool {
    point.timestamp_ms > 0
}
fn metric(point: &BatteryHistoryPoint, power: bool) -> Option<f64> {
    let value = if power {
        point.power_watts
    } else {
        f64::from(point.percentage)
    };
    if !observed(point) || !value.is_finite() || value < 0.0 {
        return None;
    }
    if power {
        if point.power_valid == Some(false) || (point.power_valid != Some(true) && value == 0.0) {
            return None;
        }
    } else if value > 100.0 {
        return None;
    }
    Some(value)
}
fn chart_point(
    point: &BatteryHistoryPoint,
    first: u64,
    duration: u64,
    power: bool,
) -> Option<Point> {
    let value = metric(point, power)?;
    Some(Point {
        x: if duration > 0 {
            (point.active_time_ms - first) as f64 / duration as f64
        } else {
            0.5
        },
        value,
        timestamp_ms: point.timestamp_ms,
        charging: point.charging,
        label: if power {
            crate::presentation::measurement(value, " W")?
        } else {
            format!("{value:.0}%")
        },
    })
}
fn series(points: &[&BatteryHistoryPoint], power: bool) -> Series {
    let first = points.iter().map(|p| p.active_time_ms).min().unwrap_or(0);
    let last = points
        .iter()
        .map(|p| p.active_time_ms)
        .max()
        .unwrap_or(first);
    let duration = last.saturating_sub(first);
    let mut result = Series {
        segments: vec![],
        breaks: vec![],
        maximum: if power { 1.0 } else { 100.0 },
        axis_maximum: 0.0,
        tick_labels: vec![],
        active_duration_ms: duration,
        duration_label: crate::presentation::estimate(duration as f64 / 1000.0),
        has_active_timeline: !points.is_empty(),
    };
    let mut previous: Option<&BatteryHistoryPoint> = None;
    for point in points {
        let Some(next) = chart_point(point, first, duration, power) else {
            previous = None;
            continue;
        };
        let continuous = previous.is_some_and(|old| {
            point.continuous
                && point.active_time_ms > old.active_time_ms
                && point.timestamp_ms > old.timestamp_ms
        });
        push(&mut result, next, continuous, previous.is_some());
        previous = Some(point);
    }
    result.axis_maximum = if power {
        (result.maximum / 10.0).ceil().max(1.0) * 10.0
    } else {
        100.0
    };
    result.tick_labels = vec![
        format!("+{:.0}", result.axis_maximum),
        "0".into(),
        format!("−{:.0}", result.axis_maximum),
    ];
    result
}

fn push(series: &mut Series, next: Point, continuous: bool, previous_valid: bool) {
    series.maximum = series.maximum.max(next.value);
    let last = series.segments.last_mut();
    if continuous && let Some(segment) = last {
        segment.push(next);
        return;
    }
    if previous_valid && let Some(from) = last.and_then(|segment| segment.last()) {
        series.breaks.push(Break {
            from: from.clone(),
            to: next.clone(),
        });
    }
    series.segments.push(vec![next]);
}

pub(crate) fn project(history: &BatteryHistoryState, hours: u16) -> Chart {
    let mut points: Vec<_> = history
        .points
        .iter()
        .filter(|point| observed(point))
        .collect();
    if let Some(current) = history
        .current_point
        .as_ref()
        .filter(|point| observed(point))
        && points
            .last()
            .is_none_or(|last| current.timestamp_ms > last.timestamp_ms)
    {
        points.push(current);
    }
    let last = points
        .iter()
        .map(|point| point.active_time_ms)
        .max()
        .unwrap_or(0);
    let cutoff = last.saturating_sub(u64::from(hours) * 3_600_000);
    points.retain(|point| point.active_time_ms >= cutoff);
    Chart {
        percentage: series(&points, false),
        power: series(&points, true),
    }
}

#[cfg(test)]
mod tests {
    use super::{metric, project};
    use crate::model::{BatteryHistoryPoint, BatteryHistoryState};
    fn point(
        active: u64,
        wall: u64,
        continuous: bool,
        power: f64,
        valid: Option<bool>,
    ) -> BatteryHistoryPoint {
        BatteryHistoryPoint {
            active_time_ms: active,
            timestamp_ms: wall,
            continuous,
            power_watts: power,
            power_valid: valid,
            percentage: 50,
            ..Default::default()
        }
    }
    #[test]
    fn gaps_zero_and_missing_readings_are_distinct() {
        let history = BatteryHistoryState {
            points: vec![
                point(0, 1, false, 0.0, Some(true)),
                point(10, 11, true, 2.0, None),
                point(20, 100, false, 0.0, Some(false)),
                point(30, 110, true, 3.0, Some(true)),
            ],
            ..Default::default()
        };
        let chart = project(&history, 6);
        for (series, lengths, breaks) in [(&chart.percentage, [2, 2], 1), (&chart.power, [2, 1], 0)]
        {
            assert_eq!(
                series.segments.iter().map(Vec::len).collect::<Vec<_>>(),
                lengths
            );
            assert_eq!(
                series.breaks.len(),
                breaks,
                "missing readings must not be interpolated"
            );
        }
        assert_eq!(chart.power.segments[0][0].value, 0.0);
        assert_eq!(chart.percentage.active_duration_ms, 30);
        assert_eq!(chart.power.segments[0][0].label, "0.0 W");
        assert_eq!(chart.power.axis_maximum, 10.0);
        for (watts, valid, expected) in [
            (0.0, None, None),
            (2.0, Some(false), None),
            (-1.0, Some(true), None),
            (f64::NAN, Some(true), None),
            (f64::INFINITY, Some(true), None),
            (12.25, None, Some(12.25)),
        ] {
            assert_eq!(metric(&point(0, 1, false, watts, valid), true), expected);
        }
        let mut invalid = point(0, 0, false, 2.0, None);
        assert_eq!(metric(&invalid, false), None);
        invalid.timestamp_ms = 1;
        invalid.percentage = 101;
        assert_eq!(metric(&invalid, false), None);
    }
    #[test]
    fn windows_use_active_time_and_do_not_append_stale_live_samples() {
        let mut history = BatteryHistoryState {
            points: vec![
                point(0, 1, false, 1.0, None),
                point(7 * 3_600_000, 10_000_000, true, 2.0, None),
            ],
            current_point: Some(point(8 * 3_600_000, 10_000_001, true, 3.0, None)),
            ..Default::default()
        };
        let chart = project(&history, 6);
        assert_eq!(chart.power.active_duration_ms, 3_600_000);
        assert_eq!(chart.power.segments[0].len(), 2);
        history.current_point = Some(point(9 * 3_600_000, 9_000_000, true, 3.0, None));
        let chart = project(&history, 6);
        assert_eq!(chart.power.segments[0].len(), 1);
        assert_eq!(chart.power.segments[0][0].x, 0.5);
        history.points.clear();
        history.current_point = None;
        assert!(!project(&history, 6).percentage.has_active_timeline);
    }
}
