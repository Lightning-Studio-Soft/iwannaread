//! The downloader: endpoints in order, `.partial` files with HTTP Range
//! resume, SHA-256 verification, atomic install.
//!
//! Per file:
//!
//! 1. If the installed file exists and verifies, stop. If it does not verify,
//!    delete it and download again.
//! 2. For each endpoint (Hugging Face first, then mirrors), request
//!    `<endpoint>/<repo>/resolve/<revision>/<path>`. If a `.partial` exists,
//!    send `Range: bytes=<len>-` and hash the bytes already on disk first.
//!    - `206` with the matching `Content-Range`: append.
//!    - `200`: the server ignored the Range; truncate and start over.
//!    - a stream that ends early: keep the `.partial` and resume with Range on
//!      the same endpoint (an attempt that added bytes is not counted as a
//!      failure).
//!    - 5xx, 408 or a connection error: retry with exponential backoff and
//!      jitter (`attempts_per_endpoint` tries), then move to the next
//!      endpoint. Other 4xx: next endpoint at once.
//!    - 429, or any retryable answer with `Retry-After`: the server is
//!      limiting us. Wait `Retry-After` (seconds or an HTTP date) or the
//!      backoff, whichever is longer, up to `rate_limit_attempts` tries and
//!      `max_wait` of waiting per endpoint; a `Retry-After` longer than what
//!      is left of `max_wait` gives up on the endpoint at once. Every wait is
//!      announced with [`ProgressEvent::Waiting`] and is never shorter than
//!      `backoff`, so a server answering `Retry-After: 0` cannot make us spin.
//!    - more bytes than the manifest size: delete the `.partial`, next endpoint.
//! 3. When the size is reached, compare the SHA-256. A mismatch deletes the
//!    `.partial` and tries the next endpoint.
//! 4. fsync the file, rename `.partial` over the final name, fsync the
//!    directory.
//!
//! One process downloads a model at a time: `<model dir>/.lock` is held with
//! an exclusive file lock for the whole fetch.

use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::StreamExt;
use reqwest::{StatusCode, header};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::install::{file_path, model_dir, partial_path};
use crate::manifest::{FileEntry, Manifest, ManifestError, ModelEntry};
use crate::verify::{FileState, sha256_file, verify_file};

pub const HUGGING_FACE: &str = "https://huggingface.co";

/// What the downloader is doing; passed to the progress callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress<'a> {
    pub model: &'a str,
    pub file: &'a str,
    /// 1-based position of this file in the model, and the model's file count.
    pub file_index: usize,
    pub file_count: usize,
    pub event: ProgressEvent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProgressEvent {
    /// The installed file verified; nothing to download.
    AlreadyInstalled,
    /// A request is about to be sent. `range_from` is set when resuming.
    Request {
        endpoint: String,
        attempt: u32,
        range_from: Option<u64>,
    },
    /// Bytes on disk so far.
    Bytes {
        done: u64,
        total: u64,
    },
    /// Downloaded bytes were discarded and the file starts over.
    Restarted {
        reason: String,
    },
    /// An attempt failed; the downloader retries or moves on.
    Retry {
        endpoint: String,
        error: String,
    },
    /// The downloader sleeps `delay` before the next try on `endpoint`.
    /// `rate_limited` is set when the server said it is limiting requests
    /// (HTTP 429 or `Retry-After`); `retry_after` is what the server asked for.
    Waiting {
        endpoint: String,
        delay: Duration,
        rate_limited: bool,
        retry_after: Option<Duration>,
    },
    Verifying,
    /// The finished file had the wrong hash; the `.partial` was deleted.
    Rejected {
        reason: String,
    },
    Installed {
        path: PathBuf,
    },
}

/// Why one attempt failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttemptError {
    /// No HTTP response: DNS, refused, TLS, timeout.
    Connect(String),
    Status(u16),
    /// The server is limiting requests and asked us to wait longer than the
    /// downloader's remaining waiting budget for this endpoint.
    RetryAfterTooLong {
        status: u16,
        retry_after: Duration,
    },
    BadContentRange(String),
    SizeMismatch {
        expected: u64,
        advertised: u64,
    },
    TooLarge {
        expected: u64,
    },
    Interrupted {
        got: u64,
        expected: u64,
        detail: String,
    },
    HashMismatch {
        expected: String,
        actual: String,
    },
}

