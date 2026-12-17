//! Translation on a Tokio runtime: the translation memory first (a hit is
//! shown at once), then the session's streaming translator. Deltas go to the
//! overlay append-only; a newer generation cancels older streams.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::track;
use futures::StreamExt;
use futures::future::BoxFuture;
use iwr_bus::debug_events::{self, Stage};
use iwr_bus::{BlockIn, Command, Display};
use iwr_core::{Generation, Language, Segment};
use iwr_store::{GameId, TmKey, TranslationMemory};
use iwr_translate::clean::{self, CleanContext};
use iwr_translate::context::{ContextConfig, ContextEngine};
use iwr_translate::{
    AnthropicConfig, AnthropicTranslator, Completion, Context, DeepLConfig, DeepLTranslator, Delta,
    DeltaStream, EchoTranslator, FallbackTranslator, FormatIssue, GlossaryEntry,
    OpenAiCompatConfig, OpenAiCompatTranslator, Summarizer, Tier, TranslateError,
    TranslationRequest, TranslationSession, Translator, Usage,
};
use serde_json::json;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::ocr::{BlockJob, TextJob};
use crate::{PipelineConfig, Shared, TranslatorChoice, WindowTarget, models};

/// What the per-generation tasks share.
struct Ctx {
    shared: Arc<Shared>,
    session: TranslationSession,
    tm: Option<Arc<TranslationMemory>>,
    /// The engine in use: a remembered answer from a lower tier is asked
    /// again, and the new answer replaces it.
    tier: Tier,
    game: String,
    source: String,
    target: String,
    area: Mutex<AreaState>,
    /// The game glossary: a text that is just one of its names is shown as
    /// the glossary says, without a translator.
    names: Vec<GlossaryEntry>,
    /// See [`PipelineConfig::stand_in_retry`].
    stand_in_retry: Duration,
    /// See [`PipelineConfig::typing_wait`].
    typing_wait: Duration,
}

/// Area mode: the blocks on screen ([`track`]), their translations, and the
/// answers still streaming in.
#[derive(Default)]
struct AreaState {
    /// Finished translations, by [`track::key`].
    known: HashMap<String, String>,
    /// Answers on their way, by key: the text so far. A key here is asked
    /// for once, however many reads show it meanwhile.
    pending: HashMap<String, String>,
    /// What the overlay shows: the blocks, their text so far, and the
    /// generation they were sent under.
    shown: Vec<track::Shown>,
    texts: Vec<String>,
    generation: u64,
    /// When this generation's blocks were sent, and whether a first word or
    /// the end has been reported for it.
    sent_at: Option<Instant>,
    first_token: bool,
    done: bool,
    /// Stand-in answers by key (tier 0 answered: the primary failed or was
    /// slow). Shown like finished ones, never remembered, and asked of the
    /// primary again while they are on screen ([`retry_stand_in`]). An
    /// unfit answer, or a request that failed with no stand-in, is one with
    /// no text: the original shows meanwhile.
    stand_ins: HashMap<String, StandIn>,
    /// The overlay says a stand-in is showing.
    notice: bool,
    /// The `Shared::area_epoch` that `shown` belongs to.
    epoch: u64,
    /// Texts waiting for their typing to stop ([`after_typing`]): not done.
    typing: HashSet<String>,
    /// The newest read handled: an older one that comes later (reads are
    /// handled on their own tasks) is dropped, never shown over a newer one.
    last_read: u64,
}

struct StandIn {
    text: String,
    /// What the primary is asked again.
    segment: Segment,
    /// Times the primary was asked again.
    tries: u32,
    /// A retry is waiting or running.
    retrying: bool,
    /// Why tier 0 stood in, for the notice; none for an unfit answer, which
    /// shows nothing and needs no notice.
    reason: Option<String>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Where tier 0's model is, when it is installed.
fn tier0_dir(config: &PipelineConfig) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        models::resolve(config.models_dir.as_deref()).ok()?.opus_mt
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (config, models::candidate_roots(None));
        None
    }
}

/// Where tier 0 stands in for an online engine: only when the target is
/// English, which is all OPUS-MT writes. For another language a stand-in
/// would show English lines under a Spanish setting, so the line waits for
/// its engine (the original shows meanwhile) or shows the engine's failure.
fn stand_in_dir(config: &PipelineConfig) -> Option<PathBuf> {
    stand_in_allowed(config)
        .then(|| tier0_dir(config))
        .flatten()
}

fn stand_in_allowed(config: &PipelineConfig) -> bool {
    iwr_translate::prompt::is_english(&Language::new(config.target_language.clone()))
}

/// What the overlay says when the built-in engine meets a target language it
/// cannot write. `None` when it can (English) or another engine translates.
fn built_in_notice(config: &PipelineConfig) -> Option<String> {
    let target = Language::new(config.target_language.clone());
    (matches!(config.translator, TranslatorChoice::OpusMt)
        && !iwr_translate::prompt::is_english(&target))
    .then(|| {
        format!(
            "The built-in engine translates into English only, so these lines are English, not {}. For {}, choose Online AI or Local AI in Settings, under Engine.",
            iwr_translate::prompt::language_name(&target),
            iwr_translate::prompt::language_name(&target),
        )
    })
}

