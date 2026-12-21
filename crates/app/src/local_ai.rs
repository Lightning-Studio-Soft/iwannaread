//! The app's one Local AI (`iwr-local-ai`): which way the saved engine asks
//! for, starting and stopping it, what the pipeline should talk to, and what
//! Settings shows about it. docs/phase2/local-ai.md.

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};

use iwr_core::words::this_pc;
use iwr_local_ai::{Flavour, Manager, Notice, Phase, Way};
use iwr_pipeline::TranslatorChoice;
use iwr_store::{Engine, LocalWay};

use crate::overlay::OverlayEvent;

/// Where an old `engine = "local"` (a user-run server) listens when
/// `advanced.openai_compatible_url` says nothing.
pub const DEFAULT_SERVER_URL: &str = "http://127.0.0.1:18473/v1";

static MANAGER: OnceLock<Manager> = OnceLock::new();
static EVENTS: Mutex<Option<Sender<OverlayEvent>>> = Mutex::new(None);

/// Where the app tells the pipeline's thread that Local AI changed.
pub fn connect(events: Sender<OverlayEvent>) {
    if let Ok(mut g) = EVENTS.lock() {
        *g = Some(events);
    }
}

pub fn manager() -> &'static Manager {
    MANAGER.get_or_init(|| {
        let logs = iwr_store::paths::data_dir()
            .map(|d| d.join("logs"))
            .unwrap_or_else(std::env::temp_dir);
        Manager::new(logs, |Notice::Changed| {
            if let Ok(g) = EVENTS.lock()
                && let Some(tx) = g.as_ref()
            {
                let _ = tx.send(OverlayEvent::LocalAi);
            }
        })
    })
}

/// The way the saved engine asks for, if it asks for one and has a model.
/// `legacy_url` is the old `local` engine's server.
pub fn way_for(engine: &Engine, legacy_url: &str) -> Option<Way> {
    match engine {
        Engine::Local { model } => Some(Way::Server {
            url: legacy_url.to_owned(),
            model: model.clone(),
        }),
        Engine::LocalAi { way, model, url }
            if model.trim().is_empty() && !(*way == LocalWay::Server && url.is_some()) =>
        {
            None
        }
        Engine::LocalAi { way, model, url } => Some(match way {
            LocalWay::Managed => Way::Managed {
                model: PathBuf::from(model),
            },
            LocalWay::Ollama => Way::Ollama {
                url: url.clone().unwrap_or_else(|| {
                    iwr_local_ai::detect::ollama_url(std::env::var("OLLAMA_HOST").ok().as_deref())
                }),
                model: model.clone(),
            },
            LocalWay::Server => Way::Server {
                url: url.clone().unwrap_or_else(|| legacy_url.to_owned()),
                model: model.clone(),
            },
        }),
        _ => None,
    }
}

/// The translator for a Local AI engine: starts what is not running yet,
/// and says in plain words why it cannot translate yet.
pub fn translator(engine: &Engine, legacy_url: &str) -> Result<TranslatorChoice, String> {
    let Some(way) = way_for(engine, legacy_url) else {
        manager().deactivate();
        return Err(
            "Local AI has no model yet: choose one in Settings, under Engine. \
             Translating with the built-in engine until then."
                .into(),
        );
    };
    let m = manager();
    if m.status().way.as_ref() != Some(&way) {
        m.activate(way);
    }
    if let Some((flavour, url, model)) = m.endpoint() {
        return Ok(match flavour {
            Flavour::Llama => TranslatorChoice::Llama { url, model },
            Flavour::Ollama => TranslatorChoice::Ollama { url, model },
        });
    }
    if let Some(text) = engine_download_text(m) {
        return Err(downloading_notice(&text));
    }
    Err(m.status().waiting_text().unwrap_or_else(|| {
        "Local AI is starting… Translating with the built-in engine until then.".into()
    }))
}

