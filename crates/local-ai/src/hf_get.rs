//! Downloading a model from Hugging Face through the app's downloader
//! (`iwr-models`: resume, 429 back-off, SHA-256), pinned to a commit, with a
//! small manifest of what was downloaded so that "Remove the model" can delete
//! the files and the manifest line.
//!
//! Files land in `<models dir>/hf/<owner>--<name>/<commit>/<path in the repo>`.
//! The manifest is `<models dir>/hf-downloads.jsonl`, one line per file:
//! repo, commit, file, size, SHA-256, where it is, when.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iwr_models::download::{AttemptError, ProgressEvent};
use iwr_models::{DownloadError, Downloader, FileEntry, ModelEntry, Purpose};
use serde::{Deserialize, Serialize};

use crate::hf::{Choice, Hub, Repo, safe_path, size_text, valid_repo};

pub const MANIFEST: &str = "hf-downloads.jsonl";
/// A download may not leave less than this free on the disk.
pub const MIN_FREE: u64 = 2 * 1024 * 1024 * 1024;

/// One downloaded file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub repo: String,
    pub rev: String,
    /// Path in the repo.
    pub file: String,
    /// The model's first file (the file llama-server is started on): files of
    /// a split model share it.
    pub group: String,
    pub size: u64,
    pub sha256: String,
    /// Where it is, under the models dir, `/`-separated.
    pub path: String,
    /// Unix seconds.
    pub at: u64,
}

impl Entry {
    pub fn full_path(&self, root: &Path) -> PathBuf {
        let mut p = root.to_path_buf();
        p.extend(self.path.split('/'));
        p
    }
    fn same_model(&self, o: &Entry) -> bool {
        (&self.repo, &self.rev, &self.group) == (&o.repo, &o.rev, &o.group)
    }
}

/// What the manifest holds. Lines that do not read, or point outside the
/// models dir, are ignored.
pub fn load(root: &Path) -> Vec<Entry> {
    let Ok(text) = std::fs::read_to_string(root.join(MANIFEST)) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|l| serde_json::from_str::<Entry>(l).ok())
        .filter(|e| valid_repo(&e.repo) && safe_path(&e.path) && safe_path(&e.file))
        .collect()
}

fn save(root: &Path, entries: &[Entry]) -> Result<(), String> {
    let mut text = String::new();
    for e in entries {
        text.push_str(&serde_json::to_string(e).map_err(|e| e.to_string())?);
        text.push('\n');
    }
    std::fs::create_dir_all(root)
        .map_err(|e| format!("could not write {}: {e}", root.display()))?;
    let tmp = root.join(format!("{MANIFEST}.tmp"));
    std::fs::write(&tmp, text)
        .map_err(|e| format!("could not write the list of downloads: {e}"))?;
    std::fs::rename(&tmp, root.join(MANIFEST))
        .map_err(|e| format!("could not write the list of downloads: {e}"))
}

/// The downloaded models, each as its main file's entry (a split model once).
pub fn models(root: &Path) -> Vec<Entry> {
    let all = load(root);
    all.iter()
        .filter(|e| e.file == e.group)
        .filter(|e| e.full_path(root).is_file())
        .cloned()
        .collect()
}

/// Free bytes on the disk that holds `path` (or its nearest folder that exists).
#[cfg(unix)]
#[allow(clippy::useless_conversion)] // statvfs fields are u32 on some Unixes, u64 on Linux
pub fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let mut p = path;
    while !p.exists() {
        p = p.parent()?;
    }
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
    // SAFETY: `c` is a valid NUL-terminated path and `st` is plain data that
    // statvfs fills in; it is read only when statvfs reports success.
    unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(c.as_ptr(), &mut st) == 0)
            .then(|| u64::from(st.f_bavail).saturating_mul(u64::from(st.f_frsize)))
    }
}

/// Free bytes on the disk that holds `path` (or its nearest folder that exists).
#[cfg(windows)]
pub fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut p = path;
    while !p.exists() {
        p = p.parent()?;
    }
    let wide: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0u64;
    // SAFETY: `wide` is NUL-terminated and outlives the call; the two pointers we do not want
    // are null, which the function allows; `free` is plain data written on success.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

#[cfg(not(any(unix, windows)))]
pub fn free_bytes(_path: &Path) -> Option<u64> {
    None
}

/// Whether `need` more bytes leave at least [`MIN_FREE`] on the disk of `root`.
pub fn disk_check(root: &Path, need: u64) -> Result<(), String> {
    disk_check_with(free_bytes(root), need)
}

pub fn disk_check_with(free: Option<u64>, need: u64) -> Result<(), String> {
    match free {
        Some(free) if free.saturating_sub(need) < MIN_FREE => Err(format!(
            "Not enough room on the disk: this model needs {}, and {} must stay free. {} is free now.",
            size_text(need),
            size_text(MIN_FREE),
            size_text(free)
        )),
        _ => Ok(()),
    }
}

/// How far a download is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Bytes {
        done: u64,
        total: u64,
    },
    /// Hugging Face asked for a pause (or a failed try is repeated after one).
    Waiting {
        secs: u64,
        rate_limited: bool,
    },
    Verifying,
}

