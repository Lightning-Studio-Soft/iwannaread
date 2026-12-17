//! Incremental Server-Sent Events parser (WHATWG HTML "event stream" rules),
//! from the S3 spike (`spikes/ttft/src/sse.rs`).
//!
//! Bytes arrive in arbitrary chunks; `push` buffers partial lines and returns
//! every event completed by the chunk. Handles `\n`, `\r\n` and `\r` line
//! endings, `:` comments, multi-line `data:` fields and the single optional
//! space after the colon.

/// One dispatched event.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Event {
    /// The `event:` field, if any (`None` means the default type, "message").
    pub event: Option<String>,
    /// All `data:` lines joined with `\n`.
    pub data: String,
}

#[derive(Default)]
pub struct Parser {
    buf: Vec<u8>,
    /// The previous chunk ended in `\r`; a leading `\n` in the next chunk belongs to it.
    pending_cr: bool,
    event: Option<String>,
    data: Vec<String>,
    has_data: bool,
    started: bool,
}

impl Parser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed a chunk of bytes; returns the events it completes, in order.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Event> {
        let mut out = Vec::new();
        let mut bytes = chunk;
        if self.pending_cr {
            self.pending_cr = false;
            if bytes.first() == Some(&b'\n') {
                bytes = &bytes[1..];
            }
        }
        for &b in bytes {
            self.buf.push(b);
        }
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n' || b == b'\r') {
            let is_cr = self.buf[pos] == b'\r';
            let mut line: Vec<u8> = self.buf.drain(..=pos).collect();
            line.pop();
            if is_cr {
                match self.buf.first() {
                    Some(b'\n') => {
                        self.buf.remove(0);
                    }
                    Some(_) => {}
                    // The `\n` of a `\r\n` pair may arrive in the next chunk.
                    None => self.pending_cr = true,
                }
            }
            let mut line = String::from_utf8_lossy(&line).into_owned();
            if !self.started {
                self.started = true;
                if let Some(rest) = line.strip_prefix('\u{feff}') {
                    line = rest.to_string();
                }
            }
            if let Some(ev) = self.line(&line) {
                out.push(ev);
            }
        }
        out
    }

    fn line(&mut self, line: &str) -> Option<Event> {
        if line.is_empty() {
            let ev = self.has_data.then(|| Event {
                event: self.event.take(),
                data: self.data.join("\n"),
            });
            self.event = None;
            self.data.clear();
            self.has_data = false;
            return ev;
        }
        if line.starts_with(':') {
            return None;
        }
        let (field, value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };
        match field {
            "event" => self.event = Some(value.to_string()),
            "data" => {
                self.data.push(value.to_string());
                self.has_data = true;
            }
            _ => {} // `id`, `retry` and unknown fields are irrelevant here.
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(input: &[u8], chunk: usize) -> Vec<Event> {
        let mut p = Parser::new();
        input.chunks(chunk).flat_map(|c| p.push(c)).collect()
    }

    #[test]
    fn named_events_and_comments() {
        let s = b": hello\nevent: ping\ndata: {\"type\": \"ping\"}\n\ndata: x\n\n";
        let evs = all(s, 1000);
        assert_eq!(
            evs,
            vec![
                Event {
                    event: Some("ping".into()),
                    data: "{\"type\": \"ping\"}".into()
                },
                Event {
                    event: None,
                    data: "x".into()
                },
            ]
        );
    }

    #[test]
    fn byte_by_byte_and_crlf_split_across_chunks() {
        let s = b"event: a\r\ndata: 1\r\ndata:2\r\n\r\nevent: b\rdata: 3\r\r";
        for size in [1, 2, 3, 7, 100] {
            let evs = all(s, size);
            assert_eq!(evs.len(), 2, "chunk size {size}");
            assert_eq!(evs[0].data, "1\n2");
            assert_eq!(evs[1].event.as_deref(), Some("b"));
            assert_eq!(evs[1].data, "3");
        }
    }

    #[test]
    fn utf8_split_inside_a_character() {
        let s = "data: こんにちは\n\n".as_bytes();
        let evs = all(s, 1);
        assert_eq!(evs[0].data, "こんにちは");
    }

    #[test]
    fn event_without_data_is_not_dispatched() {
        assert!(all(b"event: x\n\n", 4).is_empty());
    }
}