/// Load tier 0 from `dir` (seconds: on a blocking thread).
fn load_tier0(shared: &Shared, dir: &Path) -> Option<Arc<dyn Translator>> {
    #[cfg(target_os = "linux")]
    {
        use iwr_translate::opus_mt::{OpusMtConfig, OpusMtTranslator};
        let t = Instant::now();
        match OpusMtTranslator::load(dir, &OpusMtConfig::default()) {
            Ok(m) => {
                shared.log.write(json!({"event": "tier0_loaded", "dir": dir,
                    "ms": t.elapsed().as_secs_f64() * 1000.0}));
                Some(Arc::new(m))
            }
            Err(e) => {
                shared.log.write(
                    json!({"event": "warning", "message": format!("OPUS-MT did not load: {e}")}),
                );
                None
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (shared, dir);
        None
    }
}

/// The engine, with a stand-in plugged in once it can answer ([`StandInLoad`]).
/// Until then the engine answers alone, as with no OPUS-MT installed: a line
/// waits for nothing but the engine, and an engine failure shows as one.
struct LateStandIn {
    primary: Arc<dyn Translator>,
    deadline: Duration,
    /// What the session will be once the stand-in is in (`a+fallback:b`).
    id: String,
    fallback: OnceLock<FallbackTranslator>,
}

impl LateStandIn {
    fn new(primary: Arc<dyn Translator>, stand_in: &str, deadline: Duration) -> Self {
        let id = format!("{}+fallback:{stand_in}", primary.id());
        Self {
            primary,
            deadline,
            id,
            fallback: OnceLock::new(),
        }
    }

    fn plug(&self, stand_in: Arc<dyn Translator>) {
        let _ = self.fallback.set(FallbackTranslator::new(
            self.primary.clone(),
            stand_in,
            self.deadline,
        ));
    }
}

impl Translator for LateStandIn {
    fn id(&self) -> &str {
        &self.id
    }

    fn translate_stream(&self, request: TranslationRequest) -> DeltaStream {
        match self.fallback.get() {
            Some(f) => f.translate_stream(request),
            None => self.primary.translate_stream(request),
        }
    }

    fn prewarm(
        &self,
        context: &Context,
    ) -> BoxFuture<'static, Result<Option<Usage>, TranslateError>> {
        self.primary.prewarm(context)
    }
}

/// Where a stand-in that is not usable yet comes from.
enum StandInLoad {
    /// Tier 0, loaded and warmed up on the runtime's blocking threads.
    Tier0(PathBuf),
    /// A test's stand-in, usable once notified ([`crate::CustomTranslators`]).
    Notified(Arc<dyn Translator>, Arc<tokio::sync::Notify>),
}

/// A stand-in still to load, and the translator it goes into.
struct PendingStandIn {
    slot: Arc<LateStandIn>,
    load: StandInLoad,
}

/// What [`build`] leaves to do before and after the job loop starts.
struct Warm {
    /// Tier 0 as the engine: lines wait for its slow first answer.
    engine: Option<Arc<dyn Translator>>,
    /// A stand-in loaded meanwhile ([`load_stand_in`]): lines never wait for it.
    stand_in: Option<PendingStandIn>,
}

/// An online engine, with tier 0 standing in (once it has loaded) when it
/// fails or is slow; stand-ins are asked again of the engine alone.
fn online(
    primary: Arc<dyn Translator>,
    engine: ContextEngine,
    tier0: Option<PathBuf>,
    deadline: Duration,
) -> (TranslationSession, Option<PendingStandIn>) {
    match tier0 {
        Some(dir) => {
            let slot = Arc::new(LateStandIn::new(primary.clone(), "opus-mt", deadline));
            let session = TranslationSession::new(slot.clone(), engine).with_primary(primary);
            let load = StandInLoad::Tier0(dir);
            (session, Some(PendingStandIn { slot, load }))
        }
        None => (
            TranslationSession::new(primary.clone(), engine).with_primary(primary),
            None,
        ),
    }
}

/// A model engine: [`online`], and the scene summaries (block C) by the model.
fn model<M>(
    llm: M,
    engine: ContextEngine,
    tier0: Option<PathBuf>,
    deadline: Duration,
) -> (TranslationSession, Warm)
where
    M: Translator + Summarizer + Clone + 'static,
{
    let (session, stand_in) = online(Arc::new(llm.clone()), engine, tier0, deadline);
    let warm = Warm {
        engine: None,
        stand_in,
    };
    (session.with_summarizer(llm), warm)
}

/// The session for the configured translator. OPUS-MT is loaded here only
/// when it is the engine; as a stand-in it loads after the job loop starts.
fn build(shared: &Shared, config: &PipelineConfig) -> Result<(TranslationSession, Warm), String> {
    let engine = ContextEngine::new(ContextConfig::default());
    let after = config.fallback_after;
    let none = |stand_in| Warm {
        engine: None,
        stand_in,
    };
    let (session, warm) = match &config.translator {
        TranslatorChoice::OpusMt => {
            let t = tier0_dir(config)
                .and_then(|dir| load_tier0(shared, &dir))
                .ok_or("OPUS-MT is not installed (Xenova/opus-mt-ja-en)")?;
            let warm = Warm {
                engine: Some(t.clone()),
                stand_in: None,
            };
            (TranslationSession::new(t, engine), warm)
        }
        TranslatorChoice::Echo => (TranslationSession::new(EchoTranslator, engine), none(None)),
        TranslatorChoice::Custom(c) => {
            let (session, stand_in) = match &c.stand_in_ready {
                None => (
                    TranslationSession::new(
                        FallbackTranslator::new(c.primary.clone(), c.stand_in.clone(), after),
                        engine,
                    ),
                    None,
                ),
                Some(ready) => {
                    let slot =
                        Arc::new(LateStandIn::new(c.primary.clone(), c.stand_in.id(), after));
                    let load = StandInLoad::Notified(c.stand_in.clone(), ready.clone());
                    (
                        TranslationSession::new(slot.clone(), engine),
                        Some(PendingStandIn { slot, load }),
                    )
                }
            };
            (session.with_primary(c.primary.clone()), none(stand_in))
        }
        TranslatorChoice::OpenRouter { key, model: m } => {
            let llm =
                OpenAiCompatTranslator::new(Some(key.clone()), OpenAiCompatConfig::openrouter(m));
            model(llm, engine, stand_in_dir(config), after)
        }
        TranslatorChoice::Llama { url, model: m } => {
            let llm = OpenAiCompatTranslator::new(None, OpenAiCompatConfig::llama_cpp(url, m));
            model(llm, engine, stand_in_dir(config), after)
        }
        TranslatorChoice::Ollama { url, model: m } => {
            let llm = OpenAiCompatTranslator::new(None, OpenAiCompatConfig::ollama(url, m));
            model(llm, engine, stand_in_dir(config), after)
        }
        TranslatorChoice::OpenAiCompat { url, model: m, key } => {
            let llm = OpenAiCompatTranslator::new(key.clone(), OpenAiCompatConfig::new(url, m));
            model(llm, engine, stand_in_dir(config), after)
        }
        TranslatorChoice::Anthropic { key, model: m } => {
            let anthropic = AnthropicConfig {
                model: m.clone(),
                ..AnthropicConfig::default()
            };
            let llm = AnthropicTranslator::new(key.clone(), anthropic);
            model(llm, engine, stand_in_dir(config), after)
        }
        TranslatorChoice::Deepl { key } => {
            let mt = DeepLTranslator::new(key.clone(), DeepLConfig::default());
            let (session, stand_in) = online(Arc::new(mt), engine, stand_in_dir(config), after);
            (session, none(stand_in))
        }
    };
    let source = Some(Language::new(config.source_language.clone()));
    let target = Language::new(config.target_language.clone());
    let session = session.with_languages(source, target);
    if let Some(note) = &config.source_note {
        session.engine().set_source_note(note);
        shared
            .log
            .write(json!({"event": "source_note", "chars": note.len()}));
    }
    if !config.glossary.is_empty() {
        session
            .engine()
            .add_glossary(config.glossary.iter().cloned());
        shared
            .log
            .write(json!({"event": "glossary", "terms": config.glossary.len()}));
    }
    Ok((session, warm))
}

fn game_key(window: &WindowTarget) -> String {
    match window {
        WindowTarget::AppId(a) => GameId::from_window(None, None, Some(a))
            .map(|g| g.as_key())
            .unwrap_or_default(),
        WindowTarget::Title(t) => format!("title:{t}"),
        // The same key a game named on the command line gets.
        WindowTarget::Picked(w) if !w.app_id.is_empty() => {
            game_key(&WindowTarget::AppId(w.app_id.clone()))
        }
        WindowTarget::Picked(w) => format!("title:{}", w.title),
        WindowTarget::Any => "any".into(),
    }
}

pub(crate) fn spawn(
    rt: &tokio::runtime::Runtime,
    shared: Arc<Shared>,
    config: PipelineConfig,
    rx: UnboundedReceiver<TextJob>,
) {
    rt.spawn(dispatch(shared, config, rx));
}

/// Run tier 0 once: local, its first answer is slow.
async fn warm_tier0(shared: &Shared, t: &Arc<dyn Translator>) {
    let t0 = Instant::now();
    let req = TranslationRequest::new(Generation(0), Segment::new("こんにちは。"));
    let mut s = t.translate_stream(req);
    while s.next().await.is_some() {}
    shared
        .log
        .write(json!({"event": "tier0_warm", "ms": t0.elapsed().as_secs_f64() * 1000.0}));
}

/// Load the stand-in and plug it in, while lines are translated by the
/// engine alone. Tier 0 is warmed up first, so its first stand-in answer is
/// not the slow one; `tier0_ready` logs when it can stand in.
async fn load_stand_in(shared: Arc<Shared>, pending: PendingStandIn) {
    let t0 = Instant::now();
    let stand_in = match pending.load {
        StandInLoad::Tier0(dir) => {
            let loading = {
                let shared = shared.clone();
                tokio::task::spawn_blocking(move || load_tier0(&shared, &dir)).await
            };
            let Ok(Some(t)) = loading else {
                return;
            };
            warm_tier0(&shared, &t).await;
            t
        }
        StandInLoad::Notified(t, ready) => {
            ready.notified().await;
            t
        }
    };
    let id = stand_in.id().to_owned();
    pending.slot.plug(stand_in);
    shared
        .log
        .write(json!({"event": "tier0_ready", "translator": id,
        "ms": t0.elapsed().as_secs_f64() * 1000.0}));
}

/// Start the scene. The engine's pre-warm request runs on its own task: on a
/// slow or black-holed network it takes up to a minute, and lines are
/// translated meanwhile (tier 0 standing in where the engine is slow).
fn prewarm(shared: &Arc<Shared>, session: &TranslationSession) {
    let prewarm = session.start_scene(None);
    let shared = shared.clone();
    tokio::spawn(async move {
        let t0 = Instant::now();
        match prewarm.await {
            Ok(usage) => shared.log.write(json!({
                "event": "prewarm", "ms": t0.elapsed().as_secs_f64() * 1000.0,
                "cache_read_tokens": usage.as_ref().and_then(|u| u.cache_read_tokens),
                "cache_write_tokens": usage.as_ref().and_then(|u| u.cache_write_tokens),
                "cost_usd": usage.as_ref().and_then(|u| u.cost_usd),
            })),
            Err(e) => shared
                .log
                .write(json!({"event": "prewarm_failed", "message": e.to_string()})),
        }
    });
}

async fn dispatch(shared: Arc<Shared>, config: PipelineConfig, mut rx: UnboundedReceiver<TextJob>) {
    let built = {
        let (shared, config) = (shared.clone(), config.clone());
        tokio::task::spawn_blocking(move || build(&shared, &config)).await
    };
    let (session, warm) = match built {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            shared.error("translate", format!("no translator: {e}"));
            return;
        }
        Err(e) => {
            shared.error("translate", format!("no translator: {e}"));
            return;
        }
    };
    if let Some(message) = built_in_notice(&config) {
        shared.log.write(
            json!({"event": "built_in_target", "target": config.target_language,
            "message": message}),
        );
        shared.command(Command::Error { message });
    }
    // The stand-in loads while lines are translated: only the engine itself
    // is waited for.
    let stand_in = warm.stand_in.map(|p| {
        let id = p.slot.id().to_owned();
        tokio::spawn(load_stand_in(shared.clone(), p));
        id
    });
    // Opening may wait out another writer: off the runtime's threads.
    let opened = match config.translation_memory.clone() {
        Some(p) => Some(
            tokio::task::spawn_blocking(move || TranslationMemory::open(p))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string())),
        ),
        None => None,
    };
    let tm = opened.and_then(|r| match r {
        Ok(tm) => Some(Arc::new(tm)),
        Err(e) => {
            shared.log.write(json!({"event": "warning",
                "message": format!("translation memory unavailable: {e}")}));
            None
        }
    });
    if let Some(t) = &warm.engine {
        warm_tier0(&shared, t).await;
    }
    prewarm(&shared, &session);
    // Lines are translated from here on; a stand-in still loading logs
    // `tier0_ready` when it can stand in.
    shared.log.write(json!({
        "event": "translate_ready", "translator": session.translator().id(),
        "stand_in_loading": stand_in.is_some(),
        "translation_memory": tm.as_ref().and_then(|t| t.path().map(|p| p.display().to_string())),
    }));
    let tier = Tier::of(session.primary().id());
    let ctx = Arc::new(Ctx {
        shared: shared.clone(),
        session,
        tm,
        tier,
        game: game_key(&config.window),
        source: config.source_language.clone(),
        target: config.target_language.clone(),
        area: Mutex::new(AreaState::default()),
        names: config.glossary.clone(),
        stand_in_retry: config.stand_in_retry,
        typing_wait: config.typing_wait,
    });
    while let Some(job) = rx.recv().await {
        if shared.paused() {
            shared.log.write(json!({"event": "skip_paused"}));
            continue;
        }
        match job {
            TextJob::Line {
                generation,
                text,
                speaker,
            } => {
                tokio::spawn(line(ctx.clone(), generation, text, speaker));
            }
            TextJob::Blocks {
                generation,
                display,
                blocks,
            } => {
                tokio::spawn(area(ctx.clone(), generation, display, blocks));
            }
        }
    }
}

