//! Tier 0 offline fallback: OPUS-MT ja→en (Helsinki-NLP, Marian transformer)
//! on ONNX Runtime, greedy decoding with a KV cache.
//!
//! Model files: the transformers.js ONNX export `Xenova/opus-mt-ja-en` at
//! commit `1a906cfaaf7c8f4193f67f5885c082aa6dbd9d16` (`onnx/encoder_model*.onnx`,
//! `onnx/decoder_model_merged*.onnx`, `source.spm`, `vocab.json`,
//! `config.json`). Licence: the weights are Helsinki-NLP's `opus-mt-ja-en`,
//! released under CC-BY 4.0 by the OPUS-MT project (the Hugging Face card says
//! Apache-2.0); both allow redistribution with attribution, and nothing is
//! non-commercial. See `docs/phase1/translate.md`.
//!
//! The merged decoder has two branches selected by `use_cache_branch`: the
//! first step runs without a cache (empty `past_key_values`) and returns the
//! cross-attention keys and values, which every later step reuses together
//! with the growing self-attention cache.

mod spm;

use std::borrow::Cow;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use ort::session::builder::GraphOptimizationLevel;
use ort::session::{Session, SessionInputValue};
use ort::value::{DynValue, Tensor};
use serde_json::{Value, json};

pub use spm::SpmTokenizer;

use crate::clean::{CleanContext, StreamCleaner};
use crate::{
    Completion, Delta, DeltaStream, Timing, TranslateError, TranslationRequest, Translator, Usage,
};

/// Which weights to load. Measured with 4 threads pinned to 4 cores
/// (docs/phase1/translate.md): chrF2 on the 300-line eval set, per-line time
/// on its first 50 lines at load average ≈5, peak RSS.
///
/// | | chrF2 | per line p50 / p95 | peak RSS |
/// |---|---|---|---|
/// | `Int8` | 34.74 | 102 / 194 ms | 562 MB |
/// | `Fp32` | 35.46 | 60 / 112 ms | 1,087 MB (865 MB without prepacking) |
///
/// The fallback stays loaded, so the default is the smaller one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Precision {
    /// `encoder_model.onnx` + `decoder_model_merged.onnx` (428 MB on disk).
    Fp32,
    /// `*_quantized.onnx`, dynamic int8 (109 MB on disk).
    #[default]
    Int8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OpusMtConfig {
    pub precision: Precision,
    /// ONNX Runtime intra-op threads. AGENTS.md: 4 or fewer, spinning off.
    pub intra_threads: usize,
    /// Hard cap on generated tokens per line.
    pub max_new_tokens: usize,
    /// Break greedy repetition loops ("No, no, no, …" for 150 tokens): once a
    /// period of 1 to 4 tokens has repeated 5 times, the token that would
    /// repeat it once more is banned for that step, so decoding moves on
    /// (laughter such as "Ha ha ha ha ha!" keeps its ending); the output is
    /// also capped at `3 × input + 16` tokens. Off reproduces plain greedy
    /// decoding (used for the PyTorch parity check).
    pub loop_guard: bool,
    /// ONNX Runtime weight prepacking: faster MatMuls for more memory (fp32:
    /// 1,087 MB with, 865 MB without; int8: no difference).
    pub prepacking: bool,
}

impl Default for OpusMtConfig {
    fn default() -> Self {
        Self {
            precision: Precision::Int8,
            intra_threads: 4,
            max_new_tokens: 256,
            loop_guard: true,
            prepacking: true,
        }
    }
}

/// The shortest period (1 to 4 tokens) that `ids` ends with, repeated `times`
/// times in a row, if any.
fn loop_period(ids: &[i64], times: usize) -> Option<usize> {
    (1..=4).find(|&p| {
        let n = p * times;
        ids.len() >= n && {
            let tail = &ids[ids.len() - n..];
            tail.chunks(p).all(|c| c == &tail[..p])
        }
    })
}

/// Repetitions of a period that trigger the loop guard.
const LOOP_REPEATS: usize = 5;

