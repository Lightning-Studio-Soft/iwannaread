//! Just enough HTTP/1.1: read one request head, decide what it gets, write
//! one response and close. Only `GET`, only a handful of paths, every one of
//! them behind the token.

use data_encoding::BASE64;
use tokio::io::{AsyncRead, AsyncReadExt};

use crate::token::Token;

/// The largest request head read, in bytes.
pub const MAX_HEAD: usize = 8 * 1024;
const MAX_HEADERS: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Request {
    pub method: String,
    pub path: String,
    pub query: String,
    /// Names lower-cased.
    pub headers: Vec<(String, String)>,
}

impl Request {
    /// The first header called `name` (lower-case).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Debug)]
pub(crate) enum HeadError {
    /// The head is longer than [`MAX_HEAD`].
    TooLarge,
    Malformed,
    /// The peer closed before sending a whole head.
    Eof,
    Io,
}

/// Read until the end of the request head. Returns the bytes read and where
/// the head ends; anything after it (a WebSocket client's first frame, if it
/// did not wait) is kept for the WebSocket.
pub(crate) async fn read_head<S: AsyncRead + Unpin>(
    stream: &mut S,
) -> Result<(Vec<u8>, usize), HeadError> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 2048];
    loop {
        let n = stream.read(&mut chunk).await.map_err(|_| HeadError::Io)?;
        if n == 0 {
            return Err(HeadError::Eof);
        }
        let from = buf.len().saturating_sub(3);
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf[from..].windows(4).position(|w| w == b"\r\n\r\n") {
            let end = from + i + 4;
            if end > MAX_HEAD {
                return Err(HeadError::TooLarge);
            }
            return Ok((buf, end));
        }
        if buf.len() >= MAX_HEAD {
            return Err(HeadError::TooLarge);
        }
    }
}

/// Parse a complete request head.
pub(crate) fn parse(head: &[u8]) -> Result<Request, HeadError> {
    let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
    let mut req = httparse::Request::new(&mut headers);
    match req.parse(head) {
        Ok(httparse::Status::Complete(_)) => {}
        Ok(httparse::Status::Partial) => return Err(HeadError::Malformed),
        Err(httparse::Error::TooManyHeaders) => return Err(HeadError::TooLarge),
        Err(_) => return Err(HeadError::Malformed),
    }
    let (Some(method), Some(target)) = (req.method, req.path) else {
        return Err(HeadError::Malformed);
    };
    if !target.starts_with('/') {
        return Err(HeadError::Malformed);
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let headers = req
        .headers
        .iter()
        .map(|h| {
            (
                h.name.to_ascii_lowercase(),
                String::from_utf8_lossy(h.value).trim().to_owned(),
            )
        })
        .collect();
    Ok(Request {
        method: method.to_owned(),
        path: path.to_owned(),
        query: query.to_owned(),
        headers,
    })
}

/// The first value of `name` in a query string. No percent-decoding: the
/// token's alphabet (base64url) never needs it.
pub(crate) fn query_param<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (k == name).then_some(v)
    })
}

/// The files the page is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asset {
    Index,
    AppJs,
    AppCss,
    ThemeCss,
    Icon,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Decision {
    Serve(Asset),
    /// A valid WebSocket upgrade to `/ws`, with its `Sec-WebSocket-Key`.
    Upgrade {
        key: String,
    },
    Reject(u16),
}

/// What a request gets. Every request without the right token gets 403,
/// whatever its method or path.
pub(crate) fn decide(req: &Request, token: &Token) -> Decision {
    let authorised = query_param(&req.query, "t").is_some_and(|t| token.matches(t.as_bytes()));
    if !authorised {
        return Decision::Reject(403);
    }
    if req.method != "GET" {
        return Decision::Reject(405);
    }
    match req.path.as_str() {
        "/" | "/index.html" => Decision::Serve(Asset::Index),
        "/app.js" => Decision::Serve(Asset::AppJs),
        "/app.css" => Decision::Serve(Asset::AppCss),
        "/theme.css" => Decision::Serve(Asset::ThemeCss),
        "/icon.svg" => Decision::Serve(Asset::Icon),
        "/ws" => websocket(req),
        _ => Decision::Reject(404),
    }
}

