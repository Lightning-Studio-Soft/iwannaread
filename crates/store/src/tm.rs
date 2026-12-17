//! The translation memory: an SQLite table of finished translations.
//!
//! Before any request the pipeline looks a line up here, so a replayed
//! backlog never costs a second call (design report, "The context engine is
//! an append-only, cache-friendly prompt").
//!
//! - **Key:** [`key_text`](crate::normalize::key_text) of the source text and
//!   of the speaker, plus the game id and the target language.
//! - **Engine:** each entry keeps the `provider` that produced it. The key
//!   leaves it out, so a better engine's answer replaces a lesser one's;
//!   [`TranslationMemory::get_if`] lets the caller refuse a lesser engine's
//!   entry (the pipeline ranks engines with `iwr_translate::Tier`).
//! - **Concurrency:** the database runs in WAL mode with a 5 s busy timeout.
//!   Any number of handles, in any number of threads or processes, may read
//!   while one writes; concurrent writers queue instead of failing. Each
//!   statement is a single autocommit write, so no transaction ever upgrades
//!   from read to write (the case SQLite cannot wait out).
//! - **A handle is `Sync`:** share one `Arc<TranslationMemory>` across
//!   threads, or open one handle per thread or process on the same path.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use crate::normalize::key_text;
use crate::now_unix_ms;

/// Schema version stored in `PRAGMA user_version`.
const SCHEMA_VERSION: i64 = 1;

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum TmError {
    #[error("translation memory database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("could not open the translation memory while {step}: {source}")]
    Open {
        step: &'static str,
        source: rusqlite::Error,
    },
    #[error("could not create the translation memory directory {path}: {source}")]
    CreateDir {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(
        "translation memory schema version {found} is newer than this build supports ({supported})"
    )]
    SchemaTooNew { found: i64, supported: i64 },
    #[error("SQLite refused WAL mode (journal_mode is {0}); is the file on a network filesystem?")]
    NoWal(String),
    #[error("a previous user of the translation memory panicked while holding it")]
    Poisoned,
}

/// A normalised lookup key. Build it with [`TmKey::new`]; the fields are only
/// readable, so a key can never hold unnormalised text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TmKey {
    text: String,
    speaker: String,
    game: String,
    target_lang: String,
}

