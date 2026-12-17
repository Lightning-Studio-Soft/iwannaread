//! Tier 0 as a timeout fallback, never as a draft.
//!
//! Design rule (report, "Text updates must be stable, not clever"): "do not
//! flash a Tier 0 draft that the LLM then overwrites. Use Tier 0 only as a
//! timeout fallback." So [`FallbackTranslator`] commits to exactly one source
//! per line:
//!
//! 1. It starts the primary and waits up to `deadline` for its first text.
//!    First text in time: the primary is forwarded and tier 0 never runs.
//! 2. The primary fails (or finishes empty) before any text: tier 0 runs.
//! 3. The deadline passes: tier 0 starts and the two race. Whichever produces
//!    text first wins and the other is dropped (cancelled). The primary keeps
//!    its chance until tier 0 has something to show.
//!
//! Once a source has shown text, the other can never add to or replace it. An
//! error after the first text is passed on as an error.

use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use futures::future::BoxFuture;

use crate::{
    Completion, Context, Delta, DeltaStream, TranslateError, TranslationRequest, Translator, Usage,
};

pub struct FallbackTranslator {
    primary: Arc<dyn Translator>,
    tier0: Arc<dyn Translator>,
    deadline: Duration,
    id: String,
}

impl std::fmt::Debug for FallbackTranslator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FallbackTranslator")
            .field("id", &self.id)
            .field("deadline", &self.deadline)
            .finish_non_exhaustive()
    }
}

impl FallbackTranslator {
    /// Use `tier0` only when `primary` shows no text within `deadline`, or
    /// fails before its first text.
    pub fn new(
        primary: impl Translator + 'static,
        tier0: impl Translator + 'static,
        deadline: Duration,
    ) -> Self {
        let id = format!("{}+fallback:{}", primary.id(), tier0.id());
        Self {
            primary: Arc::new(primary),
            tier0: Arc::new(tier0),
            deadline,
            id,
        }
    }

    pub fn deadline(&self) -> Duration {
        self.deadline
    }
}

type Item = Result<Delta, TranslateError>;

enum Phase {
    /// Waiting for the primary's first text, until the deadline.
    WaitPrimary {
        primary: DeltaStream,
        /// Created on first poll (a timer needs the runtime).
        sleep: Option<std::pin::Pin<Box<tokio::time::Sleep>>>,
    },
    /// Past the deadline: first text from either side wins.
    Race {
        primary: DeltaStream,
        tier0: DeltaStream,
        reason: String,
    },
    /// Only tier 0 is left (the primary failed first).
    Tier0Only {
        tier0: DeltaStream,
        reason: String,
    },
    /// Only the primary is left (tier 0 failed during the race).
    PrimaryOnly {
        primary: DeltaStream,
        tier0_error: TranslateError,
    },
    /// Committed: pass everything through, tagging the completion if needed.
    Forward {
        stream: DeltaStream,
        fallback: Option<String>,
    },
    Finished,
}

/// What one side's next item means before anything was shown.
enum First {
    Text(String),
    /// Completed with text but no `Text` delta before it.
    DoneWithText(Box<Completion>),
    /// Failed, ended, or completed empty.
    Failed(TranslateError),
}

fn classify(item: Option<Item>) -> First {
    match item {
        Some(Ok(Delta::Text(t))) => First::Text(t),
        Some(Ok(Delta::Done(c))) if !c.text.trim().is_empty() => First::DoneWithText(c),
        Some(Ok(Delta::Done(_))) => {
            First::Failed(TranslateError::Provider("empty translation".into()))
        }
        Some(Err(e)) => First::Failed(e),
        None => First::Failed(TranslateError::Network(
            "stream ended without a completion".into(),
        )),
    }
}

/// Commit to `stream` after its first item `first` (text, or a completion
/// whose text is shown first so that `Text`s always add up to the completion).
fn commit(
    first: First,
    stream: DeltaStream,
    fallback: Option<String>,
) -> Result<(Item, Phase), TranslateError> {
    match first {
        First::Text(t) => Ok((Ok(Delta::Text(t)), Phase::Forward { stream, fallback })),
        First::DoneWithText(c) => {
            let text = c.text.clone();
            let rest: DeltaStream = Box::pin(futures::stream::iter([Ok(Delta::Done(c))]));
            Ok((
                Ok(Delta::Text(text)),
                Phase::Forward {
                    stream: rest,
                    fallback,
                },
            ))
        }
        First::Failed(e) => Err(e),
    }
}

