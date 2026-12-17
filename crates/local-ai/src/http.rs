//! A small blocking HTTP/1.1 client for 127.0.0.1 (and a user's LAN server):
//! health checks, `/v1/models`, Ollama's `/api/*`. Plain HTTP only, one
//! request per connection, so there is no pool and no TLS to carry.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

/// `http://host[:port]/path` taken apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl Url {
    pub fn parse(s: &str) -> Result<Self, String> {
        let rest = s
            .trim()
            .strip_prefix("http://")
            .ok_or_else(|| format!("{s:?} is not an http:// address"))?;
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) if !h.ends_with(']') || h.starts_with('[') => (
                h.trim_matches(['[', ']']),
                p.parse::<u16>().map_err(|_| format!("bad port in {s:?}"))?,
            ),
            _ => (authority, 80),
        };
        if host.is_empty() {
            return Err(format!("no host in {s:?}"));
        }
        Ok(Self {
            host: host.to_owned(),
            port,
            path: path.to_owned(),
        })
    }

    /// `base` and `more` joined with exactly one `/`.
    pub fn join(base: &str, more: &str) -> String {
        format!(
            "{}/{}",
            base.trim_end_matches('/'),
            more.trim_start_matches('/')
        )
    }
}

/// A response whose body has been read whole.
#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Response {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    pub fn json(&self) -> Result<serde_json::Value, String> {
        serde_json::from_slice(&self.body).map_err(|e| e.to_string())
    }
}

fn connect(u: &Url, timeout: Duration) -> Result<TcpStream, String> {
    let addr = (u.host.as_str(), u.port)
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .next()
        .ok_or("no address")?;
    let s = TcpStream::connect_timeout(&addr, timeout).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    s.set_write_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    Ok(s)
}

/// Sends the request and returns the reader positioned at the body, with the
/// status and whether the body is chunked (or its length).
fn send(
    method: &str,
    url: &str,
    body: Option<&[u8]>,
    bearer: Option<&str>,
    timeout: Duration,
) -> Result<(BufReader<TcpStream>, u16, Option<usize>, bool), String> {
    let u = Url::parse(url)?;
    let mut s = connect(&u, timeout)?;
    let mut head = format!(
        "{method} {} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\nAccept: */*\r\n",
        u.path, u.host, u.port
    );
    if let Some(k) = bearer {
        head.push_str(&format!("Authorization: Bearer {k}\r\n"));
    }
    if let Some(b) = body {
        head.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            b.len()
        ));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes()).map_err(|e| e.to_string())?;
    if let Some(b) = body {
        s.write_all(b).map_err(|e| e.to_string())?;
    }
    let mut r = BufReader::new(s);
    let mut line = String::new();
    r.read_line(&mut line).map_err(|e| e.to_string())?;
    let status = line
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse::<u16>().ok())
        .ok_or_else(|| format!("not an HTTP answer: {:?}", line.trim()))?;
    let (mut len, mut chunked) = (None, false);
    loop {
        line.clear();
        if r.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            break;
        }
        let l = line.trim_end().to_ascii_lowercase();
        if l.is_empty() {
            break;
        }
        if let Some(v) = l.strip_prefix("content-length:") {
            len = v.trim().parse().ok();
        }
        if l.starts_with("transfer-encoding:") && l.contains("chunked") {
            chunked = true;
        }
    }
    Ok((r, status, len, chunked))
}

/// Reads the next chunk of a chunked body; `None` at the end.
fn next_chunk(r: &mut BufReader<TcpStream>) -> Result<Option<Vec<u8>>, String> {
    let mut line = String::new();
    r.read_line(&mut line).map_err(|e| e.to_string())?;
    let n = usize::from_str_radix(line.trim().split(';').next().unwrap_or("0"), 16)
        .map_err(|_| "bad chunk size".to_owned())?;
    if n == 0 {
        return Ok(None);
    }
    let mut buf = vec![0; n];
    r.read_exact(&mut buf).map_err(|e| e.to_string())?;
    let mut crlf = [0; 2];
    r.read_exact(&mut crlf).map_err(|e| e.to_string())?;
    Ok(Some(buf))
}

/// One request, the whole answer.
pub fn request(
    method: &str,
    url: &str,
    body: Option<&serde_json::Value>,
    bearer: Option<&str>,
    timeout: Duration,
) -> Result<Response, String> {
    let bytes = body.map(|b| b.to_string().into_bytes());
    let (mut r, status, len, chunked) = send(method, url, bytes.as_deref(), bearer, timeout)?;
    let mut out = Vec::new();
    if chunked {
        while let Some(c) = next_chunk(&mut r)? {
            out.extend(c);
        }
    } else if let Some(n) = len {
        out.resize(n, 0);
        r.read_exact(&mut out).map_err(|e| e.to_string())?;
    } else {
        r.read_to_end(&mut out).map_err(|e| e.to_string())?;
    }
    Ok(Response { status, body: out })
}

pub fn get(url: &str, bearer: Option<&str>, timeout: Duration) -> Result<Response, String> {
    request("GET", url, None, bearer, timeout)
}

/// A POST whose answer is a stream of JSON lines (Ollama's `/api/pull`);
/// `on_line` gets each line and returns false to stop.
pub fn post_lines(
    url: &str,
    body: &serde_json::Value,
    timeout: Duration,
    mut on_line: impl FnMut(&str) -> bool,
) -> Result<u16, String> {
    let bytes = body.to_string().into_bytes();
    let (mut r, status, len, chunked) = send("POST", url, Some(&bytes), None, timeout)?;
    let mut pending = Vec::new();
    let mut feed = |data: &[u8], pending: &mut Vec<u8>| -> bool {
        pending.extend_from_slice(data);
        while let Some(i) = pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = pending.drain(..=i).collect();
            if !on_line(String::from_utf8_lossy(&line).trim()) {
                return false;
            }
        }
        true
    };
    if chunked {
        while let Some(c) = next_chunk(&mut r)? {
            if !feed(&c, &mut pending) {
                return Ok(status);
            }
        }
    } else {
        let mut all = Vec::new();
        match len {
            Some(n) => {
                all.resize(n, 0);
                r.read_exact(&mut all).map_err(|e| e.to_string())?;
            }
            None => {
                r.read_to_end(&mut all).map_err(|e| e.to_string())?;
            }
        }
        feed(&all, &mut pending);
    }
    if !pending.is_empty() {
        on_line(String::from_utf8_lossy(&pending).trim());
    }
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_taken_apart() {
        let u = Url::parse("http://127.0.0.1:18473/v1").unwrap();
        assert_eq!(
            (u.host.as_str(), u.port, u.path.as_str()),
            ("127.0.0.1", 18473, "/v1")
        );
        let u = Url::parse("http://localhost").unwrap();
        assert_eq!((u.port, u.path.as_str()), (80, "/"));
        assert!(Url::parse("https://x").is_err());
        assert!(Url::parse("127.0.0.1:1").is_err());
        assert_eq!(Url::join("http://a/v1/", "/models"), "http://a/v1/models");
    }
}
