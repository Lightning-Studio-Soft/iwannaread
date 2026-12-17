# Compositor blur: real where the compositor blurs, absent elsewhere; frosted in-place fills

2026-12-04, lane iwr-blur. Follows docs/phase2/followups.md "Frosted in-place fills on KWin", which found that on KWin 6.7.5 nothing was blurred behind our surfaces while detection said the compositor blurs.

## What was wrong

- **layershellev never bound `ext_background_effect_manager_v1`.** It bound the manager lazily, when a surface first asked for blur, through `WindowState::globals`. The event loop (`running_with_proxy_option`) takes `globals` out of the state before that, so the bind always found nothing and every blur region logged "No blur protocol available". KDE's `org_kde_kwin_blur_manager` was also bound at startup, which is why KDE blur worked and this did not. It was not a version mismatch (KWin advertises version 1, which we ask for), and no event was missed.
- **Detection counted the global, not the capability.** KWin 6.7.5 advertises `ext_background_effect_manager_v1` whether its blur effect is loaded or not. The manager's `capabilities` event says whether it blurs: `capabilities(1)` with the effect loaded, `capabilities(0)` without, sent at bind and again on every change ([capabilities.txt](../verification/phase2/blur/capabilities.txt)).

## The fix

- **layershellev** (`patches/exwlshelleventloop/0005-bind-ext-background-effect-and-follow-its-capabilities.patch`; `third_party/layershellev/README.iwannaread.md` "The fifth patch"):
  - binds the manager at startup, next to KDE's;
  - keeps its capabilities (`WindowState::background_effect_blur()`);
  - `set_blur_for_surface` takes the staging protocol without KDE's manager.
  
  In the VM the overlay's surface gets `get_background_effect` and `set_blur_region` ([trace](../verification/phase2/blur/wayland-debug-overlay.txt)).
