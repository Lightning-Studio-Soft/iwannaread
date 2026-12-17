//! Helpers shared by the integration tests.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

/// A private `dbus-daemon` with the repo's minimal session config
/// (`scripts/nested/dbus-session.conf`). Tests never touch the user's session
/// bus or the system bus. Killed on drop.
pub struct PrivateBus {
    child: Child,
    monitor: Option<Child>,
    pub address: String,
}

impl PrivateBus {
    pub fn start() -> Self {
        let conf = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/nested/dbus-session.conf")
            .canonicalize()
            .expect("scripts/nested/dbus-session.conf exists");
        let mut child = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", conf.display()))
            .args(["--nofork", "--print-address=1"])
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env(
                "DBUS_SYSTEM_BUS_ADDRESS",
                "unix:path=/nonexistent/iwr-no-system-bus",
            )
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("dbus-daemon is on PATH (run the tests inside `nix develop`)");
        let mut line = String::new();
        BufReader::new(child.stdout.take().expect("stdout piped"))
            .read_line(&mut line)
            .expect("dbus-daemon printed its address");
        let address = line.trim().to_owned();
        assert!(address.starts_with("unix:"), "odd bus address {address:?}");
        assert!(
            !address.contains("/run/user/"),
            "refusing a bus address that looks like the live session: {address}"
        );
        Self {
            child,
            monitor: None,
            address,
        }
    }

    /// Record every message on this bus to `path` with `dbus-monitor`.
    pub fn monitor_to(&mut self, path: &std::path::Path) {
        let out = std::fs::File::create(path).expect("create monitor log");
        let child = Command::new("dbus-monitor")
            .args(["--address", &self.address])
            .stdout(out)
            .stderr(Stdio::null())
            .spawn()
            .expect("dbus-monitor is on PATH");
        self.monitor = Some(child);
        // Let it register as a monitor before traffic starts.
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        if let Some(m) = &mut self.monitor {
            std::thread::sleep(std::time::Duration::from_millis(200));
            let _ = m.kill();
            let _ = m.wait();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Where to write evidence, when the harness asks for it.
pub fn evidence_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("IWR_EVIDENCE_DIR")?);
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}
