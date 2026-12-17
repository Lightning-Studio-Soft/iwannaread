//! Game glossaries: names and terms with fixed translations, so a character
//! is called the same every time. Built-in glossaries ship in the binary
//! (`crates/store/glossaries/*.toml`); the user's own go in
//! `$XDG_CONFIG_HOME/iwannaread/glossaries/<id>.toml` and override a built-in
//! one with the same id.
//!
//! ```toml
//! name = "The Lighthouse Keeper's Letter"
//! [[term]]
//! jp = "源三"
//! en = "Genzo"
//! note = "a character in the story"
//! [[term]]
//! jp = "灯"
//! en = "Akari"
//! note = "a character in the story; also the word 'light'"
//! also_a_word = true   # replaced only where it stands alone (a name box)
//! ```

use std::path::{Path, PathBuf};

use serde::Deserialize;

/// One glossary: an id (its file name), a display name and its terms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Glossary {
    pub id: String,
    pub name: String,
    pub terms: Vec<Term>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Term {
    pub jp: String,
    pub en: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub also_a_word: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum GlossaryError {
    #[error("could not read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("glossary {id} is not valid: {source}")]
    Parse { id: String, source: toml::de::Error },
    #[error("no glossary {0} (built-in or in the glossaries folder)")]
    Unknown(String),
}

#[derive(Deserialize)]
struct File {
    name: Option<String>,
    #[serde(default)]
    term: Vec<Term>,
}

const BUILTIN: [(&str, &str); 1] = [(
    "lighthouse-letter",
    include_str!("../glossaries/lighthouse-letter.toml"),
)];

/// Parse a glossary file's text. Terms with an empty `jp` or `en` are dropped.
pub fn parse(id: &str, text: &str) -> Result<Glossary, GlossaryError> {
    let f: File = toml::from_str(text).map_err(|source| GlossaryError::Parse {
        id: id.to_owned(),
        source,
    })?;
    Ok(Glossary {
        id: id.to_owned(),
        name: f.name.unwrap_or_else(|| id.to_owned()),
        terms: f
            .term
            .into_iter()
            .filter(|t| !t.jp.trim().is_empty() && !t.en.trim().is_empty())
            .collect(),
    })
}

/// The glossaries shipped with the app.
pub fn builtin() -> Vec<Glossary> {
    BUILTIN
        .iter()
        .filter_map(|(id, text)| {
            parse(id, text)
                .map_err(|e| tracing::warn!(%e, "built-in glossary"))
                .ok()
        })
        .collect()
}

/// Where the user's glossaries live.
pub fn user_dir() -> Option<PathBuf> {
    crate::paths::config_dir().map(|d| d.join("glossaries"))
}

/// Every glossary: built-in ones, then the user's (`*.toml` in `dir`), a user
/// file replacing a built-in one with the same id. Unreadable files are
/// skipped with a warning.
pub fn list_in(dir: Option<&Path>) -> Vec<Glossary> {
    let mut all = builtin();
    let Some(dir) = dir else { return all };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return all;
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    for path in files {
        match load_file(&path) {
            Ok(g) => {
                all.retain(|b| b.id != g.id);
                all.push(g);
            }
            Err(e) => tracing::warn!(%e, "user glossary"),
        }
    }
    all
}

/// [`list_in`] the user's glossaries folder.
pub fn list() -> Vec<Glossary> {
    list_in(user_dir().as_deref())
}

/// A glossary file anywhere (`--glossary FILE`); its id is the file stem.
pub fn load_file(path: &Path) -> Result<Glossary, GlossaryError> {
    let text = std::fs::read_to_string(path).map_err(|source| GlossaryError::Read {
        path: path.to_owned(),
        source,
    })?;
    let id = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    parse(&id, &text)
}

/// The glossary `id` among [`list`], or a file path.
pub fn find(id_or_path: &str) -> Result<Glossary, GlossaryError> {
    find_in(id_or_path, user_dir().as_deref())
}

pub fn find_in(id_or_path: &str, dir: Option<&Path>) -> Result<Glossary, GlossaryError> {
    if let Some(g) = list_in(dir).into_iter().find(|g| g.id == id_or_path) {
        return Ok(g);
    }
    let path = Path::new(id_or_path);
    if path.extension().is_some_and(|x| x == "toml") && path.exists() {
        return load_file(path);
    }
    Err(GlossaryError::Unknown(id_or_path.to_owned()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn the_built_in_glossary_ships_and_parses() {
        let all = builtin();
        let g = all.iter().find(|g| g.id == "lighthouse-letter").unwrap();
        assert_eq!(g.name, "The Lighthouse Keeper's Letter");
        let en = |jp: &str| g.terms.iter().find(|t| t.jp == jp).map(|t| t.en.as_str());
        assert_eq!(en("湊"), Some("Minato"));
        assert_eq!(en("灯"), Some("Akari"));
        assert_eq!(en("源三"), Some("Genzo"));
        // Names that are also words are marked.
        let light = g.terms.iter().find(|t| t.jp == "灯").unwrap();
        assert!(light.also_a_word);
        assert!(!g.terms.iter().find(|t| t.jp == "源三").unwrap().also_a_word);
        // No source term twice.
        let mut jps: Vec<&str> = g.terms.iter().map(|t| t.jp.as_str()).collect();
        jps.sort_unstable();
        let n = jps.len();
        jps.dedup();
        assert_eq!(jps.len(), n, "duplicate jp terms");
    }

    #[test]
    fn user_glossaries_add_to_and_override_the_built_in_ones() {
        let dir = std::env::temp_dir().join(format!("iwr-glossary-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("my-vn.toml"),
            "name = \"My VN\"\n[[term]]\njp = \"葵\"\nen = \"Aoi\"\nnote = \"female\"\n\
             [[term]]\njp = \"\"\nen = \"dropped\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("lighthouse-letter.toml"),
            "name = \"Mine\"\n[[term]]\njp = \"源三\"\nen = \"Gen\"\n",
        )
        .unwrap();
        std::fs::write(dir.join("broken.toml"), "name = [").unwrap();
        let all = list_in(Some(&dir));
        let mine = all.iter().find(|g| g.id == "my-vn").unwrap();
        assert_eq!(mine.name, "My VN");
        assert_eq!(mine.terms.len(), 1, "empty terms dropped");
        let hm = all.iter().find(|g| g.id == "lighthouse-letter").unwrap();
        assert_eq!(hm.name, "Mine", "the user's file wins");
        assert!(all.iter().all(|g| g.id != "broken"), "broken files skipped");
        assert_eq!(find_in("my-vn", Some(&dir)).unwrap().terms[0].en, "Aoi");
        let path = dir.join("my-vn.toml");
        assert_eq!(find_in(path.to_str().unwrap(), None).unwrap().id, "my-vn");
        assert!(matches!(
            find_in("nope", Some(&dir)),
            Err(GlossaryError::Unknown(_))
        ));
        std::fs::remove_dir_all(&dir).ok();
    }
}