/// The overlay's notice while llama.cpp's server downloads. It starts with
/// "Local AI" and says what translates meanwhile, so `run` shows it as it is
/// (before, it read "Local AI is not available: Downloading llama.cpp's
/// server: 8 of 39 MB… Translating with the built-in engine until then.
/// Translating with the built-in engine until then.").
pub(crate) fn downloading_notice(progress: &str) -> String {
    format!("Local AI is starting: {progress} Translating with the built-in engine until then.")
}

/// While `Manager` downloads llama.cpp's server (Windows and macOS, first
/// start): how far it got, in plain words.
fn engine_download_text(m: &Manager) -> Option<String> {
    if !matches!(m.status().phase, Phase::Starting) {
        return None;
    }
    let (done, total) = m.engine_progress()?;
    let mb = |b: u64| b.div_ceil(1_000_000);
    Some(format!(
        "Downloading llama.cpp's server: {} of {} MB…",
        mb(done),
        mb(total)
    ))
}

/// Another engine is chosen: stop what ran.
pub fn release() {
    if MANAGER.get().is_some() {
        manager().deactivate();
    }
}

/// The app is closing: no llama-server outlives it.
pub fn shutdown() {
    release();
}

fn phase_id(p: &Phase) -> &'static str {
    match p {
        Phase::Off => "off",
        Phase::Starting => "starting",
        Phase::Checking => "checking",
        Phase::Ready => "ready",
        Phase::Restarting(_) => "restarting",
        Phase::Failed(_) => "failed",
    }
}

/// For `ctl status`.
pub fn status_json() -> Option<serde_json::Value> {
    let m = MANAGER.get()?;
    let mut v = status_to_json(&m.status());
    // The server's first-start download (Windows, macOS): bytes so far and
    // in all, and the line Settings shows for it.
    if let Some(o) = v.as_object_mut() {
        o.insert(
            "engine_progress".into(),
            m.engine_progress().map(|(d, t)| [d, t]).into(),
        );
        o.insert("engine_download".into(), engine_download_text(m).into());
    }
    Some(v)
}

fn status_to_json(st: &iwr_local_ai::Status) -> serde_json::Value {
    serde_json::json!({
        "phase": phase_id(&st.phase),
        "way": st.way.as_ref().map(|w| match w {
            Way::Managed { .. } => "managed",
            Way::Ollama { .. } => "ollama",
            Way::Server { .. } => "server",
        }),
        "model": st.model,
        "url": st.url,
        "pid": st.pid,
        "on_processor": st.on_processor,
        "retry_helps": matches!(st.phase, Phase::Failed(_)).then_some(st.retry_helps),
        "reason": st.waiting_text().filter(|_| matches!(st.phase, Phase::Failed(_) | Phase::Restarting(_))),
        "speed": st.speed.as_ref().map(|r| serde_json::json!({
            "line_p50_ms": r.line_p50_ms,
            "line_p95_ms": r.line_p95_ms,
            "first_text_p50_ms": r.first_text_p50_ms,
            "cold_ms": r.cold_ms,
            "slow": r.slow(),
            "loadavg": r.loadavg,
            "summary": r.summary(),
        })),
    })
}

/// What Settings shows under the Local AI choice: one plain line.
pub fn status_line() -> String {
    let Some(m) = MANAGER.get() else {
        return String::new();
    };
    let st = m.status();
    match &st.phase {
        Phase::Off => String::new(),
        Phase::Starting if m.engine_progress().is_some() => {
            engine_download_text(m).unwrap_or_default()
        }
        Phase::Ready => {
            let speed = st
                .speed
                .as_ref()
                .map_or_else(String::new, |r| format!(" {}", r.summary()));
            let place = if st.on_processor {
                format!(" It runs on {}'s processor.", this_pc())
            } else {
                String::new()
            };
            format!("Ready.{speed}{place}")
        }
        _ => st.waiting_text().unwrap_or_default(),
    }
}

/// Whether the speed check found it slow (Settings offers the built-in engine then).
pub fn slow() -> bool {
    MANAGER
        .get()
        .and_then(|m| m.status().speed)
        .is_some_and(|r| r.slow())
}