fn tag(item: Item, fallback: &Option<String>) -> Item {
    match (item, fallback) {
        (Ok(Delta::Done(mut c)), Some(reason)) => {
            c.fallback = Some(reason.clone());
            Ok(Delta::Done(c))
        }
        (item, _) => item,
    }
}

struct State {
    phase: Phase,
    request: Option<TranslationRequest>,
    tier0: Arc<dyn Translator>,
    deadline: Duration,
    deadline_ms: u128,
}

impl State {
    fn start_tier0(&mut self) -> DeltaStream {
        match self.request.take() {
            Some(r) => self.tier0.translate_stream(r),
            None => Box::pin(futures::stream::empty()),
        }
    }

    async fn next(&mut self) -> Option<Item> {
        loop {
            match std::mem::replace(&mut self.phase, Phase::Finished) {
                Phase::Finished => return None,
                Phase::Forward {
                    mut stream,
                    fallback,
                } => {
                    let item = stream.next().await?;
                    let done = matches!(item, Ok(Delta::Done(_)) | Err(_));
                    let item = tag(item, &fallback);
                    if !done {
                        self.phase = Phase::Forward { stream, fallback };
                    }
                    return Some(item);
                }
                Phase::WaitPrimary { mut primary, sleep } => {
                    let mut sleep =
                        sleep.unwrap_or_else(|| Box::pin(tokio::time::sleep(self.deadline)));
                    tokio::select! {
                        biased;
                        item = primary.next() => match commit(classify(item), primary, None) {
                            Ok((item, phase)) => {
                                self.phase = phase;
                                return Some(item);
                            }
                            Err(e) => {
                                tracing::warn!(error = %e, "primary failed before its first token; using tier 0");
                                let tier0 = self.start_tier0();
                                self.phase = Phase::Tier0Only { tier0, reason: format!("primary failed: {e}") };
                            }
                        },
                        _ = sleep.as_mut() => {
                            let ms = self.deadline_ms;
                            tracing::debug!(deadline_ms = ms, "no first token from the primary yet; starting tier 0");
                            let tier0 = self.start_tier0();
                            self.phase = Phase::Race { primary, tier0, reason: format!("no first token within {ms} ms") };
                        }
                    }
                }
                Phase::Race {
                    mut primary,
                    mut tier0,
                    reason,
                } => {
                    tokio::select! {
                        biased;
                        item = primary.next() => match commit(classify(item), primary, None) {
                            Ok((item, phase)) => {
                                self.phase = phase;
                                return Some(item);
                            }
                            Err(e) => {
                                self.phase = Phase::Tier0Only { tier0, reason: format!("{reason}; then primary failed: {e}") };
                            }
                        },
                        item = tier0.next() => match commit(classify(item), tier0, Some(reason)) {
                            Ok((item, phase)) => {
                                self.phase = phase;
                                return Some(item);
                            }
                            Err(e) => {
                                self.phase = Phase::PrimaryOnly { primary, tier0_error: e };
                            }
                        }
                    }
                }
                Phase::Tier0Only { mut tier0, reason } => {
                    let first = classify(tier0.next().await);
                    return match commit(first, tier0, Some(reason.clone())) {
                        Ok((item, phase)) => {
                            self.phase = phase;
                            Some(item)
                        }
                        Err(e) => Some(Err(TranslateError::Provider(format!(
                            "{reason}; tier 0 failed too: {e}"
                        )))),
                    };
                }
                Phase::PrimaryOnly {
                    mut primary,
                    tier0_error,
                } => {
                    let first = classify(primary.next().await);
                    return match commit(first, primary, None) {
                        Ok((item, phase)) => {
                            self.phase = phase;
                            Some(item)
                        }
                        Err(e) => Some(Err(TranslateError::Provider(format!(
                            "primary failed: {e}; tier 0 failed: {tier0_error}"
                        )))),
                    };
                }
            }
        }
    }
}

impl Translator for FallbackTranslator {
    fn id(&self) -> &str {
        &self.id
    }

    fn translate_stream(&self, request: TranslationRequest) -> DeltaStream {
        let primary = self.primary.translate_stream(request.clone());
        let state = State {
            phase: Phase::WaitPrimary {
                primary,
                sleep: None,
            },
            request: Some(request),
            tier0: self.tier0.clone(),
            deadline: self.deadline,
            deadline_ms: self.deadline.as_millis(),
        };
        Box::pin(futures::stream::unfold(state, |mut st| async move {
            let item = st.next().await?;
            Some((item, st))
        }))
    }

    fn prewarm(
        &self,
        context: &Context,
    ) -> BoxFuture<'static, Result<Option<Usage>, TranslateError>> {
        self.primary.prewarm(context)
    }
}
