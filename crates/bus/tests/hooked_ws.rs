//! Hooked-text ingest against local mock WebSocket servers that replay frames in
//! the exact wire format of each source: one UTF-8 sentence per unmasked text
//! frame, no envelope (textractor_websocket `src/lib.rs`/`src/websocket.rs` at
//! 7bbf74e; LunaTranslator `tcpservice.py`/`websocket.py` at b0c0c2d). The
//! frames live in `tests/fixtures/*.jsonl` with the expected output of each.

// Helpers outside #[test] fns unwrap too; clippy.toml only exempts test fns.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::{Duration, Instant};

use futures::{SinkExt, StreamExt};
use iwr_bus::hooked::{Backoff, LunaSource, SourceEvent, TextSource, TextractorSource};
use serde::Deserialize;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};

#[derive(Debug, Deserialize)]
struct Frame {
    after_ms: u64,
    text: String,
    expect: Option<String>,
}

fn fixture(name: &str) -> Vec<Frame> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// Accept one client, record its request path, replay `frames`, then close.
/// Requests for any path other than `only_path` get a 404, as Luna does.
#[allow(clippy::result_large_err)] // the tungstenite callback signature
async fn serve_once(listener: &TcpListener, frames: &[Frame], only_path: Option<&str>) -> String {
    let (stream, _) = listener.accept().await.unwrap();
    let mut path = String::new();
    let callback = |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
        path = req.uri().path().to_owned();
        match only_path {
            Some(p) if p != req.uri().path() => {
                let mut r = ErrorResponse::new(Some("Not Found".into()));
                *r.status_mut() = tokio_tungstenite::tungstenite::http::StatusCode::NOT_FOUND;
                Err(r)
            }
            _ => Ok(resp),
        }
    };
    let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(stream, callback).await else {
        return path;
    };
    for f in frames {
        tokio::time::sleep(Duration::from_millis(f.after_ms)).await;
        ws.send(Message::Text(f.text.clone().into())).await.unwrap();
    }
    let _ = ws.close(None).await;
    path
}

/// Collect events until `n` texts arrived (or the timeout passes).
async fn collect_texts(
    events: &mut (impl futures::Stream<Item = SourceEvent> + Unpin),
    n: usize,
    timeout: Duration,
) -> (Vec<SourceEvent>, Vec<iwr_bus::HookedText>) {
    let mut all = Vec::new();
    let mut texts = Vec::new();
    let deadline = Instant::now() + timeout;
    while texts.len() < n {
        let left = deadline.saturating_duration_since(Instant::now());
        let Ok(Some(ev)) = tokio::time::timeout(left, events.next()).await else {
            break;
        };
        if let SourceEvent::Text(t) = &ev {
            texts.push(t.clone());
        }
        all.push(ev);
    }
    (all, texts)
}

async fn next(events: &mut futures::stream::BoxStream<'static, SourceEvent>) -> SourceEvent {
    tokio::time::timeout(Duration::from_secs(5), events.next())
        .await
        .expect("an event within 5 s")
        .expect("the stream never ends")
}

fn write_evidence(name: &str, value: &serde_json::Value) {
    if let Some(dir) = common::evidence_dir() {
        std::fs::write(dir.join(name), serde_json::to_string_pretty(value).unwrap()).unwrap();
    }
}

#[tokio::test]
async fn textractor_frames_are_filtered_like_luna() {
    let frames = fixture("textractor-frames.jsonl");
    let expected: Vec<String> = frames.iter().filter_map(|f| f.expect.clone()).collect();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { serve_once(&listener, &frames, None).await });

    let source = TextractorSource::with_url(&url);
    let mut events = source.events();
    let (all, texts) = collect_texts(&mut events, expected.len(), Duration::from_secs(10)).await;
    let path = server.await.unwrap();

    assert!(matches!(&all[0], SourceEvent::Connected { url: u } if *u == url));
    let got: Vec<&str> = texts.iter().map(|t| t.segment.text.as_str()).collect();
    assert_eq!(got, expected);
    assert!(
        texts
            .iter()
            .all(|t| t.source == iwr_bus::hooked::SourceKind::Textractor)
    );
    assert!(
        texts
            .windows(2)
            .all(|w| w[0].received_ns <= w[1].received_ns)
    );
    assert_eq!(
        texts[0].raw,
        "恵恵恵麻麻麻さささんんんははは再再再びびび液液液タタタブブブへへへ視視視線線線ををを落落落とととすすす。。。"
    );
    // textractor_websocket ignores the path; the client asks for "/".
    assert_eq!(path, "/");
    write_evidence(
        "bus-hooked-textractor.json",
        &serde_json::json!({
            "url": url,
            "request_path": path,
            "texts": texts.iter().map(|t| serde_json::json!({
                "raw": t.raw, "text": t.segment.text, "received_ns": t.received_ns,
            })).collect::<Vec<_>>(),
        }),
    );
}