/// Timings and sizes of one translation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OpusMtStats {
    pub input_tokens: usize,
    pub output_tokens: usize,
    pub encode_ms: f64,
    /// From the start of the call to the first output piece.
    pub first_token_ms: Option<f64>,
    pub total_ms: f64,
    /// The generated ids, without the start token and `</s>`.
    pub output_ids: Vec<i64>,
    /// Decoding steps where the loop guard banned a repeating token.
    pub loop_breaks: usize,
}

struct Sessions {
    encoder: Session,
    decoder: Session,
}

/// The loaded model. Translations are serialised (one decoder at a time).
pub struct OpusMt {
    tokenizer: SpmTokenizer,
    sessions: Mutex<Sessions>,
    layers: usize,
    heads: usize,
    head_dim: usize,
    decoder_start: i64,
    eos: i64,
    banned: Vec<i64>,
    max_new_tokens: usize,
    loop_guard: bool,
    files: Vec<PathBuf>,
}

impl std::fmt::Debug for OpusMt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpusMt")
            .field("files", &self.files)
            .field("layers", &self.layers)
            .finish_non_exhaustive()
    }
}

fn model_err(what: impl std::fmt::Display) -> TranslateError {
    TranslateError::Model(what.to_string())
}

fn read(path: &Path) -> Result<Vec<u8>, TranslateError> {
    std::fs::read(path).map_err(|e| model_err(format!("{}: {e}", path.display())))
}

fn session(path: &Path, threads: usize, prepacking: bool) -> Result<Session, TranslateError> {
    let ctx = |e: &dyn std::fmt::Display| model_err(format!("{}: {e}", path.display()));
    Session::builder()
        .map_err(|e| ctx(&e))?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(|e| ctx(&e))?
        .with_intra_threads(threads.max(1))
        .map_err(|e| ctx(&e))?
        .with_intra_op_spinning(false)
        .map_err(|e| ctx(&e))?
        .with_prepacking(prepacking)
        .map_err(|e| ctx(&e))?
        .commit_from_file(path)
        .map_err(|e| ctx(&e))
}

