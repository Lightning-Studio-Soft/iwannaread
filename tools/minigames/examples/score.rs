//! Score an end-to-end run of `iwannaread run` against a mini game
//! (`scripts/e2e/minigames.sh`): what the game put on screen (its `--log`),
//! what the pipeline read and translated (`run --log`), and where the
//! overlay drew (`ctl status` samples).
//!
//! ```text
//! cargo run -p iwr-minigames --example score -- <subtitle|area> --game game.jsonl --pipeline pipeline.jsonl
//!     [--status status.jsonl] [--origin X,Y] [--kinds dialogue|lyric,lyric_next] [--out result.json]
//! ```
//!
//! - Lines shown: the game's `text_shown`/`text_complete` events of the
//!   chosen kinds, complete, once per id.
//! - Lines read: `line_found` texts (subtitle) or `blocks_found` sources
//!   (area). Each shown line's best read is scored by CER (NFKC, whitespace
//!   removed, punctuation counted); a line is read when its CER is at most
//!   0.05 or one character.
//! - Partial reads: a read that is a strict prefix of a shown line (a
//!   typewriter line caught mid-typing).
//! - Translations (subtitle): `translation` events per shown line (echo
//!   translator: the source in brackets); a finished line must be
//!   translated exactly once.
//! - Placement: every block in every status sample (global logical) must
//!   have its centre inside a text rect the game logged (any kind:
//!   a hint or a counter is game text too; window rects + `--origin`), padded 12 px; subtitle mode: the panel
//!   must overlap the game window.
//!
//! Prints a summary and writes it as JSON; exits 1 if a check fails.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use serde_json::{Value, json};

fn read_jsonl(path: &str) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn norm(s: &str) -> Vec<char> {
    use std::fmt::Write;
    // NFKC by hand is not available without a dependency; fold the common
    // full-width forms OCR returns as ASCII (？！：, digits, letters).
    let mut out = String::new();
    for c in s.chars() {
        let c = match c {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            '\u{3000}' => ' ',
            _ => c,
        };
        let _ = out.write_char(c);
    }
    out.chars().filter(|c| !c.is_whitespace()).collect()
}

fn edits(read: &str, truth: &str) -> (usize, usize) {
    let (a, b) = (norm(read), norm(truth));
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j] + usize::from(ca != cb))
                .min(prev[j + 1] + 1)
                .min(cur[j] + 1);
        }
        prev = cur;
    }
    (prev[b.len()], b.len())
}

fn cer(read: &str, truth: &str) -> f64 {
    let (e, n) = edits(read, truth);
    e as f64 / n.max(1) as f64
}

fn ok(read: &str, truth: &str) -> bool {
    let (e, n) = edits(read, truth);
    e as f64 / n.max(1) as f64 <= 0.05 || e <= 1
}

fn strip_brackets(s: &str) -> &str {
    s.trim().trim_start_matches('[').trim_end_matches(']')
}