impl std::fmt::Display for AttemptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AttemptError::Connect(e) => write!(f, "could not connect: {e}"),
            AttemptError::Status(s) => write!(f, "HTTP {s}"),
            AttemptError::RetryAfterTooLong {
                status,
                retry_after,
            } => write!(
                f,
                "HTTP {status}, asked to wait {} s, longer than the download waits",
                retry_after.as_secs()
            ),
            AttemptError::BadContentRange(s) => write!(f, "unexpected Content-Range {s}"),
            AttemptError::SizeMismatch {
                expected,
                advertised,
            } => write!(
                f,
                "server announced {advertised} bytes, manifest says {expected}"
            ),
            AttemptError::TooLarge { expected } => {
                write!(f, "server sent more than the expected {expected} bytes")
            }
            AttemptError::Interrupted {
                got,
                expected,
                detail,
            } => {
                write!(
                    f,
                    "transfer stopped at {got} of {expected} bytes ({detail})"
                )
            }
            AttemptError::HashMismatch { expected, actual } => {
                write!(f, "SHA-256 mismatch: expected {expected}, got {actual}")
            }
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    #[error("{model}/{file}: every download source failed:{}", fmt_attempts(.attempts))]
    Failed {
        model: String,
        file: String,
        attempts: Vec<(String, AttemptError)>,
    },
    #[error("{model}/{file}: could not connect to any download source; are you offline?{}", fmt_attempts(.attempts))]
    Offline {
        model: String,
        file: String,
        attempts: Vec<(String, AttemptError)>,
    },
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{model} is already being downloaded by another process (lock {path})")]
    Busy { model: String, path: PathBuf },
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    #[error("could not build the HTTP client: {0}")]
    Client(String),
}

fn fmt_attempts(attempts: &[(String, AttemptError)]) -> String {
    attempts
        .iter()
        .map(|(endpoint, e)| format!("\n  - {endpoint}: {e}"))
        .collect()
}

impl DownloadError {
    pub fn is_offline(&self) -> bool {
        matches!(self, DownloadError::Offline { .. })
    }

    /// True if some source served a file with the wrong SHA-256.
    pub fn is_hash_mismatch(&self) -> bool {
        match self {
            DownloadError::Failed { attempts, .. } => attempts
                .iter()
                .any(|(_, e)| matches!(e, AttemptError::HashMismatch { .. })),
            _ => false,
        }
    }

    /// True if a source said it was limiting requests (HTTP 429, or a
    /// `Retry-After` longer than the downloader waits). Trying again later
    /// usually works.
    pub fn is_rate_limited(&self) -> bool {
        self.attempts().iter().any(|(_, e)| {
            matches!(
                e,
                AttemptError::Status(429) | AttemptError::RetryAfterTooLong { .. }
            )
        })
    }

    pub fn attempts(&self) -> &[(String, AttemptError)] {
        match self {
            DownloadError::Failed { attempts, .. } | DownloadError::Offline { attempts, .. } => {
                attempts
            }
            _ => &[],
        }
    }
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> DownloadError + '_ {
    move |source| DownloadError::Io {
        path: path.to_owned(),
        source,
    }
}