pub fn recheck_speed() {
    if let Some(m) = MANAGER.get() {
        m.recheck_speed();
    }
}

/// What this PC offers, found by asking (blocking: run it off the UI thread).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    /// Model files on disk: path, label, bytes.
    pub files: Vec<(String, String, u64)>,
    /// No llama-server here yet, but this OS has a pinned build that the
    /// first start downloads (`iwr_local_ai::runtime`): its size in bytes.
    pub engine_download: Option<u64>,
    /// Why "iwannaread runs it" is unavailable, if it is.
    pub managed_reason: Option<String>,
    /// This PC's graphics devices, when llama-server could be asked (marks what fits).
    pub devices: Option<Vec<iwr_local_ai::devices::GpuDevice>>,
    /// Models downloaded from Hugging Face: path, a plain label, bytes.
    pub hf_models: Vec<(String, String, u64)>,
    /// Ollama's address and installed models, if it answers.
    pub ollama: Option<(String, Vec<String>)>,
    /// Servers answering on the usual ports: label, base URL, model ids.
    pub servers: Vec<(String, String, Vec<String>)>,
}

impl Found {
    /// This PC has no usable graphics card (none, or only a software renderer):
    /// Local AI runs only the small model, on the processor.
    pub fn no_card(&self) -> bool {
        self.devices
            .as_deref()
            .is_some_and(|d| iwr_local_ai::devices::best(d).is_none())
    }
}

