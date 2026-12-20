//! The one Local AI the app has: which way it runs (iwannaread starts
//! llama-server, an Ollama, a server already running), where it stands, and
//! the address the translator should use.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::runtime;
use crate::server::{self, Managed};
use crate::speed::{self, Flavour, Report};
use crate::{detect, devices};

/// Which way, with what the user chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Way {
    /// iwannaread starts its llama-server on this model file.
    Managed { model: PathBuf },
    /// An Ollama (`url` is its address, e.g. `http://127.0.0.1:11434`).
    Ollama { url: String, model: String },
    /// A server already running: `url` is its OpenAI-style base (`…/v1`).
    Server { url: String, model: String },
}

impl Way {
    /// How the user would name it.
    pub fn label(&self) -> &'static str {
        match self {
            Way::Managed { .. } => "run by iwannaread",
            Way::Ollama { .. } => "Ollama",
            Way::Server { .. } => "a server already running",
        }
    }
}

/// Where Local AI stands.
#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    /// Not chosen (another engine is in use).
    Off,
    /// Starting, loading the model or waiting for the server.
    Starting,
    /// The model is answering the speed check.
    Checking,
    /// Translating.
    Ready,
    /// It died once and is being started again.
    Restarting(String),
    /// It cannot run; the reason is in plain words.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub phase: Phase,
    pub way: Option<Way>,
    /// The base URL requests go to, while ready.
    pub url: Option<String>,
    /// The model's name in requests.
    pub model: String,
    pub flavour: Flavour,
    pub speed: Option<Report>,
    /// The server's process id when iwannaread runs it.
    pub pid: Option<u32>,
    /// After `Failed`: whether trying again can help (a stopped server can be
    /// started again; a PC with no graphics card stays that way).
    pub retry_helps: bool,
    /// iwannaread's server runs on the processor: this PC has no usable
    /// graphics card, and the model is the one that is fine without (ADR 0004).
    pub on_processor: bool,
}

impl Status {
    fn off() -> Self {
        Self {
            phase: Phase::Off,
            way: None,
            url: None,
            model: String::new(),
            flavour: Flavour::Llama,
            speed: None,
            pid: None,
            retry_helps: false,
            on_processor: false,
        }
    }

    /// A line for the notice while the built-in engine stands in.
    pub fn waiting_text(&self) -> Option<String> {
        match &self.phase {
            Phase::Starting => Some(format!("Local AI is starting… {BUILT_IN_UNTIL_THEN}")),
            Phase::Checking => Some(format!(
                "Local AI is starting: a short speed check… {BUILT_IN_UNTIL_THEN}"
            )),
            Phase::Restarting(_) => Some(format!(
                "Local AI stopped working; starting it again… {BUILT_IN_UNTIL_THEN}"
            )),
            Phase::Failed(why) if self.retry_helps => Some(format!(
                "Local AI is not available: {why}. Translating with the built-in engine. \
Settings, under Engine, has Try again."
            )),
            Phase::Failed(why) => Some(format!(
                "Local AI is not available: {why}. Translating with the built-in engine."
            )),
            Phase::Off | Phase::Ready => None,
        }
    }
}

/// Said after a status that the built-in engine stands in for.
const BUILT_IN_UNTIL_THEN: &str = "Translating with the built-in engine until then.";

/// A sentence for the user about why llama-server stopped; the log has the rest.
fn plain_server_reason(reason: &str) -> &'static str {
    if reason.contains("did not answer") {
        "the model took too long to load"
    } else if reason.contains("stopped") {
        "the model server stopped working"
    } else {
        "the model server could not be started"
    }
}

/// What happened; the app re-reads the status on each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Changed,
}

