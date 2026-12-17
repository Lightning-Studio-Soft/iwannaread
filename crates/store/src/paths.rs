//! Where iwannaread keeps its files.
//!
//! | What | Linux | Windows | macOS |
//! |---|---|---|---|
//! | `config.toml`, `profiles.toml` | `$XDG_CONFIG_HOME/iwannaread` (`~/.config`) | `%APPDATA%\iwannaread` | `~/Library/Application Support/iwannaread` |
//! | `tm.sqlite3` | `$XDG_DATA_HOME/iwannaread` (`~/.local/share`) | `%LOCALAPPDATA%\iwannaread` | `~/Library/Application Support/iwannaread` |
//!
//! The `dirs` crate reads the XDG variables at call time and ignores relative
//! values, as the XDG spec requires.

use std::path::PathBuf;

/// The directory name under each base directory.
pub const APP_DIR: &str = "iwannaread";

/// `$XDG_CONFIG_HOME/iwannaread`, or the platform equivalent.
pub fn config_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join(APP_DIR))
}

/// `$XDG_DATA_HOME/iwannaread`, or the platform's local (non-roaming) data dir.
pub fn data_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join(APP_DIR))
}

/// `$XDG_CONFIG_HOME/iwannaread/config.toml`.
pub fn settings_file() -> Option<PathBuf> {
    config_dir().map(|d| d.join("config.toml"))
}

/// `$XDG_CONFIG_HOME/iwannaread/profiles.toml`.
pub fn profiles_file() -> Option<PathBuf> {
    config_dir().map(|d| d.join("profiles.toml"))
}

/// `$XDG_DATA_HOME/iwannaread/tm.sqlite3`. The translation memory is user data
/// (a replayed backlog never costs a second call), not a disposable cache.
pub fn translation_memory_file() -> Option<PathBuf> {
    data_dir().map(|d| d.join("tm.sqlite3"))
}