impl Ctx {
    fn key(&self, text: &str, speaker: Option<&str>) -> TmKey {
        TmKey::new(text, speaker, &self.game, &self.target)
    }

    async fn remembered(&self, key: TmKey) -> Option<String> {
        self.remembered_all(vec![key]).await.into_values().next()
    }

    /// The remembered translations for `keys` ([`tm_lookup`]).
    async fn remembered_all(&self, keys: Vec<TmKey>) -> HashMap<TmKey, String> {
        match self.tm.clone() {
            Some(tm) if !keys.is_empty() => tm_lookup(tm, keys, self.tier).await,
            _ => HashMap::new(),
        }
    }

    /// Keep `c` for `key`, on a blocking thread (see [`Ctx::remembered_all`]).
    fn remember(&self, key: TmKey, c: &Completion) {
        // A cut-off answer is shown, never kept: the next time the line is
        // asked again in full.
        if c.truncated() {
            self.shared.log.write(json!({"event": "truncated_answer",
                "translator": c.translator, "text": c.text,
                "issues": c.issues.iter().map(|i| format!("{i:?}")).collect::<Vec<_>>()}));
            return;
        }
        // Only the primary's answers: a tier 0 stand-in must not stop the
        // better translator from being asked next time.
        if let Some(tm) = &self.tm
            && c.fallback.is_none()
            && usable(c)
        {
            let (tm, text, by) = (tm.clone(), c.text.clone(), c.translator.clone());
            tokio::task::spawn_blocking(move || {
                if let Err(e) = tm.put(&key, &text, &by) {
                    tracing::warn!(%e, "translation memory write failed");
                }
            });
        }
    }

    /// The glossary's name for `text` when the text is just that name (a name
    /// box, a speaker), brackets, a trailing colon and spaces aside: games
    /// write 桜井一葉 and 桜井 一葉 alike.
    fn name(&self, text: &str) -> Option<&str> {
        glossary_name(&self.names, text)
    }

    fn segment(&self, text: &str, speaker: Option<String>) -> Segment {
        let mut s = Segment::new(text);
        s.speaker = speaker;
        s.language = Some(Language::new(self.source.clone()));
        s
    }