#[derive(Clone, Copy)]
struct R {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

fn rect(v: &Value) -> Option<R> {
    Some(R {
        x: v["x"].as_f64()?,
        y: v["y"].as_f64()?,
        w: v["width"].as_f64()?,
        h: v["height"].as_f64()?,
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().cloned().unwrap_or_default();
    let get = |f: &str| args.windows(2).find(|w| w[0] == f).map(|w| w[1].clone());
    let game = read_jsonl(&get("--game").expect("--game"));
    let plog = read_jsonl(&get("--pipeline").expect("--pipeline"));
    let status = get("--status").map(|p| read_jsonl(&p)).unwrap_or_default();
    let origin = get("--origin")
        .and_then(|o| {
            let (x, y) = o.split_once(',')?;
            Some((x.parse::<f64>().ok()?, y.parse::<f64>().ok()?))
        })
        .unwrap_or((0.0, 0.0));
    let kinds: Vec<String> = get("--kinds")
        .unwrap_or_else(|| "dialogue".into())
        .split(',')
        .map(str::to_owned)
        .collect();

    // Lines the game finished putting on screen, in order, once per id.
    let mut shown: Vec<(String, String, String, Option<String>)> = Vec::new();
    let mut rects: Vec<R> = Vec::new();
    // Every text rect the game logged, any kind: where a drawn block may land.
    let mut all_rects: Vec<R> = Vec::new();
    let mut window: Option<R> = None;
    for e in &game {
        if e["event"] == "resized" {
            window = Some(R {
                x: origin.0,
                y: origin.1,
                w: e["width"].as_f64().unwrap_or(0.0),
                h: e["height"].as_f64().unwrap_or(0.0),
            });
        }
        let ev = e["event"].as_str().unwrap_or("");
        let kind = e["kind"].as_str().unwrap_or("");
        if ev == "text_shown"
            && let Some(r) = rect(&e["rect"])
        {
            all_rects.push(R {
                x: r.x + origin.0,
                y: r.y + origin.1,
                ..r
            });
        }
        if !(ev == "text_shown" || ev == "text_complete") || !kinds.iter().any(|k| k == kind) {
            continue;
        }
        if let Some(r) = rect(&e["rect"]) {
            rects.push(R {
                x: r.x + origin.0,
                y: r.y + origin.1,
                ..r
            });
        }
        if e["complete"] != true {
            continue;
        }
        let id = e["id"].as_str().unwrap_or("").to_owned();
        if shown.iter().any(|s| s.0 == id) {
            continue;
        }
        shown.push((
            id,
            e["text"].as_str().unwrap_or("").to_owned(),
            e["en"].as_str().unwrap_or("").to_owned(),
            e["speaker"].as_str().map(str::to_owned),
        ));
    }

    // What the pipeline read, and (subtitle) translated.
    let mut reads: Vec<(String, Option<String>)> = Vec::new();
    // (text, generation): a translation belongs to a line when its text is the
    // line (the echo translator) or its generation read the line (any engine).
    let mut translations: Vec<(String, Option<u64>)> = Vec::new();
    let mut read_gens: Vec<(String, u64)> = Vec::new();
    for e in &plog {
        match e["event"].as_str() {
            Some("line_found") if mode == "subtitle" => {
                let text = e["text"].as_str().unwrap_or("").to_owned();
                if let Some(g) = e["generation"].as_u64() {
                    read_gens.push((text.clone(), g));
                }
                reads.push((text, e["speaker"].as_str().map(str::to_owned)));
            }
            Some("blocks_found") if mode == "area" => {
                for b in e["blocks"].as_array().into_iter().flatten() {
                    reads.push((b["source"].as_str().unwrap_or("").to_owned(), None));
                }
            }
            Some("translation") if mode == "subtitle" => translations.push((
                strip_brackets(e["text"].as_str().unwrap_or("")).to_owned(),
                e["generation"].as_u64(),
            )),
            _ => {}
        }
    }

    let mut rows = Vec::new();
    let (mut read_ok, mut once, mut speaker_ok, mut speakers) = (0, 0, 0, 0);
    let (mut sum_e, mut sum_n) = (0usize, 0usize);
    for (id, text, en, speaker) in &shown {
        let best = reads
            .iter()
            .min_by(|a, b| cer(&a.0, text).total_cmp(&cer(&b.0, text)));
        let (read, c) = best.map_or((String::new(), 1.0), |r| (r.0.clone(), cer(&r.0, text)));
        let good = best.is_some_and(|r| ok(&r.0, text));
        if good {
            read_ok += 1;
            let (e, n) = edits(&read, text);
            sum_e += e;
            sum_n += n;
        }
        let gens: Vec<u64> = read_gens
            .iter()
            .filter(|(r, _)| ok(r, text))
            .map(|(_, g)| *g)
            .collect();
        let n_trans = translations
            .iter()
            .filter(|(t, g)| ok(t, text) || g.is_some_and(|g| gens.contains(&g)))
            .count();
        if n_trans == 1 {
            once += 1;
        }
        let sp_read = best.and_then(|r| r.1.clone());
        if let Some(sp) = speaker {
            speakers += 1;
            if sp_read.as_deref() == Some(sp.as_str()) {
                speaker_ok += 1;
            }
        }
        rows.push(json!({
            "id": id, "truth": text, "en": en, "read": read, "cer": c, "read_ok": good,
            "speaker": speaker, "speaker_read": sp_read, "translations": n_trans,
        }));
    }
    // Reads that match no shown line: partial (a prefix of one) or other.
    let mut partial = Vec::new();
    let mut unmatched = Vec::new();
    for (r, _) in &reads {
        if shown.iter().any(|s| ok(r, &s.1)) {
            continue;
        }
        let nr: String = norm(r).into_iter().collect();
        if !nr.is_empty()
            && shown
                .iter()
                .any(|s| norm(&s.1).into_iter().collect::<String>().starts_with(&nr))
        {
            partial.push(r.clone());
        } else {
            unmatched.push(r.clone());
        }
    }

    // Placement.
    let pad = 12.0;
    let mut blocks_seen = 0;
    let mut blocks_on_text = 0;
    let mut panel_on_game = (0, 0);
    for s in &status {
        for b in s["blocks"].as_array().into_iter().flatten() {
            let Some(r) = rect(&b["rect"]) else { continue };
            blocks_seen += 1;
            let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
            if all_rects.iter().any(|t| {
                cx >= t.x - pad && cx <= t.x + t.w + pad && cy >= t.y - pad && cy <= t.y + t.h + pad
            }) {
                blocks_on_text += 1;
            }
        }
        if mode == "subtitle"
            && let (Some(p), Some(w)) = (rect(&s["panel"]), window)
            && s["visible"] != false
        {
            panel_on_game.1 += 1;
            if p.x < w.x + w.w && p.x + p.w > w.x && p.y < w.y + w.h && p.y + p.h > w.y {
                panel_on_game.0 += 1;
            }
        }
    }

    let n = shown.len();
    let total_cer = sum_e as f64 / sum_n.max(1) as f64;
    let mut checks = BTreeMap::new();
    checks.insert("lines_shown", n > 0);
    checks.insert("read_90pct_of_lines", n > 0 && read_ok * 10 >= n * 9);
    checks.insert("cer_of_read_lines_le_0.02", total_cer <= 0.02);
    checks.insert("no_partial_reads", partial.is_empty());
    if mode == "subtitle" {
        checks.insert("each_read_line_translated_once", once >= read_ok);
        checks.insert(
            "speakers_read_90pct",
            speakers == 0 || speaker_ok * 10 >= speakers * 9,
        );
        checks.insert(
            "panel_on_the_game",
            panel_on_game.1 > 0 && panel_on_game.0 == panel_on_game.1,
        );
    } else {
        checks.insert(
            "blocks_land_on_the_text",
            blocks_seen > 0 && blocks_on_text == blocks_seen,
        );
    }
    let pass = checks.values().all(|v| *v);
    let summary = json!({
        "mode": mode, "kinds": kinds, "pass": pass, "checks": checks,
        "lines_shown": n, "lines_read": read_ok, "total_cer_of_read_lines": total_cer,
        "translated_once": once, "speakers": speakers, "speakers_read": speaker_ok,
        "reads": reads.len(), "partial_reads": partial, "unmatched_reads": unmatched,
        "status_samples": status.len(), "blocks_seen": blocks_seen, "blocks_on_text": blocks_on_text,
        "panel_on_game": [panel_on_game.0, panel_on_game.1], "lines": rows,
    });
    for (k, v) in &checks {
        println!("{} {k}", if *v { "PASS" } else { "FAIL" });
    }
    println!(
        "{mode}: {read_ok}/{n} lines read (CER of read lines {total_cer:.4}), {} partial, {} unmatched reads, \
         translated once {once}, speakers {speaker_ok}/{speakers}, blocks on text {blocks_on_text}/{blocks_seen}, \
         panel on game {}/{}",
        partial.len(),
        unmatched.len(),
        panel_on_game.0,
        panel_on_game.1
    );
    if let Some(out) = get("--out") {
        std::fs::write(out, serde_json::to_string_pretty(&summary).unwrap()).unwrap();
    }
    std::process::exit(if pass { 0 } else { 1 });
}
