//! Translation behind one streaming trait.
//!
//! Tiers (design report, "Translation: five tiers behind one streaming trait"):
//! bundled offline MT (tier 0, [`opus_mt`]), local LLMs via llama.cpp and any
//! other OpenAI-compatible server ([`OpenAiCompatTranslator`]), bring-your-own-key
//! MT ([`DeepLTranslator`]) and bring-your-own-key LLMs ([`AnthropicTranslator`],
//! Claude Haiku 5.5 by default). All of them stream append-only [`Delta`]s, so the
//! overlay can show the first words as soon as they exist.
//!
//! The pieces fit together like this:
//!
//! * [`context::ContextEngine`] builds the four prompt blocks (A static system
//!   prompt, B glossary, C scene summary, D recent turns) in a cache-friendly,
//!   append-only order and records finished lines.
//! * A backend renders a [`Context`] into its wire format and streams the answer
//!   through [`clean::StreamCleaner`], which strips speaker labels and wrapping
//!   quotes before any text reaches the caller (or block D).
//! * [`cancel::GenerationGate`] ends streams whose generation was superseded, so
//!   stale deltas never reach the caller.
//! * [`FallbackTranslator`] switches to tier 0 only when the primary produces no
//!   first token within a deadline, or fails before it.
//! * [`TranslationSession`] ties an engine, a translator and a gate together:
//!   it prepares each line's context, records completed lines and refreshes the
//!   scene summary in the background.
//!
//! API keys are always passed in by the caller ([`ApiKey`]); this crate never
//! reads key files or environment variables, and never logs a key.

use std::pin::Pin;
use std::sync::Arc;

use futures::Stream;
use futures::future::BoxFuture;
use iwr_core::{Generation, Language, NotYetImplemented, Segment};

pub mod anthropic;
pub mod cancel;
pub mod clean;
pub mod context;
pub mod deepl;
pub mod fallback;
mod http;
pub mod openai;
#[cfg(all(feature = "opus-mt", target_os = "linux"))]
pub mod opus_mt;
pub mod prompt;
pub mod session;
pub mod sse;
mod stream;

pub use anthropic::{AnthropicConfig, AnthropicTranslator};
pub use cancel::{GenerationGate, LatestOnly};
pub use clean::FormatIssue;
pub use context::{ContextConfig, ContextEngine, GlossaryEntry, Turn};
pub use deepl::{DeepLConfig, DeepLTranslator};
pub use fallback::FallbackTranslator;
pub use http::ApiKey;
pub use openai::{
    OPENROUTER_GEMINI_FLASH_LITE, OPENROUTER_HAIKU, OpenAiCompatConfig, OpenAiCompatTranslator,
};
pub use session::TranslationSession;

/// Everything a backend needs besides the line itself: the four context blocks.
///
/// [`context::ContextEngine::prepare`] fills this in. Hand-built requests may
/// leave it at `Default`, which means "the default system prompt and no context".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Context {
    /// Block A, the static system prompt. Empty means [`context::SYSTEM_PROMPT`].
    pub system: String,
    /// Block B: glossary entries in the cached prefix, in the order they were added.
    pub glossary: Vec<GlossaryEntry>,
    /// Block C: the running scene summary.
    pub scene_summary: Option<String>,
    /// Block D: recent completed turns, oldest first.
    pub turns: Vec<Turn>,
    /// Glossary entries that first appear in this line and are not in block B
    /// yet. They are injected into this line's user turn, which keeps the cached
    /// prefix untouched; the engine moves them into block B at the next rebase.
    pub new_terms: Vec<GlossaryEntry>,
    /// Names the model has already echoed as a speaker label for this line's
    /// speaker (the engine learns them when it strips one). Not sent to the
    /// model; the answer cleaner waits for them while streaming.
    pub speaker_labels: Vec<String>,
    /// Every glossary entry that occurs in this line (text or speaker),
    /// whether or not it is in block B yet. Not sent to a model: translators
    /// without a prompt (OPUS-MT) use it to keep names right.
    pub line_terms: Vec<GlossaryEntry>,
}

