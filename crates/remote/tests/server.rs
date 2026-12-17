//! The real server on 127.0.0.1: HTTP answers, the token, WebSocket viewers,
//! streaming, late joiners, limits and shutdown.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use iwr_remote::{Block, Rect, RemoteConfig, RemoteView, Size, Update, ViewState};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

const TOKEN: &str = "TestTokenTestTokenTest";

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn start(max_clients: usize) -> RemoteView {
    RemoteView::start(RemoteConfig {
        bind: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
        token: Some(TOKEN.into()),
        max_clients,
        ..RemoteConfig::default()
    })
    .unwrap()
}

/// One raw HTTP exchange; returns (status, head, body).
async fn http(view: &RemoteView, raw: &str) -> (u16, String, String) {
    let mut s = TcpStream::connect(view.local_addr()).await.unwrap();
    s.write_all(raw.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut buf = [0u8; 4096];
        loop {
            match s.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
            }
        }
    })
    .await
    .unwrap();
    let text = String::from_utf8_lossy(&out).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head[9..12].parse().unwrap();
    (status, head.to_owned(), body.to_owned())
}

fn get(path: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
}

fn ws_url(view: &RemoteView, token: Option<&str>) -> String {
    let port = view.local_addr().port();
    match token {
        Some(t) => format!("ws://127.0.0.1:{port}/ws?t={t}"),
        None => format!("ws://127.0.0.1:{port}/ws"),
    }
}

async fn connect(view: &RemoteView) -> Ws {
    connect_async(ws_url(view, Some(TOKEN))).await.unwrap().0
}

/// The next JSON message, skipping heartbeats.
async fn next(ws: &mut Ws) -> Value {
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("a message within 5 s")
            .expect("stream open")
            .expect("no error");
        if let Message::Text(t) = msg {
            let v: Value = serde_json::from_str(t.as_str()).unwrap();
            if v["type"] != "ping" {
                return v;
            }
        }
    }
}

