//! How a run ended reaches the notification daemon of the bar once, over its socket, also when
//! that one comes later and when this daemon is started again.
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result, ensure};
use bar_api::notifications::{NotificationDaemon, NotifyUpdate, UpdateNotice};
use shelllist_daemon_core::{
    api::{Call as _, Daemon as _},
    socket::{Body, Opening},
};
use shelllist_daemon_tokio::frames::{
    Asker, Caller, FrameLimits, FrameListener, FrameService, ServedMethod, ServedStream, Watched,
};
use update_api::runs::Phase;

use super::support::{Place, Session, until};

/// Shows each key once. A daemon that ends before it has written down what it has told says it
/// again.
#[derive(Default)]
struct Bar(Mutex<Vec<UpdateNotice>>);

impl Bar {
    fn shown(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

impl FrameService for Bar {
    const OPENING: Opening = NotificationDaemon::OPENING;

    fn method(&self, method: u16) -> Option<ServedMethod> {
        (method == NotifyUpdate::NUMBER).then(|| ServedMethod::new(NotifyUpdate::NAME, None, None))
    }
    fn stream(&self, _: u16) -> Option<ServedStream> {
        None
    }
    async fn call(&self, _: Asker, _: u16, parameters: Body) -> Body {
        let notice = NotifyUpdate::read_params(&parameters).unwrap();
        let mut shown = self.0.lock().unwrap();
        if shown.iter().all(|it| it.key != notice.key) {
            shown.push(notice);
        }
        NotifyUpdate::write_answer(&Ok(())).unwrap()
    }
    async fn watch(&self, _: &Caller, _: u16, _: &Body) -> Result<Watched, Body> {
        unreachable!()
    }
    async fn gone(&self, _: &Caller) {}
}

#[tokio::test]
async fn an_outcome_is_told_once_and_waits_for_the_bar() -> Result<()> {
    let place = Place::new()?;
    let database = place.path("told/notifications.sqlite3");
    std::fs::create_dir(database.parent().context("no folder")?)?;
    let environment = |command: &mut tokio::process::Command| {
        command
            .env("BAR_DAEMON_NOTIFICATION_DATABASE", &database)
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("BAR_DAEMON_UPDATE_DESKTOP");
    };
    let failed = place.run(Phase::Building, 1)?;
    let mut session = Session::start_with(place, environment).await?;
    // It has tried by now, and nobody was there.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let socket = session.place.socket();
    let folder = socket.parent().context("no folder")?;
    let listener = FrameListener::bind(folder, NotificationDaemon::SOCKET).await?;
    let bar = Arc::new(Bar::default());
    let never = std::future::pending();
    let serving = tokio::spawn(listener.serve(Arc::clone(&bar), FrameLimits::default(), never));
    until("the notification", || bar.shown() == 1).await?;
    session.shutdown().await?;
    {
        let shown = bar.0.lock().unwrap();
        assert_eq!(shown[0].key, format!("updates:run:{failed}"));
        // One that stands for everything that was missed opens no single run.
        assert_eq!(shown[0].run_id, None);
        ensure!(shown[0].notification.summary == "Recent updates to review");
    }
    let mut session = Session::start_with(session.place, environment).await?;
    let failed = session.place.run(Phase::Building, 2)?;
    until("the next one", || bar.shown() == 2).await?;
    let key = bar.0.lock().unwrap()[1].key.clone();
    assert_eq!(key, format!("updates:run:{failed}"));
    session.shutdown().await?;
    serving.abort();
    Ok(())
}
