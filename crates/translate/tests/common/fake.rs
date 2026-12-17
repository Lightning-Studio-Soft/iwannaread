//! A scriptable fake translator: a delay before the first word, a delay per
//! word, optional failures, and counters for calls and dropped streams.

#![allow(dead_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use iwr_translate::{
    Completion, Delta, DeltaStream, TranslateError, TranslationRequest, Translator,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fail {
    Never,
    /// Error instead of the first word.
    BeforeFirst,
    /// Error after the first word.
    AfterFirst,
    /// Finish with no text at all.
    Empty,
}

#[derive(Clone)]
pub struct Fake {
    pub id: &'static str,
    pub first: Duration,
    pub step: Duration,
    pub words: Vec<&'static str>,
    pub fail: Fail,
    pub calls: Arc<AtomicUsize>,
    pub dropped: Arc<AtomicUsize>,
    pub requests: Arc<std::sync::Mutex<Vec<TranslationRequest>>>,
}

impl Fake {
    pub fn new(id: &'static str, first_ms: u64, step_ms: u64, words: &[&'static str]) -> Self {
        Self {
            id,
            first: Duration::from_millis(first_ms),
            step: Duration::from_millis(step_ms),
            words: words.to_vec(),
            fail: Fail::Never,
            calls: Arc::default(),
            dropped: Arc::default(),
            requests: Arc::default(),
        }
    }

    pub fn failing(mut self, fail: Fail) -> Self {
        self.fail = fail;
        self
    }

    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    pub fn dropped(&self) -> usize {
        self.dropped.load(Ordering::SeqCst)
    }

    pub fn text(&self) -> String {
        self.words.concat()
    }
}

/// Counts drops of the stream state it lives in.
struct DropGuard(Arc<AtomicUsize>);

impl Drop for DropGuard {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl Translator for Fake {
    fn id(&self) -> &str {
        self.id
    }

    fn translate_stream(&self, request: TranslationRequest) -> DeltaStream {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.requests.lock().unwrap().push(request);
        let me = self.clone();
        let guard = DropGuard(self.dropped.clone());
        Box::pin(futures::stream::unfold(
            (0usize, false, guard),
            move |(i, done, guard)| {
                let me = me.clone();
                async move {
                    if done {
                        return None;
                    }
                    let delay = if i == 0 { me.first } else { me.step };
                    tokio::time::sleep(delay).await;
                    match me.fail {
                        Fail::BeforeFirst if i == 0 => {
                            return Some((
                                Err(TranslateError::Provider(format!("{} broke", me.id))),
                                (i, true, guard),
                            ));
                        }
                        Fail::AfterFirst if i == 1 => {
                            return Some((
                                Err(TranslateError::Network(format!("{} dropped", me.id))),
                                (i, true, guard),
                            ));
                        }
                        Fail::Empty => {
                            let c = Completion {
                                translator: me.id.into(),
                                ..Completion::default()
                            };
                            return Some((Ok(Delta::Done(Box::new(c))), (i, true, guard)));
                        }
                        _ => {}
                    }
                    if i < me.words.len() {
                        Some((
                            Ok(Delta::Text(me.words[i].to_string())),
                            (i + 1, false, guard),
                        ))
                    } else {
                        let c = Completion {
                            text: me.text(),
                            raw: me.text(),
                            translator: me.id.into(),
                            ..Completion::default()
                        };
                        Some((Ok(Delta::Done(Box::new(c))), (i, true, guard)))
                    }
                }
            },
        ))
    }
}
