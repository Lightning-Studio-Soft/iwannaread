//! The phone view in a real browser: headless Chromium, driven over the
//! DevTools protocol, against a real `iwr-remote` server on 127.0.0.1.
//!
//! For every scenario it publishes updates from Rust, waits until the page
//! shows them, checks the DOM (text, live region, CSP violations, console
//! errors, WCAG contrast of the computed colours) and takes a screenshot.
//! Writes `phone-view-NN-*.png`, `phone-view-results.json` and
//! `phone-view-summary.txt` to `--out`; exits non-zero if any check fails.
//!
//! Run it through `scripts/e2e/phone-view.sh`, which isolates Chromium (no
//! display, no D-Bus, scratch profile, fonts from the dev shell).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{BufRead, BufReader, Write as _};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use data_encoding::BASE64;
use futures::{SinkExt, StreamExt};
use iwr_remote::{Block, Rect, RemoteConfig, RemoteView, Rgb, Size, ThemeColors, Update, contrast};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const TOKEN: &str = "PhoneViewDemoToken0001";
const PHONE: Viewport = Viewport {
    width: 390,
    height: 844,
    mobile: true,
};
const TABLET: Viewport = Viewport {
    width: 820,
    height: 1180,
    mobile: true,
};

#[derive(Clone, Copy)]
struct Viewport {
    width: u32,
    height: u32,
    mobile: bool,
}

/// Sakura, as in `crates/ui/src/theme.rs`.
fn sakura() -> ThemeColors {
    ThemeColors {
        name: "Sakura".into(),
        dark: false,
        background: Rgb::hex(0xfff5f8),
        surface: Rgb::hex(0xffffff),
        field: Rgb::hex(0xfde7ee),
        text: Rgb::hex(0x48283a),
        muted: Rgb::hex(0x8a5f72),
        border: Rgb::hex(0xf4cfdc),
        accent: Rgb::hex(0xc2416e),
        on_accent: Rgb::hex(0xffffff),
        plate: Rgb::hex(0x2a0f1c),
        chrome: Rgb::hex(0x2e1222),
        chrome_button: Rgb::hex(0x4a2236),
        speaker: Rgb::hex(0xffb7cb),
    }
}

// ---- DevTools protocol -----------------------------------------------------

struct Cdp {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    id: u64,
    events: Vec<Value>,
}

impl Cdp {
    async fn call(&mut self, session: Option<&str>, method: &str, params: Value) -> Value {
        self.id += 1;
        let id = self.id;
        let mut msg = json!({ "id": id, "method": method, "params": params });
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        self.ws.send(Message::text(msg.to_string())).await.unwrap();
        loop {
            let m = tokio::time::timeout(Duration::from_secs(30), self.ws.next())
                .await
                .unwrap_or_else(|_| panic!("{method}: no answer in 30 s"))
                .expect("DevTools connection open")
                .expect("DevTools message");
            let Message::Text(t) = m else { continue };
            let v: Value = serde_json::from_str(t.as_str()).unwrap();
            if v["id"].as_u64() == Some(id) {
                if let Some(e) = v.get("error") {
                    panic!("{method} failed: {e}");
                }
                return v["result"].clone();
            }
            self.events.push(v);
        }
    }

    async fn try_eval(&mut self, session: &str, expr: &str) -> Result<Value, Value> {
        let r = self
            .call(
                Some(session),
                "Runtime.evaluate",
                json!({ "expression": expr, "returnByValue": true, "awaitPromise": true }),
            )
            .await;
        match r.get("exceptionDetails") {
            Some(e) => Err(e.clone()),
            None => Ok(r["result"]["value"].clone()),
        }
    }

    async fn eval(&mut self, session: &str, expr: &str) -> Value {
        match self.try_eval(session, expr).await {
            Ok(v) => v,
            Err(e) => panic!("evaluating {expr:?} threw: {e}"),
        }
    }