impl OpusMt {
    /// Load from a model directory laid out like the Hugging Face repo.
    pub fn load(dir: &Path, cfg: &OpusMtConfig) -> Result<Self, TranslateError> {
        let (enc, dec) = match cfg.precision {
            Precision::Fp32 => ("onnx/encoder_model.onnx", "onnx/decoder_model_merged.onnx"),
            Precision::Int8 => (
                "onnx/encoder_model_quantized.onnx",
                "onnx/decoder_model_merged_quantized.onnx",
            ),
        };
        let config: Value = serde_json::from_slice(&read(&dir.join("config.json"))?)
            .map_err(|e| model_err(format!("config.json: {e}")))?;
        let num = |k: &str| {
            config[k]
                .as_i64()
                .ok_or_else(|| model_err(format!("config.json has no {k}")))
        };
        let d_model = num("d_model")?;
        let heads = num("decoder_attention_heads")?;
        let layers = num("decoder_layers")?;
        let vocab = std::fs::read_to_string(dir.join("vocab.json"))
            .map_err(|e| model_err(format!("vocab.json: {e}")))?;
        let tokenizer = SpmTokenizer::new(&read(&dir.join("source.spm"))?, &vocab)?;
        let mut banned: Vec<i64> = config["bad_words_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|w| {
                w.as_array()
                    .filter(|a| a.len() == 1)
                    .and_then(|a| a[0].as_i64())
            })
            .collect();
        if !banned.contains(&tokenizer.pad_id) {
            banned.push(tokenizer.pad_id);
        }
        let (enc, dec) = (dir.join(enc), dir.join(dec));
        let sessions = Sessions {
            encoder: session(&enc, cfg.intra_threads, cfg.prepacking)?,
            decoder: session(&dec, cfg.intra_threads, cfg.prepacking)?,
        };
        let has = |name: &str| sessions.decoder.inputs().iter().any(|i| i.name() == name);
        if !has("use_cache_branch") || !has("past_key_values.0.decoder.key") {
            return Err(model_err(format!(
                "{} is not a merged decoder with a KV cache",
                dec.display()
            )));
        }
        let to_usize =
            |v: i64| usize::try_from(v).map_err(|_| model_err("bad config.json dimensions"));
        Ok(Self {
            decoder_start: num("decoder_start_token_id")?,
            eos: num("eos_token_id")?,
            heads: to_usize(heads)?,
            head_dim: to_usize(d_model / heads.max(1))?,
            layers: to_usize(layers)?,
            banned,
            max_new_tokens: cfg.max_new_tokens,
            loop_guard: cfg.loop_guard,
            tokenizer,
            sessions: Mutex::new(sessions),
            files: vec![enc, dec],
        })
    }

    pub fn tokenizer(&self) -> &SpmTokenizer {
        &self.tokenizer
    }

    /// Translate `text`, calling `on_piece` with each output piece as it is
    /// decoded. Stops early when `on_piece` returns false.
    pub fn translate_with(
        &self,
        text: &str,
        on_piece: &mut dyn FnMut(&str) -> bool,
    ) -> Result<OpusMtStats, TranslateError> {
        let t0 = Instant::now();
        let ids = self.tokenizer.encode(text);
        let n = ids.len();
        let mut stats = OpusMtStats {
            input_tokens: n,
            ..OpusMtStats::default()
        };
        let mut guard = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        let Sessions { encoder, decoder } = &mut *guard;

        let shape = [1usize, n];
        let input_ids = Tensor::from_array((shape, ids.clone())).map_err(model_err)?;
        let mask = Tensor::from_array((shape, vec![1i64; n])).map_err(model_err)?;
        let hidden: DynValue = {
            let mut out = encoder
                .run(ort::inputs!["input_ids" => input_ids, "attention_mask" => &mask])
                .map_err(model_err)?;
            out.remove("last_hidden_state")
                .ok_or_else(|| model_err("encoder has no last_hidden_state output"))?
        };
        stats.encode_ms = t0.elapsed().as_secs_f64() * 1e3;

        let empty = || -> Result<DynValue, TranslateError> {
            Ok(
                Tensor::from_array(([1usize, self.heads, 0, self.head_dim], Vec::<f32>::new()))
                    .map_err(model_err)?
                    .into_dyn(),
            )
        };
        let kinds = [
            "decoder.key",
            "decoder.value",
            "encoder.key",
            "encoder.value",
        ];
        // past[layer * 4 + kind]
        let mut past: Vec<DynValue> = Vec::with_capacity(self.layers * 4);
        for _ in 0..self.layers * 4 {
            past.push(empty()?);
        }
        let mut token = self.decoder_start;
        let mut out_ids: Vec<i64> = Vec::new();
        let max_new = if self.loop_guard {
            self.max_new_tokens.min(3 * n + 16)
        } else {
            self.max_new_tokens
        };
        for step in 0..max_new {
            let use_cache = step > 0;
            let mut inputs: Vec<(Cow<'_, str>, SessionInputValue<'_>)> =
                Vec::with_capacity(4 + past.len());
            inputs.push((
                "input_ids".into(),
                Tensor::from_array(([1usize, 1], vec![token]))
                    .map_err(model_err)?
                    .into(),
            ));
            inputs.push(("encoder_attention_mask".into(), (&mask).into()));
            inputs.push(("encoder_hidden_states".into(), (&hidden).into()));
            inputs.push((
                "use_cache_branch".into(),
                Tensor::from_array(([1usize], vec![use_cache]))
                    .map_err(model_err)?
                    .into(),
            ));
            for l in 0..self.layers {
                for (k, kind) in kinds.iter().enumerate() {
                    inputs.push((
                        format!("past_key_values.{l}.{kind}").into(),
                        (&past[l * 4 + k]).into(),
                    ));
                }
            }
            let mut out = decoder.run(inputs).map_err(model_err)?;
            let next = {
                let logits = out
                    .get("logits")
                    .ok_or_else(|| model_err("decoder has no logits output"))?;
                let (_, data) = logits.try_extract_tensor::<f32>().map_err(model_err)?;
                // A greedy loop: ban the token that would repeat the cycle again.
                let looping = self
                    .loop_guard
                    .then(|| loop_period(&out_ids, LOOP_REPEATS))
                    .flatten();
                // [1, 1, vocab]: one decoder position per step.
                match looping {
                    Some(p) => {
                        stats.loop_breaks += 1;
                        let mut banned = self.banned.clone();
                        banned.push(out_ids[out_ids.len() - p]);
                        argmax(data, &banned)
                    }
                    None => argmax(data, &self.banned),
                }
            };
            // Keep the self-attention cache from every step, the cross-attention
            // cache from the first (later steps pass it through unchanged).
            let mut fresh = Vec::with_capacity(past.len());
            for l in 0..self.layers {
                for (k, kind) in kinds.iter().enumerate() {
                    let name = format!("present.{l}.{kind}");
                    let v = out
                        .remove(&name)
                        .ok_or_else(|| model_err(format!("decoder has no {name} output")))?;
                    fresh.push((l * 4 + k, v));
                }
            }
            drop(out);
            for (i, v) in fresh {
                let is_encoder = i % 4 >= 2;
                if !is_encoder || step == 0 {
                    past[i] = v;
                }
            }
            if next == self.eos {
                break;
            }
            out_ids.push(next);
            token = next;
            let piece = self.tokenizer.piece_text(next);
            let piece = if out_ids.len() == 1 {
                piece.trim_start().to_string()
            } else {
                piece
            };
            stats
                .first_token_ms
                .get_or_insert(t0.elapsed().as_secs_f64() * 1e3);
            if !on_piece(&piece) {
                break;
            }
        }
        stats.output_tokens = out_ids.len();
        stats.output_ids = out_ids;
        stats.total_ms = t0.elapsed().as_secs_f64() * 1e3;
        Ok(stats)
    }

    /// Translate `text` to a string.
    pub fn translate(&self, text: &str) -> Result<(String, OpusMtStats), TranslateError> {
        let mut s = String::new();
        let stats = self.translate_with(text, &mut |p| {
            s.push_str(p);
            true
        })?;
        Ok((s.trim().to_string(), stats))
    }
}

