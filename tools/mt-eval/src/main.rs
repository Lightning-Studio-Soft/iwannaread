//! `mt-eval`: score MT hypotheses against the iwannaread eval set with chrF and chrF++.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use mt_eval::chrf::ChrF;
use mt_eval::{EvalLine, read_hyps, read_jsonl};
use serde::Serialize;

#[derive(Parser)]
#[command(
    version,
    about = "sacreBLEU-compatible chrF/chrF++ scorer for the iwannaread MT eval set"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Score a hypotheses JSONL (records with `id` and a text field) against eval JSONL references.
    Score(ScoreArgs),
    /// Score plain-text files line by line, like `sacrebleu REF -i HYP -m chrf`.
    Txt(TxtArgs),
}

#[derive(Args)]
struct ScoreArgs {
    /// Reference file, e.g. eval/mt/vn-lines-v1.jsonl (uses the `en` field).
    #[arg(long, default_value = "eval/mt/vn-lines-v1.jsonl")]
    refs: PathBuf,
    /// Hypotheses JSONL. Each record needs `id` plus the text field.
    #[arg(long)]
    hyps: PathBuf,
    /// Field holding the hypothesis text.
    #[arg(long, default_value = "hyp")]
    hyp_field: String,
    /// Score only the reference lines that have a hypothesis (default: missing ones are an error).
    #[arg(long, conflicts_with = "missing_as_empty")]
    only_present: bool,
    /// Count missing hypotheses as empty strings instead of failing.
    #[arg(long)]
    missing_as_empty: bool,
    /// Write the summary as JSON here.
    #[arg(long)]
    out_json: Option<PathBuf>,
    /// Write per-line scores as CSV here.
    #[arg(long)]
    out_csv: Option<PathBuf>,
    /// Gates file (JSON): `{"<name>": {"chrf": min, "chrf_pp": min,
    /// "register:<r>": min, "honorific:<h>": min, "scene:<s>": min}}`. With
    /// `--gate NAME`, exit with an error when any score is below its floor.
    #[arg(long, requires = "gate")]
    gates: Option<PathBuf>,
    /// Which entry of `--gates` applies to this run.
    #[arg(long, requires = "gates")]
    gate: Option<String>,
}

#[derive(Args)]
struct TxtArgs {
    /// Hypothesis file, one segment per line.
    #[arg(long)]
    hyp: PathBuf,
    /// Reference file(s), one segment per line; repeat for multiple references.
    #[arg(long = "ref", required = true)]
    refs: Vec<PathBuf>,
    #[arg(long, default_value_t = 6)]
    char_order: usize,
    /// 0 = chrF, 2 = chrF++.
    #[arg(long, default_value_t = 0)]
    word_order: usize,
    #[arg(long, default_value_t = 2)]
    beta: u32,
    #[arg(long)]
    lowercase: bool,
    #[arg(long)]
    whitespace: bool,
    #[arg(long)]
    eps_smoothing: bool,
    /// Also print every sentence-level score.
    #[arg(long)]
    sentence_level: bool,
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Score(a) => score(a),
        Cmd::Txt(a) => txt(a),
    }
}

/// Read a text file as the sacreBLEU CLI does: Python universal newlines
/// (`\n`, `\r\n`, `\r`), then `line.rstrip()` on every line.
fn read_lines(path: &PathBuf) -> Result<Vec<String>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let body = text.strip_suffix('\n').unwrap_or(&text);
    if body.is_empty() && text.is_empty() {
        return Ok(Vec::new());
    }
    Ok(body
        .split('\n')
        .map(|l| l.trim_end_matches(mt_eval::chrf::py_isspace).to_string())
        .collect())
}

#[derive(Serialize)]
struct TxtReport {
    name: String,
    signature: String,
    corpus: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    sentences: Option<Vec<f64>>,
}