    /// Poll `expr` until it is true. While the page is still loading the
    /// document may not exist yet, so exceptions count as "not yet".
    async fn wait_for(&mut self, session: &str, expr: &str, secs: u64) -> bool {
        let until = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < until {
            if self.try_eval(session, expr).await == Ok(json!(true)) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        false
    }

    /// Events of one page session, by method.
    fn events_of(&self, session: &str, method: &str) -> Vec<Value> {
        self.events
            .iter()
            .filter(|e| e["sessionId"] == session && e["method"] == method)
            .map(|e| e["params"].clone())
            .collect()
    }
}

// ---- the run ---------------------------------------------------------------

struct Run {
    cdp: Cdp,
    out: PathBuf,
    checks: Vec<Value>,
    shots: Vec<String>,
    facts: serde_json::Map<String, Value>,
}

struct Page {
    session: String,
    target: String,
}

fn parse_rgb(s: &str) -> Option<(Rgb, f64)> {
    let inner = s
        .strip_prefix("rgba(")
        .or_else(|| s.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<f64> = inner
        .split([',', ' ', '/'])
        .filter(|p| !p.is_empty())
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let ch = |i: usize| parts.get(i).map(|v| v.round().clamp(0.0, 255.0) as u8);
    Some((
        Rgb::new(ch(0)?, ch(1)?, ch(2)?),
        parts.get(3).copied().unwrap_or(1.0),
    ))
}

impl Run {
    fn check(&mut self, scenario: &str, name: &str, ok: bool, detail: impl Into<String>) {
        let detail = detail.into();
        println!(
            "{} {scenario}: {name}{}",
            if ok { "PASS" } else { "FAIL" },
            if detail.is_empty() {
                String::new()
            } else {
                format!(" ({detail})")
            }
        );
        self.checks.push(json!({
            "scenario": scenario, "check": name, "ok": ok, "detail": detail,
        }));
    }

    async fn open(&mut self, url: &str, vp: Viewport, scheme: &str, init: &[&str]) -> Page {
        let target = self
            .cdp
            .call(None, "Target.createTarget", json!({ "url": "about:blank" }))
            .await["targetId"]
            .as_str()
            .unwrap()
            .to_owned();
        let session = self
            .cdp
            .call(
                None,
                "Target.attachToTarget",
                json!({ "targetId": target, "flatten": true }),
            )
            .await["sessionId"]
            .as_str()
            .unwrap()
            .to_owned();
        let s = Some(session.as_str());
        for m in [
            "Page.enable",
            "Runtime.enable",
            "Log.enable",
            "Network.enable",
        ] {
            self.cdp.call(s, m, json!({})).await;
        }
        self.cdp
            .call(
                s,
                "Emulation.setDeviceMetricsOverride",
                json!({ "width": vp.width, "height": vp.height, "deviceScaleFactor": 2, "mobile": vp.mobile }),
            )
            .await;
        self.cdp
            .call(
                s,
                "Emulation.setEmulatedMedia",
                json!({ "features": [
                    { "name": "prefers-color-scheme", "value": scheme },
                    // A steady caret, so screenshots are reproducible.
                    { "name": "prefers-reduced-motion", "value": "reduce" },
                ] }),
            )
            .await;
        let mut scripts = vec![
            "window.__csp = []; document.addEventListener('securitypolicyviolation', \
             (e) => window.__csp.push(e.violatedDirective + ' ' + e.blockedURI));",
        ];
        scripts.extend_from_slice(init);
        for src in scripts {
            self.cdp
                .call(
                    s,
                    "Page.addScriptToEvaluateOnNewDocument",
                    json!({ "source": src }),
                )
                .await;
        }
        self.cdp
            .call(s, "Page.navigate", json!({ "url": url }))
            .await;
        Page { session, target }
    }

    async fn wait(&mut self, scenario: &str, page: &Page, what: &str, expr: &str) -> bool {
        let ok = self.cdp.wait_for(&page.session, expr, 15).await;
        self.check(scenario, what, ok, "");
        ok
    }

    async fn shot(&mut self, page: &Page, name: &str) {
        // Fonts in, layout settled.
        self.cdp
            .eval(&page.session, "document.fonts.ready.then(() => true)")
            .await;
        tokio::time::sleep(Duration::from_millis(250)).await;
        let r = self
            .cdp
            .call(
                Some(&page.session),
                "Page.captureScreenshot",
                json!({ "format": "png" }),
            )
            .await;
        let png = BASE64
            .decode(r["data"].as_str().unwrap().as_bytes())
            .unwrap();
        let file = format!("phone-view-{name}.png");
        std::fs::write(self.out.join(&file), png).unwrap();
        self.shots.push(file);
    }

    /// Contrast of every visible text (and the status dot) against what is
    /// behind it, from computed styles; opacity included.
    async fn contrast(&mut self, scenario: &str, page: &Page) {
        let pairs = self
            .cdp
            .eval(
                &page.session,
                r#"(() => {
  const q = (s) => document.querySelector(s);
  const vis = (e) => !!e && e.getClientRects().length > 0;
  const pairs = [
    ['status', '#status-text', '.bar'],
    ['log text', '#lines .tr', 'body'],
    ['log speaker', '#lines .speaker', 'body'],
    ['log source', '#lines .src', 'body'],
    ['current text', '#cur-text', '#current'],
    ['current speaker', '#cur-speaker', '#current'],
    ['current source', '#cur-source', '#current'],
    ['badge', '#badge', '#badge'],
    ['area badge', '#area-badge', '#area-badge'],
    ['button', '#btn-larger', '#btn-larger'],
    ['pressed button', '.tool[aria-pressed=true]', '.tool[aria-pressed=true]'],
    ['area title', '.area-title', '#area'],
    ['area text', '#blocks .tr', '#area'],
    ['area source', '#blocks .src', '#area'],
    ['block number', '#blocks .num', '#blocks .num'],
    ['notice', '#notice-text', '#notice'],
    ['toast', '#toast-text', '#toast'],
    ['toast countdown', '#toast-extra', '#toast'],
    ['empty', '#empty', 'body'],
    ['newest button', '#btn-jump', '#btn-jump'],
    ['ui: status dot', '.dot', '.bar'],
  ];
  return pairs.filter(([, f]) => vis(q(f))).map(([name, f, b]) => {
    const fe = q(f);
    let opacity = 1;
    for (let e = fe; e; e = e.parentElement) opacity *= Number(getComputedStyle(e).opacity);
    const fg = name.startsWith('ui:') ? getComputedStyle(fe).backgroundColor : getComputedStyle(fe).color;
    return { name, fg, bg: getComputedStyle(q(b)).backgroundColor, opacity };
  });
})()"#,
            )
            .await;
        let mut rows = Vec::new();
        for p in pairs.as_array().cloned().unwrap_or_default() {
            let name = p["name"].as_str().unwrap_or("?").to_owned();
            let (Some((fg, fa)), Some((bg, ba))) = (
                parse_rgb(p["fg"].as_str().unwrap_or("")),
                parse_rgb(p["bg"].as_str().unwrap_or("")),
            ) else {
                self.check(
                    scenario,
                    &format!("contrast {name}"),
                    false,
                    format!("unparsed {p}"),
                );
                continue;
            };
            if ba < 1.0 {
                self.check(
                    scenario,
                    &format!("contrast {name}"),
                    false,
                    "translucent background",
                );
                continue;
            }
            let alpha = fa * p["opacity"].as_f64().unwrap_or(1.0);
            let shown = bg.mix(fg, alpha);
            let ratio = contrast(shown, bg);
            let min = if name.starts_with("ui:") { 3.0 } else { 4.5 };
            rows.push(format!("{name} {ratio:.1}"));
            if ratio < min {
                self.check(
                    scenario,
                    &format!("contrast {name}"),
                    false,
                    format!("{} on {}: {ratio:.2} < {min}", shown.css(), bg.css()),
                );
            }
        }
        let n = rows.len();
        self.check(
            scenario,
            "WCAG AA contrast of every visible text (4.5:1) and the status dot (3:1)",
            n > 0,
            rows.join(", "),
        );
    }