impl TmKey {
    /// `text` and `speaker` go through [`key_text`]; `game` is trimmed;
    /// `target_lang` is trimmed and lower-cased (BCP 47 tags are
    /// case-insensitive). A missing speaker is the empty string.
    pub fn new(text: &str, speaker: Option<&str>, game: &str, target_lang: &str) -> Self {
        Self {
            text: key_text(text),
            speaker: speaker.map(key_text).unwrap_or_default(),
            game: game.trim().to_owned(),
            target_lang: target_lang.trim().to_ascii_lowercase(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn speaker(&self) -> &str {
        &self.speaker
    }

    pub fn game(&self) -> &str {
        &self.game
    }

    pub fn target_lang(&self) -> &str {
        &self.target_lang
    }
}

/// A stored translation. Timestamps are milliseconds since the Unix epoch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TmEntry {
    pub translation: String,
    /// Which backend produced it, e.g. `anthropic:claude-haiku-5-5`.
    pub provider: String,
    /// Lookups that found this entry through [`TranslationMemory::get`],
    /// including the one that returned this value.
    pub hits: u64,
    pub created_unix_ms: i64,
    /// When the translation was last written.
    pub updated_unix_ms: i64,
    pub last_hit_unix_ms: Option<i64>,
}

pub struct TranslationMemory {
    conn: Mutex<Connection>,
    path: Option<PathBuf>,
}

impl std::fmt::Debug for TranslationMemory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TranslationMemory")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl TranslationMemory {
    /// Open (or create) the database at `path` in WAL mode, creating missing
    /// parent directories and migrating the schema.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, TmError> {
        let path = path.as_ref();
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|source| TmError::CreateDir {
                path: dir.to_owned(),
                source,
            })?;
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX
                | OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(at("opening the file"))?;
        conn.busy_timeout(BUSY_TIMEOUT)
            .map_err(at("setting the busy timeout"))?;
        // When several connections create the file at once, switching it to
        // WAL can fail with SQLITE_BUSY at once, without SQLite's busy handler
        // running. Windows file locking shows this (seen under Wine); on Linux
        // connections in one process share SQLite's lock table and do not.
        // Retry the setup until the busy timeout runs out.
        let deadline = Instant::now() + BUSY_TIMEOUT;
        let mut delay = Duration::from_millis(2);
        loop {
            match setup(&conn) {
                Ok(()) => break,
                Err(e) if e.is_busy() && Instant::now() < deadline => {
                    std::thread::sleep(delay);
                    delay = (delay * 2).min(Duration::from_millis(100));
                }
                Err(e) => return Err(e),
            }
        }
        Ok(Self {
            conn: Mutex::new(conn),
            path: Some(path.to_owned()),
        })
    }

    /// A private in-memory database, for tests and for running without a disk.
    pub fn open_in_memory() -> Result<Self, TmError> {
        let conn = Connection::open_in_memory().map_err(at("opening an in-memory database"))?;
        migrate(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            path: None,
        })
    }

    /// The database file, or `None` for an in-memory store.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn conn(&self) -> Result<MutexGuard<'_, Connection>, TmError> {
        self.conn.lock().map_err(|_| TmError::Poisoned)
    }

    /// Look up `key` and count a hit if it is there.
    pub fn get(&self, key: &TmKey) -> Result<Option<TmEntry>, TmError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare_cached(
            "UPDATE tm SET hits = hits + 1, last_hit_at = ?5
             WHERE game = ?1 AND target_lang = ?2 AND speaker = ?3 AND key_text = ?4
             RETURNING translation, provider, hits, created_at, updated_at, last_hit_at",
        )?;
        let entry = stmt
            .query_row(
                params![
                    key.game,
                    key.target_lang,
                    key.speaker,
                    key.text,
                    now_unix_ms()
                ],
                row_to_entry,
            )
            .optional()?;
        Ok(entry)
    }

    /// Look up `key`, and use the entry only if `accept` takes it (the
    /// pipeline refuses one from a lesser engine than the current one, by its
    /// `provider`): then a hit is counted and the entry returned. A miss or a
    /// refused entry is a pure read, so it never waits for another writer.
    pub fn get_if(
        &self,
        key: &TmKey,
        accept: impl FnOnce(&TmEntry) -> bool,
    ) -> Result<Option<TmEntry>, TmError> {
        match self.peek(key)? {
            Some(e) if accept(&e) => self.get(key),
            _ => Ok(None),
        }
    }

    /// Look up `key` without counting a hit: a pure read.
    pub fn peek(&self, key: &TmKey) -> Result<Option<TmEntry>, TmError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare_cached(
            "SELECT translation, provider, hits, created_at, updated_at, last_hit_at FROM tm
             WHERE game = ?1 AND target_lang = ?2 AND speaker = ?3 AND key_text = ?4",
        )?;
        let entry = stmt
            .query_row(
                params![key.game, key.target_lang, key.speaker, key.text],
                row_to_entry,
            )
            .optional()?;
        Ok(entry)
    }

    /// Store `translation` for `key`. Replacing an entry keeps its hit count
    /// and creation time and updates the translation, provider and
    /// `updated_unix_ms`.
    pub fn put(&self, key: &TmKey, translation: &str, provider: &str) -> Result<(), TmError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare_cached(
            "INSERT INTO tm (game, target_lang, speaker, key_text, translation, provider,
                             hits, created_at, updated_at, last_hit_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?7, NULL)
             ON CONFLICT (game, target_lang, speaker, key_text) DO UPDATE SET
                 translation = excluded.translation,
                 provider = excluded.provider,
                 updated_at = excluded.updated_at",
        )?;
        stmt.execute(params![
            key.game,
            key.target_lang,
            key.speaker,
            key.text,
            translation,
            provider,
            now_unix_ms()
        ])?;
        Ok(())
    }

    /// Delete `key`. Returns whether an entry existed.
    pub fn remove(&self, key: &TmKey) -> Result<bool, TmError> {
        let conn = self.conn()?;
        let n = conn.execute(
            "DELETE FROM tm WHERE game = ?1 AND target_lang = ?2 AND speaker = ?3 AND key_text = ?4",
            params![key.game, key.target_lang, key.speaker, key.text],
        )?;
        Ok(n > 0)
    }

    /// Delete every entry for one game. Returns how many were removed.
    pub fn clear_game(&self, game: &str) -> Result<u64, TmError> {
        let conn = self.conn()?;
        let n = conn.execute("DELETE FROM tm WHERE game = ?1", params![game.trim()])?;
        Ok(n as u64)
    }

    /// Number of stored translations.
    pub fn len(&self) -> Result<u64, TmError> {
        let conn = self.conn()?;
        let n: i64 = conn.query_row("SELECT count(*) FROM tm", [], |r| r.get(0))?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    pub fn is_empty(&self) -> Result<bool, TmError> {
        Ok(self.len()? == 0)
    }
}

