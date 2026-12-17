//! Hugging Face: search GGUF repos, list a repo's model files with their
//! sizes and SHA-256, and say which fit this PC's graphics card.
//!
//! The Hub API (huggingface.co/docs/hub/api): `GET /api/models?filter=gguf&search=`
//! lists repos; `GET /api/models/<repo>?blobs=true` gives the commit (`sha`)
//! and every file with its size and, for large files, `lfs.sha256`. Downloads
//! are pinned to that commit ([`crate::hf_get`]). `IWR_HF_ENDPOINT` points all
//! of it at another server (the e2e's local mirror).

use std::time::Duration;

use serde::Deserialize;

use crate::devices::{self, GpuDevice};

pub const DEFAULT_ENDPOINT: &str = "https://huggingface.co";
/// Test hook: the Hub's address (the e2e's local mirror).
pub const ENDPOINT_ENV: &str = "IWR_HF_ENDPOINT";

/// The Hub's address: `IWR_HF_ENDPOINT`, else huggingface.co. No trailing slash.
pub fn endpoint() -> String {
    std::env::var(ENDPOINT_ENV)
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_ENDPOINT.to_owned())
}

/// Run `f` to the end on a throwaway runtime (callers are plain threads).
pub fn block_on<F: std::future::Future>(f: F) -> Result<F::Output, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map(|rt| rt.block_on(f))
        .map_err(|e| format!("could not start: {e}"))
}

/// A token that never prints.
#[derive(Clone)]
pub struct Token(String);

impl Token {
    pub fn new(s: impl Into<String>) -> Option<Self> {
        Some(s.into().trim().to_owned())
            .filter(|s| !s.is_empty())
            .map(Self)
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(..)")
    }
}

/// One search result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// `owner/name`.
    pub id: String,
    pub downloads: u64,
    pub likes: u64,
    /// Needs the user to sign in and accept the terms first.
    pub gated: bool,
}

/// One downloadable file of a repo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoFile {
    /// Path in the repo, `/`-separated.
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

/// One model the user can take from a repo: a file, or the parts of a split
/// model (`-00001-of-00003.gguf`), which are one choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// What the user reads: the quantisation (`Q4_K_M`) or the file's name.
    pub label: String,
    pub files: Vec<RepoFile>,
    pub bytes: u64,
}

impl Choice {
    /// The file llama-server is started on (the first part of a split model).
    pub fn main_file(&self) -> &RepoFile {
        &self.files[0]
    }
}

/// A repo at one commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub id: String,
    /// The 40-hex commit the files are pinned to.
    pub rev: String,
    pub gated: bool,
    pub licence: String,
    pub choices: Vec<Choice>,
}

/// Whether a choice fits this PC's graphics card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fit {
    Yes,
    /// Too big, or no card: the reason in plain words.
    No(String),
    /// The devices are not known (no llama-server to ask).
    Unknown,
}

/// Does `bytes` fit `devices`? `None` devices means they could not be asked.
pub fn fit(devices: Option<&[GpuDevice]>, bytes: u64) -> Fit {
    match devices {
        None => Fit::Unknown,
        Some(d) => match devices::check(d, bytes) {
            Ok(()) => Fit::Yes,
            Err(why) => Fit::No(why),
        },
    }
}

/// A Hub client.
#[derive(Debug, Clone)]
pub struct Hub {
    endpoint: String,
    token: Option<Token>,
    client: reqwest::Client,
}

