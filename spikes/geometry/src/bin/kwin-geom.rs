//! Geometry source "KWin scripting": load a one-shot KWin script over D-Bus that
//! reports every matching window's geometry back to us through callDBus().
//! This is what kdotool does; KWin offers no direct "list windows" D-Bus call.
//!
//!   kwin-geom [--class iwr-game] [--move X,Y]
//!
//! Needs the nested KWin's session bus in DBUS_SESSION_BUS_ADDRESS.
use s5_geometry::Args;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use zbus::blocking::{Proxy, connection};

struct Receiver(mpsc::Sender<String>);

#[zbus::interface(name = "org.iwr.S5")]
impl Receiver {
    fn report(&self, json: String) {
        let _ = self.0.send(json);
    }
}

fn main() -> zbus::Result<()> {
    s5_geometry::require_nested_session();
    let bus = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    if bus.is_empty() || bus.contains("/run/user/") {
        eprintln!(
            "refusing to run: DBUS_SESSION_BUS_ADDRESS={bus:?} looks like the live session bus"
        );
        std::process::exit(3);
    }
    let args = Args::from_env();
    let class = args.get("--class").unwrap_or_else(|| "iwr-game".into());
    // --move X,Y: move the matching window's frame there first (to test "Follow").
    let mv = args.get("--move").map(|m| {
        let (x, y) = m.split_once(',').expect("--move X,Y");
        format!("const f0 = w.frameGeometry; w.frameGeometry = {{x: {x}, y: {y}, width: f0.width, height: f0.height}};")
    });
    let mv = mv.unwrap_or_default();
    let (tx, rx) = mpsc::channel();
    let conn = connection::Builder::session()?
        .name("org.iwr.S5")?
        .serve_at("/S5", Receiver(tx))?
        .build()?;

    let script = format!(
        r#"const out = [];
for (const w of workspace.windowList()) {{
    if (w.resourceClass !== "{class}") continue;
    {mv}
    const c = w.clientGeometry, f = w.frameGeometry, b = w.bufferGeometry;
    out.push({{caption: w.caption, resourceClass: w.resourceClass, pid: w.pid,
        client: [c.x, c.y, c.width, c.height], frame: [f.x, f.y, f.width, f.height],
        buffer: [b.x, b.y, b.width, b.height],
        output: w.output ? w.output.name : null, fullScreen: w.fullScreen, noBorder: w.noBorder}});
}}
callDBus("org.iwr.S5", "/S5", "org.iwr.S5", "Report", JSON.stringify(out));
"#
    );
    let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    let path = format!("{dir}/iwr-s5-kwin-geom.js");
    std::fs::write(&path, script).expect("write script");
    let plugin = format!("iwr-s5-{}", std::process::id());

    let t0 = Instant::now();
    let scripting = Proxy::new(
        &conn,
        "org.kde.KWin",
        "/Scripting",
        "org.kde.kwin.Scripting",
    )?;
    let id: i32 = scripting.call("loadScript", &(path.as_str(), plugin.as_str()))?;
    // KWin 6 exports each loaded script at /Scripting/Script<id>.
    let script = Proxy::new(
        &conn,
        "org.kde.KWin",
        format!("/Scripting/Script{id}"),
        "org.kde.kwin.Script",
    )?;
    script.call::<_, _, ()>("run", &())?;
    let reply = rx.recv_timeout(Duration::from_secs(5));
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    let _: bool = scripting
        .call("unloadScript", &(plugin.as_str(),))
        .unwrap_or(false);
    match reply {
        Ok(json) => {
            println!(
                "{{\"source\":\"kwin-scripting\",\"script_id\":{id},\"round_trip_ms\":{ms:.1},\"windows\":{json}}}"
            );
            Ok(())
        }
        Err(_) => {
            eprintln!("no report from the KWin script within 5 s (script id {id})");
            std::process::exit(1);
        }
    }
}
