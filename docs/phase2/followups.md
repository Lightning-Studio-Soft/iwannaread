# Linux 1.0 follow-ups: reads under load, placement with no geometry source

Phase 2, 2026-12-03, branch `lane/followups` (from `phase-2` at `167c38a2`). Evidence: [`docs/verification/phase2/followups/`](../verification/phase2/followups/). Frosted in-place fills on KWin (the third item) were not done in this lane: see "Not done".

## Partial reads under load

**The cause** (docs/phase2/overlay-polish.md "Session 4"): the change gate settled after 100 ms with no change (area mode; 150 ms in subtitle mode), timed by the clock when frames arrived and on ticks. At loads of 40–70 the debug game's frames came late. One late frame in a typewriter pause (a space, a ruby group) gave the clock 100 ms with no change, so a line still typing was read (「湊くん、遅いよ!).

**The fix** (`crates/vision/src/gate.rs`, `crates/pipeline/src/capture.rs`):
- **Frame times.** Quiet is shown by a frame *drawn* `settle` after the last change and still unchanged. The time is the capture's presentation time (`ChangeGate::observe_at`, `Frame::timestamp`), so a frame that reaches the capture thread late proves only as much quiet as when it was drawn. An idle repeat carries its old time and proves nothing.
- **The game's cadence.** The gate keeps the median of the last 9 frame intervals. A source that draws more often than `settle` and then sends nothing at all is stalled, not quiet. With no frame to show the quiet, the clock then needs `stall_grace` more: 250 ms in the pipeline (`PipelineConfig::stall_grace`, `run --stall-grace MS`; 0 settles on the clock as before). A gap over 1 s starts the cadence afresh. A sparse source (a still screen's repeats) settles on the clock as before.
- Caps unchanged: 1 s, or 3 s while the text grows.
- **Cost.** A game that keeps drawing waits for the first frame drawn after `settle`: up to one frame interval more (27 fps in the debug game). A game that stops drawing once its line is out (an iced app with no animation) waits `stall_grace` more, by the clock.

**Tests:**
- `nix develop -c cargo test -p iwr-vision --lib gate` adds 4 tests:
  - `a_stall_in_a_typing_pause_is_not_quiet_for_a_steady_source`: with no grace, the same frames read 6 of 10 glyphs;
  - `without_frames_a_steady_source_settles_after_the_grace`;
  - `a_sparse_source_settles_on_the_clock_as_before`;
  - `quiet_is_judged_on_when_frames_were_drawn`.
- `nix develop -c cargo test -p iwr-pipeline --lib settle_tests`: `the_area_gate_waits_out_a_late_frame_in_a_typing_pause`, with the pipeline's own area gate (`gate_for` with the default config). On the old gate it fails: it reads 6 glyphs at 854 ms, then 10 ([`settle-test-on-old-code.txt`](../verification/phase2/followups/settle-test-on-old-code.txt)).

**Runs.** `minigames.sh` novel-area and novel-default on nested sway, display 305, alternating base (`167c38a2`) and branch. The game and the app run under `taskset -c 0-3` (`IWR_E2E_WRAP`). The time to a translated line is from the game's `text_complete` (the line fully typed) to the first `translation` of the whole line (`.cache/tools/latency.py`; same monotonic clock).

| Series | Load (1 min) | Part | Base: partial reads, median / p90 | Branch: partial reads, median / p90 |
|---|---|---|---|---|
| Low load, 2 rounds | 4–12 | novel-area | 0 in 2 runs, 181 / 211 ms | 0 in 2 runs, 185 / 209 ms |
| Low load, 2 rounds | 4–12 | novel-default | 0 in 2 runs, 229 / 253 ms | 0 in 2 runs, 264 / 300 ms |
| Loaded, 6 rounds | 7–63 | novel-area | 0 in 6 runs, 468 / 641 ms | 0 in 6 runs, 470 / 650 ms |
| Loaded, 6 rounds | 7–63 | novel-default | 3 in 2 of 6 runs (base3: 1, base5: 2), 613 / 876 ms | 0 in 6 runs, 658 / 945 ms |