fn txt(a: TxtArgs) -> Result<()> {
    let metric = ChrF {
        char_order: a.char_order,
        word_order: a.word_order,
        beta: a.beta,
        lowercase: a.lowercase,
        whitespace: a.whitespace,
        eps_smoothing: a.eps_smoothing,
    };
    let hyps = read_lines(&a.hyp)?;
    let refs = a.refs.iter().map(read_lines).collect::<Result<Vec<_>>>()?;
    for (r, path) in refs.iter().zip(&a.refs) {
        if r.len() != hyps.len() {
            bail!(
                "{} has {} lines but the hypothesis file has {}",
                path.display(),
                r.len(),
                hyps.len()
            );
        }
    }
    let hyp_refs: Vec<&str> = hyps.iter().map(String::as_str).collect();
    let ref_refs: Vec<Vec<&str>> = refs
        .iter()
        .map(|r| r.iter().map(String::as_str).collect())
        .collect();
    let sentences = a.sentence_level.then(|| {
        (0..hyps.len())
            .map(|i| {
                let seg: Vec<&str> = ref_refs.iter().map(|r| r[i]).collect();
                metric.sentence_score(hyp_refs[i], &seg)
            })
            .collect()
    });
    let report = TxtReport {
        name: metric.name(),
        signature: metric.signature(refs.len()),
        corpus: metric.corpus_score(&hyp_refs, &ref_refs),
        sentences,
    };
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

#[derive(Serialize, Default)]
struct Bucket {
    n: usize,
    chrf: f64,
    chrf_pp: f64,
}

#[derive(Serialize)]
struct ScoreReport {
    refs: String,
    hyps: String,
    scored: usize,
    reference_lines: usize,
    missing: usize,
    missing_policy: &'static str,
    chrf_name: String,
    chrf_signature: String,
    chrf: f64,
    chrf_pp_name: String,
    chrf_pp_signature: String,
    chrf_pp: f64,
    by_register: BTreeMap<String, Bucket>,
    by_honorific: BTreeMap<String, Bucket>,
    by_scene: BTreeMap<String, Bucket>,
}

fn csv_field(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

fn bucket(lines: &[(&EvalLine, &str)], keep: impl Fn(&EvalLine) -> bool) -> Bucket {
    let (hyps, refs): (Vec<&str>, Vec<&str>) = lines
        .iter()
        .filter(|(l, _)| keep(l))
        .map(|(l, h)| (*h, l.en.as_str()))
        .unzip();
    let refs = [refs];
    Bucket {
        n: hyps.len(),
        chrf: ChrF::default().corpus_score(&hyps, &refs),
        chrf_pp: ChrF::plus_plus().corpus_score(&hyps, &refs),
    }
}

fn score(a: ScoreArgs) -> Result<()> {
    let lines: Vec<EvalLine> = read_jsonl(&a.refs)?;
    let hyps = read_hyps(&a.hyps, &a.hyp_field)?;
    let missing: Vec<&str> = lines
        .iter()
        .filter(|l| !hyps.contains_key(&l.id))
        .map(|l| l.id.as_str())
        .collect();
    if !missing.is_empty() && !a.only_present && !a.missing_as_empty {
        bail!(
            "{} reference lines have no hypothesis (first: {}). Use --only-present or --missing-as-empty.",
            missing.len(),
            missing[0]
        );
    }
    let pairs: Vec<(&EvalLine, &str)> = lines
        .iter()
        .filter_map(|l| match hyps.get(&l.id) {
            Some(h) => Some((l, h.as_str())),
            None if a.missing_as_empty => Some((l, "")),
            None => None,
        })
        .collect();
    if pairs.is_empty() {
        bail!("nothing to score");
    }

    let all = bucket(&pairs, |_| true);
    let mut by_register = BTreeMap::new();
    let mut by_scene = BTreeMap::new();
    for (l, _) in &pairs {
        by_register
            .entry(l.register.clone())
            .or_insert_with(|| bucket(&pairs, |x| x.register == l.register));
        by_scene
            .entry(l.scene.clone())
            .or_insert_with(|| bucket(&pairs, |x| x.scene == l.scene));
    }
    let mut by_honorific = BTreeMap::new();
    for (name, want) in [("honorific", true), ("no-honorific", false)] {
        let b = bucket(&pairs, |x| x.honorific == want);
        if b.n > 0 {
            by_honorific.insert(name.to_string(), b);
        }
    }

    let report = ScoreReport {
        refs: a.refs.display().to_string(),
        hyps: a.hyps.display().to_string(),
        scored: pairs.len(),
        reference_lines: lines.len(),
        missing: missing.len(),
        missing_policy: if a.missing_as_empty {
            "empty"
        } else if a.only_present {
            "skipped"
        } else {
            "error"
        },
        chrf_name: ChrF::default().name(),
        chrf_signature: ChrF::default().signature(1),
        chrf: all.chrf,
        chrf_pp_name: ChrF::plus_plus().name(),
        chrf_pp_signature: ChrF::plus_plus().signature(1),
        chrf_pp: all.chrf_pp,
        by_register,
        by_honorific,
        by_scene,
    };

    println!(
        "scored {} of {} reference lines ({} missing, policy: {})",
        report.scored, report.reference_lines, report.missing, report.missing_policy
    );
    println!(
        "{:<8} = {:6.2}  {}",
        report.chrf_name, report.chrf, report.chrf_signature
    );
    println!(
        "{:<8} = {:6.2}  {}",
        report.chrf_pp_name, report.chrf_pp, report.chrf_pp_signature
    );
    println!(
        "{:<14} {:>4} {:>7} {:>8}",
        "bucket", "n", "chrF2", "chrF2++"
    );
    for (name, b) in report.by_register.iter().chain(&report.by_honorific) {
        println!("{:<14} {:>4} {:>7.2} {:>8.2}", name, b.n, b.chrf, b.chrf_pp);
    }

    if let Some(path) = &a.out_json {
        std::fs::write(path, serde_json::to_string_pretty(&report)? + "\n")
            .with_context(|| format!("writing {}", path.display()))?;
    }
    if let Some(path) = &a.out_csv {
        let mut f = std::io::BufWriter::new(
            std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?,
        );
        writeln!(f, "id,register,honorific,chrf,chrf_pp,hyp,ref")?;
        for (l, h) in &pairs {
            writeln!(
                f,
                "{},{},{},{:.4},{:.4},{},{}",
                l.id,
                l.register,
                l.honorific,
                ChrF::default().sentence_score(h, &[&l.en]),
                ChrF::plus_plus().sentence_score(h, &[&l.en]),
                csv_field(h),
                csv_field(&l.en)
            )?;
        }
        f.flush()?;
    }
    if let (Some(path), Some(name)) = (&a.gates, &a.gate) {
        check_gates(&report, path, name)?;
    }
    Ok(())
}

/// The score a gate key names: `chrf`, `chrf_pp`, or the chrF of a
/// `register:`, `honorific:` or `scene:` bucket.
fn gated_score(report: &ScoreReport, key: &str) -> Option<f64> {
    let bucket = |map: &BTreeMap<String, Bucket>, k: &str| map.get(k).map(|b| b.chrf);
    match key.split_once(':') {
        None if key == "chrf" => Some(report.chrf),
        None if key == "chrf_pp" => Some(report.chrf_pp),
        Some(("register", k)) => bucket(&report.by_register, k),
        Some(("honorific", k)) => bucket(&report.by_honorific, k),
        Some(("scene", k)) => bucket(&report.by_scene, k),
        _ => None,
    }
}

fn check_gates(report: &ScoreReport, path: &PathBuf, name: &str) -> Result<()> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let all: BTreeMap<String, serde_json::Value> = serde_json::from_str(&text)?;
    let Some(floors) = all
        .get(name)
        .and_then(|v| v.get("floors"))
        .and_then(|v| v.as_object())
    else {
        bail!("{}: no gate \"{name}\" with \"floors\"", path.display());
    };
    let mut failed = Vec::new();
    for (key, floor) in floors {
        let floor = floor
            .as_f64()
            .with_context(|| format!("gate {name}.{key} is not a number"))?;
        let Some(got) = gated_score(report, key) else {
            bail!("gate {name}.{key}: no such score in this run");
        };
        let ok = got >= floor;
        println!(
            "gate {:<22} {got:6.2} >= {floor:6.2}  {}",
            key,
            if ok { "ok" } else { "FAIL" }
        );
        if !ok {
            failed.push(format!("{key} {got:.2} < {floor:.2}"));
        }
    }
    if !failed.is_empty() {
        bail!("gate {name} failed: {}", failed.join(", "));
    }
    println!("gate {name}: {} floors met", floors.len());
    Ok(())
}