- **Detection** (`crates/surface/src/wayland.rs`): the probe binds the manager and reads its capabilities in one roundtrip. `blur` is `ext_background_effect_manager_v1` only when they include blur; KDE's protocol counts as before, since KWin creates that global only while its blur effect is loaded. `iwannaread probe` adds `blur_unused`, for example "ext_background_effect_manager_v1 advertised, capabilities 0x0 without blur".
- **The overlay follows changes** (`overlay::watch_blur`, `iwr_surface::wayland::watch_ext_blur`): when the compositor has the staging manager, a thread on its own Wayland connection receives the capabilities events and sends `Message::CompositorBlur`. The overlay then switches every compositor backdrop to ours or to the solid tint, or back, and resends the blur region. The log gets `{"event":"compositor_blur","blurs":…}`.
- **Fallback, unchanged in kind:** without compositor blur the bar and blocks use our blur of the captured frame. Where there is no frame, they use the solid tint (the saved opacity, or opaque where the original must be hidden). Auto-contrast keeps 4.5:1 in every case.
- **Frosted in-place fills** (`Overlay::block_behind`): in place, a textured block's backdrop is the compositor's blur when the compositor blurs. The block follows the game live, with no capture lag, under the 0.85 tint that auto-contrast raises. Flat blocks stay opaque. Elsewhere, and in the copy display, blocks use our frame blur as before.
- **`ctl status`** adds `panel_backdrop` (`compositor`, `frame`, `solid`) and `backplate` (the bar's tint colour) next to `backplate_alpha`.

## Proof in the KDE Plasma VM (KWin 6.7.5, llvmpipe)

Script: [`frosted-kde.sh`](../verification/phase2/blur/frosted-kde.sh), run in the guest with the VM's share pointed at this worktree.
- **Part 1:** `iwannaread run` reads iwr-rhythm's song menu through the portal, with the whole window as the in-place area.
- **Part 2:** the subtitle bar with no captured frame behind it (`iwannaread overlay --panel 846,214,296,72`), over the game's "かんたん Lv.3".
- **Part 3** (effect on only): the blur effect unloaded and loaded again while the bar is up.

Pixel probe: [`probe.py`](../verification/phase2/blur/probe.py), from the follow-ups lane's, plus `--bar`. It recovers what is behind a fill and compares its horizontal detail with the game's at the same place. Unblurred is about 0.99 (follow-ups); under 0.5 passes.

**Blur effect loaded** (`loadEffect blur`; [results](../verification/phase2/blur/effect-on/results.json): 14 checks, 0 failed):
- `blur: compositor`, a 20-rect blur region. 4 textured blocks are `compositor`, with fill alpha 0.85–0.95 and contrast 4.64–4.89 ([status](../verification/phase2/blur/effect-on/01-textured-status.json)). The 8 flat blocks are solid.
- The hidden "かんたん Lv.3" under the "Lv 3." block measures **0.159** ([probe](../verification/phase2/blur/effect-on/probe.jsonl)). In the ×3 crop it was judged from (top: the block, bottom: the game before; the crop was not kept), no glyph shows through, only the soft shape of a background bubble. [Whole screen](../verification/phase2/blur/effect-on/01-textured.png).
- The bar is `compositor`, tint 0.6 raised to 0.9 by auto-contrast, contrast 6.87, with a 9-rect blur region ([status](../verification/phase2/blur/effect-on/03-bar-status.json), [shot](../verification/phase2/blur/effect-on/03-bar.png)).
- After `unloadEffect`, KWin sent `capabilities(0)` and the bar went `solid`: tint 0.55 raised to 0.89, no blur region, `blur: frame` ([status](../verification/phase2/blur/effect-on/04-bar-effect-unloaded-status.json)). After `loadEffect`, it was back to `compositor` ([status](../verification/phase2/blur/effect-on/05-bar-effect-loaded-again-status.json)). Two `compositor_blur` events are in [bar-overlay.jsonl](../verification/phase2/blur/effect-on/bar-overlay.jsonl).
- [Bar states ×2](../verification/phase2/blur/effect-on/06-bar-states-x2.png):
  - top left: the game;
  - top right and bottom right: the compositor's blur, where the game's text is smeared away;
  - bottom left: the effect unloaded, a solid tint, where "かんたん" and "ふつう" show faintly through the 0.89 tint.
- The bar's own probe measured nothing: its text covers most of the hidden line, and the rest of the rect is flat (`hf_game` 2.05, [probe](../verification/phase2/blur/effect-on/probe-03-bar.jsonl)). For the bar, the evidence is the shot.

**Blur effect off** (the VM's default; [results](../verification/phase2/blur/effect-off/results.json): 11 checks, 0 failed):
- `iwannaread probe` reports `blur: null` and `blur_unused` ([probe output](../verification/phase2/blur/effect-off/probe-effect-off.json)). No compositor blur region is sent.
- The 4 textured blocks are `frame`, with fill alpha 0.62–0.82 and contrast 4.57–7.25. Under "Lv 3." the probe measures **0.081** ([probe](../verification/phase2/blur/effect-off/probe.jsonl), [crop ×3](../verification/phase2/blur/effect-off/02-lv3-block-crop-x3.png)).
- The bar is `solid`: tint 0.55 raised to 0.89, contrast 6.45 ([status](../verification/phase2/blur/effect-off/03-bar-status.json), [crop ×2](../verification/phase2/blur/effect-off/04-bar-crop-x2.png): left the game, right the bar). The hidden text shows faintly through it, as it does on any compositor without blur at that opacity. Before this fix, KWin with the effect off drew the same bar at 0.6 over the unblurred game.

## No regression where the protocol is absent

Nested runs on the host, on this branch (all checks passed; results in [`nested/`](../verification/phase2/blur/nested/)):
- `scripts/e2e/overlay.sh sway 305`: 56 of 56. `no_blur_region_without_protocol`, `frame_blur_under_the_bar`, `tint_over_blur_light_or_hiding` and `no_compositor_blur_under_frame_blur` pass.
- `scripts/e2e/overlay.sh kwin 306`: 56 of 56. Nested KWin advertises the manager without the blur capability (its log: `compositor blur capability blurs=false`), so it takes the no-blur path (`blur: frame` throughout). Before this fix, detection counted the global and said `compositor`.
- `scripts/e2e/area.sh sway 307`: 55 of 55, including `frame_blur_under_each_block`.
- `scripts/e2e/shell.sh 308`: 30 of 30, including `blur_on_by_default`, `setting_turns_blur_off` and `blur_still_off_after_restart`.

## Limits

- Over the compositor's blur, the hidden text is gone at KWin's default blur strength (measured above). KWin's strength is the user's setting, and the staging protocol cannot ask for one. At its weakest setting, glyphs could show more through the 0.85 tint. This was not measured.
- Our blur of the frame is still preferred under the subtitle bar whenever there is a frame. The compositor's blur takes over only where the capture shows nothing, as before.
- Tategaki source blocks are still drawn horizontally (ROADMAP "In-place polish").

## Gates and e2e

On branch `lane/blur` rebased onto phase-2 3e77bf29. All exited 0 ([summary](../verification/phase2/blur/gates/gates-summary.txt)):
- `cargo build --workspace`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`;
- `IWR_REQUIRE_MODELS=1 IWR_MODELS_DIR=…/.cache/models cargo test --workspace`: 828 passed, 10 ignored, 72 binaries;
- `scripts/notices.sh --check` (THIRD-PARTY-NOTICES current);
- `cargo deny check`;
- `nix develop .#windows -c cargo check --workspace --all-targets --target x86_64-pc-windows-gnu`;
- the nested e2e above (`shell.sh`, `area.sh`, `overlay.sh` on sway and KWin), on 4c6ff3c3. After the rebase, `shell.sh 309` again: 30 of 30 ([results](../verification/phase2/blur/nested/shell-rebased-results.json)).