"Loaded" adds 4 busy loops pinned to cores 0–3, so the game and the app get about half of those cores. The machine's own load rose from 7 to 63 during the series ([`ab/runs.txt`](../verification/phase2/followups/ab/runs.txt), scores in [`ab/`](../verification/phase2/followups/ab/)). The base read a typing line 3 times in 12 loaded runs; the branch read none in 12. novel-area did not reproduce the partial read on the base in this series.

At low load the branch is 4 ms slower in area mode. It is 35 ms slower in subtitle mode: the game draws every 37 ms, and the read waits for the first frame drawn 150 ms after the last change.

## Placement where no geometry source answers (GNOME, other portals)

**What the brief assumed, and what was true.** docs/phase2/kde-box.md "Not shown" said GNOME now falls back to the subtitle bar even for a fullscreen game. It did not, on one output. A portal pick gets a picked query on GNOME too, and the chain's fullscreen check (`geometry/fullscreen.rs`) already placed a frame of the one output's size, by mode or by logical size. The new chain tests below pass on the old code, except the 200 % logical-size case.

**Changed** (`geometry/fullscreen.rs` `resolve_for`): a picked window that no source found is placed only when its frame is exactly one output's pixels (its mode: logical size × scale) and no other output fits at all. A logical-size match is no longer enough there, even on one output: on a 200 % output a 960×540 window draws a buffer of the output's logical size. Two outputs of the same size, a mix of fits, or no fit: unplaced.

**The notice lasts** (`overlay/setup_flow.rs` `unplaced_note`). While the window is unplaced, a short note stays on the bar after the badge with the whole message is gone: "Shown here: the desktop does not say where the game's window is".

**The mirror as an option:**
- While unplaced, the subtitle bar's tools offer "Translated copy" (`Message::MirrorUnplaced`; `ctl mirror-unplaced`).
- The pipeline then sends the window's frame as a capture card's (`Loop::mirror_unplaced`): `External` with the frame's size, the whole frame as the area, display Copy, live pictures. Nothing is drawn over the screen.
- When a place is known, the copy ends (`External` 0×0, `mirror_unplaced_ended`), then `GameRect`.
- The game keeps its own profile (the console profile is only for cards).

**Tests:**
- `cargo test -p iwr-capture --lib geometry` adds 2 chain tests. `chain_a_picked_window_with_one_outputs_pixels_is_placed_on_it_when_nothing_answers` covers one output at 100 %, 4K at 200 % (its pixels place, its logical size does not) and the 4K one of two outputs. `chain_a_picked_window_stays_unplaced_unless_exactly_one_output_fits` covers twins, a mixed fit, a window, and the other output's logical size.
- `IWR_REQUIRE_MODELS=1 … cargo test -p iwr-pipeline --test fake_capture an_unplaced_window_can_be_shown_as_a_translated_copy_until_it_is_placed`: External, the whole frame as a Copy area, translated blocks, no `GameRect` while unplaced; then, once placed, External 0×0 before `GameRect`.

