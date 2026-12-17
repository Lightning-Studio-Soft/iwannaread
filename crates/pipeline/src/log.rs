//! The pipeline's JSONL log and its running measurements.

use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

/// One JSON object per line, each stamped with `t_ns` (`CLOCK_MONOTONIC`).
/// A log that failed to open, or none, swallows records.
#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<Option<std::io::BufWriter<std::fs::File>>>>);

impl Log {
    /// A new log at `path`, or the end of an existing one with `append`.
    pub fn open(path: Option<&Path>, append: bool) -> Self {
        let opened = |p: &Path| {
            std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .append(append)
                .truncate(!append)
                .open(p)
        };
        let file = path.and_then(|p| match opened(p) {
            Ok(f) => Some(std::io::BufWriter::new(f)),
            Err(e) => {
                tracing::error!(path = %p.display(), %e, "cannot open the pipeline log");
                None
            }
        });
        Self(Arc::new(Mutex::new(file)))
    }

    pub fn write(&self, mut record: Value) {
        if let Value::Object(m) = &mut record {
            m.insert("t_ns".into(), json!(iwr_bus::clock::monotonic_ns()));
        }
        if let Ok(mut guard) = self.0.lock()
            && let Some(f) = guard.as_mut()
        {
            let _ = writeln!(f, "{record}");
            let _ = f.flush();
        }
    }
}

/// p50 / p95 / max of a sample, in its own unit.
pub fn percentiles(v: &[f64]) -> Value {
    if v.is_empty() {
        return json!({"n": 0});
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let q = |p: f64| {
        // Nearest rank.
        let i = ((p * s.len() as f64).ceil() as usize).clamp(1, s.len()) - 1;
        s[i]
    };
    json!({
        "n": s.len(),
        "p50": round2(q(0.50)),
        "p95": round2(q(0.95)),
        "max": round2(s[s.len() - 1]),
    })
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// How many values [`Samples`] keeps.
const SAMPLE_CAPACITY: usize = 4096;

/// A measurement series that stays bounded however long the session runs: up
/// to [`SAMPLE_CAPACITY`] values are kept exactly (so a short run's
/// percentiles are exact); after that a uniform random sample (reservoir
/// sampling, Algorithm R) stands for the rest. The count and the maximum are
/// always exact. One value arrives per captured frame, 30 to 60 a second.
#[derive(Debug)]
pub struct Samples {
    kept: Vec<f64>,
    seen: u64,
    max: f64,
    /// xorshift64 state: the same series always samples the same way.
    rng: u64,
}

impl Default for Samples {
    fn default() -> Self {
        Self {
            kept: Vec::new(),
            seen: 0,
            max: f64::NEG_INFINITY,
            rng: 0x9E37_79B9_7F4A_7C15,
        }
    }
}

impl Samples {
    pub fn push(&mut self, x: f64) {
        self.seen += 1;
        if x.total_cmp(&self.max).is_gt() {
            self.max = x;
        }
        if self.kept.len() < SAMPLE_CAPACITY {
            self.kept.push(x);
            return;
        }
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        let slot = self.rng % self.seen;
        if let Some(s) = self.kept.get_mut(slot as usize) {
            *s = x;
        }
    }

    /// Values pushed, kept or not.
    #[cfg(test)]
    fn len(&self) -> u64 {
        self.seen
    }

    /// p50 / p95 / max like [`percentiles`]: `n` and `max` are exact, the
    /// percentiles are of the kept values.
    pub fn percentiles(&self) -> Value {
        let mut v = percentiles(&self.kept);
        if let Some(o) = v.as_object_mut().filter(|_| self.seen > 0) {
            o.insert("n".into(), json!(self.seen));
            o.insert("max".into(), json!(round2(self.max)));
        }
        v
    }
}

/// Measurements collected while running; summarised at stop.
#[derive(Debug, Default)]
pub struct Metrics {
    /// Frame presentation (compositor time) to frame in hand, ms.
    pub capture_lag_ms: Samples,
    /// Time spent in the change gate per frame, ms.
    pub gate_ms: Samples,
    pub frames: u64,
    pub idle_frames: u64,
    pub settles: u64,
    pub ocr_detect_ms: Samples,
    pub ocr_recognize_ms: Samples,
    pub ocr_total_ms: Samples,
    /// Lines recognised per settled read (detected boxes that were read again).
    pub ocr_lines_recognized: Samples,
    pub self_ocr_rejected: u64,
    pub duplicates: u64,
    pub unchanged: u64,
    /// Settled frames replaced by a newer one before OCR read them.
    pub stale_reads: u64,
    /// Request sent to first shown text, ms (translator only, no TM hits).
    pub ttft_ms: Samples,
    pub tm_hits: u64,
    pub translations: u64,
    /// Read on press: presses in the game's window, read-now requests, and
    /// settled changes dropped because no press came before them.
    pub presses: u64,
    pub read_now: u64,
    pub unarmed_settles: u64,
}

impl Metrics {
    pub fn summary(&self) -> Value {
        json!({
            "event": "summary",
            "frames": self.frames,
            "idle_frames": self.idle_frames,
            "settles": self.settles,
            "capture_lag_ms": self.capture_lag_ms.percentiles(),
            "gate_ms": self.gate_ms.percentiles(),
            "ocr_detect_ms": self.ocr_detect_ms.percentiles(),
            "ocr_recognize_ms": self.ocr_recognize_ms.percentiles(),
            "ocr_total_ms": self.ocr_total_ms.percentiles(),
            "ocr_lines_recognized": self.ocr_lines_recognized.percentiles(),
            "self_ocr_rejected": self.self_ocr_rejected,
            "duplicates": self.duplicates,
            "unchanged": self.unchanged,
            "stale_reads": self.stale_reads,
            "ttft_ms": self.ttft_ms.percentiles(),
            "tm_hits": self.tm_hits,
            "translations": self.translations,
            "presses": self.presses,
            "read_now": self.read_now,
            "unarmed_settles": self.unarmed_settles,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank_percentiles() {
        let v: Vec<f64> = (1..=20).map(f64::from).collect();
        let p = percentiles(&v);
        assert_eq!(p["p50"], 10.0);
        assert_eq!(p["p95"], 19.0);
        assert_eq!(p["max"], 20.0);
        assert_eq!(percentiles(&[])["n"], 0);
    }

    #[test]
    fn a_short_series_summarises_exactly_as_before() {
        let mut s = Samples::default();
        assert_eq!(s.percentiles(), json!({"n": 0}));
        let v: Vec<f64> = (1..=20).rev().map(f64::from).collect();
        for x in &v {
            s.push(*x);
        }
        assert_eq!(s.percentiles(), percentiles(&v));
    }

    #[test]
    fn a_long_series_stays_bounded_and_keeps_count_and_max() {
        let mut s = Samples::default();
        let n = 10 * SAMPLE_CAPACITY as u64;
        for i in 1..=n {
            // The maximum arrives early, where a sample may well drop it.
            s.push(if i == 5 { 1e6 } else { (i % 100) as f64 });
        }
        assert_eq!(s.kept.len(), SAMPLE_CAPACITY);
        assert_eq!(s.len(), n);
        let p = s.percentiles();
        assert_eq!(p["n"], n);
        assert_eq!(p["max"], 1e6);
        // Uniform 0..99: the sample's median and p95 are close to the truth.
        let (p50, p95) = (p["p50"].as_f64().unwrap(), p["p95"].as_f64().unwrap());
        assert!((p50 - 49.0).abs() <= 6.0, "p50 {p50}");
        assert!((p95 - 94.0).abs() <= 4.0, "p95 {p95}");
    }
}
