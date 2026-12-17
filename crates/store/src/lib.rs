//! Persistence for iwannaread.
//!
//! - [`tm`]: the SQLite translation memory, keyed on NFKC-normalised text with
//!   OCR confusables folded only in the key ([`normalize`]).
//! - [`settings`]: the versioned `config.toml` with the eight top-level
//!   settings from the design report and everything else under `advanced`.
//! - [`profiles`]: per-game anchor, geometry, OCR region and style overrides.
//! - [`secrets`]: API keys in the OS keyring (Secret Service on Linux).
//!
//! Files are written atomically (temp file in the same directory, fsync,
//! rename, fsync of the directory), so a crash never leaves a half-written
//! config behind. Paths follow XDG on Linux and the platform conventions
//! elsewhere ([`paths`]).

pub mod atomic;
pub mod glossary;
pub mod normalize;
pub mod paths;
pub mod preset;
pub mod profiles;
pub mod secrets;
pub mod settings;
pub mod tm;

pub use preset::{PresetRegion, PresetSpec};
pub use profiles::{
    AnchorMode, GameId, GameProfile, MonitorLayout, OutputDesc, ProfileError, ProfileKey,
    ProfileStore, StyleOverrides,
};
pub use secrets::{KeySource, SecretError, SecretStore};
pub use settings::{
    Advanced, Background, Console, DisplayMode, Engine, LoadReport, LocalWay, Phone, Preset,
    Provider, ReadOn, SETTINGS_VERSION, Settings, SettingsError, ShowOriginal,
};
pub use tm::{TmEntry, TmError, TmKey, TranslationMemory};

/// Milliseconds since the Unix epoch, the timestamp unit used in every store.
/// A clock before 1970 reads as 0 rather than failing.
pub fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}