fn status_of(err: WsError) -> u16 {
    match err {
        WsError::Http(resp) => resp.status().as_u16(),
        other => panic!("expected an HTTP refusal, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_requests_need_the_token_and_get_the_security_headers() {
    let view = start(8);
    for path in [
        "/",
        "/?t=wrong",
        "/app.js",
        "/ws",
        "/nope",
        "/?t=testtokentesttokentest",
    ] {
        let (status, head, body) = http(&view, &get(path)).await;
        assert_eq!(status, 403, "{path}");
        assert!(!body.contains(TOKEN));
        assert!(head.contains("Cache-Control: no-store"), "{head}");
    }
    let (status, _, _) = http(
        &view,
        "POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(status, 403, "POST without the token");
    let (status, head, _) = http(
        &view,
        &format!("POST /?t={TOKEN} HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\n\r\n"),
    )
    .await;
    assert_eq!(status, 405);
    assert!(head.contains("Allow: GET"));

    let (status, head, body) = http(&view, &get(&format!("/?t={TOKEN}"))).await;
    assert_eq!(status, 200);
    for h in [
        "Content-Type: text/html; charset=utf-8",
        "Cache-Control: no-store",
        "X-Content-Type-Options: nosniff",
        "Referrer-Policy: no-referrer",
        "Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'",
        "connect-src 'self' ws://127.0.0.1;",
    ] {
        assert!(head.contains(h), "missing {h:?} in\n{head}");
    }
    assert!(!head.to_ascii_lowercase().contains("set-cookie"));
    assert!(body.contains(&format!("app.js?t={TOKEN}")));
    assert!(body.contains("aria-live=\"polite\""));

    for (path, ct) in [
        ("/app.js", "text/javascript"),
        ("/app.css", "text/css"),
        ("/theme.css", "text/css"),
        ("/icon.svg", "image/svg+xml"),
    ] {
        let (status, head, body) = http(&view, &get(&format!("{path}?t={TOKEN}"))).await;
        assert_eq!(status, 200, "{path}");
        assert!(
            head.contains(&format!("Content-Type: {ct}")),
            "{path}: {head}"
        );
        assert!(!body.is_empty());
    }
    let (status, _, body) = http(&view, &get(&format!("/theme.css?t={TOKEN}"))).await;
    assert_eq!(status, 200);
    assert!(body.contains("--speaker:#ffd98c;"), "Midnight by default");

    // Oversized and malformed heads.
    let huge = format!(
        "GET /?t={TOKEN} HTTP/1.1\r\nX: {}\r\n\r\n",
        "a".repeat(9000)
    );
    assert_eq!(http(&view, &huge).await.0, 431);
    assert_eq!(http(&view, "BLAH\r\n\r\n").await.0, 400);
    view.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websockets_without_the_right_token_or_origin_are_refused() {
    let view = start(8);
    let err = connect_async(ws_url(&view, None)).await.unwrap_err();
    assert_eq!(status_of(err), 403);
    let err = connect_async(ws_url(&view, Some("TestTokenTestTokenTesX")))
        .await
        .unwrap_err();
    assert_eq!(status_of(err), 403);
    let mut req = ws_url(&view, Some(TOKEN)).into_client_request().unwrap();
    req.headers_mut()
        .insert("Origin", "http://evil.example".parse().unwrap());
    assert_eq!(status_of(connect_async(req).await.unwrap_err()), 403);
    // The same origin is fine.
    let port = view.local_addr().port();
    let mut req = ws_url(&view, Some(TOKEN)).into_client_request().unwrap();
    req.headers_mut().insert(
        "Origin",
        format!("http://127.0.0.1:{port}").parse().unwrap(),
    );
    let (mut ws, _) = connect_async(req).await.unwrap();
    assert_eq!(next(&mut ws).await["type"], "snapshot");
    assert_eq!(view.client_count(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_viewer_is_dropped_and_an_answering_one_kept() {
    let view = RemoteView::start(RemoteConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        token: Some(TOKEN.into()),
        heartbeat: Duration::from_millis(150),
        ..RemoteConfig::default()
    })
    .unwrap();
    let mut silent = connect(&view).await;
    let mut alive = connect(&view).await;
    next(&mut silent).await;
    next(&mut alive).await;
    // `alive` answers every heartbeat as the page does; `silent` (a phone
    // that went to sleep) only reads.
    let answering = tokio::spawn(async move {
        let mut pings = 0;
        while let Some(Ok(msg)) = alive.next().await {
            if let Message::Text(t) = msg {
                let v: Value = serde_json::from_str(t.as_str()).unwrap();
                if v["type"] == "ping" {
                    pings += 1;
                    let pong = format!(r#"{{"type":"pong","n":{}}}"#, v["n"]);
                    if alive.send(Message::text(pong)).await.is_err() || pings == 12 {
                        break;
                    }
                }
            }
        }
        (alive, pings)
    });
    let dropped = tokio::time::timeout(Duration::from_secs(5), async {
        let mut pings = 0;
        loop {
            match silent.next().await {
                Some(Ok(Message::Text(_))) => pings += 1,
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return pings,
                Some(Ok(_)) => {}
            }
        }
    })
    .await
    .expect("the silent viewer is dropped");
    assert!(
        (2..=4).contains(&dropped),
        "dropped after ~3 heartbeats, got {dropped}"
    );
    let (_alive, pings) = answering.await.unwrap();
    assert_eq!(
        pings, 12,
        "the answering viewer stayed through 12 heartbeats"
    );
    assert_eq!(view.client_count(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn streaming_a_line_and_a_late_joiner() {
    let view = start(8);
    let mut a = connect(&view).await;
    let snap = next(&mut a).await;
    assert_eq!(snap["type"], "snapshot");
    assert!(snap["line"].is_null());
    assert_eq!(snap["history"].as_array().unwrap().len(), 0);

    view.publish(Update::Line {
        generation: 1,
        source: "今日はいい天気ですね。".into(),
        speaker: Some("葵".into()),
    });
    for piece in ["The weather ", "is nice ", "today."] {
        view.publish(Update::Delta {
            generation: 1,
            text: piece.into(),
        });
    }
    // Stale and duplicate updates never reach viewers.
    view.publish(Update::Delta {
        generation: 0,
        text: "stale".into(),
    });
    view.publish(Update::Done { generation: 1 });
    view.publish(Update::Done { generation: 1 });

    let line = next(&mut a).await;
    assert_eq!(line["type"], "line");
    assert_eq!(line["source"], "今日はいい天気ですね。");
    assert_eq!(line["speaker"], "葵");
    let mut text = String::new();
    let first = line["seq"].as_u64().unwrap();
    for want_seq in first + 1..=first + 3 {
        let d = next(&mut a).await;
        assert_eq!(d["type"], "delta");
        assert_eq!(d["seq"].as_u64().unwrap(), want_seq, "in order, no gaps");
        text.push_str(d["text"].as_str().unwrap());
    }
    assert_eq!(text, "The weather is nice today.");
    let done = next(&mut a).await;
    assert_eq!(done["type"], "done");
    assert_eq!(done["generation"], 1);

    // A second line pushes the first into the history; then a viewer joins.
    view.publish(Update::Line {
        generation: 2,
        source: "行こう！".into(),
        speaker: None,
    });
    view.publish(Update::Delta {
        generation: 2,
        text: "Let's".into(),
    });
    view.publish(Update::Error {
        message: "Offline – using local model".into(),
    });
    let mut b = connect(&view).await;
    let snap = next(&mut b).await;
    assert_eq!(snap["type"], "snapshot");
    let state: ViewState = serde_json::from_value(snap.clone()).unwrap();
    assert_eq!(state.history.len(), 1);
    assert_eq!(state.history[0].text, "The weather is nice today.");
    assert!(state.history[0].done);
    let cur = state.line.clone().unwrap();
    assert_eq!(
        (cur.generation, cur.text.as_str(), cur.done),
        (2, "Let's", false)
    );
    assert_eq!(state.badge.as_deref(), Some("Offline – using local model"));
    assert_eq!(state, view.state());

    // Both viewers get what follows, identically.
    view.publish(Update::Delta {
        generation: 2,
        text: " go!".into(),
    });
    view.publish(Update::Done { generation: 2 });
    for _ in 0..3 {
        next(&mut a).await; // line 2, delta, error
    }
    for ws in [&mut a, &mut b] {
        let d = next(ws).await;
        assert_eq!(
            (d["type"].as_str(), d["text"].as_str()),
            (Some("delta"), Some(" go!"))
        );
        assert_eq!(next(ws).await["type"], "done");
    }
    assert_eq!(view.client_count(), 2);
    drop(a);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(view.client_count(), 1, "a closed viewer frees its slot");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn area_blocks_reach_viewers() {
    let view = start(8);
    let mut a = connect(&view).await;
    next(&mut a).await;
    let block = |x: f32, src: &str| Block {
        rect: Rect::new(x, 40.0, 300.0, 48.0),
        source: src.into(),
        text: String::new(),
    };
    view.publish(Update::Blocks {
        generation: 5,
        frame: Size::new(1280.0, 720.0),
        blocks: vec![block(40.0, "曲を選んでください"), block(700.0, "難易度")],
    });
    view.publish(Update::BlockDelta {
        generation: 5,
        index: 1,
        text: "Difficulty".into(),
    });
    view.publish(Update::Done { generation: 5 });
    let m = next(&mut a).await;
    assert_eq!(m["type"], "blocks");
    assert_eq!(m["frame"]["width"], 1280.0);
    assert_eq!(m["blocks"][0]["rect"]["x"], 40.0);
    assert_eq!(m["blocks"][1]["source"], "難易度");
    let m = next(&mut a).await;
    assert_eq!(
        (m["type"].as_str(), m["index"].as_u64()),
        (Some("block_delta"), Some(1))
    );
    assert_eq!(next(&mut a).await["type"], "done");
    let late = {
        let mut b = connect(&view).await;
        next(&mut b).await
    };
    assert_eq!(late["area"]["blocks"][1]["text"], "Difficulty");
    assert_eq!(late["area"]["done"], true);
    view.publish(Update::ClearArea);
    assert_eq!(next(&mut a).await["type"], "clear_area");
}

/// The largest area the hub keeps (MAX_BLOCKS blocks of MAX_TEXT source and
/// MAX_TEXT text, about 6.5 MB of JSON) reaches a viewer live and in the
/// snapshot a late viewer gets. A 1 MiB write cap once refused both, silently.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_maximum_size_area_reaches_viewers() {
    let view = start(8);
    let mut a = connect(&view).await;
    next(&mut a).await;
    let text = "鍵".repeat(iwr_remote::MAX_TEXT / "鍵".len());
    let blocks: Vec<Block> = (0..iwr_remote::MAX_BLOCKS)
        .map(|i| Block {
            rect: Rect::new(i as f32, 0.0, 10.0, 10.0),
            source: text.clone(),
            text: text.clone(),
        })
        .collect();
    view.publish(Update::Blocks {
        generation: 1,
        frame: Size::new(1280.0, 720.0),
        blocks,
    });
    view.publish(Update::Done { generation: 1 });
    let live = next(&mut a).await;
    assert_eq!(live["type"], "blocks");
    assert_eq!(
        live["blocks"].as_array().unwrap().len(),
        iwr_remote::MAX_BLOCKS
    );
    assert_eq!(next(&mut a).await["type"], "done");
    let mut late = connect(&view).await;
    let snap = next(&mut late).await;
    let got = snap["area"]["blocks"].as_array().unwrap();
    assert_eq!(got.len(), iwr_remote::MAX_BLOCKS);
    assert_eq!(got[0]["text"].as_str().unwrap().len(), text.len());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_viewer_cap_holds_and_oversized_messages_are_refused() {
    let view = start(2);
    let mut a = connect(&view).await;
    let mut b = connect(&view).await;
    next(&mut a).await;
    next(&mut b).await;
    let err = connect_async(ws_url(&view, Some(TOKEN))).await.unwrap_err();
    assert_eq!(status_of(err), 503, "third viewer over a cap of 2");
    // A viewer that sends more than 4 KiB is cut off; the other stays.
    let _ = a.send(Message::text("x".repeat(10_000))).await;
    let ended = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match a.next().await {
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => break,
                Some(Ok(_)) => {}
            }
        }
    })
    .await;
    assert!(ended.is_ok(), "the server closes an oversized sender");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(view.client_count(), 1);
    // Its slot is free again.
    let mut c = connect(&view).await;
    assert_eq!(next(&mut c).await["type"], "snapshot");
    // Small messages (heartbeat answers) are fine.
    b.send(Message::text(r#"{"type":"pong","n":1}"#))
        .await
        .unwrap();
    view.publish(Update::Paused { paused: true });
    assert_eq!(next(&mut b).await["type"], "paused");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopping_closes_viewers_with_going_away() {
    let view = start(8);
    let addr = view.local_addr();
    let mut a = connect(&view).await;
    next(&mut a).await;
    tokio::task::spawn_blocking(move || view.stop())
        .await
        .unwrap();
    let close = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match a.next().await {
                Some(Ok(Message::Close(frame))) => return frame,
                Some(Ok(_)) => {}
                other => panic!("expected a close frame, got {other:?}"),
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(close.unwrap().code, CloseCode::Away);
    assert!(
        TcpStream::connect(addr).await.is_err(),
        "nothing listens after stop"
    );
}

#[test]
fn urls_and_their_qr_codes() {
    let view = start(8);
    let port = view.local_addr().port();
    assert_eq!(
        view.url(IpAddr::V4(Ipv4Addr::new(192, 168, 0, 20))),
        format!("http://192.168.0.20:{port}/?t={TOKEN}")
    );
    assert_eq!(
        view.url("fd12::10".parse().unwrap()),
        format!("http://[fd12::10]:{port}/?t={TOKEN}")
    );
    assert_eq!(
        view.lan_urls(),
        vec![format!("http://127.0.0.1:{port}/?t={TOKEN}")],
        "bound to one address: just that one"
    );
    let url = view.url(IpAddr::V4(Ipv4Addr::new(192, 168, 0, 20)));
    let m = RemoteView::qr_matrix(&url).unwrap();
    assert!(m.width() >= 21);
    let png = RemoteView::qr_png(&url, 6).unwrap();
    assert_eq!(&png[1..4], b"PNG");
    // A random token is new on every start.
    let a = RemoteView::start(RemoteConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        ..RemoteConfig::default()
    })
    .unwrap();
    let b = RemoteView::start(RemoteConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        ..RemoteConfig::default()
    })
    .unwrap();
    let t = |v: &RemoteView| {
        v.url(IpAddr::V4(Ipv4Addr::LOCALHOST))
            .split("?t=")
            .nth(1)
            .unwrap()
            .to_owned()
    };
    assert_ne!(t(&a), t(&b));
    assert_eq!(t(&a).len(), iwr_remote::TOKEN_LEN);
    // A weak token is refused, and a taken port is an error.
    assert!(
        RemoteView::start(RemoteConfig {
            token: Some("short".into()),
            ..RemoteConfig::default()
        })
        .is_err()
    );
    let taken = RemoteView::start(RemoteConfig {
        bind: a.local_addr(),
        ..RemoteConfig::default()
    });
    assert!(matches!(taken, Err(iwr_remote::RemoteError::Bind { .. })));
}

/// Connect from `ip` (any 127.x.y.z address reaches a loopback listener).
async fn connect_from(view: &RemoteView, ip: Ipv4Addr) -> TcpStream {
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind(SocketAddr::new(IpAddr::V4(ip), 0)).unwrap();
    socket.connect(view.local_addr()).await.unwrap()
}

/// Read what the server sends on `s` until it closes, up to `limit`.
async fn read_all(s: &mut TcpStream, limit: Duration) -> String {
    let mut out = Vec::new();
    let _ = tokio::time::timeout(limit, async {
        let mut buf = [0u8; 4096];
        loop {
            match s.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
            }
        }
    })
    .await;
    String::from_utf8_lossy(&out).into_owned()
}

/// One device holding idle connections open used to fill every slot (twice
/// the viewer cap) before any token was checked, so no phone could load the
/// page. Now each address has its own share, and idle connections time out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[cfg_attr(
    target_os = "macos",
    ignore = "macOS loopback answers only 127.0.0.1 unless aliased (`ifconfig lo0 alias`); the test needs two source addresses"
)]
async fn one_address_holding_idle_connections_cannot_lock_out_another() {
    let view = start(8); // 16 shared slots
    let hostile = Ipv4Addr::new(127, 0, 0, 1);
    let phone = Ipv4Addr::new(127, 0, 0, 2);
    let mut idle = Vec::new();
    for _ in 0..24 {
        idle.push(connect_from(&view, hostile).await);
    }
    tokio::time::sleep(Duration::from_millis(300)).await;

    // The phone, from its own address, still loads the page and connects.
    let mut page = connect_from(&view, phone).await;
    page.write_all(get(&format!("/?t={TOKEN}")).as_bytes())
        .await
        .unwrap();
    let text = read_all(&mut page, Duration::from_secs(5)).await;
    assert!(text.starts_with("HTTP/1.1 200"), "{text}");
    let ws_client = tokio::net::TcpSocket::new_v4().unwrap();
    ws_client
        .bind(SocketAddr::new(IpAddr::V4(phone), 0))
        .unwrap();
    let tcp = ws_client.connect(view.local_addr()).await.unwrap();
    let url = ws_url(&view, Some(TOKEN));
    let (mut ws, _) = tokio_tungstenite::client_async(url, MaybeTlsStream::Plain(tcp))
        .await
        .unwrap();
    assert_eq!(next(&mut ws).await["type"], "snapshot");

    // The hostile address is refused, and gets its 503 even though it sends
    // its request while the server is closing (no reset wipes the answer).
    let mut over = connect_from(&view, hostile).await;
    over.write_all(get("/").as_bytes()).await.unwrap();
    let text = read_all(&mut over, Duration::from_secs(5)).await;
    assert!(text.starts_with("HTTP/1.1 503"), "{text}");

    // Idle connections are cut after the short head timeout (408), which
    // frees the address's share.
    let text = read_all(&mut idle[0], Duration::from_secs(6)).await;
    assert!(text.starts_with("HTTP/1.1 408"), "{text}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    drop(idle);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (status, _, _) = http(&view, &get(&format!("/?t={TOKEN}"))).await;
    assert_eq!(status, 200, "the address is served again");
}