    /// No CSP violations, console errors or uncaught exceptions; `allow`
    /// lists substrings of expected log errors (e.g. refused reconnects).
    async fn clean(&mut self, scenario: &str, page: &Page, allow: &[&str]) {
        let csp = self.cdp.eval(&page.session, "window.__csp").await;
        let none = csp.as_array().is_some_and(|a| a.is_empty());
        self.check(scenario, "no CSP violations", none, csp.to_string());
        let mut errors: Vec<String> = Vec::new();
        let mut expected: Vec<String> = Vec::new();
        for e in self.cdp.events_of(&page.session, "Runtime.exceptionThrown") {
            errors.push(format!("exception: {}", e["exceptionDetails"]["text"]));
        }
        for e in self
            .cdp
            .events_of(&page.session, "Runtime.consoleAPICalled")
        {
            if e["type"] == "error" || e["type"] == "warning" {
                errors.push(format!("console.{}: {}", e["type"], e["args"]));
            }
        }
        for e in self.cdp.events_of(&page.session, "Log.entryAdded") {
            let entry = &e["entry"];
            if entry["level"] == "error" || entry["level"] == "warning" {
                let text = format!("{}: {}", entry["source"], entry["text"]);
                if allow.iter().any(|a| text.contains(a)) {
                    expected.push(text);
                } else {
                    errors.push(text);
                }
            }
        }
        for e in self
            .cdp
            .events_of(&page.session, "Page.javascriptDialogOpening")
        {
            errors.push(format!("dialog: {}", e["message"]));
        }
        let mut detail = errors.join(" | ");
        if !expected.is_empty() {
            if !detail.is_empty() {
                detail.push_str(" | ");
            }
            detail.push_str("expected while the server is down or has a new token: ");
            detail.push_str(&expected.join(" | "));
        }
        self.check(
            scenario,
            "no console errors, exceptions or dialogs",
            errors.is_empty(),
            detail,
        );
    }

    async fn close(&mut self, page: Page) {
        self.cdp
            .call(
                None,
                "Target.closeTarget",
                json!({ "targetId": page.target }),
            )
            .await;
    }

    async fn text(&mut self, page: &Page, expr: &str) -> String {
        self.cdp
            .eval(&page.session, expr)
            .await
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }
}

// ---- content ---------------------------------------------------------------

/// (speaker, Japanese source, English translation). Written for this test.
const LINES: [(Option<&str>, &str, &str); 8] = [
    (
        Some("Sora"),
        "次の曲、一緒に練習しない？",
        "Want to practice the next song together?",
    ),
    (
        Some("Hikari"),
        "いいよ！でもテンポ速いよね。",
        "Sure! The tempo is really fast, though.",
    ),
    (
        None,
        "新しい曲がアンロックされました！",
        "A new song has been unlocked!",
    ),
    (
        Some("Ms. Mori"),
        "リズムに集中して。焦らなくていいから。",
        "Focus on the rhythm. There's no need to rush.",
    ),
    (
        Some("Hikari"),
        "最後のサビ、難しすぎない？",
        "Isn't the last chorus way too hard?",
    ),
    (
        Some("Sora"),
        "大丈夫、三回目でクリアできたから。",
        "Don't worry, I cleared it on my third try.",
    ),
    (
        None,
        "ハイスコアを更新しました。",
        "You set a new high score.",
    ),
    (
        Some("Sora"),
        "よし、フルコンボを目指そう！",
        "Alright, let's aim for a full combo!",
    ),
];

fn publish_line(view: &RemoteView, generation: u64, line: (Option<&str>, &str, &str)) {
    view.publish(Update::Line {
        generation,
        source: line.1.into(),
        speaker: line.0.map(str::to_owned),
    });
    view.publish(Update::Delta {
        generation,
        text: line.2.into(),
    });
    view.publish(Update::Done { generation });
}

/// Lines `from..to` of [`LINES`]; the last one is the current line.
fn publish_lines(view: &RemoteView, from: usize, to: usize) {
    for (i, line) in LINES.iter().enumerate().take(to).skip(from) {
        publish_line(view, i as u64 + 1, *line);
    }
}

fn start(theme: ThemeColors, port: u16, token: &str) -> RemoteView {
    RemoteView::start(RemoteConfig {
        bind: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
        token: Some(token.into()),
        theme,
        ..RemoteConfig::default()
    })
    .unwrap()
}

async fn stop(view: RemoteView) {
    tokio::task::spawn_blocking(move || view.stop())
        .await
        .unwrap();
}

fn url(view: &RemoteView) -> String {
    view.url(IpAddr::V4(Ipv4Addr::LOCALHOST))
}

const LIVE: &str = "document.documentElement.dataset.conn === 'live'";

fn js_str(s: &str) -> String {
    serde_json::to_string(s).unwrap()
}

// ---- scenarios -------------------------------------------------------------

