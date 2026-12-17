//! Compare what the game showed with what the Linux client received.
//!
//! ```text
//! hooked-wine-analyze GAME_LOG CLIENT_LOG
//! ```
//!
//! Prints one JSON object: the expected and received sequences, per-line
//! latency and the checks `scripts/run.sh` turns into PASS/FAIL lines.
//!
//! Latency, per dialogue line `n ≥ 1` (the title is repainted every second, so
//! it has no single "shown" instant):
//!
//! - shown: the game's `GetSystemTimePreciseAsFileTime` right before its first
//!   `TextOutW` for that line. Wine returns `clock_gettime(CLOCK_REALTIME)` in
//!   100 ns ticks since 1601, so `shown_rt_ns = (filetime − 116444736000000000) × 100`.
//! - received: `HookedText::received_ns`, `CLOCK_MONOTONIC`, stamped by iwr-bus.
//! - the receiver samples `CLOCK_REALTIME − CLOCK_MONOTONIC` right after each
//!   event; `shown_mono_ns = shown_rt_ns − offset`. The offset only changes when
//!   the wall clock is stepped, so the check `clock_offset_stable` requires its
//!   spread over the whole run to stay under 1 ms.
//!
//! The game also logs `QueryPerformanceCounter`; the output compares it with
//! both `CLOCK_MONOTONIC` and `CLOCK_MONOTONIC_RAW` to show which one Wine's QPC
//! follows.

use std::collections::BTreeMap;

use serde_json::{Value, json};

const FILETIME_UNIX_EPOCH: i128 = 116_444_736_000_000_000;

fn read_jsonl(path: &str) -> Vec<Value> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| {
        eprintln!("{path}: {e}");
        std::process::exit(2)
    });
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn int(v: &Value, k: &str) -> i128 {
    v.get(k)
        .and_then(|x| {
            x.as_u64()
                .map(i128::from)
                .or_else(|| x.as_i64().map(i128::from))
        })
        .unwrap_or(0)
}

