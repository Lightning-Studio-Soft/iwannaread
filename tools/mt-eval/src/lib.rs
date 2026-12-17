//! MT evaluation helpers for iwannaread: a sacreBLEU-compatible chrF/chrF++
//! implementation and loaders for the `eval/mt` JSONL files.

pub mod chrf;

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// One line of `eval/mt/vn-lines-v1.jsonl`.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct EvalLine {
    pub id: String,
    pub scene: String,
    pub line: u32,
    pub speaker: String,
    pub speaker_en: String,
    pub register: String,
    pub honorific: bool,
    pub ja: String,
    pub en: String,
}

/// Read a JSONL file into typed records, naming the failing line on error.
pub fn read_jsonl<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Vec<T>> {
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

/// Read hypotheses keyed by `id`, taking the text from `field`. Records with a
/// null or missing `id` (for example the TTFT harness's pre-warm and blocked
/// records), or a null or missing text field (failed requests), are skipped.
/// Later records with the same id replace earlier ones.
pub fn read_hyps(path: &Path, field: &str) -> Result<HashMap<String, String>> {
    let rows: Vec<serde_json::Value> = read_jsonl(path)?;
    let mut out = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        let id = match row.get("id") {
            Some(serde_json::Value::String(s)) => s,
            Some(serde_json::Value::Null) | None => continue,
            Some(other) => bail!(
                "{}: record {} has a non-string `id`: {}",
                path.display(),
                i + 1,
                other
            ),
        };
        match row.get(field) {
            Some(serde_json::Value::String(s)) => {
                out.insert(id.clone(), s.clone());
            }
            Some(serde_json::Value::Null) | None => {}
            Some(other) => bail!(
                "{}: record {} field `{}` is not a string: {}",
                path.display(),
                i + 1,
                field,
                other
            ),
        }
    }
    Ok(out)
}