impl Context {
    /// Block A as sent: [`Context::system`], or the default prompt when empty.
    pub fn system_prompt(&self) -> &str {
        if self.system.is_empty() {
            context::SYSTEM_PROMPT
        } else {
            &self.system
        }
    }

    /// This context with block A filled in for `target` when it is empty
    /// (a hand-built request): the default prompt for that language, never
    /// the English one for another language. A context from the engine
    /// already carries its prompt and is borrowed unchanged.
    pub fn for_target(&self, target: &Language) -> std::borrow::Cow<'_, Context> {
        if self.system.is_empty() {
            let mut c = self.clone();
            c.system = prompt::system_prompt_for(target, context::HonorificPolicy::default());
            std::borrow::Cow::Owned(c)
        } else {
            std::borrow::Cow::Borrowed(self)
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TranslationRequest {
    pub generation: Generation,
    /// The line: text plus the name-box speaker, if any.
    pub segment: Segment,
    pub source: Option<Language>,
    pub target: Language,
    pub context: Context,
}

impl TranslationRequest {
    /// A request with no context (system prompt default, no glossary, no turns).
    pub fn new(generation: Generation, segment: Segment) -> Self {
        Self {
            generation,
            segment,
            source: Some(Language::new("ja")),
            target: Language::new("en"),
            context: Context::default(),
        }
    }
}

/// One step of a streamed translation.
#[derive(Debug, Clone, PartialEq)]
pub enum Delta {
    /// Append this text to what has been shown so far. Never rewrites earlier text.
    Text(String),
    /// The translation is complete. Always the last item of a successful stream.
    Done(Box<Completion>),
}

/// The outcome of a finished translation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Completion {
    /// The cleaned text: exactly the concatenation of the stream's `Delta::Text`s.
    pub text: String,
    /// The model's raw output before cleaning.
    pub raw: String,
    /// Format problems the validator found (empty when the answer is clean).
    pub issues: Vec<FormatIssue>,
    /// The [`Translator::id`] that produced the text.
    pub translator: String,
    /// Token usage and cache statistics, when the backend reports them.
    pub usage: Option<Usage>,
    /// Why a fallback translator answered instead of the primary (`None` when
    /// the primary answered). Set by [`FallbackTranslator`].
    pub fallback: Option<String>,
    /// Where the time went, measured from the moment the request was sent.
    pub timing: Timing,
}

/// Request timings in milliseconds, from sending the request (after the body
/// is built). `None` when the step did not happen or the backend cannot see it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Timing {
    /// Response headers received (HTTP backends).
    pub ttfb_ms: Option<f64>,
    /// First answer text from the model, before cleaning.
    pub first_raw_text_ms: Option<f64>,
    /// First text shown to the caller (after the cleaner's decision): the
    /// time to first token that the overlay sees.
    pub first_shown_ms: Option<f64>,
    /// The completion was ready.
    pub total_ms: Option<f64>,
}

impl Completion {
    /// The text to keep in block D: the displayed text, unless the model wrote
    /// meta-commentary on its first line and corrected itself on a later one.
    pub fn history_text(&self) -> &str {
        clean::history_text(self)
    }

    /// The model stopped at its output limit: the answer may be cut off
    /// ([`FormatIssue::Truncated`]).
    pub fn truncated(&self) -> bool {
        self.issues
            .iter()
            .any(|i| matches!(i, FormatIssue::Truncated { .. }))
    }
}