impl Hub {
    pub fn new(endpoint: &str, token: Option<Token>) -> Result<Self, String> {
        // reqwest has no default TLS provider here (see crates/models).
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = reqwest::Client::builder()
            .user_agent(concat!("iwannaread/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| format!("could not start: {e}"))?;
        Ok(Self {
            endpoint: endpoint.trim_end_matches('/').to_owned(),
            token,
            client,
        })
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub fn token(&self) -> Option<&Token> {
        self.token.as_ref()
    }

    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }

    /// GET `path` and parse the JSON; failures in plain words.
    async fn get_json<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T, String> {
        let mut req = self.client.get(format!("{}{path}", self.endpoint));
        if let Some(t) = &self.token {
            req = req.bearer_auth(t.expose());
        }
        let resp = req.send().await.map_err(|e| plain_net(&e))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(plain_status(status.as_u16(), resp.headers()));
        }
        let bytes = resp.bytes().await.map_err(|e| plain_net(&e))?;
        serde_json::from_slice(&bytes).map_err(|_| "Hugging Face sent something unexpected".into())
    }

    /// GGUF repos matching `query`, most downloaded first.
    pub async fn search(&self, query: &str, limit: usize) -> Result<Vec<Hit>, String> {
        #[derive(Deserialize)]
        struct Raw {
            id: String,
            #[serde(default)]
            downloads: u64,
            #[serde(default)]
            likes: u64,
            #[serde(default)]
            gated: serde_json::Value,
        }
        let path = format!(
            "/api/models?filter=gguf&sort=downloads&direction=-1&limit={limit}&search={}",
            crate::hf_auth::urlencode(query.trim())
        );
        let raw: Vec<Raw> = self.get_json(&path).await?;
        Ok(raw
            .into_iter()
            .filter(|r| valid_repo(&r.id))
            .map(|r| Hit {
                id: r.id,
                downloads: r.downloads,
                likes: r.likes,
                gated: is_gated(&r.gated),
            })
            .collect())
    }

    /// The repo at its latest commit, with its model files.
    pub async fn repo(&self, repo: &str) -> Result<Repo, String> {
        if !valid_repo(repo) {
            return Err("That is not a repository name (owner/name).".into());
        }
        let raw: RawRepo = self
            .get_json(&format!("/api/models/{repo}?blobs=true"))
            .await?;
        parse_repo(repo, raw)
    }
}

fn is_gated(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::String(s) => s != "false",
        _ => false,
    }
}

#[derive(Deserialize)]
struct RawRepo {
    #[serde(default)]
    sha: String,
    #[serde(default)]
    gated: serde_json::Value,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    siblings: Vec<RawFile>,
}

#[derive(Deserialize)]
struct RawFile {
    rfilename: String,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    lfs: Option<RawLfs>,
}

#[derive(Deserialize)]
struct RawLfs {
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    size: u64,
}

fn parse_repo(id: &str, raw: RawRepo) -> Result<Repo, String> {
    if raw.sha.len() != 40 || !raw.sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Hugging Face did not say which version this is".into());
    }
    let licence = raw
        .tags
        .iter()
        .find_map(|t| t.strip_prefix("license:"))
        .unwrap_or("")
        .to_owned();
    let files: Vec<RepoFile> = raw
        .siblings
        .into_iter()
        .filter_map(|f| {
            let lfs = f.lfs?;
            let size = f.size.unwrap_or(lfs.size);
            (lfs.sha256.len() == 64 && size > 0 && safe_path(&f.rfilename)).then(|| RepoFile {
                path: f.rfilename,
                size,
                sha256: lfs.sha256.to_ascii_lowercase(),
            })
        })
        .collect();
    Ok(Repo {
        id: id.to_owned(),
        rev: raw.sha.to_ascii_lowercase(),
        gated: is_gated(&raw.gated),
        licence,
        choices: choices(files),
    })
}

