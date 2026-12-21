//! llama-server from llama.cpp's official release asset (Windows and macOS),
//! fetched once into the data directory and unpacked there.
//!
//! The Linux packages carry llama-server themselves (agent-notes/packaging.md
//! "llama-server in every package"), and a Linux install without one refuses, as
//! before: the Ubuntu build cannot start on every distribution. A Windows or macOS
//! install does not ship the 17 to 39 MB runtime inside the app: the first time
//! Local AI runs iwannaread's own server and none is installed, `Manager`
//! (`bring_up_managed`) calls [`ensure`], which downloads the asset for this OS,
//! checks its SHA-256 against the pin below, and unpacks it to
//! `<data dir>/iwannaread/llama/<tag>/`. [`crate::server::find_server`] looks there
//! after the folder of the running binary and before `PATH`.
//!
//! The release is named once in `packaging/llama-cpp.toml`;
//! `scripts/packaging/llama-pin.sh check` fails when this file names another
//! file or hash.

use std::path::{Path, PathBuf};

use iwr_core::words::{mac_or, this_pc};

/// The llama.cpp release (`packaging/llama-cpp.toml`).
pub const TAG: &str = "b13007";

/// Where release assets are served from.
pub const RELEASE_BASE: &str = "https://github.com/ggml-org/llama.cpp/releases/download";

/// `$IWR_LLAMA_DIR` replaces the folder the runtime installs under (tests, and
/// users who keep it on another disk).
pub const DIR_ENV: &str = "IWR_LLAMA_DIR";

/// Test hook: bytes a second the server's download is held to. On a fast
/// network the 39 MB take about a second, too short for an end-to-end test
/// to see Settings show the progress (scripts/windows/run-e2e.ps1). Unset in
/// normal use.
pub const PACE_ENV: &str = "IWR_LLAMA_DOWNLOAD_PACE";

/// How long to wait after `done` bytes, `elapsed` into a download held to
/// `pace` bytes a second, so it is never ahead of the pace (at most a second
/// at a time).
fn pace_wait(pace: u64, done: u64, elapsed: std::time::Duration) -> std::time::Duration {
    let due = std::time::Duration::from_secs_f64(done as f64 / pace as f64);
    due.saturating_sub(elapsed)
        .min(std::time::Duration::from_secs(1))
}

/// How an asset is packed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Zip,
    TarGz,
}

/// One release file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asset {
    pub name: &'static str,
    pub sha256: &'static str,
    pub size: u64,
    pub kind: Kind,
}

/// Windows x64: the Vulkan build, which also holds the processor backends (the
/// app starts it with `--device none` on a PC with no usable card).
pub const WINDOWS_VULKAN_X64: Asset = Asset {
    name: "llama-b13007-bin-win-vulkan-x64.zip",
    sha256: "ee8d80dd6574c042df8693a0c2a4e872eae0fa4b11f7650fe1e3d6b8782d3db0",
    size: 38_612_993,
    kind: Kind::Zip,
};

/// macOS arm64: Metal.
pub const MACOS_ARM64: Asset = Asset {
    name: "llama-b13007-bin-macos-arm64.tar.gz",
    sha256: "0b1f700ab0f40d4f147078c601a772503c4b70c02e93bff38b697917c6bbb60d",
    size: 17_078_784,
    kind: Kind::TarGz,
};

/// The asset for an OS and architecture (`std::env::consts` names): `Some` only where the app
/// downloads its own llama-server (Windows x64 and macOS arm64). Linux has none: its packages
/// carry the server, and a from-source install names one with `$IWR_LLAMA_SERVER` or `PATH`.
pub fn asset_for(os: &str, arch: &str) -> Option<Asset> {
    match (os, arch) {
        ("windows", "x86_64") => Some(WINDOWS_VULKAN_X64),
        ("macos", "aarch64") => Some(MACOS_ARM64),
        _ => None,
    }
}

/// The asset for this machine.
pub fn asset() -> Option<Asset> {
    asset_for(std::env::consts::OS, std::env::consts::ARCH)
}

/// Where an asset is downloaded from.
pub fn url(asset: &Asset) -> String {
    format!("{RELEASE_BASE}/{TAG}/{}", asset.name)
}