fn row_to_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<TmEntry> {
    let hits: i64 = row.get(2)?;
    Ok(TmEntry {
        translation: row.get(0)?,
        provider: row.get(1)?,
        hits: u64::try_from(hits).unwrap_or(0),
        created_unix_ms: row.get(3)?,
        updated_unix_ms: row.get(4)?,
        last_hit_unix_ms: row.get(5)?,
    })
}

/// Label a rusqlite error with the setup step that produced it.
fn at(step: &'static str) -> impl FnOnce(rusqlite::Error) -> TmError {
    move |source| TmError::Open { step, source }
}

impl TmError {
    /// SQLITE_BUSY or SQLITE_LOCKED: another connection holds a lock.
    pub fn is_busy(&self) -> bool {
        let e = match self {
            TmError::Sqlite(e) | TmError::Open { source: e, .. } => e,
            _ => return false,
        };
        matches!(
            e.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
        )
    }
}

/// WAL, synchronous=NORMAL, schema. Safe to repeat after a busy failure.
fn setup(conn: &Connection) -> Result<(), TmError> {
    let mode: String = conn
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .map_err(at("reading journal_mode"))?;
    if !mode.eq_ignore_ascii_case("wal") {
        let mode: String = conn
            .pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))
            .map_err(at("switching to WAL"))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(TmError::NoWal(mode));
        }
    }
    // NORMAL is durable across application crashes in WAL mode; a power cut
    // can lose the last few commits, which for a cache is fine.
    conn.pragma_update(None, "synchronous", "NORMAL")
        .map_err(at("setting synchronous"))?;
    migrate(conn)
}