    fn log_completion(
        &self,
        generation: u64,
        index: Option<usize>,
        c: &Completion,
        ttft_ms: Option<f64>,
    ) {
        if let Ok(mut m) = self.shared.metrics.lock() {
            m.translations += 1;
        }
        let t = c.timing;
        self.shared.log.write(json!({
            "event": "translation", "generation": generation, "block": index,
            "text": c.text, "raw": c.raw, "translator": c.translator, "fallback": c.fallback,
            "issues": c.issues.iter().map(|i| format!("{i:?}")).collect::<Vec<_>>(),
            "ttft_ms": ttft_ms,
            "timing": {"ttfb_ms": t.ttfb_ms, "first_raw_text_ms": t.first_raw_text_ms,
                       "first_shown_ms": t.first_shown_ms, "total_ms": t.total_ms},
            "cache_read_tokens": c.usage.as_ref().and_then(|u| u.cache_read_tokens),
            "cost_usd": c.usage.as_ref().and_then(|u| u.cost_usd),
        }));
    }
}

/// The remembered translations for `keys`, looked up on a blocking thread: a
/// lookup that counts a hit is a write, which waits up to 5 s for another
/// writer, and the runtime has two worker threads. An entry from a lower
/// tier than `tier`, the engine in use, is no hit: the engine is asked, and
/// its answer replaces the entry.
async fn tm_lookup(
    tm: Arc<TranslationMemory>,
    keys: Vec<TmKey>,
    tier: Tier,
) -> HashMap<TmKey, String> {
    let found = tokio::task::spawn_blocking(move || {
        let mut found = HashMap::new();
        for key in keys {
            match tm.get_if(&key, |e| Tier::of(&e.provider) >= tier) {
                // An answer kept before it was checked (the real-card PC kept a comment
                // on the task for a hint bar) is asked again, and replaced.
                Ok(Some(hit)) if reusable(&hit.translation) => {
                    found.insert(key, hit.translation);
                }
                Ok(_) => {}
                Err(e) => tracing::warn!(%e, "translation memory read failed"),
            }
        }
        found
    })
    .await;
    found.unwrap_or_else(|e| {
        tracing::warn!(%e, "translation memory lookup did not finish");
        HashMap::new()
    })
}

fn first_token(shared: &Shared, generation: u64, since: Instant, tm: bool) -> f64 {
    debug_events::emit(Generation(generation), Stage::TranslationFirstToken);
    let ms = since.elapsed().as_secs_f64() * 1000.0;
    if !tm && let Ok(mut m) = shared.metrics.lock() {
        m.ttft_ms.push(ms);
    }
    ms
}

/// Subtitle mode: one line.
async fn line(ctx: Arc<Ctx>, generation: u64, text: String, speaker: Option<String>) {
    let s = &ctx.shared;
    let t0 = Instant::now();
    // The bar draws the speaker's name: the glossary's, else as the game
    // writes it. When the capture can see the overlay, OCR would read that
    // name back as a new line, so the self-OCR guard learns it too. (Never
    // with a window capture: there the name is the game's own text.)
    let label = speaker
        .as_ref()
        .map(|n| ctx.name(n).map_or_else(|| n.clone(), str::to_owned));
    if let Some(name) = &label
        && !s
            .excludes_overlays
            .load(std::sync::atomic::Ordering::Relaxed)
        && let Ok(mut g) = s.guard.lock()
    {
        g.record(name);
    }
    s.command(Command::Line {
        generation,
        source: text.clone(),
        speaker: label,
    });
    // A line that is just a name (someone called out): the glossary's. A
    // line with no Japanese in it: as read.
    let known = match ctx.name(&text) {
        Some(name) => Some((name.to_owned(), "glossary")),
        None => (!iwr_translate::has_japanese(&text)).then(|| (text.clone(), "as-read")),
    };
    if let Some((shown, by)) = known {
        first_token(s, generation, t0, true);
        s.command(Command::Delta {
            generation,
            text: shown.clone(),
        });
        s.command(Command::Done { generation });
        debug_events::emit_with(Generation(generation), || Stage::TranslationDone {
            text: shown.clone(),
        });
        s.log.write(
            json!({"event": "translation", "generation": generation, "text": shown,
            "translator": by}),
        );
        return;
    }
    let key = ctx.key(&text, speaker.as_deref());
    if let Some(hit) = ctx.remembered(key.clone()).await {
        first_token(s, generation, t0, true);
        s.command(Command::Delta {
            generation,
            text: hit.clone(),
        });
        s.command(Command::Done { generation });
        debug_events::emit_with(Generation(generation), || Stage::TranslationDone {
            text: hit.clone(),
        });
        if let Ok(mut m) = s.metrics.lock() {
            m.tm_hits += 1;
        }
        s.log.write(
            json!({"event": "translation", "generation": generation, "text": hit,
            "translator": "translation-memory", "tm_hit": true}),
        );
        return;
    }
    let mut stream = ctx
        .session
        .translate(Generation(generation), ctx.segment(&text, speaker));
    let mut ttft = None;
    while let Some(item) = stream.next().await {
        match item {
            Ok(Delta::Text(t)) => {
                if ttft.is_none() {
                    ttft = Some(first_token(s, generation, t0, false));
                }
                s.command(Command::Delta {
                    generation,
                    text: t,
                });
            }
            Ok(Delta::Done(c)) => {
                s.command(Command::Done { generation });
                debug_events::emit_with(Generation(generation), || Stage::TranslationDone {
                    text: c.text.clone(),
                });
                ctx.remember(key.clone(), &c);
                ctx.log_completion(generation, None, &c, ttft);
            }
            Err(TranslateError::Superseded { by, .. }) => {
                s.log
                    .write(json!({"event": "superseded", "generation": generation, "by": by}));
                return;
            }
            Err(e) => {
                s.error("translate", format!("translation failed: {e}"));
                return;
            }
        }
    }
}

fn block_in(b: &BlockJob, text: &str) -> BlockIn {
    BlockIn {
        rect: b.rect,
        source: b.source.clone(),
        text: text.to_owned(),
        fill: b.fill,
        color: b.color,
        align: b.align,
        uniform: b.uniform,
        room: b.room,
        line_height: Some(b.line_height),
        vertical: b.vertical,
    }
}

