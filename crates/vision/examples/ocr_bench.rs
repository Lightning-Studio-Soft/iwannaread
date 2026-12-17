//! Latency and CER of the product OCR path (`TextReader::read`) on labelled
//! crops, plus evidence images. Used for `docs/phase1/vision.md`.
//!
//! ```text
//! ocr_bench run    --data DIR --engine ppocr-v6|ppocr-v6-korean|meikiocr[-320x192]
//!                  --out FILE.jsonl [--threads 4] [--passes 3] [--warmup 10]
//!                  [--bucket B]... [--compare SPIKE.jsonl]
//! ocr_bench report --json OUT.json --md OUT.md RESULTS.jsonl...
//! ocr_bench vis    --data DIR --results FILE.jsonl --out-dir DIR [--font F]
//!                  [--prefix P] [--start N] ID...
//! ocr_bench filters RESULTS.jsonl...
//! ```
//!
//! `run` times one `TextReader::read` per crop (detection, recognition,
//! furigana filter, reading order; no previous frame), after `--warmup`
//! untimed calls, `--passes` times. With `--compare`, each crop's lines are
//! compared with an S2 spike result file (same engine) to show the split
//! detection/recognition path reproduces the spike's `OAROCR` output.

#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "../tests/common/mod.rs"]
mod common;

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use iwr_vision::fusion::{FuriganaFilter, reading_order};
use iwr_vision::metrics::{Score, Whitespace, score};
use iwr_vision::reader::TextReader;
use iwr_vision::{OcrEngine, OcrHints, OcrLine};
use serde::{Deserialize, Serialize};

fn usage() -> ! {
    eprintln!("see the module docs of examples/ocr_bench.rs");
    std::process::exit(2)
}

struct Args {
    flags: BTreeMap<String, Vec<String>>,
    positional: Vec<String>,
}