fn has_token(list: &str, token: &str) -> bool {
    list.split(',')
        .any(|t| t.trim().eq_ignore_ascii_case(token))
}

/// Checks a WebSocket upgrade (RFC 6455 §4.2.1), plus a same-origin check:
/// a browser always sends `Origin`, and it must be this server.
fn websocket(req: &Request) -> Decision {
    let upgrade = req
        .header("upgrade")
        .is_some_and(|u| has_token(u, "websocket"));
    let connection = req
        .header("connection")
        .is_some_and(|c| has_token(c, "upgrade"));
    if !upgrade || !connection {
        return Decision::Reject(426);
    }
    if req.header("sec-websocket-version") != Some("13") {
        return Decision::Reject(426);
    }
    let Some(key) = req.header("sec-websocket-key") else {
        return Decision::Reject(400);
    };
    if BASE64.decode(key.as_bytes()).map(|k| k.len()) != Ok(16) {
        return Decision::Reject(400);
    }
    let Some(host) = req.header("host") else {
        return Decision::Reject(400);
    };
    if let Some(origin) = req.header("origin")
        && !origin.eq_ignore_ascii_case(&format!("http://{host}"))
    {
        return Decision::Reject(403);
    }
    Decision::Upgrade {
        key: key.to_owned(),
    }
}

/// `Host` if it is a plain host[:port] (letters, digits, `.-:[]`), so it can
/// go into the CSP without changing its meaning.
pub(crate) fn safe_host(host: &str) -> Option<&str> {
    let ok = !host.is_empty()
        && host.len() <= 255
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b));
    ok.then_some(host)
}

/// The page may load only its own files and talk only to its own WebSocket;
/// no inline script or style, no frames, no forms, and (where supported) no
/// HTML from strings at all (Trusted Types with no policy).
pub(crate) fn csp(host: Option<&str>) -> String {
    let ws = host
        .and_then(safe_host)
        .map(|h| format!(" ws://{h}"))
        .unwrap_or_default();
    format!(
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; \
         connect-src 'self'{ws}; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; \
         require-trusted-types-for 'script'; trusted-types 'none'"
    )
}

