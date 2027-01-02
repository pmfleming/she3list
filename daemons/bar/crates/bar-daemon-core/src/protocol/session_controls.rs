//! Media, brightness and update-refresh v1 contracts. Effects remain in their domains.
use super::Refusal;
use crate::model::UpdateState;
use bar_api::status::{
    brightness::BrightnessState,
    media::{MediaState, Operation},
};
use serde::Serialize;
use serde_json::Value;

#[derive(Serialize)]
#[serde(untagged)]
enum Reply<'a> {
    Updates { updates: &'a UpdateState },
}
#[derive(Clone, Copy)]
pub(crate) enum ErrorCode {
    Updates,
}
impl ErrorCode {
    pub(crate) fn reply(self, message: impl Into<String>) -> Value {
        super::error(
            match self {
                Self::Updates => "update-refresh-failed",
            },
            message,
        )
    }
}
pub(crate) fn preference(
    operation: &str,
    result: anyhow::Result<MediaState>,
) -> Result<Operation, Refusal> {
    let media = result.map_err(media_failed)?;
    Ok(Operation {
        operation: operation.into(),
        player_id: media.active_player.clone(),
        offset_seconds: None,
        media: Some(media),
    })
}
pub(crate) fn playback(
    operation: &str,
    offset_seconds: Option<i64>,
    result: anyhow::Result<String>,
) -> Result<Operation, Refusal> {
    Ok(Operation {
        operation: operation.into(),
        player_id: Some(result.map_err(media_failed)?),
        offset_seconds,
        media: None,
    })
}
fn media_failed(error: anyhow::Error) -> Refusal {
    Refusal::new(
        bar_api::replies::ErrorCode::MediaOperationFailed,
        error.to_string(),
    )
}
/// Has the whole chain of causes in its message; the others here have the first only.
pub(crate) fn brightness(
    result: anyhow::Result<BrightnessState>,
) -> Result<BrightnessState, Refusal> {
    result.map_err(|error| {
        Refusal::new(
            bar_api::replies::ErrorCode::BrightnessOperationFailed,
            format!("{error:#}"),
        )
    })
}

pub(crate) fn updates(result: anyhow::Result<UpdateState>) -> Value {
    match result {
        Ok(state) => super::serialized_success(Reply::Updates { updates: &state }),
        Err(error) => ErrorCode::Updates.reply(error.to_string()),
    }
}