async fn subtitle_scenario(
    run: &mut Run,
    shot: &str,
    theme: ThemeColors,
    scheme: &str,
    vp: Viewport,
    lines: (usize, usize),
) {
    let palette = theme.palette(scheme == "dark");
    let view = start(theme, 0, TOKEN);
    publish_lines(&view, lines.0, lines.1);
    let page = run.open(&url(&view), vp, scheme, &[]).await;
    let last = LINES[lines.1 - 1];
    let want = js_str(last.2);
    run.wait(
        shot,
        &page,
        "the late joiner shows the current line from the snapshot",
        &format!("{LIVE} && document.getElementById('cur-text').textContent === {want}"),
    )
    .await;
    let n = run
        .cdp
        .eval(
            &page.session,
            "document.querySelectorAll('#lines li').length",
        )
        .await;
    run.check(
        shot,
        "the scrollback has every earlier line",
        n == json!(lines.1 - lines.0 - 1),
        n.to_string(),
    );
    let order = run
        .cdp
        .eval(
            &page.session,
            "[...document.querySelectorAll('#lines .tr')].map((e) => e.textContent)",
        )
        .await;
    let expect: Vec<&str> = LINES[lines.0..lines.1 - 1].iter().map(|l| l.2).collect();
    run.check(
        shot,
        "oldest first, newest at the bottom",
        order == json!(expect),
        "",
    );
    let bg = run
        .text(&page, "getComputedStyle(document.body).backgroundColor")
        .await;
    let want_bg = palette.bg;
    run.check(
        shot,
        &format!(
            "page background is the {scheme} palette's {}",
            want_bg.css()
        ),
        parse_rgb(&bg).map(|c| c.0) == Some(want_bg),
        bg,
    );
    if last.0.is_some() {
        let col = run
            .text(
                &page,
                "getComputedStyle(document.getElementById('cur-speaker')).color",
            )
            .await;
        run.check(
            shot,
            &format!(
                "speaker name in the palette's speaker colour {}",
                palette.speaker.css()
            ),
            parse_rgb(&col).map(|c| c.0) == Some(palette.speaker),
            col,
        );
    }
    let src_lang = run
        .text(&page, "document.getElementById('cur-source').lang")
        .await;
    run.check(
        shot,
        "the original is marked lang=ja",
        src_lang == "ja",
        src_lang,
    );
    let at_bottom = run
        .cdp
        .eval(
            &page.session,
            "(() => { const m = document.getElementById('main'); return m.scrollHeight - m.scrollTop - m.clientHeight < 2; })()",
        )
        .await;
    run.check(
        shot,
        "scrolled to the newest line",
        at_bottom == json!(true),
        "",
    );
    run.contrast(shot, &page).await;
    run.shot(&page, shot).await;
    run.clean(shot, &page, &[]).await;
    if shot.starts_with("01") {
        // What a screen reader gets: Chromium's accessibility tree.
        let tree = run
            .cdp
            .call(
                Some(&page.session),
                "Accessibility.getFullAXTree",
                json!({}),
            )
            .await;
        let nodes = tree["nodes"].as_array().cloned().unwrap_or_default();
        let named = |role: &str| -> Vec<String> {
            nodes
                .iter()
                .filter(|n| n["role"]["value"] == role && n["ignored"] != json!(true))
                .map(|n| n["name"]["value"].as_str().unwrap_or("").to_owned())
                .collect()
        };
        let buttons = named("button");
        run.check(
            shot,
            "every button has an accessible name",
            buttons.len() >= 4 && buttons.iter().all(|n| !n.trim().is_empty()),
            buttons.join(" | "),
        );
        let headings = named("heading");
        let live = nodes.iter().any(|n| {
            n["properties"].as_array().is_some_and(|p| {
                p.iter()
                    .any(|p| p["name"] == "live" && p["value"]["value"] == "polite")
            })
        });
        run.check(
            shot,
            "a page heading, a polite live region, landmarks",
            headings.iter().any(|h| h.contains("iwannaread"))
                && live
                && !named("main").is_empty()
                && !named("banner").is_empty(),
            format!("headings {headings:?}"),
        );
        // The document's response headers, for the report.
        let headers = run
            .cdp
            .events_of(&page.session, "Network.responseReceived")
            .into_iter()
            .find(|e| e["type"] == "Document")
            .map(|e| e["response"]["headers"].clone())
            .unwrap_or_default();
        run.facts
            .insert("document_response_headers".into(), headers);
        let wake = run
            .text(&page, "document.documentElement.dataset.wake || 'none'")
            .await;
        run.facts.insert(
            "wake_lock_in_headless_chromium_on_127.0.0.1".into(),
            json!(wake),
        );
        let ua = run.text(&page, "navigator.userAgent").await;
        run.facts.insert("user_agent".into(), json!(ua));
    }
    run.close(page).await;
    stop(view).await;
}

async fn streaming_scenario(run: &mut Run) {
    let s = "03-sakura-light-streaming-phone";
    let view = start(sakura(), 0, TOKEN);
    publish_lines(&view, 0, 7);
    let page = run.open(&url(&view), PHONE, "light", &[]).await;
    run.wait(s, &page, "connected", LIVE).await;
    let g = 10;
    view.publish(Update::Line {
        generation: g,
        source: "今日の練習はここまで。明日はいよいよライブ本番だよ！".into(),
        speaker: Some("Ms. Mori".into()),
    });
    run.wait(
        s,
        &page,
        "a new line shows 'Translating…' before any text",
        "document.getElementById('cur-text').textContent === 'Translating…'",
    )
    .await;
    let pieces = [
        "That's all ",
        "for today's practice. ",
        "Tomorrow is ",
        "finally the live show!",
    ];
    let mut sofar = String::new();
    for (i, p) in pieces.iter().enumerate() {
        view.publish(Update::Delta {
            generation: g,
            text: (*p).into(),
        });
        sofar.push_str(p);
        run.wait(
            s,
            &page,
            &format!("delta {} appears live", i + 1),
            &format!(
                "document.getElementById('cur-text').textContent === {}",
                js_str(&sofar)
            ),
        )
        .await;
        if i == 1 {
            let streaming = run
                .cdp
                .eval(
                    &page.session,
                    "document.getElementById('cur-text').hasAttribute('data-streaming')",
                )
                .await;
            run.check(
                s,
                "a caret marks the line as still streaming",
                streaming == json!(true),
                "",
            );
            run.contrast(s, &page).await;
            run.shot(&page, s).await;
        }
    }
    view.publish(Update::Done { generation: g });
    let spoken = format!("Ms. Mori: {sofar}");
    run.wait(
        s,
        &page,
        "when done, the polite live region announces the whole line once",
        &format!(
            "document.getElementById('announcer').textContent === {} && \
             document.getElementById('announcer').getAttribute('aria-live') === 'polite' && \
             !document.getElementById('cur-text').hasAttribute('data-streaming')",
            js_str(&spoken)
        ),
    )
    .await;

    // A reader who scrolled back is not yanked down by a new line.
    let s2 = "14-scrolled-back-phone";
    run.cdp
        .eval(
            &page.session,
            "document.getElementById('main').scrollTop = 0; true",
        )
        .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    publish_line(&view, 11, LINES[7]);
    run.wait(
        s2,
        &page,
        "a new line while reading back shows 'Newest ↓' and keeps the position",
        &format!(
            "document.getElementById('cur-text').textContent === {} && \
             !document.getElementById('btn-jump').hidden && document.getElementById('main').scrollTop === 0",
            js_str(LINES[7].2)
        ),
    )
    .await;
    run.contrast(s2, &page).await;
    run.shot(&page, s2).await;
    run.cdp
        .eval(
            &page.session,
            "document.getElementById('btn-jump').click(); true",
        )
        .await;
    run.wait(
        s2,
        &page,
        "'Newest' scrolls to the newest line and hides itself",
        "(() => { const m = document.getElementById('main'); \
         return m.scrollHeight - m.scrollTop - m.clientHeight < 2 && document.getElementById('btn-jump').hidden; })()",
    )
    .await;

    // The app switches theme: the open page restyles without reloading.
    let s3 = "15-theme-switch";
    run.cdp.eval(&page.session, "window.__same = 1; true").await;
    view.set_theme(ThemeColors::default());
    let midnight_light = ThemeColors::default().palette(false).bg;
    let want = format!(
        "rgb({}, {}, {})",
        midnight_light.r, midnight_light.g, midnight_light.b
    );
    run.wait(
        s3,
        &page,
        "set_theme restyles the open page in place (Sakura → Midnight, light)",
        &format!(
            "window.__same === 1 && getComputedStyle(document.body).backgroundColor === {}",
            js_str(&want)
        ),
    )
    .await;
    run.clean(s, &page, &[]).await;
    run.close(page).await;
    stop(view).await;
}

