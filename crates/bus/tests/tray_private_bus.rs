//! The tray item on a private session bus, with a minimal
//! `org.kde.StatusNotifierWatcher` written here, and this test acting as the
//! tray host: it reads the item's properties, calls `Activate`, walks the
//! dbusmenu layout and clicks every entry, and checks each reaches the callback.
//!
//! One test per binary on purpose: ksni reads `DBUS_SESSION_BUS_ADDRESS`, so the
//! test points it at the private bus before any other thread exists.
#![cfg(target_os = "linux")]
// Helpers outside #[test] fns unwrap too; clippy.toml only exempts test fns.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use iwr_bus::tray::{TrayAction, TrayIcon, TrayOptions};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedValue, Structure, Value};

#[derive(Default, Clone)]
struct Watcher {
    items: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    /// Same convention as KDE's watcher: a bus name (ksni) means the item is at
    /// /StatusNotifierItem on that name.
    async fn register_status_notifier_item(
        &self,
        service: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        let full = if service.starts_with('/') {
            let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
            format!("{sender}{service}")
        } else {
            format!("{service}/StatusNotifierItem")
        };
        self.items.lock().unwrap().push(full.clone());
        Self::status_notifier_item_registered(&emitter, &full).await?;
        Ok(())
    }

    async fn register_status_notifier_host(&self, _service: &str) {}

    #[zbus(property)]
    async fn registered_status_notifier_items(&self) -> Vec<String> {
        self.items.lock().unwrap().clone()
    }

    #[zbus(property)]
    async fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    async fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;
}

