//! S2 spike: local OCR latency and CER on the synthetic dialogue-box set.

mod cer;
mod data;
mod engines;
mod imgutil;
mod order;
mod report;
mod vis;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};

use engines::{Engine, OcrLine, Threads, ms_since};

#[derive(Parser)]
#[command(about)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print the inputs and outputs of ONNX models.
    Inspect { models: Vec<PathBuf> },
    /// Run one engine over the labelled set and write per-crop results.
    Run {
        #[arg(long, default_value = ".cache/eval/ocr-synth-v1")]
        data: PathBuf,
        #[arg(long, default_value = ".cache/models")]
        models: PathBuf,
        #[arg(long)]
        engine: String,
        /// ONNX Runtime intra-op threads ("default" leaves ORT's choice).
        #[arg(long, default_value = "default")]
        threads: String,
        #[arg(long)]
        out: PathBuf,
        /// Untimed warm-up inferences before the timed pass.
        #[arg(long, default_value_t = 10)]
        warmup: usize,
        #[arg(long)]
        bucket: Vec<String>,
        /// Timed passes over the set; later passes give interference-reduced (min) latencies.
        #[arg(long, default_value_t = 1)]
        passes: usize,
        /// ORT intra-op spin-waiting: "on" (ORT default) or "off".
        #[arg(long, default_value = "on")]
        spin: String,
    },
    /// Aggregate result files into results.json and results.md.
    Report {
        #[arg(long, num_args = 1..)]
        results: Vec<PathBuf>,
        #[arg(long)]
        json: PathBuf,
        #[arg(long)]
        md: PathBuf,
    },
    /// Draw detected boxes and recognised text versus ground truth.
    Vis {
        #[arg(long, default_value = ".cache/eval/ocr-synth-v1")]
        data: PathBuf,
        #[arg(long)]
        results: PathBuf,
        #[arg(long, num_args = 1..)]
        ids: Vec<String>,
        #[arg(long)]
        out_dir: PathBuf,
        #[arg(long, default_value = ".cache/fonts")]
        fonts: PathBuf,
        #[arg(long, default_value_t = 900)]
        width: u32,
    },
}

pub const ENGINES: &[&str] = &[
    "ppocr-v6-tiny",
    "ppocr-v6-small",
    "ppocr-v6-medium",
    "ppocr-v6-tinydet-smallrec",
    "ppocr-v6smalldet-korean-v5rec",
    "meiki-960x544",
    "meiki-320x192",
    "manga-ocr",
];

/// The single revision directory of a downloaded repo.
fn repo_dir(models: &Path, repo: &str) -> Result<PathBuf> {
    let base = models.join(repo.replace('/', "__"));
    let mut it = std::fs::read_dir(&base)
        .with_context(|| format!("{} (run scripts/fetch-models.sh)", base.display()))?;
    let e = it
        .next()
        .ok_or_else(|| anyhow!("empty {}", base.display()))??;
    Ok(e.path())
}

fn make_engine(name: &str, models: &Path, threads: Threads) -> Result<Box<dyn Engine>> {
    let pp = |r: &str| repo_dir(models, &format!("PaddlePaddle/{r}"));
    Ok(match name {
        "ppocr-v6-tiny" => Box::new(engines::ppocr::PpOcr::new(
            name,
            &pp("PP-OCRv6_tiny_det_onnx")?,
            &pp("PP-OCRv6_tiny_rec_onnx")?,
            threads,
        )?),
        "ppocr-v6-small" => Box::new(engines::ppocr::PpOcr::new(
            name,
            &pp("PP-OCRv6_small_det_onnx")?,
            &pp("PP-OCRv6_small_rec_onnx")?,
            threads,
        )?),
        "ppocr-v6-medium" => Box::new(engines::ppocr::PpOcr::new(
            name,
            &pp("PP-OCRv6_medium_det_onnx")?,
            &pp("PP-OCRv6_medium_rec_onnx")?,
            threads,
        )?),
        "ppocr-v6-tinydet-smallrec" => Box::new(engines::ppocr::PpOcr::new(
            name,
            &pp("PP-OCRv6_tiny_det_onnx")?,
            &pp("PP-OCRv6_small_rec_onnx")?,
            threads,
        )?),
        "ppocr-v6smalldet-korean-v5rec" => Box::new(engines::ppocr::PpOcr::new(
            name,
            &pp("PP-OCRv6_small_det_onnx")?,
            &pp("korean_PP-OCRv5_mobile_rec_onnx")?,
            threads,
        )?),
        "meiki-960x544" | "meiki-320x192" => {
            let det = repo_dir(models, "rtr46/meiki.text.detect.v0")?;
            let rec = repo_dir(models, "rtr46/meiki.txt.recognition.v0")?;
            let (w, h) = if name == "meiki-960x544" {
                (960, 544)
            } else {
                (320, 192)
            };
            let file = det.join(format!("meiki.text.detect.v0.1.{w}x{h}.onnx"));
            Box::new(engines::meiki::Meiki::new(
                name, &file, &rec, threads, w, h,
            )?)
        }
        "manga-ocr" => {
            let onnx = repo_dir(models, "onnx-community/manga-ocr-base-ONNX")?;
            let vocab = repo_dir(models, "kha-white/manga-ocr-base")?.join("vocab.txt");
            Box::new(engines::manga::MangaOcr::new(name, &onnx, &vocab, threads)?)
        }
        _ => bail!("unknown engine {name}; known: {ENGINES:?}"),
    })
}

