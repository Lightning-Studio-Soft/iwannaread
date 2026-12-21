//! Hugging Face in the app: the account (a token in the keyring, or OAuth in
//! the browser), and the model downloads that run while Settings is open.
//! The pieces that talk to the Hub are in `iwr_local_ai::{hf, hf_get, hf_auth}`;
//! this file keeps the token, runs the long jobs on threads and holds what
//! Settings shows about them (read on each tick). docs/phase2/local-ai.md.
//!
//! The token never goes to a log, a file or a message: it is read from the
//! keyring where it is used. Test hooks: `IWR_HF_ENDPOINT` (another Hub),
//! `IWR_HF_CLIENT_ID`, `IWR_BROWSER` (a program that gets the sign-in
//! address instead of the desktop's browser), `IWR_HF_MEMORY_KEYRING=1` (keep
//! the token in this process's memory: test sessions have no Secret Service).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use futures::future::{AbortHandle, Abortable};
use iwr_core::words::mac_or;
use iwr_local_ai::hf::{self, Hub, Repo, Token, block_on, size_text};
use iwr_local_ai::{hf_auth, hf_get};
use iwr_store::{SecretError, SecretStore};

/// Keyring entries (the "provider" of `SecretStore`).
pub const TOKEN: &str = "huggingface";
pub const REFRESH: &str = "huggingface-refresh";

static MEMORY: OnceLock<SecretStore> = OnceLock::new();

fn with_secrets<T>(f: impl FnOnce(&SecretStore) -> Result<T, SecretError>) -> Result<T, String> {
    let keyring = |e: SecretError| {
        format!(
            "{} did not take it: {e}",
            mac_or("Your Keychain", "The system keyring")
        )
    };
    if std::env::var_os("IWR_HF_MEMORY_KEYRING").is_some() {
        return f(MEMORY.get_or_init(SecretStore::in_memory)).map_err(keyring);
    }
    let s = SecretStore::platform().map_err(keyring)?;
    f(&s).map_err(keyring)
}

/// The saved token, if there is one.
pub fn token() -> Option<Token> {
    with_secrets(|s| s.get(TOKEN))
        .ok()
        .flatten()
        .and_then(Token::new)
}

fn refresh_token() -> Option<Token> {
    with_secrets(|s| s.get(REFRESH))
        .ok()
        .flatten()
        .and_then(Token::new)
}

pub fn hub() -> Result<Hub, String> {
    Hub::new(&hf::endpoint(), token())
}

fn store_tokens(t: &hf_auth::Tokens) -> Result<(), String> {
    with_secrets(|s| {
        s.set(TOKEN, t.access.expose())?;
        match &t.refresh {
            Some(r) => s.set(REFRESH, r.expose()),
            None => s.delete(REFRESH).map(|_| ()),
        }
    })
}

/// Who is signed in (`Ok(None)`: nobody). A token that stopped working is
/// renewed with the refresh token when there is one.
pub fn account(client_id: Option<&str>) -> Result<Option<String>, String> {
    let Some(t) = token() else {
        return Ok(None);
    };
    let hub = Hub::new(&hf::endpoint(), Some(t))?;
    match block_on(hf_auth::whoami(&hub))? {
        Ok(name) => Ok(Some(name)),
        Err(e) if e.contains("did not accept") => {
            let renewed = client_id.zip(refresh_token()).and_then(|(cid, r)| {
                let hub = Hub::new(&hf::endpoint(), None).ok()?;
                block_on(hf_auth::refresh(&hub, cid, &r)).ok()?.ok()
            });
            let Some(new) = renewed else {
                return Err("Your Hugging Face sign-in no longer works. Sign in again.".into());
            };
            store_tokens(&new)?;
            let hub = Hub::new(&hf::endpoint(), Some(new.access))?;
            block_on(hf_auth::whoami(&hub))?.map(Some)
        }
        Err(e) => Err(e),
    }
}

/// Check a pasted token with Hugging Face, then keep it in the keyring.
pub fn save_token(entry: &str) -> Result<String, String> {
    let Some(t) = Token::new(entry) else {
        return Err("Paste an access token first.".into());
    };
    let hub = Hub::new(&hf::endpoint(), Some(t.clone()))?;
    let name = block_on(hf_auth::whoami(&hub))??;
    store_tokens(&hf_auth::Tokens {
        access: t,
        refresh: None,
    })?;
    Ok(name)
}

/// Sign out: both tokens are deleted from the keyring.
pub fn sign_out() -> Result<(), String> {
    with_secrets(|s| {
        s.delete(TOKEN)?;
        s.delete(REFRESH)?;
        Ok(())
    })
}

/// What a running or finished download looks like to Settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Download {
    pub label: String,
    pub done: u64,
    pub total: u64,
    pub line: String,
    /// `None` while it runs.
    pub end: Option<Result<PathBuf, String>>,
}

