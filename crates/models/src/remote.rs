//! Check `models.toml` against the Hugging Face API at each pinned revision:
//! the commit exists, the licence matches the model card, and every file has
//! the recorded size and SHA-256 (from the LFS metadata, or by downloading
//! small non-LFS files).

use sha2::{Digest, Sha256};

use crate::manifest::{Manifest, ModelEntry};

/// Non-LFS files up to this size are downloaded to check their hash.
const SMALL_FILE: u64 = 4 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCheck {
    pub model: String,
    pub what: String,
    pub ok: bool,
    pub detail: String,
}

fn norm_licence(s: &str) -> String {
    let l = s.trim().to_ascii_lowercase();
    l.strip_suffix("-only")
        .or_else(|| l.strip_suffix("-or-later"))
        .unwrap_or(&l)
        .to_owned()
}

/// Run the checks for `models` against `api_base` (normally
/// `https://huggingface.co`).
pub async fn check_remote(
    client: &reqwest::Client,
    api_base: &str,
    models: &[&ModelEntry],
) -> Vec<RemoteCheck> {
    let mut out = Vec::new();
    for m in models {
        check_model(client, api_base, m, &mut out).await;
    }
    out
}

async fn check_model(
    client: &reqwest::Client,
    base: &str,
    m: &ModelEntry,
    out: &mut Vec<RemoteCheck>,
) {
    let mut push = |what: String, ok: bool, detail: String| {
        out.push(RemoteCheck {
            model: m.id.clone(),
            what,
            ok,
            detail,
        })
    };
    let url = format!(
        "{base}/api/models/{}/revision/{}?blobs=true",
        m.repo, m.revision
    );
    let json: serde_json::Value = match get_json(client, &url).await {
        Ok(v) => v,
        Err(e) => {
            push("api".into(), false, format!("{url}: {e}"));
            return;
        }
    };
    let sha = json["sha"].as_str().unwrap_or("");
    push(
        "revision".into(),
        sha == m.revision,
        format!("{}@{} -> {sha}", m.repo, &m.revision[..12]),
    );
    let card = json["cardData"]["license"].as_str().unwrap_or("(none)");
    // A card without a licence (a transformers.js ONNX export, say) answers
    // to its base model's card.
    let base_model = json["cardData"]["base_model"]
        .as_str()
        .filter(|_| card == "(none)");
    let (card, source) = match base_model {
        Some(b) => {
            let url = format!("{base}/api/models/{b}");
            let inherited = match get_json(client, &url).await {
                Ok(v) => v["cardData"]["license"]
                    .as_str()
                    .unwrap_or("(none)")
                    .to_owned(),
                Err(e) => format!("(unreadable: {e})"),
            };
            (inherited, format!("base model {b}'s card"))
        }
        None => (card.to_owned(), "model card".to_owned()),
    };
    push(
        "licence".into(),
        norm_licence(&card) == norm_licence(&m.license),
        format!("manifest {} / {source} {card}", m.license),
    );
    let siblings = json["siblings"].as_array().cloned().unwrap_or_default();
    for f in &m.files {
        let what = format!("file {}", f.path);
        let Some(s) = siblings
            .iter()
            .find(|s| s["rfilename"].as_str() == Some(f.path.as_str()))
        else {
            push(what, false, "not in the repository at this revision".into());
            continue;
        };
        let size = s["size"].as_u64().unwrap_or(0);
        if size != f.size {
            push(what, false, format!("size {size}, manifest {}", f.size));
            continue;
        }
        if let Some(lfs) = s["lfs"]["sha256"].as_str() {
            push(
                what,
                lfs == f.sha256,
                format!(
                    "{size} bytes, LFS sha256 {}",
                    if lfs == f.sha256 { "matches" } else { lfs }
                ),
            );
        } else if f.size <= SMALL_FILE {
            let url = format!("{base}/{}/resolve/{}/{}", m.repo, m.revision, f.path);
            match async {
                client
                    .get(&url)
                    .send()
                    .await?
                    .error_for_status()?
                    .bytes()
                    .await
            }
            .await
            {
                Ok(body) => {
                    let actual = crate::hex(&Sha256::digest(&body));
                    push(
                        what,
                        actual == f.sha256,
                        format!(
                            "{size} bytes, not LFS; downloaded sha256 {}",
                            if actual == f.sha256 {
                                "matches"
                            } else {
                                &actual
                            }
                        ),
                    );
                }
                Err(e) => push(what, false, format!("{url}: {e}")),
            }
        } else {
            push(
                what,
                true,
                format!("{size} bytes; not LFS and large, hash not checked"),
            );
        }
    }
}

async fn get_json(client: &reqwest::Client, url: &str) -> Result<serde_json::Value, String> {
    let body = async {
        client
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await
    }
    .await
    .map_err(|e| e.to_string())?;
    serde_json::from_slice(&body).map_err(|e| e.to_string())
}

/// Every model in the manifest, or just `ids`.
pub fn select<'a>(
    manifest: &'a Manifest,
    ids: &[&str],
) -> Result<Vec<&'a ModelEntry>, crate::ManifestError> {
    if ids.is_empty() {
        Ok(manifest.models.iter().collect())
    } else {
        ids.iter()
            .map(|id| {
                manifest
                    .get(id)
                    .ok_or_else(|| crate::ManifestError::UnknownModel((*id).to_owned()))
            })
            .collect()
    }
}
