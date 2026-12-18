//! Signing in to Hugging Face. Three ways, none of them required (public
//! models download without an account):
//!
//! - **a pasted access token** (the app keeps it in the keyring);
//! - **OAuth, authorization code with PKCE** in the system browser: the app
//!   listens on `127.0.0.1` at a random port; the registered redirect is
//!   `http://127.0.0.1/callback` (Hugging Face accepts any port on a loopback
//!   address). Scopes: `openid profile gated-repos`. The client id is
//!   iwannaread's own app ([`DEFAULT_CLIENT_ID`]); the settings or
//!   `IWR_HF_CLIENT_ID` can replace it, or set it empty to hide sign-in;
//! - **the device-code flow**, for when no browser opens: the user types a
//!   short code on huggingface.co.
//!
//! Tokens are never logged or printed ([`Tokens`] redacts itself).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::hf::{Hub, Token, block_on, plain_net, plain_status};

pub const CLIENT_ID_ENV: &str = "IWR_HF_CLIENT_ID";
pub const SCOPES: &str = "openid profile gated-repos";

/// iwannaread's OAuth app on huggingface.co: a public app (PKCE and the
/// device-code flow, no client secret), registered on 2026-12-05 with the
/// redirect `http://127.0.0.1/callback` and the scopes in [`SCOPES`]. A
/// client id is not a secret: it names the app on the consent screen.
pub const DEFAULT_CLIENT_ID: &str = "de0c3c29-8b15-4ede-8ef2-52b7a89c3d20";

/// The OAuth app's client id: `IWR_HF_CLIENT_ID` when it is set, else the
/// one in the settings (`advanced.hf_client_id`), else [`DEFAULT_CLIENT_ID`].
/// Set to an empty value (in either place), it is `None`: the OAuth buttons
/// are hidden and only the token box shows.
pub fn client_id(configured: Option<&str>) -> Option<String> {
    let chosen = match std::env::var(CLIENT_ID_ENV) {
        Ok(env) => env,
        Err(_) => configured.unwrap_or(DEFAULT_CLIENT_ID).to_owned(),
    };
    let chosen = chosen.trim();
    (!chosen.is_empty()).then(|| chosen.to_owned())
}

/// What a sign-in gives back.
#[derive(Clone)]
pub struct Tokens {
    pub access: Token,
    pub refresh: Option<Token>,
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Tokens(..)")
    }
}

