# Phase 1 · `iwr-bus`: hooked text, debug events, global hotkeys, tray

Date: 2026-10-08. Branch `worktree-agent-a7ea37e763b19341f`. Evidence: [`docs/verification/phase1/bus/`](../verification/phase1/bus/). Every number and screenshot below was produced at commit `cd1fbc7` by the commands in [Reproduce](#reproduce).

**What was built, and what it proves.**

| Piece | Result | Main evidence |
|---|---|---|
| Hooked-text ingest: Textractor (`kuroahna/textractor_websocket`, port 6677) and LunaTranslator (`/api/ws/text/origin`) | **Works against both sources' real server code**: every fixture line arrives, filtered, in order; reconnect with backoff; Luna's 404 on a wrong path is retried | [interop summary](../verification/phase1/bus/bus-hooked-interop-summary.txt), 5 mock-server tests |
| Repetition filters (`AAABBB→AB` and the four other LunaTranslator presets) | All five of LunaTranslator's documented examples pass; clean text passes every filter unchanged | 11 unit tests |
| Debug-IPC events (L3) | Six stage events with `CLOCK_MONOTONIC` ns; a child process's events land between the parent's own clock readings; disabled `emit` costs **0.21 ns**, enabled 46–49 ns | [IPC](../verification/phase1/bus/bus-debug-events-ipc.json), [bench](../verification/phase1/bus/bus-debug-events-bench.json) |
| Portal GlobalShortcuts, **KDE** (KWin 6.7.5, xdg-desktop-portal-kde 6.7.5) | **21/21 checks.** Bind, dialog accepted by injected click, Activated for each combo typed through fake input while a game has focus; KWin consumes the bound combos; second run binds silently | [KDE summary](../verification/phase1/bus/bus-portal-kde-summary.txt), [overview](../verification/phase1/bus/bus-portal-kde-overview.png) |
| Portal GlobalShortcuts, **GNOME 50.4** (xdg-desktop-portal-gnome 50.0) | **15/15 checks.** Same flow through gnome-control-center's shortcuts dialog; found that **Shift+Ctrl+Alt+R is GNOME Shell's own screen-recording shortcut** and never reaches the app | [GNOME summary](../verification/phase1/bus/bus-portal-gnome-summary.txt), [overview](../verification/phase1/bus/bus-portal-gnome-overview.png) |
| CLI-verb fallback on a portal without GlobalShortcuts (**COSMIC**) | **8/8.** The running frontend exports no GlobalShortcuts, so detection falls back and says why | [COSMIC summary](../verification/phase1/bus/bus-portal-cosmic-summary.txt) |
| Tray item (StatusNotifierItem + dbusmenu via `ksni`) | **Private-bus test with a zbus watcher**, and **17/17 in a real tray host (waybar on sway)**: icon drawn, Activate and every menu item reach the callback, icon greys on Pause | [tray test](../verification/phase1/bus/bus-tray-private-bus.json), [waybar summary](../verification/phase1/bus/bus-tray-waybar-summary.txt), [overview](../verification/phase1/bus/bus-tray-waybar-overview.png) |
| Gates | `cargo fmt --check`, `clippy --workspace --all-targets -D warnings`, `cargo test --workspace` (42 tests in `iwr-bus`), `cargo deny`, and `cargo check` for `x86_64-pc-windows-msvc` and `aarch64-apple-darwin`: all pass | [lint and tests](../verification/phase1/bus/bus-lint-and-workspace-tests.txt), [Windows](../verification/phase1/bus/bus-cross-check-x86_64-pc-windows-msvc.txt), [macOS](../verification/phase1/bus/bus-cross-check-aarch64-apple-darwin.txt) |

**Not verified:** a real LunaTranslator *application* under Wine/Proton (its server code was run, the app was not; the real Textractor under Wine 11 is now verified in [hooked-wine.md](hooked-wine.md), Proton is not); Plasma's own system tray (waybar was used instead, see [Tray](#4-tray)); Hyprland's GlobalShortcuts portal; any Windows or macOS run (cross-checks only).

## API

```rust
// clock
pub const CLOCK_NAME: &str;                 // "CLOCK_MONOTONIC" on unix
pub fn monotonic_ns() -> u64;

// hooked
pub trait TextSource: Send + Sync {
    fn kind(&self) -> SourceKind;                          // Textractor | Luna
    fn events(&self) -> BoxStream<'static, SourceEvent>;   // reconnects until dropped
}
pub enum SourceEvent { Connected { url }, Text(HookedText), Disconnected { reason, retry_in } }
pub struct HookedText { pub segment: iwr_core::Segment, pub received_ns: u64, pub source: SourceKind, pub raw: String }
pub struct TextractorSource { pub config: WsSourceConfig }   // ::new() = ws://127.0.0.1:6677, ::with_url(..)
pub struct LunaSource { pub config: WsSourceConfig }         // ::new() = ws://127.0.0.1:2333/api/ws/text/origin, ::on_port(p)
pub struct WsSourceConfig { pub url, pub filters: FilterChain, pub backoff: Backoff, pub drop_repeats: bool,
                            pub connect_timeout: Duration, pub language: Option<Language> }
pub fn texts(events) -> BoxStream<'static, HookedText>;
pub struct FilterChain { pub filters: Vec<HookFilter> }      // ::luna_default(), ::none(), .apply(&str)
pub enum HookFilter { Chars { repeats, keep_unrepeated }, Line { repeats }, Sentences, Suffixes, Prefixes }

// debug_events
pub struct DebugEvent { pub generation: u64, pub t_ns: u64, pub stage: Stage }
pub enum Stage { FrameCaptured { frame }, GateSettled { frame }, OcrDone { text },
                 TranslationFirstToken, TranslationDone { text }, OverlayPresented }
pub fn init_from_env() -> Result<bool, DebugEventsError>;    // reads IWR_DEBUG_EVENTS
pub fn emit(generation: Generation, stage: Stage);           // one relaxed load when disabled
pub fn emit_with(generation: Generation, stage: impl FnOnce() -> Stage);
pub fn flush(timeout: Duration) -> bool;
pub struct DebugEmitter;            // ::open(Vec<Sink>), ::from_spec(&str), .emit, .send, .flush
pub struct DebugEventListener;      // unix: ::bind(path), .env_value(), .wait_for(timeout, pred), .events()
pub struct DebugEventFileTail;      // ::open(path), .wait_for(..)
pub fn read_jsonl(path) -> io::Result<Vec<DebugEvent>>;
pub struct Timeline;                // ::from_events, .at, .latency_ns(gen, from, to), .stages(gen)

// hotkey (all platforms) and portal (Linux)
pub fn detect_provider(options: &PortalOptions) -> DetectedProvider; // { provider, rung: Portal|CliVerbs|Stub, reason }
pub struct PortalOptions { pub app_id, pub bus_address: Option<String>, pub connect_timeout, pub bind_timeout }
pub struct Trigger { ctrl, alt, shift, logo, key }           // ::parse("Ctrl+Alt+Y"), .to_xdg() == "CTRL+ALT+y"
pub struct PortalHotkeys;           // impl HotkeyProvider; ::connect(opts), .version(), .recv_timeout(t) -> Activation
pub struct Activation { pub id, pub portal_timestamp_ms, pub received_ns }

// tray (Linux)
pub struct TrayIcon;                // ::spawn(TrayOptions, impl Fn(TrayAction)), .set_paused(bool); drop removes it
pub enum TrayAction { Activate, Arrange, Settings, Pause { paused: bool }, Quit }
```

`HotkeyError` gained `Unavailable`, `Cancelled` and `InvalidTrigger`. `default_provider()` is unchanged and still never touches D-Bus.

## 1. Hooked-text ingest

### The two protocols, from their source

Both sources send **one sentence per WebSocket text frame, plain UTF-8, no JSON envelope**. Neither project documents the frame format, so it comes from the code:

- **textractor_websocket** (commit `7bbf74e`, MIT/Apache-2.0). `src/lib.rs` starts `websocket::Server::new(0.0.0.0:6677)` on `DLL_PROCESS_ATTACH`. `OnNewSentence` forwards a sentence only when `"current select"` ≠ 0 (the text thread the user selected) and `"text number"` > 1 (not the console or clipboard). `src/websocket.rs` accepts any request path (`tungstenite::accept`) and broadcasts each sentence as `tungstenite::Message::Text`. The README says the server is at `ws://localhost:6677`. Sources: <https://github.com/kuroahna/textractor_websocket> (README, `src/lib.rs`, `src/websocket.rs`, `src/mio_channel.rs`, `guide/src/guide/usage.md`).
- **LunaTranslator** (commit `b0c0c2d`, GPL-3.0). `docs/en/apiservice.md` only says `/api/ws/text/origin` "continuously outputs all extracted original texts". The code shows the format:
  - `network/server/servicecollection.py` registers `TextOutputOrigin` at that path;
  - `textio/textoutput/websocket.py` calls `handle.send_text(text)` for origin text;
  - `network/server/tcpservice.py` frames it as one unmasked text frame (its own hand-written WebSocket server, with a 404 for unknown paths);
  - `LunaTranslator.py` dispatches the text **after** `POSTSOLVE`, Luna's own text processing, so Luna's filters have already run. The port is the `networktcpport` setting, default 2333 (`LunaTranslator.py:334`).
  Source: <https://github.com/HIllya51/LunaTranslator> (`docs/en/apiservice.md`, `docs/en/textprocess.md`, the files above).

### Client behaviour

- `TextSource::events()` is a `futures::stream::unfold` over a tokio-tungstenite connection. Poll it on a tokio runtime with `net` and `time`. Dropping the stream closes the connection with a WebSocket closing handshake, run as a task on the current runtime and bounded by `CLOSE_TIMEOUT` (1 s); keep the runtime alive that long before exiting. Before this, dropping just closed the socket, and textractor_websocket 0.2.0 panics on that: under Wine it took Textractor x86 down and left Textractor x64 without its server ([hooked-wine.md](hooked-wine.md#4-disconnects-an-iwr-bus-bug-fixed-and-an-upstream-one), test `dropping_the_stream_closes_with_a_handshake`).
- Reconnect: exponential backoff, 250 ms doubling to a 5 s cap, reset by a successful handshake. A connect attempt times out after 5 s. Every failure yields `Disconnected { reason, retry_in }`, so the UI can show "waiting for Textractor".
- Each frame: CRLF becomes LF, the filter chain runs, blank lines are dropped, and a line equal to the previous one is dropped (`drop_repeats`, as Luna does for automatic text). The segment carries the arrival time (`received_ns`) and the raw text.
- Defaults: Textractor gets `FilterChain::luna_default()` (repeated characters, then repeated line, both automatic, which is what Luna enables by default). Luna gets no filters, because its text is already processed.
- Pings are answered; binary frames are ignored.

### Repetition filters, and a licence decision

LunaTranslator is **GPL-3.0**, and the app licence is still open (ROADMAP "App licence"). So `hooked/filters.rs` is an **independent implementation of the behaviour Luna documents** (`docs/en/textprocess.md`), not a port of `myutils/post.py`. The unit tests use Luna's own examples, verbatim:

| Filter | Luna name | Luna's documented example | Result here |
|---|---|---|---|
| `Chars` | AAAABBBBCCCC→ABC | `恵恵恵麻麻麻さささ…` → `恵麻さんは再び液タブへ視線を落とす。` | identical |
| `Line` | ABCDABCDABCD→ABCD | the sentence ×3 → once | identical |
| `Sentences` | S1S1S1S2S2S2→S1S2 | Luna documents `…なんてニヤしていると…` (it collapses ニヤニヤ, "a few analysis errors") | `…なんてニヤニヤしていると…`: units shorter than 3 characters are not collapsed |
| `Suffixes` | ABCDBCDCDD→ABCD | the shrinking-suffix chain → the sentence | identical |
| `Prefixes` | AABABCABCD→ABCD | the growing-prefix chain → the sentence | identical |

These deliberate differences are documented in the module:
- In automatic mode, a line that is one character repeated (`……`, `ああああ`) is left alone; Luna collapses it.
- A fixed repeat count only collapses text that really repeats that many times; Luna truncates the line regardless.
- Lines over 4096 characters skip the quadratic filters.

A test checks that clean Japanese and English lines pass every filter unchanged.

### Tests and results

- **Mock servers** (`crates/bus/tests/hooked_ws.rs`, 5 tests). Local tungstenite servers replay [`textractor-frames.jsonl`](../../crates/bus/tests/fixtures/textractor-frames.jsonl) and [`luna-origin-frames.jsonl`](../../crates/bus/tests/fixtures/luna-origin-frames.jsonl). They cover:
  - filtering, CRLF, repeats and blanks;
  - Luna's exact request path, with a 404 for any other path;
  - a failed handshake followed by backoff of exactly 20, 40, 80, 80 ms;
  - server loss, then refused connections with backoff of 50, 100, 200, 400 ms, then reconnection on the same port;
  - answering a server Ping with the right Pong.
  The fixtures are written in the sources' wire format, built from Luna's documented examples plus typical hook output. They are not captures from a real game. Evidence: [textractor](../verification/phase1/bus/bus-hooked-textractor.json), [luna](../verification/phase1/bus/bus-hooked-luna.json), [reconnect](../verification/phase1/bus/bus-hooked-reconnect.json).
- **The real server code** (`scripts/e2e/bus-hooked-interop.sh`). The script downloads both projects' server files at the pinned commits into `.cache` (they are never committed) and records their SHA-256 in the summary. Then:
  - textractor_websocket's `websocket.rs` and `mio_channel.rs` are compiled unmodified for Linux in a small harness that drives `Server::new(..).start()` and `send_message` exactly as `OnNewSentence` does;
  - Luna's `tcpservice.py` runs unmodified under Python with stubs only for its app-only imports (`myutils.*`, `network.structures`). It is bound to 127.0.0.1 instead of 0.0.0.0.

  **7/7 checks pass.** Our client handshakes with both servers, receives exactly the expected lines in order, and gets Luna's own `404 Not Found` on a wrong path, retrying at 250, 500 and 1000 ms ([summary](../verification/phase1/bus/bus-hooked-interop-summary.txt), [textractor client output](../verification/phase1/bus/bus-hooked-interop-textractor-client.jsonl), [luna client output](../verification/phase1/bus/bus-hooked-interop-luna-client.jsonl), [luna server log](../verification/phase1/bus/bus-hooked-interop-luna-server.log)).

## 2. Debug-IPC events (L3)

- **Clock.** `clock::monotonic_ns()` is `clock_gettime(CLOCK_MONOTONIC)` through rustix, in ns. On Linux this clock is system-wide, starts at boot, never jumps with wall-clock changes, is slewed (not stepped) by NTP, and does not advance during suspend. The stimulus app and the test harness must stamp T0 with the same clock: C `clock_gettime(CLOCK_MONOTONIC)`, Python `time.monotonic_ns()`, or this function. macOS uses the same call, which is system-wide there too. On Windows it is process-relative for now, and `CLOCK_NAME` says so.
- **Wire format.** One JSON object per line, flat: `{"generation":4,"t_ns":…,"stage":"ocr_done","text":"今日は"}`. The stage names are `frame_captured` (`frame`), `gate_settled` (`frame`), `ocr_done` (`text`), `translation_first_token`, `translation_done` (`text`) and `overlay_presented`.
- **Generations.** `frame_captured` carries the generation current when the frame arrived; `gate_settled` carries the **new** generation it starts. From there on, every event of one line shares its generation, and `Timeline` groups them by generation.
- **Sinks.** `IWR_DEBUG_EVENTS` takes a comma-separated list:
  - `unix:/path.sock` connects to the test's `DebugEventListener`. The emitter buffers up to 65 536 lines while no listener exists, then reconnects;
  - `file:/path.jsonl`, or a plain path, appends to a file. A plain path that is a socket is treated as `unix:`.
  A writer thread serialises and writes, so a slow sink never stalls the pipeline. `flush()` waits until everything sent so far is out.
- **Cost** ([bench](../verification/phase1/bus/bus-debug-events-bench.json), release build, `taskset -c 0-3`, load average 9.9):

  | Path | ns per call |
  |---|---|
  | disabled `emit` | 0.21–0.27 |
  | disabled `emit_with` (closure not run) | 0.21–0.22 |
  | `monotonic_ns()` alone | 17.6–18.8 |
  | enabled `emit`, file sink | 45.7–48.7 |

  "Enabled" is the cost on the pipeline thread: a timestamp plus a channel send. The writer thread does the rest. A debug build measured 6.8 ns per disabled call.
- **Cross-process test** (`tests/debug_events_ipc.rs`). The test binds a socket and runs a child process with `IWR_DEBUG_EVENTS=unix:…,file:…`. The child emits 3 generations × 6 stages through the process-wide emitter. Results:
  - all 18 events arrive over the socket, in order;
  - each `t_ns` lies between the parent's own `monotonic_ns()` before and after the child ran: one clock across two processes;
  - the file sink holds identical events;
  - `Timeline` measures gate-settled→overlay-presented as 10.15–10.24 ms for the two 5 ms sleeps in between.
  Evidence: [json](../verification/phase1/bus/bus-debug-events-ipc.json), [jsonl](../verification/phase1/bus/bus-debug-events-ipc.jsonl).

## 3. Global hotkeys: GlobalShortcuts portal, CLI-verb fallback

### How `PortalHotkeys` works

It runs on its own thread with a current-thread tokio runtime and its **own** zbus connection, so it never shares ashpd's global connection with the capture code. The steps:

1. It reads the `version` property of `org.freedesktop.portal.GlobalShortcuts` itself. ashpd turns some failures into "version 1", which would hide a missing portal. A missing service means `Unavailable("no org.freedesktop.portal.Desktop")`; a missing interface means `Unavailable("… has no …GlobalShortcuts")`.
2. It registers the host app id through `org.freedesktop.host.portal.Registry`. **The frontend refuses GlobalShortcuts to unidentified host apps** ("An app id is required", xdg-desktop-portal 1.22 `global-shortcuts.c`) and accepts a registration only if `<app_id>.desktop` is installed (`XDP_APP_INFO_FLAG_REQUIRE_GAPPINFO`).
3. It subscribes to `Activated`, then calls `CreateSession` and `BindShortcuts`. Each trigger goes out in the XDG shortcuts syntax (`Ctrl+Alt+Y` → `CTRL+ALT+y`; KDE's `xdgshortcut.cpp` parses exactly that).
4. **Each `register()` binds in a fresh session**, closing the previous one. xdg-desktop-portal-gnome refuses a second `BindShortcuts` per session ("Session already has bound shortcuts", `globalshortcuts.c`). KDE accepts one but needs no special case.
5. `poll()` drains activations. `recv_timeout()` also gives `received_ns`. KDE sends `timestamp 0` for fake-input presses (see the trace), so use `received_ns`, not `portal_timestamp_ms`.

`detect_provider()` falls back to `CliVerbHotkeys` on any `connect` error and returns the reason.

### KDE (KWin 6.7.5 `--virtual`, xdg-desktop-portal-kde 6.7.5, xdg-desktop-portal 1.22.1)

`scripts/e2e/bus-portal-hotkeys-kde.sh` passes **21/21** ([summary](../verification/phase1/bus/bus-portal-kde-summary.txt)):

- The frontend exports GlobalShortcuts, and detection picks the portal (version 2).
- The first `BindShortcuts` opens KDE's "Global Shortcuts Requested" dialog. It lists both shortcuts with the preferred triggers parsed correctly ([01-bind-dialog](../verification/phase1/bus/bus-portal-kde-01-bind-dialog.png)). An injected click on OK through `org_kde_kwin_fake_input` accepts it, and the portal answers `[["toggle-arrange","Ctrl+Alt+Y"],["reread","Ctrl+Alt+Shift+R"]]`.
- The stimulus "game" has keyboard focus before and after ([00](../verification/phase1/bus/bus-portal-kde-00-game-focused.png), [02](../verification/phase1/bus/bus-portal-kde-02-after-ok.png)). `iwr-wl-input`'s new `combo` command types Ctrl+Alt+Y and Ctrl+Alt+Shift+R as fake key events, and each yields `Activated` with the right id. Ctrl+Alt+U, which is not bound, yields none.
- **The game's own input log** ([game-input](../verification/phase1/bus/bus-portal-kde-game-input.jsonl)) shows that KWin consumed the bound combos: the game saw Control, Alt and Shift but never `y` or `R`. For the unbound Ctrl+Alt+U it got `u`.
- A second process binds the same shortcuts in 3 ms with **no dialog**, because KDE binds "returning" shortcuts silently. Re-registering in the same process (a fresh session) is also silent, and Ctrl+Alt+Y fires again ([03](../verification/phase1/bus/bus-portal-kde-03-second-run-no-dialog.png)).
- KDE stored both under the component `io.github.iwannaread.HotkeyTest` ([kglobalshortcutsrc](../verification/phase1/bus/bus-portal-kde-kglobalshortcutsrc.txt)).
- The [D-Bus trace](../verification/phase1/bus/bus-portal-kde-dbus-monitor.txt) shows the full chain: `Registry.Register` → `CreateSession` → `BindShortcuts` → kglobalaccel `globalShortcutPressed` → backend `impl…Activated` → frontend `Activated`, unicast to our connection.

### GNOME 50.4 (xdg-desktop-portal-gnome 50.0, gnome-control-center 50.4)

`nix develop .#gnome -c scripts/e2e/bus-portal-hotkeys-gnome.sh` passes **15/15** ([summary](../verification/phase1/bus/bus-portal-gnome-summary.txt), [overview](../verification/phase1/bus/bus-portal-gnome-overview.png)). How GNOME differs, all found here:

- **The dialog belongs to gnome-control-center.** xdg-desktop-portal-gnome forwards `BindShortcuts` to `org.gnome.Settings.GlobalShortcutsProvider`, which is `libexec/gnome-control-center-global-shortcuts-provider`. On a desktop D-Bus activates it, and it exits when idle. The harness's private bus has no activation, so the script starts the provider before each bind. Without gnome-shell's and mutter's GSettings schemas on `XDG_DATA_DIRS`, it aborts with "Settings schema 'org.gnome.shell.keybindings' is not installed", and `BindShortcuts` returns response 2.
- The "Add Keyboard Shortcuts" dialog lists all three triggers ([01](../verification/phase1/bus/bus-portal-gnome-01-bind-dialog.png)). A click on Add through Mutter's virtual pointer accepts it. GNOME describes triggers as `Press <Control><Alt>y`.
- A re-register in the same process (a fresh session) binds with no dialog. A second process with only returning shortcuts also binds silently. A *new* shortcut id brings the dialog back (seen while exploring).
- Combos go through Mutter's virtual keyboard (new `combo` command in `scripts/gnome/input.sh`). Ctrl+Alt+Y and Ctrl+Alt+Shift+K fire.
- **Ctrl+Alt+Shift+R does not fire on GNOME.** It is GNOME Shell's default `show-screen-recording-ui` (`['<Ctrl><Shift><Alt>R']`), and GNOME's dialog showed no conflict warning. After clearing that binding in the scratch settings, a new process binds the same combo and it fires. So the conflict, not the input path, was the cause. **Product consequence: choose default triggers that avoid desktop defaults.** Ctrl+Alt+Shift+R must not be a default.

### CLI-verb fallback (COSMIC)

`scripts/e2e/bus-portal-hotkeys-fallback.sh` runs nested COSMIC with xdg-desktop-portal-cosmic on a private bus and passes **8/8** ([summary](../verification/phase1/bus/bus-portal-cosmic-summary.txt)):
- The frontend's introspection lists ScreenCast and no GlobalShortcuts ([interfaces](../verification/phase1/bus/bus-portal-cosmic-frontend-interfaces.txt)), matching `cosmic.portal` ([copy](../verification/phase1/bus/bus-portal-cosmic-cosmic.portal)).
- `detect_provider` returns `CliVerbs` with the reason `…has no org.freedesktop.portal.GlobalShortcuts: No such interface…`, and `register` returns `iwannaread ctl toggle-arrange`.

### Tests without a desktop

`tests/portal_private_bus.rs` (5 tests) runs against a private dbus-daemon:
- **No portal:** falls back to CLI verbs.
- **Portal without the interface:** falls back to CLI verbs.
- **A mock portal that speaks the protocol** (Registry, CreateSession/BindShortcuts with Request.Response, Activated):
  - the full flow, checking the app id and the XDG triggers that went out;
  - GNOME's one-bind-per-session rule, enforced by the mock: re-registering opens a second session and both are closed;
  - a cancelled dialog surfaces as `HotkeyError::Cancelled`;
  - a bad trigger fails before any D-Bus call.
Evidence: [mock](../verification/phase1/bus/bus-portal-mock.json), [trace](../verification/phase1/bus/bus-portal-mock.dbus-monitor.txt).

## 4. Tray

`TrayIcon` is a StatusNotifierItem with a `com.canonical.dbusmenu` menu, built on `ksni` 0.3.6 (Unlicense) and run on its own thread.
- Id and title: `iwannaread`; category ApplicationStatus.
- `IconPixmap` is drawn in code at 16–64 px: a blue rounded tile with three white "text lines", grey while paused.
- Menu: Arrange, Settings, Pause (a checkbox), separator, Quit.
- Primary click becomes `TrayAction::Activate`.

ksni always connects to `DBUS_SESSION_BUS_ADDRESS`.

- **Private bus, minimal zbus watcher** (`tests/tray_private_bus.rs`). The test owns `org.kde.StatusNotifierWatcher` and acts as the host. It checks:
  - the item registers (`org.kde.StatusNotifierItem-<pid>-1`);
  - its properties are Id, Title, Category, Status, six pixmap sizes and Menu `/MenuBar`;
  - `Activate(10,20)` reaches the callback;
  - `GetLayout` gives `[Arrange, Settings, Pause(checkmark), separator, Quit]`;
  - each `Event(id,"clicked")` arrives as Arrange, Settings, Pause{true}, Pause{false}, Quit;
  - dropping the handle releases the bus name.
  Evidence: [json](../verification/phase1/bus/bus-tray-private-bus.json), [trace](../verification/phase1/bus/bus-tray-private-bus.dbus-monitor.txt).
- **Real tray host: waybar 0.15.0's tray module on headless sway 1.12** (`scripts/e2e/bus-tray-waybar.sh`, **17/17**, [summary](../verification/phase1/bus/bus-tray-waybar-summary.txt)). waybar is a full SNI watcher and host:
  - The icon appears in the bar: 433 icon-blue pixels in a 24×24 box ([4× zoom](../verification/phase1/bus/bus-tray-waybar-01-icon-zoom.png)).
  - A left click through `iwr-wl-input`'s virtual pointer arrives as `Activate`.
  - A right click opens the dbusmenu as a GTK menu ([menu](../verification/phase1/bus/bus-tray-waybar-02-menu-zoom.png)). Clicking Arrange, Settings, Pause and Quit delivers each.
  - After Pause the icon turns grey in the bar, so `NewIcon` reached the host ([paused](../verification/phase1/bus/bus-tray-waybar-03-paused-zoom.png)), and the menu shows Pause checked ([menu](../verification/phase1/bus/bus-tray-waybar-04-menu-paused-zoom.png)).
  - After Quit the icon is gone ([after](../verification/phase1/bus/bus-tray-waybar-05-after-quit-zoom.png)).
  sway does not route a virtual keyboard into waybar's GTK popup (Down/Enter did nothing), so the script drives the menu with the pointer, at row offsets measured on the menu screenshot.
- **Why not Plasma's system tray.** plasmashell needs a full Plasma session (KActivities, the Plasma shell package, plasmoid loading) on top of KWin. The harness KWin is a bare `kwin_wayland --virtual`. waybar's tray implements the same `org.kde.StatusNotifierWatcher`/Host protocol, runs in the existing sway harness, and was cheap to automate. Plasma's tray remains a gap for the KDE exit criterion.

## Isolation

- Every session used displays and runtime dirs 190–195 (`/tmp/claude-1000/iwr-rt190…194`).
- Every session had a private session bus and either no system bus (`/nonexistent/…`) or the GNOME harness's empty private one. The example drivers refuse to run otherwise (`examples/support/guard.rs`).
- Unit and integration tests start their own `dbus-daemon` with `scripts/nested/dbus-session.conf` and refuse a bus address containing `/run/user/`.
- After every run, `scripts/e2e/leftovers.sh /tmp/claude-1000/iwr-rt19` found no process with a 19x runtime dir.
- `journalctl --user` held no entries from KWin, the portals, PipeWire, WirePlumber, sway, waybar, gnome-shell, the provider or Python for the whole run.
- The Python and Rust interop servers listened on 127.0.0.1 only.
- **No isolation incident.** One process-killing command was used, `pkill -x portal_hotkeys` and `pkill -x gnome-control-c`: exact names, inside the GNOME exploration session, never `-f`.

## Harness changes

- `tools/wl-input`: new commands `key CODE`, `combo ctrl+alt+y` (modifiers held, key tapped, released in reverse) and `rclick`, with a unit test for the key names.
- `scripts/gnome/input.sh`: new `combo K1+K2+KEY` through Mutter's virtual keyboard.
- New: `scripts/e2e/bus-*.sh` (KDE, GNOME, COSMIC fallback, waybar tray, hooked-text interop, evidence) and `scripts/e2e/leftovers.sh`, which finds processes by `XDG_RUNTIME_DIR` (`pgrep -x` truncates names to 15 characters).
- No flake change. waybar, gnome-control-center, gnome-shell's schemas and python3 come from `nix build nixpkgs#…` inside the scripts, as the existing scripts do for KWin and the portals.

## Integration notes

- **App id.** The portal needs a registered host app id *and* an installed `<app_id>.desktop`. None is decided yet; the tests use `io.github.iwannaread.HotkeyTest`. The packaging must install the desktop file. Inside Flatpak, ashpd skips registration.
- **Default triggers.** Avoid Ctrl+Alt+Shift+R (GNOME screen recording). Ctrl+Alt+Y worked on both KDE and GNOME.
- **`register()` blocks** while the desktop shows its dialog (up to `bind_timeout`, 300 s by default). Call it off the UI thread. A cancelled dialog is `HotkeyError::Cancelled`.
- **zbus features.** ashpd, ksni and the tray now pull `zbus/tokio` into the workspace next to iced/mundy's `zbus/async-io`. zbus 5.19 picks the runtime per call (`use_tokio()` is true only inside a tokio runtime), so mundy's non-tokio use keeps working.
- **Debug events.** Call `debug_events::init_from_env()` once in `main`, `emit()` at each stage boundary, and `flush()` before exit. The stimulus app must stamp T0 with `CLOCK_MONOTONIC`, which it does not do yet.
- **Hooked text** needs a tokio runtime with `net` and `time`. Map `SourceEvent::Text` into the pipeline as a new generation. Hooked text skips capture and OCR, so its first event is `gate_settled`-equivalent: emit `GateSettled` with `frame: 0`, or add a stage if the e2e needs one.
- **Tray.** Map `Activate` and `Arrange` to "enter Arrange". `TrayIcon::spawn` fails where no `StatusNotifierWatcher` exists, so treat that as "no tray route", not as an error.
- **ROADMAP items this evidence supports** (left for the main session to tick):
  - "Hooked-text ingest" (except "from Wine/Proton", which was not run);
  - the hotkey and tray parts of "Routes into Arrange";
  - the debug-IPC half of "L3".

## Reproduce

```sh
nix develop -c cargo test -p iwr-bus                                   # 42 tests; dbus-daemon from the dev shell
nix develop -c scripts/e2e/bus-evidence.sh                             # tests with evidence, lint, deny, cross-checks, bench
nix develop -c scripts/e2e/bus-portal-hotkeys-kde.sh 190               # KDE: KWin --virtual + xdg-desktop-portal-kde
nix develop .#gnome -c scripts/e2e/bus-portal-hotkeys-gnome.sh 194     # GNOME 50 (displays 194 and 195)
nix develop -c scripts/e2e/bus-portal-hotkeys-fallback.sh 191          # COSMIC: no GlobalShortcuts -> CLI verbs
nix develop -c scripts/e2e/bus-tray-waybar.sh 192                      # tray in waybar on headless sway
nix develop -c scripts/e2e/bus-hooked-interop.sh                       # against the sources' real server code
```

All scripts write to `docs/verification/phase1/bus/` and print one PASS/FAIL line per check plus a final `result:`.

## Evidence index

| Files (prefix `bus-`) | What they show |
|---|---|
| `portal-kde-*` | KDE run: summary, dialog/after/second-run screenshots and overview, run logs, game input log, window lists, kglobalshortcutsrc, backend/frontend log lines, D-Bus trace |
| `portal-gnome-*` | GNOME run: summary, dialog and after-Add screenshots and overview, run logs, backend log lines, D-Bus trace |
| `portal-cosmic-*` | COSMIC fallback: summary, frontend introspection and interface list, `cosmic.portal`, driver output |
| `portal-mock.*` | Mock-portal flow (JSON) and its D-Bus trace |
| `tray-waybar-*` | waybar run: summary, full screenshots, bar strips, 4× zooms, menu zooms, overview, app log, registered items, waybar log, D-Bus trace |
| `tray-private-bus.*` | Private-bus tray test (JSON) and its D-Bus trace |
| `hooked-*.json`, `hooked-interop-*` | Mock-server results; real-server interop summary, client outputs, server logs |
| `debug-events-*` | Cross-process events (JSON, JSONL) and the cost benchmark |
| `tests.txt`, `lint-and-workspace-tests.txt`, `cross-check-*.txt` | Test log, fmt/clippy/workspace tests/deny, Windows and macOS checks |