/// Index of the best logit, skipping banned ids.
fn argmax(row: &[f32], banned: &[i64]) -> i64 {
    let mut best = (f32::NEG_INFINITY, 0usize);
    for (i, &v) in row.iter().enumerate() {
        if v > best.0 && !banned.contains(&(i as i64)) {
            best = (v, i);
        }
    }
    best.1 as i64
}

/// Tier 0 as a [`Translator`]: decoding runs on Tokio's blocking pool and
/// streams pieces as they are decoded. Dropping the stream stops the decoder
/// after its current step. Context is ignored (OPUS-MT translates the line alone).
#[derive(Clone, Debug)]
pub struct OpusMtTranslator {
    model: Arc<OpusMt>,
}

impl OpusMtTranslator {
    pub fn new(model: Arc<OpusMt>) -> Self {
        Self { model }
    }

    pub fn load(dir: &Path, cfg: &OpusMtConfig) -> Result<Self, TranslateError> {
        Ok(Self::new(Arc::new(OpusMt::load(dir, cfg)?)))
    }

    pub fn model(&self) -> &Arc<OpusMt> {
        &self.model
    }
}

enum Msg {
    Piece(String),
    Done(Result<OpusMtStats, TranslateError>),
}

struct StreamState {
    model: Arc<OpusMt>,
    text: Option<String>,
    rx: Option<tokio::sync::mpsc::Receiver<Msg>>,
    cleaner: Option<StreamCleaner>,
    names: NameFixer,
    queue: VecDeque<Result<Delta, TranslateError>>,
    finished: bool,
    t0: Instant,
    first_shown_ms: Option<f64>,
    /// `translate` (iwr_core::spans), open for the stream's life: from the
    /// request to the last word or a cancel, as the online engines' span.
    _span: tracing::Span,
}

