//! Summaries of measurement JSONL files: p50/p95 per (backend, model, mode).

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::Value;

/// Percentile with linear interpolation between closest ranks (numpy's
/// default "linear" method). `xs` must be sorted ascending and non-empty.
pub fn percentile(xs: &[f64], p: f64) -> f64 {
    if xs.len() == 1 {
        return xs[0];
    }
    let rank = p / 100.0 * (xs.len() - 1) as f64;
    let lo = rank.floor() as usize;
    let hi = rank.ceil() as usize;
    xs[lo] + (xs[hi] - xs[lo]) * (rank - lo as f64)
}

#[derive(Serialize, Default, Clone)]
pub struct Dist {
    pub n: usize,
    pub p50: f64,
    pub p95: f64,
    pub mean: f64,
    pub min: f64,
    pub max: f64,
}

pub fn dist(mut xs: Vec<f64>) -> Option<Dist> {
    if xs.is_empty() {
        return None;
    }
    xs.sort_by(|a, b| a.total_cmp(b));
    Some(Dist {
        n: xs.len(),
        p50: percentile(&xs, 50.0),
        p95: percentile(&xs, 95.0),
        mean: xs.iter().sum::<f64>() / xs.len() as f64,
        min: xs[0],
        max: xs[xs.len() - 1],
    })
}

#[derive(Serialize)]
pub struct Group {
    pub backend: String,
    pub model: String,
    pub mode: String,
    pub requests: usize,
    pub ok: usize,
    pub errors: usize,
    pub blocked: usize,
    pub ttft_ms: Option<Dist>,
    /// Steady-state subset: excludes the first line of each scene and lines
    /// right after a block-D batch drop.
    pub ttft_ms_steady: Option<Dist>,
    pub total_ms: Option<Dist>,
    pub ttfb_ms: Option<Dist>,
    /// llama.cpp: prompt tokens evaluated (not served from cache) per request.
    pub prompt_tokens_evaluated: Option<Dist>,
    /// llama.cpp: prompt tokens reused from the KV cache per request.
    pub prompt_tokens_cached: Option<Dist>,
    /// Anthropic: cache_read_input_tokens per request.
    pub cache_read_tokens: Option<Dist>,
    pub first_error: Option<String>,
}

fn num(v: &Value, path: &[&str]) -> Option<f64> {
    let mut cur = v;
    for p in path {
        cur = cur.get(p)?;
    }
    cur.as_f64()
}

pub fn summarize(inputs: &[PathBuf]) -> Result<Vec<Group>> {
    let mut groups: BTreeMap<(String, String, String), Vec<Value>> = BTreeMap::new();
    for path in inputs {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        for (i, line) in text
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty())
        {
            let v: Value = serde_json::from_str(line)
                .with_context(|| format!("{}:{}", path.display(), i + 1))?;
            let key = (
                v["backend"].as_str().unwrap_or("").to_string(),
                v["model"].as_str().unwrap_or("").to_string(),
                v["mode"].as_str().unwrap_or("").to_string(),
            );
            groups.entry(key).or_default().push(v);
        }
    }
    let mut out = Vec::new();
    for ((backend, model, mode), recs) in groups {
        let lines: Vec<&Value> = recs.iter().filter(|r| r["kind"] == "line").collect();
        let ok: Vec<&Value> = lines.iter().copied().filter(|r| r["ok"] == true).collect();
        let pick = |f: &dyn Fn(&Value) -> Option<f64>, rs: &[&Value]| {
            dist(rs.iter().filter_map(|r| f(r)).collect())
        };
        let steady: Vec<&Value> = ok
            .iter()
            .copied()
            .filter(|r| {
                r["window_dropped"] != true && r["turns_in_window"].as_u64().unwrap_or(0) > 0
            })
            .collect();
        out.push(Group {
            backend,
            model,
            mode,
            requests: lines.len(),
            ok: ok.len(),
            errors: lines.len() - ok.len(),
            blocked: recs.iter().filter(|r| r["kind"] == "blocked").count(),
            ttft_ms: pick(&|r| num(r, &["ttft_ms"]), &ok),
            ttft_ms_steady: pick(&|r| num(r, &["ttft_ms"]), &steady),
            total_ms: pick(&|r| num(r, &["total_ms"]), &ok),
            ttfb_ms: pick(&|r| num(r, &["ttfb_ms"]), &ok),
            prompt_tokens_evaluated: pick(&|r| num(r, &["server_timings", "prompt_n"]), &ok),
            prompt_tokens_cached: pick(&|r| num(r, &["server_timings", "cache_n"]), &ok),
            cache_read_tokens: pick(&|r| num(r, &["usage", "cache_read_input_tokens"]), &ok),
            first_error: recs
                .iter()
                .find_map(|r| r["error"].as_str().map(str::to_string)),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_match_numpy_linear() {
        let xs: Vec<f64> = (1..=10).map(f64::from).collect();
        // numpy.percentile(range(1, 11), [50, 95]) == [5.5, 9.55]
        assert!((percentile(&xs, 50.0) - 5.5).abs() < 1e-12);
        assert!((percentile(&xs, 95.0) - 9.55).abs() < 1e-12);
        assert_eq!(percentile(&[3.0], 95.0), 3.0);
    }
}