/// Area mode: one read of the area. The blocks still on screen keep their
/// place and translation ([`track::follow`]); a read that changes nothing on
/// screen sends nothing. Each new text is asked for once, and its answer
/// streams into wherever its block is by then ([`translate_block`]).
async fn area(ctx: Arc<Ctx>, generation: u64, display: Display, blocks: Vec<BlockJob>) {
    let s = &ctx.shared;
    let t0 = Instant::now();
    // What a short label is read with: everything the read saw.
    let screen: Vec<String> = blocks.iter().map(|b| b.source.clone()).collect();
    // Text with no Japanese needs no translation, and the picture shows it
    // already. Drawn over it, it only showed OCR's misreadings ("DiVielon
    // All Qtar" over "Garden All Stars", the real-card PC).
    let read: Vec<BlockJob> = blocks
        .into_iter()
        .filter(|b| iwr_translate::has_japanese(&b.source))
        .collect();
    // OPUS-MT guesses at a lone name ("葵" → "all"): without a model or a
    // glossary entry, a speaker's name stays as the game writes it, as the
    // subtitle bar shows it.
    let keep_names = ctx.session.translator().id() == "opus-mt";
    // The translation memory is looked up before the area is locked, off the
    // runtime's threads: a busy database must hold up neither the runtime
    // nor the answers streaming into the area.
    let remembered = {
        let wanted = tm_wanted(&ctx, &read, keep_names);
        ctx.remembered_all(wanted).await
    };
    let mut todo: Vec<(String, Segment)> = Vec::new();
    // Texts still typing out, asked for once they stop ([`track::typing`]).
    let mut typed: Vec<(String, String, Segment)> = Vec::new();
    // Stand-ins back on screen, to ask the primary for again.
    let mut retry: Vec<String> = Vec::new();
    {
        let mut a = lock(&ctx.area);
        if generation < a.last_read {
            s.log.write(
                json!({"event": "read_stale", "generation": generation, "newest": a.last_read}),
            );
            return;
        }
        a.last_read = generation;
        // A new area: the overlay dropped its blocks, so all of them are sent
        // again, translations kept. Otherwise a read whose text had not
        // changed sent nothing, and the area stayed empty (the real-card PC).
        let epoch = s.area_epoch.load(std::sync::atomic::Ordering::Relaxed);
        if a.epoch != epoch {
            a.epoch = epoch;
            a.shown.clear();
        }
        // Blocks whose text the capture saw leave the picture since the
        // overlay got them: hidden there already, and not kept.
        let gone: Vec<bool> = {
            let w = lock(&s.watch);
            (0..a.shown.len())
                .map(|i| w.generation == a.generation && w.is_gone(i))
                .collect()
        };
        let next = track::follow(&a.shown, read, &gone);
        let probes = |next: &[track::Shown]| next.iter().map(|b| b.block.probe.clone()).collect();
        // Unchanged, unless a block the overlay hid is still there: sent
        // again, it shows again.
        if !gone.contains(&true) && track::unchanged(&a.shown, &next) {
            lock(&s.watch).refresh(probes(&next));
            a.shown = next;
            sync_notice(s, &mut a);
            s.log
                .write(json!({"event": "blocks_unchanged", "generation": generation}));
            return;
        }
        // A name box above a line is the line's speaker (models translate
        // `Name「line」` with the speaker in mind).
        let placed: Vec<(iwr_core::Rect, &str)> = next
            .iter()
            .map(|b| (b.block.rect, b.block.source.as_str()))
            .collect();
        let pairs = crate::layout::speakers(&placed);
        let speaker_of: Vec<Option<String>> = pairs
            .iter()
            .map(|k| k.map(|k| next[k].block.source.clone()))
            .collect();
        let (mut reused, mut from_tm, mut from_glossary, mut waiting) = (0, 0, 0, 0);
        let mut texts: Vec<String> = Vec::with_capacity(next.len());
        for (i, shown) in next.iter().enumerate() {
            let b = &shown.block;
            let known = if let Some(name) = ctx.name(&b.source) {
                from_glossary += 1;
                Some(name.to_owned())
            } else if let Some(t) = a.known.get(&shown.key) {
                reused += 1;
                Some(t.clone())
            } else if let Some(st) = a.stand_ins.get_mut(&shown.key) {
                if !st.retrying {
                    st.retrying = true;
                    retry.push(shown.key.clone());
                }
                Some(st.text.clone())
            } else if keep_names && pairs.contains(&Some(i)) {
                Some(b.source.clone())
            } else if let Some(t) = remembered.get(&ctx.key(&b.source, speaker_of[i].as_deref())) {
                let t = t.clone();
                from_tm += 1;
                a.known.insert(shown.key.clone(), t.clone());
                Some(t)
            } else {
                None
            };
            match known {
                Some(t) => texts.push(t),
                None => match a.pending.get(&shown.key) {
                    // Asked for by an earlier read: its answer streams on.
                    Some(so_far) => {
                        waiting += 1;
                        texts.push(so_far.clone());
                    }
                    None => {
                        texts.push(String::new());
                        if !shown.key.is_empty() {
                            // Still typing out: asked for once it stops
                            // ([`after_typing`]); the original shows meanwhile.
                            let typing = track::typing(
                                track::before(&a.shown, &b.rect, &shown.key),
                                &b.source,
                            );
                            if typing {
                                a.typing.insert(shown.key.clone());
                            } else {
                                a.typing.remove(&shown.key);
                                a.pending.insert(shown.key.clone(), String::new());
                            }
                            let mut segment = ctx.segment(&b.source, speaker_of[i].clone());
                            // A speaker's name needs no screen: with its line
                            // in the note, Claude translated the line's start
                            // as the name (観客A → "Wow,", the real-card PC).
                            if !pairs.contains(&Some(i)) {
                                segment.screen =
                                    rest_of_screen(&screen, &b.source, speaker_of[i].as_deref());
                            }
                            if typing {
                                typed.push((shown.key.clone(), b.source.clone(), segment));
                            } else {
                                todo.push((shown.key.clone(), segment));
                            }
                        }
                    }
                },
            }
        }
        let ins: Vec<BlockIn> = next
            .iter()
            .zip(&texts)
            .map(|(b, t)| block_in(&b.block, t))
            .collect();
        let shown_any = texts.iter().any(|t| !t.is_empty());
        a.shown = next;
        sync_notice(s, &mut a);
        a.texts = texts;
        a.generation = generation;
        a.sent_at = Some(t0);
        a.first_token = shown_any;
        a.done = false;
        // Under the lock: every delta for this generation comes after it.
        s.command(Command::Blocks {
            generation,
            blocks: ins,
        });
        // Watched from now on: any "gone" comes after these blocks.
        lock(&s.watch).show(generation, probes(&a.shown));
        if shown_any {
            first_token(s, generation, t0, true);
        }
        if from_tm > 0
            && let Ok(mut m) = s.metrics.lock()
        {
            m.tm_hits += from_tm;
        }
        s.log.write(json!({"event": "blocks_sent", "generation": generation, "display": display,
            "blocks": a.shown.len(), "reused": reused, "from_tm": from_tm, "from_glossary": from_glossary,
            "kept": a.shown.iter().filter(|b| b.missed > 0).count(),
            "speakers": speaker_of, "to_translate": todo.len(), "waiting": waiting}));
        finish_if_done(s, &mut a);
    }
    for (key, segment) in todo {
        tokio::spawn(translate_block(ctx.clone(), generation, key, segment));
    }
    for (key, source, segment) in typed {
        s.log
            .write(json!({"event": "typing", "generation": generation, "text": source}));
        tokio::spawn(after_typing(ctx.clone(), key, segment));
    }
    for key in retry {
        tokio::spawn(retry_stand_in(ctx.clone(), key));
    }
}

/// The translation-memory keys a read may need: its blocks with their
/// speakers as `area` pairs them, but those whose answer is known, on its
/// way or standing in, and the glossary's names. Paired over the read alone
/// (`area` pairs the blocks still on screen too): a block paired otherwise
/// there finds no entry and is asked for, which replaces the entry.
fn tm_wanted(ctx: &Ctx, read: &[BlockJob], keep_names: bool) -> Vec<TmKey> {
    if ctx.tm.is_none() || read.is_empty() {
        return Vec::new();
    }
    let placed: Vec<(iwr_core::Rect, &str)> =
        read.iter().map(|b| (b.rect, b.source.as_str())).collect();
    let pairs = crate::layout::speakers(&placed);
    let a = lock(&ctx.area);
    read.iter()
        .enumerate()
        .filter(|(i, b)| {
            let key = track::key(&b.source);
            ctx.name(&b.source).is_none()
                && !key.is_empty()
                && !a.known.contains_key(&key)
                && !a.pending.contains_key(&key)
                && !a.stand_ins.contains_key(&key)
                && !(keep_names && pairs.contains(&Some(*i)))
        })
        .map(|(i, b)| {
            let speaker = pairs[i].map(|k| read[k].source.as_str());
            ctx.key(&b.source, speaker)
        })
        .collect()
}

