#![allow(clippy::unwrap_used, clippy::expect_used)]
//! A local stand-in for huggingface.co, for the tests and the e2e: the Hub API
//! (search, repo files with sizes and SHA-256), `resolve` downloads with Range,
//! 429 and gated repos, and an OAuth server (authorization code with PKCE, and
//! the device-code flow). Nothing here is the real service: the data under
//! `--root` is either recorded from it once (`scripts/e2e/local-ai.sh` `hf`) or
//! made by a test.
//!
//! ```text
//! fake-hf --root DIR [--port N]      prints `listening http://127.0.0.1:PORT`
//! DIR/api/search.json                the search answer (filtered by `search=`)
//! DIR/api/models/<owner>/<name>.json GET /api/models/<repo>?blobs=true
//! DIR/files/<owner>/<name>/<path>    GET /<repo>/resolve/<rev>/<path>
//! DIR/fake.json                      {"gated":[repo],"token":"..","client_id":"..",
//!                                     "rate_limit_first":N,"chunk_ms":N,"device_pending":N,"deny":bool}
//! GET /__stats                       what it saw, as JSON
//! ```

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sha2::{Digest, Sha256};

#[derive(Default)]
struct State {
    resolve: u64,
    ranged: u64,
    rate_limited: u64,
    search: u64,
    authorize: u64,
    token_requests: u64,
    device_polls: u64,
    bearer_ok: u64,
    bearer_bad: u64,
    codes: HashMap<String, (String, String)>,
    last_scope: String,
    last_redirect: String,
}

struct Req {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: String,
}

fn dec(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() + 1 && s.get(i + 1..i + 3).is_some() => {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap_or(b'?'));
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn pairs(q: &str) -> HashMap<String, String> {
    q.split('&')
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (dec(k), dec(v)))
        .collect()
}