async fn sakura_dark_scenario(run: &mut Run) {
    subtitle_scenario(run, "04-sakura-dark-phone", sakura(), "dark", PHONE, (0, 5)).await;
}

async fn error_scenario(run: &mut Run) {
    let s = "05-error-badge-phone";
    let view = start(ThemeColors::default(), 0, TOKEN);
    publish_lines(&view, 0, 5);
    view.publish(Update::Error {
        message: "Translator unreachable – showing the last good line".into(),
    });
    let page = run.open(&url(&view), PHONE, "dark", &[]).await;
    run.wait(
        s,
        &page,
        "the badge shows and the last good text stays, dimmed",
        "document.getElementById('badge').textContent === 'Translator unreachable – showing the last good line' && \
         !document.getElementById('badge').hidden && \
         getComputedStyle(document.getElementById('cur-text')).opacity === '0.7' && \
         document.getElementById('cur-text').textContent === \"Isn't the last chorus way too hard?\"",
    )
    .await;
    run.contrast(s, &page).await;
    run.shot(&page, s).await;
    // The next line clears the badge.
    publish_line(&view, 6, LINES[5]);
    run.wait(
        s,
        &page,
        "the next line clears the badge",
        "document.getElementById('badge').hidden",
    )
    .await;
    view.publish(Update::Paused { paused: true });
    run.wait(
        s,
        &page,
        "pausing on the PC shows in the status",
        "document.getElementById('status-text').textContent === 'Live · paused on the PC'",
    )
    .await;
    run.clean(s, &page, &[]).await;
    run.close(page).await;
    stop(view).await;
}

async fn area_scenario(run: &mut Run) {
    let s = "07-area-mode-phone";
    let view = start(ThemeColors::default(), 0, TOKEN);
    publish_lines(&view, 0, 2);
    let page = run.open(&url(&view), PHONE, "dark", &[]).await;
    run.wait(s, &page, "connected", LIVE).await;
    // A rhythm game's song-select screen (1280×720), blocks given out of
    // reading order on purpose.
    let blocks: [(f32, f32, f32, f32, &str, &str); 7] = [
        (980.0, 640.0, 260.0, 52.0, "スタート", "Start"),
        (
            40.0,
            30.0,
            420.0,
            56.0,
            "楽曲を選択してください",
            "Select a song",
        ),
        (60.0, 230.0, 380.0, 48.0, "星空ステップ", "Starry Sky Step"),
        (
            60.0,
            160.0,
            380.0,
            48.0,
            "夏色メモリーズ",
            "Summer-Colored Memories",
        ),
        (
            820.0,
            160.0,
            400.0,
            44.0,
            "難易度：むずかしい",
            "Difficulty: Hard",
        ),
        (
            60.0,
            300.0,
            380.0,
            48.0,
            "はじまりのビート",
            "The Beat of Beginnings",
        ),
        (
            820.0,
            230.0,
            400.0,
            44.0,
            "ハイスコア 982,340",
            "High score 982,340",
        ),
    ];
    let g = 20;
    view.publish(Update::Blocks {
        generation: g,
        frame: Size::new(1280.0, 720.0),
        blocks: blocks
            .iter()
            .map(|b| Block {
                rect: Rect::new(b.0, b.1, b.2, b.3),
                source: b.4.into(),
                text: String::new(),
            })
            .collect(),
    });
    run.wait(
        s,
        &page,
        "blocks appear as 'Translating…' first",
        "document.querySelectorAll('#blocks li').length === 7 && \
         [...document.querySelectorAll('#blocks .tr')].every((e) => e.textContent === 'Translating…')",
    )
    .await;
    for (i, b) in blocks.iter().enumerate() {
        view.publish(Update::BlockDelta {
            generation: g,
            index: i,
            text: b.5.into(),
        });
    }
    view.publish(Update::Done { generation: g });
    let expect = [
        "Select a song",
        "Summer-Colored Memories",
        "Difficulty: Hard",
        "Starry Sky Step",
        "High score 982,340",
        "The Beat of Beginnings",
        "Start",
    ];
    run.wait(
        s,
        &page,
        "translations stream into the blocks, listed in reading order",
        &format!(
            "JSON.stringify([...document.querySelectorAll('#blocks .tr')].map((e) => e.textContent)) === {}",
            js_str(&serde_json::to_string(&expect).unwrap())
        ),
    )
    .await;
    let boxes = run
        .cdp
        .eval(
            &page.session,
            "[...document.querySelectorAll('#map .map-box')].map((b) => [b.textContent, parseFloat(b.style.left), parseFloat(b.style.top)])",
        )
        .await;
    let at = |i: usize, n: &str, x: f64, y: f64| {
        boxes[i][0] == json!(n)
            && (boxes[i][1].as_f64().unwrap_or(-1.0) - x).abs() < 0.01
            && (boxes[i][2].as_f64().unwrap_or(-1.0) - y).abs() < 0.01
    };
    // "Select a song" at (40, 30) and "Start" at (980, 640) of 1280×720.
    run.check(
        s,
        "the map numbers each block where it is on screen",
        boxes.as_array().is_some_and(|a| a.len() == 7)
            && at(0, "1", 3.125, 4.1667)
            && at(6, "7", 76.5625, 88.8889),
        boxes.to_string(),
    );
    let title = run
        .cdp
        .eval(
            &page.session,
            "(() => { const r = document.querySelector('.area-title').getBoundingClientRect(); \
             const m = document.getElementById('main').getBoundingClientRect(); \
             return r.top >= m.top && r.bottom <= m.bottom; })()",
        )
        .await;
    run.check(
        s,
        "a block list taller than the screen is shown from its title and map, not its end",
        title == json!(true),
        "",
    );
    let past = run
        .cdp
        .eval(
            &page.session,
            "document.getElementById('current').classList.contains('past')",
        )
        .await;
    run.check(
        s,
        "the last subtitle line is shown as history in area mode",
        past == json!(true),
        "",
    );
    run.contrast(s, &page).await;
    run.shot(&page, s).await;
    view.publish(Update::ClearArea);
    run.wait(
        s,
        &page,
        "clearing the area hides the blocks",
        "document.getElementById('area').hidden",
    )
    .await;
    run.clean(s, &page, &[]).await;
    run.close(page).await;
    stop(view).await;
}

