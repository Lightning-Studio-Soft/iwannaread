//! The speed check: a fixed handful of lines from the CC0 evaluation set
//! (`eval/mt/vn-lines-v1.jsonl`) translated through the real client, timing
//! the first text and the whole line.

use std::time::{Duration, Instant};

use futures::StreamExt;
use iwr_core::{Generation, Segment};
use iwr_translate::{
    ContextConfig, ContextEngine, Delta, OpenAiCompatConfig, OpenAiCompatTranslator,
    TranslationSession,
};
use serde::{Deserialize, Serialize};

/// The lines, one per row of `data/speed-lines.txt` (a test checks each is in the eval set).
pub const LINES: &str = include_str!("../data/speed-lines.txt");

/// A line slower than this at the median is "slow" to the user.
pub const SLOW_LINE_MS: u64 = 1500;

/// Which request settings the server needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Flavour {
    /// llama-server (ours or the user's), LM Studio and others.
    Llama,
    Ollama,
}

impl Flavour {
    pub fn config(self, base_url: &str, model: &str) -> OpenAiCompatConfig {
        match self {
            Flavour::Llama => OpenAiCompatConfig::llama_cpp(base_url, model),
            Flavour::Ollama => OpenAiCompatConfig::ollama(base_url, model),
        }
    }
}

/// What the check found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub model: String,
    pub lines: u32,
    /// The first line is a cold start (the model's first request); the
    /// medians leave it out.
    pub first_text_p50_ms: u64,
    pub line_p50_ms: u64,
    pub line_p95_ms: u64,
    pub cold_ms: u64,
    pub loadavg: String,
    /// Seconds since the Unix epoch.
    pub at: u64,
}

impl Report {
    pub fn slow(&self) -> bool {
        self.line_p50_ms > SLOW_LINE_MS
    }

    /// One plain sentence for Settings.
    pub fn summary(&self) -> String {
        let base = format!(
            "A line takes {} on {} (the first text in {}).",
            seconds(self.line_p50_ms),
            iwr_core::words::this_pc(),
            seconds(self.first_text_p50_ms)
        );
        if self.slow() {
            format!("{base} That is slow for reading along.")
        } else {
            base
        }
    }
}

/// A time for the user: one decimal, and "under 0.1 s" when it would round to
/// 0.0 (a first text in under 50 ms read as a broken check).
pub fn seconds(ms: u64) -> String {
    if ms < 50 {
        "under 0.1 s".to_owned()
    } else {
        format!("{:.1} s", ms as f64 / 1000.0)
    }
}

fn percentile(sorted: &[u64], p: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let i = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[i.min(sorted.len() - 1)]
}

/// Translates every line once (the first, cold, is timed apart) and reports.
pub async fn run(flavour: Flavour, base_url: &str, model: &str) -> Result<Report, String> {
    let mut cfg = flavour.config(base_url, model);
    cfg.timeout = Duration::from_secs(120);
    let session = TranslationSession::new(
        OpenAiCompatTranslator::new(None, cfg),
        ContextEngine::new(ContextConfig::default()),
    );
    let (mut first, mut whole) = (Vec::new(), Vec::new());
    let mut cold = 0;
    let rows: Vec<&str> = LINES.lines().filter(|l| !l.trim().is_empty()).collect();
    for (i, text) in rows.iter().enumerate() {
        let began = Instant::now();
        let mut stream = session.translate(Generation(i as u64 + 1), Segment::new(*text));
        let mut first_text = None;
        let mut answered = false;
        while let Some(item) = stream.next().await {
            match item.map_err(|e| e.to_string())? {
                Delta::Text(t) if first_text.is_none() && !t.is_empty() => {
                    first_text = Some(began.elapsed());
                }
                Delta::Text(_) => {}
                Delta::Done(c) => {
                    answered = !c.text.trim().is_empty();
                }
            }
        }
        if !answered {
            return Err("the model answered with nothing".into());
        }
        let total = began.elapsed().as_millis() as u64;
        if i == 0 {
            cold = total;
        } else {
            whole.push(total);
            first.push(first_text.map_or(total, |d| d.as_millis() as u64));
        }
    }
    first.sort_unstable();
    whole.sort_unstable();
    Ok(Report {
        model: model.to_owned(),
        lines: rows.len() as u32,
        first_text_p50_ms: percentile(&first, 0.5),
        line_p50_ms: percentile(&whole, 0.5),
        line_p95_ms: percentile(&whole, 0.95),
        cold_ms: cold,
        loadavg: std::fs::read_to_string("/proc/loadavg")
            .map(|s| s.trim().to_owned())
            .unwrap_or_default(),
        at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    })
}

/// [`run`] on a throwaway runtime, for the manager's threads.
pub fn run_blocking(flavour: Flavour, base_url: &str, model: &str) -> Result<Report, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(run(flavour, base_url, model))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_is_from_the_cc0_evaluation_set() {
        let eval = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../eval/mt/vn-lines-v1.jsonl"
        ))
        .unwrap_or_default();
        let rows: Vec<&str> = LINES.lines().filter(|l| !l.trim().is_empty()).collect();
        assert_eq!(rows.len(), 8);
        for r in rows {
            assert!(eval.contains(r), "{r}");
        }
    }

    #[test]
    fn percentiles_and_the_slow_verdict() {
        assert_eq!(percentile(&[10, 20, 30, 40, 50], 0.5), 30);
        assert_eq!(percentile(&[10, 20, 30, 40, 50], 0.95), 50);
        assert_eq!(percentile(&[], 0.5), 0);
        let mut r = Report {
            model: "m".into(),
            lines: 8,
            first_text_p50_ms: 300,
            line_p50_ms: 1500,
            line_p95_ms: 2000,
            cold_ms: 3000,
            loadavg: String::new(),
            at: 0,
        };
        assert!(!r.slow());
        r.line_p50_ms = 1501;
        assert!(r.slow() && r.summary().contains("slow"));
    }

    /// A first text in under 50 ms rounded to "0.0 s", which looked broken.
    #[test]
    fn a_very_fast_first_text_is_not_zero_seconds() {
        assert_eq!(seconds(0), "under 0.1 s");
        assert_eq!(seconds(49), "under 0.1 s");
        assert_eq!(seconds(50), "0.1 s");
        assert_eq!(seconds(1500), "1.5 s");
        let r = Report {
            model: "m".into(),
            lines: 8,
            first_text_p50_ms: 12,
            line_p50_ms: 359,
            line_p95_ms: 400,
            cold_ms: 900,
            loadavg: String::new(),
            at: 0,
        };
        iwr_core::words::force_mac(Some(false));
        assert_eq!(
            r.summary(),
            "A line takes 0.4 s on this PC (the first text in under 0.1 s)."
        );
        assert!(!r.summary().contains("0.0 s"));
    }
}