/// Token accounting as reported by the provider.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Usage {
    /// Uncached input tokens (Anthropic `input_tokens`; OpenAI-compatible
    /// `prompt_tokens` minus cached tokens).
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    /// Prompt tokens read from the provider's prompt cache.
    pub cache_read_tokens: Option<u64>,
    /// Prompt tokens written to the provider's prompt cache.
    pub cache_write_tokens: Option<u64>,
    /// Cost in US dollars, when the provider reports it (OpenRouter does).
    pub cost_usd: Option<f64>,
    /// The provider's usage object, verbatim.
    pub raw: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum TranslateError {
    #[error(transparent)]
    NotYetImplemented(#[from] NotYetImplemented),
    #[error("missing credentials for {0}")]
    MissingCredentials(&'static str),
    /// The provider answered with an error (HTTP status or an error event).
    #[error("provider error: {0}")]
    Provider(String),
    /// The request never got a response: DNS, connect, TLS or a dropped stream.
    #[error("network error: {0}")]
    Network(String),
    /// The provider answered with something this crate cannot parse.
    #[error("invalid response: {0}")]
    InvalidResponse(String),
    /// A newer generation started; this stream ended before showing stale text.
    #[error("generation {generation} superseded by {by}")]
    Superseded { generation: u64, by: u64 },
    /// The local model failed to load or run.
    #[error("local model error: {0}")]
    Model(String),
}

/// How good an engine's translations are, lowest first: the translation
/// memory never serves an answer from a lower tier than the engine in use,
/// so switching from OPUS-MT to a model re-asks what OPUS-MT answered, and
/// the model's answer replaces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tier {
    /// Local stand-ins: OPUS-MT, and the echo translator.
    StandIn,
    /// Sentence-level machine translation without context: DeepL.
    MachineTranslation,
    /// Language models with the conversation as context (Anthropic,
    /// OpenRouter, llama.cpp, any OpenAI-compatible server), and any
    /// translator this crate does not know.
    Llm,
}

impl Tier {
    /// The tier of the engine with this [`Translator::id`] (also what the
    /// translation memory stores as an entry's provider). A
    /// [`FallbackTranslator`] id ranks as its primary.
    pub fn of(translator_id: &str) -> Self {
        let id = translator_id
            .split_once("+fallback:")
            .map_or(translator_id, |(primary, _)| primary)
            .trim();
        match id {
            "opus-mt" | "echo" => Self::StandIn,
            "deepl" => Self::MachineTranslation,
            _ => Self::Llm,
        }
    }
}

pub type DeltaStream = Pin<Box<dyn Stream<Item = Result<Delta, TranslateError>> + Send>>;

pub trait Translator: Send + Sync {
    /// Short, stable id, e.g. `claude-haiku-5-5`, `deepl`, `opus-mt`.
    fn id(&self) -> &str;

    /// Translate one line. The stream yields `Delta::Text`s and ends with one
    /// `Delta::Done`, or with an `Err`. Dropping the stream cancels the request.
    fn translate_stream(&self, request: TranslationRequest) -> DeltaStream;

    /// Write the provider's prompt cache for this context's stable prefix
    /// (blocks A to C), so the next real request reads it. Backends without a
    /// prompt cache return `Ok(None)` without doing anything.
    fn prewarm(
        &self,
        context: &Context,
    ) -> BoxFuture<'static, Result<Option<Usage>, TranslateError>> {
        let _ = context;
        Box::pin(futures::future::ready(Ok(None)))
    }
}

impl<T: Translator + ?Sized> Translator for Arc<T> {
    fn id(&self) -> &str {
        (**self).id()
    }

    fn translate_stream(&self, request: TranslationRequest) -> DeltaStream {
        (**self).translate_stream(request)
    }

    fn prewarm(
        &self,
        context: &Context,
    ) -> BoxFuture<'static, Result<Option<Usage>, TranslateError>> {
        (**self).prewarm(context)
    }
}

impl<T: Translator + ?Sized> Translator for Box<T> {
    fn id(&self) -> &str {
        (**self).id()
    }

    fn translate_stream(&self, request: TranslationRequest) -> DeltaStream {
        (**self).translate_stream(request)
    }

    fn prewarm(
        &self,
        context: &Context,
    ) -> BoxFuture<'static, Result<Option<Usage>, TranslateError>> {
        (**self).prewarm(context)
    }
}

/// Writes the block C scene summary from recent lines (a cheap background call).
pub trait Summarizer: Send + Sync {
    fn summarize(
        &self,
        request: context::SummaryRequest,
    ) -> BoxFuture<'static, Result<String, TranslateError>>;
}

impl<T: Summarizer + ?Sized> Summarizer for Arc<T> {
    fn summarize(
        &self,
        request: context::SummaryRequest,
    ) -> BoxFuture<'static, Result<String, TranslateError>> {
        (**self).summarize(request)
    }
}