impl StreamState {
    async fn next(&mut self) -> Option<Result<Delta, TranslateError>> {
        loop {
            if let Some(item) = self.queue.pop_front() {
                return Some(item);
            }
            if self.finished {
                return None;
            }
            let Some(rx) = self.rx.as_mut() else {
                let Ok(rt) = tokio::runtime::Handle::try_current() else {
                    self.finished = true;
                    return Some(Err(model_err("OPUS-MT needs a Tokio runtime")));
                };
                self.t0 = Instant::now();
                let (tx, rx) = tokio::sync::mpsc::channel(64);
                let model = self.model.clone();
                let text = self.text.take().unwrap_or_default();
                rt.spawn_blocking(move || {
                    let res = model.translate_with(&text, &mut |p| {
                        tx.blocking_send(Msg::Piece(p.to_string())).is_ok()
                    });
                    // The receiver may be gone (stream dropped); nothing to report then.
                    let _ = tx.blocking_send(Msg::Done(res));
                });
                self.rx = Some(rx);
                continue;
            };
            match rx.recv().await {
                Some(Msg::Piece(p)) => {
                    let cleaned = self
                        .cleaner
                        .as_mut()
                        .map(|c| c.push(&p))
                        .unwrap_or_default();
                    let shown = self.names.push(&cleaned);
                    if !shown.is_empty() {
                        self.first_shown_ms
                            .get_or_insert(self.t0.elapsed().as_secs_f64() * 1e3);
                        return Some(Ok(Delta::Text(shown)));
                    }
                }
                Some(Msg::Done(Ok(stats))) => {
                    self.finished = true;
                    let cleaner = self.cleaner.take()?;
                    let (rest, outcome) = cleaner.finish();
                    let rest = self.names.push(&rest) + &self.names.finish();
                    if !rest.is_empty() {
                        self.queue.push_back(Ok(Delta::Text(rest)));
                    }
                    self.queue.push_back(Ok(Delta::Done(Box::new(Completion {
                        text: self.names.fix(&outcome.text),
                        raw: outcome.raw,
                        issues: outcome.issues,
                        translator: "opus-mt".into(),
                        usage: Some(Usage {
                            input_tokens: Some(stats.input_tokens as u64),
                            output_tokens: Some(stats.output_tokens as u64),
                            raw: json!({
                                "encode_ms": stats.encode_ms,
                                "first_token_ms": stats.first_token_ms,
                                "total_ms": stats.total_ms,
                            }),
                            ..Usage::default()
                        }),
                        fallback: None,
                        timing: Timing {
                            ttfb_ms: None,
                            first_raw_text_ms: stats.first_token_ms,
                            first_shown_ms: self.first_shown_ms.or(Some(stats.total_ms)),
                            total_ms: Some(stats.total_ms),
                        },
                    }))));
                }
                Some(Msg::Done(Err(e))) => {
                    self.finished = true;
                    return Some(Err(e));
                }
                None => {
                    self.finished = true;
                    return Some(Err(model_err("OPUS-MT decoder stopped unexpectedly")));
                }
            }
        }
    }
}

impl Translator for OpusMtTranslator {
    fn id(&self) -> &str {
        "opus-mt"
    }

    fn translate_stream(&self, request: TranslationRequest) -> DeltaStream {
        if let Some(stream) = as_is(&request.segment.text) {
            return stream;
        }
        let text = with_glossary_names(&request.segment.text, &request.context);
        let names = NameFixer::new(&request.context);
        let state = StreamState {
            names,
            model: self.model.clone(),
            cleaner: Some(StreamCleaner::new(CleanContext::plain(
                &request.segment.text,
            ))),
            text: Some(text),
            rx: None,
            queue: VecDeque::new(),
            finished: false,
            t0: Instant::now(),
            first_shown_ms: None,
            _span: tracing::info_span!(iwr_core::spans::TRANSLATE, translator = "opus-mt"),
        };
        Box::pin(futures::stream::unfold(state, |mut st| async move {
            let item = st.next().await?;
            Some((item, st))
        }))
    }
}

/// Text with no kana or kanji, shown as it is. The ja→en model invents text
/// for anything else: on a rhythm game's menus "OP· Night Owls!!!" came back
/// as "I'm gonna go to the hospital!".
fn as_is(source: &str) -> Option<DeltaStream> {
    if crate::has_japanese(source) {
        return None;
    }
    let text = source.to_owned();
    let mut items: Vec<Result<Delta, TranslateError>> = Vec::new();
    if !text.is_empty() {
        items.push(Ok(Delta::Text(text.clone())));
    }
    items.push(Ok(Delta::Done(Box::new(Completion {
        raw: text.clone(),
        text,
        translator: "opus-mt".into(),
        timing: Timing {
            first_shown_ms: Some(0.0),
            total_ms: Some(0.0),
            ..Timing::default()
        },
        ..Completion::default()
    }))));
    Some(Box::pin(futures::stream::iter(items)))
}

