# Phase 1 · Hooked text from Wine: real Textractor → `iwr-bus` on the Linux host

Date: 2026-10-09. Evidence: [`docs/verification/phase1/hooked-wine/`](../verification/phase1/hooked-wine/), produced at commit `68ab161` by the commands in [Reproduce](#reproduce). Code: [`spikes/hooked-wine/`](../../spikes/hooked-wine/), plus a fix in `crates/bus/src/hooked/mod.rs`.

ROADMAP item: "Hooked-text ingest: Textractor WebSocket on port 6677 and Luna `/api/ws/text/origin`, from Wine/Proton." The [bus report](bus.md) verified our client against both projects' server code compiled for Linux. This report adds the real Windows Textractor running under Wine, hooking a Windows program and feeding `iwr_bus::hooked::TextractorSource`, which is a Linux process connecting to `127.0.0.1:6677`.

## Summary

| Claim | Result | Evidence |
|---|---|---|
| **Textractor x86 under Wine 11 (WoW64), its built-in GDI `TextOutW` hook, a 32-bit game** | **24/24 checks.** The title and all 10 dialogue lines reach `TextractorSource::new()` exactly, in order, once each: CJK punctuation, full-width and ASCII text, a surrogate pair (𠮷) and a two-row line. The thread was picked in Textractor's window with the keyboard | [summary](../verification/phase1/hooked-wine/hooked-wine-x86-summary.txt), [thread list](../verification/phase1/hooked-wine/hooked-wine-x86-03-thread-list.png), [final](../verification/phase1/hooked-wine/hooked-wine-x86-06-final.png) |
| Same, Textractor's flush delay at 100 ms | **24/24.** Same result | [summary](../verification/phase1/hooked-wine/hooked-wine-x86-flush100-summary.txt) |
| **Textractor x64 under Wine 11 (wine64), a hook code, a 64-bit game** | **23/23 checks.** Same exact, ordered, duplicate-free result through `HQN-1C@BD90:iwr-vn-gdi.exe`, saved in `SavedHooks.txt` and selected by Textractor on attach | [summary](../verification/phase1/hooked-wine/hooked-wine-x64-summary.txt), [final](../verification/phase1/hooked-wine/hooked-wine-x64-06-final.png) |
| Textractor 5.2.0's **built-in x64 GDI hooks do not work** (a Textractor bug, not a Wine one) | **21/21 checks, asserting the defect.** Each `TextOutW` call yields one character, which is the low 16 bits of the string's address. No script line arrives. Textractor's own window shows the same characters | [summary](../verification/phase1/hooked-wine/hooked-wine-x64-builtin-summary.txt), [Textractor showing it](../verification/phase1/hooked-wine/hooked-wine-x64-builtin-06-final.png) |
| Latency, from the line being shown to `HookedText::received_ns` | **511–522 ms** with Textractor's default 500 ms flush delay (x86 and x64), and **118.8–120.0 ms** with a 100 ms flush delay. The flush delay is the latency; Textractor, Wine, the extension and our client add 11–22 ms on top | `*-analysis.json` |
| **Bug found in `iwr-bus` and fixed: dropping a source killed the user's Textractor** | Our client closed its socket without a WebSocket close. textractor_websocket 0.2.0 panics on that. Now dropping the stream sends a Close and waits for the reply. Under Wine, after that close Textractor keeps running and a new client receives text; the new test fails without the fix | [x86 after close](../verification/phase1/hooked-wine/hooked-wine-x86-after-graceful.txt), `crates/bus/tests/hooked_ws.rs` |
| Upstream issue, recorded: a client that vanishes (crash, SIGKILL) **kills the extension** | x86: Textractor exits within 2 s. x64: Textractor stays up, but the extension's server is gone (nothing listens on 6677), and the next sentence shows "Textractor ERROR 20474343". Nothing on our side can prevent this | [x86](../verification/phase1/hooked-wine/hooked-wine-x86-after-abrupt.txt), [x64](../verification/phase1/hooked-wine/hooked-wine-x64-08-after-abrupt-disconnect.png) |
| Clocks under Wine 11 | `QueryPerformanceCounter` is `CLOCK_MONOTONIC` in 100 ns ticks: it matches to within 1 µs. It is 1.24 s away from `CLOCK_MONOTONIC_RAW`. `GetSystemTimePreciseAsFileTime` is `CLOCK_REALTIME` (from Wine's source; consistent with the data) | `clock` in `*-analysis.json` |

**Proven:** the Textractor half of the claim, under plain Wine 11, for 32-bit and 64-bit Textractor.

**Not proven:**
- Proton itself (see [Proton vs plain Wine](#proton-vs-plain-wine));
- LunaTranslator as an application under Wine (skipped; see [LunaTranslator](#lunatranslator-skipped)); its server code was verified in the bus report;
- any real game engine.

## 1. What ran

| Component | Version and source | SHA-256 |
|---|---|---|
| Wine (x86 run) | 11.0, nixpkgs `wineWow64Packages.stable` (new WoW64 mode: 64-bit Unix side, runs 32- and 64-bit PE), `/nix/store/azv5nm0l…-wine-wow64-11.0` | — |
| Wine (x64 runs) | 11.0, nixpkgs `wine64`, the `.#windows` shell's Wine, `/nix/store/iqz6znvs…-wine64-11.0` | — |
| Textractor | 5.2.0, official release <https://github.com/Artikash/Textractor/releases/download/v5.2.0/Textractor-5.2.0-Zip-Version-English-Only.zip> (GPL-3.0, run but never committed) | zip `3efdcf390261fcfb6a44220113c68b06eba22a3ef441ac618208238b52ee7974`; x86 `Textractor.exe` `d4292ee5…`, `texthook.dll` `8fde589a…`; x64 `Textractor.exe` `4fde0bb1…`, `texthook.dll` `43b966f5…` |
| textractor_websocket | 0.2.0, the release DLLs built by the project's CI. Tag `0.2.0` = commit `7bbf74e84861da9bbd8c0afeee2dedd8b751257e`, the commit the bus report names. <https://github.com/kuroahna/textractor_websocket/releases/download/0.2.0/textractor_websocket_x86.zip> and `…_x64.zip` (MIT/Apache-2.0) | x86 zip `4e28ae06…c150875`, DLL `cf920571…62208`; x64 zip `16bbad51…26c75bf`, DLL `26440325…13a3` |
| Test game | `spikes/hooked-wine/game` (`iwr-vn-gdi.exe`), Rust + windows-sys 0.61, built for `i686-pc-windows-gnu` and `x86_64-pc-windows-gnu` | in each summary |
| Linux client | `spikes/hooked-wine/receiver` on `iwr_bus::hooked::TextractorSource::new()` (`ws://127.0.0.1:6677`, default `FilterChain::luna_default()`, `drop_repeats`) | — |
| X server | Xvfb 21.1.24 on `:221`/`:222`/`:223`, with a 1280×800 Wine virtual desktop | — |

The full hashes are in each `*-summary.txt`. Downloads live in `.cache/hooked-wine/<project>-<version>/` and `run.sh` checks them against the pinned sums. They are deleted after the run and never committed.

### The test game

`iwr-vn-gdi.exe` is a one-window "visual novel":
- **Title screen.** Line 0 of [`fixtures/script-ja.txt`](../../spikes/hooked-wine/fixtures/script-ja.txt) is a title, repainted every second, so a hooker that attaches late still sees text.
- **Advancing.** A click, Enter or Space shows the next line, and the auto-advance timer then continues every 1.5 s.
- **Drawing.** All dialogue is drawn by `iwr_vn_draw_row`, which is the only caller of GDI `TextOutW`. It takes NUL-terminated UTF-16. A line containing `\n` is drawn as two rows with two calls. The progress bar uses rectangles only, so it adds no text threads.
- **Font.** The face is Noto Sans CJK JP, symlinked into the prefix's `C:\windows\Fonts`.
- **Log.** Each first paint of a line logs `line_shown` with the text, `QueryPerformanceCounter` and `GetSystemTimePreciseAsFileTime`, taken immediately before the first `TextOutW` of that paint, plus the string addresses. Later paints log `repaint`.

### Isolation

Everything Windows-side runs inside [`scripts/sandbox.sh`](../../spikes/hooked-wine/scripts/sandbox.sh), a bwrap with:
- **a private network namespace with loopback only.** The extension's `0.0.0.0:6677` never reaches the LAN or another test's port, the live `:0`'s abstract socket is unreachable, and Textractor's update check fails offline;
- **a private PID namespace.** Everything dies with the run;
- **a minimal `/dev`.** There is no `/dev/input`, hidraw, snd or dri, so winebus and winealsa see no host devices;
- **a private `/tmp`.** Only `/tmp/claude-1000` is shared, so the live `/tmp/.X11-unix/X0` is hidden and stale X locks cannot leak between runs;
- **hidden `/run/user` and `/run/dbus`.**

[`scripts/env.sh`](../../spikes/hooked-wine/scripts/env.sh) sets:
- `DISPLAY` to the private Xvfb;
- `XDG_RUNTIME_DIR`, `HOME` and the XDG dirs to scratch;
- the D-Bus addresses to nonexistent paths;
- a scratch `WINEPREFIX` under `/tmp/claude-1000/iwr-hw-<variant>/`;
- `winemenubuilder` disabled, so nothing is written to `~/.local`.

It also unsets `WAYLAND_DISPLAY`, the session variables and the user's `XDG_*_DIR`.

### The flow ([`scripts/inner.sh`](../../spikes/hooked-wine/scripts/inner.sh))

1. Start Xvfb, then create a fresh prefix (`wineboot -i`) with a virtual desktop and the CJK font. Install the game to `C:\games\iwr-vn-gdi` and Textractor to `C:\Textractor`, with only the WebSocket extension in `SavedExtensions.txt`; the defaults would put Google Translate in front of it.
2. Start the receiver: `TextractorSource::new()` plus a raw tap, an unfiltered second connection to the same server.
3. Start the game, then `Textractor.exe -piwr-vn-gdi.exe`, Textractor's own command-line attach. The script then waits for three things:
   - `ss` shows `0.0.0.0:6677` owned by `Textractor.exe`;
   - `TextractorSource` reports `Connected`;
   - `texthook.dll` appears in the game's `/proc/PID/maps`.
4. Select the text thread.
   - **x86:** open the thread list (screenshot), then press Down with `xdotool`, one thread per 2.5 s, until the title arrives on the socket. The extension only forwards the thread selected in Textractor. It took 6 presses: thread 6, `TextOutW (HQ10@0:gdi32.dll:TextOutW)`.
   - **x64:** the hook code is already in `SavedHooks.txt`, written the way the "Save hook(s)" button writes it, as `process , code , |ctx:ctx2:code`. Textractor inserts the hook and selects its thread on attach.
5. Right after a title frame arrives, click the game. Clicking then keeps the title and line 1 in separate Textractor sentences. The game then advances every 1.5 s.
6. After the receiver's count and a 4 s linger, it closes both connections with a handshake and exits.
7. Check that Textractor still runs and the extension did not panic. Open Textractor's Extensions window (screenshot). Then a second client connects, and a click makes the game repaint its last line, which that client must receive.
8. Start a third client and `kill -9` it. Record what happens to Textractor and to the listener.

`run.sh` then runs [`hooked-wine-analyze`](../../spikes/hooked-wine/receiver/src/analyze.rs) on the game and client logs. It copies the evidence, runs oxipng on the screenshots, and prints one PASS/FAIL line per check. Each screenshot must also have a pixel standard deviation above 0.02; I also looked at every image.

## 2. x86: Textractor's built-in GDI hook

Textractor attached and inserted its GDI hooks. Its thread list ([03](../verification/phase1/hooked-wine/hooked-wine-x86-03-thread-list.png)) has these entries:
- Console and Clipboard;
- `DrawTextW`, `DrawTextExW`, `GetTextExtentExPointW` and an `ExtTextOutW`, with contexts inside user32 and gdi32. In the virtual desktop Wine draws window captions inside the app, so these are most likely the caption;
- **`TextOutW` from the game** (thread 6);
- a second `ExtTextOutW`, whose context is inside gdi32: Wine's `TextOutW` calls `ExtTextOutW`, so that thread carries the same dialogue.

After thread 6 was selected ([04](../verification/phase1/hooked-wine/hooked-wine-x86-04-thread-selected.png)), the client received:

| n | Line (as shown and as received; identical) | Raw frames | Latency ms |
|---|---|---|---|
| 0 | ぼくらの放課後　― クリックで開始 ― | 5 | (title, repainted every second) |
| 1 | 「おはようございます。今日もいい天気ですね。」 | 1 | 520.8 |
| 2 | 窓の外では、桜の花びらが静かに舞っていた。 | 1 | 520.0 |
| 3 | 「……あれ？　鍵、どこに置いたっけ」 | 1 | 520.4 |
| 4 | 「コーヒーを淹れてくるね。ミルクは要る？」 | 1 | 512.1 |
| 5 | 午前９時１５分、駅前の喫茶店で待ち合わせ。 | 1 | 512.3 |
| 6 | 「𠮷野家の牛丼、久しぶりに食べたいな」 | 1 | 511.3 |
| 7 | 彼女は少し考えてから、ゆっくりと首を横に振った。 (two `TextOutW` rows, one sentence) | 1 | 521.5 |
| 8 | 「ねえ、聞いてる？　今の話、ちゃんと覚えておいてよ！」 | 1 | 512.0 |
| 9 | ＡＢＣ商事の山田さんから、Fax 03-1234-5678 で連絡があった。 | 1 | 512.2 |
| 10 | 「ありがとう。……また明日」 | 1 | 512.1 |

- **Raw against filtered.** 15 raw frames became 11 lines. The 5 title frames are repaints of one line, and `drop_repeats` kept one. `FilterChain` changed no line (`filters_changed: []`), and nothing outside the script arrived.
- **The surrogate pair arrives intact** (U+20BB7). Two displays lose it, and neither affects the hooked text:
  - The game's own rendering under Wine shows it as two boxes ([05](../verification/phase1/hooked-wine/hooked-wine-x86-05-game-line-6.png)): Wine's `TextOutW` maps each UTF-16 unit separately.
  - Textractor's text box leaves it out ([06](../verification/phase1/hooked-wine/hooked-wine-x86-06-final.png)).
- **Two rows become one sentence.** Two `TextOutW` calls within Textractor's flush delay make one sentence, with no separator. The expected text is the rows joined, and the line arrived that way.
- **Screenshot 05 shows the flush delay at work.** The game shows line 6 while Textractor still shows line 5.

## 3. x64: built-in hooks broken, hook code works

**The defect.** In Textractor 5.2.0, `texthook/engine/native/pchooks.cc` sets the x64 argument offsets to `s_arg5 = 0x8` and `arg_sz = 8`. `TextOutW`'s length parameter therefore becomes `length_offset = s_arg5 / arg_sz = 1`, and `TextHook::Send` treats `length_offset == 1` as "the data is a character": `*(WORD*)pbData = data & 0xffff`. The data is the string pointer, so each call yields one character, the pointer's low 16 bits. The other GDI hooks use the same offsets and are equally wrong. On x86 the offsets are right (`s_arg5 = 0x14`, `/4 = 5`, the count argument). This is Textractor's code, not Wine's, so it would fail the same way on Windows.

The `x64-builtin` run asserts this:
- every raw frame is one character per `TextOutW` call (the two-row line gives two);
- each character equals a logged string address `& 0xFFFF`;
- no script line arrives.

Textractor's own window shows the same characters ([06](../verification/phase1/hooked-wine/hooked-wine-x64-builtin-06-final.png)).

**The working x64 path** is what an x64 VN user does: a hook code for the game's own text routine. The game logs `iwr_vn_draw_row`'s RVA.
- **The hook code** is `HQN-1C@<rva>:iwr-vn-gdi.exe`, with:
  - `Q`: UTF-16, read to the NUL;
  - `N`: no context;
  - `-1C`: the first argument, `rcx`, in Textractor's x64 register layout.
- **Thread selection.** It is saved with `|0:0:<code>`, so Textractor selects the thread itself.
- **Result.** Its thread is `UserHook1 (HQN-1C@BD90:iwr-vn-gdi.exe)` ([06](../verification/phase1/hooked-wine/hooked-wine-x64-06-final.png)). All 11 lines arrive exactly, in order, once each: 17 raw frames, 7 of them title repaints. Latency is 510.9–521.8 ms.

## 4. Disconnects: an iwr-bus bug, fixed, and an upstream one

**Finding.** textractor_websocket 0.2.0 (`src/websocket.rs`) handles only a completed close (`ConnectionClosed`) and `WouldBlock`/`Interrupted` when reading from a client. Any other error panics its server thread (`failed to read messages on WebSocket: …ResetWithoutClosingHandshake`). A client that closes its socket without a Close frame causes exactly that. After that panic:
- the listener is gone;
- `send_message` panics on the next sentence (`failed to send text … SendError`).

The first full x86 run hit this by accident. Our receiver exited, `iwr-bus` dropped the socket, and Textractor vanished before the next screenshot.

**Fix in `iwr-bus`.** `impl Drop for Run` (`crates/bus/src/hooked/mod.rs`) spawns `close_gracefully` on the current tokio runtime when a stream is dropped. It sends Close, reads until the server's Close and EOF, and gives up after `CLOSE_TIMEOUT` (1 s). Without a runtime the socket is simply dropped.
- **The test.** `dropping_the_stream_closes_with_a_handshake` checks that the server sees `close` then `end`. With the spawn removed, it fails with `["error Protocol(ResetWithoutClosingHandshake)"]`. A control case shows that a bare client dropped without closing produces that error ([bus-hooked-close.json](../verification/phase1/bus/bus-hooked-close.json)).
- **The `hooked_text` example** now waits for the close before exiting. `scripts/e2e/bus-hooked-interop.sh` still passes 7/7, run to a scratch directory.

**Under Wine, after a polite close:**
- Textractor keeps running, with 0 panics ([after-graceful](../verification/phase1/hooked-wine/hooked-wine-x86-after-graceful.txt));
- the Extensions window lists `textractor_websocket_x86` ([07](../verification/phase1/hooked-wine/hooked-wine-x86-07-extensions.png));
- a second `TextractorSource` receives the repainted last line ([client-after-close](../verification/phase1/hooked-wine/hooked-wine-x86-client-after-close.jsonl)).

All three hold for x64 too.

**Upstream, unfixable from our side.** A client that vanishes (SIGKILL standing in for an iwannaread crash) still kills the extension:

| Arch | Textractor | Port 6677 | Next sentence | Evidence |
|---|---|---|---|---|
| x86 | exits within 2 s of the kill, before any new sentence | gone | — | [after-abrupt](../verification/phase1/hooked-wine/hooked-wine-x86-after-abrupt.txt), [08](../verification/phase1/hooked-wine/hooked-wine-x86-08-after-abrupt-disconnect.png) |
| x64 | stays up | gone | "Textractor ERROR, code 20474343": the GCC unwinder's exception code (`"GCC "`). The extension is a MinGW build, and its panic in `OnNewSentence` unwound into Textractor, whose handler caught it | [after-abrupt](../verification/phase1/hooked-wine/hooked-wine-x64-after-abrupt.txt), [08](../verification/phase1/hooked-wine/hooked-wine-x64-08-after-abrupt-disconnect.png) |

Consequences for the app:
- Always drop sources inside a live runtime, and let the close finish before exit.
- If iwannaread crashes, the user must restart Textractor (or reload the extension). The "waiting for Textractor" state should say so.
- Worth reporting upstream: treat every read error as a closed connection.

## 5. Latency and clocks

**Measurement.** `shown` is the game's `GetSystemTimePreciseAsFileTime` immediately before its first `TextOutW` for the line. Wine 11 implements that with `clock_gettime(CLOCK_REALTIME)` at 100 ns resolution: back-to-back samples in `clock_probe` step by 0.3–3.4 µs and never repeat. (jq cannot check this: FILETIME values exceed 2^53 and lose their low bits as doubles. The analyzer uses integers.) The receiver samples `CLOCK_REALTIME − CLOCK_MONOTONIC` right after each event. That offset moves only when the wall clock is stepped, and over each run it stayed within 161–209 ns, so `shown_mono = shown_rt − offset` is exact to well under a microsecond. `received_ns` is `iwr-bus`'s `CLOCK_MONOTONIC` arrival stamp.

**What I relied on, and checked.** Wine processes are Linux processes, so the game, Textractor and the receiver read the same kernel clocks. The game also logs `QueryPerformanceCounter`, with frequency 10 MHz. Its offset to the wall clock matches the Linux `CLOCK_REALTIME − CLOCK_MONOTONIC` to within 0.84–0.99 µs on every line, in both Wine builds. It is 1.24 s away from `CLOCK_MONOTONIC_RAW`. So under Wine 11 QPC is `CLOCK_MONOTONIC` in 100 ns ticks, and a Windows-side stamp needs no conversion beyond ×100. Proton may differ (see below), which is why the measurement uses the wall-clock path.

| Run | Flush delay | Latency, shown → `TextractorSource` (n = 10) | Shown → raw tap |
|---|---|---|---|
| x86, built-in hook | 500 ms (default) | min 511.3, median 512.3, max 521.5 ms | min 511.1, max 521.4 ms |
| x86, built-in hook | 100 ms | min 118.8, median 119.5, max 120.0 ms | min 118.7, max 119.8 ms |
| x64, hook code | 500 ms (default) | min 510.9, median 511.7, max 521.8 ms | min 510.8, max 521.6 ms |

Textractor buffers a thread's text until no new text has arrived for the flush delay. A 10 ms timer queue then checks `GetTickCount64() − lastPushTime > flushDelay` (`host/textthread.cpp`). So the latency is the flush delay plus 11–22 ms, almost all of it that timer's granularity. Pipe, extension, WebSocket and our parsing account for well under a millisecond: the raw tap and `TextractorSource` differ by about 0.15 ms. Load average was 2.5–3.9 during the runs.

The flush delay is a user setting in Textractor and the main latency knob. It also decides what counts as one sentence: text drawn faster than the delay is merged, which is how the two-row line arrives.

## Proton vs plain Wine

Proton is Valve's Wine fork:
- Wine with extra patches (fsync/esync, input, media, anti-cheat bridges);
- DXVK and vkd3d-proton for Direct3D;
- usually started inside Steam's pressure-vessel container (the Steam Linux Runtime, itself bwrap-based).

**What this run shows that carries over to Proton:**
- Textractor's injection (`CreateRemoteThread` + `LoadLibraryW`, then MinHook patches in the game's PE `gdi32.dll`) works on Wine 11's PE modules. Proton 10 is based on Wine 10, which has the same PE gdi32/user32 split.
- The named-pipe link between texthook and Textractor works.
- The extension's Winsock socket becomes a Linux socket. A Linux client on `127.0.0.1` reaches it as long as both share a network namespace. pressure-vessel does not normally unshare the network, so a Linux iwannaread should reach `127.0.0.1:6677` from Textractor in a Proton prefix. That is an expectation, not a measurement.

**What it does not show:**
- Running under Proton itself, i.e. its patches and its container.
- Textractor launched into a game's Proton prefix and wineserver (e.g. `protontricks-launch` or `STEAM_COMPAT_DATA_PATH=… proton run Textractor.exe`). Injection needs both processes on the same wineserver.
- Proton's QPC source. It was not checked, and Proton carries its own timing patches, which is why latency is measured through `GetSystemTimePreciseAsFileTime`.
- Text from games that render with Direct3D (most Proton games through DXVK). GDI hooks see nothing there, and Textractor's engine hooks or hook codes are needed. That is a Textractor question, the same on Windows.

## LunaTranslator: skipped

Under Wine LunaTranslator is not cheap:
- it is a large Windows app (embedded Python with Qt, its own LunaHook DLLs, several hundred MB);
- its text arrives through its own hooks, so testing it would mean a second hooker setup, not just a second client.

The part this repo depends on, `/api/ws/text/origin` and its framing, was already verified against Luna's own `tcpservice.py` in the bus report (7/7). So the Luna half of the ROADMAP item stays at "server code verified, app under Wine not run".

## Limits

- **One synthetic game.** It draws with GDI `TextOutW` from a single routine. No real VN engine, no `ExtTextOutW`/`DrawTextW`-only engines, no ANSI/Shift-JIS (`TextOutA`) text, no engine-specific hook codes.
- **Plain Wine, not Proton.** No native Windows run.
- **Xvfb with a Wine virtual desktop**, not XWayland on a compositor. The overlay is not involved: this tests text ingest only.
- **Thread selection is automated** with Down presses until the title appears, which a user does by eye. With the x64 hook code it relies on `SavedHooks.txt`.
- **`drop_repeats` drops a line that really repeats** (the same line twice in a row), as Luna does. No line in the script repeats.
- **Display only:** Textractor's window and Wine's GDI rendering both lose 𠮷 (see above). The hooked text keeps it.
- **Latency was measured with 10 lines per run** on a shared machine (load average 2.5–3.9).

## Deviations from the plan

1. **The main path is x86, not x64.** Textractor's built-in x64 GDI hooks are broken (§3), and most VNs are 32-bit. Both arches ran; x64 uses a hook code.
2. **The game is built for i686 as well.** The flake's Rust has no 32-bit Windows target, so [`toolchain.nix`](../../spikes/hooked-wine/toolchain.nix) adds the `i686-pc-windows-gnu` std and MinGW-w64 i686 GCC. It is pinned by `flake.lock`, and the flake itself is unchanged. The i686 GCC uses the mcf thread model, so the build links `libmcfgthread.a` statically.
3. **Two Wine builds.** x86 needs Wine's WoW64 mode (nixpkgs `wineWow64Packages.stable`); the `.#windows` shell's `wine64` runs only 64-bit PE. Both are Wine 11.0.
4. **Attaching used `Textractor.exe -p<name>`**, Textractor's own command-line option, not the GUI's process dialog. The thread was picked with the keyboard (x86) or from `SavedHooks.txt` (x64).
5. **Latency is stamped with `GetSystemTimePreciseAsFileTime`, not QPC.** It is the wall-clock path that does not depend on how a Wine build implements QPC. QPC was still logged and shown to equal `CLOCK_MONOTONIC` under Wine 11.
6. **A product fix landed** in `iwr-bus` (graceful close, §4), with a test.
7. **Isolation used a bwrap sandbox**, with the Windows apps on a private Xvfb, rather than a nested compositor session: Wine only needs X.

## Reproduce

From the repo root (each variant takes about 1.5 min; downloads are fetched and checked on first use):

```sh
spikes/hooked-wine/scripts/build.sh                                    # game (i686, x86_64) + receiver, into ./target
nix develop -c spikes/hooked-wine/scripts/run.sh x86                   # 24 checks
HW_SKIP_BUILD=1 HW_FLUSH_MS=100 HW_TAG=flush100 nix develop -c spikes/hooked-wine/scripts/run.sh x86
HW_SKIP_BUILD=1 nix develop -c spikes/hooked-wine/scripts/run.sh x64           # 23 checks
HW_SKIP_BUILD=1 nix develop -c spikes/hooked-wine/scripts/run.sh x64-builtin   # 21 checks, asserting the defect
IWR_EVIDENCE_DIR=$PWD/docs/verification/phase1/bus nix develop -c cargo test -p iwr-bus --test hooked_ws dropping   # → bus-hooked-close.json
```

To poke at a running test: `spikes/hooked-wine/scripts/enter.sh <host PID of any sandboxed process> 'commands'` runs commands in its namespaces with the test's environment.

## Files

All in `docs/verification/phase1/hooked-wine/`, prefixed `hooked-wine-<variant>-`, where the variant is `x86`, `x86-flush100`, `x64` or `x64-builtin`.

| File | What it proves |
|---|---|
| `summary.txt` | Versions, hashes, every check, the latency summary |
| `analysis.json` | Expected against received, raw-frame counts, per-line latency, clock comparison |
| `game.jsonl` | What the game showed and when, with QPC, FILETIME and string addresses |
| `client.jsonl` | Everything the receiver saw: `TextractorSource` events, raw frames, clock samples, the closes |
| `ss.txt`, `maps.txt`, `ps.txt` | `Textractor.exe` owns `0.0.0.0:6677`; `texthook.dll` is in the game, the extension is in Textractor |
| `textractor-*.txt`, `textractor-Textractor.ini`, `textractor-stdout.txt` | Textractor's own files after the run (extensions, saved hooks, saved games), and the extension's panics |
| `after-graceful.txt`, `client-after-close.jsonl` | Survival after a polite close, and the next client's line |
| `after-abrupt.txt`, `client-abrupt.jsonl` | The upstream crash after a SIGKILLed client |
| `driver.log` | Timestamps of every step |
| `01-game-title.png` | The game under Wine before Textractor |
| `02-textractor-attached.png` | Textractor attached, inserting hooks |
| `03-thread-list.png` | The thread list (x86, x64-builtin) |
| `04-thread-selected.png` | The dialogue thread selected |
| `05-game-line-6.png` | The surrogate-pair line on screen, one flush behind in Textractor |
| `06-final.png` | All lines in Textractor |
| `07-extensions.png` | `textractor_websocket_<arch>` in Textractor's Extensions window |
| `08-after-abrupt-disconnect.png` | Textractor gone (x86) or showing its error (x64) |
