# Overlay fixes from the 2026-12-01 review

The overlay app's open findings from the review of 2026-12-01 (not published; "Open findings", 1, 3, 10, 12, 15 and "Improvements"), fixed on branch `lane/overlay`, with evidence from the nested harness on headless sway. Every screenshot below was looked at.

Evidence: [`docs/verification/phase2/overlay-review/`](../verification/phase2/overlay-review/). Load average at the area-sync run: `area-sync/loadavg.txt` (about 100; no latency is claimed here).

## Commands

```sh
CARGO_INCREMENTAL=0 nix develop -c cargo build --workspace
IWR_MODELS_DIR=<repo>/.cache/models nix develop -c scripts/e2e/area-sync.sh 251 docs/verification/phase2/overlay-review/area-sync
nix develop -c scripts/e2e/shell.sh 252 docs/verification/phase2/overlay-review/shell
nix develop -c scripts/e2e/area.sh sway 253 docs/verification/phase2/overlay-review/area-sway
```

Results: area-sync 34/34 on the lane, 35/35 when rerun on the merged tree on 2026-12-02 with a fourth step (the game's text changes after the move and is read there; `area-sync/results.json`, `run.log`), shell 29/29 (`shell/results.json`), area on sway 55/55 (`area-sway/results.json`, the existing area e2e as a regression check).

## What changed, and what proves it

| Finding | Fix | Evidence |
|---|---|---|
| Moving the area never reached the pipeline | `Overlay::update` ends every message with `sync_pipeline_area`: when the area or display differs from what the pipeline last heard, it is sent, except while a drag is under way. This covers Arrange drag and resize, `ctl move`/`nudge`/`panel`, `keep_visible` and the game window moving, and any later path. An area the user moves keeps its blocks at their screen place until the next read; a moved game window takes them along (and the still behind them). | `area-sync`: `b1_*` (an 8-step drag: the overlay sends it once, the pipeline reads `[200,467,758,75]`, `03-after-drag.png` shows the new read of the cut-off lyric), `b2_*` (`ctl nudge`, `ctl panel`), `b3_*` (the game window moved 200,40: the area follows, the pipeline reads the moved rect, a translation sits on the moved lyric, `04-window-moved-area-followed.png`). Pipeline areas: `b-pipeline.jsonl` `mode` events |
| A target language changed in Settings was never used | A new `OverlayEvent::Language` restarts the pipeline, and every restart rereads the saved settings with the command line on top (`run::reparse`) | `area-sync`: `c2_*`: `ctl setting language de` → a second pipeline `start`, `translating target_language=de` in `c-app.stderr`, `target_language = "de"` in `c-config.toml` |
| Cancelling the picker on a mirror lost the area | `open_picker` remembers the area, display, mirror panel and blocks; Escape, a right click and Cancel restore them and tell the pipeline (`cancel_picker`) | `area-sync`: `c1_*` for Escape and for a right click; `10-mirror-my-area.png` (before), `11-picking-whole-frame.png`, `12-escape-restores-my-area.png`, `13-right-click-restores-my-area.png` (same area, same translation) |
| The saved display was shown but not applied | The overlay starts with the saved display; without an area it still shows the bar (`effective_display`), and the first area without its own display uses it | `area-sync`: `a_*`, `01-saved-copy-applied.png` (`mode = "copy"` saved, `ctl area X Y W H` shows a copy panel) |
| "Show original: On hover" did nothing | No longer offered. A saved `hover` loads as **Below** (the user asked to see the original; Below shows it) and is saved as `below` at the next change; `ctl setting show-original hover` is refused | unit test `a_saved_on_hover_original_loads_as_below_and_is_no_longer_offered` |
| The compositor-restart limit was per launch | `losses_in_a_row`: `IWR_RECONNECTS` counts on only while each run lasts less than 3 minutes (`STEADY_RUN`) | unit test `compositor_losses_count_in_a_row_and_a_steady_run_resets_them` |
| `hand_over` called "did not answer" a success | `Reply::Error` prints "already running, but it did not open its settings: …" and exits 1; no second instance starts | code (`main.rs`); not run end to end |
| The tray's Pause checkbox never followed `ctl pause` | `TrayIcon::pause_handle` gives the overlay a `TrayPause`; every `Command::Pause` sets it | `shell`: `ctl_pause_greys_tray_icon` (`05b-ctl-pause-greys-tray.png`: the icon is grey), `first_menu_pause_click_after_ctl_pause_resumes`, `tray_icon_blue_again` (`05c-tray-blue-again.png`) |
| Escape matched by a Debug string | `Message::Key` carries the iced `Key`; compared with `Key::Named(Named::Escape)` | `area-sync` `c1_escape_*` (Escape on the mirror's picker) |
| `overlay.present` never emitted | `report_presented` enters the span (generation, line, blocks) on the first redraw that shows new text, with or without debug events | code; spans are not asserted by a test |
| Docs drift | `first_run::prepare` and `main.rs` no longer mention an environment variable; `iwr-surface` says settings are a sheet, not a normal window | — |
| Layout ran uncached on every redraw | `place` results are cached by a hash of everything that decides them; `one_line` measures once, twice only when the text must shrink | covered by the area e2e (55/55) and the in-place screenshots |

Also adopted from `lane/remote-bus`: the control socket's `serve_timed` (a command the socket already answered "did not answer within 2 s" is dropped, logged as `control_expired`) and `HotkeyProvider::wait` (500 ms) instead of a 20 ms poll loop; the hotkey thread stops once the overlay's event loop ended (`shell::OVERLAY_GONE`).

## Found on the way (not fixed: pipeline)

After the game window moved, one run read a stale picture once: the first OCR after the new area (no `settled` before it) found other text (`市`), translated and drew it, then the settled read found the lyric again and reused its translation (`area-sync/run2-b-pipeline-transient-read.jsonl`, the events after the last `mode`). The other runs went straight to the lyric (`ocr_skip: unchanged`, or reused blocks). It looks like a frame captured before the move being cropped with the moved area in `crates/pipeline`; the check therefore asserts the text the read ends on.

Fixed in the pipeline afterwards (OCR lane, 2026-12-02): the pipeline moves its own area with the game window (`area_follows_game`), so the overlay's moved area arrives as the same region and nothing stale is read; the rerun on the merged tree checks that the text stays the lyric after the move (B3) and that a new lyric after the move is read there (B4).
