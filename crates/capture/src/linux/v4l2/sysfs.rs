//! Video device discovery from sysfs. Nothing here opens a device node:
//! opening a camera can switch it on (and its LED), so listing reads only
//! `/sys/class/video4linux` and the `/dev/v4l/by-id` symlinks.

use std::path::{Path, PathBuf};

/// The USB device behind a video node.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UsbInfo {
    /// `idVendor:idProduct`, lower-case hex (`534d:2130` for an MS2130).
    pub id: String,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial: Option<String>,
    /// Link speed in Mbit/s (`480` USB 2, `5000` USB 3). A USB 2 link
    /// cannot carry raw 1080p60, so such cards stream MJPEG.
    pub speed_mbps: Option<u32>,
    /// The bus path of the USB device (`3-2.2`).
    pub bus_path: String,
}

/// One `/dev/videoN` node as sysfs describes it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct V4l2DeviceInfo {
    /// `video2`.
    pub node: String,
    /// `/dev/video2`.
    pub path: String,
    /// The driver's name for the device (`USB3 Video`, `Cam Link 4K`,
    /// v4l2loopback's `card_label`).
    pub name: String,
    /// The node's index among the device's nodes. UVC devices register the
    /// video capture node first (index 0) and a metadata node second.
    pub index: Option<u32>,
    /// `major:minor`.
    pub dev: Option<String>,
    /// The kernel driver (`uvcvideo`, `v4l2loopback`).
    pub driver: Option<String>,
    /// `usb`, `pci`, `platform`, or `virtual` for software devices.
    pub bus: Option<String>,
    pub usb: Option<UsbInfo>,
    /// A v4l2loopback node (a software device, for tests).
    pub loopback: bool,
    /// Stable `/dev/v4l/by-id/…` links to this node (survive replugging into
    /// the same port and reboots, unlike `/dev/videoN`).
    pub by_id: Vec<String>,
}

impl V4l2DeviceInfo {
    /// Probably a video capture node: index 0 (UVC's second node is
    /// metadata), or no index at all. Only opening the node can tell for sure.
    pub fn likely_capture(&self) -> bool {
        self.index.is_none_or(|i| i == 0)
    }

    /// A one-line description for pickers and logs.
    pub fn describe(&self) -> String {
        let mut parts = vec![];
        if let Some(d) = &self.driver {
            parts.push(d.clone());
        }
        if let Some(u) = &self.usb {
            let mut s = format!("USB {}", u.id);
            if let Some(p) = u.product.as_ref().filter(|p| **p != self.name) {
                s.push_str(&format!(" {p}"));
            }
            if let Some(m) = u.speed_mbps {
                s.push_str(&format!(" at {m} Mbit/s"));
            }
            parts.push(s);
        } else if let Some(b) = &self.bus {
            parts.push(b.clone());
        }
        if !self.likely_capture() {
            parts.push(format!("node {} (metadata?)", self.index.unwrap_or(0)));
        }
        parts.join(", ")
    }
}

fn read_trim(p: &Path) -> Option<String> {
    std::fs::read_to_string(p)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn link_name(p: &Path) -> Option<String> {
    std::fs::read_link(p)
        .ok()?
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
}

/// The node number of `videoN`, for sorting.
fn node_number(node: &str) -> u32 {
    node.trim_start_matches("video").parse().unwrap_or(u32::MAX)
}

/// The USB device directory above `dir` (an interface dir such as
/// `3-2.2:1.0` has the device `3-2.2` as parent): the first ancestor with
/// an `idVendor` file.
fn usb_device_dir(dir: &Path) -> Option<PathBuf> {
    dir.ancestors()
        .take(4)
        .find(|d| d.join("idVendor").is_file())
        .map(Path::to_path_buf)
}

fn usb_info(dev_dir: &Path) -> Option<UsbInfo> {
    let d = usb_device_dir(dev_dir)?;
    Some(UsbInfo {
        id: format!(
            "{}:{}",
            read_trim(&d.join("idVendor"))?,
            read_trim(&d.join("idProduct")).unwrap_or_default()
        ),
        manufacturer: read_trim(&d.join("manufacturer")),
        product: read_trim(&d.join("product")),
        serial: read_trim(&d.join("serial")),
        speed_mbps: read_trim(&d.join("speed"))
            .and_then(|s| s.parse::<f64>().ok().map(|v| v as u32)),
        bus_path: d
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    })
}

/// `/dev/v4l/by-id/*` links, as (link path, target node name).
fn by_id_links(dev_root: &Path) -> Vec<(String, String)> {
    let dir = dev_root.join("v4l/by-id");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return vec![];
    };
    let mut out = vec![];
    for e in rd.flatten() {
        let p = e.path();
        if let Some(target) = link_name(&p) {
            out.push((p.to_string_lossy().into_owned(), target));
        }
    }
    out.sort();
    out
}

