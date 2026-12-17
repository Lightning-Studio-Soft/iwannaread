//! Generation-ID cancellation and the tier 0 fallback, with fake slow
//! translators on Tokio's paused clock (deterministic timing), plus one check
//! over real HTTP that superseding a stream closes its connection.

// Test helpers outside #[test] functions unwrap freely, like the tests themselves.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use common::fake::{Fail, Fake};
use futures::StreamExt;
use iwr_core::{Generation, Segment};
use iwr_translate::{
    AnthropicConfig, AnthropicTranslator, ApiKey, Completion, Delta, DeltaStream,
    FallbackTranslator, LatestOnly, TranslateError, TranslationRequest, Translator,
};
use tokio::time::Instant;

fn req(g: u64) -> TranslationRequest {
    TranslationRequest::new(Generation(g), Segment::new(format!("台詞{g}")))
}

/// Everything a stream yields, with arrival times relative to `t0`.
async fn all(mut s: DeltaStream, t0: Instant) -> Vec<(Duration, Result<Delta, TranslateError>)> {
    let mut v = Vec::new();
    while let Some(i) = s.next().await {
        v.push((t0.elapsed(), i));
    }
    v
}

fn texts(items: &[(Duration, Result<Delta, TranslateError>)]) -> String {
    items
        .iter()
        .filter_map(|(_, i)| match i {
            Ok(Delta::Text(t)) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

fn completion(items: &[(Duration, Result<Delta, TranslateError>)]) -> Option<&Completion> {
    items.iter().find_map(|(_, i)| match i {
        Ok(Delta::Done(c)) => Some(c.as_ref()),
        _ => None,
    })
}

// ------------------------------------------------------------------ cancellation

#[tokio::test(start_paused = true)]
async fn a_newer_generation_cancels_the_older_stream() {
    let fake = Fake::new("slow", 100, 100, &["one ", "two ", "three"]);
    let t = LatestOnly::new(fake.clone());
    let mut s1 = t.translate_stream(req(1));
    assert_eq!(
        s1.next().await.unwrap().unwrap(),
        Delta::Text("one ".into())
    );
    let s2 = t.translate_stream(req(2));
    assert_eq!(
        s1.next().await.unwrap(),
        Err(TranslateError::Superseded {
            generation: 1,
            by: 2
        })
    );
    assert!(s1.next().await.is_none(), "nothing after Superseded");
    assert_eq!(
        fake.dropped(),
        1,
        "the stale inner stream is dropped at once"
    );
    let items = all(s2, Instant::now()).await;
    assert_eq!(texts(&items), "one two three");
    assert!(completion(&items).is_some());
}

#[tokio::test(start_paused = true)]
async fn a_stale_request_never_reaches_the_backend() {
    let fake = Fake::new("slow", 100, 100, &["x"]);
    let t = LatestOnly::new(fake.clone());
    t.gate().advance(Generation(5));
    let items = all(t.translate_stream(req(3)), Instant::now()).await;
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0].1,
        Err(TranslateError::Superseded {
            generation: 3,
            by: 5
        })
    );
    assert_eq!(fake.calls(), 0);
}

#[tokio::test(start_paused = true)]
async fn waiting_for_a_first_token_is_interrupted() {
    // The inner stream would stay silent for an hour.
    let fake = Fake::new("stuck", 3_600_000, 1, &["late"]);
    let t = LatestOnly::new(fake.clone());
    let gate = t.gate().clone();
    let t0 = Instant::now();
    let s1 = t.translate_stream(req(1));
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(10)).await;
        gate.advance(Generation(2));
    });
    let items = all(s1, t0).await;
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0].1,
        Err(TranslateError::Superseded {
            generation: 1,
            by: 2
        })
    );
    assert_eq!(
        items[0].0,
        Duration::from_millis(10),
        "cancelled when the gate moved, not when the inner stream woke"
    );
    assert_eq!(fake.dropped(), 1);
}

