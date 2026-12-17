//! Per-game profiles: where the panel goes and how it looks, per game and
//! monitor layout.
//!
//! The design report: "Store the anchor, geometry, region and style per game,
//! keyed by executable or window class and monitor layout, in logical units
//! relative to the game window." Profiles live in
//! `$XDG_CONFIG_HOME/iwannaread/profiles.toml` ([`crate::paths::profiles_file`]),
//! written atomically on every change. One process owns the file; a second
//! writer would win or lose whole files, never corrupt one.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use iwr_core::Rect;
use serde::{Deserialize, Serialize};

use crate::atomic::write_atomic;
use crate::now_unix_ms;
use crate::settings::{DisplayMode, ShowOriginal};

/// Version of `profiles.toml`.
pub const PROFILES_VERSION: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("could not read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("could not write {path}: {source}")]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("profiles file is not valid: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("could not serialise profiles: {0}")]
    Serialize(#[from] toml::ser::Error),
    #[error("profiles file is version {found}, newer than this build understands ({supported})")]
    TooNew { found: u32, supported: u32 },
    #[error("{0} must be finite with a non-negative size")]
    InvalidGeometry(&'static str),
    #[error("a game id must not be empty")]
    EmptyGameId,
}

/// Which game a profile is for. [`GameId::from_window`] picks the most
/// specific identity available.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GameId {
    /// The executable's file name (`game.exe` under Wine/Proton), without its
    /// directory, so a moved install keeps its profile.
    Executable(String),
    /// X11 `WM_CLASS` (instance or class name).
    WindowClass(String),
    /// Wayland `app_id`.
    AppId(String),
    /// A console through a capture card. No window tells its games apart, so
    /// one profile holds the mirror's place and the area.
    Console(String),
}

impl GameId {
    /// Prefer the executable, then the window class, then the app id. Blank
    /// values are skipped; `None` if all are blank.
    pub fn from_window(
        executable: Option<&str>,
        window_class: Option<&str>,
        app_id: Option<&str>,
    ) -> Option<Self> {
        fn clean(s: Option<&str>) -> Option<&str> {
            s.map(str::trim).filter(|s| !s.is_empty())
        }
        if let Some(exe) = clean(executable) {
            let name = exe.rsplit(['/', '\\']).next().unwrap_or(exe).trim();
            if !name.is_empty() {
                return Some(GameId::Executable(name.to_owned()));
            }
        }
        if let Some(class) = clean(window_class) {
            return Some(GameId::WindowClass(class.to_owned()));
        }
        clean(app_id).map(|id| GameId::AppId(id.to_owned()))
    }

    /// A stable string form, e.g. `exe:game.exe`; also the translation-memory
    /// game id.
    pub fn as_key(&self) -> String {
        match self {
            GameId::Executable(s) => format!("exe:{s}"),
            GameId::WindowClass(s) => format!("class:{s}"),
            GameId::AppId(s) => format!("app:{s}"),
            GameId::Console(s) => format!("console:{s}"),
        }
    }

    fn value(&self) -> &str {
        match self {
            GameId::Executable(s)
            | GameId::WindowClass(s)
            | GameId::AppId(s)
            | GameId::Console(s) => s,
        }
    }
}

/// One output, as the compositor reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct OutputDesc {
    /// Connector name, e.g. `DP-1`.
    pub name: String,
    /// Position and size in the global logical space.
    pub logical: Rect,
    pub scale: f32,
}

/// A fingerprint of the monitor arrangement, e.g.
/// `DP-1:2560x1440@1.25+0+0;HDMI-A-1:1920x1080@1+2560+0`. Outputs are sorted,
/// so the order the compositor lists them in does not matter.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MonitorLayout(pub String);

impl MonitorLayout {
    pub fn from_outputs(outputs: &[OutputDesc]) -> Self {
        let mut parts: Vec<String> = outputs
            .iter()
            .map(|o| {
                format!(
                    "{}:{}x{}@{}+{}+{}",
                    o.name.trim(),
                    o.logical.width.round() as i64,
                    o.logical.height.round() as i64,
                    // Two decimals: 1.25 and 1.5 stay distinct, float noise does not.
                    (o.scale * 100.0).round() / 100.0,
                    o.logical.x.round() as i64,
                    o.logical.y.round() as i64,
                )
            })
            .collect();
        parts.sort();
        MonitorLayout(parts.join(";"))
    }
}

