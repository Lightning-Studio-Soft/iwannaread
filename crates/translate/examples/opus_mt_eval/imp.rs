//! The Linux implementation of the `opus_mt_eval` example (see main.rs).

use super::eval;

use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use iwr_translate::clean::{CleanContext, clean_answer};
use iwr_translate::opus_mt::{OpusMt, OpusMtConfig, Precision};
use serde_json::json;

pub type Res<T> = Result<T, Box<dyn std::error::Error>>;

struct Args {
    model_dir: PathBuf,
    precision: Precision,
    threads: usize,
    out: Option<PathBuf>,
    tokens_out: Option<PathBuf>,
    limit: Option<usize>,
    loop_guard: bool,
    prepacking: bool,
}

fn args() -> Res<Args> {
    let mut a = Args {
        model_dir: eval::repo_root().join(".cache/models/Xenova__opus-mt-ja-en"),
        precision: Precision::Int8,
        threads: 4,
        out: None,
        tokens_out: None,
        limit: None,
        loop_guard: true,
        prepacking: true,
    };
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut v = || it.next().ok_or_else(|| format!("{k} needs a value"));
        match k.as_str() {
            "--model-dir" => a.model_dir = v()?.into(),
            "--precision" => {
                a.precision = match v()?.as_str() {
                    "fp32" => Precision::Fp32,
                    "int8" => Precision::Int8,
                    p => return Err(format!("unknown precision {p}").into()),
                }
            }
            "--threads" => a.threads = v()?.parse()?,
            "--out" => a.out = Some(v()?.into()),
            "--tokens-out" => a.tokens_out = Some(v()?.into()),
            "--limit" => a.limit = Some(v()?.parse()?),
            "--no-loop-guard" => a.loop_guard = false,
            "--no-prepack" => a.prepacking = false,
            other => return Err(format!("unknown argument {other}").into()),
        }
    }
    Ok(a)
}

fn loadavg() -> String {
    std::fs::read_to_string("/proc/loadavg")
        .map(|s| s.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    // Linear interpolation (numpy's default), as in spike S3.
    let rank = p / 100.0 * (sorted.len() - 1) as f64;
    let (lo, hi) = (rank.floor() as usize, rank.ceil() as usize);
    sorted[lo] + (sorted[hi] - sorted[lo]) * (rank - lo as f64)
}

pub fn main() -> Res<()> {
    let a = args()?;
    let cfg = OpusMtConfig {
        precision: a.precision,
        intra_threads: a.threads,
        loop_guard: a.loop_guard,
        prepacking: a.prepacking,
        ..OpusMtConfig::default()
    };
    let load_start = Instant::now();
    let model = OpusMt::load(&a.model_dir, &cfg)?;
    let load_ms = load_start.elapsed().as_secs_f64() * 1e3;
    eprintln!(
        "loaded {:?} in {load_ms:.0} ms (load average {})",
        a.precision,
        loadavg()
    );

    let scenes = eval::load()?;
    let lines: Vec<&eval::Line> = scenes
        .iter()
        .flat_map(|s| &s.lines)
        .take(a.limit.unwrap_or(usize::MAX))
        .collect();

    if let Some(path) = &a.tokens_out {
        let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
        for l in &lines {
            let tok = model.tokenizer();
            writeln!(
                f,
                "{}",
                json!({"id": l.id, "pieces": tok.pieces(&l.ja), "ids": tok.encode(&l.ja)})
            )?;
        }
        eprintln!(
            "wrote token ids for {} lines to {}",
            lines.len(),
            path.display()
        );
    }

    // One warm-up line, not recorded (first-run allocations).
    let _ = model.translate("こんにちは。")?;

    let mut out = match &a.out {
        Some(p) => Some(std::io::BufWriter::new(std::fs::File::create(p)?)),
        None => None,
    };
    let load_before = loadavg();
    let (mut totals, mut firsts) = (Vec::new(), Vec::new());
    for l in &lines {
        let (raw, stats) = model.translate(&l.ja)?;
        let cleaned = clean_answer(&raw, &CleanContext::plain(&l.ja));
        totals.push(stats.total_ms);
        if let Some(f) = stats.first_token_ms {
            firsts.push(f);
        }
        let rec = json!({
            "id": l.id, "scene": l.scene, "register": l.register,
            "hyp": cleaned.text, "raw_text": raw, "reference": l.en,
            "issues": cleaned.issues.iter().map(|i| format!("{i:?}")).collect::<Vec<_>>(),
            "input_tokens": stats.input_tokens, "output_tokens": stats.output_tokens, "output_ids": stats.output_ids,
            "loop_breaks": stats.loop_breaks,
            "encode_ms": stats.encode_ms, "first_token_ms": stats.first_token_ms, "total_ms": stats.total_ms,
            "loadavg": loadavg(),
        });
        if let Some(o) = out.as_mut() {
            writeln!(o, "{rec}")?;
        }
        eprintln!("{} {:.0} ms  {}", l.id, stats.total_ms, cleaned.text);
    }
    totals.sort_by(f64::total_cmp);
    firsts.sort_by(f64::total_cmp);
    let mean = totals.iter().sum::<f64>() / totals.len().max(1) as f64;
    let summary = json!({
        "precision": format!("{:?}", a.precision), "intra_threads": a.threads, "loop_guard": a.loop_guard, "prepacking": a.prepacking,
        "lines": totals.len(),
        "load_ms": load_ms,
        "total_ms": {"p50": percentile(&totals, 50.0), "p95": percentile(&totals, 95.0), "mean": mean,
                      "min": totals.first(), "max": totals.last()},
        "first_token_ms": {"p50": percentile(&firsts, 50.0), "p95": percentile(&firsts, 95.0)},
        "loadavg_before": load_before, "loadavg_after": loadavg(),
    });
    println!("{}", serde_json::to_string_pretty(&summary)?);
    Ok(())
}