impl Download {
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.done as f64 / self.total as f64) as f32
        }
    }
}

/// A sign-in that is waiting for the user, or how it ended.
#[derive(Debug, Clone, PartialEq)]
pub struct SignIn {
    pub line: String,
    /// The device-code flow: what to type, and where.
    pub code: Option<(String, String)>,
    pub end: Option<Result<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Live {
    pub download: Option<Download>,
    pub sign_in: Option<SignIn>,
}

static LIVE: Mutex<Live> = Mutex::new(Live {
    download: None,
    sign_in: None,
});
static ABORT: Mutex<Option<AbortHandle>> = Mutex::new(None);
static CANCEL_SIGN_IN: AtomicBool = AtomicBool::new(false);
/// Set when a download finishes, taken once by the overlay (to pick the model).
static DOWNLOADED: Mutex<Option<PathBuf>> = Mutex::new(None);
static SIGNED_IN: Mutex<Option<String>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn live() -> Live {
    lock(&LIVE).clone()
}

pub fn take_downloaded() -> Option<PathBuf> {
    lock(&DOWNLOADED).take()
}

pub fn take_signed_in() -> Option<String> {
    lock(&SIGNED_IN).take()
}

pub fn downloading() -> bool {
    lock(&LIVE)
        .download
        .as_ref()
        .is_some_and(|d| d.end.is_none())
}

/// Download `repo`'s choice number `idx` on its own thread.
pub fn start_download(repo: Repo, idx: usize) -> Result<(), String> {
    start_download_as(repo, idx, None)
}

/// The same, naming it `name` in the progress line (a recommended model's plain name).
pub fn start_download_as(repo: Repo, idx: usize, name: Option<String>) -> Result<(), String> {
    if downloading() {
        return Err("A download is already running.".into());
    }
    let Some(choice) = repo.choices.get(idx).cloned() else {
        return Err("That file is not in the list.".into());
    };
    let root = iwr_models::default_models_dir().ok_or("no place to keep models")?;
    let hub = hub()?;
    let label = name.unwrap_or_else(|| {
        format!(
            "{} {}",
            repo.id.rsplit('/').next().unwrap_or(&repo.id),
            choice.label
        )
    });
    lock(&LIVE).download = Some(Download {
        label: label.clone(),
        done: 0,
        total: choice.bytes,
        line: format!("Starting the download of {label}…"),
        end: None,
    });
    let (handle, registration) = AbortHandle::new_pair();
    *lock(&ABORT) = Some(handle);
    std::thread::spawn(move || {
        let name = label.clone();
        let size = choice.bytes;
        let job = hf_get::download(&hub, &root, &repo, &choice, move |ev| {
            let mut g = lock(&LIVE);
            let Some(d) = g.download.as_mut() else { return };
            match ev {
                hf_get::Event::Bytes { done, total } => {
                    d.done = done;
                    d.total = total;
                    d.line = format!(
                        "Downloading {name}: {} of {} ({:.0}%)",
                        size_text(done),
                        size_text(total),
                        d.fraction() * 100.0
                    );
                }
                hf_get::Event::Waiting { secs, rate_limited } => {
                    d.line = hf_get::wait_text(secs, rate_limited);
                }
                hf_get::Event::Verifying => d.line = format!("Checking {name}…"),
            }
        });
        let result = block_on(Abortable::new(job, registration));
        *lock(&ABORT) = None;
        let end = match result {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err("Download stopped.".to_owned()),
            Err(e) => Err(e),
        };
        let mut g = lock(&LIVE);
        if let Some(d) = g.download.as_mut() {
            d.line = match &end {
                Ok(_) => format!("{} is ready ({}).", d.label, size_text(size)),
                Err(e) if e == "Download stopped." => {
                    "Stopped. What was downloaded is kept, and the next try goes on from there."
                        .to_owned()
                }
                Err(e) => e.clone(),
            };
            d.end = Some(end.clone());
        }
        if let Ok(p) = end {
            *lock(&DOWNLOADED) = Some(p);
        }
    });
    Ok(())
}

/// Drop the line of a download that has ended (its model was removed, so "is ready" would lie).
pub fn dismiss_finished_download() {
    let mut g = lock(&LIVE);
    if g.download.as_ref().is_some_and(|d| d.end.is_some()) {
        g.download = None;
    }
}

pub fn cancel_download() {
    if let Some(h) = lock(&ABORT).as_ref() {
        h.abort();
    }
}

fn set_sign_in(f: impl FnOnce(&mut SignIn)) {
    let mut g = lock(&LIVE);
    if let Some(s) = g.sign_in.as_mut() {
        f(s);
    }
}

/// Open `url` in the browser: `IWR_BROWSER` (tests), the desktop's portal
/// (it works in a Flatpak), then `xdg-open`; on Windows the shell's
/// `start`, on macOS `open`.
pub fn open_url(url: &str) -> bool {
    if let Some(p) = std::env::var_os("IWR_BROWSER").filter(|p| !p.is_empty()) {
        return std::process::Command::new(p).arg(url).spawn().is_ok();
    }
    #[cfg(windows)]
    return std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn()
        .is_ok();
    #[cfg(target_os = "macos")]
    return std::process::Command::new("open").arg(url).spawn().is_ok();
    #[cfg(target_os = "linux")]
    open_url_linux(url)
}

#[cfg(target_os = "linux")]
fn open_url_linux(url: &str) -> bool {
    let portal = (|| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        rt.block_on(async {
            let uri = ashpd::Uri::parse(url).ok()?;
            ashpd::desktop::open_uri::OpenFileRequest::default()
                .send_uri(&uri)
                .await
                .ok()
        })
    })();
    portal.is_some()
        || std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .is_ok()
}