/// Describe one node from its sysfs directory (`<sys>/class/video4linux/videoN`).
fn describe_node(
    class_dir: &Path,
    node: &str,
    dev_root: &Path,
    links: &[(String, String)],
) -> V4l2DeviceInfo {
    let device = class_dir.join("device");
    let has_device = device.exists();
    // v4l2loopback adds these attributes to its nodes and has no parent device.
    let loopback = !has_device
        && class_dir.join("max_openers").is_file()
        && class_dir.join("buffers").is_file();
    let driver = if has_device {
        link_name(&device.join("driver"))
    } else if loopback {
        Some("v4l2loopback".to_owned())
    } else {
        None
    };
    let bus = if has_device {
        link_name(&device.join("subsystem"))
    } else {
        Some("virtual".to_owned())
    };
    let usb = if bus.as_deref() == Some("usb") {
        std::fs::canonicalize(&device)
            .ok()
            .and_then(|d| usb_info(&d))
    } else {
        None
    };
    V4l2DeviceInfo {
        node: node.to_owned(),
        path: dev_root.join(node).to_string_lossy().into_owned(),
        name: read_trim(&class_dir.join("name")).unwrap_or_default(),
        index: read_trim(&class_dir.join("index")).and_then(|s| s.parse().ok()),
        dev: read_trim(&class_dir.join("dev")),
        driver,
        bus,
        usb,
        loopback,
        by_id: links
            .iter()
            .filter(|(_, t)| t == node)
            .map(|(l, _)| l.clone())
            .collect(),
    }
}

/// Every video node under `sys_root/class/video4linux`, with device paths
/// under `dev_root`, sorted by node number. Opens nothing.
pub fn list_devices_in(sys_root: &Path, dev_root: &Path) -> Vec<V4l2DeviceInfo> {
    let Ok(rd) = std::fs::read_dir(sys_root.join("class/video4linux")) else {
        return vec![];
    };
    let links = by_id_links(dev_root);
    let mut out: Vec<V4l2DeviceInfo> = rd
        .flatten()
        .filter_map(|e| {
            let node = e.file_name().to_string_lossy().into_owned();
            node.starts_with("video")
                .then(|| describe_node(&e.path(), &node, dev_root, &links))
        })
        .collect();
    out.sort_by_key(|d| node_number(&d.node));
    out
}

/// Every video node on this system (`/sys`, `/dev`). Opens nothing.
pub fn list_devices() -> Vec<V4l2DeviceInfo> {
    list_devices_in(Path::new("/sys"), Path::new("/dev"))
}