/// The `(ia{sv}av)` root node `GetLayout` returns.
#[derive(Debug, serde::Deserialize, zbus::zvariant::Type)]
struct RootLayout(i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

/// (id, properties, children) of one dbusmenu node.
fn node(v: &Value<'_>) -> (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>) {
    let v = match v {
        Value::Value(inner) => inner.as_ref(),
        other => other,
    };
    let s: &Structure<'_> = match v {
        Value::Structure(s) => s,
        other => panic!("not a layout node: {other:?}"),
    };
    let f = s.fields();
    let id = i32::try_from(&f[0]).unwrap();
    let props: HashMap<String, OwnedValue> = f[1].try_clone().unwrap().try_into().unwrap();
    let children: Vec<OwnedValue> = f[2].try_clone().unwrap().try_into().unwrap();
    (id, props, children)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tray_registers_and_delivers_activate_and_menu_clicks() {
    let mut bus = common::PrivateBus::start();
    let evidence = common::evidence_dir();
    if let Some(dir) = &evidence {
        bus.monitor_to(&dir.join("bus-tray-private-bus.dbus-monitor.txt"));
    }
    // SAFETY: the only test in this binary, run before the tray thread (the
    // only other code that reads the environment) exists; tokio's workers do
    // not read the environment.
    unsafe { std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &bus.address) };

    let watcher = Watcher::default();
    let host = zbus::connection::Builder::address(bus.address.as_str())
        .unwrap()
        .name("org.kde.StatusNotifierWatcher")
        .unwrap()
        .serve_at("/StatusNotifierWatcher", watcher.clone())
        .unwrap()
        .build()
        .await
        .unwrap();

    let (tx, rx) = mpsc::channel();
    let tray = tokio::task::spawn_blocking(move || {
        TrayIcon::spawn(TrayOptions::default(), move |a| {
            let _ = tx.send(a);
        })
    })
    .await
    .unwrap()
    .expect("tray registers with the watcher");

    // Registration reached the watcher.
    let item = {
        let mut found = None;
        for _ in 0..50 {
            if let Some(i) = watcher.items.lock().unwrap().first().cloned() {
                found = Some(i);
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        found.expect("RegisterStatusNotifierItem was called")
    };
    let (service, path) = item
        .split_once('/')
        .map(|(s, p)| (s.to_owned(), format!("/{p}")))
        .unwrap();
    assert!(
        service.starts_with("org.kde.StatusNotifierItem-"),
        "{service}"
    );

    // Properties, as a host reads them.
    let props = zbus::fdo::PropertiesProxy::builder(&host)
        .destination(service.as_str())
        .unwrap()
        .path(path.as_str())
        .unwrap()
        .build()
        .await
        .unwrap();
    let iface = zbus::names::InterfaceName::from_static_str_unchecked("org.kde.StatusNotifierItem");
    let all = props.get_all(iface.clone()).await.unwrap();
    let get_str = |k: &str| String::try_from(all[k].try_clone().unwrap()).unwrap();
    assert_eq!(get_str("Id"), "iwannaread");
    assert_eq!(get_str("Title"), "iwannaread");
    assert_eq!(get_str("Category"), "ApplicationStatus");
    assert_eq!(get_str("Status"), "Active");
    let pixmaps: Vec<(i32, i32, Vec<u8>)> =
        all["IconPixmap"].try_clone().unwrap().try_into().unwrap();
    assert_eq!(
        pixmaps.iter().map(|p| (p.0, p.1)).collect::<Vec<_>>(),
        [16, 22, 24, 32, 48, 64].map(|s| (s, s)).to_vec()
    );
    assert!(
        pixmaps
            .iter()
            .all(|(w, h, d)| d.len() == (w * h * 4) as usize)
    );
    let menu_path =
        zbus::zvariant::OwnedObjectPath::try_from(all["Menu"].try_clone().unwrap()).unwrap();

    // Primary click.
    let item_proxy = zbus::Proxy::new(
        &host,
        service.as_str(),
        path.as_str(),
        "org.kde.StatusNotifierItem",
    )
    .await
    .unwrap();
    let () = item_proxy.call("Activate", &(10i32, 20i32)).await.unwrap();
    let got = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(got, TrayAction::Activate);

    // The menu: labels in order, then a click on each entry.
    let menu = zbus::Proxy::new(
        &host,
        service.as_str(),
        menu_path.as_str(),
        "com.canonical.dbusmenu",
    )
    .await
    .unwrap();
    let (_revision, root): (u32, RootLayout) = menu
        .call("GetLayout", &(0i32, -1i32, Vec::<String>::new()))
        .await
        .unwrap();
    assert_eq!(root.0, 0, "GetLayout(0) returns the root node");
    let root_props: Vec<&String> = root.1.keys().collect();
    let children = root.2;
    let mut entries = Vec::new();
    for c in &children {
        let (id, p, _) = node(c);
        let label = p
            .get("label")
            .map(|l| String::try_from(l.try_clone().unwrap()).unwrap());
        let kind = p
            .get("type")
            .map(|t| String::try_from(t.try_clone().unwrap()).unwrap());
        let toggle = p
            .get("toggle-type")
            .map(|t| String::try_from(t.try_clone().unwrap()).unwrap());
        entries.push((id, label, kind, toggle));
    }
    let labels: Vec<_> = entries
        .iter()
        .map(|e| {
            e.1.clone()
                .unwrap_or_else(|| format!("<{}>", e.2.clone().unwrap_or_default()))
        })
        .collect();
    assert_eq!(
        labels,
        ["Arrange", "Settings", "Pause", "<separator>", "Quit"]
    );
    assert_eq!(entries[2].3.as_deref(), Some("checkmark"));

    let click = |id: i32| {
        let menu = menu.clone();
        async move {
            let () = menu
                .call("Event", &(id, "clicked", Value::from(0i32), 0u32))
                .await
                .unwrap();
        }
    };
    let expected = [
        (entries[0].0, TrayAction::Arrange),
        (entries[1].0, TrayAction::Settings),
        (entries[2].0, TrayAction::Pause { paused: true }),
        (entries[2].0, TrayAction::Pause { paused: false }),
        (entries[4].0, TrayAction::Quit),
    ];
    let mut log = vec![serde_json::json!({"call": "Activate(10, 20)", "action": "Activate"})];
    for (id, want) in expected {
        click(id).await;
        let got = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(got, want);
        log.push(serde_json::json!({"call": format!("Event({id}, \"clicked\")"), "action": format!("{got:?}")}));
    }
    assert!(rx.try_recv().is_err(), "no extra actions");

    // Dropping the handle removes the item from the bus.
    tokio::task::spawn_blocking(move || drop(tray))
        .await
        .unwrap();
    let dbus = zbus::fdo::DBusProxy::new(&host).await.unwrap();
    let name = zbus::names::BusName::try_from(service.as_str()).unwrap();
    let mut gone = false;
    for _ in 0..50 {
        if !dbus.name_has_owner(name.clone()).await.unwrap() {
            gone = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(gone, "{service} still owned after drop");

    if let Some(dir) = &evidence {
        let summary = serde_json::json!({
            "bus": bus.address,
            "watcher_saw": item,
            "properties": {
                "Id": get_str("Id"), "Title": get_str("Title"),
                "Category": get_str("Category"), "Status": get_str("Status"),
                "IconPixmap sizes": pixmaps.iter().map(|p| format!("{}x{}", p.0, p.1)).collect::<Vec<_>>(),
                "Menu": menu_path.as_str(),
            },
            "menu": labels,
            "menu_root_properties": root_props,
            "calls": log,
            "removed_on_drop": gone,
        });
        std::fs::write(
            dir.join("bus-tray-private-bus.json"),
            serde_json::to_string_pretty(&summary).unwrap(),
        )
        .unwrap();
    }
}