/// Percent-encode for a URL query or a form body.
pub fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The reverse (`+` is a space, as in query strings).
pub fn urldecode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if s.get(i + 1..i + 3).is_some() => {
                match u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Base64 URL-safe, no padding (RFC 4648 section 5).
pub fn base64url(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..=c.len() {
            out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

/// A PKCE pair (RFC 7636): the secret kept here, and its S256 challenge sent.
#[derive(Clone)]
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

impl Pkce {
    pub fn from_verifier(verifier: String) -> Self {
        let challenge = base64url(&Sha256::digest(verifier.as_bytes()));
        Self {
            verifier,
            challenge,
        }
    }

    pub fn random() -> Result<Self, String> {
        let mut b = [0u8; 48];
        getrandom::fill(&mut b).map_err(|e| format!("no source of randomness: {e}"))?;
        Ok(Self::from_verifier(base64url(&b)))
    }
}

fn random_state() -> Result<String, String> {
    let mut b = [0u8; 24];
    getrandom::fill(&mut b).map_err(|e| format!("no source of randomness: {e}"))?;
    Ok(base64url(&b))
}

/// The page the browser is sent to.
pub fn authorize_url(
    endpoint: &str,
    client_id: &str,
    redirect_uri: &str,
    state: &str,
    challenge: &str,
) -> String {
    format!(
        "{endpoint}/oauth/authorize?client_id={}&redirect_uri={}&response_type=code&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
        urlencode(client_id),
        urlencode(redirect_uri),
        urlencode(SCOPES),
        urlencode(state),
        urlencode(challenge)
    )
}

#[derive(Deserialize)]
struct TokenReply {
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_description: Option<String>,
}

impl TokenReply {
    fn tokens(self) -> Result<Tokens, (String, String)> {
        match Token::new(self.access_token) {
            Some(access) if self.error.is_none() => Ok(Tokens {
                access,
                refresh: self.refresh_token.and_then(Token::new),
            }),
            _ => Err((
                self.error.unwrap_or_else(|| "invalid_response".into()),
                self.error_description.unwrap_or_default(),
            )),
        }
    }
}

/// POST a form to the token endpoint; the server's `error` code on refusal.
async fn post_token(
    hub: &Hub,
    path: &str,
    form: &[(&str, &str)],
) -> Result<Result<serde_json::Value, (String, String)>, String> {
    let body = form
        .iter()
        .map(|(k, v)| format!("{}={}", urlencode(k), urlencode(v)))
        .collect::<Vec<_>>()
        .join("&");
    let resp = hub
        .client()
        .post(format!("{}{path}", hub.endpoint()))
        .header("content-type", "application/x-www-form-urlencoded")
        .header("accept", "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| plain_net(&e))?;
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.bytes().await.map_err(|e| plain_net(&e))?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    if status.is_success() {
        return Ok(Ok(v));
    }
    if let Some(code) = v.get("error").and_then(|e| e.as_str()) {
        let desc = v
            .get("error_description")
            .and_then(|e| e.as_str())
            .unwrap_or("");
        return Ok(Err((code.to_owned(), desc.to_owned())));
    }
    Err(plain_status(status.as_u16(), &headers))
}

fn refused(code: &str) -> String {
    match code {
        "access_denied" => "Signing in was cancelled.".into(),
        "expired_token" => "The sign-in took too long. Try again.".into(),
        _ => "Hugging Face did not accept the sign-in. Try again.".into(),
    }
}

/// Who a token belongs to (`name`), which also checks that it works.
pub async fn whoami(hub: &Hub) -> Result<String, String> {
    let Some(t) = hub.token() else {
        return Err("Not signed in.".into());
    };
    let resp = hub
        .client()
        .get(format!("{}/api/whoami-v2", hub.endpoint()))
        .bearer_auth(t.expose())
        .send()
        .await
        .map_err(|e| plain_net(&e))?;
    let status = resp.status();
    if status.as_u16() == 401 {
        return Err("Hugging Face did not accept that token.".into());
    }
    if !status.is_success() {
        return Err(plain_status(status.as_u16(), resp.headers()));
    }
    let bytes = resp.bytes().await.map_err(|e| plain_net(&e))?;
    let v: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|_| "Hugging Face sent something unexpected".to_owned())?;
    v.get("name")
        .and_then(|n| n.as_str())
        .map(str::to_owned)
        .ok_or_else(|| "Hugging Face did not say who this is".into())
}

/// A new access token from a refresh token.
pub async fn refresh(hub: &Hub, client_id: &str, refresh: &Token) -> Result<Tokens, String> {
    let reply = post_token(
        hub,
        "/oauth/token",
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh.expose()),
            ("client_id", client_id),
        ],
    )
    .await?
    .map_err(|(c, _)| refused(&c))?;
    serde_json::from_value::<TokenReply>(reply)
        .map_err(|_| "Hugging Face sent something unexpected".to_owned())?
        .tokens()
        .map_err(|(c, _)| refused(&c))
}

/// A sign-in in the browser that is waiting for the user.
pub struct Pending {
    listener: TcpListener,
    /// Send the user here.
    pub url: String,
    state: String,
    pkce: Pkce,
    redirect_uri: String,
    client_id: String,
    endpoint: String,
}

impl std::fmt::Debug for Pending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pending(..)")
    }
}

/// Listen on a free loopback port and build the address to open.
pub fn begin(endpoint: &str, client_id: &str) -> Result<Pending, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("could not listen for the sign-in: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("could not listen for the sign-in: {e}"))?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");
    let (state, pkce) = (random_state()?, Pkce::random()?);
    Ok(Pending {
        url: authorize_url(endpoint, client_id, &redirect_uri, &state, &pkce.challenge),
        listener,
        state,
        pkce,
        redirect_uri,
        client_id: client_id.to_owned(),
        endpoint: endpoint.to_owned(),
    })
}

const DONE_PAGE: &str = "<!doctype html><meta charset=utf-8><title>iwannaread</title><body style=\"font:16px sans-serif;margin:3em\"><h2>You are signed in.</h2><p>You can close this tab and go back to iwannaread.</p>";
const FAILED_PAGE: &str = "<!doctype html><meta charset=utf-8><title>iwannaread</title><body style=\"font:16px sans-serif;margin:3em\"><h2>Signing in did not work.</h2><p>Go back to iwannaread and try again.</p>";

fn reply(mut s: TcpStream, code: &str, body: &str) {
    let _ = write!(
        s,
        "HTTP/1.1 {code}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\ncache-control: no-store\r\n\r\n{body}",
        body.len()
    );
}

