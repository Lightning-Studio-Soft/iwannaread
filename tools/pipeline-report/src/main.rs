//! `iwr-pipeline-report`: turn one `scripts/e2e/pipeline.sh` run into a
//! latency table and pass/fail checks.
//!
//! ```text
//! iwr-pipeline-report vn DIR   [--settle-ms 150] [--engine-budget-ms 700] [--assert-engine] [--target-ms 500]
//! iwr-pipeline-report area DIR [--settle-ms 100] [--engine-budget-ms 700] [--assert-engine]
//! iwr-pipeline-report ocr-png FILE [X,Y,W,H ...]
//! iwr-pipeline-report spans FILE... [--out PREFIX] [--budget FILE]   # p50/p95 per span (IWR_SPAN_LOG)
//! ```
//!
//! `DIR` holds the run's `game.jsonl` (stimulus: `line_shown`, input),
//! `events.jsonl` (debug events), `pipeline.jsonl` (the pipeline's log),
//! `steps.jsonl` (the script's per-step status snapshots) and `meta.json`.
//! It writes `report.json` and `report.md` there and exits 1 when a check fails.
//!
//! Every latency starts at `line_shown`: the stimulus' `CLOCK_MONOTONIC` time
//! when it applied the new line. Debug events use the same clock.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use iwr_core::Rect;
use iwr_vision::engines::{EngineOptions, PpOcr, PpOcrVariant};
use iwr_vision::metrics::{Whitespace, score};
use iwr_vision::reader::TextReader;
use iwr_vision::text::{comparison_key, is_cjk};
use iwr_vision::{OcrHints, OcrLine, OwnedImage, PixelFormat};
use serde_json::{Value, json};