/// `owner/name` with only the characters Hugging Face allows: nothing that
/// could leave the folder a download goes to.
pub fn valid_repo(s: &str) -> bool {
    let ok = |p: &str| {
        !p.is_empty()
            && p.len() <= 96
            && p != "."
            && p != ".."
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    s.split_once('/')
        .is_some_and(|(a, b)| ok(a) && ok(b) && !b.contains('/'))
}

/// A path inside a repo that stays inside the folder it is saved to.
pub fn safe_path(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with('/')
        && !p.contains('\\')
        && !p.contains('\0')
        && p.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
}

/// A split model being gathered: (stem, total parts) and the parts so far.
type Split = ((String, usize), Vec<(usize, RepoFile)>);

/// The model files of a repo as choices, smallest first: `.gguf` files that
/// are a model (not a vision projector), split models gathered into one.
pub fn choices(files: Vec<RepoFile>) -> Vec<Choice> {
    let mut singles: Vec<Choice> = Vec::new();
    // (stem before `-0000N-of-0000M`, total parts) -> parts
    let mut splits: Vec<Split> = Vec::new();
    for f in files {
        let name = f.path.rsplit('/').next().unwrap_or(&f.path).to_owned();
        let lower = name.to_ascii_lowercase();
        if !lower.ends_with(".gguf") || lower.contains("mmproj") || lower.contains("imatrix") {
            continue;
        }
        if let Some((stem, n, of)) = split_name(&name) {
            let dir = f.path.strip_suffix(&name).unwrap_or("").to_owned();
            let key = (format!("{dir}{stem}"), of);
            match splits.iter_mut().find(|(k, _)| *k == key) {
                Some((_, v)) => v.push((n, f)),
                None => splits.push((key, vec![(n, f)])),
            }
        } else {
            singles.push(Choice {
                label: quant_label(&name),
                bytes: f.size,
                files: vec![f],
            });
        }
    }
    for ((stem, of), mut parts) in splits {
        parts.sort_by_key(|(n, _)| *n);
        let complete = parts.len() == of && parts.iter().enumerate().all(|(i, (n, _))| *n == i + 1);
        if !complete {
            continue;
        }
        let files: Vec<RepoFile> = parts.into_iter().map(|(_, f)| f).collect();
        let name = stem.rsplit('/').next().unwrap_or(&stem).to_owned();
        singles.push(Choice {
            label: quant_label(&name),
            bytes: files.iter().map(|f| f.size).sum(),
            files,
        });
    }
    singles.sort_by(|a, b| (a.bytes, &a.label).cmp(&(b.bytes, &b.label)));
    singles
}

/// `("name", 2, 3)` for `name-00002-of-00003.gguf`.
fn split_name(name: &str) -> Option<(String, usize, usize)> {
    let stem = name
        .strip_suffix(".gguf")
        .or_else(|| name.strip_suffix(".GGUF"))?;
    let (rest, of) = stem.rsplit_once("-of-")?;
    let (base, n) = rest.rsplit_once('-')?;
    if n.len() != 5 || of.len() != 5 {
        return None;
    }
    Some((base.to_owned(), n.parse().ok()?, of.parse().ok()?))
}

/// `Q4_K_M` from `Qwen3-0.6B-Q4_K_M.gguf`; the whole stem when no quantisation shows.
pub fn quant_label(name: &str) -> String {
    let stem = name
        .strip_suffix(".gguf")
        .or_else(|| name.strip_suffix(".GGUF"))
        .unwrap_or(name);
    let is_quant = |p: &str| {
        let u = p.to_ascii_uppercase();
        let b = u.as_bytes();
        let digit_after = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
        (u.starts_with('Q') && digit_after(1))
            || (u.starts_with("IQ") && digit_after(2))
            || matches!(u.as_str(), "BF16" | "F16" | "F32" | "FP16")
            || u.starts_with("MXFP4")
    };
    let parts: Vec<&str> = stem.split(['-', '.']).collect();
    match parts.iter().position(|p| is_quant(p)) {
        // `Q4_K_M` may be followed by more of the same label (`UD-Q4_K_XL`).
        Some(i) => {
            let pre = if i > 0 && parts[i - 1].eq_ignore_ascii_case("UD") {
                "UD-"
            } else {
                ""
            };
            format!("{pre}{}", parts[i].to_ascii_uppercase())
        }
        None => stem.to_owned(),
    }
}

/// What went wrong with the network, in plain words.
pub(crate) fn plain_net(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "Hugging Face took too long to answer.".into()
    } else if e.is_connect() {
        "Cannot reach Hugging Face. Check your internet connection.".into()
    } else {
        "Could not talk to Hugging Face.".into()
    }
}

/// An HTTP status, in plain words.
pub(crate) fn plain_status(status: u16, headers: &reqwest::header::HeaderMap) -> String {
    match status {
        401 | 403 => "Hugging Face wants you signed in for this one, and to have accepted its terms on huggingface.co.".into(),
        404 => "Hugging Face does not have that.".into(),
        429 => {
            let wait = headers
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok());
            match wait {
                Some(s) => format!(
                    "Hugging Face is limiting requests right now. Try again in {s} seconds, or sign in to raise the limit."
                ),
                None => "Hugging Face is limiting requests right now. Try again in a few minutes, or sign in to raise the limit.".into(),
            }
        }
        500..=599 => "Hugging Face is having trouble right now. Try again in a bit.".into(),
        s => format!("Hugging Face answered with an error ({s})."),
    }
}

