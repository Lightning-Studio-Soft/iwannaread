//! Aggregates per-crop results into results.json and a readable results.md.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::BufRead;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use serde::Serialize;

use crate::{Record, RunMeta};

pub const BUCKETS: &[&str] = &[
    "ja-clean",
    "ja-outline",
    "ja-ruby",
    "ja-pixel",
    "ja-vertical",
    "ja-typewriter",
    "en-clean",
    "en-outline",
    "ko-clean",
];

/// Horizontal VN/game dialogue boxes: the S2 latency target population.
pub const DIALOGUE: &[&str] = &[
    "ja-clean",
    "ja-outline",
    "ja-ruby",
    "ja-pixel",
    "ja-typewriter",
    "en-clean",
    "en-outline",
    "ko-clean",
];

#[derive(Serialize, Clone, Copy, Default)]
pub struct Lat {
    pub n: usize,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub mean: f64,
    pub max: f64,
}

/// Nearest-rank percentile.
pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

fn lat(mut v: Vec<f64>) -> Lat {
    v.sort_by(|a, b| a.total_cmp(b));
    if v.is_empty() {
        return Lat::default();
    }
    Lat {
        n: v.len(),
        p50: percentile(&v, 50.0),
        p95: percentile(&v, 95.0),
        p99: percentile(&v, 99.0),
        mean: v.iter().sum::<f64>() / v.len() as f64,
        max: *v.last().unwrap_or(&f64::NAN),
    }
}

#[derive(Serialize, Clone, Copy, Default)]
pub struct Cer {
    pub n: usize,
    pub ref_chars: usize,
    pub cer: f64,
    pub cer_raw: f64,
    pub cer_with_furigana: f64,
    /// Primary hypothesis with all whitespace ignored.
    pub cer_no_space: f64,
    /// Share of crops recognised exactly (primary score has no edits).
    pub exact: f64,
}

fn cer(recs: &[&Record]) -> Cer {
    let sum = |f: &dyn Fn(&Record) -> crate::cer::Score| {
        let (e, r) = recs.iter().fold((0usize, 0usize), |(e, r), x| {
            (e + f(x).edits, r + f(x).ref_len)
        });
        if r == 0 {
            f64::NAN
        } else {
            e as f64 / r as f64
        }
    };
    Cer {
        n: recs.len(),
        ref_chars: recs.iter().map(|r| r.score.ref_len).sum(),
        cer: sum(&|r| r.score),
        cer_raw: sum(&|r| r.score_raw),
        cer_with_furigana: sum(&|r| r.score_with_furigana),
        cer_no_space: sum(&|r| r.score_no_space),
        exact: recs.iter().filter(|r| r.score.edits == 0).count() as f64 / recs.len().max(1) as f64,
    }
}

#[derive(Serialize)]
pub struct RunSummary {
    pub engine: String,
    pub threads: String,
    pub file: String,
    pub load_ms: f64,
    pub crops: usize,
    pub rayon_threads: usize,
    pub cpu_affinity: Option<String>,
    pub passes: usize,
    pub loadavg_start: String,
    pub loadavg_end: String,
    pub output_mismatches_across_passes: usize,
    /// Process CPU time per crop (all threads), first pass.
    pub cpu_ms: Lat,
    /// First timed pass.
    pub latency_all: Lat,
    pub latency_dialogue: Lat,
    pub latency_per_bucket: BTreeMap<String, Lat>,
    /// Per-crop minimum over all passes (interference-reduced).
    pub latency_min_all: Lat,
    pub latency_min_dialogue: Lat,
    pub latency_min_per_bucket: BTreeMap<String, Lat>,
    pub stage1_ms: Option<Lat>,
    pub stage2_ms: Option<Lat>,
    pub cer_all: Cer,
    pub cer_per_bucket: BTreeMap<String, Cer>,
}

fn read(path: &Path) -> Result<(RunMeta, Vec<Record>)> {
    let f = std::fs::File::open(path).with_context(|| path.display().to_string())?;
    let mut lines = std::io::BufReader::new(f).lines();
    let first = lines
        .next()
        .ok_or_else(|| anyhow!("empty {}", path.display()))??;
    let v: serde_json::Value = serde_json::from_str(&first)?;
    let meta: RunMeta =
        serde_json::from_value(v.get("meta").cloned().ok_or_else(|| anyhow!("no meta"))?)?;
    let mut recs = Vec::new();
    for l in lines {
        let l = l?;
        if !l.trim().is_empty() {
            let mut r: Record = serde_json::from_str(&l)?;
            crate::rescore(&mut r);
            recs.push(r);
        }
    }
    Ok((meta, recs))
}