#[tokio::test]
async fn luna_origin_endpoint_path_and_no_double_filtering() {
    let frames = fixture("luna-origin-frames.jsonl");
    let expected: Vec<String> = frames.iter().filter_map(|f| f.expect.clone()).collect();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server =
        tokio::spawn(async move { serve_once(&listener, &frames, Some(LunaSource::PATH)).await });

    let source = LunaSource::on_port(port);
    let mut events = source.events();
    let (_all, texts) = collect_texts(&mut events, expected.len(), Duration::from_secs(10)).await;
    let path = server.await.unwrap();
    assert_eq!(path, "/api/ws/text/origin");
    let got: Vec<&str> = texts.iter().map(|t| t.segment.text.as_str()).collect();
    assert_eq!(got, expected);
    assert!(
        texts
            .iter()
            .all(|t| t.source == iwr_bus::hooked::SourceKind::Luna)
    );
    write_evidence(
        "bus-hooked-luna.json",
        &serde_json::json!({
            "port": port,
            "request_path": path,
            "texts": got,
        }),
    );
}

#[tokio::test]
async fn wrong_path_is_a_failed_handshake_then_retry() {
    // A Luna that only serves another path: the handshake gets a 404 and the
    // client keeps retrying with backoff instead of giving up.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            serve_once(&listener, &[], Some("/somewhere/else")).await;
        }
    });
    let mut source = LunaSource::on_port(port);
    source.config.backoff = Backoff {
        initial: Duration::from_millis(20),
        max: Duration::from_millis(80),
        factor: 2.0,
    };
    let mut events = source.events();
    let mut delays = Vec::new();
    for _ in 0..4 {
        match tokio::time::timeout(Duration::from_secs(5), events.next()).await {
            Ok(Some(SourceEvent::Disconnected { reason, retry_in })) => {
                assert!(reason.contains("404"), "{reason}");
                delays.push(retry_in);
            }
            other => panic!("expected a failed handshake, got {other:?}"),
        }
    }
    assert_eq!(delays, [20, 40, 80, 80].map(Duration::from_millis).to_vec());
}

#[tokio::test]
async fn reconnects_with_backoff_after_the_server_goes_away() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("ws://{addr}");
    let first = vec![Frame {
        after_ms: 0,
        text: "一つ目".into(),
        expect: None,
    }];
    let server = tokio::spawn(async move {
        serve_once(&listener, &first, None).await;
        // listener dropped here: the port refuses connections for a while
    });

    let mut source = TextractorSource::with_url(&url);
    source.config.backoff = Backoff {
        initial: Duration::from_millis(50),
        max: Duration::from_millis(400),
        factor: 2.0,
    };
    let mut events = source.events();
    let mut log = Vec::new();
    let t0 = Instant::now();
    let ev = next(&mut events).await;
    assert!(matches!(ev, SourceEvent::Connected { .. }), "{ev:?}");
    log.push(ev);
    let ev = next(&mut events).await;
    assert!(
        matches!(&ev, SourceEvent::Text(t) if t.segment.text == "一つ目"),
        "{ev:?}"
    );
    log.push(ev);
    server.await.unwrap();

    // The server closed and nobody listens: Disconnected with growing delays.
    let mut delays = Vec::new();
    while delays.len() < 4 {
        let ev = next(&mut events).await;
        match &ev {
            SourceEvent::Disconnected { retry_in, .. } => delays.push(*retry_in),
            other => panic!("expected Disconnected, got {other:?}"),
        }
        log.push(ev);
    }
    assert_eq!(
        delays,
        [50, 100, 200, 400].map(Duration::from_millis).to_vec()
    );

    // The server comes back on the same port; the client finds it on its own.
    let listener = TcpListener::bind(addr).await.unwrap();
    let back = tokio::spawn(async move {
        let second = vec![Frame {
            after_ms: 0,
            text: "二つ目".into(),
            expect: None,
        }];
        serve_once(&listener, &second, None).await;
    });
    let mut reconnected = false;
    loop {
        let ev = next(&mut events).await;
        let done = matches!(&ev, SourceEvent::Text(t) if t.segment.text == "二つ目");
        reconnected |= matches!(ev, SourceEvent::Connected { .. });
        log.push(ev);
        if done {
            break;
        }
    }
    assert!(reconnected);
    back.await.unwrap();
    write_evidence(
        "bus-hooked-reconnect.json",
        &serde_json::json!({
            "elapsed_ms": t0.elapsed().as_millis() as u64,
            "events": log.iter().map(|e| format!("{e:?}")).collect::<Vec<_>>(),
        }),
    );
}

