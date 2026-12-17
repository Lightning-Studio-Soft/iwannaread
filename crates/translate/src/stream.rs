//! The streaming driver shared by the SSE backends: send, parse events, clean
//! the text, and finish with a [`Completion`]. Lazy: nothing is sent until the
//! stream is first polled, and dropping the stream drops the connection.

use std::collections::VecDeque;
use std::time::Instant;

use futures::StreamExt;
use futures::stream::BoxStream;
use serde_json::{Value, json};
use tracing::Instrument;

use crate::clean::StreamCleaner;
use crate::http::{self, RequestSpec};
use crate::{Completion, Delta, DeltaStream, FormatIssue, Timing, TranslateError, Usage};

/// What one SSE event meant.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct StreamUpdate {
    /// Answer text (never thinking text).
    pub text: Option<String>,
    /// Thinking or reasoning output started or continued.
    pub thinking: bool,
    /// The stream reported an error.
    pub error: Option<String>,
    /// The stream is complete.
    pub done: bool,
}

/// Parser state carried across events.
#[derive(Debug)]
pub(crate) struct ParseState {
    /// Usage as reported (merged across events).
    pub usage: Value,
    /// Backend-specific extras (llama.cpp `timings`).
    pub timings: Value,
    pub stop_reason: Option<String>,
}

impl Default for ParseState {
    fn default() -> Self {
        Self {
            usage: json!({}),
            timings: Value::Null,
            stop_reason: None,
        }
    }
}

pub(crate) type EventParser = fn(&str, &mut ParseState) -> StreamUpdate;
pub(crate) type UsageMapper = fn(&ParseState) -> Usage;

/// One streaming call.
pub(crate) struct SseCall {
    pub client: http::Client,
    pub spec: RequestSpec,
    pub parse: EventParser,
    pub usage: UsageMapper,
    pub translator: String,
    pub cleaner: StreamCleaner,
    pub generation: u64,
}

struct State {
    client: http::Client,
    spec: RequestSpec,
    parse: EventParser,
    usage: UsageMapper,
    translator: String,
    cleaner: Option<StreamCleaner>,
    body: Option<BoxStream<'static, reqwest::Result<Vec<u8>>>>,
    parser: crate::sse::Parser,
    ps: ParseState,
    queue: VecDeque<Result<Delta, TranslateError>>,
    finished: bool,
    t0: Instant,
    timing: Timing,
    first_thinking: bool,
    span: tracing::Span,
}

impl State {
    fn ms(&self) -> f64 {
        self.t0.elapsed().as_secs_f64() * 1e3
    }
}

pub(crate) fn sse_stream(call: SseCall) -> DeltaStream {
    let span = tracing::info_span!(
        iwr_core::spans::TRANSLATE,
        translator = %call.translator,
        generation = call.generation,
        ttft_ms = tracing::field::Empty,
        first_thinking_ms = tracing::field::Empty,
        total_ms = tracing::field::Empty,
    );
    let state = State {
        client: call.client,
        spec: call.spec,
        parse: call.parse,
        usage: call.usage,
        translator: call.translator,
        cleaner: Some(call.cleaner),
        body: None,
        parser: crate::sse::Parser::new(),
        ps: ParseState::default(),
        queue: VecDeque::new(),
        finished: false,
        t0: Instant::now(),
        timing: Timing::default(),
        first_thinking: false,
        span,
    };
    Box::pin(futures::stream::unfold(state, |mut st| async move {
        let span = st.span.clone();
        let item = next(&mut st).instrument(span).await?;
        Some((item, st))
    }))
}

