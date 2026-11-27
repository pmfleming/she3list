use std::collections::HashMap;
use std::sync::Arc;

use futures::StreamExt;
use tokio::time::{Duration, Instant};
use zbus::{OwnedObjectPath, OwnedVariant, Variant};

use super::{Pixmaps, TOKEN_GRACE, TOKEN_MAX_AGE, Tokens};

#[tokio::test(start_paused = true)]
async fn activation_tokens_are_fresh_single_use_and_may_arrive_late() {
    let tokens = Arc::new(Tokens::default());
    tokens.provide("first".into());
    tokio::time::advance(TOKEN_MAX_AGE).await;
    assert_eq!(tokens.for_event().await.as_deref(), Some("first"));
    // Consumed: the next event waits out the grace period and gets nothing.
    let started = Instant::now();
    assert_eq!(tokens.for_event().await, None);
    assert_eq!(started.elapsed(), TOKEN_GRACE);

    tokens.provide("stale".into());
    tokio::time::advance(TOKEN_MAX_AGE + Duration::from_millis(1)).await;
    tokens.provide("fresh".into());
    assert_eq!(tokens.for_event().await.as_deref(), Some("fresh"));

    // A token sent just after the event still belongs to it.
    let event = tokens.for_event();
    let late = {
        let tokens = tokens.clone();
        async move {
            tokio::time::sleep(TOKEN_GRACE / 2).await;
            tokens.provide("late".into());
        }
    };
    let (token, ()) = tokio::join!(event, late);
    assert_eq!(token.as_deref(), Some("late"));

    // Too late for the event: kept for the next one.
    let event = tokens.for_event();
    tokio::time::advance(TOKEN_GRACE + Duration::from_millis(1)).await;
    tokens.provide("next".into());
    assert_eq!(event.await, None);
    assert_eq!(tokens.for_event().await.as_deref(), Some("next"));
}

#[test]
fn private_bus_item_menu_and_launch() {
    run_on_private_bus("updates::tray::tests::private_bus_child");
}

#[test]
fn private_bus_registration_survives_a_hung_and_failing_watcher() {
    run_on_private_bus("updates::tray::tests::private_bus_registration_child");
}

fn run_on_private_bus(child: &str) {
    let result = std::process::Command::new("dbus-run-session")
        .arg(concat!(
            "--config-file=",
            env!("CARGO_MANIFEST_DIR"),
            "/test_support/dbus-session.conf"
        ))
        .arg("--")
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", child, "--nocapture"])
        .env("UPDATES_TRAY_ITEM_CHILD", "1")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}

async fn proxy<'a>(
    client: &zbus::Connection,
    name: &'a str,
    path: &'a str,
    interface: &'a str,
) -> zbus::Proxy<'a> {
    zbus::proxy::Builder::<zbus::Proxy>::new(client)
        .destination(name)
        .path(path)
        .interface(interface)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
        .unwrap()
}

fn invalid_args(error: zbus::Error) -> bool {
    matches!(error, zbus::Error::FDO(error) if matches!(*error, zbus::fdo::Error::InvalidArgs(_)))
}

