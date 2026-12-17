//! One reading session: a context engine, a translator, a generation gate and
//! an optional summarizer.
//!
//! [`TranslationSession::translate`] prepares the line's context, cancels older
//! in-flight lines, streams the translation and, when the stream completes,
//! records the cleaned line in block D. When enough lines have passed it starts
//! a background summary call (needs a Tokio runtime) whose result replaces
//! block C at the next rebase.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures::StreamExt;
use futures::future::BoxFuture;
use iwr_core::{Generation, Language, Segment};

use crate::cancel::GenerationGate;
use crate::context::ContextEngine;
use crate::{
    Delta, DeltaStream, Summarizer, TranslateError, TranslationRequest, Translator, Usage,
};

#[derive(Clone)]
pub struct TranslationSession {
    translator: Arc<dyn Translator>,
    /// The translator a fallback stands in for, when `translator` is one:
    /// [`retry_primary`](Self::retry_primary) asks it alone.
    primary: Option<Arc<dyn Translator>>,
    summarizer: Option<Arc<dyn Summarizer>>,
    engine: Arc<Mutex<ContextEngine>>,
    gate: GenerationGate,
    source: Option<Language>,
    target: Language,
}

impl std::fmt::Debug for TranslationSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TranslationSession")
            .field("translator", &self.translator.id())
            .field("gate", &self.gate.latest())
            .finish_non_exhaustive()
    }
}

impl TranslationSession {
    /// Japanese to English with `translator` and `engine`.
    pub fn new(translator: impl Translator + 'static, engine: ContextEngine) -> Self {
        Self {
            translator: Arc::new(translator),
            primary: None,
            summarizer: None,
            engine: Arc::new(Mutex::new(engine)),
            gate: GenerationGate::new(),
            source: Some(Language::new("ja")),
            target: Language::new("en"),
        }
    }

    /// Refresh block C with `summarizer` every `summary_every` lines.
    pub fn with_summarizer(mut self, summarizer: impl Summarizer + 'static) -> Self {
        self.summarizer = Some(Arc::new(summarizer));
        self
    }

    /// `translator` is a fallback for `primary`: retries of a stand-in answer
    /// go to `primary` alone.
    pub fn with_primary(mut self, primary: Arc<dyn Translator>) -> Self {
        self.primary = Some(primary);
        self
    }

    /// Share a gate with the code that bumps generations on new text.
    pub fn with_gate(mut self, gate: GenerationGate) -> Self {
        self.gate = gate;
        self
    }

    pub fn with_languages(mut self, source: Option<Language>, target: Language) -> Self {
        self.source = source;
        // Block A names the language the model answers in.
        self.engine().set_target(target.clone());
        self.target = target;
        self
    }

    pub fn gate(&self) -> &GenerationGate {
        &self.gate
    }

    pub fn translator(&self) -> &dyn Translator {
        self.translator.as_ref()
    }

    /// Lock the engine (to add glossary entries, read stats or block D).
    pub fn engine(&self) -> MutexGuard<'_, ContextEngine> {
        lock(&self.engine)
    }

    /// Start a scene (block D cleared, block C set) and pre-warm the cache.
    pub async fn begin_scene(
        &self,
        summary: Option<String>,
    ) -> Result<Option<Usage>, TranslateError> {
        self.start_scene(summary).await
    }

    /// [`begin_scene`](Self::begin_scene) in two steps: the scene starts now,
    /// and the returned future is only the pre-warm request, which the caller
    /// may run on its own task while lines are translated (a pre-warm on a
    /// slow network takes up to a minute).
    pub fn start_scene(
        &self,
        summary: Option<String>,
    ) -> BoxFuture<'static, Result<Option<Usage>, TranslateError>> {
        let ctx = {
            let mut e = self.engine();
            e.begin_scene(summary);
            e.prewarm_context()
        };
        self.translator.prewarm(&ctx)
    }

    /// The engine whose answers count: the primary when the translator is a
    /// fallback for one, else the translator.
    pub fn primary(&self) -> &Arc<dyn Translator> {
        self.primary.as_ref().unwrap_or(&self.translator)
    }

    /// Translate one line. Older lines still streaming end with
    /// `Err(Superseded)`; this line is recorded in block D when it completes.
    pub fn translate(&self, generation: Generation, segment: Segment) -> DeltaStream {
        if !self.gate.advance(generation) {
            let err = TranslateError::Superseded {
                generation: generation.0,
                by: self.gate.latest().0,
            };
            return Box::pin(futures::stream::iter([Err(err)]));
        }
        let stream = self.request(&self.translator, generation, segment);
        self.gate.guard(generation, stream)
    }

    /// Translate one block of a screen: like [`translate`](Self::translate),
    /// but no newer generation cuts it off. A screen's blocks stay on screen
    /// across reads, so a newer read that still shows the block must not end
    /// its answer (a menu read every second never got some labels
    /// translated, and asked again for the rest; the real-card PC).
    pub fn translate_block(&self, generation: Generation, segment: Segment) -> DeltaStream {
        self.request(&self.translator, generation, segment)
    }

    /// Ask the primary alone again for a block a fallback answered (it
    /// failed, or was slow): no stand-in races it this time. Without a
    /// primary, the translator.
    pub fn retry_primary(&self, generation: Generation, segment: Segment) -> DeltaStream {
        let t = self.primary.as_ref().unwrap_or(&self.translator);
        self.request(t, generation, segment)
    }

    fn request(
        &self,
        translator: &Arc<dyn Translator>,
        generation: Generation,
        segment: Segment,
    ) -> DeltaStream {
        let context = self.engine().prepare(&segment);
        let request = TranslationRequest {
            generation,
            segment: segment.clone(),
            source: self.source.clone(),
            target: self.target.clone(),
            context: context.clone(),
        };
        let inner = translator.translate_stream(request);
        let engine = self.engine.clone();
        let summarizer = self.summarizer.clone();
        Box::pin(inner.map(move |item| {
            if let Ok(Delta::Done(c)) = &item {
                let summary = {
                    let mut e = lock(&engine);
                    e.record(&segment, &context, c);
                    summarizer
                        .as_ref()
                        .and_then(|s| e.take_summary_request().map(|r| (s.clone(), r)))
                };
                if let Some((s, req)) = summary {
                    spawn_summary(engine.clone(), s, req);
                }
            }
            item
        }))
    }
}

fn lock(m: &Mutex<ContextEngine>) -> MutexGuard<'_, ContextEngine> {
    // The engine holds no invariants a panic elsewhere could break halfway.
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn spawn_summary(
    engine: Arc<Mutex<ContextEngine>>,
    s: Arc<dyn Summarizer>,
    req: crate::context::SummaryRequest,
) {
    let Ok(rt) = tokio::runtime::Handle::try_current() else {
        tracing::warn!("no Tokio runtime; skipping the scene-summary refresh");
        lock(&engine).summary_failed();
        return;
    };
    rt.spawn(async move {
        match s.summarize(req).await {
            Ok(text) => {
                tracing::debug!(
                    words = text.split_whitespace().count(),
                    "scene summary refreshed"
                );
                lock(&engine).apply_summary(text);
            }
            Err(e) => {
                tracing::warn!(error = %e, "scene-summary refresh failed");
                lock(&engine).summary_failed();
            }
        }
    });
}