/// Corrects near misses of glossary names in OPUS-MT's output, one whole
/// word at a time: the model copies a substituted name but sometimes drops
/// or doubles a letter ("Kirishima" → "Kirishma"). Only the word being written
/// is held back, so streamed text is never taken back. A word is corrected
/// when it starts with the name's letter and is at most one edit per five
/// letters away; names under five letters only match exactly.
struct NameFixer {
    names: Vec<String>,
    pending: String,
}

impl NameFixer {
    fn new(context: &crate::Context) -> Self {
        let mut names: Vec<String> = context
            .line_terms
            .iter()
            .chain(&context.glossary)
            .chain(&context.new_terms)
            .flat_map(|e| {
                e.target
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .filter(|w| w.chars().count() >= 5 && w.chars().all(char::is_alphabetic))
            .collect();
        names.sort();
        names.dedup();
        Self {
            names,
            pending: String::new(),
        }
    }

    /// Text up to the last finished word, corrected.
    fn push(&mut self, s: &str) -> String {
        if self.names.is_empty() {
            return s.to_owned();
        }
        self.pending.push_str(s);
        match self.pending.rfind(|c: char| !c.is_alphabetic()) {
            Some(i) => {
                let end = i + self.pending[i..].chars().next().map_or(1, char::len_utf8);
                let done: String = self.pending.drain(..end).collect();
                self.fix(&done)
            }
            None => String::new(),
        }
    }

    fn finish(&mut self) -> String {
        let rest = std::mem::take(&mut self.pending);
        self.fix(&rest)
    }

    /// Every alphabetic word of `text` checked against the names.
    fn fix(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut word = String::new();
        for c in text.chars().chain(std::iter::once('\0')) {
            if c.is_alphabetic() {
                word.push(c);
                continue;
            }
            if !word.is_empty() {
                out.push_str(self.name_for(&word).unwrap_or(&word));
                word.clear();
            }
            if c != '\0' {
                out.push(c);
            }
        }
        out
    }

    fn name_for(&self, word: &str) -> Option<&str> {
        let w: Vec<char> = word.to_lowercase().chars().collect();
        self.names.iter().map(String::as_str).find(|name| {
            let n: Vec<char> = name.to_lowercase().chars().collect();
            w != n && w.first() == n.first() && edit_distance(&w, &n) <= (n.len() / 5).max(1)
        })
    }
}

fn edit_distance(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j] + usize::from(ca != cb))
                .min(prev[j + 1] + 1)
                .min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// The line with every glossary term in it replaced by its translation,
/// longest term first. OPUS-MT has no prompt to follow a glossary, but it
/// carries a Latin-script name in a Japanese sentence through unchanged:
/// 「一葉、行くぞ」 becomes 「Kazuha、行くぞ」 → "Kazuha, let's go".
fn with_glossary_names(text: &str, context: &crate::Context) -> String {
    let mut terms: Vec<&crate::GlossaryEntry> = context
        .line_terms
        .iter()
        .chain(&context.glossary)
        .chain(&context.new_terms)
        .filter(|e| !e.source.trim().is_empty() && !e.target.trim().is_empty())
        // An ordinary word too: only a whole line that is just the name.
        .filter(|e| !e.also_a_word || text.trim() == e.source.trim())
        .collect();
    terms.sort_by_key(|e| std::cmp::Reverse(e.source.trim().chars().count()));
    let mut out = text.to_owned();
    for e in terms {
        out = out.replace(e.source.trim(), e.target.trim());
    }
    out
}

#[cfg(test)]
mod as_is_tests {
    use super::as_is;

    fn shown(source: &str) -> Option<String> {
        let stream = as_is(source)?;
        let c = futures::executor::block_on(crate::collect(stream)).ok()?;
        Some(c.text)
    }

