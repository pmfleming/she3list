//! Update-only publication state, independent of the desktop aggregator.
use crate::model::UpdateState;
use std::sync::Arc;
use tokio::sync::{RwLock, broadcast};

#[derive(Clone, Debug)]
pub struct Event {
    pub data: serde_json::Value,
}
pub type DomainReceivers = broadcast::Receiver<Event>;

#[derive(Clone)]
pub struct StateStore {
    value: Arc<RwLock<Option<UpdateState>>>,
    events: broadcast::Sender<Event>,
}
impl Default for StateStore {
    fn default() -> Self {
        Self {
            value: Arc::new(RwLock::new(None)),
            events: broadcast::channel(64).0,
        }
    }
}
impl StateStore {
    pub fn subscribe(&self) -> DomainReceivers {
        self.events.subscribe()
    }
    pub async fn snapshot(&self) -> UpdateState {
        self.value.read().await.clone().unwrap_or_default()
    }
    pub async fn update_updates(&self, value: UpdateState) {
        let mut current = self.value.write().await;
        if current.as_ref() != Some(&value) {
            *current = Some(value.clone());
            let _ = self.events.send(Event {
                data: serde_json::json!(value),
            });
        }
    }
    pub async fn invalidate_update_history(&self) {
        let _ = self.events.send(Event {
            data: serde_json::json!(self.snapshot().await),
        });
    }
}