fn folder_id(repo: &str) -> String {
    format!("hf/{}", repo.replace('/', "--"))
}

/// Download `choice` of `repo` (every part of it), pinned to `repo.rev`;
/// returns the first file's path. Needs room first ([`disk_check`]).
pub async fn download(
    hub: &Hub,
    root: &Path,
    repo: &Repo,
    choice: &Choice,
    mut on: impl FnMut(Event) + Send,
) -> Result<PathBuf, String> {
    if !valid_repo(&repo.id) || choice.files.iter().any(|f| !safe_path(&f.path)) {
        return Err("That is not a model Hugging Face can give.".into());
    }
    let have: u64 = choice
        .files
        .iter()
        .map(|f| {
            let p = file_path(root, &repo.id, &repo.rev, &f.path);
            let mut part = p.clone().into_os_string();
            part.push(".partial");
            [p, PathBuf::from(part)]
                .iter()
                .filter_map(|p| std::fs::metadata(p).ok())
                .map(|m| m.len().min(f.size))
                .max()
                .unwrap_or(0)
        })
        .sum();
    disk_check(root, choice.bytes.saturating_sub(have))?;

    let entry = ModelEntry {
        id: folder_id(&repo.id),
        repo: repo.id.clone(),
        revision: repo.rev.clone(),
        license: if repo.licence.is_empty() {
            "unknown".into()
        } else {
            repo.licence.clone()
        },
        commercial_use: false,
        default_download: false,
        purpose: Purpose::Translate,
        requires: Vec::new(),
        description: String::new(),
        files: choice
            .files
            .iter()
            .map(|f| FileEntry {
                path: f.path.clone(),
                size: f.size,
                sha256: f.sha256.clone(),
            })
            .collect(),
    };
    let mut b = Downloader::builder(root).endpoints([hub.endpoint()]);
    if let Some(t) = hub.token() {
        b = b.bearer(t.expose());
    }
    let dl = b.build().map_err(|e| e.to_string())?;
    let sizes: Vec<u64> = choice.files.iter().map(|f| f.size).collect();
    let total = choice.bytes;
    let mut progress = move |p: &iwr_models::Progress<'_>| {
        let before: u64 = sizes.iter().take(p.file_index.saturating_sub(1)).sum();
        match &p.event {
            ProgressEvent::Bytes { done, .. } => on(Event::Bytes {
                done: before + done,
                total,
            }),
            ProgressEvent::Waiting {
                delay,
                rate_limited,
                ..
            } => on(Event::Waiting {
                secs: delay.as_secs().max(1),
                rate_limited: *rate_limited,
            }),
            ProgressEvent::Verifying => on(Event::Verifying),
            ProgressEvent::AlreadyInstalled | ProgressEvent::Installed { .. } => on(Event::Bytes {
                done: before
                    + sizes
                        .get(p.file_index.saturating_sub(1))
                        .copied()
                        .unwrap_or(0),
                total,
            }),
            _ => {}
        }
    };
    let paths = dl
        .fetch_model(&entry, &mut progress)
        .await
        .map_err(|e| plain_error(&e))?;
    let group = choice.main_file().path.clone();
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut all = load(root);
    let added: Vec<Entry> = choice
        .files
        .iter()
        .map(|f| Entry {
            repo: repo.id.clone(),
            rev: repo.rev.clone(),
            file: f.path.clone(),
            group: group.clone(),
            size: f.size,
            sha256: f.sha256.clone(),
            path: format!("{}/{}/{}", folder_id(&repo.id), repo.rev, f.path),
            at,
        })
        .collect();
    all.retain(|e| !added.iter().any(|a| a.same_model(e)));
    all.extend(added);
    save(root, &all)?;
    paths
        .into_iter()
        .next()
        .ok_or_else(|| "nothing was downloaded".into())
}

fn file_path(root: &Path, repo: &str, rev: &str, file: &str) -> PathBuf {
    let mut p = root.join(folder_id(repo));
    p.push(rev);
    p.extend(file.split('/'));
    p
}

/// A download error in plain words.
pub fn plain_error(e: &DownloadError) -> String {
    if e.is_offline() {
        return "Cannot reach Hugging Face. Check your internet connection.".into();
    }
    if e.is_hash_mismatch() {
        return "The file did not match what Hugging Face lists, so it was deleted. Try again."
            .into();
    }
    if e.is_rate_limited() {
        return "Hugging Face is limiting downloads right now. Try again in a few minutes, or sign in to raise the limit.".into();
    }
    if e.attempts()
        .iter()
        .any(|(_, a)| matches!(a, AttemptError::Status(401 | 403)))
    {
        return "Hugging Face wants you signed in for this one, and to have accepted its terms on huggingface.co.".into();
    }
    if e.attempts()
        .iter()
        .any(|(_, a)| matches!(a, AttemptError::Status(404)))
    {
        return "Hugging Face no longer has that file.".into();
    }
    match e {
        DownloadError::Busy { .. } => "That model is already being downloaded.".into(),
        DownloadError::Io { source, .. } => format!("Could not save the file: {source}."),
        _ => "The download failed. Try again.".into(),
    }
}