impl Args {
    fn parse(it: impl Iterator<Item = String>) -> Self {
        let mut flags: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut positional = Vec::new();
        let mut it = it.peekable();
        while let Some(a) = it.next() {
            if let Some(k) = a.strip_prefix("--") {
                let v = it.next().unwrap_or_else(|| usage());
                flags.entry(k.to_string()).or_default().push(v);
            } else {
                positional.push(a);
            }
        }
        Self { flags, positional }
    }
    fn get(&self, k: &str) -> Option<&str> {
        self.flags.get(k).and_then(|v| v.last()).map(String::as_str)
    }
    fn num(&self, k: &str, default: usize) -> usize {
        self.get(k)
            .map_or(default, |v| v.parse().unwrap_or_else(|_| usage()))
    }
    fn all(&self, k: &str) -> Vec<String> {
        self.flags.get(k).cloned().unwrap_or_default()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LineOut {
    text: String,
    /// `[x, y, width, height]` in crop pixels.
    bbox: [f32; 4],
    confidence: f32,
    vertical: bool,
    /// Dropped by the default furigana filter.
    furigana: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    engine: String,
    id: String,
    bucket: String,
    lang: String,
    width: u32,
    height: u32,
    /// Wall time of `TextReader::read` per pass.
    times_ms: Vec<f64>,
    /// Process CPU time (all threads) per pass.
    cpu_ms: Vec<f64>,
    detect_ms: f64,
    recognize_ms: f64,
    lines: Vec<LineOut>,
    reference: String,
    /// Default reader output (adjacency + kana furigana filter for Japanese).
    hypothesis: String,
    /// S2's thickness-only furigana filter.
    hypothesis_s2: String,
    /// No furigana filter.
    hypothesis_raw: String,
    score: Score,
    score_s2: Score,
    score_raw: Score,
    /// Default hypothesis with all whitespace ignored (matters for en/ko).
    score_no_space: Score,
    /// Same lines (text and box) as the spike's result, when compared.
    spike_identical: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Meta {
    engine: String,
    threads: usize,
    allow_spinning: bool,
    passes: usize,
    warmup: usize,
    crops: usize,
    load_ms: f64,
    loadavg_start: String,
    loadavg_end: String,
    cpu_affinity: Option<String>,
    started_at_unix: u64,
    /// Crops whose text differed between passes.
    output_mismatches_across_passes: usize,
}

fn loadavg() -> String {
    std::fs::read_to_string("/proc/loadavg")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

fn affinity() -> Option<String> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status
        .lines()
        .find_map(|l| l.strip_prefix("Cpus_allowed_list:"))
        .map(|s| s.trim().to_string())
}

/// User + system CPU time of this process, in milliseconds (NaN where
/// `getrusage` does not exist).
#[cfg(unix)]
fn cpu_time_ms() -> f64 {
    // SAFETY: getrusage only writes into the zeroed struct we own.
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    if rc != 0 {
        return f64::NAN;
    }
    let tv = |t: libc::timeval| t.tv_sec as f64 * 1000.0 + t.tv_usec as f64 / 1000.0;
    tv(ru.ru_utime) + tv(ru.ru_stime)
}

#[cfg(not(unix))]
fn cpu_time_ms() -> f64 {
    f64::NAN
}

fn make_engine(name: &str, models: &Path, threads: usize) -> (Arc<dyn OcrEngine>, f64) {
    use iwr_vision::engines::PpOcrVariant;
    match name {
        "ppocr-v6" | "ppocr-v6-korean" => {
            let v = if name == "ppocr-v6" {
                PpOcrVariant::General
            } else {
                PpOcrVariant::Korean
            };
            let e = common::ppocr(models, v, threads);
            let ms = e.load_ms();
            (Arc::new(e), ms)
        }
        #[cfg(feature = "meiki")]
        "meikiocr" | "meikiocr-320x192" => {
            let det = if name == "meikiocr" {
                "960x544"
            } else {
                "320x192"
            };
            let e = common::meiki(models, det, threads);
            let ms = e.load_ms();
            (Arc::new(e), ms)
        }
        other => {
            eprintln!("unknown engine {other} (meikiocr needs --features meiki)");
            std::process::exit(2)
        }
    }
}

fn hints_for(lang: &str) -> OcrHints {
    OcrHints {
        language: Some(lang.to_string()),
        vertical: false,
    }
}

fn texts(lines: &[OcrLine]) -> Vec<&str> {
    lines.iter().map(|l| l.text.as_str()).collect()
}

/// Spike record subset: its lines, for the equivalence check.
#[derive(Deserialize)]
struct SpikeLine {
    text: String,
    bbox: [f32; 4],
}
#[derive(Deserialize)]
struct SpikeRecord {
    id: String,
    lines: Vec<SpikeLine>,
}

fn load_spike(path: &Path) -> BTreeMap<String, Vec<SpikeLine>> {
    let text = std::fs::read_to_string(path).expect("spike results");
    text.lines()
        .skip(1)
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<SpikeRecord>(l).expect("spike record"))
        .map(|r| (r.id, r.lines))
        .collect()
}

/// Same multiset of (text, box) as the spike, ignoring order. The spike kept
/// whitespace-only lines and untrimmed text; the engine trims and drops them,
/// so the spike's lines are compared trimmed, without empty ones.
fn same_as_spike(ours: &[LineOut], spike: &[SpikeLine]) -> bool {
    let key = |t: &str, b: [f32; 4]| format!("{t}|{:.1},{:.1},{:.1},{:.1}", b[0], b[1], b[2], b[3]);
    let mut a: Vec<String> = ours
        .iter()
        .map(|l| {
            let [x, y, w, h] = l.bbox;
            key(&l.text, [x, y, x + w, y + h])
        })
        .collect();
    let mut b: Vec<String> = spike
        .iter()
        .filter(|l| !l.text.trim().is_empty())
        .map(|l| key(l.text.trim(), l.bbox))
        .collect();
    a.sort();
    b.sort();
    a == b
}

fn run(args: &Args) {
    let data = PathBuf::from(args.get("data").unwrap_or_else(|| usage()));
    let engine_name = args.get("engine").unwrap_or("ppocr-v6").to_string();
    let out = PathBuf::from(args.get("out").unwrap_or_else(|| usage()));
    let threads = args.num("threads", 4);
    let passes = args.num("passes", 3).max(1);
    let warmup = args.num("warmup", 10);
    let buckets = args.all("bucket");
    let models = common::models_dir().expect("models (set IWR_MODELS_DIR)");
    let spike = args.get("compare").map(|p| load_spike(Path::new(p)));

    let mut labels = common::load_labels(&data);
    if !buckets.is_empty() {
        labels.retain(|(l, _)| buckets.contains(&l.bucket));
    }
    let images: Vec<_> = labels.iter().map(|(_, p)| common::load_png(p)).collect();
    let (engine, load_ms) = make_engine(&engine_name, &models, threads);
    let reader = TextReader::new(engine);

    for i in 0..warmup {
        let (l, _) = &labels[i % labels.len()];
        let _ = reader.read(images[i % images.len()].view(), &hints_for(&l.lang), None);
    }
    let loadavg_start = loadavg();
    let started_at_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut times = vec![Vec::new(); labels.len()];
    let mut cpus = vec![Vec::new(); labels.len()];
    let mut frames = Vec::new();
    let mut mismatches = 0;
    for pass in 0..passes {
        for (i, ((label, _), img)) in labels.iter().zip(&images).enumerate() {
            let c0 = cpu_time_ms();
            let t0 = Instant::now();
            let frame = reader
                .read(img.view(), &hints_for(&label.lang), None)
                .expect("read");
            times[i].push(t0.elapsed().as_secs_f64() * 1000.0);
            cpus[i].push(cpu_time_ms() - c0);
            if pass == 0 {
                frames.push(frame);
            } else if frame.lines != frames[i].lines {
                mismatches += 1;
            }
        }
        eprintln!("pass {} done, load {}", pass + 1, loadavg());
    }
    let loadavg_end = loadavg();

    let mut f = std::fs::File::create(&out).expect("out");
    let meta = Meta {
        engine: engine_name.clone(),
        threads,
        allow_spinning: false,
        passes,
        warmup,
        crops: labels.len(),
        load_ms,
        loadavg_start,
        loadavg_end,
        cpu_affinity: affinity(),
        started_at_unix,
        output_mismatches_across_passes: mismatches,
    };
    writeln!(f, "{}", serde_json::json!({ "meta": meta })).unwrap();
    let (mut identical, mut compared) = (0, 0);
    for (i, ((label, _), frame)) in labels.iter().zip(&frames).enumerate() {
        let lang = label.lang.as_str();
        let ws = Whitespace::for_language(lang);
        // Everything recognised, before the furigana filter.
        let mut all: Vec<OcrLine> = frame.lines.clone();
        all.extend(frame.furigana.iter().cloned());
        let all = reading_order(all);
        let s2 = reading_order(if lang == "ja" {
            FuriganaFilter::S2.apply(all.clone())
        } else {
            all.clone()
        });
        let hyp = common::join_for_lang(&texts(&frame.lines), lang);
        let hyp_s2 = common::join_for_lang(&texts(&s2), lang);
        let hyp_raw = common::join_for_lang(&texts(&all), lang);
        let lines: Vec<LineOut> = all
            .iter()
            .map(|l| LineOut {
                text: l.text.clone(),
                bbox: [l.bbox.x, l.bbox.y, l.bbox.width, l.bbox.height],
                confidence: l.confidence,
                vertical: l.vertical,
                furigana: frame.furigana.contains(l),
            })
            .collect();
        let spike_identical = spike.as_ref().and_then(|s| s.get(&label.id)).map(|sl| {
            compared += 1;
            let same = same_as_spike(&lines, sl);
            identical += usize::from(same);
            same
        });
        let rec = Record {
            engine: engine_name.clone(),
            id: label.id.clone(),
            bucket: label.bucket.clone(),
            lang: label.lang.clone(),
            width: images[i].width,
            height: images[i].height,
            times_ms: times[i].clone(),
            cpu_ms: cpus[i].clone(),
            detect_ms: frame.stats.detect_ms,
            recognize_ms: frame.stats.recognize_ms,
            lines,
            reference: label
                .text
                .replace('\n', if lang == "ja" { "" } else { " " }),
            score: score(&label.text, &hyp, ws),
            score_s2: score(&label.text, &hyp_s2, ws),
            score_raw: score(&label.text, &hyp_raw, ws),
            score_no_space: score(&label.text, &hyp, Whitespace::Ignore),
            hypothesis: hyp,
            hypothesis_s2: hyp_s2,
            hypothesis_raw: hyp_raw,
            spike_identical,
        };
        writeln!(f, "{}", serde_json::to_string(&rec).unwrap()).unwrap();
    }
    if spike.is_some() {
        eprintln!("identical to the spike: {identical}/{compared} crops");
    }
    eprintln!("wrote {}", out.display());
}

/// Nearest-rank percentile of a sorted slice.
fn pct(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let rank = ((p / 100.0) * sorted.len() as f64).ceil().max(1.0) as usize;
    sorted[rank.min(sorted.len()) - 1]
}

fn sorted(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    v
}

/// A fraction as a percentage with two decimals.
fn pct2(fraction: f64) -> f64 {
    (fraction * 10_000.0).round() / 100.0
}

fn r1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn read_results(path: &Path) -> (Meta, Vec<Record>) {
    let text = std::fs::read_to_string(path).expect("results");
    let mut lines = text.lines();
    let meta: serde_json::Value = serde_json::from_str(lines.next().expect("meta")).unwrap();
    let meta: Meta = serde_json::from_value(meta["meta"].clone()).unwrap();
    let recs = lines
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    (meta, recs)
}

fn report(args: &Args) {
    let json_out = PathBuf::from(args.get("json").unwrap_or_else(|| usage()));
    let md_out = PathBuf::from(args.get("md").unwrap_or_else(|| usage()));
    let mut engines = Vec::new();
    let mut md = String::from(
        "# iwr-vision OCR benchmark\n\nGenerated by `examples/ocr_bench.rs report`. Times in ms per crop for one `TextReader::read`; CER in %.\n",
    );
    for path in &args.positional {
        let (meta, recs) = read_results(Path::new(path));
        let first: Vec<f64> = recs.iter().map(|r| r.times_ms[0]).collect();
        let min: Vec<f64> = recs
            .iter()
            .map(|r| r.times_ms.iter().copied().fold(f64::INFINITY, f64::min))
            .collect();
        let cpu: Vec<f64> = recs.iter().map(|r| r.cpu_ms[0]).collect();
        let det: Vec<f64> = recs.iter().map(|r| r.detect_ms).collect();
        let rec: Vec<f64> = recs.iter().map(|r| r.recognize_ms).collect();
        let (f, m, c, d, rr) = (
            sorted(first),
            sorted(min),
            sorted(cpu),
            sorted(det),
            sorted(rec),
        );
        let mut buckets: BTreeMap<String, Vec<&Record>> = BTreeMap::new();
        for r in &recs {
            buckets.entry(r.bucket.clone()).or_default().push(r);
        }
        let mut bucket_json = serde_json::Map::new();
        md += &format!(
            "\n## {}\n\n{} crops, {} threads, spinning {}, {} passes after {} warm-up calls, CPUs {}, model load {:.0} ms. Load average {} → {}. Text identical across passes: {}.\n\n",
            meta.engine,
            meta.crops,
            meta.threads,
            if meta.allow_spinning { "on" } else { "off" },
            meta.passes,
            meta.warmup,
            meta.cpu_affinity.as_deref().unwrap_or("unknown"),
            meta.load_ms,
            meta.loadavg_start,
            meta.loadavg_end,
            meta.output_mismatches_across_passes == 0
        );
        md += "| | p50 | p95 | p99 | max |\n|---|---:|---:|---:|---:|\n";
        md += &format!(
            "| first pass | {:.1} | {:.1} | {:.1} | {:.1} |\n",
            pct(&f, 50.0),
            pct(&f, 95.0),
            pct(&f, 99.0),
            pct(&f, 100.0)
        );
        md += &format!(
            "| minimum over passes | {:.1} | {:.1} | {:.1} | {:.1} |\n",
            pct(&m, 50.0),
            pct(&m, 95.0),
            pct(&m, 99.0),
            pct(&m, 100.0)
        );
        md += &format!(
            "| detection (first pass) | {:.1} | {:.1} | {:.1} | {:.1} |\n",
            pct(&d, 50.0),
            pct(&d, 95.0),
            pct(&d, 99.0),
            pct(&d, 100.0)
        );
        md += &format!(
            "| recognition (first pass) | {:.1} | {:.1} | {:.1} | {:.1} |\n",
            pct(&rr, 50.0),
            pct(&rr, 95.0),
            pct(&rr, 99.0),
            pct(&rr, 100.0)
        );
        md += &format!(
            "| CPU time (first pass) | {:.1} | {:.1} | {:.1} | {:.1} |\n\n",
            pct(&c, 50.0),
            pct(&c, 95.0),
            pct(&c, 99.0),
            pct(&c, 100.0)
        );
        md += "| Bucket | Crops | CER (default) | CER (S2 filter) | CER (no filter) | CER ignoring spaces | Exact crops | p50 min | p95 min | p95 first | Same as spike |\n|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n";
        for (b, rs) in &buckets {
            let sc: Score = rs.iter().map(|r| r.score).sum();
            let s2: Score = rs.iter().map(|r| r.score_s2).sum();
            let raw: Score = rs.iter().map(|r| r.score_raw).sum();
            let ns: Score = rs.iter().map(|r| r.score_no_space).sum();
            let exact = rs.iter().filter(|r| r.score.edits == 0).count();
            let bm = sorted(
                rs.iter()
                    .map(|r| r.times_ms.iter().copied().fold(f64::INFINITY, f64::min))
                    .collect(),
            );
            let bf = sorted(rs.iter().map(|r| r.times_ms[0]).collect());
            let spike_n = rs.iter().filter(|r| r.spike_identical.is_some()).count();
            let spike_same = rs
                .iter()
                .filter(|r| r.spike_identical == Some(true))
                .count();
            md += &format!(
                "| {b} | {} | {:.2} | {:.2} | {:.2} | {:.2} | {exact} | {:.1} | {:.1} | {:.1} | {} |\n",
                rs.len(),
                sc.cer() * 100.0,
                s2.cer() * 100.0,
                raw.cer() * 100.0,
                ns.cer() * 100.0,
                pct(&bm, 50.0),
                pct(&bm, 95.0),
                pct(&bf, 95.0),
                if spike_n == 0 {
                    "-".to_string()
                } else {
                    format!("{spike_same}/{spike_n}")
                }
            );
            bucket_json.insert(
                b.clone(),
                serde_json::json!({
                    "crops": rs.len(),
                    "cer_pct": pct2(sc.cer()),
                    "cer_s2_filter_pct": pct2(s2.cer()),
                    "cer_no_filter_pct": pct2(raw.cer()),
                    "cer_ignoring_spaces_pct": pct2(ns.cer()),
                    "edits": sc.edits, "ref_len": sc.ref_len,
                    "exact_crops": exact,
                    "p50_min_ms": r1(pct(&bm, 50.0)), "p95_min_ms": r1(pct(&bm, 95.0)), "p95_first_ms": r1(pct(&bf, 95.0)),
                    "identical_to_spike": if spike_n == 0 { serde_json::Value::Null } else { serde_json::json!(format!("{spike_same}/{spike_n}")) },
                }),
            );
        }
        engines.push(serde_json::json!({
            "meta": meta,
            "latency_ms": {
                "first_pass": {"p50": r1(pct(&f, 50.0)), "p95": r1(pct(&f, 95.0)), "p99": r1(pct(&f, 99.0)), "max": r1(pct(&f, 100.0))},
                "min_over_passes": {"p50": r1(pct(&m, 50.0)), "p95": r1(pct(&m, 95.0)), "p99": r1(pct(&m, 99.0)), "max": r1(pct(&m, 100.0))},
                "detect_first_pass": {"p50": r1(pct(&d, 50.0)), "p95": r1(pct(&d, 95.0))},
                "recognize_first_pass": {"p50": r1(pct(&rr, 50.0)), "p95": r1(pct(&rr, 95.0))},
                "cpu_first_pass": {"p50": r1(pct(&c, 50.0)), "p95": r1(pct(&c, 95.0))},
            },
            "buckets": bucket_json,
        }));
    }
    let cpu = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("model name"))
                .map(|v| v.trim_start_matches([' ', '\t', ':']).to_string())
        })
        .unwrap_or_default();
    let json = serde_json::json!({
        "generated_by": "nix develop -c crates/vision/scripts/bench.sh",
        "what": "One TextReader::read per crop (detection, recognition, furigana filter, reading order). Latency in ms; CER in %. ocr-synth-v1 (S2's 360-crop synthetic set).",
        "cpu": cpu,
        "onnxruntime": "1.27.1 (nixpkgs), ort 2.0.0-rc.13 api-27",
        "engines": engines,
    });
    std::fs::write(&json_out, serde_json::to_string_pretty(&json).unwrap()).unwrap();
    std::fs::write(&md_out, md).unwrap();
    eprintln!("wrote {} and {}", json_out.display(), md_out.display());
}