    #[test]
    fn text_without_japanese_is_shown_as_it_is() {
        assert_eq!(
            shown("OP· Night Owls!!!").as_deref(),
            Some("OP· Night Owls!!!")
        );
        assert_eq!(shown("OP・Night Owls").as_deref(), Some("OP・Night Owls"));
        assert_eq!(shown("EASY Lv.2").as_deref(), Some("EASY Lv.2"));
        assert_eq!(shown("").as_deref(), Some(""));
        // Any kana or kanji goes to the model.
        assert_eq!(shown("OP・港町探偵団"), None);
        assert_eq!(shown("Night Owls!!! 桜井一葉"), None);
        assert_eq!(shown("ムービー"), None);
    }
}

#[cfg(test)]
mod glossary_tests {
    use super::with_glossary_names;
    use crate::{Context, GlossaryEntry};

    #[test]
    fn names_go_in_before_the_model_reads_the_line() {
        let ctx = Context {
            line_terms: vec![
                GlossaryEntry::new("一葉", "Kazuha", ""),
                GlossaryEntry::new("桜井一葉", "Kazuha Sakurai", ""),
                GlossaryEntry::new("桜井", "Sakurai", ""),
            ],
            ..Context::default()
        };
        // The full name wins over its parts.
        assert_eq!(
            with_glossary_names("桜井一葉と一葉", &ctx),
            "Kazuha SakuraiとKazuha"
        );
        assert_eq!(with_glossary_names("一葉、行くぞ", &ctx), "Kazuha、行くぞ");
        assert_eq!(with_glossary_names("雨だ", &ctx), "雨だ");
        assert_eq!(with_glossary_names("雨だ", &Context::default()), "雨だ");
        // 日向 is a surname and "a sunny spot": a name box, not a lyric.
        let heaven = Context {
            line_terms: vec![GlossaryEntry::new("日向", "Hinata", "").also_a_word()],
            ..Context::default()
        };
        assert_eq!(with_glossary_names("日向へ行こう", &heaven), "日向へ行こう");
        assert_eq!(with_glossary_names("日向", &heaven), "Hinata");
    }

    #[test]
    fn near_misses_of_names_are_corrected_word_by_word() {
        let ctx = Context {
            line_terms: vec![
                GlossaryEntry::new("霧島", "Kirishima", ""),
                GlossaryEntry::new("零", "Rei", ""),
                GlossaryEntry::new("黒瀬アレン理央", "Rio Allen Kurose", ""),
            ],
            ..Context::default()
        };
        let mut f = super::NameFixer::new(&ctx);
        // Streamed in pieces: only the word being written is held back.
        let mut shown = String::new();
        for piece in ["Where is Kiri", "shma", " now? Kur", "se said hi."] {
            shown.push_str(&f.push(piece));
        }
        shown.push_str(&f.finish());
        assert_eq!(shown, "Where is Kirishima now? Kurose said hi.");
        // Short names only match exactly; other words stay.
        assert_eq!(f.fix("Red is ready, Rei."), "Red is ready, Rei.");
        assert_eq!(f.fix("Kirishima's sister"), "Kirishima's sister");
        // Without names nothing is held back.
        let mut none = super::NameFixer::new(&Context::default());
        assert_eq!(none.push("Kirishma"), "Kirishma");
    }
}

#[cfg(test)]
mod tests {
    use super::{LOOP_REPEATS, loop_period};

    #[test]
    fn loop_detection() {
        // "No , no , no , no , no ," as ids: a period of 2 repeated 5 times.
        assert_eq!(
            loop_period(&[7, 1, 2, 1, 2, 1, 2, 1, 2, 1, 2], LOOP_REPEATS),
            Some(2)
        );
        assert_eq!(loop_period(&[5, 5, 5, 5, 5], LOOP_REPEATS), Some(1));
        // The shortest period wins: 5 5 5 5 5 5 5 5 5 5 is period 1, not 2.
        assert_eq!(loop_period(&[5; 10], LOOP_REPEATS), Some(1));
        assert_eq!(loop_period(&[5, 5, 5, 5], LOOP_REPEATS), None);
        assert_eq!(
            loop_period(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10], LOOP_REPEATS),
            None
        );
        // Four repeats of a phrase are normal speech ("ha ha ha ha", "no, no, no, no").
        assert_eq!(
            loop_period(&[9, 1, 2, 1, 2, 1, 2, 1, 2], LOOP_REPEATS),
            None
        );
    }
}