/// A token that never prints: `{:?}` shows only that one is set.
#[derive(Clone)]
struct Secret(String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

pub struct DownloaderBuilder {
    root: PathBuf,
    endpoints: Vec<String>,
    attempts_per_endpoint: u32,
    rate_limit_attempts: u32,
    backoff: Duration,
    max_delay: Duration,
    max_wait: Duration,
    connect_timeout: Duration,
    read_timeout: Duration,
    proxy: bool,
    bearer: Option<Secret>,
}

impl DownloaderBuilder {
    /// Send `Authorization: Bearer <token>` to the endpoints (a Hugging Face
    /// access token: gated repositories, higher rate limits). The client drops
    /// it when a redirect leaves the endpoint's host.
    pub fn bearer(mut self, token: impl Into<String>) -> Self {
        let t: String = token.into();
        self.bearer = Some(Secret(t)).filter(|s| !s.0.trim().is_empty());
        self
    }

    /// Replace the endpoint list (default: Hugging Face only).
    pub fn endpoints<I, S>(mut self, endpoints: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.endpoints = endpoints
            .into_iter()
            .map(|e| clean_endpoint(e.into()))
            .collect();
        self
    }

    /// Append a mirror, tried after the endpoints already listed.
    pub fn mirror(mut self, url: impl Into<String>) -> Self {
        let url = clean_endpoint(url.into());
        if !self.endpoints.contains(&url) {
            self.endpoints.push(url);
        }
        self
    }

    /// Failed attempts (that added no bytes) before moving to the next
    /// endpoint. Default 3.
    pub fn attempts_per_endpoint(mut self, n: u32) -> Self {
        self.attempts_per_endpoint = n.max(1);
        self
    }

    /// Tries per endpoint while the server answers HTTP 429 (or sends
    /// `Retry-After`), before moving to the next endpoint. Default 8.
    pub fn rate_limit_attempts(mut self, n: u32) -> Self {
        self.rate_limit_attempts = n.max(1);
        self
    }

    /// Base delay between retries: `backoff * 2^(n-1)` before the n-th retry,
    /// plus up to a quarter of jitter, capped at `max_delay`. It is also the
    /// shortest wait after a `Retry-After`. Default 1 s.
    pub fn backoff(mut self, d: Duration) -> Self {
        self.backoff = d;
        self
    }

    /// Longest computed backoff (a server's `Retry-After` may be longer, up
    /// to `max_wait`). Default 60 s.
    pub fn max_delay(mut self, d: Duration) -> Self {
        self.max_delay = d;
        self
    }

    /// Most time spent waiting between tries on one endpoint for one file.
    /// Default 5 minutes.
    pub fn max_wait(mut self, d: Duration) -> Self {
        self.max_wait = d;
        self
    }

    pub fn connect_timeout(mut self, d: Duration) -> Self {
        self.connect_timeout = d;
        self
    }

    /// Longest silence while reading a response. Default 30 s.
    pub fn read_timeout(mut self, d: Duration) -> Self {
        self.read_timeout = d;
        self
    }

    /// Ignore `HTTPS_PROXY` and friends (tests against a local server).
    pub fn no_proxy(mut self) -> Self {
        self.proxy = false;
        self
    }

    pub fn build(self) -> Result<Downloader, DownloadError> {
        // reqwest is built without a default rustls provider (see Cargo.toml);
        // install ring unless the process already chose one.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut b = reqwest::Client::builder()
            .user_agent(concat!("iwannaread-models/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(self.connect_timeout)
            .read_timeout(self.read_timeout);
        if !self.proxy {
            b = b.no_proxy();
        }
        let client = b
            .build()
            .map_err(|e| DownloadError::Client(e.to_string()))?;
        Ok(Downloader {
            client,
            root: self.root,
            endpoints: self.endpoints,
            bearer: self.bearer,
            retry: RetryPolicy {
                attempts: self.attempts_per_endpoint,
                rate_limit_attempts: self.rate_limit_attempts,
                backoff: self.backoff,
                max_delay: self.max_delay,
                max_wait: self.max_wait,
            },
        })
    }
}

fn clean_endpoint(s: String) -> String {
    s.trim().trim_end_matches('/').to_owned()
}

/// Fetches models into one models directory.
#[derive(Debug, Clone)]
pub struct Downloader {
    client: reqwest::Client,
    root: PathBuf,
    endpoints: Vec<String>,
    retry: RetryPolicy,
    bearer: Option<Secret>,
}

/// When to try an endpoint again, and how long to wait first.
#[derive(Debug, Clone)]
struct RetryPolicy {
    attempts: u32,
    rate_limit_attempts: u32,
    backoff: Duration,
    max_delay: Duration,
    max_wait: Duration,
}

/// Failed tries on one endpoint for one file, and the time spent waiting.
#[derive(Debug, Default)]
struct RetryState {
    failures: u32,
    rate_limited: u32,
    waited: Duration,
}

/// What a failed attempt asks of the retry loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wait {
    /// Sleep this long, then try again.
    Sleep { delay: Duration, rate_limited: bool },
    /// Out of tries or waiting budget: next endpoint.
    GiveUp,
    /// The server asked for a longer wait than the budget left: next endpoint.
    TooLong,
}

impl RetryPolicy {
    /// Decide after the `state`'s next failure. `limited` is set when the
    /// server is limiting requests; `retry_after` is its `Retry-After`.
    /// `jitter` is in `[0, 1)`.
    fn next(
        &self,
        state: &mut RetryState,
        limited: bool,
        retry_after: Option<Duration>,
        jitter: f64,
    ) -> Wait {
        let (n, cap) = if limited {
            state.rate_limited += 1;
            (state.rate_limited, self.rate_limit_attempts)
        } else {
            state.failures += 1;
            (state.failures, self.attempts)
        };
        if n >= cap {
            return Wait::GiveUp;
        }
        let left = self.max_wait.saturating_sub(state.waited);
        if let Some(ra) = retry_after
            && ra > left
        {
            return Wait::TooLong;
        }
        let exp = self
            .backoff
            .saturating_mul(1u32 << (n - 1).min(20))
            .min(self.max_delay);
        let backoff = exp
            .saturating_add(exp.mul_f64(jitter.clamp(0.0, 1.0) / 4.0))
            .min(self.max_delay.max(self.backoff));
        let delay = retry_after.map_or(backoff, |ra| ra.max(self.backoff));
        if delay > left {
            return Wait::GiveUp;
        }
        state.waited += delay;
        Wait::Sleep {
            delay,
            rate_limited: limited,
        }
    }
}

/// A number in `[0, 1)` that differs between calls and processes, for
/// jitter (no cryptographic quality needed).
fn jitter() -> f64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    if let Ok(t) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        h.write_u128(t.as_nanos());
    }
    (h.finish() >> 11) as f64 / (1u64 << 53) as f64
}

/// `Retry-After` as a delay: delta-seconds, or an IMF-fixdate
/// (`Sun, 06 Nov 1994 08:49:37 GMT`) relative to `now`. A date in the past is
/// zero; anything else unparsable is `None`.
pub fn parse_retry_after(v: &str, now: std::time::SystemTime) -> Option<Duration> {
    let v = v.trim();
    if let Ok(secs) = v.parse::<u64>() {
        return Some(Duration::from_secs(secs));
    }
    let at = parse_imf_fixdate(v)?;
    let now = now.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(Duration::from_secs(at.saturating_sub(now)))
}

