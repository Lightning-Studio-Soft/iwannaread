//! The capture cards the settings sheet offers. Listing reads sysfs only:
//! no device is opened until the user picks one.

use crate::settings::CardChoice;

/// Capture devices that look like video capture nodes (not metadata nodes
/// or outputs), labelled with their name and node. A webcam is listed too:
/// the user picks the card.
pub fn list() -> Vec<CardChoice> {
    iwr_capture::list_capture_devices()
        .into_iter()
        .filter(|d| d.likely_capture)
        .map(|d| CardChoice {
            label: format!("{} ({})", d.name, d.id),
            device: d.id,
        })
        .collect()
}

/// Where `iwannaread-usb-power-fix` is, as the host sees it, and whether it
/// must be started on the host from inside the Flatpak sandbox:
/// - in the Flatpak, the app's files on the host (`/.flatpak-info`'s
///   `app-path`), `libexec/`;
/// - in a package, `../libexec/` next to the binary;
/// - in the source tree, `packaging/`.
fn usb_power_fix_helper() -> Option<(bool, std::path::PathBuf)> {
    const NAME: &str = "iwannaread-usb-power-fix";
    if let Ok(info) = std::fs::read_to_string("/.flatpak-info") {
        let app = info
            .lines()
            .find_map(|l| l.strip_prefix("app-path="))?
            .trim()
            .to_owned();
        return Some((true, std::path::Path::new(&app).join("libexec").join(NAME)));
    }
    let exe = std::env::current_exe().ok()?;
    let bin = exe.parent()?;
    let packaged = bin.join("../libexec").join(NAME);
    if packaged.is_file() {
        return Some((false, packaged));
    }
    bin.ancestors()
        .map(|d| d.join("packaging").join(NAME))
        .find(|p| p.is_file())
        .map(|p| (false, p))
}

/// Wake a capture card that USB power saving has stopped, and keep it and
/// its USB controller awake from now on (`packaging/iwannaread-usb-power-fix`).
/// It runs as root through pkexec, so the desktop asks for the user's
/// password; inside the Flatpak it runs on the host (`flatpak-spawn
/// --host`). Blocks until the prompt is answered: call it off the UI thread.
/// `usb_device` is the card's name in `/sys/bus/usb/devices` (`5-2`).
pub fn fix_usb_power(usb_device: &str) -> Result<String, String> {
    if usb_device.is_empty()
        || !usb_device
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == '-')
    {
        return Err(format!(
            "Not fixed: {usb_device:?} is not a USB device name."
        ));
    }
    let (sandboxed, helper) =
        usb_power_fix_helper().ok_or("Not fixed: the fix helper is not installed.")?;
    let mut cmd = if sandboxed {
        let mut c = std::process::Command::new("flatpak-spawn");
        c.arg("--host").arg("pkexec");
        c
    } else {
        std::process::Command::new("pkexec")
    };
    cmd.arg(&helper).arg(usb_device);
    tracing::info!(helper = %helper.display(), usb_device, sandboxed, "USB power fix");
    let out = cmd
        .output()
        .map_err(|e| format!("Not fixed: cannot ask for the password ({e})."))?;
    let last = |b: &[u8]| {
        String::from_utf8_lossy(b)
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or_default()
            .to_owned()
    };
    tracing::info!(code = ?out.status.code(), stdout = %last(&out.stdout), stderr = %last(&out.stderr), "USB power fix done");
    match out.status.code() {
        Some(0) => Ok(format!(
            "Fixed: the card is kept awake from now on ({}). It connects again in a moment.",
            last(&out.stdout)
        )),
        // pkexec: 126 when the prompt was dismissed, 127 when not authorized.
        // KDE's agent answers Cancel with 127 too (Fedora 44 KDE VM).
        Some(126) => Err("Not fixed: the password prompt was closed.".into()),
        Some(127) => Err(
            "Not fixed: the password prompt was cancelled, or the password was not accepted."
                .into(),
        ),
        _ => Err(format!("Not fixed: {}", last(&out.stderr))),
    }
}