fn s(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn stats(ms: &[f64]) -> Value {
    if ms.is_empty() {
        return Value::Null;
    }
    let mut v = ms.to_vec();
    v.sort_by(f64::total_cmp);
    let pct = |p: f64| v[((v.len() - 1) as f64 * p).round() as usize];
    json!({
        "n": v.len(), "min_ms": v[0], "median_ms": pct(0.5), "p90_ms": pct(0.9),
        "max_ms": v[v.len() - 1], "mean_ms": v.iter().sum::<f64>() / v.len() as f64,
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        eprintln!("usage: hooked-wine-analyze GAME_LOG CLIENT_LOG");
        std::process::exit(2);
    }
    let game = read_jsonl(&args[0]);
    let client = read_jsonl(&args[1]);

    // What the game showed, by line number (first paint of each line).
    let shown: BTreeMap<i128, &Value> = game
        .iter()
        .filter(|e| s(e, "event") == "line_shown")
        .map(|e| (int(e, "n"), e))
        .collect();
    let expected: Vec<String> = shown.values().map(|e| s(e, "text")).collect();
    let script_done = game.iter().any(|e| s(e, "event") == "script_done");
    let title_paints = 1 + game
        .iter()
        .filter(|e| s(e, "event") == "repaint" && int(e, "n") == 0)
        .count();

    let texts: Vec<&Value> = client.iter().filter(|e| s(e, "event") == "text").collect();
    let raws: Vec<&Value> = client
        .iter()
        .filter(|e| s(e, "event") == "raw_frame")
        .collect();
    let received: Vec<String> = texts.iter().map(|e| s(e, "text")).collect();

    let count = |list: &[String], t: &str| list.iter().filter(|x| *x == t).count();
    let missing: Vec<&String> = expected
        .iter()
        .filter(|t| count(&received, t) == 0)
        .collect();
    let duplicated: Vec<&String> = expected
        .iter()
        .filter(|t| count(&received, t) > 1)
        .collect();
    let unexpected: Vec<&String> = received.iter().filter(|t| !expected.contains(t)).collect();
    let raw_texts: Vec<String> = raws.iter().map(|e| s(e, "text")).collect();
    let raw_unexpected: Vec<&String> = raw_texts.iter().filter(|t| !expected.contains(t)).collect();
    let raw_changed_by_filters: Vec<Value> = texts
        .iter()
        .filter(|e| s(e, "raw") != s(e, "text"))
        .map(|e| json!({"raw": s(e, "raw"), "text": s(e, "text")}))
        .collect();

    // Per-line latency and the clock comparison.
    let mut lines = Vec::new();
    let mut lat_ms = Vec::new();
    let mut raw_lat_ms = Vec::new();
    let mut qpc_vs_mono_us = Vec::new();
    let mut qpc_vs_raw_us = Vec::new();
    for (n, ev) in &shown {
        let text = s(ev, "text");
        let Some(rx) = texts.iter().find(|e| s(e, "text") == text) else {
            lines.push(json!({"n": n, "text": text, "received": false}));
            continue;
        };
        let clock = &rx["clock"];
        let rt = int(clock, "realtime_ns");
        let mono = int(clock, "monotonic_ns");
        let raw = int(clock, "monotonic_raw_ns");
        let shown_rt = (int(ev, "filetime") - FILETIME_UNIX_EPOCH) * 100;
        let shown_mono = shown_rt - (rt - mono);
        let received_ns = int(rx, "received_ns");
        let latency = received_ns - shown_mono;
        // QPC (Wine: 10 MHz) → ns, and its offset to the wall clock in the game,
        // against the same offsets measured on Linux.
        let qpf = int(ev, "qpf").max(1);
        let qpc_ns = (int(ev, "qpc0") + int(ev, "qpc1")) * 1_000_000_000 / (2 * qpf);
        let game_off = shown_rt - qpc_ns;
        let d_mono = (game_off - (rt - mono)) as f64 / 1e3;
        let d_raw = (game_off - (rt - raw)) as f64 / 1e3;
        let first_raw = raws
            .iter()
            .find(|e| s(e, "text") == text)
            .map(|e| int(e, "t_ns") - shown_mono);
        let entry = json!({
            "n": n, "text": text, "received": true, "seq": int(rx, "seq") as u64,
            "shown_mono_ns": shown_mono as i64, "received_ns": received_ns as i64,
            "latency_ms": latency as f64 / 1e6,
            "raw_tap_latency_ms": first_raw.map(|l| l as f64 / 1e6),
            "raw_frames": count(&raw_texts, &text),
            "qpc_minus_monotonic_us": d_mono, "qpc_minus_monotonic_raw_us": d_raw,
        });
        if *n >= 1 {
            lat_ms.push(latency as f64 / 1e6);
            if let Some(l) = first_raw {
                raw_lat_ms.push(l as f64 / 1e6);
            }
            qpc_vs_mono_us.push(d_mono);
            qpc_vs_raw_us.push(d_raw);
        }
        lines.push(entry);
    }

    let offsets: Vec<i128> = client
        .iter()
        .filter_map(|e| e.get("clock"))
        .filter(|c| c.get("realtime_ns").is_some())
        .map(|c| int(c, "realtime_ns") - int(c, "monotonic_ns"))
        .collect();
    let spread_ns = offsets
        .iter()
        .max()
        .zip(offsets.iter().min())
        .map_or(0, |(a, b)| a - b);
    let maxabs = |v: &[f64]| v.iter().fold(0f64, |m, x| m.max(x.abs()));

    let raw_distinct = {
        let mut d = raw_texts.clone();
        d.sort();
        d.dedup();
        d.len()
    };
    let exact = received == expected && !expected.is_empty();
    let latency_sane = !lat_ms.is_empty()
        && lat_ms.len() + 1 == expected.len()
        && lat_ms.iter().all(|l| *l > 0.0 && *l < 5000.0);
    let out = json!({
        "expected": expected,
        "received": received,
        "game": {"lines_shown": shown.len(), "script_done": script_done, "title_paints": title_paints},
        "missing": missing, "duplicated": duplicated, "unexpected": unexpected,
        "raw": {
            "frames": raws.len(), "distinct": raw_distinct,
            "title_frames": expected.first().map(|t| count(&raw_texts, t)).unwrap_or(0),
            "not_in_script": raw_unexpected,
        },
        "filters_changed": raw_changed_by_filters,
        "lines": lines,
        "latency": stats(&lat_ms),
        "raw_tap_latency": stats(&raw_lat_ms),
        "clock": {
            "realtime_minus_monotonic_spread_ns": spread_ns as i64,
            "samples": offsets.len(),
            "qpc_minus_monotonic_us_maxabs": maxabs(&qpc_vs_mono_us),
            "qpc_minus_monotonic_raw_us_maxabs": maxabs(&qpc_vs_raw_us),
        },
        "checks": {
            "game_showed_every_line": script_done && shown.len() == expected.len(),
            "every_line_received_exactly_in_order": exact,
            "no_missing_duplicate_or_unexpected": missing.is_empty() && duplicated.is_empty() && unexpected.is_empty(),
            "latency_measured_for_every_line": latency_sane,
            "clock_offset_stable": !offsets.is_empty() && spread_ns < 1_000_000,
        },
    });
    println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
}
