//! HTTP plumbing shared by the cloud backends: secret-safe request specs, one
//! pooled client, and the keep-alive retry found in spike S3.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::TranslateError;

/// An API key. Its `Debug` and `Display` never print the secret.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(Arc<str>);

impl ApiKey {
    pub fn new(key: impl AsRef<str>) -> Self {
        Self(Arc::from(key.as_ref().trim()))
    }

    /// The secret itself, for building request headers only.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(<redacted>)")
    }
}

impl fmt::Display for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// An HTTP request ready to send. Header values may contain secrets: print
/// only [`RequestSpec::redacted`] (its `Debug` is that too).
#[derive(Clone)]
pub(crate) struct RequestSpec {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
    pub streaming: bool,
}

const SECRET_HEADERS: [&str; 2] = ["x-api-key", "authorization"];

impl std::fmt::Debug for RequestSpec {
    /// The redacted form: a `{:?}` in a log or a panic never shows a key.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RequestSpec {}", self.redacted())
    }
}

impl RequestSpec {
    /// A printable copy of the request with secret headers replaced.
    pub fn redacted(&self) -> Value {
        let headers: serde_json::Map<String, Value> = self
            .headers
            .iter()
            .map(|(k, v)| {
                let v = if SECRET_HEADERS.contains(&k.to_ascii_lowercase().as_str()) {
                    "<redacted>".to_string()
                } else {
                    v.clone()
                };
                (k.clone(), Value::String(v))
            })
            .collect();
        json!({"url": self.url, "headers": headers, "streaming": self.streaming, "body": self.body})
    }
}

/// Requests re-sent at most this often when the connection failed before any
/// response byte (a pooled keep-alive connection the server already closed).
pub(crate) const MAX_RETRIES: u32 = 2;

/// Build the shared HTTP client: rustls, HTTP/2 when the server offers it.
/// Building fails only when the TLS backend cannot initialise; that error is
/// kept and returned by every request instead of panicking.
pub(crate) fn client(timeout: Duration) -> Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(timeout)
        .tcp_nodelay(true)
        .build()
        .map_err(|e| TranslateError::Network(format!("HTTP client: {}", error_chain(&e))))
}

/// A pooled HTTP client, or the reason it could not be built.
pub(crate) type Client = Result<reqwest::Client, TranslateError>;

/// Display an error with its whole `source()` chain (reqwest hides the cause otherwise).
pub(crate) fn error_chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        s.push_str(": ");
        s.push_str(&c.to_string());
        cur = c.source();
    }
    s
}

/// Send `spec`, retrying only failures that happened before any response byte.
/// Returns the response (any status) and the number of retries used.
pub(crate) async fn send(
    client: &Client,
    spec: &RequestSpec,
) -> Result<(reqwest::Response, u32), TranslateError> {
    let client = client.as_ref().map_err(Clone::clone)?;
    let mut attempt = 0;
    loop {
        let mut builder = client.post(&spec.url).json(&spec.body);
        for (k, v) in &spec.headers {
            builder = builder.header(k, v);
        }
        let req = builder.build().map_err(|e| {
            TranslateError::Network(format!("building request: {}", error_chain(&e)))
        })?;
        match client.execute(req).await {
            Ok(r) => return Ok((r, attempt)),
            // Nothing reached the model when the connection fails before the
            // response starts, so retrying on a fresh connection is safe. A
            // timeout is not retried: reqwest reports the whole-request timeout
            // as a request error too, and by then the server has the prompt
            // (each retry would wait the full timeout again).
            Err(e)
                if attempt < MAX_RETRIES
                    && (e.is_request() || e.is_connect())
                    && !e.is_timeout()
                    && e.status().is_none() =>
            {
                attempt += 1;
                tracing::debug!(attempt, error = %error_chain(&e), "retrying request on a fresh connection");
            }
            Err(e) => return Err(TranslateError::Network(error_chain(&e))),
        }
    }
}

/// Turn a non-success response into a provider error carrying a body excerpt.
pub(crate) async fn status_error(resp: reqwest::Response) -> TranslateError {
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    TranslateError::Provider(format!(
        "HTTP {status}: {}",
        body.chars().take(600).collect::<String>()
    ))
}

/// Send a non-streaming request and parse its JSON body.
pub(crate) async fn send_json(
    client: &Client,
    spec: &RequestSpec,
) -> Result<Value, TranslateError> {
    let (resp, _) = send(client, spec).await?;
    if !resp.status().is_success() {
        return Err(status_error(resp).await);
    }
    let text = resp
        .text()
        .await
        .map_err(|e| TranslateError::Network(format!("reading body: {}", error_chain(&e))))?;
    serde_json::from_str(&text)
        .map_err(|e| TranslateError::InvalidResponse(format!("bad JSON ({e}): {}", excerpt(&text))))
}

pub(crate) fn excerpt(s: &str) -> String {
    s.chars().take(300).collect()
}

/// Read a JSON number as `u64`, if present.
pub(crate) fn u64_at(v: &Value, key: &str) -> Option<u64> {
    v.get(key).and_then(Value::as_u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_key_never_prints() {
        let k = ApiKey::new(" sk-secret-123 \n");
        assert_eq!(k.expose(), "sk-secret-123");
        assert!(!format!("{k:?} {k}").contains("secret"));
    }

    #[test]
    fn redacted_hides_secret_headers() {
        let spec = RequestSpec {
            url: "https://x".into(),
            headers: vec![
                ("x-api-key".into(), "sk-1".into()),
                ("Authorization".into(), "Bearer sk-2".into()),
                ("anthropic-version".into(), "2023-06-01".into()),
            ],
            body: json!({}),
            streaming: true,
        };
        let r = spec.redacted().to_string();
        assert!(!r.contains("sk-1") && !r.contains("sk-2"));
        assert!(r.contains("2023-06-01"));
        // `{:?}` (a log line, a panic message) is the redacted form too.
        let d = format!("{spec:?}");
        assert!(!d.contains("sk-1") && !d.contains("sk-2"), "{d}");
        assert!(d.contains("2023-06-01"), "{d}");
    }
}
