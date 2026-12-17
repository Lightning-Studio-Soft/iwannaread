//! Print what a hooked-text source delivers, as JSON lines.
//!
//! ```text
//! hooked_text (--textractor URL | --luna URL) [--count N] [--timeout SECS]
//! ```
//!
//! Exits 0 after `--count` text events, 1 on timeout. Used to check the client
//! against the sources' real server code (see docs/phase1/bus.md).

use std::time::Duration;

use futures::StreamExt;
use iwr_bus::hooked::{LunaSource, SourceEvent, TextSource, TextractorSource};
use serde_json::json;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut args = std::env::args().skip(1);
    let mut source: Option<Box<dyn TextSource>> = None;
    let mut count = 1usize;
    let mut timeout = Duration::from_secs(30);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--textractor" => {
                source = Some(Box::new(TextractorSource::with_url(
                    args.next().unwrap_or_default(),
                )))
            }
            "--luna" => {
                source = Some(Box::new(LunaSource::with_url(
                    args.next().unwrap_or_default(),
                )))
            }
            "--count" => count = args.next().and_then(|v| v.parse().ok()).unwrap_or(1),
            "--timeout" => {
                timeout =
                    Duration::from_secs(args.next().and_then(|v| v.parse().ok()).unwrap_or(30))
            }
            other => {
                eprintln!("unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    let Some(source) = source else {
        eprintln!("--textractor URL or --luna URL is required");
        std::process::exit(2);
    };
    let mut events = source.events();
    let mut seen = 0;
    let run = async {
        while let Some(ev) = events.next().await {
            let line = match ev {
                SourceEvent::Connected { url } => json!({"event": "connected", "url": url}),
                SourceEvent::Disconnected { reason, retry_in } => json!({
                    "event": "disconnected", "reason": reason, "retry_in_ms": retry_in.as_millis() as u64,
                }),
                SourceEvent::Text(t) => {
                    seen += 1;
                    json!({
                        "event": "text", "source": t.source.name(), "text": t.segment.text,
                        "raw": t.raw, "received_ns": t.received_ns,
                    })
                }
            };
            println!("{line}");
            if seen >= count {
                return true;
            }
        }
        false
    };
    let ok = tokio::time::timeout(timeout, run).await.unwrap_or(false);
    println!("{}", json!({"event": if ok { "done" } else { "timeout" }}));
    // Dropping the stream starts a closing handshake; let it finish before
    // exiting (textractor_websocket 0.2.0 dies when a client just vanishes).
    drop(events);
    tokio::time::sleep(iwr_bus::hooked::CLOSE_TIMEOUT).await;
    std::process::exit(if ok { 0 } else { 1 });
}
