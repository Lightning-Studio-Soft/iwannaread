//! Live smoke test: Claude Haiku 5.5 through OpenRouter with the full context
//! engine (pre-warm per scene, glossary injection, batch drops, background
//! summary refresh, answer cleaning). Ignored by default; run with
//!
//! ```sh
//! OPENROUTER_API_KEY=… IWR_LIVE_OUT=docs/verification/phase1/translate/live-openrouter \
//!   nix develop -c cargo test -p iwr-translate --test live_openrouter -- --ignored --nocapture
//! ```
//!
//! (`crates/translate/scripts/live-openrouter.sh` sources the key from `.env`.)
//! Writes `<IWR_LIVE_OUT>.jsonl` (one record per request; keys never appear)
//! and `<IWR_LIVE_OUT>-requests.jsonl` (each wire request, key redacted).
//! `IWR_LIVE_LINES` sets the number of eval lines (default 20).

// Test helpers outside #[test] functions unwrap freely, like the tests themselves.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::future::BoxFuture;
use iwr_core::Generation;
use iwr_translate::clean::{CleanContext, validate};
use iwr_translate::context::{ContextConfig, ContextEngine, SummaryRequest};
use iwr_translate::{
    ApiKey, Context, Delta, DeltaStream, FormatIssue, OpenAiCompatConfig, OpenAiCompatTranslator,
    Summarizer, TranslateError, TranslationRequest, TranslationSession, Translator, Usage,
};
use serde_json::{Value, json};

/// Delegates to the OpenRouter translator and keeps every wire request
/// (redacted) and pre-warm usage.
#[derive(Clone)]
struct Recording {
    inner: OpenAiCompatTranslator,
    requests: Arc<Mutex<Vec<Value>>>,
}

impl Translator for Recording {
    fn id(&self) -> &str {
        self.inner.id()
    }

    fn translate_stream(&self, request: TranslationRequest) -> DeltaStream {
        let mut p = self.inner.preview_request(&request);
        p["generation"] = json!(request.generation.0);
        self.requests.lock().unwrap().push(p);
        self.inner.translate_stream(request)
    }

    fn prewarm(
        &self,
        context: &Context,
    ) -> BoxFuture<'static, Result<Option<Usage>, TranslateError>> {
        let mut p = self.inner.preview_prewarm(context);
        p["kind"] = json!("prewarm");
        self.requests.lock().unwrap().push(p);
        self.inner.prewarm(context)
    }
}

/// The background summary call, with its text, usage and duration kept.
#[derive(Clone)]
struct RecordingSummarizer {
    inner: OpenAiCompatTranslator,
    calls: Arc<Mutex<Vec<Value>>>,
}

impl Summarizer for RecordingSummarizer {
    fn summarize(
        &self,
        request: SummaryRequest,
    ) -> BoxFuture<'static, Result<String, TranslateError>> {
        let fut = self.inner.summarize_with_usage(&request);
        let calls = self.calls.clone();
        let lines = request.lines.len();
        Box::pin(async move {
            let t0 = Instant::now();
            let r = fut.await;
            let ms = t0.elapsed().as_secs_f64() * 1e3;
            calls.lock().unwrap().push(match &r {
                Ok((text, u)) => json!({"kind": "summary", "ok": true, "lines_in": lines, "total_ms": ms,
                                        "text": text, "usage": usage_json(&Some(u.clone()))}),
                Err(e) => json!({"kind": "summary", "ok": false, "lines_in": lines, "total_ms": ms, "error": e.to_string()}),
            });
            r.map(|(text, _)| text)
        })
    }
}

fn usage_json(u: &Option<Usage>) -> Value {
    match u {
        Some(u) => json!({
            "input_tokens": u.input_tokens, "output_tokens": u.output_tokens,
            "cache_read_tokens": u.cache_read_tokens, "cache_write_tokens": u.cache_write_tokens,
            "cost_usd": u.cost_usd, "raw": u.raw,
        }),
        None => Value::Null,
    }
}

/// Credits used by this key so far (USD), from OpenRouter's key endpoint.
/// Only `usage` is read; the key's label is never recorded.
async fn key_usage(key: &str) -> Option<f64> {
    let r = reqwest::Client::new()
        .get("https://openrouter.ai/api/v1/key")
        .bearer_auth(key)
        .send()
        .await
        .ok()?;
    let v: Value = r.json().await.ok()?;
    v["data"]["usage"].as_f64()
}