/// A text that was typing out ([`track::typing`]): asked for when it is still
/// on screen, unchanged, `PipelineConfig::typing_wait` later. If it grew meanwhile, the
/// longer text has its own wait; a read that sees it unchanged sooner asks
/// for it at once (`area`), and this finds it asked for already.
async fn after_typing(ctx: Arc<Ctx>, key: String, segment: Segment) {
    tokio::time::sleep(ctx.typing_wait).await;
    let generation = {
        let mut a = lock(&ctx.area);
        a.typing.remove(&key);
        let waiting = a.shown.iter().any(|b| b.key == key)
            && !a.known.contains_key(&key)
            && !a.pending.contains_key(&key)
            && !a.stand_ins.contains_key(&key);
        if !waiting {
            // Gone or asked for already: this may have been the last wait.
            finish_if_done(&ctx.shared, &mut a);
            return;
        }
        a.pending.insert(key.clone(), String::new());
        a.generation
    };
    translate_block(ctx, generation, key, segment).await;
}

/// One new text of a screen, asked for once. No newer read cancels it: its
/// answer goes into every block that shows this text by then, in whatever
/// generation the overlay shows.
async fn translate_block(ctx: Arc<Ctx>, generation: u64, key: String, segment: Segment) {
    let s = &ctx.shared;
    let mut stream = ctx
        .session
        .translate_block(Generation(generation), segment.clone());
    while let Some(item) = stream.next().await {
        let mut a = lock(&ctx.area);
        match item {
            Ok(Delta::Text(t)) => {
                if let Some(so_far) = a.pending.get_mut(&key) {
                    so_far.push_str(&t);
                }
                let g = a.generation;
                let at: Vec<usize> = (0..a.shown.len())
                    .filter(|&i| a.shown[i].key == key)
                    .collect();
                for &i in &at {
                    a.texts[i].push_str(&t);
                    s.command(Command::BlockDelta {
                        generation: g,
                        index: i,
                        text: t.clone(),
                    });
                }
                if !at.is_empty() && !a.first_token {
                    a.first_token = true;
                    let since = a.sent_at.unwrap_or_else(Instant::now);
                    let ms = first_token(s, g, since, false);
                    s.log
                        .write(json!({"event": "block_first_token", "generation": g, "ms": ms}));
                }
            }
            Ok(Delta::Done(c)) => {
                a.pending.remove(&key);
                if let Some(reason) = &c.fallback {
                    // Tier 0 stood in (on the real-card PC a DNS hiccup sent five
                    // lines to OPUS-MT, and they stayed for the session):
                    // shown, said so, and asked of the primary again.
                    s.log
                        .write(json!({"event": "stand_in", "key": key, "reason": reason,
                        "translator": c.translator}));
                    a.stand_ins.insert(
                        key.clone(),
                        StandIn {
                            text: c.text.clone(),
                            segment: segment.clone(),
                            tries: 0,
                            retrying: true,
                            reason: Some(reason.clone()),
                        },
                    );
                    stand_in_notice(s, &mut a, reason);
                    tokio::spawn(retry_stand_in(ctx.clone(), key.clone()));
                } else if let Some(problem) = problems(&c.issues) {
                    // Not a translation: nothing is shown (the original
                    // stays), and the primary is asked again without the
                    // rest of the screen, which is what it commented on.
                    s.log.write(json!({"event": "unfit_answer", "key": key,
                        "problem": problem, "text": c.text}));
                    let mut plain = segment.clone();
                    plain.screen.clear();
                    a.stand_ins.insert(
                        key.clone(),
                        StandIn {
                            text: String::new(),
                            segment: plain,
                            tries: 0,
                            retrying: true,
                            reason: None,
                        },
                    );
                    tokio::spawn(retry_stand_in(ctx.clone(), key.clone()));
                } else {
                    a.known.insert(key.clone(), c.text.clone());
                }
                // The streamed text is the answer; should the cleaned answer
                // differ, the blocks are sent again with it.
                let shown = match a.stand_ins.get(&key) {
                    Some(st) => st.text.clone(),
                    None => c.text.clone(),
                };
                replace_text(s, &mut a, &key, &shown);
                ctx.remember(ctx.key(&segment.text, segment.speaker.as_deref()), &c);
                ctx.log_completion(generation, None, &c, None);
                finish_if_done(s, &mut a);
            }
            Err(e) => {
                s.error("translate", format!("translation failed: {e}"));
                ask_again(&ctx, &mut a, &key, &segment);
                return;
            }
        }
    }
    // Ended with neither an answer nor an error.
    let mut a = lock(&ctx.area);
    if a.pending.contains_key(&key) {
        s.log
            .write(json!({"event": "error", "stage": "translate", "key": key,
            "message": "the translation stream ended without an answer"}));
        ask_again(&ctx, &mut a, &key, &segment);
    }
}

/// A block's request failed with no stand-in (without OPUS-MT, every engine
/// error): its streamed text goes, the original shows, and the engine is asked
/// again with back-off while the block is on screen ([`retry_stand_in`]). A
/// static screen sends no new read, so nothing else would ask. The block is
/// no longer waited for, so the screen can be done.
fn ask_again(ctx: &Arc<Ctx>, a: &mut AreaState, key: &str, segment: &Segment) {
    let s = &ctx.shared;
    a.pending.remove(key);
    a.stand_ins.insert(
        key.to_owned(),
        StandIn {
            text: String::new(),
            segment: segment.clone(),
            tries: 0,
            retrying: true,
            reason: None,
        },
    );
    replace_text(s, a, key, "");
    tokio::spawn(retry_stand_in(ctx.clone(), key.to_owned()));
    finish_if_done(s, a);
}

/// What makes an answer unfit to show or keep: a comment on the task instead
/// of a translation ("Okay, the translation is for the line after the screen
/// note…", the real-card PC), nothing, or text still mostly Japanese.
fn problems(issues: &[FormatIssue]) -> Option<&'static str> {
    issues.iter().find_map(|i| match i {
        FormatIssue::MetaCommentary => Some("a comment on the task"),
        FormatIssue::Empty => Some("empty"),
        FormatIssue::Untranslated => Some("not translated"),
        _ => None,
    })
}

/// A remembered translation fit to show again: not a comment on the task,
/// not empty. (Untranslated answers are never remembered.)
fn reusable(text: &str) -> bool {
    !clean::validate(text, &CleanContext::plain(""))
        .iter()
        .any(|i| matches!(i, FormatIssue::MetaCommentary | FormatIssue::Empty))
}

/// Fit to show in place of a stand-in. A truncated answer is (its start is
/// right), but [`Ctx::remember`] never keeps it.
fn usable(c: &Completion) -> bool {
    !c.text.trim().is_empty() && problems(&c.issues).is_none()
}

/// Every block showing `key` gets `text`; the blocks are sent again if that
/// changed any of them.
fn replace_text(s: &Shared, a: &mut AreaState, key: &str, text: &str) {
    let mut differs = false;
    for i in 0..a.shown.len() {
        if a.shown[i].key == key && a.texts[i] != text {
            a.texts[i] = text.to_owned();
            differs = true;
        }
    }
    if differs {
        let ins: Vec<BlockIn> = a
            .shown
            .iter()
            .zip(&a.texts)
            .map(|(b, t)| block_in(&b.block, t))
            .collect();
        s.command(Command::Blocks {
            generation: a.generation,
            blocks: ins,
        });
    }
}

