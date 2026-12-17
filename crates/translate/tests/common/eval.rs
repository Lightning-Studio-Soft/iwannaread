//! Loader for `eval/mt/vn-lines-v1.jsonl` and `eval/mt/vn-scenes-v1.jsonl`
//! (shared by the examples and integration tests).

#![allow(dead_code)]

use std::path::{Path, PathBuf};

use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
pub struct Line {
    pub id: String,
    pub scene: String,
    pub speaker: String,
    pub speaker_en: String,
    pub register: String,
    pub ja: String,
    pub en: String,
}

impl Line {
    pub fn is_narration(&self) -> bool {
        self.register == "narration" || self.speaker == "ナレーション"
    }

    /// The segment as OCR plus the name box would deliver it.
    pub fn segment(&self) -> iwr_core::Segment {
        let mut s = iwr_core::Segment::new(self.ja.clone());
        if !self.is_narration() {
            s.speaker = Some(self.speaker.clone());
        }
        s
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct GlossaryEntry {
    pub ja: String,
    pub en: String,
    pub notes: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Scene {
    pub scene: String,
    pub summary: String,
    pub glossary: Vec<GlossaryEntry>,
}

impl Scene {
    pub fn glossary(&self) -> Vec<iwr_translate::GlossaryEntry> {
        self.glossary
            .iter()
            .map(|g| iwr_translate::GlossaryEntry::new(&g.ja, &g.en, &g.notes))
            .collect()
    }
}

pub struct SceneLines {
    pub scene: Scene,
    pub lines: Vec<Line>,
}

/// The repository root (two levels above this crate).
pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read_jsonl<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Vec<T>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    text.lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
        .map(|(i, l)| {
            serde_json::from_str(l).map_err(|e| format!("{}:{}: {e}", path.display(), i + 1))
        })
        .collect()
}

/// All scenes with their lines, in file order.
pub fn load() -> Result<Vec<SceneLines>, String> {
    let root = repo_root();
    let lines: Vec<Line> = read_jsonl(&root.join("eval/mt/vn-lines-v1.jsonl"))?;
    let scenes: Vec<Scene> = read_jsonl(&root.join("eval/mt/vn-scenes-v1.jsonl"))?;
    Ok(scenes
        .into_iter()
        .map(|scene| {
            let ls = lines
                .iter()
                .filter(|l| l.scene == scene.scene)
                .cloned()
                .collect();
            SceneLines { scene, lines: ls }
        })
        .collect())
}