#[tokio::test]
async fn answers_server_pings() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        ws.send(Message::Ping(b"iwr".to_vec().into()))
            .await
            .unwrap();
        let reply = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        ws.send(Message::Text("done".into())).await.unwrap();
        let _ = ws.close(None).await;
        reply
    });
    let source = TextractorSource::with_url(&url);
    let mut events = source.events();
    let (_all, texts) = collect_texts(&mut events, 1, Duration::from_secs(10)).await;
    assert_eq!(texts[0].segment.text, "done");
    let reply = server.await.unwrap();
    assert_eq!(reply, Message::Pong(b"iwr".to_vec().into()));
}

/// What a server sees after its client goes away: `Close`, then the end of the
/// stream (a completed closing handshake), or an error.
async fn server_sees_after_client_leaves(listener: TcpListener) -> Vec<String> {
    let (stream, _) = listener.accept().await.unwrap();
    let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
    ws.send(Message::Text("おはよう".into())).await.unwrap();
    let mut seen = Vec::new();
    loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next()).await {
            Ok(Some(Ok(Message::Close(_)))) => seen.push("close".to_owned()),
            Ok(Some(Ok(other))) => seen.push(format!("message {other:?}")),
            Ok(Some(Err(e))) => {
                seen.push(format!("error {e:?}"));
                break;
            }
            Ok(None) => {
                seen.push("end".to_owned());
                break;
            }
            Err(_) => {
                seen.push("timeout".to_owned());
                break;
            }
        }
    }
    seen
}

/// textractor_websocket 0.2.0 panics on any read error but a completed close
/// (`ConnectionClosed`), and Textractor then aborts on the next sentence
/// (docs/phase1/hooked-wine.md). So dropping the event stream must close with a
/// handshake, which the server sees here as `close` then `end`. A client that
/// just drops its socket gives the error the extension dies on.
#[tokio::test]
async fn dropping_the_stream_closes_with_a_handshake() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(server_sees_after_client_leaves(listener));
    let source = TextractorSource::with_url(&url);
    let mut events = source.events();
    let (_all, texts) = collect_texts(&mut events, 1, Duration::from_secs(10)).await;
    assert_eq!(texts[0].segment.text, "おはよう");
    drop(events);
    let graceful = server.await.unwrap();
    assert_eq!(graceful, ["close", "end"], "server saw {graceful:?}");

    // The control: a bare client dropped without closing.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(server_sees_after_client_leaves(listener));
    let (mut ws, _) = tokio_tungstenite::connect_async(url.as_str())
        .await
        .unwrap();
    let _ = ws.next().await;
    drop(ws);
    let abrupt = server.await.unwrap();
    assert_eq!(abrupt.len(), 1, "server saw {abrupt:?}");
    assert!(
        abrupt[0].contains("ResetWithoutClosingHandshake"),
        "server saw {abrupt:?}"
    );
    write_evidence(
        "bus-hooked-close.json",
        &serde_json::json!({"dropped_stream": graceful, "bare_client_dropped": abrupt}),
    );
}