#[tokio::test]
async fn private_bus_child() {
    if std::env::var("UPDATES_TRAY_ITEM_CHILD").as_deref() != Ok("1") {
        return;
    }
    let (sent, mut launched) = tokio::sync::mpsc::unbounded_channel();
    let guard = super::start_with(Arc::new(move |token| {
        let sent = sent.clone();
        Box::pin(async move {
            let _ = sent.send(token);
        })
    }))
    .await
    .unwrap();
    let mut next_launch = async || {
        tokio::time::timeout(Duration::from_secs(3), launched.recv())
            .await
            .unwrap()
            .unwrap()
    };
    let name = guard.name.clone();
    assert!(name.starts_with(&format!(
        "org.kde.StatusNotifierItem-{}-",
        std::process::id()
    )));
    let client = zbus::Connection::session().await.unwrap();
    let item = proxy(
        &client,
        &name,
        "/StatusNotifierItem",
        "org.kde.StatusNotifierItem",
    )
    .await;

    let all: HashMap<String, OwnedVariant> = zbus::fdo::PropertiesProxy::builder(&client)
        .destination(name.as_str())
        .path("/StatusNotifierItem")
        .build()
        .await
        .unwrap()
        .get_all("org.kde.StatusNotifierItem".try_into().unwrap())
        .await
        .unwrap();
    let text = |key: &str| String::try_from(all[key].try_clone().unwrap()).unwrap();
    assert_eq!(text("Category"), "SystemServices");
    assert_eq!(text("Id"), "shelllist-updates");
    assert_eq!(text("Title"), "Shelllist Updates");
    assert_eq!(text("Status"), "Active");
    assert_eq!(text("IconName"), "shelllist-updates");
    for key in [
        "IconThemePath",
        "OverlayIconName",
        "AttentionIconName",
        "AttentionMovieName",
    ] {
        assert_eq!(text(key), "", "{key}");
    }
    for key in ["IconPixmap", "OverlayIconPixmap", "AttentionIconPixmap"] {
        assert_eq!(all[key].value_signature(), "a(iiay)", "{key}");
    }
    assert_eq!(all["ToolTip"].value_signature(), "(sa(iiay)ss)");
    assert_eq!(all["ItemIsMenu"], OwnedVariant::from(false));
    assert_eq!(all["WindowId"], OwnedVariant::from(0i32));
    let menu: OwnedObjectPath = item.get_property("Menu").await.unwrap();
    assert_eq!(menu.as_str(), "/MenuBar");
    let tool_tip = || item.get_property::<(String, Pixmaps, String, String)>("ToolTip");
    assert_eq!(
        tool_tip().await.unwrap(),
        (
            String::new(),
            Vec::new(),
            "Shelllist Updates".into(),
            "Review recent system and AI-tool updates".into()
        )
    );

    // A changed summary is announced with NewToolTip and then read back.
    let mut announced = item.receive_signal("NewToolTip").await.unwrap();
    guard.summarize("6 pending · reboot needed".into()).await;
    tokio::time::timeout(Duration::from_secs(3), announced.next())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tool_tip().await.unwrap().3, "6 pending · reboot needed");

    let menu = proxy(&client, &name, "/MenuBar", "com.canonical.dbusmenu").await;
    assert_eq!(menu.get_property::<u32>("Version").await.unwrap(), 3);
    assert_eq!(
        menu.get_property::<String>("Status").await.unwrap(),
        "normal"
    );
    assert_eq!(
        menu.get_property::<String>("TextDirection").await.unwrap(),
        "ltr"
    );
    assert!(
        menu.get_property::<Vec<String>>("IconThemePath")
            .await
            .unwrap()
            .is_empty()
    );
    type Layout = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);
    let (revision, (root, properties, children)): (u32, Layout) = menu
        .call("GetLayout", &(0i32, -1i32, Vec::<String>::new()))
        .await
        .unwrap();
    assert_eq!((revision, root), (0, 0));
    assert_eq!(
        properties,
        HashMap::from([(
            "children-display".into(),
            OwnedVariant::from(zbus::Str::from("submenu"))
        )])
    );
    assert_eq!(children.len(), 1);
    let Variant::Structure(child) = Variant::from(children[0].try_clone().unwrap()) else {
        panic!("child layout is not a structure: {:?}", children[0]);
    };
    assert_eq!(child.signature(), "(ia{sv}av)");
    let (id, properties, grandchildren): Layout = child.try_into().unwrap();
    assert_eq!(id, 1);
    assert_eq!(
        String::try_from(properties["label"].try_clone().unwrap()).unwrap(),
        "Open update history"
    );
    assert_eq!(properties.len(), 1);
    assert!(grandchildren.is_empty());
    let (_, (_, filtered, children)): (u32, Layout) = menu
        .call("GetLayout", &(0i32, 0i32, vec!["label"]))
        .await
        .unwrap();
    assert!(filtered.is_empty() && children.is_empty());
    assert!(invalid_args(
        menu.call::<_, _, (u32, Layout)>("GetLayout", &(7i32, -1i32, Vec::<String>::new()))
            .await
            .unwrap_err()
    ));
    let group: Vec<(i32, HashMap<String, OwnedVariant>)> = menu
        .call("GetGroupProperties", &(vec![1i32, 9], vec!["label"]))
        .await
        .unwrap();
    assert_eq!(group.len(), 1);
    assert_eq!(group[0].0, 1);
    let label: OwnedVariant = menu.call("GetProperty", &(1i32, "label")).await.unwrap();
    assert_eq!(String::try_from(label).unwrap(), "Open update history");
    assert!(!menu.call::<_, _, bool>("AboutToShow", &0i32).await.unwrap());
    let (updates, missing): (Vec<i32>, Vec<i32>) = menu
        .call("AboutToShowGroup", &vec![0i32, 1, 4])
        .await
        .unwrap();
    assert!(updates.is_empty());
    assert_eq!(missing, [4]);

    // A menu click and Activate reach the launcher, with the host's token.
    let _: () = item
        .call("ProvideXdgActivationToken", &"menu-token")
        .await
        .unwrap();
    let _: () = menu
        .call("Event", &(1i32, "clicked", Variant::from(""), 0u32))
        .await
        .unwrap();
    assert_eq!(next_launch().await.as_deref(), Some("menu-token"));
    let _: () = item.call("Activate", &(0i32, 0i32)).await.unwrap();
    assert_eq!(next_launch().await, None);
    let not_found: Vec<i32> = menu
        .call(
            "EventGroup",
            &vec![
                (1i32, "clicked", Variant::from(0i32), 0u32),
                (8, "clicked", Variant::from(0i32), 0),
            ],
        )
        .await
        .unwrap();
    assert_eq!(not_found, [8]);
    assert_eq!(next_launch().await, None);
    // Hovering and the root are not launches.
    let _: () = menu
        .call("Event", &(1i32, "hovered", Variant::from(""), 0u32))
        .await
        .unwrap();
    for (id, event) in [(0i32, "clicked"), (5, "clicked")] {
        assert!(invalid_args(
            menu.call::<_, _, ()>("Event", &(id, event, Variant::from(""), 0u32))
                .await
                .unwrap_err()
        ));
    }
    let _: () = item.call("SecondaryActivate", &(0i32, 0i32)).await.unwrap();
    let _: () = item.call("Scroll", &(1i32, "vertical")).await.unwrap();
    assert!(matches!(
        item.call::<_, _, ()>("ContextMenu", &(0i32, 0i32)).await.unwrap_err(),
        zbus::Error::FDO(error) if matches!(*error, zbus::fdo::Error::UnknownMethod(_))
    ));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        launched.try_recv().is_err(),
        "only clicks and Activate launch"
    );

    // Dropping the guard releases the name promptly.
    let bus = zbus::fdo::DBusProxy::new(&client).await.unwrap();
    let bus_name = zbus::names::BusName::try_from(name.as_str()).unwrap();
    assert!(bus.name_has_owner(bus_name.clone()).await.unwrap());
    drop(guard);
    tokio::time::timeout(Duration::from_secs(3), async {
        while bus.name_has_owner(bus_name.clone()).await.unwrap() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

/// Fails its first `fail` registrations: the first by not answering in time,
/// the rest with an error a starting watcher may give before it is ready.
struct Watcher {
    calls: std::sync::atomic::AtomicUsize,
    fail: usize,
    registered: tokio::sync::mpsc::UnboundedSender<String>,
}
#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(&self, service: String) -> zbus::fdo::Result<()> {
        match self
            .calls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        {
            call if call >= self.fail => {
                let _ = self.registered.send(service);
                Ok(())
            }
            0 => {
                tokio::time::sleep(TEST_TIMING.call_timeout * 3).await;
                Err(zbus::fdo::Error::Failed("answered too late".into()))
            }
            _ => Err(zbus::fdo::Error::UnknownObject("not exported yet".into())),
        }
    }
}