async fn disconnect_scenario(run: &mut Run) {
    let s = "08-disconnected-phone";
    let view = start(ThemeColors::default(), 0, TOKEN);
    let port = view.local_addr().port();
    let page_url = url(&view);
    publish_lines(&view, 0, 5);
    let page = run.open(&page_url, PHONE, "dark", &[]).await;
    run.wait(s, &page, "connected", LIVE).await;
    stop(view).await;
    run.wait(
        s,
        &page,
        "when the app stops, the page says so, keeps the text and counts down to a retry",
        "document.documentElement.dataset.conn === 'offline' && \
         document.getElementById('status-text').textContent === 'Offline' && \
         document.getElementById('toast-text').textContent.startsWith('iwannaread stopped sharing.') && \
         /^Retrying in \\d+ s\\.$/.test(document.getElementById('toast-extra').textContent) && \
         document.getElementById('cur-text').textContent === \"Isn't the last chorus way too hard?\"",
    )
    .await;
    run.contrast(s, &page).await;
    run.shot(&page, s).await;

    // The app comes back with the same token: the page reconnects by itself.
    let back = start(ThemeColors::default(), port, TOKEN);
    publish_lines(&back, 5, 7);
    let s2 = "08b-reconnected";
    run.wait(
        s2,
        &page,
        "the page reconnects on its own and shows the new state",
        &format!(
            "{LIVE} && document.getElementById('cur-text').textContent === {} && document.getElementById('toast').hidden",
            js_str(LINES[6].2)
        ),
    )
    .await;
    stop(back).await;

    // The app comes back with a new token: the old link has expired.
    let s3 = "09-expired-link-phone";
    let renewed = start(ThemeColors::default(), port, "AnotherTokenAnotherTok");
    run.wait(
        s3,
        &page,
        "a page with an old token learns its link expired",
        "document.getElementById('status-text').textContent === 'Link expired' && \
         document.getElementById('toast-text').textContent.startsWith('This link no longer works')",
    )
    .await;
    run.contrast(s3, &page).await;
    run.shot(&page, s3).await;
    run.clean(
        s,
        &page,
        &[
            "WebSocket connection to",
            "ERR_CONNECTION_REFUSED",
            "status of 403",
        ],
    )
    .await;
    run.close(page).await;
    stop(renewed).await;
}

async fn untrusted_text_scenario(run: &mut Run) {
    let s = "10-untrusted-text-phone";
    let view = start(ThemeColors::default(), 0, TOKEN);
    publish_lines(&view, 0, 2);
    let evil_src = "<script>alert('src')</script>「テスト」";
    let evil_speaker = "<b onmouseover=alert(1)>Mallory</b>";
    let evil_text = "<img src=x onerror=\"document.title='pwned'\"> & <i>not italic</i>";
    view.publish(Update::Line {
        generation: 3,
        source: evil_src.into(),
        speaker: Some(evil_speaker.into()),
    });
    view.publish(Update::Delta {
        generation: 3,
        text: evil_text.into(),
    });
    view.publish(Update::Done { generation: 3 });
    view.publish(Update::Error {
        message: "<a href=javascript:alert(1)>click</a>".into(),
    });
    let page = run.open(&url(&view), PHONE, "dark", &[]).await;
    run.wait(
        s,
        &page,
        "markup in OCR or translated text is shown as text",
        &format!(
            "{LIVE} && document.getElementById('cur-text').textContent === {} && \
             document.getElementById('cur-speaker').textContent === {} && \
             document.getElementById('cur-source').textContent === {}",
            js_str(evil_text),
            js_str(evil_speaker),
            js_str(evil_src)
        ),
    )
    .await;
    let injected = run
        .cdp
        .eval(
            &page.session,
            "document.querySelectorAll('#main img, #main script, #main b, #main i, #main a, header a').length",
        )
        .await;
    run.check(
        s,
        "no element was created from the text",
        injected == json!(0),
        injected.to_string(),
    );
    let title = run.text(&page, "document.title").await;
    run.check(
        s,
        "no script ran (title unchanged)",
        title == "iwannaread",
        title,
    );
    let tt = run
        .cdp
        .eval(
            &page.session,
            "(() => { try { document.getElementById('cur-text').innerHTML = '<b>x</b>'; return 'allowed'; } catch (e) { return e.name; } })()",
        )
        .await;
    run.check(
        s,
        "Trusted Types (CSP) refuse HTML from strings",
        tt == json!("TypeError"),
        tt.to_string(),
    );
    run.shot(&page, s).await;
    // The deliberate innerHTML probe above reports one Trusted Types
    // violation; anything else is a failure.
    let csp = run.cdp.eval(&page.session, "window.__csp").await;
    run.check(
        s,
        "the only CSP violation is the deliberate innerHTML probe",
        csp.as_array().is_some_and(|a| {
            a.len() == 1
                && a[0]
                    .as_str()
                    .unwrap_or("")
                    .starts_with("require-trusted-types-for")
        }),
        csp.to_string(),
    );
    run.close(page).await;
    stop(view).await;
}

