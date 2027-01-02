//! The pages of the notification center.
use bar_api::notifications::{
    center::{CenterPage, CenterQuery, Handler},
    history::NotRead,
};
use shelllist_daemon_core::socket::Answer;
use shelllist_daemon_tokio::frames::Asker;

use super::NotificationDaemon;
use crate::activity::refusal::refused;

impl Handler for NotificationDaemon {
    type Caller = Asker;

    async fn query_center(&self, query: CenterQuery, _: Asker) -> Answer<CenterPage, NotRead> {
        self.engine()?.query_center(query).await.map_err(refused)
    }
}