fn loadavg() -> String {
    std::fs::read_to_string("/proc/loadavg")
        .map(|s| s.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "live: needs OPENROUTER_API_KEY and the network; costs about $0.01"]
async fn openrouter_haiku_with_the_full_context_engine() {
    let key = std::env::var("OPENROUTER_API_KEY").expect("OPENROUTER_API_KEY");
    let out = std::env::var("IWR_LIVE_OUT").unwrap_or_else(|_| {
        format!(
            "{}/../../target/live-openrouter",
            env!("CARGO_MANIFEST_DIR")
        )
    });
    let n_lines: usize = std::env::var("IWR_LIVE_LINES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20);

    let inner = OpenAiCompatTranslator::new(
        Some(ApiKey::new(&key)),
        OpenAiCompatConfig::openrouter_haiku(),
    );
    let rec = Recording {
        inner: inner.clone(),
        requests: Arc::default(),
    };
    // Small windows so 20 lines exercise batch drops and a summary refresh.
    let engine = ContextEngine::new(ContextConfig {
        max_turns: 8,
        keep_turns: 4,
        summary_every: 8,
        ..ContextConfig::default()
    });
    let summarizer = RecordingSummarizer {
        inner: inner.clone(),
        calls: Arc::default(),
    };
    let session = TranslationSession::new(rec.clone(), engine).with_summarizer(summarizer.clone());

    let before = key_usage(&key).await;
    let mut f = std::io::BufWriter::new(std::fs::File::create(format!("{out}.jsonl")).unwrap());
    let scenes = common::eval::load().unwrap();
    let (mut g, mut done, mut cost) = (0u64, 0usize, 0.0f64);
    let mut summary = json!({"lines": 0});
    let (mut ttfts, mut cache_hits, mut echo_fixed, mut problems) = (Vec::new(), 0, 0, 0);
    let (mut raws, mut holds): (Vec<f64>, Vec<f64>) = (Vec::new(), Vec::new());
    'scenes: for sl in &scenes {
        session.engine().add_glossary(sl.scene.glossary());
        let t0 = Instant::now();
        let warm = session.begin_scene(Some(sl.scene.summary.clone())).await;
        let warm_usage = warm.as_ref().ok().cloned().flatten();
        cost += warm_usage.as_ref().and_then(|u| u.cost_usd).unwrap_or(0.0);
        let r = json!({"kind": "prewarm", "scene": sl.scene.scene, "ok": warm.is_ok(),
                       "error": warm.as_ref().err().map(|e| e.to_string()),
                       "total_ms": t0.elapsed().as_secs_f64() * 1e3, "usage": usage_json(&warm_usage),
                       "loadavg": loadavg()});
        writeln!(f, "{r}").unwrap();
        eprintln!(
            "prewarm {} {:.0} ms",
            sl.scene.scene,
            t0.elapsed().as_secs_f64() * 1e3
        );
        for line in &sl.lines {
            if done >= n_lines {
                break 'scenes;
            }
            g += 1;
            let seg = line.segment();
            let drops_before = session.engine().stats().batch_drops;
            let t0 = Instant::now();
            let mut s = session.translate(Generation(g), seg.clone());
            let (mut ttft, mut shown, mut completion, mut error) =
                (None, String::new(), None, None);
            while let Some(item) = s.next().await {
                match item {
                    Ok(Delta::Text(t)) => {
                        ttft.get_or_insert(t0.elapsed().as_secs_f64() * 1e3);
                        shown.push_str(&t);
                    }
                    Ok(Delta::Done(c)) => completion = Some(c),
                    Err(e) => error = Some(e.to_string()),
                }
            }
            let total = t0.elapsed().as_secs_f64() * 1e3;
            let c = completion.unwrap_or_else(|| panic!("{}: {error:?}", line.id));
            assert_eq!(shown, c.text);
            let e = session.engine();
            let in_context = e.turns().len().saturating_sub(1);
            let notes: Vec<String> = e
                .turns()
                .last()
                .map(|t| t.notes.iter().map(|n| n.target.clone()).collect())
                .unwrap_or_default();
            let history = e
                .turns()
                .last()
                .map(|t| t.assistant.clone())
                .unwrap_or_default();
            let block_b = e.block_b().len();
            let block_c = e.summary().map(str::to_string);
            let dropped = e.stats().batch_drops > drops_before;
            drop(e);
            let cx = CleanContext::for_line(&seg, &Context::default());
            let left: Vec<String> = validate(&history, &cx)
                .iter()
                .map(|i| format!("{i:?}"))
                .collect();
            if !left.is_empty() {
                problems += 1;
            }
            if c.issues.iter().any(|i| {
                matches!(
                    i,
                    FormatIssue::SpeakerLabelRemoved(_) | FormatIssue::WrappingQuotesRemoved
                )
            }) {
                echo_fixed += 1;
            }
            let u = &c.usage;
            if u.as_ref().and_then(|u| u.cache_read_tokens).unwrap_or(0) > 0 {
                cache_hits += 1;
            }
            cost += u.as_ref().and_then(|u| u.cost_usd).unwrap_or(0.0);
            ttfts.push(ttft.unwrap_or(total));
            if let (Some(r), Some(s)) = (c.timing.first_raw_text_ms, c.timing.first_shown_ms) {
                raws.push(r);
                holds.push(s - r);
            }
            let r = json!({
                "kind": "line", "id": line.id, "scene": line.scene, "generation": g,
                "speaker": line.speaker, "source": line.ja, "reference": line.en,
                "raw_text": c.raw, "hyp": c.text, "history_text": history,
                "issues": c.issues.iter().map(|i| format!("{i:?}")).collect::<Vec<_>>(),
                "history_validation": left,
                "ttft_ms": ttft, "total_ms": total, "usage": usage_json(u),
                // From sending the request: headers, first model text, first shown text.
                "ttfb_ms": c.timing.ttfb_ms, "first_raw_text_ms": c.timing.first_raw_text_ms,
                "first_shown_ms": c.timing.first_shown_ms,
                "cleaner_hold_ms": c.timing.first_shown_ms.zip(c.timing.first_raw_text_ms).map(|(s, r)| s - r),
                "turns_in_context": in_context, "window_dropped": dropped, "new_terms": notes,
                "block_b_entries": block_b, "block_c": block_c, "loadavg": loadavg(),
            });
            writeln!(f, "{r}").unwrap();
            eprintln!(
                "{} ttft={:.0}ms cache_read={:?} turns={} | {}",
                line.id,
                ttft.unwrap_or(f64::NAN),
                u.as_ref().and_then(|u| u.cache_read_tokens),
                in_context,
                c.text
            );
            done += 1;
        }
    }
    // Let any background summary call finish.
    tokio::time::sleep(Duration::from_secs(5)).await;
    for call in summarizer.calls.lock().unwrap().iter() {
        cost += call["usage"]["cost_usd"].as_f64().unwrap_or(0.0);
        writeln!(f, "{call}").unwrap();
    }
    // OpenRouter updates the key's usage with a delay: poll for up to 2 minutes.
    let mut after = key_usage(&key).await;
    for _ in 0..24 {
        if after.zip(before).is_some_and(|(a, b)| a > b) {
            break;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
        after = key_usage(&key).await;
    }
    let stats = session.engine().stats();
    ttfts.sort_by(f64::total_cmp);
    let pct = |p: f64| {
        let r = p / 100.0 * (ttfts.len() - 1) as f64;
        let (lo, hi) = (r.floor() as usize, r.ceil() as usize);
        ttfts[lo] + (ttfts[hi] - ttfts[lo]) * (r - lo as f64)
    };
    summary["lines"] = json!(done);
    summary["ttft_ms"] =
        json!({"p50": pct(50.0), "p95": pct(95.0), "min": ttfts.first(), "max": ttfts.last()});
    summary["cache_hit_lines"] = json!(cache_hits);
    summary["lines_with_label_or_quotes_removed"] = json!(echo_fixed);
    summary["block_d_entries_failing_validation"] = json!(problems);
    summary["engine"] = json!({"rebases": stats.rebases, "batch_drops": stats.batch_drops,
                               "summaries_applied": stats.summaries_applied, "lines_recorded": stats.lines_recorded});
    summary["cost_usd_reported_per_request"] = json!(cost);
    summary["summary_calls"] = json!(summarizer.calls.lock().unwrap().len());
    summary["key_usage_before_usd"] = json!(before);
    summary["key_usage_after_usd"] = json!(after);
    summary["key_usage_delta_usd"] = json!(after.zip(before).map(|(a, b)| a - b));
    raws.sort_by(f64::total_cmp);
    holds.sort_by(f64::total_cmp);
    let pick = |v: &[f64], p: f64| {
        let r = p / 100.0 * (v.len() - 1) as f64;
        let (lo, hi) = (r.floor() as usize, r.ceil() as usize);
        v[lo] + (v[hi] - v[lo]) * (r - lo as f64)
    };
    summary["first_raw_text_ms"] = json!({"p50": pick(&raws, 50.0), "p95": pick(&raws, 95.0)});
    summary["cleaner_hold_ms"] =
        json!({"p50": pick(&holds, 50.0), "p95": pick(&holds, 95.0), "max": holds.last()});
    summary["final_block_c"] = json!(session.engine().summary());
    writeln!(f, "{}", json!({"kind": "summary", "summary": summary})).unwrap();
    f.flush().unwrap();
    let reqs = rec.requests.lock().unwrap().clone();
    let mut fr =
        std::io::BufWriter::new(std::fs::File::create(format!("{out}-requests.jsonl")).unwrap());
    for r in &reqs {
        writeln!(fr, "{r}").unwrap();
    }
    fr.flush().unwrap();
    println!("{}", serde_json::to_string_pretty(&summary).unwrap());

    // No secret in either file.
    for path in [format!("{out}.jsonl"), format!("{out}-requests.jsonl")] {
        assert!(
            !std::fs::read_to_string(&path).unwrap().contains(&key),
            "{path} contains the key"
        );
    }
    assert_eq!(done, n_lines);
    assert_eq!(problems, 0, "every block D entry is clean");
    assert!(
        cache_hits * 2 >= done,
        "prompt cache hits on at least half the lines ({cache_hits}/{done})"
    );
    assert!(stats.batch_drops >= 1, "a batch drop happened");
    let spent = after
        .zip(before)
        .map(|(a, b)| a - b)
        .unwrap_or(cost)
        .max(cost);
    // About $0.0025 a line (20 lines under $0.05; the 300-line cassette re-record under $0.75).
    let budget = 0.0025 * n_lines.max(20) as f64;
    assert!(spent < budget, "cost {spent} USD over {budget}");
}