fn jsonl(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn ms(ns: u64, from: u64) -> f64 {
    (ns as f64 - from as f64) / 1e6
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// Nearest-rank percentile.
fn pct(v: &[f64], p: f64) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let i = ((p * s.len() as f64).ceil() as usize).clamp(1, s.len()) - 1;
    Some(s[i])
}

fn stats(v: &[f64]) -> Value {
    json!({
        "n": v.len(),
        "p50": pct(v, 0.5).map(round1),
        "p95": pct(v, 0.95).map(round1),
        "max": v.iter().copied().reduce(f64::max).map(round1),
    })
}

fn rect(v: &Value) -> Option<Rect> {
    Some(Rect::new(
        v["x"].as_f64()? as f32,
        v["y"].as_f64()? as f32,
        v["width"].as_f64()? as f32,
        v["height"].as_f64()? as f32,
    ))
}

fn overlap(a: &Rect, b: &Rect) -> f32 {
    let w = a.right().min(b.right()) - a.x.max(b.x);
    let h = a.bottom().min(b.bottom()) - a.y.max(b.y);
    if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
}

fn cer(reference: &str, hypothesis: &str) -> f64 {
    score(reference, hypothesis, Whitespace::Ignore).cer()
}

/// Comparison form for "does the OCR contain the drawn text".
fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn latin_word(s: &str) -> Option<String> {
    let mut run = String::new();
    for c in s.chars().chain(std::iter::once(' ')) {
        if c.is_ascii_alphabetic() {
            run.push(c);
        } else {
            if run.len() >= 3 {
                return Some(run);
            }
            run.clear();
        }
    }
    None
}

struct Checks(Vec<Value>);

impl Checks {
    fn add(&mut self, name: &str, pass: bool, detail: impl Into<Value>) {
        println!("{} {name}", if pass { "PASS" } else { "FAIL" });
        self.0
            .push(json!({"check": name, "pass": pass, "detail": detail.into()}));
    }
    fn failed(&self) -> bool {
        self.0.iter().any(|c| c["pass"] == false)
    }
}

/// Everything logged in one run.
struct Run {
    dir: PathBuf,
    game: Vec<Value>,
    pipeline: Vec<Value>,
    steps: Vec<Value>,
    meta: Value,
    /// generation -> stage -> first t_ns
    stages: BTreeMap<u64, BTreeMap<String, u64>>,
    frames: Vec<u64>,
    ocr_texts: Vec<(u64, String)>,
    done_texts: Vec<(u64, String)>,
}

impl Run {
    fn load(dir: &Path) -> Self {
        let events = jsonl(&dir.join("events.jsonl"));
        let mut stages: BTreeMap<u64, BTreeMap<String, u64>> = BTreeMap::new();
        let mut frames = Vec::new();
        let (mut ocr_texts, mut done_texts) = (Vec::new(), Vec::new());
        for e in &events {
            let (g, t) = (
                e["generation"].as_u64().unwrap_or(0),
                e["t_ns"].as_u64().unwrap_or(0),
            );
            let stage = e["stage"].as_str().unwrap_or("").to_owned();
            match stage.as_str() {
                "frame_captured" => frames.push(t),
                "ocr_done" => ocr_texts.push((g, e["text"].as_str().unwrap_or("").to_owned())),
                "translation_done" => {
                    done_texts.push((g, e["text"].as_str().unwrap_or("").to_owned()))
                }
                _ => {}
            }
            if stage != "frame_captured" {
                stages.entry(g).or_default().entry(stage).or_insert(t);
            }
        }
        frames.sort_unstable();
        Self {
            dir: dir.to_path_buf(),
            game: jsonl(&dir.join("game.jsonl")),
            pipeline: jsonl(&dir.join("pipeline.jsonl")),
            steps: jsonl(&dir.join("steps.jsonl")),
            meta: std::fs::read_to_string(dir.join("meta.json"))
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or(Value::Null),
            stages,
            frames,
            ocr_texts,
            done_texts,
        }
    }

    fn lines_shown(&self) -> Vec<&Value> {
        let mut v: Vec<&Value> = self
            .game
            .iter()
            .filter(|e| e["event"] == "line_shown")
            .collect();
        v.sort_by_key(|e| e["mono_ns"].as_u64().unwrap_or(0));
        v
    }

    fn pipeline_events<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = &'a Value> + 'a {
        self.pipeline.iter().filter(move |e| e["event"] == kind)
    }

    fn first_t(&self, kind: &str) -> Option<u64> {
        self.pipeline_events(kind)
            .next()
            .and_then(|e| e["t_ns"].as_u64())
    }

    fn by_generation<'a>(&'a self, kind: &'a str) -> HashMap<u64, Vec<&'a Value>> {
        let mut m: HashMap<u64, Vec<&Value>> = HashMap::new();
        for e in self.pipeline_events(kind) {
            if let Some(g) = e["generation"].as_u64() {
                m.entry(g).or_default().push(e);
            }
        }
        m
    }

    fn summary(&self) -> Value {
        self.pipeline_events("summary")
            .last()
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn stage(&self, g: u64, s: &str) -> Option<u64> {
        self.stages.get(&g).and_then(|m| m.get(s)).copied()
    }

    fn first_frame_after(&self, t: u64) -> Option<u64> {
        let i = self.frames.partition_point(|&f| f < t);
        self.frames.get(i).copied()
    }

    /// Generations whose gate settled in [from, to).
    fn settled_in(&self, from: u64, to: u64) -> Vec<u64> {
        self.stages
            .iter()
            .filter_map(|(g, m)| m.get("gate_settled").map(|t| (*g, *t)))
            .filter(|(_, t)| *t >= from && *t < to)
            .map(|(g, _)| g)
            .collect()
    }
}

/// Per-line stage times in ms after `line_shown`.
#[derive(Default)]
struct Stages {
    frame: Option<f64>,
    settled: Option<f64>,
    ocr: Option<f64>,
    first_token: Option<f64>,
    presented: Option<f64>,
    done: Option<f64>,
}

impl Stages {
    fn of(run: &Run, g: u64, t0: u64) -> Self {
        let at = |s: &str| run.stage(g, s).map(|t| ms(t, t0));
        Self {
            frame: run.first_frame_after(t0).map(|t| ms(t, t0)),
            settled: at("gate_settled"),
            ocr: at("ocr_done"),
            first_token: at("translation_first_token"),
            presented: at("overlay_presented"),
            done: at("translation_done"),
        }
    }

    fn json(&self) -> Value {
        let r = |v: Option<f64>| v.map(round1);
        json!({"frame": r(self.frame), "settled": r(self.settled), "ocr_done": r(self.ocr),
               "first_token": r(self.first_token), "presented": r(self.presented), "done": r(self.done)})
    }
}

struct Opts {
    settle_ms: f64,
    engine_budget_ms: f64,
    target_ms: f64,
    assert_engine: bool,
}

fn opts(args: &[String], default_settle: f64) -> Opts {
    let mut o = Opts {
        settle_ms: default_settle,
        engine_budget_ms: 700.0,
        target_ms: 500.0,
        assert_engine: false,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut num = || it.next().and_then(|v| v.parse::<f64>().ok());
        match a.as_str() {
            "--settle-ms" => o.settle_ms = num().unwrap_or(o.settle_ms),
            "--engine-budget-ms" => o.engine_budget_ms = num().unwrap_or(o.engine_budget_ms),
            "--target-ms" => o.target_ms = num().unwrap_or(o.target_ms),
            "--assert-engine" => o.assert_engine = true,
            other => eprintln!("ignoring {other}"),
        }
    }
    o
}

/// The budget rows shared by both reports.
fn budget(run: &Run, rows: &[(Stages, u64)], o: &Opts) -> (Value, Vec<f64>, Vec<f64>) {
    let col = |f: &dyn Fn(&Stages) -> Option<f64>| -> Vec<f64> {
        rows.iter().filter_map(|(s, _)| f(s)).collect()
    };
    let diff = |a: &dyn Fn(&Stages) -> Option<f64>, b: &dyn Fn(&Stages) -> Option<f64>| {
        col(&|s: &Stages| Some(b(s)? - a(s)?))
    };
    let shown_to_ocr = col(&|s| s.ocr);
    let shown_to_presented = col(&|s| s.presented);
    let gens: Vec<u64> = rows.iter().map(|(_, g)| *g).collect();
    let ocr = run.by_generation("ocr");
    let field = |k: &str| -> Vec<f64> {
        gens.iter()
            .filter_map(|g| ocr.get(g)?.first()?["stats"][k].as_f64())
            .collect()
    };
    let per_line: Vec<f64> = gens
        .iter()
        .filter_map(|g| {
            let s = &ocr.get(g)?.first()?["stats"];
            let n = s["recognized"].as_f64()?;
            (n > 0.0).then(|| s["recognize_ms"].as_f64().unwrap_or(0.0) / n)
        })
        .collect();
    let sum = run.summary();
    let table = json!({
        "capture_line_shown_to_first_frame_ms": stats(&col(&|s| s.frame)),
        "capture_present_to_frame_in_hand_ms": sum["capture_lag_ms"],
        "gate_compute_per_frame_ms": sum["gate_ms"],
        "settle_first_frame_to_gate_settled_ms": stats(&diff(&|s| s.frame, &|s| s.settled)),
        "ocr_detect_ms": stats(&field("detect_ms")),
        "ocr_recognize_ms": stats(&field("recognize_ms")),
        "ocr_recognize_per_line_ms": stats(&per_line),
        "ocr_gate_settled_to_ocr_done_ms": stats(&diff(&|s| s.settled, &|s| s.ocr)),
        "translation_ocr_done_to_first_token_ms": stats(&diff(&|s| s.ocr, &|s| s.first_token)),
        "present_first_token_to_presented_ms": stats(&diff(&|s| s.first_token, &|s| s.presented)),
        "a_line_shown_to_ocr_done_ms": stats(&shown_to_ocr),
        "b_line_shown_to_first_words_presented_ms": stats(&shown_to_presented),
        "gate_settled_to_first_words_presented_ms": stats(&diff(&|s| s.settled, &|s| s.presented)),
        "line_shown_to_translation_done_ms": stats(&col(&|s| s.done)),
        "budget": {"settle_ms": o.settle_ms, "a_p95_max_ms": o.settle_ms + 150.0,
                   "b_p95_max_ms": o.engine_budget_ms, "target_first_words_ms": o.target_ms},
    });
    (table, shown_to_ocr, shown_to_presented)
}

fn table_md(t: &Value) -> String {
    let rows = [
        (
            "Capture: line shown → first frame in the pipeline",
            "capture_line_shown_to_first_frame_ms",
            "capture + gate < 10 ms",
        ),
        (
            "Capture: compositor present → frame in hand",
            "capture_present_to_frame_in_hand_ms",
            "(part of capture)",
        ),
        (
            "Change gate: compute per frame",
            "gate_compute_per_frame_ms",
            "(part of capture + gate)",
        ),
        (
            "Settle: first frame → gate settled",
            "settle_first_frame_to_gate_settled_ms",
            "150–300 ms, only when text animates",
        ),
        ("OCR detection", "ocr_detect_ms", "30–60 ms"),
        ("OCR recognition, whole box", "ocr_recognize_ms", ""),
        (
            "OCR recognition per line",
            "ocr_recognize_per_line_ms",
            "5–25 ms per line",
        ),
        (
            "OCR stage: gate settled → OCR done",
            "ocr_gate_settled_to_ocr_done_ms",
            "",
        ),
        (
            "Translation: OCR done → first token",
            "translation_ocr_done_to_first_token_ms",
            "time to first token",
        ),
        (
            "Present: first token → overlay presented",
            "present_first_token_to_presented_ms",
            "",
        ),
        (
            "**(a)** line shown → OCR done",
            "a_line_shown_to_ocr_done_ms",
            "p95 ≤ settle + 150 ms",
        ),
        (
            "**(b)** line shown → first words presented",
            "b_line_shown_to_first_words_presented_ms",
            "p95 ≤ 700 ms (local)",
        ),
        (
            "Gate settled → first words presented",
            "gate_settled_to_first_words_presented_ms",
            "",
        ),
        (
            "Line shown → translation done",
            "line_shown_to_translation_done_ms",
            "",
        ),
    ];
    let mut s = String::from(
        "| Stage | Budget | n | p50 ms | p95 ms | max ms |\n|---|---|---:|---:|---:|---:|\n",
    );
    let f = |v: &Value| v.as_f64().map_or("–".into(), |x| format!("{x:.1}"));
    for (name, key, budget) in rows {
        let v = &t[key];
        let _ = writeln!(
            s,
            "| {name} | {budget} | {} | {} | {} | {} |",
            v["n"].as_u64().unwrap_or(0),
            f(&v["p50"]),
            f(&v["p95"]),
            f(&v["max"])
        );
    }
    s
}

fn common_checks(run: &Run, c: &mut Checks) {
    // Self-OCR: what OCR read never contains what the overlay drew.
    let drawn: Vec<String> = run
        .done_texts
        .iter()
        .flat_map(|(_, t)| t.lines().map(norm).collect::<Vec<_>>())
        .filter(|t| t.chars().count() >= 4)
        .collect();
    let hits: Vec<String> = run
        .ocr_texts
        .iter()
        .filter(|(_, o)| {
            let o = norm(o);
            drawn.iter().any(|d| o.contains(d.as_str()))
        })
        .map(|(g, o)| format!("gen {g}: {o}"))
        .collect();
    c.add(
        "no_ocr_result_contains_a_drawn_translation",
        hits.is_empty() && !run.ocr_texts.is_empty() && !drawn.is_empty(),
        json!({"ocr_results": run.ocr_texts.len(), "drawn": drawn.len(), "hits": hits}),
    );
    let latin: Vec<String> = run
        .ocr_texts
        .iter()
        .filter_map(|(g, o)| latin_word(o).map(|w| format!("gen {g}: {w}")))
        .collect();
    c.add(
        "ocr_never_reads_english_words",
        latin.is_empty(),
        json!({"found": latin}),
    );
    let rejected = run.summary()["self_ocr_rejected"].as_u64();
    c.add(
        "self_ocr_guard_never_needed",
        rejected == Some(0),
        json!({"self_ocr_rejected": rejected}),
    );
    let started = run.pipeline_events("capture_started").next().cloned();
    c.add(
        "capture_is_a_window_source_excluding_the_overlay",
        started
            .as_ref()
            .is_some_and(|s| s["source"] == "window" && s["excludes_overlays"] == true),
        started.unwrap_or(Value::Null),
    );
    let errors: Vec<&Value> = run.pipeline_events("error").collect();
    c.add("no_pipeline_errors", errors.is_empty(), json!(errors));
    // Focus: the overlay never got a key, the game got every typed key.
    let typed = run.meta["keys_typed"].as_u64().unwrap_or(0);
    let game_keys = run
        .game
        .iter()
        .filter(|e| e["event"] == "key_press")
        .count() as u64;
    let overlay_keys = run
        .steps
        .iter()
        .filter_map(|s| s["status"]["key_presses"].as_u64())
        .max();
    c.add(
        "typed_keys_reach_the_game",
        typed > 0 && game_keys >= typed,
        json!({"typed": typed, "game_key_presses": game_keys}),
    );
    c.add(
        "overlay_never_receives_a_key",
        overlay_keys == Some(0),
        json!({"overlay_key_presses_max": overlay_keys}),
    );
}

fn latency_checks(c: &mut Checks, o: &Opts, a: &[f64], b: &[f64], engine: &str) {
    let a95 = pct(a, 0.95);
    c.add(
        "a_pipeline_overhead_p95_within_settle_plus_150ms",
        a95.is_some_and(|p| p <= o.settle_ms + 150.0),
        json!({"p95_ms": a95.map(round1), "max_ms": o.settle_ms + 150.0, "n": a.len()}),
    );
    let b95 = pct(b, 0.95);
    let pass = b95.is_some_and(|p| p <= o.engine_budget_ms);
    if o.assert_engine {
        c.add(
            "b_first_words_presented_p95_within_budget",
            pass,
            json!({"p95_ms": b95.map(round1), "max_ms": o.engine_budget_ms, "n": b.len(), "engine": engine}),
        );
    } else {
        println!(
            "INFO b_first_words_presented p95 {:?} ms (engine {engine}, reported only)",
            b95.map(round1)
        );
    }
}

fn vn(dir: &Path, args: &[String]) -> ExitCode {
    let o = opts(args, 150.0);
    let run = Run::load(dir);
    let mut c = Checks(Vec::new());
    let shown = run.lines_shown();
    let ready = run
        .first_t("translate_ready")
        .max(run.first_t("ocr_ready"))
        .unwrap_or(u64::MAX);
    let found = run.by_generation("line_found");
    // Pause and resume times: a line shown while paused is not timed.
    let pauses: Vec<(u64, bool)> = run
        .pipeline_events("paused")
        .filter_map(|e| Some((e["t_ns"].as_u64()?, e["paused"].as_bool()?)))
        .collect();
    // Paused when the line appeared, or paused before its translation was shown.
    let paused_near = |t0: u64, until: u64| {
        let before = pauses
            .iter()
            .rev()
            .find(|(t, _)| *t <= t0)
            .is_some_and(|(_, p)| *p);
        before || pauses.iter().any(|(t, _)| *t > t0 && *t <= until)
    };
    let translations = run.by_generation("translation");
    let engine = run
        .pipeline_events("translate_ready")
        .next()
        .and_then(|e| e["translator"].as_str())
        .unwrap_or("?")
        .to_owned();
    let mut rows = Vec::new();
    let mut fresh: Vec<(Stages, u64)> = Vec::new();
    let mut tm_rows: Vec<(Stages, u64)> = Vec::new();
    let mut one_each = true;
    let mut ocr_score = (0usize, 0usize);
    let mut speakers_ok = true;
    for (i, l) in shown.iter().enumerate() {
        let t0 = l["mono_ns"].as_u64().unwrap_or(0);
        let next = shown
            .get(i + 1)
            .and_then(|n| n["mono_ns"].as_u64())
            .unwrap_or(u64::MAX);
        let settled = run.settled_in(t0, next);
        let translated: Vec<u64> = settled
            .iter()
            .copied()
            .filter(|g| translations.contains_key(g))
            .collect();
        let expected = l["text"].as_str().unwrap_or("");
        let expected_speaker = l["speaker"].as_str();
        let g = translated.first().copied();
        let read = g.and_then(|g| found.get(&g)?.first().cloned());
        let read_text = read.as_ref().and_then(|r| r["text"].as_str()).unwrap_or("");
        let read_speaker = read.as_ref().and_then(|r| r["speaker"].as_str());
        let tr = g.and_then(|g| translations.get(&g)?.first().cloned());
        let tm_hit = tr.as_ref().is_some_and(|t| t["tm_hit"] == true);
        let line_cer = cer(expected, read_text);
        let s = score(expected, read_text, Whitespace::Ignore);
        ocr_score.0 += s.edits;
        ocr_score.1 += s.ref_len;
        if translated.len() != 1 || line_cer > 0.2 {
            one_each = false;
        }
        if read_speaker != expected_speaker {
            speakers_ok = false;
        }
        let until = g
            .and_then(|g| run.stage(g, "overlay_presented"))
            .unwrap_or(next);
        let measured = t0 > ready && !paused_near(t0, until);
        let st = g.map(|g| Stages::of(&run, g, t0)).unwrap_or_default();
        rows.push(json!({
            "n": l["n"], "row": l["row"], "measured": measured,
            "expected": expected, "expected_speaker": expected_speaker,
            "read": read_text, "read_speaker": read_speaker, "cer": round1(line_cer * 100.0) / 100.0,
            "generations_settled": settled, "generations_translated": translated,
            "translation": tr.as_ref().map(|t| t["text"].clone()),
            "translator": tr.as_ref().map(|t| t["translator"].clone()),
            "fallback": tr.as_ref().map(|t| t["fallback"].clone()),
            "tm_hit": tm_hit, "stages_ms": st.json(),
        }));
        if let (true, Some(g)) = (measured, g) {
            if tm_hit {
                tm_rows.push((st, g));
            } else {
                fresh.push((st, g));
            }
        }
    }
    let (table, _, b) = budget(&run, &fresh, &o);
    // Pipeline overhead (a) does not depend on the translator: every timed line.
    let a: Vec<f64> = fresh
        .iter()
        .chain(&tm_rows)
        .filter_map(|(s, _)| s.ocr)
        .collect();
    let (tm_table, _, _) = budget(&run, &tm_rows, &o);
    c.add(
        "every_line_read_once_and_translated_once",
        one_each && !shown.is_empty(),
        json!({"lines": shown.len()}),
    );
    let total_translated = translations.len();
    c.add(
        "one_translated_generation_per_line_shown",
        total_translated == shown.len(),
        json!({"lines_shown": shown.len(), "generations_translated": total_translated}),
    );
    c.add(
        "speaker_names_read",
        speakers_ok,
        json!({"note": "the speaker read from the name line matches the script's"}),
    );
    let corpus_cer = if ocr_score.1 > 0 {
        ocr_score.0 as f64 / ocr_score.1 as f64
    } else {
        1.0
    };
    c.add(
        "ocr_cer_below_2_percent",
        corpus_cer < 0.02,
        json!({"cer": corpus_cer, "edits": ocr_score.0, "chars": ocr_score.1}),
    );
    c.add(
        "enough_measured_lines",
        fresh.len() >= 8,
        json!({"fresh": fresh.len(), "tm_hits": tm_rows.len()}),
    );
    latency_checks(&mut c, &o, &a, &b, &engine);
    // The overlay showed each line's translation.
    let mut shown_ok = 0;
    let mut steps_checked = 0;
    for st in run.steps.iter().filter(|s| s["kind"] == "line") {
        steps_checked += 1;
        let status = &st["status"];
        let g = status["generation"].as_u64().unwrap_or(0);
        let want = translations
            .get(&g)
            .and_then(|v| v.first())
            .and_then(|t| t["text"].as_str());
        if want.is_some_and(|w| status["text"].as_str() == Some(w)) && status["complete"] == true {
            shown_ok += 1;
        }
    }
    c.add(
        "overlay_shows_each_lines_translation",
        steps_checked > 0 && shown_ok == steps_checked,
        json!({"steps": steps_checked, "matching": shown_ok}),
    );
    // Click-through: every click reached the game, none the overlay.
    let clicks = run.meta["clicks"].as_u64().unwrap_or(0);
    let presses = run
        .game
        .iter()
        .filter(|e| e["event"] == "pointer_press")
        .count() as u64;
    let overlay_presses = run
        .steps
        .iter()
        .filter_map(|s| s["status"]["pointer_presses"].as_u64())
        .max();
    if clicks == 0 {
        // A keyboard-advanced run (the live desktop has no virtual pointer):
        // no click to follow through; the overlay still never got one.
        c.add(
            "no_click_reached_the_overlay",
            overlay_presses == Some(0),
            json!({"clicks": 0, "game_presses": presses, "overlay_presses": overlay_presses}),
        );
    } else {
        c.add(
            "clicks_through_the_overlay_reach_the_game",
            presses == clicks && overlay_presses == Some(0),
            json!({"clicks": clicks, "game_presses": presses, "overlay_presses": overlay_presses}),
        );
    }
    // The overlay drew over the region OCR reads (cover steps), so a capture
    // that saw the overlay would have read it.
    let region = run
        .pipeline_events("region")
        .last()
        .and_then(|r| rect(&r["global"]));
    let covered = run
        .steps
        .iter()
        .filter(|s| s["cover"] == true)
        .filter(|s| {
            let p = rect(&s["status"]["panel"]);
            matches!((p, region), (Some(p), Some(r)) if overlap(&p, &r) > 0.5 * p.width * p.height)
        })
        .count();
    let cover_steps = run.steps.iter().filter(|s| s["cover"] == true).count();
    c.add(
        "overlay_drawn_over_the_ocr_region_in_cover_steps",
        cover_steps > 0 && covered == cover_steps,
        json!({"cover_steps": cover_steps, "panel_over_region": covered, "region": region.map(|r| json!(r))}),
    );
    common_checks(&run, &mut c);
    finish(
        &run,
        c,
        json!({
            "kind": "vn", "engine": engine, "budget": table, "budget_tm_hits": tm_table,
            "lines": rows, "summary": run.summary(), "meta": run.meta,
        }),
    )
}

fn finish(run: &Run, c: Checks, mut report: Value) -> ExitCode {
    let failed = c.failed();
    report["checks"] = json!(c.0);
    report["pass"] = json!(!failed);
    std::fs::write(
        run.dir.join("report.json"),
        serde_json::to_string_pretty(&report).unwrap(),
    )
    .unwrap();
    let mut md = String::new();
    let _ = writeln!(
        md,
        "# Pipeline e2e: {} ({}, engine {})\n",
        report["kind"].as_str().unwrap_or(""),
        run.meta["compositor"].as_str().unwrap_or("?"),
        report["engine"].as_str().unwrap_or("?")
    );
    let _ = writeln!(
        md,
        "Load average: start `{}`, end `{}`. CPUs: `{}`.\n",
        run.meta["loadavg_start"].as_str().unwrap_or("?"),
        run.meta["loadavg_end"].as_str().unwrap_or("?"),
        run.meta["cpus"].as_str().unwrap_or("?")
    );
    let _ = writeln!(
        md,
        "## Latency (fresh translations)\n\n{}",
        table_md(&report["budget"])
    );
    if report["budget_tm_hits"]["b_line_shown_to_first_words_presented_ms"]["n"]
        .as_u64()
        .unwrap_or(0)
        > 0
    {
        let _ = writeln!(
            md,
            "## Latency (translation-memory hits)\n\n{}",
            table_md(&report["budget_tm_hits"])
        );
    }
    let _ = writeln!(md, "## Checks\n\n| Check | Result |\n|---|---|");
    for ch in &c.0 {
        let _ = writeln!(
            md,
            "| {} | {} |",
            ch["check"].as_str().unwrap_or(""),
            if ch["pass"] == true {
                "pass"
            } else {
                "**FAIL**"
            }
        );
    }
    if let Some(lines) = report["lines"].as_array() {
        let _ = writeln!(
            md,
            "\n## Lines\n\n| n | speaker | read (OCR) | translation | shown→OCR | shown→presented | TM |\n|---:|---|---|---|---:|---:|---|"
        );
        for l in lines {
            let f = |k: &str| {
                l["stages_ms"][k]
                    .as_f64()
                    .map_or("–".into(), |x| format!("{x:.0}"))
            };
            let _ = writeln!(
                md,
                "| {} | {} | {} | {} | {} | {} | {} |",
                l["n"],
                l["read_speaker"].as_str().unwrap_or(""),
                l["read"].as_str().unwrap_or(""),
                l["translation"].as_str().unwrap_or(""),
                f("ocr_done"),
                f("presented"),
                if l["tm_hit"] == true { "hit" } else { "" }
            );
        }
    }
    std::fs::write(run.dir.join("report.md"), md).unwrap();
    println!("report: {}", run.dir.join("report.json").display());
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// OCR for the "original never shows through" check.
fn reader() -> TextReader {
    let paths = iwr_pipeline::models::resolve(None).expect("OCR models");
    let engine = PpOcr::new(PpOcrVariant::General, &paths.ocr, &EngineOptions::default())
        .expect("OCR engine");
    TextReader::new(Arc::new(engine))
}

fn read_png(reader: &TextReader, path: &Path, crop: Option<Rect>) -> Vec<OcrLine> {
    let img = image::open(path).expect("png").to_rgb8();
    let (w, h) = img.dimensions();
    let owned = OwnedImage {
        width: w,
        height: h,
        format: PixelFormat::Rgb8,
        data: img.into_raw(),
    };
    let view = owned.view();
    let view = match crop {
        Some(r) => view.crop(&r).expect("crop inside the image"),
        None => view,
    };
    reader
        .read(view, &OcrHints::default(), None)
        .map(|f| f.lines)
        .unwrap_or_default()
}

fn cjk_count(s: &str) -> usize {
    s.chars().filter(|c| is_cjk(*c) && !c.is_ascii()).count()
}

fn area(dir: &Path, args: &[String]) -> ExitCode {
    let o = opts(args, 100.0);
    let run = Run::load(dir);
    let mut c = Checks(Vec::new());
    let shown = run.lines_shown();
    let pick = run
        .pipeline_events("area")
        .find(|e| e["area"].is_object() && e["display"] != "subtitle")
        .and_then(|e| e["t_ns"].as_u64())
        .unwrap_or(u64::MAX);
    let sent = run.by_generation("blocks_sent");
    let found = run.by_generation("blocks_found");
    let done = run.by_generation("blocks_done");
    let engine = run
        .pipeline_events("translate_ready")
        .next()
        .and_then(|e| e["translator"].as_str())
        .unwrap_or("?")
        .to_owned();
    let mut rows = Vec::new();
    let mut measured: Vec<(Stages, u64)> = Vec::new();
    let mut one_each = true;
    for (i, l) in shown.iter().enumerate() {
        let t0 = l["mono_ns"].as_u64().unwrap_or(0);
        if t0 < pick {
            continue;
        }
        let next = shown
            .get(i + 1)
            .and_then(|n| n["mono_ns"].as_u64())
            .unwrap_or(u64::MAX);
        let gens: Vec<u64> = run
            .settled_in(t0, next)
            .into_iter()
            .filter(|g| sent.contains_key(g))
            .collect();
        if gens.len() != 1 {
            one_each = false;
        }
        let Some(&g) = gens.first() else {
            rows.push(json!({"n": l["n"], "lyric": l["text"], "generations": gens}));
            continue;
        };
        let lyric = l["text"].as_str().unwrap_or("");
        let blocks = found
            .get(&g)
            .and_then(|v| v.first())
            .map(|b| b["blocks"].clone())
            .unwrap_or(Value::Null);
        let lyric_read = blocks
            .as_array()
            .map(|bs| {
                bs.iter()
                    .any(|b| cer(lyric, b["source"].as_str().unwrap_or("")) <= 0.25)
            })
            .unwrap_or(false);
        if !lyric_read {
            one_each = false;
        }
        let st = Stages::of(&run, g, t0);
        let s = sent
            .get(&g)
            .and_then(|v| v.first())
            .map(|v| (*v).clone())
            .unwrap_or(Value::Null);
        rows.push(json!({
            "n": l["n"], "lyric": lyric, "generation": g, "lyric_read": lyric_read,
            "blocks": blocks, "reused": s["reused"], "from_tm": s["from_tm"],
            "translated": s["to_translate"],
            "texts": done.get(&g).and_then(|v| v.first()).map(|d| d["texts"].clone()),
            "stages_ms": st.json(),
        }));
        // The read at the pick itself is not a timed line.
        if t0 > pick {
            measured.push((st, g));
        }
    }
    let (table, a, b) = budget(&run, &measured, &o);
    c.add(
        "each_lyric_read_once_into_blocks",
        one_each && !measured.is_empty(),
        json!({"lyrics_after_pick": rows.len()}),
    );
    c.add(
        "enough_measured_lyrics",
        measured.len() >= 4,
        json!({"measured": measured.len()}),
    );
    latency_checks(&mut c, &o, &a, &b, &engine);
    let reused: u64 = rows
        .iter()
        .filter_map(|r| r["reused"].as_u64())
        .sum::<u64>()
        + rows
            .iter()
            .filter_map(|r| r["from_tm"].as_u64())
            .sum::<u64>();
    c.add(
        "known_lyrics_shown_at_once_from_memory",
        reused >= measured.len() as u64 && !measured.is_empty(),
        json!({"blocks_reused_or_from_tm": reused}),
    );
    // In place: each step's blocks are drawn, in the area, and the original
    // lyric is not readable under them.
    let reader = reader();
    let mut hidden = Vec::new();
    let mut all_hidden = true;
    let mut in_place_ok = true;
    for st in run.steps.iter().filter(|s| s["kind"] == "lyric") {
        let status = &st["status"];
        let area = rect(&status["area"]);
        let blocks = status["blocks"].as_array().cloned().unwrap_or_default();
        let ok = status["display"] == "in_place"
            && blocks.len() >= 2
            && blocks.iter().all(|b| {
                !b["text"].as_str().unwrap_or("").is_empty()
                    && matches!((rect(&b["rect"]), area), (Some(r), Some(a)) if overlap(&r, &a) >= 0.9 * r.width * r.height)
            });
        in_place_ok &= ok;
        let shot = run.dir.join(st["shot"].as_str().unwrap_or(""));
        for r in st["original_rects"].as_array().cloned().unwrap_or_default() {
            let Some(r) = rect(&r) else { continue };
            let text = read_png(&reader, &shot, Some(r))
                .iter()
                .map(|l| l.text.clone())
                .collect::<Vec<_>>()
                .join(" ");
            let n = cjk_count(&text);
            all_hidden &= n <= 1;
            hidden.push(json!({"shot": st["shot"], "rect": r, "ocr": text, "cjk_chars": n}));
        }
    }
    c.add(
        "in_place_blocks_drawn_inside_the_area",
        in_place_ok && run.steps.iter().any(|s| s["kind"] == "lyric"),
        json!({}),
    );
    c.add(
        "ocr_of_screenshots_never_reads_the_original",
        all_hidden && !hidden.is_empty(),
        json!(hidden),
    );
    // Pixels: every glyph pixel of the original (from the game-only frame the
    // pipeline read, which the window capture took without the overlay) lies
    // under a drawn block, and does not look the same in the screenshot.
    let coverage = coverage_check(&run, &shown, pick, &sent);
    let pass = !coverage.is_empty()
        && coverage.iter().all(|v| {
            v["uncovered"].as_u64().unwrap_or(u64::MAX) <= 20
                && v["still_visible_fraction"].as_f64().unwrap_or(1.0) <= 0.15
        });
    c.add(
        "original_glyphs_all_covered_by_blocks",
        pass,
        json!(coverage),
    );
    let candidates = run.pipeline_events("candidates").count();
    c.add(
        "detected_boxes_offered_to_the_picker",
        candidates > 0,
        json!({"candidate_sets": candidates}),
    );
    let frames = run
        .pipeline
        .iter()
        .filter(|e| e["event"] == "blocks_found")
        .count();
    c.add("area_frames_read", frames > 0, json!({"reads": frames}));
    common_checks(&run, &mut c);
    finish(
        &run,
        c,
        json!({
            "kind": "area", "engine": engine, "budget": table, "budget_tm_hits": Value::Null,
            "lyrics": rows, "summary": run.summary(), "meta": run.meta,
        }),
    )
}

/// A binary PPM (P6), as `IWR_PIPELINE_DUMP` writes them.
fn read_ppm(path: &Path) -> Option<(u32, u32, Vec<u8>)> {
    let bytes = std::fs::read(path).ok()?;
    let mut fields = Vec::new();
    let mut i = 0;
    while fields.len() < 4 {
        while bytes.get(i)?.is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        while !bytes.get(i)?.is_ascii_whitespace() {
            i += 1;
        }
        fields.push(String::from_utf8_lossy(&bytes[start..i]).into_owned());
    }
    let (w, h): (u32, u32) = (fields[1].parse().ok()?, fields[2].parse().ok()?);
    let data = bytes.get(i + 1..i + 1 + (w * h * 3) as usize)?.to_vec();
    (fields[0] == "P6").then_some((w, h, data))
}

/// For each in-place step: the original glyph pixels (pixels of the game-only
/// frame inside the lyric rects, inset 8 px, that differ strongly from the
/// chip), how many lie outside every drawn block, and how many still look the
/// same in the screenshot.
fn coverage_check(
    run: &Run,
    shown: &[&Value],
    pick: u64,
    sent: &HashMap<u64, Vec<&Value>>,
) -> Vec<Value> {
    let dump = run.meta["dump"].as_str().map(PathBuf::from);
    let settled = run.by_generation("settled");
    let mut out = Vec::new();
    for st in run.steps.iter().filter(|s| s["kind"] == "lyric") {
        // The line on screen at this step, and the area read that showed it.
        let Some(n) = st["line_n"].as_u64() else {
            continue;
        };
        let Some(i) = shown.iter().position(|l| l["n"].as_u64() == Some(n)) else {
            continue;
        };
        let t0 = shown[i]["mono_ns"].as_u64().unwrap_or(0).max(pick);
        let next = shown
            .get(i + 1)
            .and_then(|l| l["mono_ns"].as_u64())
            .unwrap_or(u64::MAX);
        let Some(g) = run
            .settled_in(t0, next)
            .into_iter()
            .filter(|g| sent.contains_key(g))
            .max()
        else {
            out.push(json!({"shot": st["shot"], "error": "no area read for this line"}));
            continue;
        };
        let roi = settled
            .get(&g)
            .and_then(|v| v.first())
            .and_then(|e| rect(&e["roi"]));
        let frame = dump
            .as_ref()
            .and_then(|d| read_ppm(&d.join(format!("gen-{g:04}.ppm"))));
        let (Some(roi), Some((fw, fh, game))) = (roi, frame) else {
            out.push(
                json!({"shot": st["shot"], "generation": g, "error": "no game-only frame (dump)"}),
            );
            continue;
        };
        let shot = image::open(run.dir.join(st["shot"].as_str().unwrap_or("")))
            .map(|i| i.to_rgb8())
            .ok();
        // The overlay's blocks are global; the game's rects and pixels are
        // window-relative. They agree only for a game at 0,0 (the nested
        // tests); on the live desktop the game was on the second monitor.
        let (ox, oy) = run
            .pipeline_events("geometry")
            .last()
            .and_then(|e| rect(&e["content"]))
            .map_or((0.0, 0.0), |c| (c.x, c.y));
        let drawn: Vec<Rect> = st["status"]["blocks"]
            .as_array()
            .map(|bs| {
                bs.iter()
                    .filter_map(|b| rect(&b["rect"]))
                    .map(|r| Rect::new(r.x - ox, r.y - oy, r.width, r.height))
                    .collect()
            })
            .unwrap_or_default();
        let (mut glyph, mut uncovered, mut same) = (0u64, 0u64, 0u64);
        for r in st["original_rects"].as_array().cloned().unwrap_or_default() {
            let Some(r) = rect(&r) else { continue };
            let px = |x: i64, y: i64| -> Option<[i32; 3]> {
                let (lx, ly) = (x - roi.x as i64, y - roi.y as i64);
                if lx < 0 || ly < 0 || lx >= fw as i64 || ly >= fh as i64 {
                    return None;
                }
                let o = ((ly as u32 * fw + lx as u32) * 3) as usize;
                Some([game[o] as i32, game[o + 1] as i32, game[o + 2] as i32])
            };
            let (x0, y0) = (r.x as i64 + 8, r.y as i64 + 8);
            let (x1, y1) = (r.right() as i64 - 8, r.bottom() as i64 - 8);
            // The chip's colour: the median of the inset rect (glyphs are a minority).
            let mut chan: [Vec<i32>; 3] = Default::default();
            for y in y0..y1 {
                for x in x0..x1 {
                    if let Some(p) = px(x, y) {
                        for k in 0..3 {
                            chan[k].push(p[k]);
                        }
                    }
                }
            }
            let chip: Vec<i32> = chan
                .iter_mut()
                .map(|v| {
                    v.sort_unstable();
                    v.get(v.len() / 2).copied().unwrap_or(0)
                })
                .collect();
            for y in y0..y1 {
                for x in x0..x1 {
                    let Some(p) = px(x, y) else { continue };
                    let d: i32 = (0..3).map(|k| (p[k] - chip[k]).abs()).sum();
                    if d < 150 {
                        continue;
                    }
                    glyph += 1;
                    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                    if !drawn
                        .iter()
                        .any(|b| b.contains(iwr_core::Point::new(fx, fy)))
                    {
                        uncovered += 1;
                    }
                    if let Some(s) = &shot
                        && let Some(q) = s.get_pixel_checked(x as u32, y as u32)
                    {
                        let ds: i32 = (0..3).map(|k| (q[k] as i32 - p[k]).abs()).sum();
                        if ds < 60 {
                            same += 1;
                        }
                    }
                }
            }
        }
        out.push(json!({
            "shot": st["shot"], "generation": g, "glyph_pixels": glyph, "uncovered": uncovered,
            "still_visible_fraction": if glyph > 0 { same as f64 / glyph as f64 } else { 1.0 },
        }));
    }
    out
}

fn ocr_png(args: &[String]) -> ExitCode {
    let Some(file) = args.first() else {
        eprintln!("ocr-png FILE [X,Y,W,H ...]");
        return ExitCode::from(2);
    };
    let reader = reader();
    let crops: Vec<Option<Rect>> = if args.len() > 1 {
        args[1..]
            .iter()
            .map(|a| {
                let v: Vec<f32> = a.split(',').filter_map(|p| p.parse().ok()).collect();
                (v.len() == 4).then(|| Rect::new(v[0], v[1], v[2], v[3]))
            })
            .collect()
    } else {
        vec![None]
    };
    for crop in crops {
        let lines = read_png(&reader, Path::new(file), crop);
        let text: Vec<String> = lines.iter().map(|l| l.text.clone()).collect();
        println!(
            "{}",
            json!({"crop": crop.map(|r| json!(r)), "lines": text,
                   "key": comparison_key(&text.join(""))})
        );
    }
    ExitCode::SUCCESS
}

/// `spans FILE… [--out PREFIX] [--budget FILE]`: p50/p95 per pipeline span
/// from `IWR_SPAN_LOG` files (`iwr_pipeline::span_log`). Writes
/// `PREFIX.json` and `PREFIX.md` when `--out` is given. With `--budget FILE`
/// (JSON `{"<span>": {"p95_ms": max}}`), exits 1 when a span's p95 is over
/// its budget or a budgeted span never closed.
fn spans(args: &[String]) -> ExitCode {
    let (mut files, mut out, mut budget) = (Vec::new(), None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => out = it.next().cloned(),
            "--budget" => budget = it.next().cloned(),
            f => files.push(PathBuf::from(f)),
        }
    }
    if files.is_empty() {
        eprintln!("usage: iwr-pipeline-report spans FILE... [--out PREFIX] [--budget FILE]");
        return ExitCode::from(2);
    }
    let mut dur: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut busy: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for f in &files {
        for v in jsonl(f) {
            let Some(name) = v["span"].as_str() else {
                continue;
            };
            let ms = |k: &str| v[k].as_f64().map(|ns| ns / 1e6);
            if let (Some(d), Some(b)) = (ms("dur_ns"), ms("busy_ns")) {
                dur.entry(name.to_owned()).or_default().push(d);
                busy.entry(name.to_owned()).or_default().push(b);
            }
        }
    }
    for v in dur.values_mut().chain(busy.values_mut()) {
        v.sort_by(f64::total_cmp);
    }
    let mut table = String::from(
        "| Span | n | p50 ms | p95 ms | max ms | busy p50 ms | busy p95 ms |\n|---|---:|---:|---:|---:|---:|---:|\n",
    );
    let mut report = serde_json::Map::new();
    for name in iwr_core::spans::ALL {
        let d = dur.get(name).map(Vec::as_slice).unwrap_or(&[]);
        let b = busy.get(name).map(Vec::as_slice).unwrap_or(&[]);
        let f = |x: Option<f64>| x.map_or("–".to_owned(), |x| format!("{x:.1}"));
        let _ = writeln!(
            table,
            "| `{name}` | {} | {} | {} | {} | {} | {} |",
            d.len(),
            f(pct(d, 0.5)),
            f(pct(d, 0.95)),
            f(d.last().copied()),
            f(pct(b, 0.5)),
            f(pct(b, 0.95))
        );
        report.insert(name.to_owned(), json!({"wall": stats(d), "busy": stats(b)}));
    }
    print!("{table}");
    let mut failed = Vec::new();
    if dur.is_empty() {
        failed.push("no pipeline span in the log (was IWR_SPAN_LOG set for the run?)".to_owned());
    }
    if let Some(path) = budget {
        let b: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        for (name, limit) in b.as_object().into_iter().flatten() {
            let Some(max) = limit["p95_ms"].as_f64() else {
                continue;
            };
            match dur.get(name).and_then(|d| pct(d, 0.95)) {
                Some(p95) if p95 <= max => println!("budget {name}: p95 {p95:.1} <= {max} ms ok"),
                Some(p95) => failed.push(format!("{name}: p95 {p95:.1} > {max} ms")),
                None => failed.push(format!("{name}: no span closed")),
            }
        }
    }
    if let Some(prefix) = out {
        let j = json!({"files": files.iter().map(|f| f.display().to_string()).collect::<Vec<_>>(),
                       "spans": report, "budget_failures": failed});
        std::fs::write(
            format!("{prefix}.json"),
            serde_json::to_string_pretty(&j).unwrap() + "\n",
        )
        .unwrap();
        std::fs::write(format!("{prefix}.md"), &table).unwrap();
    }
    for f in &failed {
        println!("FAIL budget {f}");
    }
    if failed.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("vn") if args.len() >= 2 => vn(Path::new(&args[1]), &args[2..]),
        Some("area") if args.len() >= 2 => area(Path::new(&args[1]), &args[2..]),
        Some("ocr-png") => ocr_png(&args[1..]),
        Some("spans") => spans(&args[1..]),
        _ => {
            eprintln!(
                "usage: iwr-pipeline-report vn|area DIR [options] | ocr-png FILE [X,Y,W,H ...] | spans FILE... [--out PREFIX] [--budget FILE]"
            );
            ExitCode::from(2)
        }
    }
}