/// One line of a results file.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    pub engine: String,
    pub threads: String,
    pub id: String,
    pub bucket: String,
    pub lang: String,
    pub total_ms: f64,
    pub det_ms: Option<f64>,
    pub rec_ms: Option<f64>,
    /// Process CPU time (user + system, all threads) spent in the call.
    #[serde(default)]
    pub cpu_ms: f64,
    /// Wall time of every pass (first entry = total_ms).
    #[serde(default)]
    pub times_ms: Vec<f64>,
    #[serde(default)]
    pub cpu_times_ms: Vec<f64>,
    pub reference: String,
    pub reference_with_furigana: String,
    /// All recognised lines in reading order.
    pub hypothesis: String,
    /// After dropping boxes thinner than 0.6x the thickest line (furigana filter).
    pub hypothesis_filtered: String,
    pub lines: Vec<OcrLine>,
    /// Primary: filtered hypothesis vs reference without furigana.
    pub score: cer::Score,
    /// Unfiltered hypothesis vs reference without furigana.
    pub score_raw: cer::Score,
    /// Unfiltered hypothesis vs reference with furigana lines.
    pub score_with_furigana: cer::Score,
    /// Primary hypothesis vs reference with all whitespace removed (matters for en/ko).
    #[serde(default)]
    pub score_no_space: cer::Score,
}

#[derive(Serialize, Deserialize)]
pub struct RunMeta {
    pub engine: String,
    pub threads: String,
    pub load_ms: f64,
    pub warmup: usize,
    pub crops: usize,
    pub ort_api_version: u32,
    pub rayon_threads: usize,
    pub cpu_affinity: Option<String>,
    /// /proc/loadavg before and after the timed pass (shared workstation).
    #[serde(default)]
    pub loadavg_start: String,
    #[serde(default)]
    pub loadavg_end: String,
    #[serde(default)]
    pub started_at_unix: u64,
    #[serde(default)]
    pub loadavg_after_each_pass: Vec<String>,
    #[serde(default = "one")]
    pub passes: usize,
    /// Crops whose recognised text differed from pass 1 in a later pass.
    #[serde(default)]
    pub output_mismatches_across_passes: usize,
}

fn one() -> usize {
    1
}

/// Recompute hypotheses and scores from the stored line boxes, so a change to
/// the reading order or furigana filter applies to old result files too.
/// The furigana filter runs only on Japanese, the only language with ruby.
pub fn rescore(rec: &mut Record) {
    let ordered = order::reading_order(rec.lines.clone());
    let filtered = if rec.lang == "ja" {
        order::reading_order(order::drop_furigana(rec.lines.clone()))
    } else {
        ordered.clone()
    };
    rec.hypothesis = cer::join_lines(
        &ordered.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(),
        &rec.lang,
    );
    rec.hypothesis_filtered = cer::join_lines(
        &filtered.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(),
        &rec.lang,
    );
    rec.score = cer::score(&rec.reference, &rec.hypothesis_filtered, &rec.lang);
    rec.score_raw = cer::score(&rec.reference, &rec.hypothesis, &rec.lang);
    rec.score_with_furigana = cer::score(&rec.reference_with_furigana, &rec.hypothesis, &rec.lang);
    // The "ja" normalisation drops all whitespace.
    rec.score_no_space = cer::score(&rec.reference, &rec.hypothesis_filtered, "ja");
    rec.lines = ordered;
}

/// User + system CPU time of this process, in milliseconds.
fn cpu_time_ms() -> f64 {
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: getrusage writes into the zeroed struct we own.
    let rc = unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    if rc != 0 {
        return f64::NAN;
    }
    let tv = |t: libc::timeval| t.tv_sec as f64 * 1000.0 + t.tv_usec as f64 / 1000.0;
    tv(ru.ru_utime) + tv(ru.ru_stime)
}

