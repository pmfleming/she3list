//! How a run ended reaches the daemon of the bar once, over a private bus, also when this
//! daemon is started again.
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result};
use update_api::runs::Phase;

use super::support::{PATIENCE, Place, Session, private_bus, until};

type Told = Arc<Mutex<Vec<(String, String, String)>>>;
struct Bar(Told);

#[zbus::interface(name = "org.laufan.BarNotificationInternal1")]
impl Bar {
    fn notify_update_once(&self, key: &str, run: &str, notification: &str) {
        let mut told = self.0.lock().unwrap();
        // The bar shows each key once. A daemon that ends before it has written down what it
        // has told says it again.
        if !told.iter().any(|(it, _, _)| it == key) {
            told.push((key.into(), run.into(), notification.into()));
        }
    }
}

#[tokio::test]
async fn an_outcome_is_told_once_over_the_bus() -> Result<()> {
    let place = Place::new()?;
    let (_bus, address) = private_bus::start("dbus-daemon", place.0.path(), PATIENCE).await?;
    let told = Told::default();
    let bar = zbus::connection::Builder::address(address.as_str())
        .build()
        .await?;
    bar.object_server()
        .at("/org/laufan/BarDaemon", Bar(Arc::clone(&told)))
        .await?;
    bar.request_name("org.laufan.BarNotificationDaemon").await?;
    let database = place.path("told/notifications.sqlite3");
    std::fs::create_dir(database.parent().context("no folder")?)?;
    let environment = |command: &mut tokio::process::Command| {
        command
            .env("DBUS_SESSION_BUS_ADDRESS", &address)
            .env("BAR_DAEMON_NOTIFICATION_DATABASE", &database)
            .env_remove("BAR_DAEMON_UPDATE_DESKTOP");
    };
    let failed = place.run(Phase::Building, 1)?;
    let mut session = Session::start_with(place, environment).await?;
    until("the notification", || told.lock().unwrap().len() == 1).await?;
    session.shutdown().await?;
    {
        let told = told.lock().unwrap();
        let (key, run, notification) = &told[0];
        assert_eq!(key, &format!("updates:run:{failed}"));
        // One that stands for everything that was missed opens no single run.
        assert_eq!(run, "");
        assert!(notification.contains("Recent updates to review"));
    }
    let mut session = Session::start_with(session.place, environment).await?;
    let failed = session.place.run(Phase::Building, 2)?;
    until("the next one", || told.lock().unwrap().len() == 2).await?;
    let (key, _, _) = told.lock().unwrap()[1].clone();
    assert_eq!(key, format!("updates:run:{failed}"));
    session.shutdown().await
}