/// The first line of a request to the callback listener. A client may send it
/// in several pieces, so this reads until a line ends, the buffer fills, the
/// client stops sending, or 2 s have passed in all; one read could return
/// just `GET `, which would be answered as an empty request.
fn request_line(s: &mut TcpStream) -> String {
    let end = Instant::now() + Duration::from_secs(2);
    let mut buf = [0u8; 4096];
    let mut n = 0;
    while n < buf.len() && !buf[..n].contains(&b'\n') {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() || s.set_read_timeout(Some(left)).is_err() {
            break;
        }
        match s.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&buf[..n])
        .lines()
        .next()
        .unwrap_or("")
        .to_owned()
}

/// The `code` of a callback request line, `Ok(None)` for anything that is not
/// the callback (a favicon, a probe), `Err` when the callback says no.
fn parse_callback(line: &str, state: &str) -> Result<Option<String>, String> {
    let mut it = line.split_whitespace();
    let (Some("GET"), Some(target)) = (it.next(), it.next()) else {
        return Ok(None);
    };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != "/callback" {
        return Ok(None);
    }
    let get = |k: &str| {
        query
            .split('&')
            .filter_map(|p| p.split_once('='))
            .find(|(n, _)| *n == k)
            .map(|(_, v)| urldecode(v))
    };
    if get("state").as_deref() != Some(state) {
        return Err("The sign-in answer did not match the request, so it was ignored.".into());
    }
    if let Some(e) = get("error") {
        return Err(refused(&e));
    }
    get("code")
        .filter(|c| !c.is_empty())
        .map(Some)
        .ok_or_else(|| "Hugging Face did not send a code.".into())
}

impl Pending {
    /// Wait for the browser to come back, then trade the code for tokens.
    /// Gives up after `timeout`, or when `cancel` is set.
    pub fn wait(self, timeout: Duration, cancel: &AtomicBool) -> Result<Tokens, String> {
        self.listener
            .set_nonblocking(true)
            .map_err(|e| format!("could not listen for the sign-in: {e}"))?;
        let end = Instant::now() + timeout;
        let code = loop {
            if cancel.load(Ordering::SeqCst) {
                return Err("Signing in was cancelled.".into());
            }
            if Instant::now() > end {
                return Err("The sign-in took too long. Try again.".into());
            }
            let Ok((mut s, _)) = self.listener.accept() else {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            let _ = s.set_nonblocking(false);
            let line = request_line(&mut s);
            match parse_callback(&line, &self.state) {
                Ok(None) => reply(s, "404 Not Found", ""),
                Ok(Some(code)) => {
                    reply(s, "200 OK", DONE_PAGE);
                    break code;
                }
                Err(e) => {
                    reply(s, "400 Bad Request", FAILED_PAGE);
                    return Err(e);
                }
            }
        };
        let hub = Hub::new(&self.endpoint, None)?;
        let reply = block_on(post_token(
            &hub,
            "/oauth/token",
            &[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("redirect_uri", &self.redirect_uri),
                ("client_id", &self.client_id),
                ("code_verifier", &self.pkce.verifier),
            ],
        ))??
        .map_err(|(c, _)| refused(&c))?;
        serde_json::from_value::<TokenReply>(reply)
            .map_err(|_| "Hugging Face sent something unexpected".to_owned())?
            .tokens()
            .map_err(|(c, _)| refused(&c))
    }
}

/// A device-code sign-in: show `user_code`, send the user to `verification_uri`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub interval: Duration,
    pub expires_in: Duration,
}

pub async fn device_start(hub: &Hub, client_id: &str) -> Result<DeviceCode, String> {
    let v = post_token(
        hub,
        "/oauth/device",
        &[("client_id", client_id), ("scope", SCOPES)],
    )
    .await?
    .map_err(|(c, _)| refused(&c))?;
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
    let n = |k: &str, d: u64| v.get(k).and_then(|x| x.as_u64()).unwrap_or(d);
    Ok(DeviceCode {
        device_code: s("device_code").ok_or("Hugging Face sent something unexpected")?,
        user_code: s("user_code").ok_or("Hugging Face sent something unexpected")?,
        verification_uri: s("verification_uri_complete")
            .or_else(|| s("verification_uri"))
            .ok_or("Hugging Face sent something unexpected")?,
        interval: Duration::from_secs(n("interval", 5).clamp(1, 60)),
        expires_in: Duration::from_secs(n("expires_in", 900)),
    })
}

