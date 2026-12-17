//! Refuse to run outside an isolated test session (AGENTS.md: never touch the
//! live desktop or the real session bus).

/// Exit unless `XDG_RUNTIME_DIR` is a harness runtime dir and the session bus
/// is a private one.
pub fn require_isolated_session() {
    let rt = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    let bus = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    let sys = std::env::var("DBUS_SYSTEM_BUS_ADDRESS").unwrap_or_default();
    let ok_rt = rt.starts_with("/tmp/claude-1000/iwr-rt");
    let ok_bus = !bus.is_empty() && !bus.contains("/run/user/");
    // No system bus, or scripts/gnome/session.sh's empty private one.
    let ok_sys =
        sys.contains("/nonexistent/") || (ok_rt && sys == format!("unix:path={rt}/system_bus"));
    if !(ok_rt && ok_bus && ok_sys) {
        eprintln!(
            "refusing to run outside an isolated session \
             (XDG_RUNTIME_DIR={rt:?}, DBUS_SESSION_BUS_ADDRESS={bus:?}, DBUS_SYSTEM_BUS_ADDRESS={sys:?}); \
             source a harness env file first"
        );
        std::process::exit(2);
    }
}

/// One JSON object per line on stdout, flushed, for the harness to parse.
pub fn emit(value: serde_json::Value) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{value}");
    let _ = out.flush();
}
