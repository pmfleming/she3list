//! Where a caller goes on reading a history.
use super::cursor_over;
use anyhow::{Result, ensure};
use app_api::{params::HistoryCursor, refusals::NoHistory};
use shelllist_daemon_core::{
    field_name,
    socket::{Refused, Rule},
};
use shelllist_daemon_tokio::frames::refuse;

pub(super) fn new_epoch() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Whether it is one of this application's. Whether it still holds, [`check`] says.
pub(super) fn of_target(cursor: &HistoryCursor, target_id: &str) -> Result<()> {
    let wrong = || {
        let rule = Rule::Against {
            other: field_name!("target_id"),
        };
        let field = field_name!("cursor");
        refuse(
            Refused::<NoHistory>::Invalid { field, rule },
            "history cursor belongs to another target",
        )
    };
    ensure!(cursor.target_id == target_id, wrong());
    Ok(())
}

/// Whether it still names a point that is kept, among points that were not changed.
pub(super) fn check(cursor: &HistoryCursor, epoch: &str, cutoff: u64, stored: bool) -> Result<()> {
    ensure!(
        cursor.epoch == epoch,
        cursor_over("history changed or expired; restart pagination without a cursor")
    );
    ensure!(
        cursor.after_ms >= cutoff && stored,
        cursor_over("history cursor expired; restart pagination without a cursor")
    );
    Ok(())
}
