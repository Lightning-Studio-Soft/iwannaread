//! Where portal restore tokens live between runs.
//!
//! The portal hands out a restore token on every `Start` with
//! `persist_mode=2`. Offering it on the next run restores the user's previous
//! choice with no picker, while the backend can still match the window (KDE:
//! app id + title, even across game relaunches; GNOME: only with a stable app
//! id; COSMIC: only while the same window instance lives). Tokens are
//! single-use by the spec, so the backend saves the fresh one after **every**
//! `Start`. The store crate implements [`RestoreTokenStore`] on its database;
//! the two stores here are for tests, tools and the stub path.

use std::collections::HashMap;
use std::path::PathBuf;

pub type TokenStoreError = Box<dyn std::error::Error + Send + Sync>;

/// Persistent storage for portal restore tokens, keyed by a caller-chosen
/// string (for example one key per game).
pub trait RestoreTokenStore: Send {
    fn load(&mut self, key: &str) -> Result<Option<String>, TokenStoreError>;
    /// Save `token` under `key`; `None` removes the entry (the portal issued
    /// no token, so the old one must not be offered again).
    fn save(&mut self, key: &str, token: Option<&str>) -> Result<(), TokenStoreError>;
}

/// Tokens in memory only: they do not survive the process.
#[derive(Debug, Default, Clone)]
pub struct MemoryTokenStore {
    tokens: HashMap<String, String>,
}

impl RestoreTokenStore for MemoryTokenStore {
    fn load(&mut self, key: &str) -> Result<Option<String>, TokenStoreError> {
        Ok(self.tokens.get(key).cloned())
    }

    fn save(&mut self, key: &str, token: Option<&str>) -> Result<(), TokenStoreError> {
        match token {
            Some(t) => self.tokens.insert(key.to_owned(), t.to_owned()),
            None => self.tokens.remove(key),
        };
        Ok(())
    }
}

/// One file per key in a directory (`<dir>/<key>.token`), written atomically.
/// Keys are restricted to `[A-Za-z0-9._-]` so they are safe file names.
#[derive(Debug, Clone)]
pub struct FileTokenStore {
    dir: PathBuf,
}

impl FileTokenStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn path(&self, key: &str) -> Result<PathBuf, TokenStoreError> {
        if key.is_empty()
            || !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            || key.starts_with('.')
        {
            return Err(format!("bad token key {key:?}: use [A-Za-z0-9._-]").into());
        }
        Ok(self.dir.join(format!("{key}.token")))
    }
}

impl RestoreTokenStore for FileTokenStore {
    fn load(&mut self, key: &str) -> Result<Option<String>, TokenStoreError> {
        match std::fs::read_to_string(self.path(key)?) {
            Ok(s) => Ok(Some(s.trim().to_owned()).filter(|s| !s.is_empty())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn save(&mut self, key: &str, token: Option<&str>) -> Result<(), TokenStoreError> {
        let path = self.path(key)?;
        match token {
            Some(t) => {
                std::fs::create_dir_all(&self.dir)?;
                let tmp = path.with_extension("token.tmp");
                std::fs::write(&tmp, t)?;
                std::fs::rename(&tmp, &path)?;
            }
            None => match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            },
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(store: &mut dyn RestoreTokenStore) {
        assert_eq!(store.load("game-1").unwrap(), None);
        store.save("game-1", Some("tok-a")).unwrap();
        assert_eq!(store.load("game-1").unwrap().as_deref(), Some("tok-a"));
        store.save("game-1", Some("tok-b")).unwrap();
        assert_eq!(store.load("game-1").unwrap().as_deref(), Some("tok-b"));
        assert_eq!(store.load("game-2").unwrap(), None);
        store.save("game-1", None).unwrap();
        assert_eq!(store.load("game-1").unwrap(), None);
        store.save("game-1", None).unwrap();
    }

    #[test]
    fn memory_store_roundtrip() {
        roundtrip(&mut MemoryTokenStore::default());
    }

    #[test]
    fn file_store_roundtrip_and_rejects_bad_keys() {
        let dir = std::env::temp_dir().join(format!("iwr-token-test-{}", std::process::id()));
        let mut s = FileTokenStore::new(&dir);
        roundtrip(&mut s);
        assert!(s.save("../escape", Some("x")).is_err());
        assert!(s.load("a/b").is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