const TEST_TIMING: super::Timing = super::Timing {
    call_timeout: Duration::from_millis(200),
    backoff: Duration::from_millis(50),
    max_backoff: Duration::from_millis(100),
};

async fn watcher(
    fail: usize,
    registered: &tokio::sync::mpsc::UnboundedSender<String>,
) -> zbus::Connection {
    zbus::connection::Builder::session()
        .name(super::WATCHER)
        .serve_at(
            "/StatusNotifierWatcher",
            Watcher {
                calls: 0.into(),
                fail,
                registered: registered.clone(),
            },
        )
        .build()
        .await
        .unwrap()
}

#[tokio::test]
async fn private_bus_registration_child() {
    if std::env::var("UPDATES_TRAY_ITEM_CHILD").as_deref() != Ok("1") {
        return;
    }
    let (sent, mut registered) = tokio::sync::mpsc::unbounded_channel();
    let mut next_registration = async || {
        tokio::time::timeout(Duration::from_secs(5), registered.recv())
            .await
            .expect("the item is registered")
            .unwrap()
    };
    // Hangs once, then fails twice before accepting.
    let first = watcher(3, &sent).await;
    let started = Instant::now();
    let guard = super::start_timed(Arc::new(|_| Box::pin(async {})), TEST_TIMING)
        .await
        .unwrap();
    assert!(
        started.elapsed() < TEST_TIMING.call_timeout,
        "start must not wait for the watcher"
    );
    assert_eq!(next_registration().await, guard.name);

    // A replacement watcher gets the item too, even after failing once.
    drop(first);
    let _second = watcher(1, &sent).await;
    // The first call of a new watcher hangs; skip past it via its counter.
    assert_eq!(next_registration().await, guard.name);
}
