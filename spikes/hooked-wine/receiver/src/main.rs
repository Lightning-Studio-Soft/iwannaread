//! Linux side of the hooked-wine test.
//!
//! ```text
//! hooked-wine-receiver [--url ws://127.0.0.1:6677] [--count N] [--linger-ms M]
//!                      [--timeout SECS] [--no-raw]     (SIGTERM: close and exit)
//! ```
//!
//! Runs two clients against the Textractor extension at the same time:
//!
//! - **`iwr_bus::hooked::TextractorSource`** with its defaults (the product's
//!   filter chain and repeat dropping): `{"event":"text",...}` lines. This is the
//!   path under test.
//! - **A raw tap**: a plain WebSocket connection that prints every frame as it
//!   arrives, before any filtering (`{"event":"raw_frame",...}`), so the report
//!   can show what the filters removed.
//!
//! Every event carries `clock`: `CLOCK_REALTIME`, `CLOCK_MONOTONIC` and
//! `CLOCK_MONOTONIC_RAW` read back to back right after the event, so a Windows
//! timestamp (Wine: `GetSystemTimePreciseAsFileTime` = `CLOCK_REALTIME`) can be
//! moved onto `CLOCK_MONOTONIC`, which is what `received_ns` uses.
//!
//! Exits 0 once `--count` filtered lines have arrived and `--linger-ms` has
//! passed (late duplicates would show up in that window), 1 on timeout. Both
//! connections are closed with a WebSocket closing handshake first:
//! textractor_websocket 0.2.0 takes Textractor down when a client just vanishes.

use std::time::Duration;

use futures::StreamExt;
use iwr_bus::clock::{CLOCK_NAME, monotonic_ns};
use iwr_bus::hooked::{SourceEvent, TextSource, TextractorSource};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

#[cfg(unix)]
fn clock() -> Value {
    use rustix::time::{ClockId, clock_gettime};
    let ns = |id| {
        let t = clock_gettime(id);
        (t.tv_sec as u64) * 1_000_000_000 + t.tv_nsec as u64
    };
    let rt = ns(ClockId::Realtime);
    let mono = ns(ClockId::Monotonic);
    let raw = ns(ClockId::MonotonicRaw);
    json!({"realtime_ns": rt, "monotonic_ns": mono, "monotonic_raw_ns": raw})
}

#[cfg(not(unix))]
fn clock() -> Value {
    json!({ "monotonic_ns": monotonic_ns() })
}

/// SIGTERM, so a test can stop the receiver and still get a polite close.
#[cfg(unix)]
fn terminate_signal() -> tokio::sync::mpsc::Receiver<()> {
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    if let Ok(mut sig) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        tokio::spawn(async move {
            if sig.recv().await.is_some() {
                let _ = tx.send(()).await;
            }
        });
    }
    rx
}

#[cfg(not(unix))]
fn terminate_signal() -> tokio::sync::mpsc::Receiver<()> {
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    std::mem::forget(tx);
    rx
}

