//! TranslationSession: context preparation, recording, supersede, background
//! summary refresh and the per-scene pre-warm, with fake translators.

// Test helpers outside #[test] functions unwrap freely, like the tests themselves.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::fake::Fake;
use futures::StreamExt;
use futures::future::BoxFuture;
use iwr_core::{Generation, Segment};
use iwr_translate::context::{ContextConfig, ContextEngine, SummaryRequest};
use iwr_translate::{
    Completion, Context, Delta, DeltaStream, GlossaryEntry, Summarizer, TranslateError,
    TranslationRequest, TranslationSession, Translator, Usage, collect,
};

fn seg(speaker: Option<&str>, text: &str) -> Segment {
    let mut s = Segment::new(text);
    s.speaker = speaker.map(str::to_string);
    s
}

/// Answers with a fixed raw text (no cleaning of its own) and records requests
/// and pre-warms.
#[derive(Clone, Default)]
struct Scripted {
    answer: String,
    requests: Arc<Mutex<Vec<TranslationRequest>>>,
    prewarms: Arc<Mutex<Vec<Context>>>,
}

impl Translator for Scripted {
    fn id(&self) -> &str {
        "scripted"
    }

    fn translate_stream(&self, request: TranslationRequest) -> DeltaStream {
        self.requests.lock().unwrap().push(request);
        let c = Completion {
            text: self.answer.clone(),
            raw: self.answer.clone(),
            translator: "scripted".into(),
            ..Completion::default()
        };
        Box::pin(futures::stream::iter([
            Ok(Delta::Text(self.answer.clone())),
            Ok(Delta::Done(Box::new(c))),
        ]))
    }

    fn prewarm(
        &self,
        context: &Context,
    ) -> BoxFuture<'static, Result<Option<Usage>, TranslateError>> {
        self.prewarms.lock().unwrap().push(context.clone());
        Box::pin(async { Ok(None) })
    }
}

#[derive(Clone, Default)]
struct FakeSummarizer {
    calls: Arc<Mutex<Vec<SummaryRequest>>>,
}

impl Summarizer for FakeSummarizer {
    fn summarize(
        &self,
        request: SummaryRequest,
    ) -> BoxFuture<'static, Result<String, TranslateError>> {
        let n = request.lines.len();
        self.calls.lock().unwrap().push(request);
        Box::pin(async move { Ok(format!("Summary of {n} lines.")) })
    }
}

fn engine(max: usize, keep: usize, every: usize) -> ContextEngine {
    let mut e = ContextEngine::new(ContextConfig {
        max_turns: max,
        keep_turns: keep,
        summary_every: every,
        ..ContextConfig::default()
    });
    e.add_glossary([GlossaryEntry::new("美緒", "Mio", "friend")]);
    e
}

#[tokio::test]
async fn lines_are_recorded_cleaned_and_the_scene_is_prewarmed() {
    // A translator that echoes the speaker, as Haiku did in S3, and does not
    // clean: block D must still be clean.
    let t = Scripted {
        answer: "Mio: \"Hey.\"".into(),
        ..Scripted::default()
    };
    let session = TranslationSession::new(t.clone(), engine(20, 10, 50));
    session.begin_scene(Some("Rooftop.".into())).await.unwrap();
    let w = t.prewarms.lock().unwrap()[0].clone();
    assert!(w.turns.is_empty() && w.scene_summary.as_deref() == Some("Rooftop."));

    for g in 1..=3 {
        let c = collect(session.translate(Generation(g), seg(Some("美緒"), "ねえ。")))
            .await
            .unwrap();
        assert_eq!(c.translator, "scripted");
    }
    let reqs = t.requests.lock().unwrap();
    assert_eq!(reqs[2].context.turns.len(), 2);
    for turn in &reqs[2].context.turns {
        assert_eq!(turn.assistant, "Hey.", "block D holds cleaned text");
    }
    assert_eq!(
        reqs[0].context.new_terms.len(),
        1,
        "美緒 introduced on the first line"
    );
    assert!(reqs[1].context.new_terms.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_superseded_line_is_not_recorded() {
    let fake = Fake::new("slow", 100, 100, &["one ", "two"]);
    let session = TranslationSession::new(fake.clone(), engine(20, 10, 50));
    let mut s1 = session.translate(Generation(1), seg(None, "一。"));
    assert!(matches!(s1.next().await, Some(Ok(Delta::Text(_)))));
    let s2 = session.translate(Generation(2), seg(None, "二。"));
    assert!(matches!(
        s1.next().await,
        Some(Err(TranslateError::Superseded { .. }))
    ));
    collect(s2).await.unwrap();
    let e = session.engine();
    let sources: Vec<&str> = e.turns().iter().map(|t| t.source.as_str()).collect();
    assert_eq!(sources, ["二。"]);
}

#[tokio::test]
async fn the_summary_refreshes_in_the_background_and_lands_at_a_rebase() {
    let t = Scripted {
        answer: "Hi.".into(),
        ..Scripted::default()
    };
    let s = FakeSummarizer::default();
    let session = TranslationSession::new(t.clone(), engine(4, 2, 3)).with_summarizer(s.clone());
    session.begin_scene(Some("Start.".into())).await.unwrap();
    for g in 1..=3 {
        collect(session.translate(Generation(g), seg(None, &format!("{g}。"))))
            .await
            .unwrap();
    }
    // The summary call runs on a spawned task.
    for _ in 0..50 {
        if session.engine().stats().summaries_applied == 0 && !s.calls.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(s.calls.lock().unwrap().len(), 1);
    assert_eq!(s.calls.lock().unwrap()[0].lines.len(), 3);
    assert_eq!(
        s.calls.lock().unwrap()[0].previous.as_deref(),
        Some("Start.")
    );
    tokio::time::sleep(Duration::from_millis(20)).await;
    // Line 4 still sees the old summary; line 5 comes after the rebase (4 turns).
    collect(session.translate(Generation(4), seg(None, "4。")))
        .await
        .unwrap();
    collect(session.translate(Generation(5), seg(None, "5。")))
        .await
        .unwrap();
    let reqs = t.requests.lock().unwrap();
    assert_eq!(reqs[3].context.scene_summary.as_deref(), Some("Start."));
    assert_eq!(
        reqs[4].context.scene_summary.as_deref(),
        Some("Summary of 3 lines.")
    );
    assert_eq!(reqs[4].context.turns.len(), 2, "batch drop to keep_turns");
}
