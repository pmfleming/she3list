//! Where a caller goes on reading a history.
use super::invalid;
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

const VERSION: u8 = 3;

#[derive(Debug, Serialize, Deserialize)]
struct Cursor<'a> {
    version: u8,
    #[serde(borrow)]
    target_id: Cow<'a, str>,
    after_timestamp_ms: u64,
    #[serde(borrow)]
    epoch: Cow<'a, str>,
}

/// The point a cursor names, not compared with the stored ones yet.
pub(super) struct After {
    pub(super) timestamp_ms: u64,
    epoch: String,
}

pub(super) fn new_epoch() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub(super) fn write(target_id: &str, timestamp_ms: u64, epoch: &str) -> Result<String> {
    Ok(URL_SAFE_NO_PAD.encode(serde_json::to_vec(&Cursor {
        version: VERSION,
        target_id: target_id.into(),
        after_timestamp_ms: timestamp_ms,
        epoch: epoch.into(),
    })?))
}

pub(super) fn read(value: &str, target_id: &str) -> Result<After> {
    decode(value, target_id).map_err(invalid)
}

fn decode(value: &str, target_id: &str) -> Result<After> {
    let bytes = URL_SAFE_NO_PAD
        .decode(value)
        .context("history cursor is not valid base64url")?;
    let cursor: Cursor<'_> =
        serde_json::from_slice(&bytes).context("history cursor is not valid JSON")?;
    ensure!(
        cursor.version == VERSION,
        "history cursor version is unsupported"
    );
    ensure!(
        cursor.target_id == target_id,
        "history cursor belongs to another target"
    );
    Ok(After {
        timestamp_ms: cursor.after_timestamp_ms,
        epoch: cursor.epoch.into_owned(),
    })
}

impl After {
    /// Whether it still names a point that is kept, among points that were not changed.
    pub(super) fn check(&self, epoch: &str, cutoff: u64, stored: bool) -> Result<()> {
        if self.epoch != epoch {
            return Err(invalid(
                "history changed or expired; restart pagination without a cursor",
            ));
        }
        if self.timestamp_ms < cutoff || !stored {
            return Err(invalid(
                "history cursor expired; restart pagination without a cursor",
            ));
        }
        Ok(())
    }
}