fn read_req(s: &mut TcpStream) -> Option<Req> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        let n = s.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    let mut lines = head.lines();
    let mut first = lines.next()?.split_whitespace();
    let (method, target) = (first.next()?.to_owned(), first.next()?.to_owned());
    let headers: HashMap<String, String> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = buf[end + 4..].to_vec();
    while body.len() < len {
        let n = s.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    Some(Req {
        method,
        path: dec(path),
        query: pairs(query),
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

fn send(s: &mut TcpStream, status: &str, headers: &[(&str, String)], body: &[u8]) {
    let mut h = format!(
        "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n",
        body.len()
    );
    for (k, v) in headers {
        h.push_str(&format!("{k}: {v}\r\n"));
    }
    h.push_str("\r\n");
    let _ = s.write_all(h.as_bytes());
    let _ = s.write_all(body);
}

fn json(s: &mut TcpStream, status: &str, v: &serde_json::Value) {
    send(
        s,
        status,
        &[("content-type", "application/json".into())],
        v.to_string().as_bytes(),
    );
}

fn b64url(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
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

fn cfg(root: &Path) -> serde_json::Value {
    std::fs::read_to_string(root.join("fake.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn handle(mut s: TcpStream, root: &Path, st: &Mutex<State>, port: u16) {
    let Some(r) = read_req(&mut s) else { return };
    let c = cfg(root);
    let token = c["token"].as_str().unwrap_or("fake-token").to_owned();
    let bearer = r
        .headers
        .get("authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_owned);
    let authed = bearer.as_deref() == Some(token.as_str());
    {
        let mut g = st.lock().unwrap();
        match (&bearer, authed) {
            (Some(_), true) => g.bearer_ok += 1,
            (Some(_), false) => g.bearer_bad += 1,
            _ => {}
        }
    }
    let p = r.path.as_str();
    match (r.method.as_str(), p) {
        ("GET", "/__stats") => {
            let g = st.lock().unwrap();
            json(
                &mut s,
                "200 OK",
                &serde_json::json!({
                    "resolve": g.resolve, "ranged": g.ranged, "rate_limited": g.rate_limited,
                    "search": g.search, "authorize": g.authorize, "token_requests": g.token_requests,
                    "device_polls": g.device_polls, "bearer_ok": g.bearer_ok, "bearer_bad": g.bearer_bad,
                    "last_scope": g.last_scope, "last_redirect": g.last_redirect,
                }),
            );
        }
        ("GET", "/api/models") => {
            st.lock().unwrap().search += 1;
            let all: Vec<serde_json::Value> = std::fs::read_to_string(root.join("api/search.json"))
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            let q = r
                .query
                .get("search")
                .cloned()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let hits: Vec<_> = all
                .into_iter()
                .filter(|m| {
                    m["id"]
                        .as_str()
                        .is_some_and(|id| id.to_ascii_lowercase().contains(&q))
                })
                .collect();
            json(&mut s, "200 OK", &serde_json::Value::Array(hits));
        }
        ("GET", "/api/whoami-v2") => {
            if authed {
                json(
                    &mut s,
                    "200 OK",
                    &serde_json::json!({"name": "fake-user", "type": "user"}),
                );
            } else {
                json(
                    &mut s,
                    "401 Unauthorized",
                    &serde_json::json!({"error": "Invalid credentials"}),
                );
            }
        }
        ("GET", p) if p.starts_with("/api/models/") => {
            let repo = p.trim_start_matches("/api/models/");
            let f = root.join("api/models").join(format!("{repo}.json"));
            match std::fs::read(&f) {
                Ok(b) if !repo.contains("..") => send(
                    &mut s,
                    "200 OK",
                    &[("content-type", "application/json".into())],
                    &b,
                ),
                _ => json(
                    &mut s,
                    "404 Not Found",
                    &serde_json::json!({"error": "Repository not found"}),
                ),
            }
        }
        ("GET", "/oauth/authorize") => {
            let mut g = st.lock().unwrap();
            g.authorize += 1;
            g.last_scope = r.query.get("scope").cloned().unwrap_or_default();
            let (redir, state) = (
                r.query.get("redirect_uri").cloned().unwrap_or_default(),
                r.query.get("state").cloned().unwrap_or_default(),
            );
            g.last_redirect = redir.clone();
            let want = c["client_id"].as_str().unwrap_or("fake-client");
            let loopback = redir.starts_with("http://127.0.0.1:") && redir.ends_with("/callback");
            if r.query.get("client_id").map(String::as_str) != Some(want)
                || !loopback
                || r.query.get("code_challenge_method").map(String::as_str) != Some("S256")
                || r.query.get("response_type").map(String::as_str) != Some("code")
            {
                drop(g);
                return json(
                    &mut s,
                    "400 Bad Request",
                    &serde_json::json!({"error": "invalid_request"}),
                );
            }
            let loc = if c["deny"].as_bool() == Some(true) {
                format!("{redir}?error=access_denied&state={state}")
            } else {
                let code = format!("code{}", g.authorize);
                g.codes.insert(
                    code.clone(),
                    (
                        r.query.get("code_challenge").cloned().unwrap_or_default(),
                        redir.clone(),
                    ),
                );
                format!("{redir}?code={code}&state={state}")
            };
            drop(g);
            send(&mut s, "302 Found", &[("location", loc)], b"");
        }
        ("POST", "/oauth/device") => {
            json(
                &mut s,
                "200 OK",
                &serde_json::json!({
                    "device_code": "dev-123", "user_code": "ABCD-EFGH",
                    "verification_uri": format!("http://127.0.0.1:{port}/device"),
                    "interval": 1, "expires_in": 60,
                }),
            );
        }
        ("POST", "/oauth/token") => {
            let f = pairs(&r.body);
            let mut g = st.lock().unwrap();
            g.token_requests += 1;
            let want = c["client_id"].as_str().unwrap_or("fake-client");
            if f.get("client_id").map(String::as_str) != Some(want) {
                drop(g);
                return json(
                    &mut s,
                    "400 Bad Request",
                    &serde_json::json!({"error": "invalid_client"}),
                );
            }
            let ok = serde_json::json!({"access_token": token, "refresh_token": "fake-refresh",
                "token_type": "bearer", "expires_in": 28800});
            match f.get("grant_type").map(String::as_str) {
                Some("authorization_code") => {
                    let good = f
                        .get("code")
                        .and_then(|code| g.codes.remove(code))
                        .is_some_and(|(chal, redir)| {
                            let v = f.get("code_verifier").cloned().unwrap_or_default();
                            b64url(&Sha256::digest(v.as_bytes())) == chal
                                && f.get("redirect_uri") == Some(&redir)
                        });
                    drop(g);
                    if good {
                        json(&mut s, "200 OK", &ok);
                    } else {
                        json(
                            &mut s,
                            "400 Bad Request",
                            &serde_json::json!({"error": "invalid_grant"}),
                        );
                    }
                }
                Some("urn:ietf:params:oauth:grant-type:device_code") => {
                    g.device_polls += 1;
                    let pending = c["device_pending"].as_u64().unwrap_or(1);
                    let n = g.device_polls;
                    drop(g);
                    if n <= pending {
                        json(
                            &mut s,
                            "400 Bad Request",
                            &serde_json::json!({"error": "authorization_pending"}),
                        );
                    } else {
                        json(&mut s, "200 OK", &ok);
                    }
                }
                Some("refresh_token")
                    if f.get("refresh_token").map(String::as_str) == Some("fake-refresh") =>
                {
                    drop(g);
                    json(&mut s, "200 OK", &ok);
                }
                _ => {
                    drop(g);
                    json(
                        &mut s,
                        "400 Bad Request",
                        &serde_json::json!({"error": "unsupported_grant_type"}),
                    );
                }
            }
        }
        ("GET" | "HEAD", p) if p.contains("/resolve/") => resolve(s, &r, root, st, &c, authed),
        _ => json(
            &mut s,
            "404 Not Found",
            &serde_json::json!({"error": "not found"}),
        ),
    }
}

fn resolve(
    mut s: TcpStream,
    r: &Req,
    root: &Path,
    st: &Mutex<State>,
    c: &serde_json::Value,
    authed: bool,
) {
    let (repo, rest) = r
        .path
        .trim_start_matches('/')
        .split_once("/resolve/")
        .unwrap();
    let Some((rev, file)) = rest.split_once('/') else {
        return json(
            &mut s,
            "404 Not Found",
            &serde_json::json!({"error": "not found"}),
        );
    };
    {
        let mut g = st.lock().unwrap();
        g.resolve += 1;
        let first = c["rate_limit_first"].as_u64().unwrap_or(0);
        if g.rate_limited < first {
            g.rate_limited += 1;
            drop(g);
            return send(
                &mut s,
                "429 Too Many Requests",
                &[("retry-after", "1".into())],
                b"slow down",
            );
        }
    }
    let gated = c["gated"]
        .as_array()
        .is_some_and(|a| a.iter().any(|g| g.as_str() == Some(repo)));
    if gated && !authed {
        return json(
            &mut s,
            "401 Unauthorized",
            &serde_json::json!({"error": "Access to model is restricted"}),
        );
    }
    // The pinned commit must be the one the API gave.
    let sha = std::fs::read_to_string(root.join("api/models").join(format!("{repo}.json")))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["sha"].as_str().map(str::to_owned));
    let path: PathBuf = root.join("files").join(repo).join(file);
    if sha.as_deref() != Some(rev) || file.contains("..") {
        return json(
            &mut s,
            "404 Not Found",
            &serde_json::json!({"error": "Revision not found"}),
        );
    }
    let Ok(mut f) = std::fs::File::open(&path) else {
        return json(
            &mut s,
            "404 Not Found",
            &serde_json::json!({"error": "Entry not found"}),
        );
    };
    let total = f.metadata().unwrap().len();
    let start = r
        .headers
        .get("range")
        .and_then(|v| v.strip_prefix("bytes="))
        .and_then(|v| v.strip_suffix('-'))
        .and_then(|v| v.parse::<u64>().ok());
    let (status, from) = match start {
        Some(b) if b < total => {
            st.lock().unwrap().ranged += 1;
            ("206 Partial Content", b)
        }
        Some(_) => {
            return send(
                &mut s,
                "416 Range Not Satisfiable",
                &[("content-range", format!("bytes */{total}"))],
                b"",
            );
        }
        None => ("200 OK", 0),
    };
    use std::io::Seek;
    f.seek(std::io::SeekFrom::Start(from)).unwrap();
    let len = total - from;
    let mut h = format!(
        "HTTP/1.1 {status}\r\ncontent-length: {len}\r\naccept-ranges: bytes\r\nconnection: close\r\n"
    );
    if from > 0 {
        h.push_str(&format!(
            "content-range: bytes {from}-{}/{total}\r\n",
            total - 1
        ));
    }
    h.push_str("\r\n");
    if s.write_all(h.as_bytes()).is_err() || r.method == "HEAD" {
        return;
    }
    let chunk_ms = c["chunk_ms"].as_u64().unwrap_or(0);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).unwrap_or(0);
        if n == 0 || s.write_all(&buf[..n]).is_err() {
            break;
        }
        if chunk_ms > 0 {
            std::thread::sleep(Duration::from_millis(chunk_ms));
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |k: &str| {
        args.iter()
            .position(|a| a == k)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let root = PathBuf::from(arg("--root").expect("--root DIR"));
    let l = TcpListener::bind(format!(
        "127.0.0.1:{}",
        arg("--port").unwrap_or_else(|| "0".into())
    ))
    .unwrap();
    let port = l.local_addr().unwrap().port();
    println!("listening http://127.0.0.1:{port}");
    let _ = std::io::stdout().flush();
    let st = Arc::new(Mutex::new(State::default()));
    for conn in l.incoming().flatten() {
        let (root, st) = (root.clone(), st.clone());
        std::thread::spawn(move || handle(conn, &root, &st, port));
    }
}
