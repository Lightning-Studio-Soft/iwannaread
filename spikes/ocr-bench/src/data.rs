//! Reads the synth-ocr label file (subset of fields).

use std::io::BufRead;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
pub struct FontLabel {
    pub id: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Label {
    pub id: String,
    pub file: String,
    pub bucket: String,
    pub lang: String,
    pub font: FontLabel,
    pub text: String,
    pub text_with_furigana: String,
}

pub fn load(dir: &Path) -> Result<Vec<Label>> {
    let f = std::fs::File::open(dir.join("labels.jsonl"))
        .with_context(|| format!("{}/labels.jsonl", dir.display()))?;
    let mut out = Vec::new();
    for line in std::io::BufReader::new(f).lines() {
        let line = line?;
        if !line.trim().is_empty() {
            out.push(serde_json::from_str(&line)?);
        }
    }
    Ok(out)
}
