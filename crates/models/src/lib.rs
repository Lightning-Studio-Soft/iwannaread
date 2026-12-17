//! Models for iwannaread: the `models.toml` manifest, the licence gate, and a
//! downloader that resumes, verifies and installs atomically.
//!
//! The design report ("Signed per-OS installers ship the app; models download
//! on demand"): models live outside every package. The manifest records each
//! model's repository, full commit hash, files with size and SHA-256, SPDX
//! licence and commercial-use flag. The downloader:
//!
//! 1. resolves Hugging Face first, then mirrors;
//! 2. streams to a `.partial` file with HTTP Range resume;
//! 3. verifies the SHA-256;
//! 4. renames atomically into the platform data directory.
//!
//! Installed files live at `<models dir>/<id>/<revision>/<path>`
//! ([`install::file_path`]); the models dir is `$XDG_DATA_HOME/iwannaread/models`
//! by default ([`install::default_models_dir`]).

pub mod download;
pub mod install;
pub mod licence;
pub mod manifest;
pub mod remote;
pub mod verify;

pub use download::{DownloadError, Downloader, DownloaderBuilder, Progress, ProgressEvent};
pub use install::{default_models_dir, file_path, model_dir};
pub use licence::{LicenceReport, check_licences};
pub use manifest::{FileEntry, Manifest, ManifestError, ModelEntry, Purpose};
pub use verify::{FileState, ModelState, verify_model};

/// Lower-case hex of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}