/// A profile's identity.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProfileKey {
    pub game: GameId,
    pub monitor_layout: MonitorLayout,
}

/// The three anchor modes in one control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AnchorMode {
    /// "Stay where I put it."
    #[default]
    Stay,
    /// "Follow the game window."
    Follow,
    /// "Cover the source text."
    Cover,
}

/// Per-game style; `None` means "use the global setting".
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StyleOverrides {
    pub mode: Option<DisplayMode>,
    pub text_size: Option<f32>,
    pub background_opacity: Option<f32>,
    pub font: Option<String>,
    pub show_original: Option<ShowOriginal>,
}

/// What is remembered per game. Rectangles are in logical units relative to
/// the game window's top-left corner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameProfile {
    #[serde(default)]
    pub anchor: AnchorMode,
    pub panel: Rect,
    #[serde(default)]
    pub ocr_region: Option<Rect>,
    #[serde(default)]
    pub style: StyleOverrides,
    /// Set by [`ProfileStore::put`].
    #[serde(default)]
    pub updated_unix_ms: i64,
}

impl GameProfile {
    pub fn new(anchor: AnchorMode, panel: Rect) -> Self {
        Self {
            anchor,
            panel,
            ocr_region: None,
            style: StyleOverrides::default(),
            updated_unix_ms: 0,
        }
    }

