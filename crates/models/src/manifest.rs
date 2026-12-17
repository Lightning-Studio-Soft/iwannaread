//! The `models.toml` schema.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

/// The repo-root `models.toml`, embedded at build time.
pub const BUILTIN_TOML: &str = include_str!("../../../models.toml");

pub const SCHEMA: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("could not read {path}: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
    #[error("models.toml is not valid TOML: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("models.toml is invalid:\n  - {}", .0.join("\n  - "))]
    Invalid(Vec<String>),
    #[error("unknown model id {0:?}")]
    UnknownModel(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: u32,
    pub download: DownloadConfig,
    #[serde(rename = "model", default)]
    pub models: Vec<ModelEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadConfig {
    /// Base URLs serving `<endpoint>/<repo>/resolve/<revision>/<path>`, in
    /// order. Hugging Face first.
    pub endpoints: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Purpose {
    OcrDetect,
    OcrRecognize,
    Tokenizer,
    Translate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelEntry {
    /// Stable id, e.g. `ppocrv6-tiny-det`.
    pub id: String,
    /// Hugging Face repository, `owner/name`.
    pub repo: String,
    /// Full 40-hex commit.
    pub revision: String,
    /// SPDX licence expression.
    pub license: String,
    pub commercial_use: bool,
    /// Downloaded without the user picking it (first run, default engine).
    pub default_download: bool,
    pub purpose: Purpose,
    /// Ids of models this one needs (fetched first).
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default)]
    pub description: String,
    pub files: Vec<FileEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileEntry {
    /// Path inside the repository, `/`-separated.
    pub path: String,
    pub size: u64,
    /// Lower-case hex SHA-256 of the file's contents.
    pub sha256: String,
}

impl ModelEntry {
    pub fn total_size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
}

impl Manifest {
    /// The manifest compiled into this binary.
    pub fn builtin() -> Result<Self, ManifestError> {
        Self::from_toml_str(BUILTIN_TOML)
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self, ManifestError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|source| ManifestError::Read {
            path: path.display().to_string(),
            source,
        })?;
        Self::from_toml_str(&text)
    }

    /// Parse and [`validate`](Self::validate).
    pub fn from_toml_str(text: &str) -> Result<Self, ManifestError> {
        let m: Manifest = toml::from_str(text)?;
        m.validate()?;
        Ok(m)
    }

    pub fn get(&self, id: &str) -> Option<&ModelEntry> {
        self.models.iter().find(|m| m.id == id)
    }

    /// `ids` plus everything they require, dependencies first, each once.
    pub fn resolve(&self, ids: &[&str]) -> Result<Vec<&ModelEntry>, ManifestError> {
        let mut out: Vec<&ModelEntry> = Vec::new();
        let mut seen = HashSet::new();
        fn visit<'a>(
            m: &'a Manifest,
            id: &str,
            seen: &mut HashSet<String>,
            out: &mut Vec<&'a ModelEntry>,
        ) -> Result<(), ManifestError> {
            if !seen.insert(id.to_owned()) {
                return Ok(());
            }
            let model = m
                .get(id)
                .ok_or_else(|| ManifestError::UnknownModel(id.to_owned()))?;
            for dep in &model.requires {
                visit(m, dep, seen, out)?;
            }
            out.push(model);
            Ok(())
        }
        for id in ids {
            visit(self, id, &mut seen, &mut out)?;
        }
        Ok(out)
    }

    /// Check everything the schema cannot: formats, uniqueness, dependency
    /// references and cycles. Collects every problem, not just the first.
    pub fn validate(&self) -> Result<(), ManifestError> {
        let mut problems = Vec::new();
        if self.schema != SCHEMA {
            problems.push(format!("schema is {}, expected {SCHEMA}", self.schema));
        }
        if self.download.endpoints.is_empty() {
            problems.push("download.endpoints is empty".to_owned());
        }
        for e in &self.download.endpoints {
            if !(e.starts_with("https://") || e.starts_with("http://")) || e.ends_with('/') {
                problems.push(format!(
                    "endpoint {e:?} must be an http(s) URL without a trailing /"
                ));
            }
        }
        let mut ids = HashSet::new();
        for m in &self.models {
            let at = format!("model {:?}", m.id);
            if !is_id(&m.id) {
                problems.push(format!("{at}: id must match [a-z0-9][a-z0-9._-]*"));
            }
            if !ids.insert(m.id.as_str()) {
                problems.push(format!("{at}: duplicate id"));
            }
            if !is_repo(&m.repo) {
                problems.push(format!("{at}: repo {:?} must be owner/name", m.repo));
            }
            if !is_hex(&m.revision, 40) {
                problems.push(format!(
                    "{at}: revision must be a full 40-character lower-case hex commit"
                ));
            }
            if m.license.trim().is_empty() {
                problems.push(format!("{at}: license is empty"));
            }
            if m.files.is_empty() {
                problems.push(format!("{at}: no files"));
            }
            let mut paths = HashSet::new();
            for f in &m.files {
                if !is_rel_path(&f.path) {
                    problems.push(format!(
                        "{at}: file path {:?} must be relative, /-separated, without . or .. parts, \
                         using [A-Za-z0-9._+-]",
                        f.path
                    ));
                }
                if !paths.insert(f.path.as_str()) {
                    problems.push(format!("{at}: duplicate file {:?}", f.path));
                }
                if f.size == 0 {
                    problems.push(format!("{at}: file {:?} has size 0", f.path));
                }
                if !is_hex(&f.sha256, 64) {
                    problems.push(format!(
                        "{at}: file {:?} sha256 must be 64 lower-case hex characters",
                        f.path
                    ));
                }
            }
        }
        let by_id: HashMap<&str, &ModelEntry> =
            self.models.iter().map(|m| (m.id.as_str(), m)).collect();
        for m in &self.models {
            for dep in &m.requires {
                if !by_id.contains_key(dep.as_str()) {
                    problems.push(format!("model {:?}: requires unknown model {dep:?}", m.id));
                }
            }
        }
        // Cycle check: depth-first with a recursion stack.
        fn cycle<'a>(
            id: &'a str,
            by_id: &HashMap<&'a str, &'a ModelEntry>,
            stack: &mut Vec<&'a str>,
            done: &mut HashSet<&'a str>,
        ) -> Option<String> {
            if done.contains(id) {
                return None;
            }
            if let Some(pos) = stack.iter().position(|s| *s == id) {
                let mut path = stack[pos..].to_vec();
                path.push(id);
                return Some(path.join(" -> "));
            }
            stack.push(id);
            if let Some(m) = by_id.get(id) {
                for dep in &m.requires {
                    if let Some(c) = cycle(dep, by_id, stack, done) {
                        return Some(c);
                    }
                }
            }
            stack.pop();
            done.insert(id);
            None
        }
        let mut done = HashSet::new();
        for m in &self.models {
            if let Some(c) = cycle(&m.id, &by_id, &mut Vec::new(), &mut done) {
                problems.push(format!("dependency cycle: {c}"));
                break;
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(ManifestError::Invalid(problems))
        }
    }
}

fn is_id(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

fn is_component(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'))
}

fn is_repo(s: &str) -> bool {
    let mut parts = s.split('/');
    matches!((parts.next(), parts.next(), parts.next()), (Some(a), Some(b), None) if is_component(a) && is_component(b))
}

fn is_rel_path(s: &str) -> bool {
    s.split('/').all(is_component)
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_manifest_is_valid_and_has_the_phase0_models() {
        let m = Manifest::builtin().unwrap();
        for id in [
            "ppocrv6-tiny-det",
            "ppocrv6-small-rec",
            "korean-ppocrv5-mobile-rec",
            "opus-mt-ja-en",
            "meikiocr-det",
            "meikiocr-rec",
            "manga-ocr-base-onnx",
            "manga-ocr-base-tokenizer",
            "sugoi-14b-ultra-q4km",
        ] {
            assert!(m.get(id).is_some(), "{id}");
        }
        assert_eq!(m.download.endpoints[0], "https://huggingface.co");
        let meiki = m.get("meikiocr-rec").unwrap();
        assert!(meiki.license.starts_with("LGPL-3.0"));
        assert!(!meiki.default_download);
    }

    #[test]
    fn resolve_puts_dependencies_first_once() {
        let m = Manifest::builtin().unwrap();
        let ids: Vec<_> = m
            .resolve(&[
                "manga-ocr-base-onnx",
                "meikiocr-rec",
                "manga-ocr-base-tokenizer",
            ])
            .unwrap()
            .into_iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(
            ids,
            [
                "manga-ocr-base-tokenizer",
                "manga-ocr-base-onnx",
                "meikiocr-det",
                "meikiocr-rec"
            ]
        );
        assert!(matches!(
            m.resolve(&["nope"]),
            Err(ManifestError::UnknownModel(_))
        ));
    }

    #[test]
    fn validation_collects_every_problem() {
        let text = r#"
schema = 1
[download]
endpoints = ["ftp://x/"]
[[model]]
id = "A"
repo = "no-slash"
revision = "abc"
license = ""
commercial_use = true
default_download = false
purpose = "translate"
requires = ["missing"]
files = [{ path = "../etc/passwd", size = 0, sha256 = "XYZ" }]
[[model]]
id = "b"
repo = "o/r"
revision = "0123456789abcdef0123456789abcdef01234567"
license = "MIT"
commercial_use = true
default_download = false
purpose = "translate"
requires = ["c"]
files = [{ path = "x", size = 1, sha256 = "0000000000000000000000000000000000000000000000000000000000000000" }]
[[model]]
id = "c"
repo = "o/r"
revision = "0123456789abcdef0123456789abcdef01234567"
license = "MIT"
commercial_use = true
default_download = false
purpose = "translate"
requires = ["b"]
files = [{ path = "x", size = 1, sha256 = "0000000000000000000000000000000000000000000000000000000000000000" }]
"#;
        let Err(ManifestError::Invalid(problems)) = Manifest::from_toml_str(text) else {
            panic!("expected Invalid");
        };
        let joined = problems.join("\n");
        for needle in [
            "endpoint",
            "id must match",
            "owner/name",
            "40-character",
            "license is empty",
            "file path",
            "size 0",
            "sha256",
            "unknown model \"missing\"",
            "dependency cycle",
        ] {
            assert!(joined.contains(needle), "missing {needle:?} in:\n{joined}");
        }
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let text = Manifest::builtin().unwrap();
        let mut s = toml::to_string(&text).unwrap();
        s = s.replacen(
            "commercial_use = true",
            "commercial_use = true\ncomercial = 1",
            1,
        );
        assert!(matches!(
            Manifest::from_toml_str(&s),
            Err(ManifestError::Parse(_))
        ));
    }
}