/// Prints every frame until `stop` fires, then closes with a handshake: the
/// extension takes Textractor down when a client just vanishes.
async fn raw_tap(url: String, mut stop: tokio::sync::watch::Receiver<bool>) {
    loop {
        let mut ws = tokio::select! {
            _ = stop.changed() => return,
            r = tokio_tungstenite::connect_async(url.as_str()) => match r {
                Ok((ws, _)) => ws,
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            },
        };
        println!(
            "{}",
            json!({"event": "raw_connected", "url": url, "clock": clock()})
        );
        loop {
            let msg = tokio::select! {
                _ = stop.changed() => {
                    let closed = tokio::time::timeout(Duration::from_secs(1), async {
                        ws.close(None).await.is_ok() && {
                            while let Some(Ok(_)) = ws.next().await {}
                            true
                        }
                    })
                    .await
                    .unwrap_or(false);
                    println!("{}", json!({"event": "raw_closed", "handshake": closed}));
                    return;
                }
                m = ws.next() => m,
            };
            match msg {
                Some(Ok(Message::Text(t))) => {
                    let t_ns = monotonic_ns();
                    println!(
                        "{}",
                        json!({"event": "raw_frame", "text": t.as_str(), "t_ns": t_ns, "clock": clock()})
                    );
                }
                Some(Ok(_)) => {}
                Some(Err(e)) => {
                    println!("{}", json!({"event": "raw_error", "reason": e.to_string()}));
                    break;
                }
                None => break,
            }
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut args = std::env::args().skip(1);
    let mut source = TextractorSource::new();
    let mut count = 1usize;
    let mut linger = Duration::from_millis(3000);
    let mut timeout = Duration::from_secs(120);
    let mut raw = true;
    while let Some(a) = args.next() {
        let num = |v: Option<String>| v.and_then(|v| v.parse::<u64>().ok());
        match a.as_str() {
            "--url" => source = TextractorSource::with_url(args.next().unwrap_or_default()),
            "--count" => count = num(args.next()).unwrap_or(1) as usize,
            "--linger-ms" => linger = Duration::from_millis(num(args.next()).unwrap_or(3000)),
            "--timeout" => timeout = Duration::from_secs(num(args.next()).unwrap_or(120)),
            "--no-raw" => raw = false,
            other => {
                eprintln!("unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    println!(
        "{}",
        json!({
            "event": "start",
            "clock_name": CLOCK_NAME,
            "config": serde_json::to_value(&source.config).unwrap_or(Value::Null),
            "clock": clock(),
        })
    );
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let tap = raw.then(|| tokio::spawn(raw_tap(source.config.url.clone(), stop_rx)));

    let mut events = source.events();
    let mut seen = 0usize;
    let mut deadline: Option<tokio::time::Instant> = None;
    let hard = tokio::time::Instant::now() + timeout;
    let mut term = terminate_signal();
    let mut terminated = false;
    loop {
        let until = deadline.map_or(hard, |d| d.min(hard));
        let ev = tokio::select! {
            r = tokio::time::timeout_at(until, events.next()) => match r {
                Ok(Some(ev)) => ev,
                Ok(None) | Err(_) => break,
            },
            _ = term.recv() => {
                terminated = true;
                break;
            }
        };
        let line = match ev {
            SourceEvent::Connected { url } => {
                json!({"event": "connected", "url": url, "clock": clock()})
            }
            SourceEvent::Disconnected { reason, retry_in } => json!({
                "event": "disconnected", "reason": reason,
                "retry_in_ms": retry_in.as_millis() as u64, "clock": clock(),
            }),
            SourceEvent::Text(t) => {
                seen += 1;
                json!({
                    "event": "text", "seq": seen, "source": t.source.name(),
                    "text": t.segment.text, "raw": t.raw, "received_ns": t.received_ns,
                    "clock": clock(),
                })
            }
        };
        println!("{line}");
        if seen >= count && deadline.is_none() {
            deadline = Some(tokio::time::Instant::now() + linger);
        }
    }
    let ok = seen == count;
    let end = match (ok, terminated) {
        (true, _) => "done",
        (false, true) => "terminated",
        (false, false) if seen > count => "too_many",
        _ => "timeout",
    };
    println!(
        "{}",
        json!({"event": end, "texts": seen, "expected": count})
    );
    // Leave politely: dropping the iwr-bus stream starts its closing handshake
    // on this runtime (bounded by CLOSE_TIMEOUT); the raw tap closes its own.
    drop(events);
    let _ = stop_tx.send(true);
    if let Some(tap) = tap {
        let _ = tokio::time::timeout(Duration::from_secs(2), tap).await;
    }
    tokio::time::sleep(iwr_bus::hooked::CLOSE_TIMEOUT).await;
    println!("{}", json!({"event": "closed"}));
    std::process::exit(if ok { 0 } else { 1 });
}
