//! Outcomes of the battery domain as replies.
use super::Refusal;
use crate::battery::{helper::ThresholdWriteResult, history_chart};
use bar_api::{
    power::battery::{BatteryHistoryState, BatteryState, Changed, HistoryView, ThresholdOutcome},
    replies::ErrorCode,
};

pub(crate) fn changed(
    result: anyhow::Result<BatteryState>,
    operation: Option<(&str, ThresholdWriteResult)>,
) -> Result<Changed, Refusal> {
    let battery =
        result.map_err(|error| Refusal::new(ErrorCode::BatteryRefreshFailed, error.to_string()))?;
    Ok(Changed {
        battery,
        operation: operation.map(|(battery_id, result)| ThresholdOutcome {
            battery_id: battery_id.into(),
            start_percent: result.actual_start_percent,
            end_percent: result.actual_end_percent,
            verified: result.verified,
        }),
    })
}

pub(crate) fn history_window(history: BatteryHistoryState, hours: u16) -> HistoryView {
    let chart = history_chart::project(&history, hours);
    HistoryView {
        history,
        hours,
        chart,
    }
}
