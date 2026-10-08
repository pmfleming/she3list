//! Offline transport fixture shared by native tests and subprocess effects.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Mutex};
#[derive(Default, Serialize, Deserialize)]
pub struct Metadata {
    pub responses: BTreeMap<String, Vec<u8>>,
    #[serde(skip)]
    pub requests: Mutex<Vec<String>>,
}
impl update_worker::vendor::discovery::Metadata for Metadata {
    async fn get(&self, url: &str) -> Result<Vec<u8>> {
        self.requests.lock().unwrap().push(url.into());
        self.responses
            .get(url)
            .cloned()
            .with_context(|| format!("offline or unexpected metadata URL: {url}"))
    }
}