/// The server's file name on this OS.
pub fn server_name() -> &'static str {
    if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    }
}

/// `<data dir>/iwannaread/llama`, or `$IWR_LLAMA_DIR`.
pub fn base_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os(DIR_ENV).filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(d));
    }
    dirs::data_local_dir().map(|d| d.join("iwannaread").join("llama"))
}

/// The folder of this release's runtime under `base`.
pub fn install_dir(base: &Path) -> PathBuf {
    base.join(TAG)
}

/// The installed llama-server under `base`, when there is one.
pub fn installed_in(base: &Path) -> Option<PathBuf> {
    let p = install_dir(base).join(server_name());
    p.is_file().then_some(p)
}

/// The installed llama-server (`base_dir`), when there is one.
pub fn installed() -> Option<PathBuf> {
    installed_in(&base_dir()?)
}

/// What [`ensure`] reports: bytes of the download so far and in all.
pub type OnProgress<'a> = &'a mut (dyn FnMut(u64, u64) + Send);

/// llama-server for this OS: the installed one, or the download, check and
/// unpacking of the pinned asset. Errors are in plain words, for the settings
/// page. `Err` at once when there is no asset for this machine (`asset()` is `None`).
pub async fn ensure(on_progress: OnProgress<'_>) -> Result<PathBuf, String> {
    let base = base_dir()
        .ok_or_else(|| format!("{} has no folder to keep the Local AI engine in", this_pc()))?;
    let asset = asset().ok_or(mac_or(
        "there is no llama-server download for Macs with an Intel processor",
        "there is no llama-server download for this kind of PC",
    ))?;
    fetch_into(&base, &asset, &url(&asset), on_progress).await
}

/// [`ensure`] with the asset and address given (the test serves a small
/// archive from a local server).
pub async fn fetch_into(
    base: &Path,
    asset: &Asset,
    url: &str,
    on_progress: OnProgress<'_>,
) -> Result<PathBuf, String> {
    if let Some(p) = installed_in(base) {
        return Ok(p);
    }
    std::fs::create_dir_all(base)
        .map_err(|e| format!("Could not make {}: {e}.", base.display()))?;
    crate::hf_get::disk_check(base, asset.size * 4)?;
    let archive = base.join(asset.name);
    let dl = iwr_models::Downloader::builder(base)
        .build()
        .map_err(|e| format!("Could not start the download: {e}."))?;
    let pace = std::env::var(PACE_ENV)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|&p| p > 0);
    let started = std::time::Instant::now();
    dl.fetch_url(url, &archive, asset.size, asset.sha256, &mut |p| {
        if let iwr_models::ProgressEvent::Bytes { done, total } = p.event {
            on_progress(done, total);
            if let Some(pace) = pace {
                // Test hook only: blocks this download's thread a moment.
                std::thread::sleep(pace_wait(pace, done, started.elapsed()));
            }
        }
    })
    .await
    .map_err(|e| format!("The Local AI engine did not download. {}", plain(&e)))?;
    let (base2, archive2, kind) = (base.to_owned(), archive.clone(), asset.kind);
    let out = tokio::task::spawn_blocking(move || install(&base2, &archive2, kind))
        .await
        .map_err(|e| e.to_string())?;
    // The archive is only a means: keep the disk free whether or not it unpacked.
    let _ = std::fs::remove_file(&archive);
    out
}

fn plain(e: &iwr_models::DownloadError) -> String {
    if e.is_offline() {
        return "Cannot reach github.com. Check your internet connection.".into();
    }
    if e.is_hash_mismatch() {
        return "The file did not match the one iwannaread expects, so it was deleted. Try again."
            .into();
    }
    match e {
        iwr_models::DownloadError::Io { source, .. } => {
            format!("Could not save the file: {source}.")
        }
        _ => "Try again.".into(),
    }
}