/// Tell the overlay a stand-in is showing, and why (once until they are all
/// replaced).
fn stand_in_notice(s: &Shared, a: &mut AreaState, reason: &str) {
    if a.notice {
        return;
    }
    a.notice = true;
    let message = if reason.starts_with("no first token") {
        "The translator is slow: the built-in one stands in until it answers"
    } else {
        "The translator cannot be reached: the built-in one stands in until it can"
    };
    s.command(Command::Error {
        message: message.into(),
    });
}

/// The notice follows the stand-ins on screen: it goes when the last one
/// leaves, and comes back with one. A stand-in off screen is not asked for
/// again until it returns, and lyrics leave within a second, so on the real-card PC
/// the notice stayed after one slow answer while every later one was fast.
fn sync_notice(s: &Shared, a: &mut AreaState) {
    let reason = a
        .shown
        .iter()
        .find_map(|b| a.stand_ins.get(&b.key).and_then(|st| st.reason.clone()));
    match reason {
        Some(r) => stand_in_notice(s, a, &r),
        None => {
            if std::mem::take(&mut a.notice) {
                s.command(Command::Error {
                    message: String::new(),
                });
            }
        }
    }
}

/// How long a stand-in shows before the primary is asked again: `first`,
/// then three times longer each time, at most 2 minutes.
fn stand_in_wait(first: Duration, tries: u32) -> Duration {
    (first * 3u32.pow(tries.min(5))).min(Duration::from_secs(120))
}

/// Ask the primary alone for `key` again, until it answers, while the
/// stand-in is on screen; its answer replaces the stand-in and is
/// remembered. Off screen, the retry stops; a read that shows the text again
/// starts it again (`area`).
async fn retry_stand_in(ctx: Arc<Ctx>, key: String) {
    let s = &ctx.shared;
    loop {
        let (segment, wait) = {
            let a = lock(&ctx.area);
            let Some(st) = a.stand_ins.get(&key) else {
                return;
            };
            (
                st.segment.clone(),
                stand_in_wait(ctx.stand_in_retry, st.tries),
            )
        };
        tokio::time::sleep(wait).await;
        let generation = {
            let mut a = lock(&ctx.area);
            if !a.shown.iter().any(|b| b.key == key) {
                if let Some(st) = a.stand_ins.get_mut(&key) {
                    st.retrying = false;
                }
                return;
            }
            a.generation
        };
        let mut stream = ctx
            .session
            .retry_primary(Generation(generation), segment.clone());
        let mut answer = None;
        while let Some(item) = stream.next().await {
            match item {
                Ok(Delta::Done(c)) => {
                    answer = Some(c);
                    break;
                }
                Ok(Delta::Text(_)) => {}
                Err(e) => {
                    s.log
                        .write(json!({"event": "stand_in_retry_failed", "key": key,
                        "error": e.to_string()}));
                    break;
                }
            }
        }
        let mut a = lock(&ctx.area);
        match answer {
            Some(c) if c.fallback.is_none() && usable(&c) => {
                a.stand_ins.remove(&key);
                a.known.insert(key.clone(), c.text.clone());
                replace_text(s, &mut a, &key, &c.text);
                ctx.remember(ctx.key(&segment.text, segment.speaker.as_deref()), &c);
                ctx.log_completion(generation, None, &c, None);
                s.log
                    .write(json!({"event": "stand_in_replaced", "key": key, "text": c.text}));
                sync_notice(s, &mut a);
                return;
            }
            _ => {
                if let Some(st) = a.stand_ins.get_mut(&key) {
                    st.tries += 1;
                }
            }
        }
    }
}

/// Every block on screen has its translation: tell the overlay, once per
/// generation.
fn finish_if_done(s: &Shared, a: &mut AreaState) {
    let waiting = |k: &String| a.pending.contains_key(k) || a.typing.contains(k);
    if a.done || a.shown.iter().any(|b| waiting(&b.key)) {
        return;
    }
    a.done = true;
    s.command(Command::Done {
        generation: a.generation,
    });
    let all = a.texts.join("\n");
    debug_events::emit_with(Generation(a.generation), || Stage::TranslationDone {
        text: all,
    });
    s.log.write(
        json!({"event": "blocks_done", "generation": a.generation, "texts": a.texts,
        "ms": a.sent_at.map(|t| t.elapsed().as_secs_f64() * 1000.0)}),
    );
}

/// At most this many blocks, and this many characters, of the rest of the
/// screen go with each block: every block of a screen full of text carries
/// the others, so the cost grows with the square of the block count.
const SCREEN_NOTE_BLOCKS: usize = 12;
const SCREEN_NOTE_CHARS: usize = 400;

/// Only a block this short gets the rest of the screen: labels need it, and
/// a dialogue line has the conversation (block D) instead.
const SCREEN_NOTE_LABEL_CHARS: usize = 12;

/// The rest of the screen for the block `own`, in reading order: every other
/// block's text but its speaker's, which the line already carries as
/// `Name「…」`. Empty unless `own` is a short label.
fn rest_of_screen(sources: &[String], own: &str, speaker: Option<&str>) -> Vec<String> {
    if own.chars().filter(|c| !c.is_whitespace()).count() > SCREEN_NOTE_LABEL_CHARS {
        return Vec::new();
    }
    let (own, speaker) = (own.trim(), speaker.map(str::trim));
    let mut rest = Vec::new();
    let mut chars = 0;
    for s in sources {
        let s = s.trim();
        if s == own || Some(s) == speaker || s.is_empty() {
            continue;
        }
        chars += s.chars().count();
        if rest.len() == SCREEN_NOTE_BLOCKS || chars > SCREEN_NOTE_CHARS {
            break;
        }
        rest.push(s.to_string());
    }
    rest
}

