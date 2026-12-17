//! Generation-ID cancellation: a newer [`Generation`] cancels in-flight streams.
//!
//! Every new piece of on-screen text gets a new generation
//! ([`iwr_core::GenerationCounter::bump`]). A [`GenerationGate`] remembers the
//! newest generation seen; [`GenerationGate::guard`] wraps a stream so that the
//! moment a newer generation exists, the stream yields one
//! `Err(TranslateError::Superseded)` and ends. The inner stream is dropped at
//! that point, which closes its HTTP connection (or stops the local decoder).
//!
//! The check happens inside `poll_next`, immediately before an item is handed
//! out, and cancellation wins when both are ready, so a consumer that bumps the
//! gate and then polls an older stream can never receive one of its deltas.
//! A consumer that forwards deltas to another task should still compare the
//! generation at the display (`GenerationCounter::is_current`).

use std::sync::Arc;

use futures::StreamExt;
use iwr_core::Generation;
use tokio::sync::watch;

use crate::{Context, DeltaStream, TranslateError, TranslationRequest, Translator, Usage};

/// The newest generation seen, with change notification.
#[derive(Clone, Debug)]
pub struct GenerationGate {
    tx: Arc<watch::Sender<Generation>>,
}

impl Default for GenerationGate {
    fn default() -> Self {
        Self::new()
    }
}

impl GenerationGate {
    pub fn new() -> Self {
        Self {
            tx: Arc::new(watch::Sender::new(Generation(0))),
        }
    }

    /// Record `generation` (generations only move forward). Returns whether it
    /// is the newest one, i.e. whether its result may still be shown.
    pub fn advance(&self, generation: Generation) -> bool {
        self.tx.send_if_modified(|g| {
            if generation > *g {
                *g = generation;
                true
            } else {
                false
            }
        });
        self.is_current(generation)
    }

    pub fn latest(&self) -> Generation {
        *self.tx.borrow()
    }

    pub fn is_current(&self, generation: Generation) -> bool {
        self.latest() <= generation
    }

    /// End `stream` as soon as a generation newer than `generation` exists.
    /// Items are only handed out while `generation` is still the newest.
    pub fn guard(&self, generation: Generation, stream: DeltaStream) -> DeltaStream {
        let rx = self.tx.subscribe();
        let state = Some((stream, rx));
        Box::pin(futures::stream::unfold(state, move |state| async move {
            let (mut inner, mut rx) = state?;
            let newer = |rx: &watch::Receiver<Generation>| {
                let latest = *rx.borrow();
                (latest > generation).then_some(latest)
            };
            let superseded = |by: Generation| {
                Err(TranslateError::Superseded {
                    generation: generation.0,
                    by: by.0,
                })
            };
            if let Some(by) = newer(&rx) {
                return Some((superseded(by), None));
            }
            enum Event<T> {
                Newer(Generation),
                /// Every gate handle is gone: nothing can supersede this stream.
                GateClosed,
                Item(Option<T>),
            }
            let event = tokio::select! {
                biased;
                changed = rx.wait_for(|g| *g > generation) => match changed {
                    Ok(g) => Event::Newer(*g),
                    Err(_) => Event::GateClosed,
                },
                item = inner.next() => Event::Item(item),
            };
            let item = match event {
                Event::Newer(by) => return Some((superseded(by), None)),
                Event::GateClosed => inner.next().await,
                Event::Item(item) => item,
            };
            // Re-check: the gate may have moved while the item was produced.
            if let Some(by) = newer(&rx) {
                return Some((superseded(by), None));
            }
            Some((item?, Some((inner, rx))))
        }))
    }
}

/// A translator wrapper that cancels its older in-flight streams: each request
/// advances the gate to its generation, and every stream is guarded by it.
/// A request whose generation is already stale yields `Superseded` at once
/// without contacting the backend.
#[derive(Debug, Clone)]
pub struct LatestOnly<T> {
    inner: T,
    gate: GenerationGate,
}

impl<T: Translator> LatestOnly<T> {
    pub fn new(inner: T) -> Self {
        Self::with_gate(inner, GenerationGate::new())
    }

    /// Share a gate, e.g. with the code that bumps generations on new text.
    pub fn with_gate(inner: T, gate: GenerationGate) -> Self {
        Self { inner, gate }
    }

    pub fn gate(&self) -> &GenerationGate {
        &self.gate
    }

    pub fn inner(&self) -> &T {
        &self.inner
    }
}

impl<T: Translator> Translator for LatestOnly<T> {
    fn id(&self) -> &str {
        self.inner.id()
    }

    fn translate_stream(&self, request: TranslationRequest) -> DeltaStream {
        let g = request.generation;
        if !self.gate.advance(g) {
            let err = TranslateError::Superseded {
                generation: g.0,
                by: self.gate.latest().0,
            };
            return Box::pin(futures::stream::iter([Err(err)]));
        }
        self.gate.guard(g, self.inner.translate_stream(request))
    }

    fn prewarm(
        &self,
        context: &Context,
    ) -> futures::future::BoxFuture<'static, Result<Option<Usage>, TranslateError>> {
        self.inner.prewarm(context)
    }
}