/// Unpack `archive` and put the folder holding llama-server at
/// `install_dir(base)`; the folder appears whole or not at all.
pub fn install(base: &Path, archive: &Path, kind: Kind) -> Result<PathBuf, String> {
    let staging = base.join(format!("{TAG}.partial"));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let result = unpack(archive, kind, &staging).and_then(|()| {
        let from = find_server_dir(&staging)
            .ok_or_else(|| format!("{} has no {}.", archive.display(), server_name()))?;
        let dest = install_dir(base);
        let _ = std::fs::remove_dir_all(&dest);
        std::fs::rename(&from, &dest).map_err(|e| format!("Could not install the engine: {e}."))?;
        Ok(dest.join(server_name()))
    });
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// The folder under `root` (at most one level down) that holds the server.
fn find_server_dir(root: &Path) -> Option<PathBuf> {
    let name = server_name();
    if root.join(name).is_file() {
        return Some(root.to_owned());
    }
    std::fs::read_dir(root)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.join(name).is_file())
}

/// Unpack `archive` into `dest`. Entries that would land outside `dest` are
/// refused (the zip reader's `enclosed_name`, the tar reader's own check).
pub fn unpack(archive: &Path, kind: Kind, dest: &Path) -> Result<(), String> {
    let f = std::fs::File::open(archive).map_err(|e| format!("{}: {e}", archive.display()))?;
    match kind {
        Kind::Zip => {
            let mut z = zip::ZipArchive::new(f).map_err(|e| format!("not a zip: {e}"))?;
            for i in 0..z.len() {
                let mut entry = z.by_index(i).map_err(|e| e.to_string())?;
                let Some(rel) = entry.enclosed_name() else {
                    return Err(format!(
                        "the archive has an unsafe path: {:?}",
                        entry.name()
                    ));
                };
                let out = dest.join(rel);
                if entry.is_dir() {
                    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
                    continue;
                }
                if let Some(parent) = out.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                let mut w = std::fs::File::create(&out).map_err(|e| e.to_string())?;
                std::io::copy(&mut entry, &mut w).map_err(|e| e.to_string())?;
                #[cfg(unix)]
                if let Some(mode) = entry.unix_mode() {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode));
                }
            }
            Ok(())
        }
        Kind::TarGz => {
            let mut t = tar::Archive::new(flate2::read::GzDecoder::new(f));
            t.set_preserve_permissions(true);
            t.unpack(dest).map_err(|e| format!("not a tar.gz: {e}"))
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::io::Write;

    fn sha(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        let mut s = String::new();
        for b in Sha256::digest(bytes) {
            s.push_str(&format!("{b:02x}"));
        }
        s
    }

    fn zip_with(name: &str) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            z.start_file(name, o).unwrap();
            z.write_all(b"server").unwrap();
            z.start_file("ggml-base.dll", o).unwrap();
            z.write_all(b"lib").unwrap();
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    fn targz_with(dir: &str, name: &str) -> Vec<u8> {
        let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut t = tar::Builder::new(gz);
        for (n, body) in [(name, &b"server"[..]), ("libggml.1.dylib", &b"lib"[..])] {
            let mut h = tar::Header::new_gnu();
            h.set_size(body.len() as u64);
            h.set_mode(0o755);
            h.set_cksum();
            t.append_data(&mut h, format!("{dir}/{n}"), body).unwrap();
        }
        t.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn the_test_pace_waits_only_when_ahead_and_never_long() {
        use std::time::Duration;
        // 4 MB at 1 MB/s, 1 s in: ahead, but waits a second at most.
        assert_eq!(
            pace_wait(1_000_000, 4_000_000, Duration::from_secs(1)),
            Duration::from_secs(1)
        );
        assert_eq!(
            pace_wait(1_000_000, 1_500_000, Duration::from_secs(1)),
            Duration::from_millis(500)
        );
        // Behind the pace: no wait.
        assert_eq!(
            pace_wait(1_000_000, 1_000_000, Duration::from_secs(2)),
            Duration::ZERO
        );
    }

    #[test]
    fn the_pin_names_an_asset_per_os() {
        assert_eq!(asset_for("windows", "x86_64"), Some(WINDOWS_VULKAN_X64));
        assert_eq!(asset_for("macos", "aarch64"), Some(MACOS_ARM64));
        assert_eq!(asset_for("linux", "x86_64"), None);
        assert_eq!(asset_for("linux", "aarch64"), None);
        assert_eq!(asset_for("macos", "x86_64"), None);
        assert_eq!(
            url(&WINDOWS_VULKAN_X64),
            "https://github.com/ggml-org/llama.cpp/releases/download/b13007/llama-b13007-bin-win-vulkan-x64.zip"
        );
        for a in [WINDOWS_VULKAN_X64, MACOS_ARM64] {
            assert!(a.name.contains(TAG), "{}", a.name);
            assert_eq!(a.sha256.len(), 64);
        }
    }

    #[test]
    fn a_flat_zip_and_a_folder_in_a_tarball_both_install_the_server_folder_whole() {
        let name = server_name();
        let t = tempfile::tempdir().unwrap();
        let zip_path = t.path().join("a.zip");
        std::fs::write(&zip_path, zip_with(name)).unwrap();
        let base = t.path().join("base1");
        std::fs::create_dir_all(&base).unwrap();
        let p = install(&base, &zip_path, Kind::Zip).unwrap();
        assert_eq!(p, base.join(TAG).join(name));
        assert!(base.join(TAG).join("ggml-base.dll").is_file());
        assert_eq!(installed_in(&base), Some(p));
        assert!(!base.join(format!("{TAG}.partial")).exists());

        let tgz = t.path().join("a.tar.gz");
        std::fs::write(&tgz, targz_with("llama-b13007", name)).unwrap();
        let base = t.path().join("base2");
        std::fs::create_dir_all(&base).unwrap();
        let p = install(&base, &tgz, Kind::TarGz).unwrap();
        assert_eq!(p, base.join(TAG).join(name));
        assert!(base.join(TAG).join("libggml.1.dylib").is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&p).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111, "{mode:o}");
        }
    }

    #[test]
    fn an_archive_without_the_server_installs_nothing() {
        let t = tempfile::tempdir().unwrap();
        let tgz = t.path().join("a.tar.gz");
        std::fs::write(&tgz, targz_with("x", "llama-cli")).unwrap();
        let err = install(t.path(), &tgz, Kind::TarGz).unwrap_err();
        assert!(err.contains(server_name()), "{err}");
        assert!(installed_in(t.path()).is_none());
        assert!(!t.path().join(format!("{TAG}.partial")).exists());
    }

    #[test]
    fn a_zip_entry_that_climbs_out_is_refused() {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            z.start_file("../evil.dll", zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(b"x").unwrap();
            z.finish().unwrap();
        }
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("a.zip");
        std::fs::write(&p, buf.into_inner()).unwrap();
        let dest = t.path().join("d");
        std::fs::create_dir_all(&dest).unwrap();
        assert!(unpack(&p, Kind::Zip, &dest).is_err());
        assert!(!t.path().join("evil.dll").exists());
    }

    #[tokio::test]
    async fn ensure_downloads_checks_unpacks_and_the_next_call_downloads_nothing() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let body = zip_with(server_name());
        let want = sha(&body);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let served = body.clone();
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let h2 = hits.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let mut buf = vec![0u8; 4096];
                let _ = s.read(&mut buf).await;
                h2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    served.len()
                );
                let _ = s.write_all(head.as_bytes()).await;
                let _ = s.write_all(&served).await;
                let _ = s.shutdown().await;
            }
        });
        let asset = Asset {
            name: "x.zip",
            sha256: Box::leak(want.into_boxed_str()),
            size: body.len() as u64,
            kind: Kind::Zip,
        };
        let t = tempfile::tempdir().unwrap();
        let url = format!("http://127.0.0.1:{port}/x.zip");
        let mut seen = 0;
        let p = fetch_into(t.path(), &asset, &url, &mut |done, total| {
            assert!(done <= total);
            seen = done;
        })
        .await
        .unwrap();
        assert_eq!(seen, body.len() as u64);
        assert!(p.is_file());
        assert!(!t.path().join("x.zip").exists(), "the archive is removed");
        let again = fetch_into(t.path(), &asset, &url, &mut |_, _| {})
            .await
            .unwrap();
        assert_eq!(again, p);
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);

        // A body that is not the pinned one is refused, and nothing is installed.
        let bad = Asset {
            sha256: Box::leak(sha(b"other").into_boxed_str()),
            ..asset
        };
        let t2 = tempfile::tempdir().unwrap();
        let err = fetch_into(t2.path(), &bad, &url, &mut |_, _| {})
            .await
            .unwrap_err();
        assert!(err.contains("did not match"), "{err}");
        assert!(installed_in(t2.path()).is_none());
    }
}
