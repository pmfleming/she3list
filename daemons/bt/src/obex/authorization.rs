//! Cancellation-safe ownership of authorization prompts and destination files.
use super::IncomingBroker;
use bt_api::requests::{File, FileState};
use std::path::PathBuf;

pub(super) struct Destination {
    pub path: PathBuf,
    pub accepted: bool,
}

impl Drop for Destination {
    fn drop(&mut self) {
        if !self.accepted {
            super::remove_reservation(&self.path);
        }
    }
}

pub(super) struct Prompt<'a> {
    pub broker: &'a IncomingBroker,
    pub file: File,
}

impl Drop for Prompt<'_> {
    fn drop(&mut self) {
        let pending = self
            .broker
            .pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.file.request_id);
        if pending.is_some() {
            self.broker.files.put(File {
                state: FileState::Cancelled,
                ..self.file.clone()
            });
        }
    }
}