**Live: headless GNOME** (`scripts/gnome/session.sh`, display 307, the real xdg-desktop-portal-gnome). `iwr-novel --fullscreen` is a Wayland client, `iwannaread run --capture portal`, and injected clicks pick the window in the portal's dialog. Scripts: [`gnome/gnome-a.sh`](../verification/phase2/followups/gnome/gnome-a.sh) to `gnome-f.sh`. Placement events: [`pipeline-placement-events.jsonl`](../verification/phase2/followups/gnome/pipeline-placement-events.jsonl).
- The dialog lists the game ([01](../verification/phase2/followups/gnome/01-portal-picker-window-tab.png); "Window" tab, after raising the dialog over the fullscreen game).
- **Fullscreen:** frame 1920×1080, geometry from `fullscreen`, placed at 0,0 1920×1080, no `game_unplaced` ([status](../verification/phase2/followups/gnome/status-fullscreen.json)).
- **Windowed** (made 1120×700 at 200,150): frame 1120×665. `game_unplaced` came after 2008 ms; display subtitle, `unplaced` set ([status](../verification/phase2/followups/gnome/status-windowed.json)).
- **The note after a line:** a line sent by `ctl line/delta/done` clears the badge, and the note stays over the translation ([03](../verification/phase2/followups/gnome/03-unplaced-note-after-a-line.png), [status](../verification/phase2/followups/gnome/status-note.json)).
- **The mirror:** after `ctl mirror-unplaced`, display copy, external 1120×665, and 2 translated blocks drawn over the game's frame in the copy panel ([02](../verification/phase2/followups/gnome/02-windowed-unplaced-mirror.png), [status](../verification/phase2/followups/gnome/status-mirror.json)). Retaken after the wording fix ([`gnome-retake.sh`](../verification/phase2/followups/gnome/gnome-retake.sh), same session setup, release build of a77c2af7): the copy panel shows the short note "Shown here: the desktop does not say where the game's window is" at its top left, and the two lines' blocks over the copied picture ([status](../verification/phase2/followups/gnome/status-mirror-retake.json), [events](../verification/phase2/followups/gnome/pipeline-placement-events-retake.jsonl)). `ctl status` `badge` still holds the long message; the copy draws the short one.
- **Fullscreen again:** `mirror_unplaced_ended`, then `game_placed`, geometry `fullscreen` ([status](../verification/phase2/followups/gnome/status-fullscreen-again.json)).