/// Poll until the user has approved, refused, or the code ran out.
pub fn device_wait(
    endpoint: &str,
    client_id: &str,
    code: &DeviceCode,
    cancel: &AtomicBool,
) -> Result<Tokens, String> {
    let hub = Hub::new(endpoint, None)?;
    let end = Instant::now() + code.expires_in;
    let mut every = code.interval;
    loop {
        let mut slept = Duration::ZERO;
        while slept < every {
            if cancel.load(Ordering::SeqCst) {
                return Err("Signing in was cancelled.".into());
            }
            std::thread::sleep(Duration::from_millis(100));
            slept += Duration::from_millis(100);
        }
        if Instant::now() > end {
            return Err(refused("expired_token"));
        }
        let r = block_on(post_token(
            &hub,
            "/oauth/token",
            &[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("device_code", &code.device_code),
                ("client_id", client_id),
            ],
        ))??;
        match r {
            Ok(v) => {
                return serde_json::from_value::<TokenReply>(v)
                    .map_err(|_| "Hugging Face sent something unexpected".to_owned())?
                    .tokens()
                    .map_err(|(c, _)| refused(&c));
            }
            Err((c, _)) if c == "authorization_pending" => {}
            Err((c, _)) if c == "slow_down" => every += Duration::from_secs(5),
            Err((c, _)) => return Err(refused(&c)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 7636, appendix B.
    #[test]
    fn the_pkce_challenge_is_the_rfcs() {
        let p = Pkce::from_verifier("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".into());
        assert_eq!(p.challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let r = Pkce::random().unwrap();
        assert!(r.verifier.len() >= 43 && r.verifier.len() <= 128);
        assert_ne!(r.verifier, Pkce::random().unwrap().verifier);
    }

    #[test]
    fn base64url_and_percent_coding() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
        assert_eq!(urlencode("openid profile"), "openid%20profile");
        assert_eq!(urldecode(&urlencode("a b/c?d=é&")), "a b/c?d=é&");
        assert_eq!(urldecode("a+b%2"), "a b%2");
    }

    #[test]
    fn the_authorize_url_asks_for_what_the_owner_registered() {
        let u = authorize_url(
            "https://huggingface.co",
            "cid",
            "http://127.0.0.1:5000/callback",
            "st",
            "ch",
        );
        assert!(u.starts_with("https://huggingface.co/oauth/authorize?client_id=cid&"));
        assert!(u.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A5000%2Fcallback"));
        assert!(u.contains("scope=openid%20profile%20gated-repos"));
        assert!(u.contains("code_challenge=ch&code_challenge_method=S256"));
        assert!(u.contains("response_type=code&"));
    }

    #[test]
    fn the_callback_is_checked() {
        let ok = parse_callback("GET /callback?code=abc%20d&state=S HTTP/1.1", "S");
        assert_eq!(ok, Ok(Some("abc d".into())));
        assert_eq!(parse_callback("GET /favicon.ico HTTP/1.1", "S"), Ok(None));
        assert_eq!(parse_callback("POST /callback HTTP/1.1", "S"), Ok(None));
        assert!(parse_callback("GET /callback?code=x&state=OTHER HTTP/1.1", "S").is_err());
        assert!(parse_callback("GET /callback?code=x HTTP/1.1", "S").is_err());
        let denied = parse_callback("GET /callback?error=access_denied&state=S HTTP/1.1", "S");
        assert_eq!(denied, Err("Signing in was cancelled.".into()));
    }

    /// A request line that arrives in pieces is read whole. Read once, the
    /// listener saw only `GET `, answered 404 and waited out its timeout.
    #[test]
    fn a_request_line_sent_in_pieces_is_read_whole() {
        let p = begin("http://127.0.0.1:9", "cid").unwrap();
        let port = p.listener.local_addr().unwrap().port();
        let w =
            std::thread::spawn(move || p.wait(Duration::from_secs(10), &AtomicBool::new(false)));
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_nodelay(true).unwrap();
        let pieces = [
            "GET ",
            "/callback?code=x&state=forged",
            " HTTP/1.1\r\n",
            "host: x\r\n\r\n",
        ];
        for piece in pieces {
            // The listener may answer and close before the last piece.
            let _ = s.write_all(piece.as_bytes());
            std::thread::sleep(Duration::from_millis(100));
        }
        let err = w.join().unwrap().unwrap_err();
        assert!(err.contains("did not match"), "{err}");
    }

    #[test]
    fn the_client_id_is_built_in_unless_the_settings_change_it() {
        if std::env::var_os(CLIENT_ID_ENV).is_none() {
            // Not set anywhere: iwannaread's own app.
            assert_eq!(client_id(None), Some(DEFAULT_CLIENT_ID.into()));
            // The settings can name another app, or turn sign-in off.
            assert_eq!(client_id(Some(" abc ")), Some("abc".into()));
            assert_eq!(client_id(Some("  ")), None);
        }
    }

    #[test]
    fn tokens_never_print() {
        let t = Tokens {
            access: Token::new("hf_a").unwrap(),
            refresh: Token::new("hf_b"),
        };
        let s = format!("{t:?}");
        assert!(!s.contains("hf_"));
    }
}