/// What `spec` names: a path (`/dev/video2`, `/dev/v4l/by-id/…`), a node
/// (`video2`), or a device name (exact, else one case-insensitive substring
/// match among the likely capture nodes). Resolving opens nothing.
pub fn resolve_in(
    spec: &str,
    devices: &[V4l2DeviceInfo],
    dev_root: &Path,
) -> Result<(PathBuf, Option<V4l2DeviceInfo>), String> {
    let spec = spec.trim();
    if spec.is_empty() {
        return Err("no device given".into());
    }
    let by_node = |node: &str| devices.iter().find(|d| d.node == node).cloned();
    if spec.starts_with('/') {
        // canonicalize follows symlinks (by-id) with lstat/readlink only.
        let real = std::fs::canonicalize(spec).map_err(|e| format!("{spec}: {e}"))?;
        let node = real
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        return Ok((real, by_node(&node)));
    }
    if spec.starts_with("video") && spec[5..].chars().all(|c| c.is_ascii_digit()) && spec.len() > 5
    {
        return Ok((dev_root.join(spec), by_node(spec)));
    }
    let capture: Vec<&V4l2DeviceInfo> = devices.iter().filter(|d| d.likely_capture()).collect();
    let exact: Vec<&&V4l2DeviceInfo> = capture.iter().filter(|d| d.name == spec).collect();
    let pick = if exact.len() == 1 {
        Some(*exact[0])
    } else {
        let lower = spec.to_lowercase();
        let sub: Vec<&&V4l2DeviceInfo> = capture
            .iter()
            .filter(|d| d.name.to_lowercase().contains(&lower))
            .collect();
        match sub.len() {
            1 => Some(*sub[0]),
            0 => None,
            _ => {
                return Err(format!(
                    "{spec:?} matches several devices: {}",
                    sub.iter()
                        .map(|d| format!("{} ({})", d.name, d.path))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
    };
    match pick {
        Some(d) => Ok((PathBuf::from(&d.path), Some(d.clone()))),
        None => Err(format!(
            "no video device matches {spec:?}; found: {}",
            devices
                .iter()
                .map(|d| format!("{} ({})", d.name, d.path))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// [`resolve_in`] on this system.
pub fn resolve_device(spec: &str) -> Result<(PathBuf, Option<V4l2DeviceInfo>), String> {
    resolve_in(spec, &list_devices(), Path::new("/dev"))
}

/// The power state of a capture card's USB link: the card and the USB
/// controller above it, from sysfs (readable inside a Flatpak too).
///
/// Some USB controllers cannot come back from runtime power saving. On the real-card
/// PC an AMD xHCI controller (1022:15b7) failed to suspend ("Controller Save
/// State failed -110"), stayed in the runtime-PM state `error`, and the card
/// on it answered every request with EBUSY.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct UsbPower {
    /// The USB device, as in `/sys/bus/usb/devices` (`5-2`).
    pub device: String,
    /// Its `power/control` (`auto`: may suspend; `on`: kept awake) and
    /// `power/runtime_status` (`active`, `suspended`, `error`).
    pub control: String,
    pub status: String,
    /// The PCI USB controller (`0000:0c:00.4`) and its runtime status.
    pub controller: Option<String>,
    pub controller_control: Option<String>,
    pub controller_status: Option<String>,
}

impl UsbPower {
    /// Power saving may be what stopped the card: something on the link is
    /// in the runtime-PM state `error`, or may suspend at all.
    pub fn suspect(&self) -> bool {
        self.status == "error"
            || self.controller_status.as_deref() == Some("error")
            || self.control == "auto"
            || self.controller_control.as_deref() == Some("auto")
    }
}

/// [`UsbPower`] for the video node `node` (`video0`) under `sys_root`.
/// `None` for a node that is not on USB (v4l2loopback, PCI cards).
pub fn usb_power_in(sys_root: &Path, node: &str) -> Option<UsbPower> {
    let dir =
        std::fs::canonicalize(sys_root.join("class/video4linux").join(node).join("device")).ok()?;
    let dev = usb_device_dir(&dir)?;
    let controller = dev
        .ancestors()
        .skip(1)
        .find(|d| read_trim(&d.join("class")).is_some_and(|c| c.starts_with("0x0c03")));
    let name = |d: &Path| d.file_name().map(|n| n.to_string_lossy().into_owned());
    Some(UsbPower {
        device: name(&dev)?,
        control: read_trim(&dev.join("power/control")).unwrap_or_default(),
        status: read_trim(&dev.join("power/runtime_status")).unwrap_or_default(),
        controller: controller.and_then(name),
        controller_control: controller.and_then(|c| read_trim(&c.join("power/control"))),
        controller_status: controller.and_then(|c| read_trim(&c.join("power/runtime_status"))),
    })
}

/// [`usb_power_in`] for a device path (`/dev/v4l/by-id/…`, `/dev/video0`).
pub fn usb_power(device: &Path) -> Option<UsbPower> {
    let real = std::fs::canonicalize(device).ok()?;
    let node = real.file_name()?.to_string_lossy().into_owned();
    usb_power_in(Path::new("/sys"), &node)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn write(p: &Path, s: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }

    /// The real-card PC's layout: the card (5-2) on an AMD xHCI controller whose
    /// runtime suspend failed.
    #[test]
    fn the_card_s_usb_power_state_is_read_up_to_its_controller() {
        let root = std::env::temp_dir().join(format!("iwr-usbpower-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let ctrl = root.join("sys/devices/pci0000:00/0000:00:08.1/0000:0c:00.4");
        write(&ctrl.join("class"), "0x0c0330\n");
        write(&ctrl.join("power/control"), "auto\n");
        write(&ctrl.join("power/runtime_status"), "error\n");
        let dev = ctrl.join("usb5/5-2");
        write(&dev.join("idVendor"), "345f\n");
        write(&dev.join("idProduct"), "2109\n");
        write(&dev.join("power/control"), "auto\n");
        write(&dev.join("power/runtime_status"), "suspended\n");
        let intf = dev.join("5-2:1.0");
        std::fs::create_dir_all(&intf).unwrap();
        let class = root.join("sys/class/video4linux/video0");
        std::fs::create_dir_all(&class).unwrap();
        symlink(&intf, class.join("device")).unwrap();
        let p = usb_power_in(&root.join("sys"), "video0").unwrap();
        assert_eq!(p.device, "5-2");
        assert_eq!(p.controller.as_deref(), Some("0000:0c:00.4"));
        assert_eq!(p.controller_status.as_deref(), Some("error"));
        assert!(p.suspect());
        // Kept awake and working: nothing to suspect.
        write(&dev.join("power/control"), "on\n");
        write(&dev.join("power/runtime_status"), "active\n");
        write(&ctrl.join("power/control"), "on\n");
        write(&ctrl.join("power/runtime_status"), "active\n");
        assert!(!usb_power_in(&root.join("sys"), "video0").unwrap().suspect());
        // Not a USB device: nothing to say.
        assert!(usb_power_in(&root.join("sys"), "video9").is_none());
        std::fs::remove_dir_all(&root).ok();
    }

    /// A fake sysfs and /dev: a UVC capture card (two nodes, like the host's
    /// webcam layout) and a v4l2loopback node.
    fn fake_tree(test: &str) -> (PathBuf, PathBuf, PathBuf) {
        let root =
            std::env::temp_dir().join(format!("iwr-v4l2-sysfs-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let sys = root.join("sys");
        let dev = root.join("dev");
        // The USB device and its video-control interface.
        let usbdev = sys.join("devices/pci0000:00/usb3/3-2/3-2.2");
        write(&usbdev.join("idVendor"), "534d\n");
        write(&usbdev.join("idProduct"), "2130\n");
        write(&usbdev.join("manufacturer"), "MACROSILICON\n");
        write(&usbdev.join("product"), "USB3 Video\n");
        write(&usbdev.join("speed"), "5000\n");
        let intf = usbdev.join("3-2.2:1.0");
        std::fs::create_dir_all(&intf).unwrap();
        let drivers = sys.join("bus/usb/drivers/uvcvideo");
        std::fs::create_dir_all(&drivers).unwrap();
        symlink(&drivers, intf.join("driver")).unwrap();
        std::fs::create_dir_all(sys.join("bus/usb")).unwrap();
        symlink(sys.join("bus/usb"), intf.join("subsystem")).unwrap();
        let class = sys.join("class/video4linux");
        for (node, index) in [("video2", "0"), ("video3", "1")] {
            let d = intf.join("video4linux").join(node);
            write(&d.join("name"), "USB3 Video\n");
            write(&d.join("index"), &format!("{index}\n"));
            write(&d.join("dev"), "81:2\n");
            symlink(&intf, d.join("device")).unwrap();
            std::fs::create_dir_all(&class).unwrap();
            symlink(&d, class.join(node)).unwrap();
        }
        // v4l2loopback: a virtual node with its own attributes.
        let lb = sys.join("devices/virtual/video4linux/video20");
        write(&lb.join("name"), "iwr HDMI sim\n");
        write(&lb.join("index"), "0\n");
        write(&lb.join("dev"), "81:0\n");
        write(&lb.join("max_openers"), "10\n");
        write(&lb.join("buffers"), "0\n");
        symlink(&lb, class.join("video20")).unwrap();
        // by-id link for the card.
        std::fs::create_dir_all(dev.join("v4l/by-id")).unwrap();
        symlink(
            "../../video2",
            dev.join("v4l/by-id/usb-MACROSILICON_USB3_Video-video-index0"),
        )
        .unwrap();
        write(&dev.join("video2"), "");
        (root, sys, dev)
    }

    #[test]
    fn lists_uvc_and_loopback_nodes_from_sysfs() {
        let (root, sys, dev) = fake_tree("list");
        let list = list_devices_in(&sys, &dev);
        assert_eq!(
            list.iter().map(|d| d.node.as_str()).collect::<Vec<_>>(),
            ["video2", "video3", "video20"]
        );
        let card = &list[0];
        assert_eq!(card.name, "USB3 Video");
        assert_eq!(card.driver.as_deref(), Some("uvcvideo"));
        assert_eq!(card.bus.as_deref(), Some("usb"));
        let usb = card.usb.as_ref().unwrap();
        assert_eq!(usb.id, "534d:2130");
        assert_eq!(usb.speed_mbps, Some(5000));
        assert_eq!(usb.bus_path, "3-2.2");
        assert!(card.likely_capture());
        assert!(!card.loopback);
        assert_eq!(card.by_id.len(), 1);
        assert!(!list[1].likely_capture(), "UVC's second node is metadata");
        let lb = &list[2];
        assert!(lb.loopback);
        assert_eq!(lb.driver.as_deref(), Some("v4l2loopback"));
        assert_eq!(lb.bus.as_deref(), Some("virtual"));
        assert!(lb.describe().contains("v4l2loopback"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn resolves_paths_nodes_and_names() {
        let (root, sys, dev) = fake_tree("resolve");
        let list = list_devices_in(&sys, &dev);
        let (p, info) = resolve_in("video20", &list, &dev).unwrap();
        assert_eq!(p, dev.join("video20"));
        assert!(info.unwrap().loopback);
        // Exact name, then substring; the metadata node never matches.
        let (p, _) = resolve_in("USB3 Video", &list, &dev).unwrap();
        assert_eq!(p, dev.join("video2"));
        let (p, _) = resolve_in("hdmi sim", &list, &dev).unwrap();
        assert_eq!(p, dev.join("video20"));
        // A by-id link resolves to its node.
        let link = dev.join("v4l/by-id/usb-MACROSILICON_USB3_Video-video-index0");
        let (p, info) = resolve_in(link.to_str().unwrap(), &list, &dev).unwrap();
        assert_eq!(p.file_name().unwrap(), "video2");
        assert_eq!(info.unwrap().node, "video2");
        assert!(resolve_in("nothing like it", &list, &dev).is_err());
        assert!(resolve_in("", &list, &dev).is_err());
        // "i" is in both "USB3 Video" and "iwr HDMI sim": ambiguous.
        let e = resolve_in("i", &list, &dev).unwrap_err();
        assert!(e.contains("several"), "{e}");
        let _ = std::fs::remove_dir_all(root);
    }
}