async fn insecure_notice_scenario(run: &mut Run) {
    let s = "11-no-wake-lock-notice-phone";
    let view = start(ThemeColors::default(), 0, TOKEN);
    publish_lines(&view, 0, 3);
    // A phone loading http://192.168.x.x is not a secure context and has no
    // navigator.wakeLock; 127.0.0.1 is, so the API is removed to simulate it.
    let page = run
        .open(
            &url(&view),
            PHONE,
            "dark",
            &["delete Navigator.prototype.wakeLock; Object.defineProperty(window, 'isSecureContext', { value: false });"],
        )
        .await;
    run.wait(
        s,
        &page,
        "without the Wake Lock API the page says the screen may turn off, and why",
        "!document.getElementById('notice').hidden && \
         document.getElementById('notice-text').textContent.includes('secure (https)')",
    )
    .await;
    run.contrast(s, &page).await;
    run.shot(&page, s).await;
    run.cdp
        .eval(
            &page.session,
            "document.getElementById('btn-notice').click(); true",
        )
        .await;
    run.wait(
        s,
        &page,
        "'Got it' hides the notice",
        "document.getElementById('notice').hidden",
    )
    .await;
    run.clean(s, &page, &[]).await;
    run.close(page).await;
    stop(view).await;
}

async fn controls_scenario(run: &mut Run) {
    let s = "12-original-hidden-larger-text-phone";
    let view = start(ThemeColors::default(), 0, TOKEN);
    publish_lines(&view, 0, 4);
    let page = run.open(&url(&view), PHONE, "dark", &[]).await;
    run.wait(s, &page, "connected", LIVE).await;
    run.cdp
        .eval(
            &page.session,
            "['btn-source', 'btn-larger', 'btn-larger'].forEach((id) => document.getElementById(id).click()); true",
        )
        .await;
    run.wait(
        s,
        &page,
        "the 原文 button hides the original and says so (aria-pressed=false)",
        "getComputedStyle(document.querySelector('#lines .src')).display === 'none' && \
         document.getElementById('btn-source').getAttribute('aria-pressed') === 'false'",
    )
    .await;
    let scale = run
        .text(
            &page,
            "getComputedStyle(document.documentElement).getPropertyValue('--scale').trim()",
        )
        .await;
    run.check(s, "A+ twice makes the text 1.2×", scale == "1.2", scale);
    run.contrast(s, &page).await;
    run.shot(&page, s).await;
    // Colours: automatic → light: light colours on a dark-preferring device.
    run.cdp
        .eval(
            &page.session,
            "document.getElementById('btn-look').click(); true",
        )
        .await;
    let bg = run
        .text(&page, "getComputedStyle(document.body).backgroundColor")
        .await;
    let light = ThemeColors::default().palette(false).bg;
    run.check(
        s,
        "the colours button forces the light palette",
        parse_rgb(&bg).map(|c| c.0) == Some(light),
        bg,
    );
    // Preferences survive a reload (localStorage).
    run.cdp
        .call(Some(&page.session), "Page.reload", json!({}))
        .await;
    run.wait(
        s,
        &page,
        "preferences survive a reload",
        "document.documentElement.dataset.conn === 'live' && document.documentElement.dataset.source === 'off' && \
         document.documentElement.dataset.look === 'light'",
    )
    .await;
    run.clean(s, &page, &[]).await;
    run.close(page).await;
    stop(view).await;
}

async fn forbidden_scenario(run: &mut Run) {
    let s = "403-without-token";
    let view = start(ThemeColors::default(), 0, TOKEN);
    let port = view.local_addr().port();
    let page = run
        .open(&format!("http://127.0.0.1:{port}/"), PHONE, "dark", &[])
        .await;
    run.cdp
        .wait_for(&page.session, "document.readyState === 'complete'", 10)
        .await;
    let status = run
        .cdp
        .events_of(&page.session, "Network.responseReceived")
        .into_iter()
        .find(|e| e["type"] == "Document")
        .map(|e| e["response"]["status"].clone())
        .unwrap_or_default();
    let body = run.text(&page, "document.body.innerText").await;
    run.check(
        s,
        "the page without ?t= is 403 Forbidden",
        status == json!(403) && body.trim() == "403 Forbidden",
        format!("status {status}, body {body:?}"),
    );
    run.close(page).await;
    stop(view).await;
}

