//! Where models are installed.

use std::path::{Path, PathBuf};

use crate::manifest::{FileEntry, ModelEntry};

/// Environment variable that overrides the models directory (tests, CI, and
/// users who keep models on another disk).
pub const MODELS_DIR_ENV: &str = "IWR_MODELS_DIR";

/// `$IWR_MODELS_DIR`, else `$XDG_DATA_HOME/iwannaread/models` on Linux,
/// `%LOCALAPPDATA%\iwannaread\models` on Windows and
/// `~/Library/Application Support/iwannaread/models` on macOS.
pub fn default_models_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os(MODELS_DIR_ENV).filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    dirs::data_local_dir().map(|d| d.join("iwannaread").join("models"))
}

/// `<root>/<id>/<revision>`: a new revision installs beside the old one, so
/// an update never pulls a file out from under a running session.
pub fn model_dir(root: &Path, model: &ModelEntry) -> PathBuf {
    root.join(&model.id).join(&model.revision)
}

/// The installed location of one file.
pub fn file_path(root: &Path, model: &ModelEntry, file: &FileEntry) -> PathBuf {
    let mut p = model_dir(root, model);
    for part in file.path.split('/') {
        p.push(part);
    }
    p
}

/// The in-progress download next to the final path.
pub fn partial_path(final_path: &Path) -> PathBuf {
    let mut s = final_path.as_os_str().to_owned();
    s.push(".partial");
    PathBuf::from(s)
}