**Stale position across a fullscreen change (found here, fixed):** when the windowed frame first arrived, the resolver passed the last (fullscreen) answer on with the new size (`resolver.rs` `resized`, meant for a plain resize until the next measure). For a moment the pipeline logged the 1120×665 window at 0,0 from provider `fullscreen` (twice in the first run's [events](../verification/phase2/followups/gnome/pipeline-placement-events.jsonl)), then it measured none and went unplaced.
- Fix (`resolver.rs` `bridges`): an answer measured at another size stands in only for a plain resize. A fullscreen answer, or a new size that covers the answer's output (entering fullscreen), gives frames no geometry until the new measure. The pipeline treats such a frame as not yet placed (`capture.rs` `place`): no `GameRect`, no area read, and `game_unplaced` only after 2 s.
- Tests (`cargo test -p iwr-capture --lib geometry::resolver`): a provider held on its second query shows the frames between the change and its measure. `leaving_fullscreen_never_carries_the_fullscreen_place_to_the_window` and `entering_fullscreen_never_carries_the_windows_place_to_it` fail on the old code (1120×665 at 0,0; 1920×1080 at 200,150: [old](../verification/phase2/followups/stale-position/stale-test-old-code.txt)) and pass now ([new](../verification/phase2/followups/stale-position/stale-test-new-code.txt)); `a_plain_resize_is_still_bridged_at_the_old_origin` passes on both.
- Live, the GNOME retake: the same fullscreen to windowed change logged no `fullscreen` geometry at the window's size ([events](../verification/phase2/followups/gnome/pipeline-placement-events-retake.jsonl): the fullscreen answer, the warning, `game_unplaced` after 2028 ms).

## Frosted in-place fills on KWin: not shipped, KWin 6.7 offers no blur we can use

**Since fixed** (docs/phase2/blur.md): layershellev binds the manager at startup (the event loop had taken the globals the lazy bind needed), detection counts blur only from its capabilities, and frosted in-place fills shipped. Below is the state this lane found.

**Asked:** in-place blocks over KDE's blur where it is detected (tint kept, 4.5:1), unchanged elsewhere. **Result:** no behaviour change; the attempt and why are below. ROADMAP "In-place polish" stays open.

**What the KDE VM showed** (KWin 6.7.5 on llvmpipe; [`kwin-globals.txt`](../verification/phase2/followups/frosted/kwin-globals.txt)):
- KWin advertises only `ext_background_effect_manager_v1`, never `org_kde_kwin_blur_manager`, with its blur effect off (the VM's default) and after `org.kde.kwin.Effects.loadEffect blur`. Our detection reports `blur: ext_background_effect_manager_v1`, so the overlay believes the compositor blurs.
- The fork's layershellev does not bind it: every blur region logs "No blur protocol available". Nothing is blurred behind our surfaces.
- A first version frosted in-place blocks whenever detection said compositor. In the VM the hidden original text showed through the 0.85 tint ([crop ×3](../verification/phase2/followups/frosted/staging-only-before-fix/02-ghost-text-crop-x3.png): top the block, bottom the game; [shot](../verification/phase2/followups/frosted/staging-only-before-fix/01-textured.png)). `probe.py`: behind the "Lv 3." block, the recovered background keeps the game's detail (ratio 0.99, [probe](../verification/phase2/followups/frosted/staging-only-before-fix/probe.jsonl)).
- That version was dropped. A second, frosting only with `org_kde_kwin_blur_manager`, could not be shown live (KWin 6.7 never offers it), so it was dropped too.

**What stays:** our blur of the frame, unchanged. Same VM, same scene, current code ([shot](../verification/phase2/followups/frosted/effect-off-frame-blur/01-textured.png), [crop ×3](../verification/phase2/followups/frosted/effect-off-frame-blur/02-block-crop-x3.png)):
- 4 textured blocks are `frame` at tint 0.62 or more, contrast 4.57–7.25 ([status](../verification/phase2/followups/frosted/effect-off-frame-blur/01-textured-status.json), [checks](../verification/phase2/followups/frosted/effect-off-frame-blur/results.json)).
- The original text is smeared away: ratio 0.08 behind "Lv 3." ([probe](../verification/phase2/followups/frosted/effect-off-frame-blur/probe.jsonl)).

**Kept from the work:** `ctl status` blocks report `backdrop` (`compositor`, `frame`, `solid`), `fill` and `fill_alpha` (`crates/bus/src/control.rs` `BlockStatus`). The VM script [`frosted-kde.sh`](../verification/phase2/followups/frosted/frosted-kde.sh) shows iwr-rhythm's song menu through the portal, with the whole window as the in-place area; `IWR_FROST_EXPECT=compositor|frame`. [`probe.py`](../verification/phase2/followups/frosted/probe.py) recovers what is behind a block's fill and compares its detail with the game's.

**Needed before frosted fills** (and already true of the bar when it has no frame behind it):
- bind `ext_background_effect_manager_v1` in layershellev (a patch in `patches/`);
- count it as blur only when its `capabilities` event includes blur;
- then rerun `frosted-kde.sh` with the effect loaded and off.

Tategaki source blocks are still drawn horizontally (ROADMAP "In-place polish").

## Gates and e2e

On this branch rebased onto phase-2 ede8fee0 (all exit 0; [gates](../verification/phase2/followups/gates/gates-summary.txt), [tests](../verification/phase2/followups/gates/test-results.txt): 820 passed, 10 ignored, 72 binaries):
- `cargo build --workspace`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`;
- `IWR_REQUIRE_MODELS=1 IWR_MODELS_DIR=…/.cache/models cargo test --workspace`;
- `cargo deny check`;
- `nix develop .#windows -c cargo check --workspace --all-targets --target x86_64-pc-windows-gnu`.

e2e, one at a time on displays 305–309 ([summary](../verification/phase2/followups/gates/e2e-summary.txt)):
- `scripts/e2e/minigames.sh` with each of the four parts of `all`, on 305–308 (`all` hard-codes 256–259): all pass ([results](../verification/phase2/followups/gates/minigames-results.json), [lines](../verification/phase2/followups/gates/minigames-lines.txt));
- `scripts/e2e/shell.sh 309`: 30/30 ([results](../verification/phase2/followups/gates/shell-results.json)).
- `scripts/e2e/area.sh sway 305` and `scripts/e2e/first-run.sh sway 306` passed at 46c9039f with the same minigames and shell runs ([summary](../verification/phase2/followups/gates/e2e-run1-area-first-run-summary.txt)). They were not rerun after the rebase.