struct Inner {
    /// Bumped on every activation: older threads see it and stop.
    epoch: u64,
    status: Status,
    server: Option<Managed>,
    watching: Option<Arc<AtomicBool>>,
    /// Bytes of llama-server's own download so far and in all, while it runs.
    engine: Option<(u64, u64)>,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Manager {
    inner: Arc<Mutex<Inner>>,
    notify: Arc<dyn Fn(Notice) + Send + Sync>,
    log_dir: PathBuf,
    /// Where the engine comes from when none is installed: the pin for this machine unless a
    /// test names a small archive ([`Manager::with_engine_source`]).
    engine_source: Option<(runtime::Asset, String)>,
}

impl Manager {
    pub fn new(log_dir: PathBuf, notify: impl Fn(Notice) + Send + Sync + 'static) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                epoch: 0,
                status: Status::off(),
                server: None,
                watching: None,
                engine: None,
            })),
            notify: Arc::new(notify),
            log_dir,
            engine_source: None,
        }
    }

    /// Download llama-server from `url` (an archive of `asset`'s kind, hash and size) instead of
    /// the pinned release: for tests.
    #[must_use]
    pub fn with_engine_source(mut self, asset: runtime::Asset, url: String) -> Self {
        self.engine_source = Some((asset, url));
        self
    }

    /// While Local AI downloads its own llama-server (the first start on Windows and macOS):
    /// bytes done and in all. The status is `Starting` meanwhile, and a [`Notice::Changed`]
    /// comes with each step of about a megabyte.
    pub fn engine_progress(&self) -> Option<(u64, u64)> {
        self.lock().engine
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn status(&self) -> Status {
        let mut s = self.lock().status.clone();
        if let Some(m) = &self.lock().server {
            s.pid = m.pid();
        }
        s
    }

    /// Where the translator should send requests now: flavour, base URL, model.
    pub fn endpoint(&self) -> Option<(Flavour, String, String)> {
        let g = self.lock();
        match (&g.status.phase, &g.status.url) {
            (Phase::Ready | Phase::Checking, Some(u)) => {
                Some((g.status.flavour, u.clone(), g.status.model.clone()))
            }
            _ => None,
        }
    }

    fn set(&self, epoch: u64, f: impl FnOnce(&mut Status)) -> bool {
        {
            let mut g = self.lock();
            if g.epoch != epoch {
                return false;
            }
            f(&mut g.status);
        }
        (self.notify)(Notice::Changed);
        true
    }

    /// Stops whatever runs and forgets it. Quiet: no notice.
    pub fn deactivate(&self) {
        let (server, watching) = {
            let mut g = self.lock();
            g.epoch += 1;
            g.status = Status::off();
            g.engine = None;
            (g.server.take(), g.watching.take())
        };
        if let Some(w) = watching {
            w.store(true, Ordering::SeqCst);
        }
        // Dropping stops the child and waits for it.
        drop(server);
    }

    /// Starts `way`; returns at once, the status follows.
    pub fn activate(&self, way: Way) {
        self.deactivate();
        let epoch = self.lock().epoch;
        let (model, flavour) = match &way {
            Way::Managed { model } => (
                model
                    .file_stem()
                    .map_or_else(|| "local".into(), |s| s.to_string_lossy().into_owned()),
                Flavour::Llama,
            ),
            Way::Ollama { model, .. } => (model.clone(), Flavour::Ollama),
            Way::Server { model, .. } => (model.clone(), Flavour::Llama),
        };
        self.set(epoch, |s| {
            *s = Status {
                phase: Phase::Starting,
                way: Some(way.clone()),
                model,
                flavour,
                ..Status::off()
            };
        });
        let me = self.clone();
        let spawned = std::thread::Builder::new()
            .name("iwr-local-ai".into())
            .spawn(move || me.bring_up(epoch, way));
        if let Err(e) = spawned {
            self.fail(epoch, format!("cannot start a thread: {e}"));
        }
    }

    /// Fail with a sentence for the user; the technical `detail` goes to the log only.
    fn fail_detail(&self, epoch: u64, why: &str, detail: &str) {
        tracing::warn!(%detail, "local AI: {why}");
        self.fail(epoch, why.to_owned());
    }

    fn fail(&self, epoch: u64, why: String) {
        self.fail_with(epoch, why, true);
    }

    /// A failure that trying again cannot change (no graphics card, no llama-server, a bad file).
    fn fail_final(&self, epoch: u64, why: String) {
        self.fail_with(epoch, why, false);
    }

    fn fail_with(&self, epoch: u64, why: String, retry_helps: bool) {
        tracing::warn!(%why, "local AI cannot run");
        self.set(epoch, |s| {
            s.phase = Phase::Failed(why);
            s.url = None;
            s.retry_helps = retry_helps;
        });
    }

    fn bring_up(&self, epoch: u64, way: Way) {
        match way {
            Way::Managed { model } => self.bring_up_managed(epoch, model),
            Way::Ollama { url, model } => self.bring_up_ollama(epoch, url, model),
            Way::Server { url, model } => self.bring_up_server(epoch, url, model),
        }
    }

    /// No llama-server is installed: download the one for this machine ([`runtime::ensure`]),
    /// keeping `engine_progress` and the notices current. `Ok(None)`: a newer activation
    /// replaced this one while it downloaded. `Err`: the sentence for the user, and whether
    /// trying again can help.
    fn download_engine(&self, epoch: u64) -> Result<Option<PathBuf>, (String, bool)> {
        let (asset, url) = match &self.engine_source {
            Some((a, u)) => (*a, u.clone()),
            None => match runtime::asset() {
                Some(a) => (a, runtime::url(&a)),
                None => return Err(("this install has no llama-server".into(), false)),
            },
        };
        let base = runtime::base_dir().ok_or_else(|| {
            (
                format!(
                    "{} has no folder to keep the Local AI engine in",
                    iwr_core::words::this_pc()
                ),
                false,
            )
        })?;
        tracing::info!(asset = asset.name, "local AI: downloading llama-server");
        self.set(epoch, |s| s.phase = Phase::Starting);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| (format!("cannot start the download: {e}"), true))?;
        let mut notified = 0u64;
        let found = rt.block_on(runtime::fetch_into(
            &base,
            &asset,
            &url,
            &mut |done, total| {
                let step = done / (1 << 20);
                if step != notified || done == total {
                    notified = step;
                    let mut g = self.lock();
                    if g.epoch == epoch {
                        g.engine = Some((done, total));
                        drop(g);
                        (self.notify)(Notice::Changed);
                    }
                }
            },
        ));
        let mut g = self.lock();
        if g.epoch != epoch {
            return Ok(None);
        }
        g.engine = None;
        drop(g);
        (self.notify)(Notice::Changed);
        found.map(Some).map_err(|why| (why, true))
    }

    fn bring_up_managed(&self, epoch: u64, model: PathBuf) {
        let size = match std::fs::metadata(&model) {
            Ok(m) => m.len(),
            Err(_) => {
                return self.fail_final(
                    epoch,
                    format!("the model file {} is not there", model.display()),
                );
            }
        };
        if !is_gguf(&model) {
            return self.fail_final(
                epoch,
                format!("{} is not a model file iwannaread can run", model.display()),
            );
        }
        let binary = match server::find_server() {
            Some(b) => b,
            // A server named by the environment that is not there is the person's mistake: no download.
            None if std::env::var_os(server::SERVER_ENV).is_some() => {
                return self.fail_final(epoch, "this install has no llama-server".into());
            }
            None => match self.download_engine(epoch) {
                Ok(Some(b)) => b,
                Ok(None) => return, // another start took over meanwhile
                Err((why, retry_helps)) => return self.fail_with(epoch, why, retry_helps),
            },
        };
        let found = match devices::list(Some(&binary)) {
            Ok(d) => d,
            Err(e) => {
                return self.fail_detail(
                    epoch,
                    "iwannaread could not look at the graphics card",
                    &e,
                );
            }
        };
        let file_name = model
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let placement = match devices::place(&found, &file_name, size) {
            Ok(p) => p,
            // No card at all stays so; a card that is too full may have room later.
            Err(r) => return self.fail_with(epoch, r.why, r.retry_helps),
        };
        let _ = std::fs::create_dir_all(&self.log_dir);
        let mut spec = server::Spec::new(binary, model, self.log_dir.join("llama-server.log"));
        if placement == devices::Placement::Processor {
            tracing::info!(
                "local AI: no usable graphics card, the small model runs on the processor"
            );
            spec = spec.on_processor();
            self.set(epoch, |s| s.on_processor = true);
        }
        let me = self.clone();
        let started = Managed::start(spec, move |ev| me.on_server_event(epoch, ev));
        match started {
            Ok(m) => {
                let mut g = self.lock();
                if g.epoch == epoch {
                    g.server = Some(m);
                } // else: dropped, which stops it
            }
            Err(e) => self.fail_detail(epoch, "the model server could not be started", &e),
        }
    }

    fn on_server_event(&self, epoch: u64, ev: server::Event) {
        match ev {
            server::Event::Ready { url } => self.ready(epoch, url),
            server::Event::Restarting { reason } => {
                self.set(epoch, |s| {
                    s.phase = Phase::Restarting(reason);
                    s.url = None;
                });
            }
            server::Event::Failed { reason } => {
                self.fail_detail(epoch, plain_server_reason(&reason), &reason);
            }
        }
    }

    /// The server answers: the speed check, then ready.
    fn ready(&self, epoch: u64, url: String) {
        let (flavour, model) = {
            let g = self.lock();
            (g.status.flavour, g.status.model.clone())
        };
        // Requests may flow during the check; the pipeline restarts on it.
        if !self.set(epoch, |s| {
            s.phase = Phase::Checking;
            s.url = Some(url.clone());
        }) {
            return;
        }
        let me = self.clone();
        let _ = std::thread::Builder::new()
            .name("iwr-speed-check".into())
            .spawn(move || {
                let report =
                    std::panic::catch_unwind(|| speed::run_blocking(flavour, &url, &model))
                        .unwrap_or_else(|_| Err("the speed check crashed".into()));
                match report {
                    Ok(r) => {
                        tracing::info!(line_p50_ms = r.line_p50_ms, "local AI speed check");
                        me.set(epoch, |s| {
                            s.speed = Some(r);
                            s.phase = Phase::Ready;
                        });
                    }
                    Err(e) => me.fail(epoch, format!("the speed check failed: {e}")),
                }
            });
    }

    /// Runs the speed check again (Settings' button).
    pub fn recheck_speed(&self) {
        let (epoch, st) = {
            let g = self.lock();
            (g.epoch, g.status.clone())
        };
        let Some(url) = st.url.filter(|_| st.phase == Phase::Ready) else {
            return;
        };
        let me = self.clone();
        self.set(epoch, |s| s.phase = Phase::Checking);
        let _ = std::thread::Builder::new()
            .name("iwr-speed-check".into())
            .spawn(move || {
                match std::panic::catch_unwind(|| speed::run_blocking(st.flavour, &url, &st.model))
                    .unwrap_or_else(|_| Err("the speed check crashed".into()))
                {
                    Ok(r) => {
                        me.set(epoch, |s| {
                            s.speed = Some(r);
                            s.phase = Phase::Ready;
                        });
                    }
                    Err(e) => me.fail(epoch, format!("the speed check failed: {e}")),
                }
            });
    }

    fn bring_up_server(&self, epoch: u64, url: String, model: String) {
        match detect::list_models(&url, None) {
            Err(e) => self.fail_detail(
                epoch,
                &format!("nothing usable answers at {url}"),
                &e.to_string(),
            ),
            Ok(models) if models.is_empty() => {
                self.fail(epoch, format!("the server at {url} has no model loaded"));
            }
            Ok(models) => {
                // A server with one model answers to any name; a list is
                // checked so a wrong name fails here, not on every line.
                if !model.is_empty() && models.len() > 1 && !models.contains(&model) {
                    return self.fail(
                        epoch,
                        format!("the server at {url} has no model called {model}"),
                    );
                }
                if model.is_empty() {
                    self.set(epoch, |s| s.model = models[0].clone());
                }
                self.watch(epoch, WatchKind::Server(url.clone()));
                self.ready(epoch, url);
            }
        }
    }

    fn bring_up_ollama(&self, epoch: u64, url: String, model: String) {
        let have = match detect::ollama(&url) {
            Ok(m) => m,
            Err(e) => {
                return self.fail_detail(
                    epoch,
                    &format!("Ollama does not answer at {url}"),
                    &e.to_string(),
                );
            }
        };
        if !have
            .iter()
            .any(|m| m.name == model || m.name.strip_suffix(":latest") == Some(&model))
        {
            return self.fail(epoch, format!("Ollama has no model called {model}"));
        }
        if let Err(e) = detect::ollama_keep_loaded(&url, &model, "30m") {
            return self.fail_detail(
                epoch,
                &format!("Ollama could not load {model}"),
                &e.to_string(),
            );
        }
        self.watch(epoch, WatchKind::Ollama(url.clone(), model));
        self.ready(epoch, http_join(&url, "v1"));
    }

    /// Checks every few seconds that a server we do not own still answers;
    /// Ollama also gets its keep-alive renewed.
    fn watch(&self, epoch: u64, kind: WatchKind) {
        let stop = Arc::new(AtomicBool::new(false));
        {
            let mut g = self.lock();
            if g.epoch != epoch {
                return;
            }
            g.watching = Some(stop.clone());
        }
        let me = self.clone();
        let _ = std::thread::Builder::new()
            .name("iwr-local-watch".into())
            .spawn(move || {
                let (mut misses, mut ticks) = (0, 0u32);
                loop {
                    for _ in 0..30 {
                        if stop.load(Ordering::SeqCst) {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    ticks += 1;
                    let alive = match &kind {
                        WatchKind::Server(u) => detect::list_models(u, None).is_ok(),
                        WatchKind::Ollama(u, m) => {
                            // Every 4 minutes: Ollama unloads after 5 idle ones by default.
                            if ticks.is_multiple_of(80) {
                                let _ = detect::ollama_keep_loaded(u, m, "30m");
                            }
                            detect::ollama(u).is_ok()
                        }
                    };
                    misses = if alive { 0 } else { misses + 1 };
                    if misses >= 2 {
                        let what = match &kind {
                            WatchKind::Server(u) => format!("the server at {u} stopped answering"),
                            WatchKind::Ollama(..) => "Ollama stopped answering".to_owned(),
                        };
                        me.fail(epoch, what);
                        return;
                    }
                }
            });
    }
}

enum WatchKind {
    Server(String),
    Ollama(String, String),
}

fn http_join(base: &str, more: &str) -> String {
    crate::http::Url::join(base, more)
}

/// A file starting with GGUF's magic number.
pub fn is_gguf(path: &std::path::Path) -> bool {
    use std::io::Read;
    let mut magic = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_ok()
        && &magic == b"GGUF"
}