fn qr_evidence(run: &mut Run) {
    let s = "13-qr";
    let url = format!("http://192.168.0.20:47615/?t={TOKEN}");
    let png = RemoteView::qr_png(&url, 8).unwrap();
    let file = format!("phone-view-{s}.png");
    std::fs::write(run.out.join(&file), &png).unwrap();
    run.shots.push(file);
    // Decode the PNG's pixels with rqrr, an independent QR reader.
    let dec = png::Decoder::new(std::io::Cursor::new(png));
    let mut reader = dec.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    let (w, h) = (info.width as usize, info.height as usize);
    let mut img = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| buf[y * w + x]);
    let decoded = img
        .detect_grids()
        .first()
        .and_then(|g| g.decode().ok())
        .map(|d| d.1)
        .unwrap_or_default();
    run.check(
        s,
        "the QR code PNG decodes to the page URL",
        decoded == url,
        decoded,
    );
}

// ---- main ------------------------------------------------------------------

fn arg(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn launch_chromium(chromium: &str, scratch: &Path) -> (Child, String) {
    let mut cmd = Command::new(chromium);
    cmd.args([
        "--headless",
        "--remote-debugging-port=0",
        "--remote-allow-origins=http://127.0.0.1",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-background-networking",
        "--disable-component-update",
        "--disable-sync",
        "--disable-default-apps",
        "--disable-extensions",
        "--metrics-recording-only",
        "--no-pings",
        "--password-store=basic",
        "--use-mock-keychain",
        "--hide-scrollbars",
        "--mute-audio",
        "--font-render-hinting=none",
        // Only 127.0.0.1 resolves: nothing can reach the network by name.
        "--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE 127.0.0.1",
    ]);
    cmd.arg(format!(
        "--user-data-dir={}",
        scratch.join("profile").display()
    ));
    if std::env::var_os("IWR_CHROMIUM_NO_SANDBOX").is_some() {
        cmd.arg("--no-sandbox");
    }
    cmd.arg("about:blank");
    cmd.stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("start chromium");
    let stderr = child.stderr.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let log = scratch.join("chromium.log");
    std::thread::spawn(move || {
        let mut f = std::fs::File::create(log).unwrap();
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if let Some(u) = line.strip_prefix("DevTools listening on ") {
                let _ = tx.send(u.trim().to_owned());
            }
            let _ = writeln!(f, "{line}");
        }
    });
    let ws = rx
        .recv_timeout(Duration::from_secs(60))
        .expect("chromium printed its DevTools URL");
    (child, ws)
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    let chromium = arg("--chromium").expect("--chromium PATH");
    let out = PathBuf::from(arg("--out").expect("--out DIR"));
    let scratch = PathBuf::from(arg("--scratch").expect("--scratch DIR"));
    std::fs::create_dir_all(&out).unwrap();
    std::fs::create_dir_all(&scratch).unwrap();
    let only = arg("--only");

    let (mut child, ws_url) = launch_chromium(&chromium, &scratch);
    let (ws, _) = tokio_tungstenite::connect_async(&ws_url).await.unwrap();
    let mut run = Run {
        cdp: Cdp {
            ws,
            id: 0,
            events: Vec::new(),
        },
        out: out.clone(),
        checks: Vec::new(),
        shots: Vec::new(),
        facts: serde_json::Map::new(),
    };
    let version = run.cdp.call(None, "Browser.getVersion", json!({})).await;
    run.facts
        .insert("browser".into(), version["product"].clone());

    let want = |n: &str| only.as_deref().is_none_or(|o| n.starts_with(o));
    if want("01") {
        subtitle_scenario(
            &mut run,
            "01-midnight-dark-phone",
            ThemeColors::default(),
            "dark",
            PHONE,
            (0, 5),
        )
        .await;
    }
    if want("02") {
        subtitle_scenario(
            &mut run,
            "02-midnight-light-phone",
            ThemeColors::default(),
            "light",
            PHONE,
            (0, 5),
        )
        .await;
    }
    if want("03") {
        streaming_scenario(&mut run).await;
    }
    if want("04") {
        sakura_dark_scenario(&mut run).await;
    }
    if want("05") {
        error_scenario(&mut run).await;
    }
    if want("06") {
        subtitle_scenario(
            &mut run,
            "06-midnight-dark-tablet",
            ThemeColors::default(),
            "dark",
            TABLET,
            (0, 8),
        )
        .await;
    }
    if want("07") {
        area_scenario(&mut run).await;
    }
    if want("08") {
        disconnect_scenario(&mut run).await;
    }
    if want("10") {
        untrusted_text_scenario(&mut run).await;
    }
    if want("11") {
        insecure_notice_scenario(&mut run).await;
    }
    if want("12") {
        controls_scenario(&mut run).await;
    }
    if want("403") {
        forbidden_scenario(&mut run).await;
    }
    if want("13") {
        qr_evidence(&mut run);
    }

    let _ = run.cdp.call(None, "Browser.close", json!({})).await;
    let _ = child.wait();

    let failed: Vec<&Value> = run
        .checks
        .iter()
        .filter(|c| c["ok"] != json!(true))
        .collect();
    let passed = run.checks.len() - failed.len();
    let results = json!({
        "passed": passed,
        "failed": failed.len(),
        "checks": run.checks,
        "screenshots": run.shots,
        "facts": run.facts,
    });
    std::fs::write(
        out.join("phone-view-results.json"),
        serde_json::to_string_pretty(&results).unwrap(),
    )
    .unwrap();
    let mut summary = format!(
        "phone view in headless Chromium: {passed}/{} checks passed\n",
        run.checks.len()
    );
    for c in &run.checks {
        summary.push_str(&format!(
            "{} {}: {}{}\n",
            if c["ok"] == json!(true) {
                "PASS"
            } else {
                "FAIL"
            },
            c["scenario"].as_str().unwrap_or(""),
            c["check"].as_str().unwrap_or(""),
            match c["detail"].as_str() {
                Some(d) if !d.is_empty() => format!(" ({d})"),
                _ => String::new(),
            }
        ));
    }
    std::fs::write(out.join("phone-view-summary.txt"), &summary).unwrap();
    println!("{passed}/{} checks passed", run.checks.len());
    if !failed.is_empty() {
        std::process::exit(1);
    }
}
