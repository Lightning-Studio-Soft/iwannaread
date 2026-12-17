//! Screenshot of a headless KWin through org.kde.KWin.ScreenShot2.CaptureWorkspace,
//! written as a binary PAM (RGB) for ImageMagick to convert.
//!
//!   iwr-kwin-shot OUT.pam
//!
//! KWin only answers callers whose executable has a .desktop file listing
//! org.kde.KWin.ScreenShot2 in X-KDE-DBUS-Restricted-Interfaces
//! (scripts/kwin-virtual.sh writes it). Refuses to run outside a harness session.
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use zbus::zvariant::{Fd, OwnedValue, Value};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let rt = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    let bus = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    if !rt.contains("/iwr-rt") || bus.is_empty() || bus.contains("/run/user/") {
        eprintln!("refusing to run: not a harness session (XDG_RUNTIME_DIR={rt:?})");
        std::process::exit(2);
    }
    let out = std::env::args()
        .nth(1)
        .ok_or("usage: iwr-kwin-shot OUT.pam")?;
    let mut fds = [0i32; 2];
    // SAFETY: plain pipe(2) into a local array.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    // SAFETY: both fds were just created and are owned here.
    let (rd, wr) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    let conn = zbus::blocking::Connection::session()?;
    let mut opts: HashMap<&str, Value> = HashMap::new();
    opts.insert("include-cursor", Value::from(false));
    opts.insert("native-resolution", Value::from(true));
    let reply = conn.call_method(
        Some("org.kde.KWin"),
        "/org/kde/KWin/ScreenShot2",
        Some("org.kde.KWin.ScreenShot2"),
        "CaptureWorkspace",
        &(opts, Fd::from(&wr)),
    )?;
    drop(wr);
    let results: HashMap<String, OwnedValue> = reply.body().deserialize()?;
    let get = |k: &str| -> Result<u32, Box<dyn std::error::Error>> {
        Ok(u32::try_from(
            results.get(k).ok_or(format!("no {k} in reply"))?,
        )?)
    };
    let (w, h, stride, format) = (
        get("width")?,
        get("height")?,
        get("stride")?,
        get("format")?,
    );
    let mut data = Vec::new();
    std::fs::File::from(rd).read_to_end(&mut data)?;
    if data.len() < (stride * h) as usize {
        return Err(format!("short read: {} < {}", data.len(), stride * h).into());
    }
    // QImage::Format: 4 RGB32, 5 ARGB32, 6 ARGB32_Premultiplied are 0xAARRGGBB
    // words (B,G,R,A bytes on little endian); 16/17/18 are R,G,B,A bytes.
    let (ri, gi, bi) = match format {
        4..=6 => (2, 1, 0),
        16..=18 => (0, 1, 2),
        f => return Err(format!("unsupported QImage format {f}").into()),
    };
    let mut f = std::io::BufWriter::new(std::fs::File::create(&out)?);
    write!(
        f,
        "P7\nWIDTH {w}\nHEIGHT {h}\nDEPTH 3\nMAXVAL 255\nTUPLTYPE RGB\nENDHDR\n"
    )?;
    for y in 0..h as usize {
        let row = &data[y * stride as usize..];
        for x in 0..w as usize {
            let p = &row[x * 4..x * 4 + 4];
            f.write_all(&[p[ri], p[gi], p[bi]])?;
        }
    }
    eprintln!("{w}x{h} stride {stride} format {format} -> {out}");
    Ok(())
}