/// The pipeline shape: a new line every 150 ms, translations at 100 ms per
/// word, a consumer that polls every live stream at once. Every text it
/// receives must belong to the newest generation at that moment.
#[tokio::test(start_paused = true)]
async fn stale_deltas_never_reach_a_consumer_polling_all_streams() {
    let fake = Fake::new("slow", 100, 100, &["a ", "b ", "c ", "d"]);
    let t = std::sync::Arc::new(LatestOnly::new(fake.clone()));
    let gate = t.gate().clone();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let producer = {
        let t = t.clone();
        tokio::spawn(async move {
            for g in 1..=6u64 {
                let s = t.translate_stream(req(g)).map(move |i| (g, i));
                tx.send(s).unwrap();
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        })
    };
    let mut live = futures::stream::SelectAll::new();
    let (mut shown, mut superseded, mut done) = (Vec::new(), Vec::new(), Vec::new());
    loop {
        tokio::select! {
            Some(s) = rx.recv() => live.push(s),
            Some((g, item)) = live.next() => match item {
                Ok(Delta::Text(t)) => {
                    assert_eq!(gate.latest(), Generation(g), "text from generation {g} reached the consumer after {:?} started", gate.latest());
                    shown.push((g, t));
                }
                Ok(Delta::Done(_)) => done.push(g),
                Err(TranslateError::Superseded { generation, .. }) => superseded.push(generation),
                Err(e) => panic!("{e}"),
            },
            else => break,
        }
    }
    producer.await.unwrap();
    assert_eq!(
        superseded,
        [1, 2, 3, 4, 5],
        "every line but the last was cut off"
    );
    assert_eq!(done, [6]);
    // Lines 1-5 each showed their first word (at 100 ms, before the next line at 150 ms).
    assert_eq!(shown.iter().filter(|(g, _)| *g < 6).count(), 5);
    assert_eq!(fake.dropped(), 6);
}

/// Over real HTTP: superseding a streaming Anthropic request closes its
/// connection, so the provider stops generating (and billing) for it.
#[tokio::test]
async fn superseding_closes_the_http_connection() {
    let sse = common::mock::fixture("anthropic-docs-basic.sse");
    let events = sse.matches("\n\n").count();
    let (base, seen) = common::mock::serve(vec![common::mock::Reply::sse(&sse, 80)]).await;
    let t = LatestOnly::new(AnthropicTranslator::new(
        ApiKey::new("k"),
        AnthropicConfig {
            base_url: base,
            ..AnthropicConfig::default()
        },
    ));
    let mut s = t.translate_stream(req(1));
    assert!(matches!(s.next().await, Some(Ok(Delta::Text(_)))));
    t.gate().advance(Generation(2));
    assert!(matches!(
        s.next().await,
        Some(Err(TranslateError::Superseded { .. }))
    ));
    drop(s);
    tokio::time::sleep(Duration::from_millis(600)).await;
    let hung_up = seen.lock().unwrap()[0].hung_up_after;
    let n = hung_up.expect("the server saw the client hang up");
    assert!(n < events, "hung up after {n} of {events} events");
}

// ------------------------------------------------------------------ fallback

const DEADLINE: Duration = Duration::from_millis(300);

#[tokio::test(start_paused = true)]
async fn a_fast_primary_never_starts_tier0() {
    let (p, f) = (
        Fake::new("primary", 50, 20, &["Hi ", "there"]),
        Fake::new("tier0", 10, 10, &["Hello"]),
    );
    let t = FallbackTranslator::new(p.clone(), f.clone(), DEADLINE);
    let items = all(t.translate_stream(req(1)), Instant::now()).await;
    assert_eq!(texts(&items), "Hi there");
    let c = completion(&items).unwrap();
    assert_eq!(
        (c.translator.as_str(), c.fallback.as_ref()),
        ("primary", None)
    );
    assert_eq!(f.calls(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_slow_primary_falls_back_without_mixing() {
    let (p, f) = (
        Fake::new("primary", 2000, 20, &["LLM "]),
        Fake::new("tier0", 100, 30, &["Tier ", "zero"]),
    );
    let t = FallbackTranslator::new(p.clone(), f.clone(), DEADLINE);
    let items = all(t.translate_stream(req(1)), Instant::now()).await;
    assert_eq!(
        texts(&items),
        "Tier zero",
        "only tier 0 text, never a primary word"
    );
    // Tier 0 starts at the deadline and shows its first word 100 ms later.
    assert_eq!(items[0].0, DEADLINE + Duration::from_millis(100));
    let c = completion(&items).unwrap();
    assert_eq!(c.translator, "tier0");
    assert_eq!(c.fallback.as_deref(), Some("no first token within 300 ms"));
    assert_eq!(
        p.dropped(),
        1,
        "the primary is cancelled once tier 0 shows text"
    );
}

#[tokio::test(start_paused = true)]
async fn the_primary_still_wins_a_race_after_the_deadline() {
    let (p, f) = (
        Fake::new("primary", 350, 20, &["LLM ", "text"]),
        Fake::new("tier0", 200, 10, &["Tier"]),
    );
    let t = FallbackTranslator::new(p.clone(), f.clone(), DEADLINE);
    let items = all(t.translate_stream(req(1)), Instant::now()).await;
    assert_eq!(texts(&items), "LLM text");
    assert_eq!(items[0].0, Duration::from_millis(350));
    assert_eq!(completion(&items).unwrap().fallback, None);
    assert_eq!(
        (f.calls(), f.dropped()),
        (1, 1),
        "tier 0 ran and was dropped unseen"
    );
}

#[tokio::test(start_paused = true)]
async fn a_primary_failure_before_the_first_token_falls_back_at_once() {
    let p = Fake::new("primary", 20, 20, &["x"]).failing(Fail::BeforeFirst);
    let f = Fake::new("tier0", 100, 10, &["Offline"]);
    let t = FallbackTranslator::new(p, f.clone(), DEADLINE);
    let items = all(t.translate_stream(req(1)), Instant::now()).await;
    assert_eq!(texts(&items), "Offline");
    assert_eq!(
        items[0].0,
        Duration::from_millis(120),
        "no wait for the deadline"
    );
    assert!(
        completion(&items)
            .unwrap()
            .fallback
            .as_deref()
            .unwrap()
            .starts_with("primary failed")
    );
}

#[tokio::test(start_paused = true)]
async fn an_empty_primary_answer_falls_back() {
    let p = Fake::new("primary", 20, 20, &[]).failing(Fail::Empty);
    let f = Fake::new("tier0", 10, 10, &["Offline"]);
    let t = FallbackTranslator::new(p, f, DEADLINE);
    let items = all(t.translate_stream(req(1)), Instant::now()).await;
    assert_eq!(texts(&items), "Offline");
}

#[tokio::test(start_paused = true)]
async fn an_error_after_the_first_token_is_not_papered_over() {
    let p = Fake::new("primary", 20, 20, &["Partial ", "line"]).failing(Fail::AfterFirst);
    let f = Fake::new("tier0", 10, 10, &["Offline"]);
    let t = FallbackTranslator::new(p, f.clone(), DEADLINE);
    let items = all(t.translate_stream(req(1)), Instant::now()).await;
    assert_eq!(texts(&items), "Partial ");
    assert!(matches!(
        items.last().unwrap().1,
        Err(TranslateError::Network(_))
    ));
    assert_eq!(f.calls(), 0, "tier 0 never replaces text already shown");
}

#[tokio::test(start_paused = true)]
async fn both_failing_is_an_error() {
    let p = Fake::new("primary", 20, 20, &["x"]).failing(Fail::BeforeFirst);
    let f = Fake::new("tier0", 10, 10, &["y"]).failing(Fail::BeforeFirst);
    let t = FallbackTranslator::new(p, f, DEADLINE);
    let items = all(t.translate_stream(req(1)), Instant::now()).await;
    assert_eq!(items.len(), 1);
    let e = items[0].1.clone().unwrap_err().to_string();
    assert!(
        e.contains("primary broke") && e.contains("tier0 broke"),
        "{e}"
    );
}

#[tokio::test(start_paused = true)]
async fn superseding_a_fallback_line_cancels_both_sides() {
    let (p, f) = (
        Fake::new("primary", 2000, 20, &["LLM"]),
        Fake::new("tier0", 1000, 10, &["Tier"]),
    );
    let t = LatestOnly::new(FallbackTranslator::new(p.clone(), f.clone(), DEADLINE));
    let mut s1 = t.translate_stream(req(1));
    let gate = t.gate().clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        gate.advance(Generation(2));
    });
    assert_eq!(
        s1.next().await.unwrap(),
        Err(TranslateError::Superseded {
            generation: 1,
            by: 2
        })
    );
    assert_eq!((p.dropped(), f.dropped()), (1, 1));
}