/// Delete a downloaded model: all its files, and its lines in the manifest.
/// `main` is the path of its first file. Returns how many files were deleted.
pub fn remove(root: &Path, main: &Path) -> Result<usize, String> {
    let all = load(root);
    let Some(hit) = all.iter().find(|e| e.full_path(root) == main) else {
        return Err("That model was not downloaded by iwannaread, so it is left alone.".into());
    };
    let hit = hit.clone();
    let mut deleted = 0;
    for e in all.iter().filter(|e| e.same_model(&hit)) {
        let p = e.full_path(root);
        match std::fs::remove_file(&p) {
            Ok(()) => deleted += 1,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(format!("Could not delete {}: {err}", e.file)),
        }
        prune(root, &p);
    }
    let rest: Vec<Entry> = all.into_iter().filter(|e| !e.same_model(&hit)).collect();
    save(root, &rest)?;
    Ok(deleted)
}

/// Remove the folders `file` leaves empty, up to (not including) `root`.
fn prune(root: &Path, file: &Path) {
    let mut dir = file.parent();
    while let Some(d) = dir {
        if d == root || !d.starts_with(root) {
            break;
        }
        // The downloader's lock file is not a model.
        let _ = std::fs::remove_file(d.join(".lock"));
        if std::fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
}

/// How long to wait text for the Settings line.
pub fn wait_text(secs: u64, rate_limited: bool) -> String {
    let d = Duration::from_secs(secs);
    if rate_limited {
        format!(
            "Hugging Face asked for a pause: trying again in {} s.",
            d.as_secs()
        )
    } else {
        format!("The connection dropped: trying again in {} s.", d.as_secs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(root: &Path, file: &str, group: &str) -> Entry {
        Entry {
            repo: "o/r".into(),
            rev: "a".repeat(40),
            file: file.into(),
            group: group.into(),
            size: 4,
            sha256: "0".repeat(64),
            path: format!("hf/o--r/{}/{file}", "a".repeat(40)),
            at: 1,
        }
        .tap(|e| {
            let p = e.full_path(root);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"GGUF").unwrap();
        })
    }

    trait Tap: Sized {
        fn tap(self, f: impl FnOnce(&Self)) -> Self {
            f(&self);
            self
        }
    }
    impl Tap for Entry {}

    #[test]
    fn remove_deletes_the_files_and_the_manifest_line_and_nothing_else() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let a = entry(root, "m-00001-of-00002.gguf", "m-00001-of-00002.gguf");
        let b = entry(root, "m-00002-of-00002.gguf", "m-00001-of-00002.gguf");
        let c = Entry {
            repo: "o/other".into(),
            path: "hf/o--other/x/y.gguf".into(),
            file: "y.gguf".into(),
            group: "y.gguf".into(),
            ..a.clone()
        };
        std::fs::create_dir_all(root.join("hf/o--other/x")).unwrap();
        std::fs::write(root.join("hf/o--other/x/y.gguf"), b"GGUF").unwrap();
        save(root, &[a.clone(), b.clone(), c.clone()]).unwrap();
        // A file the user put there, never listed.
        std::fs::write(root.join("mine.gguf"), b"GGUF").unwrap();
        assert_eq!(models(root).len(), 2);

        assert_eq!(remove(root, &a.full_path(root)).unwrap(), 2);
        assert!(!a.full_path(root).exists() && !b.full_path(root).exists());
        assert!(!root.join("hf/o--r").exists(), "empty folders go too");
        assert_eq!(load(root), vec![c.clone()]);
        assert!(root.join("hf/o--other/x/y.gguf").exists());
        assert!(root.join("mine.gguf").exists());
        let manifest = std::fs::read_to_string(root.join(MANIFEST)).unwrap();
        assert_eq!(manifest.lines().count(), 1);
        // Not ours: refused.
        assert!(remove(root, &root.join("mine.gguf")).is_err());
        assert!(root.join("mine.gguf").exists());
    }

    #[test]
    fn a_manifest_line_cannot_point_outside_the_models_folder() {
        let t = tempfile::tempdir().unwrap();
        let bad = r#"{"repo":"o/r","rev":"a","file":"x","group":"x","size":1,"sha256":"","path":"../../etc/passwd","at":1}"#;
        std::fs::write(t.path().join(MANIFEST), format!("{bad}\nnot json\n")).unwrap();
        assert!(load(t.path()).is_empty());
    }

    #[test]
    fn the_disk_check_keeps_two_gigabytes_free() {
        let gb = 1_000_000_000;
        assert!(disk_check_with(Some(10 * gb), 4 * gb).is_ok());
        let e = disk_check_with(Some(5 * gb), 4 * gb).unwrap_err();
        assert!(
            e.contains("needs 4.0 GB") && e.contains("2.1 GB must stay free"),
            "{e}"
        );
        assert!(
            disk_check_with(None, 99 * gb).is_ok(),
            "unknown: do not block"
        );
        #[cfg(unix)]
        assert!(free_bytes(Path::new("/tmp/does/not/exist")).is_some());
    }
}