async fn next(st: &mut State) -> Option<Result<Delta, TranslateError>> {
    loop {
        if let Some(item) = st.queue.pop_front() {
            return Some(item);
        }
        if st.finished {
            return None;
        }
        let Some(body) = st.body.as_mut() else {
            st.t0 = Instant::now();
            match http::send(&st.client, &st.spec).await {
                Ok((resp, _)) if resp.status().is_success() => {
                    st.timing.ttfb_ms = Some(st.ms());
                    st.body = Some(resp.bytes_stream().map(|r| r.map(|b| b.to_vec())).boxed());
                }
                Ok((resp, _)) => {
                    st.finished = true;
                    return Some(Err(http::status_error(resp).await));
                }
                Err(e) => {
                    st.finished = true;
                    return Some(Err(e));
                }
            }
            continue;
        };
        match body.next().await {
            Some(Ok(chunk)) => {
                for ev in st.parser.push(&chunk) {
                    let up = (st.parse)(&ev.data, &mut st.ps);
                    if up.thinking && !st.first_thinking {
                        st.first_thinking = true;
                        st.span.record("first_thinking_ms", st.ms());
                    }
                    if let Some(t) = up.text {
                        if st.timing.first_raw_text_ms.is_none() {
                            st.timing.first_raw_text_ms = Some(st.ms());
                        }
                        let shown = st.cleaner.as_mut().map(|c| c.push(&t)).unwrap_or_default();
                        if !shown.is_empty() {
                            if st.timing.first_shown_ms.is_none() {
                                let ms = st.ms();
                                st.timing.first_shown_ms = Some(ms);
                                st.span.record("ttft_ms", ms);
                            }
                            st.queue.push_back(Ok(Delta::Text(shown)));
                        }
                    }
                    if let Some(e) = up.error {
                        st.finished = true;
                        st.queue.push_back(Err(TranslateError::Provider(e)));
                        break;
                    }
                    if up.done {
                        finish(st);
                        break;
                    }
                }
            }
            Some(Err(e)) => {
                st.finished = true;
                st.queue.push_back(Err(TranslateError::Network(format!(
                    "reading stream: {}",
                    http::error_chain(&e)
                ))));
            }
            None => {
                st.finished = true;
                st.queue.push_back(Err(TranslateError::Network(
                    "stream ended without a completion event".into(),
                )));
            }
        }
    }
}

fn finish(st: &mut State) {
    st.finished = true;
    let Some(cleaner) = st.cleaner.take() else {
        return;
    };
    if st.ps.stop_reason.as_deref() == Some("refusal") {
        st.queue.push_back(Err(TranslateError::Provider(
            "the model declined to translate this line (refusal)".into(),
        )));
        return;
    }
    let (rest, mut outcome) = cleaner.finish();
    // Stopped at the output limit: the text may end mid-sentence. Shown, but
    // marked, so it is never remembered nor kept in the prompt history.
    if let Some(reason) = st.ps.stop_reason.as_deref().filter(|r| is_truncation(r)) {
        tracing::warn!(stop_reason = reason, translator = %st.translator,
            "the answer stopped at the output limit");
        outcome.issues.push(FormatIssue::Truncated {
            stop_reason: reason.to_owned(),
        });
    }
    let ms = st.ms();
    if !rest.is_empty() {
        st.timing.first_shown_ms.get_or_insert(ms);
        st.queue.push_back(Ok(Delta::Text(rest)));
    }
    st.timing.total_ms = Some(ms);
    st.span.record("total_ms", ms);
    st.queue.push_back(Ok(Delta::Done(Box::new(Completion {
        text: outcome.text,
        raw: outcome.raw,
        issues: outcome.issues,
        translator: st.translator.clone(),
        usage: Some((st.usage)(&st.ps)),
        fallback: None,
        timing: st.timing,
    }))));
}

/// A stop reason that means the model ran out of output room: Anthropic's
/// `max_tokens` (and `model_context_window_exceeded`), the OpenAI-compatible
/// `length` (OpenRouter, llama.cpp).
fn is_truncation(stop_reason: &str) -> bool {
    matches!(
        stop_reason,
        "max_tokens" | "length" | "model_context_window_exceeded"
    )
}

/// Merge the fields of `from` into the object `into`.
pub(crate) fn merge(into: &mut Value, from: &Value) {
    if let (Some(dst), Some(src)) = (into.as_object_mut(), from.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    } else if from.is_object() {
        *into = from.clone();
    }
}