fn loadavg() -> String {
    std::fs::read_to_string("/proc/loadavg")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

#[allow(clippy::too_many_arguments)]
fn run(
    data_dir: &Path,
    models: &Path,
    engine: &str,
    threads: &str,
    spin: bool,
    out: &Path,
    warmup: usize,
    buckets: &[String],
    passes: usize,
) -> Result<()> {
    let th = Threads {
        intra: if threads == "default" {
            None
        } else {
            Some(threads.parse()?)
        },
        spin,
    };
    let label = if spin {
        threads.to_string()
    } else {
        format!("{threads}-nospin")
    };
    let mut labels = data::load(data_dir)?;
    if !buckets.is_empty() {
        labels.retain(|l| buckets.contains(&l.bucket));
    }
    let imgs: Vec<image::RgbImage> = labels
        .iter()
        .map(|l| {
            image::open(data_dir.join(&l.file))
                .map(|i| i.to_rgb8())
                .with_context(|| l.file.clone())
        })
        .collect::<Result<_>>()?;
    let t = Instant::now();
    let mut eng = make_engine(engine, models, th)?;
    let load_ms = ms_since(t);
    for k in 0..warmup.min(imgs.len()) {
        eng.ocr(&imgs[k * imgs.len() / warmup.max(1)])?;
    }
    let loadavg_start = loadavg();
    let started_at_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut records: Vec<Record> = Vec::with_capacity(imgs.len());
    let mut loadavg_between = Vec::new();
    let mut output_mismatches = 0usize;
    for pass in 0..passes.max(1) {
        for (i, (l, img)) in labels.iter().zip(&imgs).enumerate() {
            let c0 = cpu_time_ms();
            let t = Instant::now();
            let (lines, timing) = eng.ocr(img)?;
            let total_ms = ms_since(t);
            let cpu_ms = cpu_time_ms() - c0;
            if pass > 0 {
                let r = &mut records[i];
                r.times_ms.push(total_ms);
                r.cpu_times_ms.push(cpu_ms);
                let mut probe = r.clone();
                probe.lines = lines;
                rescore(&mut probe);
                if probe.hypothesis != r.hypothesis {
                    output_mismatches += 1;
                }
                continue;
            }
            let mut rec = Record {
                engine: engine.into(),
                threads: label.clone(),
                id: l.id.clone(),
                bucket: l.bucket.clone(),
                lang: l.lang.clone(),
                total_ms,
                det_ms: timing.det_ms,
                rec_ms: timing.rec_ms,
                cpu_ms,
                times_ms: vec![total_ms],
                cpu_times_ms: vec![cpu_ms],
                reference: cer::join_lines(&l.text.split('\n').collect::<Vec<_>>(), &l.lang),
                reference_with_furigana: cer::join_lines(
                    &l.text_with_furigana.split('\n').collect::<Vec<_>>(),
                    &l.lang,
                ),
                hypothesis: String::new(),
                hypothesis_filtered: String::new(),
                lines,
                score: cer::Score::default(),
                score_raw: cer::Score::default(),
                score_with_furigana: cer::Score::default(),
                score_no_space: cer::Score::default(),
            };
            rescore(&mut rec);
            records.push(rec);
        }
        loadavg_between.push(loadavg());
    }
    let meta = RunMeta {
        engine: engine.into(),
        threads: label.clone(),
        load_ms,
        warmup,
        crops: imgs.len(),
        ort_api_version: ort::MINOR_VERSION,
        rayon_threads: std::env::var("RAYON_NUM_THREADS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        cpu_affinity: std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("Cpus_allowed_list"))
                    .map(|l| l.split_whitespace().last().unwrap_or("").to_string())
            }),
        loadavg_start,
        loadavg_end: loadavg_between.last().cloned().unwrap_or_default(),
        loadavg_after_each_pass: loadavg_between,
        started_at_unix,
        passes: passes.max(1),
        output_mismatches_across_passes: output_mismatches,
    };
    let mut f = std::io::BufWriter::new(std::fs::File::create(out)?);
    writeln!(
        f,
        "{}",
        serde_json::to_string(&serde_json::json!({ "meta": meta }))?
    )?;
    for rec in &records {
        writeln!(f, "{}", serde_json::to_string(rec)?)?;
    }
    f.flush()?;
    eprintln!(
        "{} threads={label}: {} crops x {} passes, load {load_ms:.0} ms, loadavg {} -> {}, mismatches {} -> {}",
        eng.name(),
        imgs.len(),
        meta.passes,
        meta.loadavg_start,
        meta.loadavg_end,
        output_mismatches,
        out.display()
    );
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Inspect { models } => {
            for path in &models {
                let s = engines::session(
                    path,
                    Threads {
                        intra: None,
                        spin: true,
                    },
                )?;
                println!("== {}", path.display());
                for i in s.inputs() {
                    println!("  in  {} {:?}", i.name(), i.dtype());
                }
                for o in s.outputs() {
                    println!("  out {} {:?}", o.name(), o.dtype());
                }
            }
            println!("ort C API version requested: {}", ort::MINOR_VERSION);
            Ok(())
        }
        Cmd::Run {
            data,
            models,
            engine,
            threads,
            spin,
            out,
            warmup,
            bucket,
            passes,
        } => {
            let spin = match spin.as_str() {
                "on" => true,
                "off" => false,
                other => bail!("--spin must be on or off, not {other}"),
            };
            run(
                &data, &models, &engine, &threads, spin, &out, warmup, &bucket, passes,
            )
        }
        Cmd::Report { results, json, md } => report::report(&results, &json, &md),
        Cmd::Vis {
            data,
            results,
            ids,
            out_dir,
            fonts,
            width,
        } => vis::vis(&data, &results, &ids, &out_dir, &fonts, width),
    }
}