/// Test double: returns the source text wrapped in brackets, one word per delta.
#[derive(Debug, Default)]
pub struct EchoTranslator;

impl Translator for EchoTranslator {
    fn id(&self) -> &str {
        "echo"
    }

    fn translate_stream(&self, request: TranslationRequest) -> DeltaStream {
        let mut parts: Vec<Result<Delta, TranslateError>> = request
            .segment
            .text
            .split_inclusive(' ')
            .map(|w| Ok(Delta::Text(w.to_owned())))
            .collect();
        parts.insert(0, Ok(Delta::Text("[".into())));
        parts.push(Ok(Delta::Text("]".into())));
        let text = format!("[{}]", request.segment.text);
        parts.push(Ok(Delta::Done(Box::new(Completion {
            raw: text.clone(),
            text,
            translator: "echo".into(),
            ..Completion::default()
        }))));
        // Test knob: answer as slowly as a model does (Claude: ~0.6–1 s), so
        // replays show what happens while answers are on their way.
        let delay = std::env::var("IWR_ECHO_DELAY_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        if delay == 0 {
            return Box::pin(futures::stream::iter(parts));
        }
        use futures::StreamExt;
        Box::pin(
            futures::stream::once(tokio::time::sleep(std::time::Duration::from_millis(delay)))
                .flat_map(move |()| futures::stream::iter(std::mem::take(&mut parts))),
        )
    }
}

/// Whether `text` has kana or kanji, i.e. something to translate from
/// Japanese. A katakana middle dot between Latin words ("OP・Night Owls") is
/// punctuation, not Japanese. Text without any is shown as read: OPUS-MT
/// invents sentences for it, and Claude answered English menu labels with
/// requests for "the Japanese line" (docs/phase2/fedora.md).
pub fn has_japanese(text: &str) -> bool {
    text.chars().any(|c| c != '・' && clean::is_cjk(c))
}

/// Collect a stream into its completion. Used by tests and batch evaluation.
/// A stream that ends without `Delta::Done` yields the text collected so far.
pub async fn collect(mut stream: DeltaStream) -> Result<Completion, TranslateError> {
    use futures::StreamExt;
    let mut out = String::new();
    while let Some(delta) = stream.next().await {
        match delta? {
            Delta::Text(t) => out.push_str(&t),
            Delta::Done(c) => return Ok(*c),
        }
    }
    Ok(Completion {
        raw: out.clone(),
        text: out,
        ..Completion::default()
    })
}

/// Collect a stream into the final text.
pub async fn collect_text(stream: DeltaStream) -> Result<String, TranslateError> {
    collect(stream).await.map(|c| c.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stand_ins_rank_below_machine_translation_below_models() {
        assert_eq!(Tier::of("opus-mt"), Tier::StandIn);
        assert_eq!(Tier::of("echo"), Tier::StandIn);
        assert_eq!(Tier::of("deepl"), Tier::MachineTranslation);
        assert_eq!(Tier::of("claude-haiku-5-5"), Tier::Llm);
        assert_eq!(Tier::of("google/gemma-4-12b-it"), Tier::Llm);
        assert_eq!(Tier::of("claude-haiku-5-5+fallback:opus-mt"), Tier::Llm);
        assert_eq!(Tier::of("opus-mt+fallback:echo"), Tier::StandIn);
        assert!(Tier::StandIn < Tier::MachineTranslation && Tier::MachineTranslation < Tier::Llm);
    }

    #[test]
    fn echo_streams_append_only_deltas() {
        let request = TranslationRequest {
            generation: Generation(1),
            segment: Segment::new("hello there world"),
            source: Some(Language::new("en")),
            target: Language::new("en"),
            context: Context::default(),
        };
        let text =
            futures::executor::block_on(collect_text(EchoTranslator.translate_stream(request)))
                .unwrap();
        assert_eq!(text, "[hello there world]");
    }

    #[test]
    fn default_context_uses_default_system_prompt() {
        assert_eq!(Context::default().system_prompt(), context::SYSTEM_PROMPT);
        let c = Context {
            system: "custom".into(),
            ..Context::default()
        };
        assert_eq!(c.system_prompt(), "custom");
    }
}