pub fn summarise(path: &Path) -> Result<RunSummary> {
    let (meta, recs) = read(path)?;
    let all: Vec<&Record> = recs.iter().collect();
    let dlg: Vec<&Record> = recs
        .iter()
        .filter(|r| DIALOGUE.contains(&r.bucket.as_str()))
        .collect();
    let min_ms = |r: &Record| r.times_ms.iter().copied().fold(r.total_ms, f64::min);
    let mut lpb = BTreeMap::new();
    let mut mpb = BTreeMap::new();
    let mut cpb = BTreeMap::new();
    for b in BUCKETS {
        let rs: Vec<&Record> = recs.iter().filter(|r| r.bucket == *b).collect();
        if rs.is_empty() {
            continue;
        }
        lpb.insert(b.to_string(), lat(rs.iter().map(|r| r.total_ms).collect()));
        mpb.insert(b.to_string(), lat(rs.iter().map(|r| min_ms(r)).collect()));
        cpb.insert(b.to_string(), cer(&rs));
    }
    let s1: Vec<f64> = recs.iter().filter_map(|r| r.det_ms).collect();
    let s2: Vec<f64> = recs.iter().filter_map(|r| r.rec_ms).collect();
    Ok(RunSummary {
        engine: meta.engine,
        threads: meta.threads,
        file: path
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default(),
        load_ms: meta.load_ms,
        crops: recs.len(),
        rayon_threads: meta.rayon_threads,
        cpu_affinity: meta.cpu_affinity,
        passes: meta.passes,
        loadavg_start: meta.loadavg_start,
        loadavg_end: meta.loadavg_end,
        output_mismatches_across_passes: meta.output_mismatches_across_passes,
        cpu_ms: lat(recs.iter().map(|r| r.cpu_ms).collect()),
        latency_all: lat(all.iter().map(|r| r.total_ms).collect()),
        latency_dialogue: lat(dlg.iter().map(|r| r.total_ms).collect()),
        latency_per_bucket: lpb,
        latency_min_all: lat(all.iter().map(|r| min_ms(r)).collect()),
        latency_min_dialogue: lat(dlg.iter().map(|r| min_ms(r)).collect()),
        latency_min_per_bucket: mpb,
        stage1_ms: if s1.is_empty() { None } else { Some(lat(s1)) },
        stage2_ms: if s2.is_empty() { None } else { Some(lat(s2)) },
        cer_all: cer(&all),
        cer_per_bucket: cpb,
    })
}

fn pct(x: f64) -> String {
    if x.is_nan() {
        "–".into()
    } else {
        format!("{:.1}", x * 100.0)
    }
}