pub fn detect(own_server: Option<&str>) -> Found {
    // `HOME` is unset on Windows; the standard library reads the profile there.
    let home = std::env::home_dir();
    let hf = std::env::var_os("HF_HOME").map(PathBuf::from);
    let places = iwr_local_ai::files::usual_places(
        home.as_deref(),
        hf.as_deref(),
        iwr_models::default_models_dir().as_deref(),
    );
    let files = iwr_local_ai::files::list(&places)
        .into_iter()
        .filter(|f| iwr_local_ai::is_gguf(&f.path))
        .map(|f| {
            (
                f.path.to_string_lossy().into_owned(),
                format!("{} ({})", f.name(), f.source),
                f.bytes,
            )
        })
        .collect();
    let server = iwr_local_ai::server::find_server();
    let mut devices = None;
    let managed_reason = match &server {
        // Windows and macOS: `Manager` downloads the pinned build on the
        // first start, so a missing server is not a blocker there.
        None if iwr_local_ai::runtime::asset().is_some() => None,
        None => Some("this install has no llama-server".to_owned()),
        Some(s) => match iwr_local_ai::devices::list(Some(s)) {
            // No usable card is not a reason: the small model runs on the processor
            // (`devices::place`); any other is refused when it is chosen.
            Ok(d) => {
                devices = Some(d);
                None
            }
            Err(e) => Some(e),
        },
    };
    let ourl = iwr_local_ai::detect::ollama_url(std::env::var("OLLAMA_HOST").ok().as_deref());
    let ollama = iwr_local_ai::detect::ollama(&ourl)
        .ok()
        .map(|m| (ourl, m.into_iter().map(|m| m.name).collect()));
    let extra: Vec<String> = own_server.map(str::to_owned).into_iter().collect();
    let servers = iwr_local_ai::detect::probe(&extra, &iwr_local_ai::detect::USUAL_PORTS)
        .into_iter()
        .map(|f| (f.name, f.base_url, f.models))
        .collect();
    Found {
        files,
        engine_download: server
            .is_none()
            .then(iwr_local_ai::runtime::asset)
            .flatten()
            .map(|a| a.size),
        managed_reason,
        devices,
        hf_models: crate::hf::downloaded(),
        ollama,
        servers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "http://127.0.0.1:18473/v1";

    fn status(phase: Phase, on_processor: bool, retry_helps: bool) -> iwr_local_ai::Status {
        iwr_local_ai::Status {
            phase,
            way: Some(Way::Managed {
                model: "/m/Hy-MT3-1.8B-Q4_K_M.gguf".into(),
            }),
            url: None,
            model: "Hy-MT3-1.8B-Q4_K_M".into(),
            flavour: Flavour::Llama,
            speed: None,
            pid: None,
            retry_helps,
            on_processor,
        }
    }

    /// `ctl status`: a PC with no card says the model runs on the processor, a
    /// refused model says why and that trying again cannot help, a card as before.
    #[test]
    fn the_status_json_says_where_the_model_runs() {
        let speed = iwr_local_ai::Report {
            model: "Hy-MT3-1.8B-Q4_K_M".into(),
            lines: 8,
            first_text_p50_ms: 12,
            line_p50_ms: 400,
            line_p95_ms: 900,
            cold_ms: 2000,
            loadavg: String::new(),
            at: 0,
        };
        iwr_core::words::force_mac(Some(false));
        let mut ready = status(Phase::Ready, true, false);
        ready.speed = Some(speed);
        let j = status_to_json(&ready);
        assert_eq!(
            (j["phase"].as_str(), j["on_processor"].as_bool()),
            (Some("ready"), Some(true))
        );
        assert_eq!(j["speed"]["slow"], false);
        assert_eq!(
            j["speed"]["summary"],
            "A line takes 0.4 s on this PC (the first text in under 0.1 s)."
        );

        let refused = status(
            Phase::Failed("this PC has no graphics card, and only Hy-MT3 1.8B runs without one (on the processor)".into()),
            false,
            false,
        );
        let j = status_to_json(&refused);
        assert_eq!(
            (
                j["phase"].as_str(),
                j["on_processor"].as_bool(),
                j["retry_helps"].as_bool()
            ),
            (Some("failed"), Some(false), Some(false))
        );
        let why = j["reason"].as_str().unwrap();
        assert!(why.contains("only Hy-MT3 1.8B runs without one"), "{why}");
        assert!(!why.contains("Try again"));

        let card = status_to_json(&status(Phase::Ready, false, false));
        assert_eq!(card["on_processor"], false);
    }

    /// The real-card PC's engine is a user-run server, at its own URL, under its own model name.
    #[test]
    fn the_old_local_engine_is_the_running_server_way() {
        let w = way_for(
            &Engine::Local {
                model: "gemma4-12b".into(),
            },
            URL,
        );
        assert_eq!(
            w,
            Some(Way::Server {
                url: URL.into(),
                model: "gemma4-12b".into()
            })
        );
    }

    #[test]
    fn each_way_and_no_model() {
        let a = |way, model: &str, url: Option<&str>| Engine::LocalAi {
            way,
            model: model.into(),
            url: url.map(Into::into),
        };
        assert_eq!(
            way_for(&a(LocalWay::Managed, "/m/x.gguf", None), URL),
            Some(Way::Managed {
                model: "/m/x.gguf".into()
            })
        );
        assert_eq!(
            way_for(&a(LocalWay::Ollama, "q:1", Some("http://h:1")), URL),
            Some(Way::Ollama {
                url: "http://h:1".into(),
                model: "q:1".into()
            })
        );
        assert_eq!(
            way_for(&a(LocalWay::Server, "m", None), URL),
            Some(Way::Server {
                url: URL.into(),
                model: "m".into()
            })
        );
        assert_eq!(way_for(&a(LocalWay::Server, " ", None), URL), None);
        assert_eq!(way_for(&Engine::Online, URL), None);
    }
}

/// "Choose a model file…" on macOS: the system's Open panel. Like the other
/// systems' below it blocks until it is answered (run it off the UI thread)
/// and gives `None` when the user cancels.
#[cfg(target_os = "macos")]
pub use crate::mac::choose_model_file;

/// No file chooser on this system: the path can be typed in.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn choose_model_file() -> Option<String> {
    None
}