fn vis(args: &Args) {
    use ab_glyph::{FontRef, PxScale};
    use image::{Rgb, RgbImage};
    use imageproc::drawing::{
        draw_filled_rect_mut, draw_hollow_rect_mut, draw_text_mut, text_size,
    };
    use imageproc::rect::Rect;

    let data = PathBuf::from(args.get("data").unwrap_or_else(|| usage()));
    let results = PathBuf::from(args.get("results").unwrap_or_else(|| usage()));
    let out_dir = PathBuf::from(args.get("out-dir").unwrap_or_else(|| usage()));
    let font_path = args
        .get("font")
        .map(String::from)
        .or_else(|| std::env::var("IWR_FONT_REGULAR").ok())
        .expect("--font or IWR_FONT_REGULAR");
    let prefix = args.get("prefix").unwrap_or("vision");
    let width = args.num("width", 900) as u32;
    let start = args.num("start", 1);
    std::fs::create_dir_all(&out_dir).unwrap();
    let font_data = std::fs::read(&font_path).expect("font");
    let font = FontRef::try_from_slice_and_index(&font_data, 0).expect("font parse");
    let labels = common::load_labels(&data);
    let (meta, recs) = read_results(&results);
    let scale = PxScale::from(17.0);
    let (pad, line_h) = (10u32, 24u32);
    let wrap = |text: &str, max: u32| -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = String::new();
        for c in text.chars() {
            let mut t = cur.clone();
            t.push(c);
            if text_size(scale, &font, &t).0 > max && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
                cur.push(c);
            } else {
                cur = t;
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
        out
    };
    for (n, id) in args.positional.iter().enumerate() {
        let rec = recs.iter().find(|r| &r.id == id).expect("id in results");
        let (label, path) = labels
            .iter()
            .find(|(l, _)| &l.id == id)
            .expect("id in labels");
        let crop = image::open(path).unwrap().to_rgb8();
        let s = ((width - 2 * pad) as f32 / crop.width() as f32).min(1.0);
        let (cw, ch) = (
            (crop.width() as f32 * s).round() as u32,
            (crop.height() as f32 * s).round() as u32,
        );
        let mut crop = if s < 1.0 {
            image::imageops::resize(&crop, cw, ch, image::imageops::FilterType::Triangle)
        } else {
            crop
        };
        for l in &rec.lines {
            let [x, y, w, h] = l.bbox.map(|v| v * s);
            let (c1, c2) = if l.furigana {
                (Rgb([255, 150, 0]), Rgb([150, 80, 0]))
            } else {
                (Rgb([0, 255, 0]), Rgb([0, 120, 0]))
            };
            let r = Rect::at(x.round() as i32, y.round() as i32)
                .of_size((w.round() as u32).max(1), (h.round() as u32).max(1));
            draw_hollow_rect_mut(&mut crop, r, c1);
            let r2 = Rect::at(x.round() as i32 - 1, y.round() as i32 - 1)
                .of_size((w.round() as u32 + 2).max(1), (h.round() as u32 + 2).max(1));
            draw_hollow_rect_mut(&mut crop, r2, c2);
        }
        let max_text = width - 2 * pad;
        let mut rows: Vec<(String, Rgb<u8>)> = Vec::new();
        let tmin = rec.times_ms.iter().copied().fold(f64::INFINITY, f64::min);
        let head = format!(
            "iwr-vision {} | {id} | {} threads, no spin | read {:.1} ms (det {:.1}, rec {:.1}) | CER {:.1}% ({}/{})",
            rec.engine,
            meta.threads,
            tmin,
            rec.detect_ms,
            rec.recognize_ms,
            rec.score.cer() * 100.0,
            rec.score.edits,
            rec.score.ref_len
        );
        for w in wrap(&head, max_text) {
            rows.push((w, Rgb([60, 60, 60])));
        }
        for (i, l) in label.text_with_furigana.split('\n').enumerate() {
            for w in wrap(&format!("GT{}: {l}", i + 1), max_text) {
                rows.push((w, Rgb([160, 20, 20])));
            }
        }
        for (i, l) in rec.lines.iter().enumerate() {
            let (tag, col) = if l.furigana {
                ("  [furigana: dropped]", Rgb([170, 90, 0]))
            } else {
                ("", Rgb([10, 90, 10]))
            };
            let text = format!("OCR{}: {} ({:.2}){tag}", i + 1, l.text, l.confidence);
            for w in wrap(&text, max_text) {
                rows.push((w, col));
            }
        }
        if rec.lines.is_empty() {
            rows.push(("OCR: (nothing detected)".into(), Rgb([10, 90, 10])));
        }
        let h = pad + ch + pad + rows.len() as u32 * line_h + pad;
        let text_w = rows
            .iter()
            .map(|(t, _)| text_size(scale, &font, t).0)
            .max()
            .unwrap_or(0);
        let cwidth = (cw.max(text_w) + 2 * pad).min(width);
        let mut canvas = RgbImage::from_pixel(cwidth, h, Rgb([250, 250, 250]));
        image::imageops::overlay(&mut canvas, &crop, pad as i64, pad as i64);
        let mut y = pad + ch + pad;
        for (t, c) in &rows {
            draw_text_mut(&mut canvas, *c, pad as i32, y as i32, scale, &font, t);
            y += line_h;
        }
        draw_filled_rect_mut(
            &mut canvas,
            Rect::at(0, 0).of_size(cwidth, 2),
            Rgb([200, 200, 200]),
        );
        let name = format!("{:02}-{prefix}-{}-{id}.png", n + start, rec.engine);
        canvas.save(out_dir.join(&name)).unwrap();
        eprintln!("wrote {}", out_dir.join(name).display());
    }
}

