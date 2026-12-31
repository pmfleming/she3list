//! `bar-daemon`: media, and what else belongs to the status bar itself.
use serde::Serialize;
use serde_json::json;

pub mod media;

use crate::stream;
use media::{MediaRequest, Operation};

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Reply {
    Media(Operation),
}

shelllist_daemon_core::declare_api! {
    reply: Reply;
    MediaOperation {
        name: "media.operation", params: MediaRequest, result: Operation, handler: media_operation,
        reply: Reply::Media, response_key: "", stream: stream::MEDIA,
        example: MediaRequest { operation: media::operation::PLAY_PAUSE.into(), player_id: None, offset_seconds: None, mode: None },
        registry: json!({
            "params": { "operation": "play-pause", "player_id": null, "offset_seconds": null, "mode": null },
            "result": "operation",
        }),
    }
}