/// The glossary entry `text` is exactly, ignoring brackets around it, a
/// trailing colon and every space.
fn glossary_name<'a>(names: &'a [GlossaryEntry], text: &str) -> Option<&'a str> {
    let squeeze = |s: &str| -> String { s.chars().filter(|c| !c.is_whitespace()).collect() };
    let t = squeeze(
        text.trim_matches(|c: char| c.is_whitespace() || "【】「」『』（）()[]：:".contains(c)),
    );
    if t.is_empty() {
        return None;
    }
    if let Some(e) = names.iter().find(|e| squeeze(&e.source) == t) {
        return Some(e.target.as_str());
    }
    // OCR misread one character of a name box (久遠寺雫 as 久遠寺雪 on the real-card
    // PC): the one entry of three or more characters within one edit.
    // Never a guess between two (桜井一葉 and 桜井二葉 for 桜井工葉).
    let chars: Vec<char> = t.chars().collect();
    let mut close = names.iter().filter(|e| {
        let s: Vec<char> = squeeze(&e.source).chars().collect();
        s.len() >= 3 && chars.len() >= 3 && track::edit_distance(&s, &chars) == 1
    });
    match (close.next(), close.next()) {
        (Some(e), None) => Some(e.target.as_str()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        SCREEN_NOTE_BLOCKS, built_in_notice, glossary_name, rest_of_screen, reusable,
        stand_in_allowed, tm_lookup,
    };
    use crate::{PipelineConfig, TranslatorChoice};
    use iwr_store::{TmKey, TranslationMemory};
    use iwr_translate::{GlossaryEntry, Tier};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    /// The built-in engine writes English only: with another target it says
    /// so, plainly, and points at the AI engines. An AI engine, or an English
    /// target, has nothing to say.
    #[test]
    fn the_built_in_engine_says_it_cannot_write_another_language() {
        let config = |t: &str, translator| PipelineConfig {
            target_language: t.into(),
            translator,
            ..PipelineConfig::default()
        };
        assert_eq!(
            built_in_notice(&config("en", TranslatorChoice::OpusMt)),
            None
        );
        assert_eq!(
            built_in_notice(&config("en-GB", TranslatorChoice::OpusMt)),
            None
        );
        for (tag, name) in [
            ("es", "Spanish"),
            ("pt", "Portuguese"),
            ("fr", "French"),
            ("de", "German"),
            ("ru", "Russian"),
        ] {
            let n = built_in_notice(&config(tag, TranslatorChoice::OpusMt)).unwrap();
            assert!(n.contains("translates into English only"), "{n}");
            assert!(
                n.contains(&format!("not {name}"))
                    && n.contains(&format!("For {name}, choose Online AI or Local AI")),
                "{n}"
            );
            assert_eq!(built_in_notice(&config(tag, TranslatorChoice::Echo)), None);
            assert!(
                !stand_in_allowed(&config(tag, TranslatorChoice::OpusMt)),
                "no English stand-in under {tag}"
            );
        }
        assert!(stand_in_allowed(&config("en", TranslatorChoice::OpusMt)));
    }

    /// A lookup waiting for another writer (up to 5 s) leaves the runtime
    /// free: on a one-thread runtime a timer still fires meanwhile, and the
    /// hit arrives once the writer is done. A lower tier's entry is no hit.
    #[test]
    fn a_busy_translation_memory_does_not_stall_the_runtime() {
        let dir = std::env::temp_dir().join(format!("iwr-tm-busy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("tm.sqlite");
        let tm = Arc::new(TranslationMemory::open(&path).unwrap());
        let key = TmKey::new("今日は", None, "any", "en");
        let lower = TmKey::new("明日は", None, "any", "en");
        tm.put(&key, "Hello", "claude-haiku-5-5").unwrap();
        tm.put(&lower, "Tomorrow is", "opus-mt").unwrap();
        // Another writer holds the write lock.
        let writer = rusqlite::Connection::open(&path).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let found = rt.block_on(async {
            let lookup = tokio::spawn(tm_lookup(tm.clone(), vec![key.clone(), lower], Tier::Llm));
            let t = Instant::now();
            tokio::time::sleep(Duration::from_millis(200)).await;
            let slept = t.elapsed();
            assert!(
                slept < Duration::from_secs(2),
                "the runtime stalled for {slept:?}"
            );
            assert!(!lookup.is_finished(), "the lookup waits for the writer");
            writer.execute_batch("ROLLBACK").unwrap();
            lookup.await.unwrap()
        });
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found.get(&key).map(String::as_str), Some("Hello"));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A real-card translation memory kept this for the hint bar 一選択ログ表示閉じる.
    #[test]
    fn a_remembered_comment_on_the_task_is_not_shown_again() {
        assert!(!reusable(
            "Okay, the translation is for the line after the screen note. The line after \
             </screen> is: \"一選択ログ表示閉じる\"."
        ));
        assert!(!reusable("  "));
        assert!(reusable("Select / Play voice / Close"));
        assert!(reusable("No way! Eek, the real deal!?"));
    }

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// The blocks OCR read from a rhythm game's pause dialog on a Switch.
    #[test]
    fn a_label_gets_the_rest_of_the_screen_but_its_speaker() {
        let pause = strings(&[
            "一時停止",
            "プレイを中断しますか？\n※プレイ途中のデータは破棄されます",
            "再開",
            "中断",
            "-ヘルプ",
            "選択決定",
        ]);
        assert_eq!(
            rest_of_screen(&pause, "中断", None),
            [
                "一時停止",
                "プレイを中断しますか？\n※プレイ途中のデータは破棄されます",
                "再開",
                "-ヘルプ",
                "選択決定"
            ]
        );
        // The question itself is no label: it goes alone.
        assert!(rest_of_screen(&pause, &pause[1], None).is_empty());
        // A line whose speaker is 一葉 does not get the name twice.
        let vn = strings(&["一葉", "行くぞ、二葉！", " ", "オート"]);
        assert_eq!(
            rest_of_screen(&vn, "行くぞ、二葉！", Some("一葉")),
            ["オート"]
        );
        assert_eq!(
            rest_of_screen(&vn, "一葉", None),
            ["行くぞ、二葉！", "オート"]
        );
        // A dialogue line goes with its conversation, not its screen.
        let long_line = strings(&[
            "一葉",
            "いいね。でも、その前に駅前の本屋に寄りたい。",
            "オート",
        ]);
        assert!(rest_of_screen(&long_line, &long_line[1], Some("一葉")).is_empty());
        assert!(rest_of_screen(&strings(&["一つ"]), "一つ", None).is_empty());
        // A screen full of text is capped.
        let many: Vec<String> = (0..40).map(|n| format!("項目{n}")).collect();
        assert_eq!(
            rest_of_screen(&many, "項目0", None).len(),
            SCREEN_NOTE_BLOCKS
        );
        let long = vec!["題".to_string(), "あ".repeat(300), "い".repeat(300)];
        assert_eq!(rest_of_screen(&long, "題", None).len(), 1);
    }

    #[test]
    fn a_name_box_matches_its_glossary_entry_however_it_is_spaced() {
        let names = [
            GlossaryEntry::new("桜井一葉", "Kazuha Sakurai", ""),
            GlossaryEntry::new("一葉", "Kazuha", ""),
        ];
        assert_eq!(glossary_name(&names, "桜井一葉"), Some("Kazuha Sakurai"));
        assert_eq!(glossary_name(&names, "桜井 一葉"), Some("Kazuha Sakurai"));
        assert_eq!(glossary_name(&names, "【一葉】"), Some("Kazuha"));
        assert_eq!(glossary_name(&names, "一葉："), Some("Kazuha"));
        assert_eq!(glossary_name(&names, "一葉、行くぞ"), None);
        assert_eq!(glossary_name(&names, "  "), None);
    }

    /// A name box OCR misread by one character still gets its name; two
    /// names that close are no guess.
    #[test]
    fn a_name_box_one_character_off_gets_the_one_close_name() {
        let names = [
            GlossaryEntry::new("久遠寺雫", "Shizuku Kuonji", ""),
            GlossaryEntry::new("桜井一葉", "Kazuha Sakurai", ""),
            GlossaryEntry::new("桜井二葉", "Futaba Sakurai", ""),
            GlossaryEntry::new("一葉", "Kazuha", ""),
            GlossaryEntry::new("二葉", "Futaba", ""),
        ];
        assert_eq!(glossary_name(&names, "久遠寺雪"), Some("Shizuku Kuonji"));
        assert_eq!(glossary_name(&names, "桜井工葉"), None, "Kazuha or Futaba");
        assert_eq!(
            glossary_name(&names, "三葉"),
            None,
            "two letters: exact only"
        );
        assert_eq!(glossary_name(&names, "桜井二葉"), Some("Futaba Sakurai"));
    }
}
