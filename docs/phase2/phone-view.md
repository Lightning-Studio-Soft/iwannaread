# Phase 2 · Phone view (`iwr-remote`)

Date: 2026-10-09. Branch `worktree-agent-ac14452255d756548` (based on `phase-1` at `29284f4`). Evidence: [`docs/verification/phase2/phone-view/`](../verification/phase2/phone-view/). Every result below was produced by the commands in [Reproduce](#reproduce).

**Why.** The Switch on the TV is read through a capture card; the person playing reads the translations on a phone or tablet beside the TV. iwannaread serves a small page over the home LAN and pushes what the overlay shows to it live.

**What was built.** A self-contained crate, `crates/remote` (`iwr-remote`): an HTTP/1.1 + WebSocket server on its own thread (tokio, current-thread runtime), one embedded page (HTML, CSS, JS; no framework, nothing external), the page's colours made from the app's theme, LAN-address discovery and QR codes. It has no UI dependency and is not wired into the app yet (the lead does that; see [Wiring it into the app](#wiring-it-into-the-app)).

| Piece | Result | Main evidence |
|---|---|---|
| Server, token, HTTP rules | 36 unit tests (request parsing, 403 for every request without the token, 405/404/426/431, RFC 6455 accept key, security headers, hostile `Host` and language tags, token generation and constant-time compare) | [Linux tests](../verification/phase2/phone-view/phone-view-tests-linux.txt) |
| Real server on 127.0.0.1 | 8 integration tests with a tungstenite client: page and WebSocket refused without the right token or from another origin; a streamed line (line, 3 deltas, done) arrives in order with no gaps and stale/duplicate updates are never sent; a late joiner gets the full state; area blocks; viewer cap (503); a >4 KiB client message cuts that viewer off only; a viewer that stops answering heartbeats is dropped, one that answers stays; `stop()` closes viewers with 1001; URLs and QR | [Linux tests](../verification/phase2/phone-view/phone-view-tests-linux.txt) |
| Same tests as Windows binaries | **44/44 under Wine** (`x86_64-pc-windows-gnu`), including the real sockets on 127.0.0.1 | [Wine](../verification/phase2/phone-view/phone-view-tests-windows-wine.txt) |
| The page in a real browser | **101/101 checks** in headless Chromium 155 driven over the DevTools protocol, against the real server: text, order, live streaming, the live region, colours (WCAG contrast of computed styles), the accessibility tree, no CSP violations, no console errors, reconnect, expired link, untrusted text, controls, preferences across a reload, theme switch in place, 403 page, QR decode | [summary](../verification/phase2/phone-view/phone-view-summary.txt), [results.json](../verification/phase2/phone-view/phone-view-results.json), 14 screenshots below |
| Theme colours | Midnight's own (dark) palette is its colours unchanged; every text role of both palettes meets WCAG AA for Midnight, Sakura and **3,000 random themes** (6,000 palettes) | `theme::tests` in the Linux tests; per-screenshot ratios in the summary |
| Gates | `cargo fmt --check`, `clippy -p iwr-remote --all-targets -D warnings`, `cargo deny check` (licences ok), `cargo check` for `x86_64-pc-windows-msvc` and `aarch64-apple-darwin` | [lint and deny](../verification/phase2/phone-view/phone-view-lint-and-deny.txt), [Windows](../verification/phase2/phone-view/phone-view-cross-check-x86_64-pc-windows-msvc.txt), [macOS](../verification/phase2/phone-view/phone-view-cross-check-aarch64-apple-darwin.txt) |

**Not verified.**
- **Real phones and tablets.** Every browser check ran in headless Chromium 155 on Linux with phone and tablet viewports. iOS Safari, Android Chrome and Firefox were not run; nor were real touch, real sleep/wake of a phone, or a phone's network stack.
- **Keeping the screen on over the LAN.** The Screen Wake Lock API needs a secure context. `http://127.0.0.1` is one, and there headless Chromium granted the lock (`"wake_lock_in_headless_chromium_on_127.0.0.1": "on"` in results.json). **`http://192.168.x.x` is not a secure context, so on a real phone `navigator.wakeLock` will be missing** and the page shows its fallback note (screenshot 11, where the API was removed by an init script to simulate this). Whether iOS Safari asks for a tap first was not tested; the page handles a refusal by asking for a tap.
- **Network discovery on a real LAN.** `lan_addresses()` ranks the OS's interface list (unit-tested on synthetic lists, and run on this machine without error); no phone connected over Wi-Fi. Client isolation on guest Wi-Fi, firewalls (the port must be open on the PC) and IPv6-only networks are untested. All servers in the tests bound `127.0.0.1`.
- Screen readers (the accessibility tree was checked, not VoiceOver or TalkBack), RTL target languages, and very long sessions.

## API

```rust
// crates/remote/src/lib.rs
pub const DEFAULT_PORT: u16 = 47615;
pub const PROTOCOL_VERSION: u32 = 1;

pub struct RemoteConfig {
    pub bind: SocketAddr,            // default 0.0.0.0:47615; port 0 = any free port
    pub token: Option<String>,       // None (default): new random 128-bit token per start
    pub theme: ThemeColors,          // default: Midnight
    pub max_clients: usize,          // default 8 WebSocket viewers (HTTP in flight: 2×)
    pub history: usize,              // default 50 earlier lines kept for late joiners
    pub source_lang: String,         // default "ja" (lang attribute → CJK font choice)
    pub target_lang: String,         // default "en"
    pub heartbeat: Duration,         // default 15 s
}
impl Default for RemoteConfig;

pub struct RemoteView;               // Drop stops the server
impl RemoteView {
    pub fn start(config: RemoteConfig) -> Result<RemoteView, RemoteError>;
    pub fn local_addr(&self) -> SocketAddr;
    pub fn url(&self, host_ip: IpAddr) -> String;          // http://192.168.1.20:47615/?t=…  ([v6] in brackets)
    pub fn lan_urls(&self) -> Vec<String>;                  // url() for each lan_addresses(), best first
    pub fn publish(&self, update: Update);                  // non-blocking, any thread
    pub fn set_theme(&self, theme: ThemeColors);            // open pages restyle in place
    pub fn state(&self) -> ViewState;                       // what a new viewer would get
    pub fn client_count(&self) -> usize;
    pub fn qr_matrix(url: &str) -> Result<QrMatrix, RemoteError>;
    pub fn qr_png(url: &str, scale: u32) -> Result<Vec<u8>, RemoteError>;  // black on white, 4-module quiet zone
    pub fn stop(self);                                      // viewers get close 1001; joins the thread (≤ ~2 s)
}

pub enum RemoteError { Bind { addr, source }, Start(io::Error), Random(String), BadToken, Qr(String) }

// update.rs: what the overlay shows (mirrors the bus's Command variants)
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Update {
    Line { generation: u64, source: String, speaker: Option<String> },
    Delta { generation: u64, text: String },
    Done { generation: u64 },                       // a line or an area
    Error { message: String },                      // badge; the next Line clears it
    Blocks { generation: u64, frame: Size, blocks: Vec<Block> },   // rects in frame coordinates
    BlockDelta { generation: u64, index: usize, text: String },
    ClearArea,
    Paused { paused: bool },
}
pub struct Block { pub rect: Rect, pub source: String, pub text: String }
pub struct ViewState { pub line: Option<LineState>, pub history: VecDeque<LineState>,
                       pub badge: Option<String>, pub paused: bool, pub area: Option<AreaState> }
impl ViewState { pub fn apply(&mut self, update: Update, history: usize) -> Option<Update>; }
pub const MAX_TEXT: usize = 16 * 1024; MAX_SPEAKER = 256; MAX_MESSAGE = 1024; MAX_BLOCKS = 200;

// lan.rs: from the OS's interface list; nothing is sent
pub fn lan_addresses() -> Vec<LanAddress>;          // best first
pub struct LanAddress { pub interface: String, pub ip: IpAddr, pub kind: LanKind }
pub enum LanKind { Private, Other, Virtual }        // RFC 1918 first; docker/VPN/CGNAT last

// theme.rs
pub struct Rgb { pub r: u8, pub g: u8, pub b: u8 }  // ::new, ::hex(0xrrggbb), ::from_f32, .css()
pub struct ThemeColors { pub name: String, pub dark: bool, pub background, surface, field, text,
    muted, border, accent, on_accent, plate, chrome, chrome_button, speaker: Rgb }  // Default = Midnight
impl ThemeColors { pub fn palette(&self, dark: bool) -> Palette; }
pub fn contrast(a: Rgb, b: Rgb) -> f64;

// qr.rs
pub struct QrMatrix;  // .width(), .version(), .is_dark(x, y), .modules()
```

The update rules are the overlay's (`crates/app/src/overlay.rs`): a `Line` with an older generation is ignored and one with a new generation moves the current line (if it showed anything) into the history and clears the badge; `Delta` appends only to the current, unfinished generation; `Blocks` older than the current area are ignored; `BlockDelta` appends to a block of the current, unfinished area. `apply` returns the update as applied, or `None` when nothing changed, and **only applied updates are sent**, so every viewer's state always equals a fresh snapshot. Text longer than `MAX_TEXT` is cut at a character boundary; blocks with non-finite rects are dropped; a bad frame size becomes the blocks' extent.

## Wiring it into the app

Not done here (`crates/app` and `crates/pipeline` belong to the lead). What it needs:

1. **Start/stop** from a setting (off by default): `RemoteView::start(RemoteConfig { theme, token, ..Default::default() })`. Keep the `RemoteView` alive; drop it to stop. Starting it inside an async context is fine (it has its own thread); `stop()`/drop joins that thread, so call it from a blocking context.
2. **Updates**: in the pipeline's `OutputSink` (or wherever the overlay receives `PipelineOutput::Command`), map `Command::Line/Delta/Done/Error/BlockDelta/ClearArea/Pause` one to one onto `Update`. For `Command::Blocks`, rects are global logical: subtract the area's origin and pass the area's size as `frame` (`b.rect.translate(-area.x, -area.y)`, `Size::new(area.width, area.height)`), and send `source` and `text` only.
3. **Theme**: convert `iwr_ui::theme::Theme` with `Color::into_rgba8`:
   ```rust
   let rgb = |c: iced::Color| { let [r, g, b, _] = c.into_rgba8(); iwr_remote::Rgb::new(r, g, b) };
   let c = theme.colors;
   ThemeColors { name: theme.name.clone(), dark: theme.dark, background: rgb(c.background),
       surface: rgb(c.surface), field: rgb(c.field), text: rgb(c.text), muted: rgb(c.muted),
       border: rgb(c.border), accent: rgb(c.accent), on_accent: rgb(c.on_accent), plate: rgb(c.plate),
       chrome: rgb(c.chrome), chrome_button: rgb(c.chrome_button), speaker: rgb(c.speaker) }
   ```
   and call `set_theme` when the user changes theme.
4. **Settings UI**: show `lan_urls()[0]` (and the others) as text plus `qr_png(url, 8)` (or draw `qr_matrix`), and `client_count()`. Consider keeping the token in the settings so a phone's bookmark survives restarts (pass it as `token`), with a "new link" button that clears it. Say on the screen that anyone on the network with the link can read the translations.
5. **Firewall** (not tested): Windows Defender Firewall normally asks the first time a program listens on all interfaces; on Linux distributions with a firewall the user has to open the port. The settings UI should say which port.

## Protocol

All URLs carry the token: `GET /?t=TOKEN` (the page), `/app.js?t=`, `/app.css?t=`, `/theme.css?t=…&v=N`, `/icon.svg?t=`, and the WebSocket `ws://HOST:PORT/ws?t=TOKEN`. Each HTTP response closes its connection.

Server → page (text frames, JSON). Every update carries `seq`, which grows by one per update; the page applies them in order, and on a gap drops the connection and starts again from a snapshot.

```json
{"type":"snapshot","seq":12,"theme":1,
 "line":{"generation":7,"speaker":"Sora","source":"よし、フルコンボを目指そう！","text":"Alright, let's aim","done":false},
 "history":[{"generation":6,"speaker":null,"source":"…","text":"…","done":true}],
 "badge":null,"paused":false,
 "area":{"generation":20,"frame":{"width":1280.0,"height":720.0},"done":true,
         "blocks":[{"rect":{"x":40.0,"y":30.0,"width":420.0,"height":56.0},"source":"楽曲を選択してください","text":"Select a song"}]}}
{"seq":13,"type":"line","generation":8,"source":"…","speaker":"Hikari"}
{"seq":14,"type":"delta","generation":8,"text":"Isn't the "}
{"seq":15,"type":"done","generation":8}
{"seq":16,"type":"error","message":"Translator unreachable – showing the last good line"}
{"seq":17,"type":"blocks","generation":20,"frame":{"width":1280.0,"height":720.0},"blocks":[…]}
{"seq":18,"type":"block_delta","generation":20,"index":1,"text":"Difficulty"}
{"seq":19,"type":"clear_area"}
{"seq":20,"type":"paused","paused":true}
{"seq":21,"type":"theme","version":2}        // reload theme.css?v=2
{"type":"ping","n":5}                        // heartbeat, every `heartbeat` (15 s)
```

Page → server: `{"type":"pong","n":5}` answering each ping. Anything else is ignored; messages and frames over 4 KiB close that connection. A viewer that answers nothing for 3 heartbeats is dropped (a phone that slept frees its slot); the page drops a connection it has heard nothing on for 2.7 heartbeats and reconnects. A viewer that falls 256 updates behind gets a fresh snapshot instead.

Close codes: 1001 when the app stops. A WebSocket handshake can be refused with 403 (token or `Origin`), 426 (not an upgrade, or version ≠ 13), 400 (bad key) or 503 (viewer cap).

## The page

- **Reading**: the translation large (1.6 rem current, 1.2 rem history on a phone; more from 700 px), the speaker in the theme's speaker colour, the original smaller and marked `lang="ja"` (so phones pick a Japanese font; `word-break: auto-phrase` where supported). Newest at the bottom, nearest the thumb; the log auto-scrolls only while the reader is following; scrolled back, a **Newest ↓** button appears instead (screenshot 14). A caret marks a line still streaming; "Translating…" before the first words.
- **Area mode**: an "On screen" card with a map of the frame (each block a numbered box at its place) and the blocks listed in reading order (top to bottom, then left to right) with the same numbers. When the list is taller than the screen, the page scrolls to the card's top, not its end. The last subtitle line stays above it as history.
- **Badges and status**: the error badge sits over the dimmed last good text, as on the overlay; "Live · paused on the PC" when paused. The header dot (green / amber / red) always has a word next to it (Live, Connecting…, Reconnecting…, Offline, Link expired). When the connection is lost a bar at the bottom says why and counts down to the next try; the text stays.
- **Reconnect**: backoff 0.5, 1, 2, 4, 8, 10 s (±20 % jitter); immediately when the page becomes visible again or the network comes back. After three failures it fetches `theme.css?t=…`: a 403 means the app restarted with a new token, and the page says to scan the new QR code.
- **Keep the screen on**: Screen Wake Lock, requested on load and again whenever the page becomes visible; if refused, it asks for a tap; if the API is missing (any `http://` LAN address), a dismissible note explains why and suggests a longer screen timeout.
- **Controls** (44 px targets, remembered per device in `localStorage`, guarded): 原文 shows or hides the original (`aria-pressed`), A− / A+ (0.8–1.8×), colours automatic → light → dark.
- **Accessibility**: `header`/`main` landmarks, a visually hidden `h1`, `role="status"` on the connection word, `role="alert"` on the connection bar (its countdown is outside the alert, so it is not read out every second), and an `aria-live="polite"` region that announces each **finished** line (speaker: text) once, never the streamed pieces. Every button has an accessible name (checked in Chromium's accessibility tree). Focus rings use the accent colour; motion stops under `prefers-reduced-motion`.
- **Fonts**: system UI stack, then Noto Sans CJK JP, Hiragino, Yu Gothic, Meiryo; per-language stacks for `:lang(ja|zh|ko)`. Nothing is downloaded.

### Colours

`theme.css` holds two palettes as CSS custom properties and picks one by `prefers-color-scheme`, unless the reader chose light or dark on the page. The theme's own polarity uses its colours as they are (Midnight dark: `#0f1117` page, `#e9ecf4` text, `#ffd98c` speaker, `#5ca8ff` accent). The other polarity is a companion made from the same theme: a light theme's dark companion uses its overlay backplate and chrome (Sakura dark, screenshot 04); a dark theme's light companion is white tinted by its accent, with the accent darkened for text (Midnight light, screenshot 02). Then every colour is fitted: backgrounds are kept on the palette's side (luminance ≤ 0.08 dark, ≥ 0.55 light), main text reaches 7:1 against page, cards and buttons, all other text 4.5:1, the accent and status dots 3:1. The unit tests prove this for 3,000 random themes in both polarities, so a user's theme file cannot make the page unreadable; the browser run measured every visible text in every screenshot (lowest: 4.5 for the Midnight-light speaker name on the page).

## Security model and its limits

- **Off by default and LAN only.** The app should start it only when the user turns it on. It binds `0.0.0.0` (IPv4) by default; anything that can reach that port can try to connect.
- **The URL is the key.** A random 128-bit token (base64url, 22 characters, OS randomness via `getrandom`) is made on every start unless the app passes one (at least 22 base64url characters; weaker or unsafe ones are refused). **Every request without it gets 403**, whatever its path or method, the WebSocket included; the comparison is constant-time (`subtle`). **Anyone on the network who has the URL can read the translations**; the token is in the QR code, in the browser history of the phone, and in clear text on the Wi-Fi.
- **No TLS.** Page, token and translations travel unencrypted. Someone who can watch the LAN traffic can read them and the token. HTTPS would need a certificate phones trust; not attempted (it would also be what makes the wake lock work).
- **Read only.** The page cannot change anything in the app: only `GET`, a fixed set of paths, and WebSocket messages from the page are ignored apart from heartbeat answers.
- **Headers on every response**: `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `X-Frame-Options: DENY`, `Cross-Origin-Opener-Policy` and `-Resource-Policy: same-origin`, `Permissions-Policy` (no camera, microphone or location), and `Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self' ws://HOST; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; require-trusted-types-for 'script'; trusted-types 'none'`. No inline script or style (the page is three files), no cookies. `HOST` is reflected only if it is a plain host[:port].
- **Untrusted text.** Source text, speaker names and translations come from OCR of a game's screen and from a translation model. The page only ever inserts them with `textContent`; Trusted Types with no policy make Chromium refuse any HTML-from-string sink (screenshot 10 and its checks).
- **Cross-site WebSocket**: a browser's `Origin` must equal `http://` + `Host`. (The token already blocks other sites; this is a second lock.)
- **Limits**: 8 viewers (configurable) and 16 requests in flight; request heads ≤ 8 KiB within 10 s; writes time out after 10 s; at most 1 MiB queued per viewer; client messages ≤ 4 KiB; text and block counts capped (`MAX_*`). A device on the LAN can still occupy the request slots by opening connections and sending slowly (each for at most 10 s); viewers already connected are not affected.
- **Logging**: paths are logged without the query, so the token never reaches logs; `RemoteView`'s `Debug` omits it.

## Screenshots

Headless Chromium 155, phone 390×844 CSS px and tablet 820×1180, device scale 2, `prefers-reduced-motion: reduce` (a steady caret), only Noto Sans CJK installed. Each was looked at; the checks listed are from [the summary](../verification/phase2/phone-view/phone-view-summary.txt).

| File | What it shows, and what the run checked |
|---|---|
| [01](../verification/phase2/phone-view/phone-view-01-midnight-dark-phone.png) | Midnight, dark device. A late joiner's snapshot: four earlier lines oldest first, the current line in its card, speakers in `#ffd98c`, originals `lang=ja`, scrolled to the newest. Accessibility tree: four named buttons, the `h1`, the polite live region, landmarks |
| [02](../verification/phase2/phone-view/phone-view-02-midnight-light-phone.png) | The same on a light-preferring device: Midnight's light companion (`#f7fbff` page, accent-blue speakers at 4.5–4.7:1) |
| [03](../verification/phase2/phone-view/phone-view-03-sakura-light-streaming-phone.png) | Sakura (its own light palette) mid-stream: "Translating…" first, then each of four deltas checked on the page as it arrived; caret shown; on `done` the live region announces "Ms. Mori: …" once |
| [04](../verification/phase2/phone-view/phone-view-04-sakura-dark-phone.png) | Sakura on a dark device: its dark companion from the plum backplate (`#2a0f1c`), speaker `#ffb7cb` |
| [05](../verification/phase2/phone-view/phone-view-05-error-badge-phone.png) | Error badge over the last good line, dimmed to 0.7 (still 7.7:1); the next line clears the badge; pausing shows "Live · paused on the PC" |
| [06](../verification/phase2/phone-view/phone-view-06-midnight-dark-tablet.png) | Tablet, seven earlier lines and the current one |
| [07](../verification/phase2/phone-view/phone-view-07-area-mode-phone.png) | Area mode: a 1280×720 song-select screen sent out of order; seven blocks "Translating…", then translated; listed in reading order; the map's boxes at the right percentages (block 1 at 3.125 %, 4.17 %); the card shown from its title; `clear_area` hides it |
| [08](../verification/phase2/phone-view/phone-view-08-disconnected-phone.png) | The app stopped: "Offline", the bar "iwannaread stopped sharing. The last lines stay here. Retrying in 1 s.", text kept. Then the app came back on the same port and token and the page reconnected by itself with the new state (check `08b`) |
| [09](../verification/phase2/phone-view/phone-view-09-expired-link-phone.png) | The app came back with a **new** token: after three refused handshakes the page fetched `theme.css`, got 403 and says the link expired |
| [10](../verification/phase2/phone-view/phone-view-10-untrusted-text-phone.png) | `<script>`, `<img onerror>`, `<b onmouseover>` and a `javascript:` link in source, speaker, translation and badge, shown as text: no element created, title unchanged, no dialog; a deliberate `innerHTML` assignment throws `TypeError` (the only CSP report) |
| [11](../verification/phase2/phone-view/phone-view-11-no-wake-lock-notice-phone.png) | No Wake Lock API (simulated insecure context): the note above the scrolling text; "Got it" hides it |
| [12](../verification/phase2/phone-view/phone-view-12-original-hidden-larger-text-phone.png) | 原文 off (`aria-pressed=false`, originals `display:none`) and A+ twice (`--scale` 1.2). Then the colours button forces the light palette; after a reload both choices are still there |
| [13](../verification/phase2/phone-view/phone-view-13-qr.png) | `qr_png("http://192.168.1.20:47615/?t=PhoneViewDemoToken0001", 8)`, decoded back to that URL by `rqrr` |
| [14](../verification/phase2/phone-view/phone-view-14-scrolled-back-phone.png) | Scrolled back to the top, a new line arrives: the position is kept and **Newest ↓** appears; tapping it scrolls to the newest line. Then `set_theme` switches the open page from Sakura to Midnight without a reload (check `15`) |

The browser checks also cover: no CSP violations and no console errors in every scenario (the expected ones in 08/09, refused handshakes and the 403 while the token is wrong, are listed in the detail), and the page without `?t=` returning `403 Forbidden`. The document's response headers are recorded in results.json.

## Reproduce

```sh
CARGO_TARGET_DIR=… nix develop -c cargo test -p iwr-remote                       # 36 unit + 8 integration tests
nix develop .#windows -c cargo test --target x86_64-pc-windows-gnu -p iwr-remote  # the same under Wine
nix develop -c scripts/e2e/phone-view.sh                     # headless Chromium → docs/verification/phase2/phone-view
IWR_PHONE_VIEW_ONLY=07 nix develop -c scripts/e2e/phone-view.sh /tmp/out          # one scenario
nix develop -c cargo deny check
for t in x86_64-pc-windows-msvc aarch64-apple-darwin; do nix develop -c cargo check --target $t -p iwr-remote --all-targets; done
```

`scripts/e2e/phone-view.sh` builds `crates/remote/examples/browser_e2e.rs` and runs it with an empty environment: Chromium (the flake's pinned `nixpkgs#chromium`, or `$IWR_CHROMIUM`) headless, a scratch profile and `HOME`, no `DISPLAY`/`WAYLAND_DISPLAY`, D-Bus pointed at nothing (Chromium logs that it cannot connect, which is the point), `--host-resolver-rules` mapping every name to NOTFOUND, and a fontconfig with only the dev shell's Noto Sans CJK. Every server binds 127.0.0.1. Screenshots are deterministic: two runs gave byte-identical PNGs. `IWR_CHROMIUM_NO_SANDBOX=1` adds `--no-sandbox` where Chromium's sandbox cannot start (it was not needed here).

## Licences

New dependencies, all permitted by `deny.toml`: `qrcode` 0.14 (MIT OR Apache-2.0, no default features), `if-addrs` 0.15 (MIT OR BSD-3-Clause), `subtle` 2.6 (BSD-3-Clause), `getrandom` 0.3, `httparse` 1.10, `png` 0.18 (MIT OR Apache-2.0), `data-encoding` 2.11 (MIT), `tokio-tungstenite`/`tungstenite` 0.30 (MIT / MIT OR Apache-2.0), already in the lock. Test only: `rqrr` 0.11 ((MIT OR Apache-2.0) AND ISC) with `g2p` (MIT/Apache-2.0) and `lru` 0.18 (MIT). Chromium is a test tool, not shipped. The page's text, CSS and icon were written for this crate; the dialogue in the tests was written for them.

## Files

- `crates/remote/Cargo.toml`, `src/{lib,server,http,token,update,theme,lan,qr}.rs`
- `crates/remote/web/{index.html,app.css,app.js,icon.svg}` (embedded with `include_str!`)
- `crates/remote/tests/server.rs` (integration), `crates/remote/examples/browser_e2e.rs` (DevTools-driven browser run)
- `scripts/e2e/phone-view.sh`
- `docs/verification/phase2/phone-view/` (screenshots, `phone-view-results.json`, `phone-view-summary.txt`, `phone-view-run-log.txt`, test, lint and cross-check logs)
