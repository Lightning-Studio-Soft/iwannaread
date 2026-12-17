//! Re-hash installed files against the manifest.

use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::install::{file_path, partial_path};
use crate::manifest::{FileEntry, ModelEntry};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileState {
    /// Size and SHA-256 match.
    Ok,
    Missing,
    /// Not installed, but a resumable `.partial` of this many bytes exists.
    Partial {
        bytes: u64,
    },
    WrongSize {
        actual: u64,
    },
    HashMismatch {
        actual: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileReport {
    pub file: FileEntry,
    pub path: PathBuf,
    pub state: FileState,
}

/// The model as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelState {
    /// Every file present and verified.
    Installed,
    /// No file present (partials may exist).
    NotInstalled,
    /// Some files verified, others missing.
    Incomplete,
    /// At least one file has the wrong size or hash.
    Corrupt,
}

impl ModelState {
    pub fn of(reports: &[FileReport]) -> Self {
        let ok = reports.iter().filter(|r| r.state == FileState::Ok).count();
        let bad = reports.iter().any(|r| {
            matches!(
                r.state,
                FileState::WrongSize { .. } | FileState::HashMismatch { .. }
            )
        });
        if bad {
            ModelState::Corrupt
        } else if ok == reports.len() {
            ModelState::Installed
        } else if ok == 0 {
            ModelState::NotInstalled
        } else {
            ModelState::Incomplete
        }
    }
}

/// SHA-256 of the first `len` bytes of `path` (all of it when `len` is None).
pub fn sha256_file(path: &Path, len: Option<u64>) -> std::io::Result<(Sha256, u64)> {
    let f = std::fs::File::open(path)?;
    let mut reader: Box<dyn Read> = match len {
        Some(n) => Box::new(f.take(n)),
        None => Box::new(f),
    };
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((hasher, total))
}

/// Check one installed file: size first (cheap), then the full hash.
pub fn verify_file(path: &Path, file: &FileEntry) -> std::io::Result<FileState> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.len() != file.size => Ok(FileState::WrongSize { actual: meta.len() }),
        Ok(_) => {
            let (hasher, _) = sha256_file(path, None)?;
            let actual = crate::hex(&hasher.finalize());
            Ok(if actual == file.sha256 {
                FileState::Ok
            } else {
                FileState::HashMismatch { actual }
            })
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            match std::fs::metadata(partial_path(path)) {
                Ok(p) => Ok(FileState::Partial { bytes: p.len() }),
                Err(_) => Ok(FileState::Missing),
            }
        }
        Err(e) => Err(e),
    }
}

/// Re-hash every file of `model` under `root`. Blocking; large models take
/// seconds (run it off the UI thread).
pub fn verify_model(root: &Path, model: &ModelEntry) -> std::io::Result<Vec<FileReport>> {
    model
        .files
        .iter()
        .map(|f| {
            let path = file_path(root, model, f);
            let state = verify_file(&path, f)?;
            Ok(FileReport {
                file: f.clone(),
                path,
                state,
            })
        })
        .collect()
}
