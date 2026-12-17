//! What is already running on this PC: Ollama, llama-server, LM Studio and
//! other OpenAI-compatible servers, found by asking 127.0.0.1's usual ports.

use std::time::Duration;

use crate::http;

/// Ollama's default address.
pub const OLLAMA_URL: &str = "http://127.0.0.1:11434";

/// A server on a usual port: what it is called, where it listens, and its
/// base URL for chat requests. Defaults from each project's documentation:
/// llama-server 9931 (8080 before v0.7.0 and in Docker), LM Studio 1234, KoboldCpp 5001, Jan 1337, vLLM 8000,
/// text-generation-webui 5000, and this app's own old default 18473.
pub const USUAL_PORTS: [(&str, u16); 8] = [
    ("llama-server", 9931),
    ("llama-server", 8080),
    ("llama-server (iwannaread's own, 18473)", 18473),
    ("LM Studio", 1234),
    ("KoboldCpp", 5001),
    ("Jan", 1337),
    ("vLLM", 8000),
    ("text-generation-webui", 5000),
];

/// Which kind of server answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    /// `http://127.0.0.1:PORT/v1`
    pub base_url: String,
    pub models: Vec<String>,
}

/// Model ids from an OpenAI-style `/v1/models` body.
pub fn parse_models(body: &serde_json::Value) -> Vec<String> {
    body.get("data")
        .and_then(|d| d.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|m| m.get("id").and_then(|i| i.as_str()).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// `GET {base_url}/models`: the model ids, or why not.
pub fn list_models(base_url: &str, key: Option<&str>) -> Result<Vec<String>, String> {
    let r = http::get(
        &http::Url::join(base_url, "models"),
        key,
        Duration::from_millis(1500),
    )?;
    match r.status {
        200 => Ok(parse_models(&r.json()?)),
        401 | 403 => Err("the server wants a key".into()),
        s => Err(format!("the server answered {s}")),
    }
}

/// The servers answering on the usual ports, `own_url` (a server the user
/// typed, or the saved one) first. An Ollama is found by [`ollama`], not here.
pub fn probe(extra_base_urls: &[String], ports: &[(&str, u16)]) -> Vec<Found> {
    let mut urls: Vec<(String, String)> = extra_base_urls
        .iter()
        .map(|u| ("a server you set".to_owned(), u.clone()))
        .collect();
    urls.extend(
        ports
            .iter()
            .map(|(n, p)| ((*n).to_owned(), format!("http://127.0.0.1:{p}/v1"))),
    );
    // Ask them all at once: a closed local port refuses at once, but a
    // firewalled one would take the whole timeout.
    let handles: Vec<_> = urls
        .into_iter()
        .map(|(name, url)| {
            std::thread::spawn(move || {
                list_models(&url, None).ok().map(|models| Found {
                    name,
                    base_url: url,
                    models,
                })
            })
        })
        .collect();
    let mut out: Vec<Found> = Vec::new();
    for h in handles {
        if let Ok(Some(f)) = h.join()
            && !out.iter().any(|o| o.base_url == f.base_url)
        {
            out.push(f);
        }
    }
    out
}

/// Ollama's address: `OLLAMA_HOST` (`host:port`, a bare host or a URL), else
/// 127.0.0.1:11434.
pub fn ollama_url(host_env: Option<&str>) -> String {
    let Some(h) = host_env.map(str::trim).filter(|h| !h.is_empty()) else {
        return OLLAMA_URL.to_owned();
    };
    let h = h.strip_prefix("http://").unwrap_or(h).trim_end_matches('/');
    // 0.0.0.0 is where a server listens, not where a client connects.
    let h = h.replace("0.0.0.0", "127.0.0.1");
    if h.rsplit_once(':')
        .is_some_and(|(_, p)| p.parse::<u16>().is_ok())
    {
        format!("http://{h}")
    } else {
        format!("http://{h}:11434")
    }
}

/// An installed Ollama model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OllamaModel {
    pub name: String,
    pub size: u64,
}

/// Model names and sizes in `/api/tags`' body.
pub fn parse_tags(body: &serde_json::Value) -> Vec<OllamaModel> {
    body.get("models")
        .and_then(|m| m.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|m| {
                    Some(OllamaModel {
                        name: m.get("name")?.as_str()?.to_owned(),
                        size: m.get("size").and_then(|s| s.as_u64()).unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The installed models of the Ollama at `url`; `Err` when none answers.
pub fn ollama(url: &str) -> Result<Vec<OllamaModel>, String> {
    let r = http::get(
        &http::Url::join(url, "api/tags"),
        None,
        Duration::from_millis(1500),
    )?;
    if r.status != 200 {
        return Err(format!("Ollama answered {}", r.status));
    }
    Ok(parse_tags(&r.json()?))
}

/// Loads `model` and keeps it loaded for `keep` (Ollama unloads a model five
/// minutes after its last request by default, and the next line would wait
/// for the reload). An empty prompt loads without generating.
pub fn ollama_keep_loaded(url: &str, model: &str, keep: &str) -> Result<(), String> {
    let body = serde_json::json!({"model": model, "keep_alive": keep, "stream": false});
    let r = http::request(
        "POST",
        &http::Url::join(url, "api/generate"),
        Some(&body),
        None,
        Duration::from_secs(300),
    )?;
    if r.status == 200 {
        Ok(())
    } else {
        Err(format!("Ollama answered {}: {}", r.status, r.text()))
    }
}

/// Pulls `model` (a library name or `hf.co/<repo>:<quant>`); `progress` gets
/// (done, total) bytes of the layer being fetched.
pub fn ollama_pull(
    url: &str,
    model: &str,
    mut progress: impl FnMut(u64, u64),
) -> Result<(), String> {
    let body = serde_json::json!({"model": model, "stream": true});
    let mut error = None;
    let status = http::post_lines(
        &http::Url::join(url, "api/pull"),
        &body,
        Duration::from_secs(120),
        |line| {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
                return true;
            };
            if let Some(e) = v.get("error").and_then(|e| e.as_str()) {
                error = Some(e.to_owned());
                return false;
            }
            if let (Some(c), Some(t)) = (
                v.get("completed").and_then(|c| c.as_u64()),
                v.get("total").and_then(|t| t.as_u64()),
            ) {
                progress(c, t);
            }
            true
        },
    )?;
    match (error, status) {
        (Some(e), _) => Err(e),
        (None, 200) => Ok(()),
        (None, s) => Err(format!("Ollama answered {s}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn openai_model_lists() {
        let b =
            json!({"object":"list","data":[{"id":"gemma-4-12b","object":"model"},{"id":"qwen"}]});
        assert_eq!(parse_models(&b), ["gemma-4-12b", "qwen"]);
        assert!(parse_models(&json!({"data": []})).is_empty());
        assert!(parse_models(&json!({"oops": 1})).is_empty());
    }

    #[test]
    fn ollama_addresses() {
        assert_eq!(ollama_url(None), "http://127.0.0.1:11434");
        assert_eq!(ollama_url(Some("")), "http://127.0.0.1:11434");
        assert_eq!(
            ollama_url(Some("127.0.0.1:18999")),
            "http://127.0.0.1:18999"
        );
        assert_eq!(ollama_url(Some("0.0.0.0:11500")), "http://127.0.0.1:11500");
        assert_eq!(ollama_url(Some("http://box")), "http://box:11434");
        assert_eq!(ollama_url(Some("box:9")), "http://box:9");
    }

    #[test]
    fn ollama_tags() {
        let b = json!({"models":[{"name":"qwen3:0.6b","size":522653767,"digest":"x"},{"name":"nosize"},{"nameless":1}]});
        let m = parse_tags(&b);
        assert_eq!(m.len(), 2);
        assert_eq!((m[0].name.as_str(), m[0].size), ("qwen3:0.6b", 522653767));
        assert_eq!(m[1].size, 0);
    }
}