    fn validate(&self) -> Result<(), ProfileError> {
        let ok = |r: &Rect| {
            [r.x, r.y, r.width, r.height].iter().all(|v| v.is_finite())
                && r.width >= 0.0
                && r.height >= 0.0
        };
        if !ok(&self.panel) {
            return Err(ProfileError::InvalidGeometry("panel"));
        }
        if self.ocr_region.as_ref().is_some_and(|r| !ok(r)) {
            return Err(ProfileError::InvalidGeometry("ocr_region"));
        }
        let finite = |v: Option<f32>| v.is_none_or(f32::is_finite);
        if !finite(self.style.text_size) || !finite(self.style.background_opacity) {
            return Err(ProfileError::InvalidGeometry("style"));
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct ProfilesFile {
    version: u32,
    #[serde(default, rename = "profile")]
    profiles: Vec<ProfileRecord>,
}

#[derive(Serialize, Deserialize)]
struct ProfileRecord {
    game: GameId,
    monitor_layout: MonitorLayout,
    #[serde(flatten)]
    profile: GameProfile,
}

/// The profiles file, loaded into memory.
#[derive(Debug)]
pub struct ProfileStore {
    path: PathBuf,
    profiles: BTreeMap<ProfileKey, GameProfile>,
}

impl ProfileStore {
    /// Load `path`; a missing file is an empty store.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, ProfileError> {
        let path = path.into();
        let profiles = match std::fs::read_to_string(&path) {
            Ok(text) => parse(&text)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(source) => return Err(ProfileError::Read { path, source }),
        };
        Ok(Self { path, profiles })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The profile for exactly this game and monitor layout.
    pub fn get(&self, key: &ProfileKey) -> Option<&GameProfile> {
        self.profiles.get(key)
    }

    /// The profile for `game` on `layout`, or, if this layout has none, the
    /// game's most recently saved profile on any layout. Geometry is relative
    /// to the game window, so it carries over; the caller clamps it to the
    /// visible bounds.
    pub fn find(
        &self,
        game: &GameId,
        layout: &MonitorLayout,
    ) -> Option<(&ProfileKey, &GameProfile)> {
        let exact = ProfileKey {
            game: game.clone(),
            monitor_layout: layout.clone(),
        };
        if let Some((k, p)) = self.profiles.get_key_value(&exact) {
            return Some((k, p));
        }
        self.profiles
            .iter()
            .filter(|(k, _)| &k.game == game)
            .max_by_key(|(_, p)| p.updated_unix_ms)
    }

    /// Store `profile` under `key` and write the file. Stamps
    /// `updated_unix_ms`.
    pub fn put(&mut self, key: ProfileKey, mut profile: GameProfile) -> Result<(), ProfileError> {
        if key.game.value().trim().is_empty() {
            return Err(ProfileError::EmptyGameId);
        }
        profile.validate()?;
        // Strictly increasing within this store, so `find` has a clear "latest"
        // even when two puts land in the same millisecond.
        let newest = self
            .profiles
            .values()
            .map(|p| p.updated_unix_ms)
            .max()
            .unwrap_or(0);
        profile.updated_unix_ms = now_unix_ms().max(newest + 1);
        let previous = self.profiles.insert(key.clone(), profile);
        if let Err(e) = self.save() {
            // Keep memory and disk in agreement.
            match previous {
                Some(p) => self.profiles.insert(key, p),
                None => self.profiles.remove(&key),
            };
            return Err(e);
        }
        Ok(())
    }

    /// Delete a profile. Returns whether it existed.
    pub fn remove(&mut self, key: &ProfileKey) -> Result<bool, ProfileError> {
        match self.profiles.remove(key) {
            Some(p) => {
                if let Err(e) = self.save() {
                    self.profiles.insert(key.clone(), p);
                    return Err(e);
                }
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Every profile, ordered by game then layout.
    pub fn list(&self) -> impl Iterator<Item = (&ProfileKey, &GameProfile)> {
        self.profiles.iter()
    }

    pub fn len(&self) -> usize {
        self.profiles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.profiles.is_empty()
    }

    fn save(&self) -> Result<(), ProfileError> {
        let file = ProfilesFile {
            version: PROFILES_VERSION,
            profiles: self
                .profiles
                .iter()
                .map(|(k, p)| ProfileRecord {
                    game: k.game.clone(),
                    monitor_layout: k.monitor_layout.clone(),
                    profile: p.clone(),
                })
                .collect(),
        };
        let text = format!(
            "# iwannaread per-game profiles. Geometry is in logical units relative to the game window.\n{}",
            toml::to_string_pretty(&file)?
        );
        write_atomic(&self.path, text.as_bytes()).map_err(|source| ProfileError::Write {
            path: self.path.clone(),
            source,
        })
    }
}

fn parse(text: &str) -> Result<BTreeMap<ProfileKey, GameProfile>, ProfileError> {
    let file: ProfilesFile = toml::from_str(text)?;
    if file.version > PROFILES_VERSION {
        return Err(ProfileError::TooNew {
            found: file.version,
            supported: PROFILES_VERSION,
        });
    }
    Ok(file
        .profiles
        .into_iter()
        .map(|r| {
            (
                ProfileKey {
                    game: r.game,
                    monitor_layout: r.monitor_layout,
                },
                r.profile,
            )
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_id_prefers_executable_file_name() {
        assert_eq!(
            GameId::from_window(Some("C:\\Games\\VN\\game.exe"), Some("game.exe"), None),
            Some(GameId::Executable("game.exe".into()))
        );
        assert_eq!(
            GameId::from_window(Some("  "), Some("steam_app_123"), Some("x")),
            Some(GameId::WindowClass("steam_app_123".into()))
        );
        assert_eq!(
            GameId::from_window(None, None, Some("org.example.Game")),
            Some(GameId::AppId("org.example.Game".into()))
        );
        assert_eq!(GameId::from_window(None, Some(""), None), None);
    }

    #[test]
    fn monitor_layout_ignores_output_order_and_float_noise() {
        let a = OutputDesc {
            name: "DP-1".into(),
            logical: Rect::new(0.0, 0.0, 2048.0, 1152.0),
            scale: 1.25,
        };
        let b = OutputDesc {
            name: "HDMI-A-1".into(),
            logical: Rect::new(2048.0, 0.0, 1920.0, 1080.0),
            scale: 1.000_000_1,
        };
        let l1 = MonitorLayout::from_outputs(&[a.clone(), b.clone()]);
        let l2 = MonitorLayout::from_outputs(&[b, a]);
        assert_eq!(l1, l2);
        assert_eq!(l1.0, "DP-1:2048x1152@1.25+0+0;HDMI-A-1:1920x1080@1+2048+0");
    }
}