/// `4.6 GB` (decimal, as the Hub shows sizes).
pub fn size_text(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.0} MB", b / 1e6)
    } else {
        format!("{} KB", bytes.div_ceil(1000))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REAL: &str = include_str!("../tests/data/hf-repo-qwen3-0.6b.json");

    fn file(path: &str, size: u64) -> RepoFile {
        RepoFile {
            path: path.into(),
            size,
            sha256: "0".repeat(64),
        }
    }

    /// The recorded answer of `GET /api/models/unsloth/Qwen3-0.6B-GGUF?blobs=true`.
    #[test]
    fn the_recorded_repo_lists_its_files_by_size() {
        let raw: RawRepo = serde_json::from_str(REAL).unwrap();
        let r = parse_repo("unsloth/Qwen3-0.6B-GGUF", raw).unwrap();
        assert_eq!(r.rev, "50968a4468ef4233ed78cd7c3de230dd1d61a56b");
        assert_eq!(r.licence, "apache-2.0");
        assert!(!r.gated);
        let q4 = r.choices.iter().find(|c| c.label == "Q4_K_M").unwrap();
        assert_eq!(q4.bytes, 396_705_472);
        assert_eq!(
            q4.main_file().sha256,
            "ac2d97712095a558e31573f62f466a3f9d93990898b0ec79d7c974c1780d524a"
        );
        let sizes: Vec<u64> = r.choices.iter().map(|c| c.bytes).collect();
        assert!(sizes.windows(2).all(|w| w[0] <= w[1]), "smallest first");
        assert!(r.choices.len() >= 5);
    }

    #[test]
    fn labels_come_from_the_quantisation() {
        assert_eq!(quant_label("Qwen3-0.6B-Q4_K_M.gguf"), "Q4_K_M");
        assert_eq!(quant_label("gemma-4-12b-it-UD-Q4_K_XL.gguf"), "UD-Q4_K_XL");
        assert_eq!(quant_label("m-IQ3_XS.gguf"), "IQ3_XS");
        assert_eq!(quant_label("m-BF16.gguf"), "BF16");
        assert_eq!(quant_label("model.gguf"), "model");
        assert_eq!(quant_label("x-mxfp4.gguf"), "MXFP4");
    }

    #[test]
    fn projectors_are_left_out_and_split_models_are_one_choice() {
        let c = choices(vec![
            file("mmproj-F16.gguf", 10),
            file("README.md", 1),
            file("big-Q8_0-00001-of-00002.gguf", 100),
            file("big-Q8_0-00002-of-00002.gguf", 50),
            file("lone-Q4_K_M-00001-of-00003.gguf", 10),
            file("small-Q4_K_M.gguf", 60),
        ]);
        let names: Vec<_> = c
            .iter()
            .map(|c| (c.label.as_str(), c.bytes, c.files.len()))
            .collect();
        assert_eq!(names, [("Q4_K_M", 60, 1), ("Q8_0", 150, 2)]);
        assert!(c[1].main_file().path.ends_with("00001-of-00002.gguf"));
    }

    #[test]
    fn nothing_from_the_network_can_leave_its_folder() {
        for bad in ["", "a", "a/b/c", "../x", "a/..", "a b/c", "/a/b", "a/b\\c"] {
            assert!(!valid_repo(bad), "{bad:?}");
        }
        assert!(valid_repo("unsloth/Qwen3-0.6B-GGUF"));
        for bad in [
            "",
            "/etc/passwd",
            "../x.gguf",
            "a//b.gguf",
            "a/./b",
            "a\\b.gguf",
        ] {
            assert!(!safe_path(bad), "{bad:?}");
        }
        assert!(safe_path("Q4_K_M/m-00001-of-00002.gguf"));
    }

    #[test]
    fn fit_follows_the_devices_check() {
        let d = devices::parse_list_devices("  Vulkan0: Radeon RX 580 (8192 MiB, 7500 MiB free)");
        assert_eq!(fit(Some(&d), 4_624_648_896), Fit::Yes);
        assert!(matches!(fit(Some(&d), 7_121_861_440), Fit::No(_)));
        assert!(matches!(fit(Some(&[]), 1), Fit::No(_)));
        assert_eq!(fit(None, 1), Fit::Unknown);
    }

    #[test]
    fn sizes_are_plain() {
        assert_eq!(size_text(396_705_472), "397 MB");
        assert_eq!(size_text(4_624_648_896), "4.6 GB");
        assert_eq!(size_text(1500), "2 KB");
    }

    #[test]
    fn a_token_never_prints() {
        let t = Token::new("  hf_secret ").unwrap();
        assert_eq!(t.expose(), "hf_secret");
        assert!(!format!("{t:?}").contains("secret"));
        let hub = Hub::new("http://x/", Some(t)).unwrap();
        assert!(!format!("{hub:?}").contains("secret"));
        assert_eq!(hub.endpoint(), "http://x");
        assert!(Token::new("  ").is_none());
    }
}