/// Sign in with the OAuth app: in the browser, or (`device`, and when no
/// browser opens) with a code to type on huggingface.co.
pub fn start_sign_in(device: bool, client_id: String) {
    CANCEL_SIGN_IN.store(false, Ordering::SeqCst);
    lock(&LIVE).sign_in = Some(SignIn {
        line: "Opening your browser…".into(),
        code: None,
        end: None,
    });
    std::thread::spawn(move || {
        let end = sign_in_job(device, &client_id);
        set_sign_in(|s| {
            s.line = match &end {
                Ok(name) => format!("Signed in as {name}."),
                Err(e) => e.clone(),
            };
            s.code = None;
            s.end = Some(end.clone());
        });
        if let Ok(name) = end {
            *lock(&SIGNED_IN) = Some(name);
        }
    });
}

pub fn cancel_sign_in() {
    CANCEL_SIGN_IN.store(true, Ordering::SeqCst);
}

fn sign_in_job(device: bool, client_id: &str) -> Result<String, String> {
    let endpoint = hf::endpoint();
    let tokens = 'flow: {
        if !device {
            let pending = hf_auth::begin(&endpoint, client_id)?;
            if open_url(&pending.url) {
                set_sign_in(|s| {
                    s.line = "Finish signing in in your browser, then come back here.".into();
                });
                break 'flow pending.wait(Duration::from_secs(300), &CANCEL_SIGN_IN)?;
            }
            // No browser: the code flow below.
        }
        let hub = Hub::new(&endpoint, None)?;
        let code = block_on(hf_auth::device_start(&hub, client_id))??;
        set_sign_in(|s| {
            s.line = format!(
                "On {} type the code {}.",
                code.verification_uri, code.user_code
            );
            s.code = Some((code.user_code.clone(), code.verification_uri.clone()));
        });
        open_url(&code.verification_uri);
        hf_auth::device_wait(&endpoint, client_id, &code, &CANCEL_SIGN_IN)?
    };
    store_tokens(&tokens)?;
    let hub = Hub::new(&endpoint, Some(tokens.access))?;
    block_on(hf_auth::whoami(&hub))?
}

/// The OAuth client id from the settings or the environment.
pub fn client_id(configured: Option<&str>) -> Option<String> {
    hf_auth::client_id(configured)
}

/// Models downloaded from Hugging Face and still there:
/// path, a plain label, bytes.
pub fn downloaded() -> Vec<(String, String, u64)> {
    let Some(root) = iwr_models::default_models_dir() else {
        return Vec::new();
    };
    hf_get::models(&root)
        .into_iter()
        .map(|e| {
            let label = format!(
                "{} {}",
                e.repo.rsplit('/').next().unwrap_or(&e.repo),
                hf::quant_label(&e.file)
            );
            (
                e.full_path(&root).to_string_lossy().into_owned(),
                label,
                e.size,
            )
        })
        .collect()
}

/// Search, off the UI thread's concern: blocks.
pub fn search(query: &str) -> Result<Vec<hf::Hit>, String> {
    block_on(hub()?.search(query, 20))?
}

/// A repo's files, and the free room on the models disk.
pub fn repo(id: &str) -> Result<(Repo, Option<u64>), String> {
    let r = block_on(hub()?.repo(id))??;
    let free = iwr_models::default_models_dir().and_then(|d| hf_get::free_bytes(&d));
    Ok((r, free))
}

/// Delete a downloaded model (its files and its line in the list).
pub fn remove(path: &str) -> Result<String, String> {
    let root = iwr_models::default_models_dir().ok_or("no place where models are kept")?;
    let n = hf_get::remove(&root, std::path::Path::new(path))?;
    Ok(format!(
        "Removed ({n} file{}).",
        if n == 1 { "" } else { "s" }
    ))
}

/// Whether a download or a sign-in finished and nobody has taken the news yet.
pub fn has_events() -> bool {
    lock(&DOWNLOADED).is_some() || lock(&SIGNED_IN).is_some()
}