/// "Choose a model file…" on Windows: the system's Open dialog
/// (IFileOpenDialog, through rfd). `None` when the user cancels.
#[cfg(windows)]
pub fn choose_model_file() -> Option<String> {
    let mut dialog = rfd::FileDialog::new()
        .set_title("Choose a model file")
        .add_filter("Model files", &["gguf"]);
    // Where the recommended models are downloaded to, when it exists.
    if let Some(start) = iwr_models::default_models_dir().filter(|d| d.is_dir()) {
        dialog = dialog.set_directory(start);
    }
    // Owned by the settings sheet, which is topmost: an unowned dialog would
    // open under it.
    if let Some(sheet) = win_sheet::find() {
        dialog = dialog.set_parent(&sheet);
    }
    let path = dialog.pick_file()?;
    path.to_str().map(str::to_owned)
}

/// This process's visible settings sheet (the Win32 backend's
/// `IwrLayerSheet` window), as a parent for a dialog.
#[cfg(windows)]
mod win_sheet {
    use raw_window_handle::{
        DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle,
        Win32WindowHandle, WindowHandle,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, GetWindowThreadProcessId, IsWindowVisible,
    };

    pub struct Sheet(std::num::NonZeroIsize);

    pub fn find() -> Option<Sheet> {
        let class: Vec<u16> = "IwrLayerSheet\0".encode_utf16().collect();
        // SAFETY: takes nothing.
        let me = unsafe { GetCurrentProcessId() };
        let mut after = std::ptr::null_mut();
        loop {
            // SAFETY: top-level windows (null parent), after the last one
            // found; `class` is NUL-terminated.
            let h = unsafe {
                FindWindowExW(
                    std::ptr::null_mut(),
                    after,
                    class.as_ptr(),
                    std::ptr::null(),
                )
            };
            if h.is_null() {
                return None;
            }
            let mut pid = 0u32;
            // SAFETY: `h` is a window handle FindWindowExW returned; `pid` is ours.
            unsafe { GetWindowThreadProcessId(h, &mut pid) };
            // SAFETY: as above.
            if pid == me && unsafe { IsWindowVisible(h) } != 0 {
                return std::num::NonZeroIsize::new(h as isize).map(Sheet);
            }
            after = h;
        }
    }

    impl HasWindowHandle for Sheet {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let raw = RawWindowHandle::Win32(Win32WindowHandle::new(self.0));
            // SAFETY: the sheet lives while Settings is open, which is while
            // its "Choose a model file…" button can be pressed.
            Ok(unsafe { WindowHandle::borrow_raw(raw) })
        }
    }

    impl HasDisplayHandle for Sheet {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Ok(DisplayHandle::windows())
        }
    }
}

/// "Choose a model file…" on Linux.
#[cfg(target_os = "linux")]
pub fn choose_model_file() -> Option<String> {
    use ashpd::desktop::file_chooser::{FileFilter, SelectedFiles};
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    rt.block_on(async {
        let chosen = SelectedFiles::open_file()
            .title("Choose a model file")
            .accept_label("Use this model")
            .modal(true)
            .filter(FileFilter::new("Model files").glob("*.gguf"))
            .send()
            .await
            .ok()?
            .response()
            .ok()?;
        let uri = chosen.uris().first()?;
        file_uri_path(uri.as_str())
    })
}

/// The path in a `file://` URI, percent-decoded (the portal answers with one).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn file_uri_path(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let path = rest.find('/').map_or(rest, |i| &rest[i..]);
    let b = path.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = path
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// Whether Local AI has failed and trying again can help (Settings offers Try again).
pub fn failed() -> bool {
    MANAGER.get().is_some_and(|m| {
        let st = m.status();
        matches!(st.phase, Phase::Failed(_)) && st.retry_helps
    })
}

#[cfg(test)]
mod uri_tests {
    use super::file_uri_path;

    #[test]
    fn a_file_uri_becomes_a_path() {
        assert_eq!(
            file_uri_path("file:///home/a%20b/Qwen3-0.6B-Q4_K_M.gguf").as_deref(),
            Some("/home/a b/Qwen3-0.6B-Q4_K_M.gguf")
        );
        assert_eq!(file_uri_path("https://x/y"), None);
    }
}