pub(crate) fn reason(status: u16) -> &'static str {
    match status {
        101 => "Switching Protocols",
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        426 => "Upgrade Required",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

/// A complete response with the security headers every response carries.
pub(crate) fn response(
    status: u16,
    content_type: &str,
    body: &[u8],
    host: Option<&str>,
) -> Vec<u8> {
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {len}\r\n\
         Cache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Referrer-Policy: no-referrer\r\n\
         Content-Security-Policy: {csp}\r\n\
         X-Frame-Options: DENY\r\n\
         Cross-Origin-Opener-Policy: same-origin\r\n\
         Cross-Origin-Resource-Policy: same-origin\r\n\
         Permissions-Policy: camera=(), microphone=(), geolocation=(), screen-wake-lock=(self)\r\n\
         Connection: close\r\n",
        reason = reason(status),
        len = body.len(),
        csp = csp(host),
    );
    match status {
        405 => head.push_str("Allow: GET\r\n"),
        426 => head.push_str("Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\n"),
        503 => head.push_str("Retry-After: 5\r\n"),
        _ => {}
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    out.extend_from_slice(body);
    out
}

/// A short plain-text error response.
pub(crate) fn status_response(status: u16, host: Option<&str>) -> Vec<u8> {
    let body = format!("{status} {}\n", reason(status));
    response(status, "text/plain; charset=utf-8", body.as_bytes(), host)
}

/// The 101 that switches to WebSocket.
pub(crate) fn switching_protocols(key: &str) -> Vec<u8> {
    let accept = tokio_tungstenite::tungstenite::handshake::derive_accept_key(key.as_bytes());
    format!(
        "HTTP/1.1 101 Switching Protocols\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\n\r\n"
    )
    .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "abcdefghijklmnopqrstuv";

    fn token() -> Token {
        Token::parse(TOKEN).unwrap()
    }

    fn req(raw: &str) -> Request {
        parse(raw.as_bytes()).unwrap()
    }

    fn ws_req(target: &str, extra: &str) -> Request {
        req(&format!(
            "GET {target} HTTP/1.1\r\nHost: 192.168.0.20:47615\r\nUpgrade: websocket\r\n\
             Connection: keep-alive, Upgrade\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n{extra}\r\n"
        ))
    }

    #[test]
    fn parses_method_path_query_and_headers() {
        let r = req("GET /app.js?t=abc&v=2 HTTP/1.1\r\nHost: x\r\nX-Thing:  y \r\n\r\n");
        assert_eq!(r.method, "GET");
        assert_eq!(r.path, "/app.js");
        assert_eq!(r.query, "t=abc&v=2");
        assert_eq!(r.header("host"), Some("x"));
        assert_eq!(r.header("x-thing"), Some("y"));
        assert_eq!(query_param(&r.query, "t"), Some("abc"));
        assert_eq!(query_param(&r.query, "v"), Some("2"));
        assert_eq!(query_param(&r.query, "missing"), None);
        assert_eq!(query_param("tt=1&t=2", "t"), Some("2"));
    }

    #[test]
    fn malformed_heads_are_refused() {
        for raw in [
            "GARBAGE\r\n\r\n",
            "GET http://evil/ HTTP/1.1\r\n\r\n",
            "GET / HTTP/1.1\r\nBad Header\r\n\r\n",
            "GET / HTTP/1.1\r\n",
        ] {
            assert!(parse(raw.as_bytes()).is_err(), "{raw:?}");
        }
        let many: String = (0..40).map(|i| format!("H{i}: v\r\n")).collect();
        assert!(matches!(
            parse(format!("GET / HTTP/1.1\r\n{many}\r\n").as_bytes()),
            Err(HeadError::TooLarge)
        ));
    }

    #[test]
    fn every_request_without_the_token_is_403() {
        let t = token();
        for raw in [
            "GET / HTTP/1.1\r\n\r\n",
            "GET /?t= HTTP/1.1\r\n\r\n",
            "GET /?t=abcdefghijklmnopqrstuw HTTP/1.1\r\n\r\n",
            "GET /?T=abcdefghijklmnopqrstuv HTTP/1.1\r\n\r\n",
            "GET /?t=abcdefghijklmnopqrstuv0 HTTP/1.1\r\n\r\n",
            "GET /app.js HTTP/1.1\r\n\r\n",
            "GET /nothing-here HTTP/1.1\r\n\r\n",
            "POST /?x=1 HTTP/1.1\r\n\r\n",
        ] {
            assert_eq!(decide(&req(raw), &t), Decision::Reject(403), "{raw:?}");
        }
        assert_eq!(
            decide(&ws_req("/ws", ""), &t),
            Decision::Reject(403),
            "WebSocket without a token"
        );
    }

    #[test]
    fn with_the_token_only_get_and_known_paths() {
        let t = token();
        let r = |m: &str, p: &str| req(&format!("{m} {p}?t={TOKEN} HTTP/1.1\r\n\r\n"));
        assert_eq!(decide(&r("GET", "/"), &t), Decision::Serve(Asset::Index));
        assert_eq!(
            decide(&r("GET", "/app.js"), &t),
            Decision::Serve(Asset::AppJs)
        );
        assert_eq!(
            decide(&r("GET", "/app.css"), &t),
            Decision::Serve(Asset::AppCss)
        );
        assert_eq!(
            decide(&r("GET", "/theme.css"), &t),
            Decision::Serve(Asset::ThemeCss)
        );
        assert_eq!(
            decide(&r("GET", "/icon.svg"), &t),
            Decision::Serve(Asset::Icon)
        );
        for m in ["POST", "PUT", "DELETE", "HEAD", "OPTIONS"] {
            assert_eq!(decide(&r(m, "/"), &t), Decision::Reject(405), "{m}");
        }
        for p in ["/../etc/passwd", "/favicon.ico", "/APP.JS", "/ws/"] {
            assert_eq!(decide(&r("GET", p), &t), Decision::Reject(404), "{p}");
        }
        // A plain GET of /ws is not an upgrade.
        assert_eq!(decide(&r("GET", "/ws"), &t), Decision::Reject(426));
    }

    #[test]
    fn websocket_upgrades_are_checked() {
        let t = token();
        let target = format!("/ws?t={TOKEN}");
        assert_eq!(
            decide(&ws_req(&target, ""), &t),
            Decision::Upgrade {
                key: "dGhlIHNhbXBsZSBub25jZQ==".into()
            }
        );
        assert!(matches!(
            decide(
                &ws_req(&target, "Origin: http://192.168.0.20:47615\r\n"),
                &t
            ),
            Decision::Upgrade { .. }
        ));
        assert_eq!(
            decide(&ws_req(&target, "Origin: http://evil.example\r\n"), &t),
            Decision::Reject(403),
            "cross-site WebSocket"
        );
        let bad_version = req(&format!(
            "GET {target} HTTP/1.1\r\nHost: h\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Version: 8\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        ));
        assert_eq!(decide(&bad_version, &t), Decision::Reject(426));
        let bad_key = req(&format!(
            "GET {target} HTTP/1.1\r\nHost: h\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: c2hvcnQ=\r\n\r\n"
        ));
        assert_eq!(decide(&bad_key, &t), Decision::Reject(400));
    }

    #[test]
    fn accept_key_matches_rfc_6455_example() {
        let r = String::from_utf8(switching_protocols("dGhlIHNhbXBsZSBub25jZQ==")).unwrap();
        assert!(r.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"));
        assert!(r.starts_with("HTTP/1.1 101 "));
    }

    #[test]
    fn responses_carry_the_security_headers() {
        let r =
            String::from_utf8(response(200, "text/html", b"hi", Some("10.0.0.2:47615"))).unwrap();
        for h in [
            "Cache-Control: no-store\r\n",
            "X-Content-Type-Options: nosniff\r\n",
            "Referrer-Policy: no-referrer\r\n",
            "Content-Length: 2\r\n",
            "connect-src 'self' ws://10.0.0.2:47615;",
            "default-src 'none';",
            "script-src 'self';",
            "style-src 'self';",
            "frame-ancestors 'none'",
        ] {
            assert!(r.contains(h), "missing {h:?} in {r}");
        }
        assert!(!r.contains("unsafe-inline"));
        assert!(!r.to_ascii_lowercase().contains("set-cookie"));
        assert!(r.ends_with("\r\n\r\nhi"));
        // A hostile Host header never reaches the CSP.
        let evil = csp(Some("x; script-src *"));
        assert!(!evil.contains('*'), "{evil}");
        assert!(
            status_response(405, None)
                .windows(10)
                .any(|w| w == b"Allow: GET")
        );
    }

    #[tokio::test]
    async fn read_head_stops_at_the_blank_line_and_caps_the_size() {
        let (mut a, mut b) = tokio::io::duplex(64 * 1024);
        use tokio::io::AsyncWriteExt;
        a.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\nEXTRA")
            .await
            .unwrap();
        let (buf, end) = read_head(&mut b).await.unwrap();
        assert_eq!(&buf[end..], b"EXTRA");
        let (mut a, mut b) = tokio::io::duplex(64 * 1024);
        a.write_all(&vec![b'a'; MAX_HEAD + 10]).await.unwrap();
        assert!(matches!(read_head(&mut b).await, Err(HeadError::TooLarge)));
        let (a, mut b) = tokio::io::duplex(1024);
        drop(a);
        assert!(matches!(read_head(&mut b).await, Err(HeadError::Eof)));
    }
}
