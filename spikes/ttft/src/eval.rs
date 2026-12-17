//! Loaders for `eval/mt/vn-lines-v1.jsonl` and `eval/mt/vn-scenes-v1.jsonl`.

use std::path::Path;

use anyhow::{Context, Result, bail};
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

fn read_jsonl<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Vec<T>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    text.lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
        .map(|(i, l)| {
            serde_json::from_str(l).with_context(|| format!("{}:{}", path.display(), i + 1))
        })
        .collect()
}

/// A scene with its lines, in file order.
pub struct SceneLines {
    pub scene: Scene,
    pub lines: Vec<Line>,
}

pub fn load(lines_path: &Path, scenes_path: &Path) -> Result<Vec<SceneLines>> {
    let lines: Vec<Line> = read_jsonl(lines_path)?;
    let scenes: Vec<Scene> = read_jsonl(scenes_path)?;
    let mut out = Vec::new();
    for scene in scenes {
        let ls: Vec<Line> = lines
            .iter()
            .filter(|l| l.scene == scene.scene)
            .cloned()
            .collect();
        if ls.is_empty() {
            bail!("scene {} has no lines", scene.scene);
        }
        out.push(SceneLines { scene, lines: ls });
    }
    Ok(out)
}