/// Seconds since the Unix epoch of an IMF-fixdate.
fn parse_imf_fixdate(v: &str) -> Option<u64> {
    let mut it = v.split_ascii_whitespace();
    let _weekday = it.next()?.strip_suffix(',')?;
    let day: u64 = it.next()?.parse().ok()?;
    let month = match it.next()? {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let year: i64 = it.next()?.parse().ok()?;
    let mut hms = it.next()?.split(':').map(|p| p.parse::<u64>().ok());
    let (h, m, s) = (hms.next()??, hms.next()??, hms.next()??);
    if it.next()? != "GMT"
        || it.next().is_some()
        || !(1..=31).contains(&day)
        || h > 23
        || m > 59
        || s > 60
    {
        return None;
    }
    // Days from 1970-01-01 to the date (Howard Hinnant's days_from_civil).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days)
        .ok()
        .map(|d| d * 86_400 + h * 3600 + m * 60 + s)
}

/// Cap on attempts per endpoint, even when each one makes progress.
const MAX_ATTEMPTS_PER_ENDPOINT: u32 = 1000;

enum Step {
    /// Try the same endpoint again (resuming if bytes are on disk).
    Retry(AttemptError),
    /// The server is limiting requests (HTTP 429, or `Retry-After` sent):
    /// try again after its `Retry-After` or the backoff.
    RateLimited {
        error: AttemptError,
        retry_after: Option<Duration>,
    },
    /// Give up on this endpoint.
    NextEndpoint(AttemptError),
}

struct FileCtx<'a, 'p> {
    model: &'a ModelEntry,
    file: &'a FileEntry,
    index: usize,
    /// Set by [`Downloader::fetch_url`]: the one address, and where the file goes.
    direct: Option<(&'a str, &'a Path)>,
    progress: &'a mut (dyn FnMut(&Progress<'_>) + Send + 'p),
}

impl FileCtx<'_, '_> {
    fn emit(&mut self, event: ProgressEvent) {
        tracing::debug!(model = %self.model.id, file = %self.file.path, ?event, "download");
        (self.progress)(&Progress {
            model: &self.model.id,
            file: &self.file.path,
            file_index: self.index + 1,
            file_count: self.model.files.len(),
            event,
        });
    }
}

impl Downloader {
    /// A downloader for `root` with Hugging Face as the only endpoint.
    pub fn builder(root: impl Into<PathBuf>) -> DownloaderBuilder {
        DownloaderBuilder {
            root: root.into(),
            endpoints: vec![HUGGING_FACE.to_owned()],
            attempts_per_endpoint: 3,
            rate_limit_attempts: 8,
            backoff: Duration::from_secs(1),
            max_delay: Duration::from_secs(60),
            max_wait: Duration::from_secs(300),
            connect_timeout: Duration::from_secs(15),
            read_timeout: Duration::from_secs(30),
            proxy: true,
            bearer: None,
        }
    }

    /// A builder using the manifest's endpoint list.
    pub fn for_manifest(root: impl Into<PathBuf>, manifest: &Manifest) -> DownloaderBuilder {
        Self::builder(root).endpoints(manifest.download.endpoints.iter().cloned())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn endpoints(&self) -> &[String] {
        &self.endpoints
    }

    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }

    /// Fetch `ids` and everything they require. Returns the installed paths
    /// per model, in fetch order.
    pub async fn fetch(
        &self,
        manifest: &Manifest,
        ids: &[&str],
        progress: &mut (dyn FnMut(&Progress<'_>) + Send),
    ) -> Result<Vec<(String, Vec<PathBuf>)>, DownloadError> {
        let mut out = Vec::new();
        for model in manifest.resolve(ids)? {
            let files = self.fetch_model(model, progress).await?;
            out.push((model.id.clone(), files));
        }
        Ok(out)
    }

    /// Fetch every file of one model.
    pub async fn fetch_model(
        &self,
        model: &ModelEntry,
        progress: &mut (dyn FnMut(&Progress<'_>) + Send),
    ) -> Result<Vec<PathBuf>, DownloadError> {
        let dir = model_dir(&self.root, model);
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(io_err(&dir))?;
        let lock_path = dir.join(".lock");
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .map_err(io_err(&lock_path))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(DownloadError::Busy {
                    model: model.id.clone(),
                    path: lock_path,
                });
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(io_err(&lock_path)(e)),
        }
        let mut paths = Vec::with_capacity(model.files.len());
        for (index, file) in model.files.iter().enumerate() {
            let mut ctx = FileCtx {
                model,
                file,
                index,
                direct: None,
                progress: &mut *progress,
            };
            paths.push(self.fetch_file(&mut ctx).await?);
        }
        drop(lock);
        Ok(paths)
    }

    /// Fetch one file from an exact address (not the manifest's Hugging Face layout),
    /// to `dest`: resumed, size-checked and verified against `sha256` like a model
    /// file. The Hugging Face token is not sent. Used for what is not a model, such as
    /// llama.cpp's release asset (`iwr-local-ai`'s `runtime`).
    pub async fn fetch_url(
        &self,
        url: &str,
        dest: &Path,
        size: u64,
        sha256: &str,
        progress: &mut (dyn FnMut(&Progress<'_>) + Send),
    ) -> Result<PathBuf, DownloadError> {
        let name = dest.file_name().map_or_else(
            || "download".to_owned(),
            |n| n.to_string_lossy().into_owned(),
        );
        let model = ModelEntry {
            id: name.clone(),
            repo: String::new(),
            revision: String::new(),
            license: String::new(),
            commercial_use: false,
            default_download: false,
            purpose: crate::manifest::Purpose::Translate,
            requires: Vec::new(),
            description: String::new(),
            files: vec![FileEntry {
                path: name,
                size,
                sha256: sha256.to_owned(),
            }],
        };
        let mut ctx = FileCtx {
            model: &model,
            file: &model.files[0],
            index: 0,
            direct: Some((url, dest)),
            progress,
        };
        self.fetch_file(&mut ctx).await
    }

    async fn fetch_file(&self, ctx: &mut FileCtx<'_, '_>) -> Result<PathBuf, DownloadError> {
        let (model, file) = (ctx.model, ctx.file);
        let final_path = match ctx.direct {
            Some((_, dest)) => dest.to_owned(),
            None => file_path(&self.root, model, file),
        };
        let partial = partial_path(&final_path);
        if let Some(dir) = final_path.parent() {
            tokio::fs::create_dir_all(dir).await.map_err(io_err(dir))?;
        }

        if tokio::fs::try_exists(&final_path)
            .await
            .map_err(io_err(&final_path))?
        {
            let (p, f) = (final_path.clone(), file.clone());
            let state = blocking(move || verify_file(&p, &f), &final_path).await?;
            if state == FileState::Ok {
                ctx.emit(ProgressEvent::AlreadyInstalled);
                return Ok(final_path);
            }
            tokio::fs::remove_file(&final_path)
                .await
                .map_err(io_err(&final_path))?;
            ctx.emit(ProgressEvent::Restarted {
                reason: format!(
                    "installed file failed verification ({state:?}); downloading again"
                ),
            });
        }

        let mut attempts: Vec<(String, AttemptError)> = Vec::new();
        let direct_endpoint = ctx.direct.map(|(url, _)| url_origin(url));
        let endpoints = match &direct_endpoint {
            Some(e) => std::slice::from_ref(e),
            None => self.endpoints.as_slice(),
        };
        for endpoint in endpoints {
            let url = match ctx.direct {
                Some((url, _)) => url.to_owned(),
                None => format!(
                    "{endpoint}/{}/resolve/{}/{}",
                    model.repo, model.revision, file.path
                ),
            };
            let mut retry = RetryState::default();
            let mut best = file_len(&partial).await?;
            for attempt in 1..=MAX_ATTEMPTS_PER_ENDPOINT {
                match self.attempt(ctx, endpoint, attempt, &url, &partial).await? {
                    Ok(hasher) => {
                        ctx.emit(ProgressEvent::Verifying);
                        let actual = crate::hex(&hasher.finalize());
                        if actual == file.sha256 {
                            install(&partial, &final_path).await?;
                            ctx.emit(ProgressEvent::Installed {
                                path: final_path.clone(),
                            });
                            return Ok(final_path);
                        }
                        remove_if_exists(&partial).await?;
                        let err = AttemptError::HashMismatch {
                            expected: file.sha256.clone(),
                            actual,
                        };
                        ctx.emit(ProgressEvent::Rejected {
                            reason: format!("{err}; deleted the download"),
                        });
                        attempts.push((endpoint.clone(), err));
                        break;
                    }
                    Err(Step::NextEndpoint(err)) => {
                        ctx.emit(ProgressEvent::Retry {
                            endpoint: endpoint.clone(),
                            error: err.to_string(),
                        });
                        attempts.push((endpoint.clone(), err));
                        break;
                    }
                    Err(step @ (Step::Retry(_) | Step::RateLimited { .. })) => {
                        let (err, limited, retry_after) = match step {
                            Step::RateLimited { error, retry_after } => (error, true, retry_after),
                            Step::Retry(error) | Step::NextEndpoint(error) => (error, false, None),
                        };
                        ctx.emit(ProgressEvent::Retry {
                            endpoint: endpoint.clone(),
                            error: err.to_string(),
                        });
                        let status = match err {
                            AttemptError::Status(s) => s,
                            _ => 0,
                        };
                        attempts.push((endpoint.clone(), err));
                        let now = file_len(&partial).await?;
                        if now > best && !limited {
                            best = now;
                            continue;
                        }
                        match self.retry.next(&mut retry, limited, retry_after, jitter()) {
                            Wait::Sleep {
                                delay,
                                rate_limited,
                            } => {
                                ctx.emit(ProgressEvent::Waiting {
                                    endpoint: endpoint.clone(),
                                    delay,
                                    rate_limited,
                                    retry_after,
                                });
                                tokio::time::sleep(delay).await;
                            }
                            Wait::GiveUp => break,
                            Wait::TooLong => {
                                if let Some(retry_after) = retry_after {
                                    let err = AttemptError::RetryAfterTooLong {
                                        status,
                                        retry_after,
                                    };
                                    ctx.emit(ProgressEvent::Retry {
                                        endpoint: endpoint.clone(),
                                        error: err.to_string(),
                                    });
                                    attempts.push((endpoint.clone(), err));
                                }
                                break;
                            }
                        }
                    }
                }
            }
        }
        let offline = !attempts.is_empty()
            && attempts
                .iter()
                .all(|(_, e)| matches!(e, AttemptError::Connect(_)));
        let (model, file) = (model.id.clone(), file.path.clone());
        Err(if offline {
            DownloadError::Offline {
                model,
                file,
                attempts,
            }
        } else {
            DownloadError::Failed {
                model,
                file,
                attempts,
            }
        })
    }

    /// One request. The outer `Result` is a local failure that stops the
    /// download (disk errors); the inner one says what to do next.
    async fn attempt(
        &self,
        ctx: &mut FileCtx<'_, '_>,
        endpoint: &str,
        attempt: u32,
        url: &str,
        partial: &Path,
    ) -> Result<Result<Sha256, Step>, DownloadError> {
        let file = ctx.file;
        let mut have = file_len(partial).await?;
        if have > file.size {
            truncate(partial).await?;
            ctx.emit(ProgressEvent::Restarted {
                reason: format!(
                    "partial file had {have} bytes, more than the expected {}",
                    file.size
                ),
            });
            have = 0;
        }
        let mut hasher = if have > 0 {
            let p = partial.to_owned();
            let (hasher, read) = blocking(move || sha256_file(&p, Some(have)), partial).await?;
            if read != have {
                truncate(partial).await?;
                have = 0;
                Sha256::new()
            } else {
                hasher
            }
        } else {
            Sha256::new()
        };
        if have == file.size {
            // A complete .partial left by an earlier run: just verify it.
            return Ok(Ok(hasher));
        }

        ctx.emit(ProgressEvent::Request {
            endpoint: endpoint.to_owned(),
            attempt,
            range_from: (have > 0).then_some(have),
        });
        let mut req = self.client.get(url);
        if let Some(t) = self.bearer.as_ref().filter(|_| ctx.direct.is_none()) {
            req = req.bearer_auth(&t.0);
        }
        if have > 0 {
            req = req.header(header::RANGE, format!("bytes={have}-"));
        }
        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) => return Ok(Err(Step::Retry(classify(&e)))),
        };
        match resp.status() {
            StatusCode::PARTIAL_CONTENT => {
                let raw = resp
                    .headers()
                    .get(header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_owned();
                let ok = matches!(parse_content_range(&raw),
                    Some((start, total)) if start == have && total.is_none_or(|t| t == file.size));
                if !ok {
                    truncate(partial).await?;
                    ctx.emit(ProgressEvent::Restarted {
                        reason: format!(
                            "server answered Range bytes={have}- with Content-Range {raw:?}"
                        ),
                    });
                    return Ok(Err(Step::Retry(AttemptError::BadContentRange(raw))));
                }
            }
            StatusCode::OK => {
                if have > 0 {
                    truncate(partial).await?;
                    ctx.emit(ProgressEvent::Restarted {
                        reason: format!(
                            "server ignored Range (200 instead of 206); discarded {have} bytes"
                        ),
                    });
                    have = 0;
                    hasher = Sha256::new();
                }
                if let Some(len) = resp.content_length()
                    && len != file.size
                {
                    return Ok(Err(Step::NextEndpoint(AttemptError::SizeMismatch {
                        expected: file.size,
                        advertised: len,
                    })));
                }
            }
            StatusCode::RANGE_NOT_SATISFIABLE => {
                truncate(partial).await?;
                return Ok(Err(Step::Retry(AttemptError::Status(416))));
            }
            s if s.is_server_error()
                || s == StatusCode::TOO_MANY_REQUESTS
                || s == StatusCode::REQUEST_TIMEOUT =>
            {
                let error = AttemptError::Status(s.as_u16());
                let retry_after = resp
                    .headers()
                    .get(header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| parse_retry_after(v, std::time::SystemTime::now()));
                if s == StatusCode::TOO_MANY_REQUESTS || retry_after.is_some() {
                    return Ok(Err(Step::RateLimited { error, retry_after }));
                }
                return Ok(Err(Step::Retry(error)));
            }
            s => return Ok(Err(Step::NextEndpoint(AttemptError::Status(s.as_u16())))),
        }

        let mut out = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(partial)
            .await
            .map_err(io_err(partial))?;
        let mut done = have;
        let mut stream = resp.bytes_stream();
        let mut interrupted = None;
        while let Some(chunk) = stream.next().await {
            let bytes = match chunk {
                // HTTP/2 can end a stream with an empty DATA frame.
                Ok(b) if b.is_empty() => continue,
                Ok(b) => b,
                Err(e) => {
                    interrupted = Some(error_chain(&e));
                    break;
                }
            };
            if done + bytes.len() as u64 > file.size {
                drop(out);
                remove_if_exists(partial).await?;
                return Ok(Err(Step::NextEndpoint(AttemptError::TooLarge {
                    expected: file.size,
                })));
            }
            out.write_all(&bytes).await.map_err(io_err(partial))?;
            hasher.update(&bytes);
            done += bytes.len() as u64;
            ctx.emit(ProgressEvent::Bytes {
                done,
                total: file.size,
            });
        }
        out.flush().await.map_err(io_err(partial))?;
        out.sync_all().await.map_err(io_err(partial))?;
        if done < file.size {
            return Ok(Err(Step::Retry(AttemptError::Interrupted {
                got: done,
                expected: file.size,
                detail: interrupted.unwrap_or_else(|| "connection closed early".to_owned()),
            })));
        }
        Ok(Ok(hasher))
    }
}

/// `scheme://host` of `url`, to name where a direct download came from.
fn url_origin(url: &str) -> String {
    let rest = url.split_once("//").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?']).next().unwrap_or(rest);
    let scheme = url.split_once("//").map_or("https:", |(s, _)| s);
    format!("{scheme}//{host}")
}

fn classify(e: &reqwest::Error) -> AttemptError {
    if e.is_connect() || e.is_timeout() {
        AttemptError::Connect(error_chain(e))
    } else if let Some(status) = e.status() {
        AttemptError::Status(status.as_u16())
    } else {
        AttemptError::Interrupted {
            got: 0,
            expected: 0,
            detail: error_chain(e),
        }
    }
}

/// The error and its sources, which carry the useful part ("connection
/// refused", "dns error").
fn error_chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut src = e.source();
    while let Some(inner) = src {
        let msg = inner.to_string();
        if !s.contains(&msg) {
            s.push_str(": ");
            s.push_str(&msg);
        }
        src = inner.source();
    }
    s
}

/// `bytes <start>-<end>/<total|*>` → `(start, total)`.
pub fn parse_content_range(v: &str) -> Option<(u64, Option<u64>)> {
    let rest = v.trim().strip_prefix("bytes ")?;
    let (range, total) = rest.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let start: u64 = start.trim().parse().ok()?;
    let end: u64 = end.trim().parse().ok()?;
    if end < start {
        return None;
    }
    let total = match total.trim() {
        "*" => None,
        t => Some(t.parse().ok()?),
    };
    Some((start, total))
}

async fn file_len(path: &Path) -> Result<u64, DownloadError> {
    match tokio::fs::metadata(path).await {
        Ok(m) => Ok(m.len()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(io_err(path)(e)),
    }
}

async fn truncate(path: &Path) -> Result<(), DownloadError> {
    match tokio::fs::OpenOptions::new().write(true).open(path).await {
        Ok(f) => f.set_len(0).await.map_err(io_err(path)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_err(path)(e)),
    }
}

async fn remove_if_exists(path: &Path) -> Result<(), DownloadError> {
    match tokio::fs::remove_file(path).await {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_err(path)(e)),
    }
}

async fn blocking<T, F>(f: F, path: &Path) -> Result<T, DownloadError>
where
    F: FnOnce() -> std::io::Result<T> + Send + 'static,
    T: Send + 'static,
{
    match tokio::task::spawn_blocking(f).await {
        Ok(r) => r.map_err(io_err(path)),
        Err(join) => Err(io_err(path)(std::io::Error::other(join.to_string()))),
    }
}

/// fsync the `.partial`, rename it over the final name, fsync the directory.
async fn install(partial: &Path, final_path: &Path) -> Result<(), DownloadError> {
    let f = tokio::fs::OpenOptions::new()
        .write(true)
        .open(partial)
        .await
        .map_err(io_err(partial))?;
    f.sync_all().await.map_err(io_err(partial))?;
    drop(f);
    tokio::fs::rename(partial, final_path)
        .await
        .map_err(io_err(final_path))?;
    #[cfg(unix)]
    if let Some(dir) = final_path.parent() {
        let d = dir.to_owned();
        blocking(move || std::fs::File::open(&d)?.sync_all(), dir).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_range_parsing() {
        assert_eq!(
            parse_content_range("bytes 100-199/200"),
            Some((100, Some(200)))
        );
        assert_eq!(parse_content_range("bytes 0-0/*"), Some((0, None)));
        assert_eq!(parse_content_range("bytes 5-1/10"), None);
        assert_eq!(parse_content_range("items 0-1/2"), None);
        assert_eq!(parse_content_range(""), None);
    }

    #[test]
    fn retry_after_parsing() {
        let now = std::time::UNIX_EPOCH + Duration::from_secs(784_111_777); // Sun, 06 Nov 1994 08:49:37 GMT
        assert_eq!(
            parse_retry_after("120", now),
            Some(Duration::from_secs(120))
        );
        assert_eq!(parse_retry_after(" 0 ", now), Some(Duration::ZERO));
        assert_eq!(
            parse_retry_after("Sun, 06 Nov 1994 08:50:07 GMT", now),
            Some(Duration::from_secs(30))
        );
        assert_eq!(
            parse_retry_after("Sun, 06 Nov 1994 08:00:00 GMT", now),
            Some(Duration::ZERO)
        );
        assert_eq!(
            parse_retry_after("Thu, 01 Jan 1970 00:00:10 GMT", std::time::UNIX_EPOCH),
            Some(Duration::from_secs(10))
        );
        assert_eq!(
            parse_retry_after("Tue, 29 Feb 2028 12:00:00 GMT", std::time::UNIX_EPOCH),
            Some(Duration::from_secs(1_835_438_400))
        );
        assert_eq!(parse_retry_after("-5", now), None);
        assert_eq!(parse_retry_after("soon", now), None);
        assert_eq!(
            parse_retry_after("Sun, 06 Nov 1994 08:49:37 PST", now),
            None
        );
    }

    fn policy() -> RetryPolicy {
        RetryPolicy {
            attempts: 3,
            rate_limit_attempts: 8,
            backoff: Duration::from_secs(1),
            max_delay: Duration::from_secs(60),
            max_wait: Duration::from_secs(300),
        }
    }

    fn delays(p: &RetryPolicy, limited: bool, ra: Option<Duration>, jitter: f64) -> Vec<Wait> {
        let mut st = RetryState::default();
        (0..12)
            .map(|_| p.next(&mut st, limited, ra, jitter))
            .collect()
    }

    fn secs(s: u64, rate_limited: bool) -> Wait {
        Wait::Sleep {
            delay: Duration::from_secs(s),
            rate_limited,
        }
    }

    #[test]
    fn ordinary_failures_back_off_exponentially_three_tries() {
        let d = delays(&policy(), false, None, 0.0);
        assert_eq!(&d[..3], &[secs(1, false), secs(2, false), Wait::GiveUp]);
    }

    #[test]
    fn rate_limits_back_off_exponentially_with_jitter_and_a_cap() {
        let p = RetryPolicy {
            max_delay: Duration::from_secs(20),
            ..policy()
        };
        let d = delays(&p, true, None, 0.0);
        let want = [1, 2, 4, 8, 16, 20, 20].map(|s| secs(s, true));
        assert_eq!(&d[..7], &want);
        assert_eq!(d[7], Wait::GiveUp, "8 tries, then the next endpoint");
        // Jitter adds up to a quarter, never past the cap.
        let j = delays(&p, true, None, 0.999);
        let Wait::Sleep { delay, .. } = j[2] else {
            panic!("{:?}", j[2])
        };
        assert!(
            delay > Duration::from_millis(4990) && delay < Duration::from_secs(5),
            "{delay:?}"
        );
        assert_eq!(j[5], secs(20, true));
    }

    #[test]
    fn retry_after_is_honoured_floored_and_bounded() {
        let p = policy();
        // Longer than the backoff: honoured as is.
        assert_eq!(
            delays(&p, true, Some(Duration::from_secs(30)), 0.0)[0],
            secs(30, true)
        );
        // Zero: never below the base backoff, so no spinning.
        assert_eq!(
            delays(&p, true, Some(Duration::ZERO), 0.0)[0],
            secs(1, true)
        );
        // Longer than the whole budget: give up on the endpoint at once.
        assert_eq!(
            delays(&p, true, Some(Duration::from_secs(301)), 0.0)[0],
            Wait::TooLong
        );
        // 100 s each: three waits fill the 300 s, a fourth would not.
        let d = delays(&p, true, Some(Duration::from_secs(100)), 0.0);
        assert_eq!(
            &d[..4],
            &[
                secs(100, true),
                secs(100, true),
                secs(100, true),
                Wait::TooLong
            ]
        );
    }

    #[test]
    fn total_waiting_is_bounded() {
        let p = RetryPolicy {
            rate_limit_attempts: 1000,
            ..policy()
        };
        let mut st = RetryState::default();
        let mut total = Duration::ZERO;
        let mut n = 0;
        while let Wait::Sleep { delay, .. } = p.next(&mut st, true, None, 0.999) {
            assert!(delay >= p.backoff);
            total += delay;
            n += 1;
            assert!(n < 1000);
        }
        assert!(total <= p.max_wait, "{total:?}");
        assert!(total >= p.max_wait - p.max_delay, "{total:?}");
    }
}