fn migrate(conn: &Connection) -> Result<(), TmError> {
    let version: i64 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(at("reading the schema version"))?;
    if version > SCHEMA_VERSION {
        return Err(TmError::SchemaTooNew {
            found: version,
            supported: SCHEMA_VERSION,
        });
    }
    if version < 1 {
        // IMMEDIATE: two processes opening a fresh file at once must not both
        // try to create the table.
        let created = conn.execute_batch(
            "BEGIN IMMEDIATE;
             CREATE TABLE IF NOT EXISTS tm (
                 game        TEXT NOT NULL,
                 target_lang TEXT NOT NULL,
                 speaker     TEXT NOT NULL,
                 key_text    TEXT NOT NULL,
                 translation TEXT NOT NULL,
                 provider    TEXT NOT NULL,
                 hits        INTEGER NOT NULL DEFAULT 0,
                 created_at  INTEGER NOT NULL,
                 updated_at  INTEGER NOT NULL,
                 last_hit_at INTEGER,
                 PRIMARY KEY (game, target_lang, speaker, key_text)
             ) WITHOUT ROWID;
             PRAGMA user_version = 1;
             COMMIT;",
        );
        if let Err(e) = created {
            // A batch that failed after BEGIN leaves the transaction open.
            if !conn.is_autocommit() {
                let _ = conn.execute_batch("ROLLBACK");
            }
            return Err(at("creating the schema")(e));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &str) -> TmKey {
        TmKey::new(text, Some("Aoi"), "exe:game.exe", "en")
    }

    #[test]
    fn put_then_get_counts_hits() {
        let tm = TranslationMemory::open_in_memory().unwrap();
        assert_eq!(tm.get(&key("今日は")).unwrap(), None);
        tm.put(&key("今日は"), "Hello", "test").unwrap();
        let first = tm.get(&key("今日は")).unwrap().unwrap();
        assert_eq!(first.translation, "Hello");
        assert_eq!(first.hits, 1);
        assert!(first.last_hit_unix_ms.is_some());
        assert_eq!(tm.get(&key("今日は")).unwrap().unwrap().hits, 2);
        assert_eq!(tm.peek(&key("今日は")).unwrap().unwrap().hits, 2);
    }

    /// An entry the caller refuses (from a lesser engine) is no hit and is
    /// left as it was, for the better engine's answer to replace.
    #[test]
    fn get_if_counts_only_an_accepted_entry() {
        let tm = TranslationMemory::open_in_memory().unwrap();
        let llm = |e: &TmEntry| e.provider != "opus-mt";
        assert_eq!(tm.get_if(&key("今日は"), llm).unwrap(), None);
        tm.put(&key("今日は"), "Today is", "opus-mt").unwrap();
        assert_eq!(tm.get_if(&key("今日は"), llm).unwrap(), None);
        assert_eq!(tm.peek(&key("今日は")).unwrap().unwrap().hits, 0);
        tm.put(&key("今日は"), "Hello", "claude-haiku-5-5").unwrap();
        let hit = tm.get_if(&key("今日は"), llm).unwrap().unwrap();
        assert_eq!((hit.translation.as_str(), hit.hits), ("Hello", 1));
    }

    #[test]
    fn variants_of_the_same_line_hit_the_same_entry() {
        let tm = TranslationMemory::open_in_memory().unwrap();
        tm.put(
            &TmKey::new("ロボット一号", Some("Aoi"), "g", "en"),
            "Robot No. 1",
            "t",
        )
        .unwrap();
        let ocr_variant = TmKey::new(" 口ボット ー号\n", Some(" Aoi "), "g", "EN");
        assert_eq!(
            tm.get(&ocr_variant).unwrap().unwrap().translation,
            "Robot No. 1"
        );
    }

    #[test]
    fn speaker_game_and_language_separate_entries() {
        let tm = TranslationMemory::open_in_memory().unwrap();
        tm.put(&TmKey::new("はい", Some("A"), "g1", "en"), "Yes", "t")
            .unwrap();
        assert!(
            tm.peek(&TmKey::new("はい", Some("B"), "g1", "en"))
                .unwrap()
                .is_none()
        );
        assert!(
            tm.peek(&TmKey::new("はい", None, "g1", "en"))
                .unwrap()
                .is_none()
        );
        assert!(
            tm.peek(&TmKey::new("はい", Some("A"), "g2", "en"))
                .unwrap()
                .is_none()
        );
        assert!(
            tm.peek(&TmKey::new("はい", Some("A"), "g1", "de"))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn replacing_keeps_hits_and_created_at() {
        let tm = TranslationMemory::open_in_memory().unwrap();
        tm.put(&key("x"), "one", "a").unwrap();
        tm.get(&key("x")).unwrap();
        let before = tm.peek(&key("x")).unwrap().unwrap();
        tm.put(&key("x"), "two", "b").unwrap();
        let after = tm.peek(&key("x")).unwrap().unwrap();
        assert_eq!(after.translation, "two");
        assert_eq!(after.provider, "b");
        assert_eq!(after.hits, before.hits);
        assert_eq!(after.created_unix_ms, before.created_unix_ms);
        assert!(after.updated_unix_ms >= before.updated_unix_ms);
        assert_eq!(tm.len().unwrap(), 1);
    }

    #[test]
    fn remove_and_clear_game() {
        let tm = TranslationMemory::open_in_memory().unwrap();
        tm.put(&TmKey::new("a", None, "g1", "en"), "A", "t")
            .unwrap();
        tm.put(&TmKey::new("b", None, "g1", "en"), "B", "t")
            .unwrap();
        tm.put(&TmKey::new("c", None, "g2", "en"), "C", "t")
            .unwrap();
        assert!(tm.remove(&TmKey::new("a", None, "g1", "en")).unwrap());
        assert!(!tm.remove(&TmKey::new("a", None, "g1", "en")).unwrap());
        assert_eq!(tm.clear_game("g1").unwrap(), 1);
        assert_eq!(tm.len().unwrap(), 1);
    }

    #[test]
    fn file_database_uses_wal_and_survives_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/tm.sqlite3");
        {
            let tm = TranslationMemory::open(&path).unwrap();
            tm.put(&key("また明日"), "See you tomorrow", "t").unwrap();
        }
        let tm = TranslationMemory::open(&path).unwrap();
        assert_eq!(
            tm.peek(&key("また明日")).unwrap().unwrap().translation,
            "See you tomorrow"
        );
        let conn = tm.conn().unwrap();
        let mode: String = conn
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
    }

    #[test]
    fn refuses_a_newer_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tm.sqlite3");
        drop(TranslationMemory::open(&path).unwrap());
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", 99)
            .unwrap();
        assert!(matches!(
            TranslationMemory::open(&path),
            Err(TmError::SchemaTooNew { found: 99, .. })
        ));
    }
}