pub fn report(results: &[PathBuf], json: &Path, md: &Path) -> Result<()> {
    let runs: Vec<RunSummary> = results
        .iter()
        .map(|p| summarise(p))
        .collect::<Result<_>>()?;
    // CER must not depend on the thread count: check that the runs of one
    // engine agree exactly.
    let mut cer_consistent = true;
    for a in &runs {
        for b in &runs {
            if a.engine == b.engine {
                for (k, v) in &a.cer_per_bucket {
                    if let Some(w) = b.cer_per_bucket.get(k)
                        && (v.cer - w.cer).abs() > 1e-12
                    {
                        cer_consistent = false;
                    }
                }
            }
        }
    }
    let out = serde_json::json!({
        "dataset": "ocr-synth-v1 (360 crops, 40 per bucket)",
        "percentile_method": "nearest rank",
        "cer_definition": "Levenshtein over Unicode scalar values after NFKC; Japanese drops all whitespace, other languages collapse whitespace; lines joined in reading order (no separator for Japanese, one space otherwise); micro-averaged per bucket (total edits / total reference chars)",
        "cer_identical_across_thread_counts": cer_consistent,
        "runs": runs,
    });
    std::fs::write(json, serde_json::to_string_pretty(&out)? + "\n")?;

    let mut m = String::new();
    writeln!(m, "# S2 OCR benchmark results\n")?;
    writeln!(
        m,
        "Generated by `ocr-bench report` from the per-crop result files. Dataset: `ocr-synth-v1`, 360 crops, 40 per bucket. Machine: AMD Ryzen AI Max+ 395 (16 Zen 5 cores, 32 threads), CPU execution provider only.\n"
    )?;
    writeln!(
        m,
        "- **Latency** is one `Engine::ocr` call per crop: detection plus recognition including pre- and post-processing, image already decoded in memory. Ten warm-up calls per run are excluded. Percentiles are nearest-rank. Each run makes several timed passes over the set; tables show the first pass and the per-crop minimum over passes."
    )?;
    writeln!(
        m,
        "- Thread configurations: **default** = ONNX Runtime defaults (one intra-op thread per physical core, i.e. 16, spin-waiting on), default rayon pool, no CPU pinning. **4** = ORT intra-op 4, `RAYON_NUM_THREADS=4`, process pinned to CPUs 0-3 (four physical cores) with `taskset`, as a 4-core laptop proxy. **4-nospin** = as **4** with `session.intra_op.allow_spinning=0`, the best pinned setting in `scripts/thread-sweep.sh`."
    )?;
    writeln!(
        m,
        "- **CER** = edits / reference characters after NFKC, micro-averaged per bucket; Japanese ignores whitespace. Furigana are excluded from the reference; for Japanese the hypothesis drops boxes thinner than {}x the body text, the character-weighted median line thickness (furigana filter, `order::drop_furigana`). CER identical across thread counts: **{cer_consistent}**.\n",
        crate::order::FURIGANA_RATIO
    )?;

    let la1 = |s: &str| s.split_whitespace().next().unwrap_or("?").to_string();
    writeln!(
        m,
        "## Latency per crop (ms), first timed pass, all 360 crops\n"
    )?;
    writeln!(
        m,
        "| Engine | Threads | p50 | p95 | p99 | max | mean | dialogue p95 (no vertical) | stage 1 p50 | stage 2 p50 | CPU ms p50 | load avg (1 min) start / end | model load |"
    )?;
    writeln!(
        m,
        "|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|---:|"
    )?;
    for r in &runs {
        let a = r.latency_all;
        writeln!(
            m,
            "| {} | {} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {} | {} | {:.0} | {} / {} | {:.0} |",
            r.engine,
            r.threads,
            a.p50,
            a.p95,
            a.p99,
            a.max,
            a.mean,
            r.latency_dialogue.p95,
            r.stage1_ms
                .map(|l| format!("{:.1}", l.p50))
                .unwrap_or("–".into()),
            r.stage2_ms
                .map(|l| format!("{:.1}", l.p50))
                .unwrap_or("–".into()),
            r.cpu_ms.p50,
            la1(&r.loadavg_start),
            la1(&r.loadavg_end),
            r.load_ms
        )?;
    }
    writeln!(
        m,
        "\nStage 1/2 are detection/recognition for meikiocr and encoder/decoder for manga-ocr. oar-ocr runs PP-OCR detection and recognition as one call, so no split is reported for it. CPU ms is process CPU time (all threads, including spin-waiting) per crop.\n"
    )?;

    writeln!(
        m,
        "## Latency per crop (ms), minimum over passes (interference-reduced)\n"
    )?;
    writeln!(
        m,
        "Each crop's fastest time across the timed passes. Other load on the shared workstation only adds time, so this approximates an otherwise idle machine.\n"
    )?;
    writeln!(
        m,
        "| Engine | Threads | passes | p50 | p95 | p99 | max | dialogue p95 (no vertical) | ja-vertical p95 | output mismatches across passes |"
    )?;
    writeln!(m, "|---|---|---:|---:|---:|---:|---:|---:|---:|---:|")?;
    for r in &runs {
        let a = r.latency_min_all;
        writeln!(
            m,
            "| {} | {} | {} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {} | {} |",
            r.engine,
            r.threads,
            r.passes,
            a.p50,
            a.p95,
            a.p99,
            a.max,
            r.latency_min_dialogue.p95,
            r.latency_min_per_bucket
                .get("ja-vertical")
                .map(|l| format!("{:.1}", l.p95))
                .unwrap_or("–".into()),
            r.output_mismatches_across_passes
        )?;
    }
    writeln!(m)?;

    writeln!(m, "## p95 latency per bucket (ms), minimum over passes\n")?;
    write!(m, "| Engine | Threads |")?;
    for b in BUCKETS {
        write!(m, " {b} |")?;
    }
    writeln!(m)?;
    writeln!(m, "|---|---|{}", "---:|".repeat(BUCKETS.len()))?;
    for r in &runs {
        write!(m, "| {} | {} |", r.engine, r.threads)?;
        for b in BUCKETS {
            write!(
                m,
                " {} |",
                r.latency_min_per_bucket
                    .get(*b)
                    .map(|l| format!("{:.1}", l.p95))
                    .unwrap_or("–".into())
            )?;
        }
        writeln!(m)?;
    }

    writeln!(m, "\n## CER per bucket (%)\n")?;
    write!(m, "| Engine |")?;
    for b in BUCKETS {
        write!(m, " {b} |")?;
    }
    writeln!(m, " all |")?;
    writeln!(m, "|---|{}", "---:|".repeat(BUCKETS.len() + 1))?;
    let mut seen = Vec::new();
    for r in &runs {
        if seen.contains(&r.engine) {
            continue;
        }
        seen.push(r.engine.clone());
        write!(m, "| {} |", r.engine)?;
        for b in BUCKETS {
            write!(
                m,
                " {} |",
                r.cer_per_bucket
                    .get(*b)
                    .map(|c| pct(c.cer))
                    .unwrap_or("–".into())
            )?;
        }
        writeln!(m, " {} |", pct(r.cer_all.cer))?;
    }

    writeln!(
        m,
        "\n## Exact-match rate per bucket (% of crops with zero edits)\n"
    )?;
    write!(m, "| Engine |")?;
    for b in BUCKETS {
        write!(m, " {b} |")?;
    }
    writeln!(m)?;
    writeln!(m, "|---|{}", "---:|".repeat(BUCKETS.len()))?;
    seen.clear();
    for r in &runs {
        if seen.contains(&r.engine) {
            continue;
        }
        seen.push(r.engine.clone());
        write!(m, "| {} |", r.engine)?;
        for b in BUCKETS {
            write!(
                m,
                " {} |",
                r.cer_per_bucket
                    .get(*b)
                    .map(|c| format!("{:.0}", c.exact * 100.0))
                    .unwrap_or("–".into())
            )?;
        }
        writeln!(m)?;
    }

    writeln!(m, "\n## Furigana handling on ja-ruby (CER %)\n")?;
    writeln!(
        m,
        "| Engine | filtered hyp vs base ref (primary) | raw hyp vs base ref | raw hyp vs ref with furigana |"
    )?;
    writeln!(m, "|---|---:|---:|---:|")?;
    seen.clear();
    for r in &runs {
        if seen.contains(&r.engine) {
            continue;
        }
        seen.push(r.engine.clone());
        if let Some(c) = r.cer_per_bucket.get("ja-ruby") {
            writeln!(
                m,
                "| {} | {} | {} | {} |",
                r.engine,
                pct(c.cer),
                pct(c.cer_raw),
                pct(c.cer_with_furigana)
            )?;
        }
    }

    writeln!(
        m,
        "\n## English and Korean: CER with and without whitespace (%)\n"
    )?;
    writeln!(
        m,
        "Missing or extra spaces count as errors in the main table. Japanese already ignores whitespace.\n"
    )?;
    writeln!(
        m,
        "| Engine | en-clean | en-clean, no spaces | en-outline | en-outline, no spaces | ko-clean | ko-clean, no spaces |"
    )?;
    writeln!(m, "|---|---:|---:|---:|---:|---:|---:|")?;
    seen.clear();
    for r in &runs {
        if seen.contains(&r.engine) {
            continue;
        }
        seen.push(r.engine.clone());
        write!(m, "| {} |", r.engine)?;
        for b in ["en-clean", "en-outline", "ko-clean"] {
            match r.cer_per_bucket.get(b) {
                Some(c) => write!(m, " {} | {} |", pct(c.cer), pct(c.cer_no_space))?,
                None => write!(m, " – | – |")?,
            }
        }
        writeln!(m)?;
    }
    std::fs::write(md, m)?;
    eprintln!("wrote {} and {}", json.display(), md.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank() {
        let v: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(percentile(&v, 50.0), 50.0);
        assert_eq!(percentile(&v, 95.0), 95.0);
        assert_eq!(percentile(&v, 99.0), 99.0);
        assert_eq!(percentile(&[7.0], 95.0), 7.0);
        let w = [1.0, 2.0, 3.0, 4.0];
        assert_eq!(percentile(&w, 50.0), 2.0);
        assert_eq!(percentile(&w, 95.0), 4.0);
    }
}