/// Re-score stored lines under several furigana-filter settings (no OCR):
/// `ocr_bench filters RESULTS.jsonl...`. Prints Japanese CER per bucket.
fn filters(args: &Args) {
    let f = |ratio, require_adjacent_base, keep_kanji_lines| {
        Some(FuriganaFilter {
            ratio,
            require_adjacent_base,
            keep_kanji_lines,
        })
    };
    let variants: Vec<(&str, Option<FuriganaFilter>)> = vec![
        ("none", None),
        ("S2: 0.75 × median", Some(FuriganaFilter::S2)),
        ("0.75 × median, no kanji", f(0.75, false, true)),
        ("0.75 × adjacent base", f(0.75, true, false)),
        (
            "0.75 × adjacent base, no kanji (meikiocr default)",
            f(0.75, true, true),
        ),
        ("0.80 × adjacent base, no kanji", f(0.80, true, true)),
        ("0.85 × adjacent base", f(0.85, true, false)),
        (
            "0.85 × adjacent base, no kanji (PP-OCR default)",
            f(0.85, true, true),
        ),
        ("0.90 × adjacent base, no kanji", f(0.90, true, true)),
    ];
    println!(
        "# Furigana filter variants\n\nJapanese CER (%) per bucket of `ocr-synth-v1` for the same recognised lines under each filter (`ocr_bench filters`). \"median\": thinner than the ratio × the character-weighted median line thickness (S2). \"adjacent base\": thinner than the ratio × a line it sits right above (or right of, for columns). \"no kanji\": lines containing a kanji are never dropped."
    );
    for path in &args.positional {
        let (meta, recs) = read_results(Path::new(path));
        let mut buckets: Vec<String> = recs
            .iter()
            .filter(|r| r.lang == "ja")
            .map(|r| r.bucket.clone())
            .collect();
        buckets.dedup();
        println!("\n## {}\n", meta.engine);
        println!("| Filter | {} |", buckets.join(" | "));
        println!(
            "|---|{}|",
            buckets.iter().map(|_| "---:").collect::<Vec<_>>().join("|")
        );
        for (name, f) in &variants {
            let mut row = Vec::new();
            for b in &buckets {
                let total: Score = recs
                    .iter()
                    .filter(|r| &r.bucket == b)
                    .map(|r| {
                        let lines: Vec<OcrLine> = r
                            .lines
                            .iter()
                            .map(|l| OcrLine {
                                text: l.text.clone(),
                                confidence: l.confidence,
                                bbox: iwr_core::Rect::new(
                                    l.bbox[0], l.bbox[1], l.bbox[2], l.bbox[3],
                                ),
                                vertical: l.vertical,
                            })
                            .collect();
                        let kept = reading_order(match f {
                            Some(f) => f.apply(lines),
                            None => lines,
                        });
                        let hyp = common::join_for_lang(&texts(&kept), "ja");
                        score(&r.reference, &hyp, Whitespace::Ignore)
                    })
                    .sum();
                row.push(format!("{:.2}", total.cer() * 100.0));
            }
            println!("| {name} | {} |", row.join(" | "));
        }
        if args.get("show-kanji-kept").is_some() {
            // Lines the no-kanji rule keeps that the same filter without it drops.
            let with = FuriganaFilter::default();
            let without = FuriganaFilter {
                keep_kanji_lines: false,
                ..with
            };
            for r in recs.iter().filter(|r| r.lang == "ja") {
                let lines: Vec<OcrLine> = r
                    .lines
                    .iter()
                    .map(|l| OcrLine {
                        text: l.text.clone(),
                        confidence: l.confidence,
                        bbox: iwr_core::Rect::new(l.bbox[0], l.bbox[1], l.bbox[2], l.bbox[3]),
                        vertical: l.vertical,
                    })
                    .collect();
                let a = with.split(lines.clone()).1;
                for l in without.split(lines).1 {
                    if !a.contains(&l) {
                        println!("{}\t{}\t{:?}", r.id, l.text, l.bbox);
                    }
                }
            }
        }
    }
}

fn main() {
    let mut it = std::env::args().skip(1);
    let cmd = it.next().unwrap_or_else(|| usage());
    let args = Args::parse(it);
    match cmd.as_str() {
        "run" => run(&args),
        "report" => report(&args),
        "vis" => vis(&args),
        "filters" => filters(&args),
        _ => usage(),
    }
}
