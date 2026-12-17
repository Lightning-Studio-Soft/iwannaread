# Spike S1: is the GNOME XWayland fallback good enough?

**Question.** GNOME's compositor, Mutter, has no layer-shell, so on GNOME the overlay has to be an X11 window running under XWayland. Can such a window stay above a fullscreen game, never take focus, let clicks through, and look sharp at fractional scales?

**Pass criterion** (`ROADMAP.md` Phase 0, S1; design report spike table): the window stays above a fullscreen Wayland game on GNOME 48–51, with no focus theft and acceptable sharpness at 125–150 % scaling. The fallback if it fails is a GNOME Shell extension companion.

Run on 2026-10-08. Everything ran in isolated, headless GNOME Shell sessions started by [`scripts/gnome/session.sh`](../../scripts/gnome/session.sh). Nothing touched the live desktop, the real session bus, the real system bus or logind ([isolation](#isolation)).

## Verdict

**Pass, headless, on GNOME 48.2, 49.4, 50.4 and 51.0, with three conditions the Phase 2 X11 backend must build in.** Real hardware is still unverified (see below).

1. **To switch from click-through to interactive, withdraw and re-map the window.** Growing the XShape input region of a *mapped* window from empty is honoured only 1–2 times in 10 on every version. Re-mapping works 10/10 ([§4](#4-switching-between-click-through-and-interactive)).
2. **Render at `Xft.dpi / 96` and place the window in X root pixels.** With XWayland native scaling, the text is as sharp as an ideal fractional-scale render at 125 % and slightly softer at 150 %. Native scaling is always on in GNOME 50/51 and opt-in on 48/49.
3. **On GNOME 48/49, detect the blurry configuration.** With fractional scaling on but *without* `xwayland-native-scaling`, Mutter upscales every X11 window. The overlay text is then measurably and visibly blurry, and no X11 client can avoid that. The app should detect it and tell the user how to fix it ([§5](#5-sharpness-at-125--and-150-)).

| | GNOME 51.0 | GNOME 50.4 | GNOME 49.4 | GNOME 48.2 |
|---|---|---|---|---|
| Above a fullscreen **Wayland** game (foot) | **yes** | **yes** | **yes** (native and non-native scaling) | **yes** (native and non-native scaling) |
| Above a fullscreen **X11** game (XWayland, like Wine/Proton) | **yes** | **yes** | not run | **yes** |
| No focus theft: focus stays on the game on map, after click-through clicks and after clicks on the interactive overlay, and keys still reach the game | **yes** | **yes** | **yes** | **yes** |
| Click-through (empty input region): the game gets the click and the overlay does not, at 100/125/150 % | **yes** | **yes** | **yes** | **yes** |
| Interactive switch: the overlay gets the click and the game does not | **yes** (re-map) | **yes** (re-map) | **yes** (re-map) | **yes** (re-map) |
| Sharpness at 125 % / 150 % (edge energy against an ideal render) | 1.00 / 0.92 | 1.00 / 0.92 | native 1.00 / 0.92; **not native 0.73 / 0.64** | native 1.00 / 0.92; **not native 0.73 / 0.64** |
| `verify-gnome.sh` checks passed | 62/62, X11 game 62/62 | 62/62, X11 game 62/62 | 62/62 native, 62/62 non-native | 62/62 native, 62/62 non-native, X11 game 62/62 |

**Not verified:**

- **Real GPU output and a real game.** The virtual monitor never scans out. Untested:
  - whether mapping the overlay costs a fullscreen game its direct scanout (unredirection);
  - frame pacing;
  - Vulkan/DX games that hold exclusive pointer or keyboard grabs.
- **Real input devices and focus modes.** Input came from Mutter's virtual devices, which go through Mutter's normal seat code. Tablets, touch and the `sloppy`/`mouse` focus modes were not tried.
- **Multi-monitor and mixed scales.**
- **Distro builds.** Ubuntu and Fedora may enable different experimental features by default or patch fractional scaling. GNOME 51 was tested only as built from the upstream 51.0 tarballs ([below](#versions)), not as any distro ships it.
- **Re-map flicker.** The interactive switch unmaps and re-maps the window. Whether a user can see that was not measured.

## What was built

- **[`spikes/x11-overlay/`](../../spikes/x11-overlay/)**, its own Cargo workspace (x11rb 0.13, tiny-skia 0.11, and ab_glyph 0.2 with Noto Sans CJK JP, bold, from nixpkgs). The binary has these subcommands:
  - `x11-overlay run` creates the window from the [recipe](#recommended-x11-window-recipe-for-the-phase-2-backend). It renders a translucent dark rounded panel with white, black-outlined Japanese and English text into a premultiplied ARGB buffer, uploads it with `PutImage` (split under the maximum request size), and logs every X event as JSON lines.
    - `--mode click-through|interactive` sets the XShape input region (empty, or the panel rectangle).
    - `--scale auto` reads `Xft.dpi` from `RESOURCE_MANAGER`.
    - Negative controls: `--no-above`, `--input-hint`, `--type normal|notification|dock`, `--surface monitor`, `--interactive-inset`.
  - `x11-overlay query` prints the window's state as the X server sees it: depth, visual, `_NET_WM_STATE`, type, `WM_HINTS`, protocols, Motif hints, input-shape rectangles, parent, input focus and active window.
  - `x11-overlay set-mode` switches a running overlay. `IWR_TOGGLE_STRATEGY` chooses `remap` (the default) or `shape`.
  - `x11-overlay render` writes the panel to a PNG at any scale. It is the "ideal" reference for the sharpness checks.
  - `x11-game` is a fake fullscreen X11 game that logs clicks, keys and focus.
- **[`spikes/x11-overlay/scripts/`](../../spikes/x11-overlay/scripts/)**:
  - `fake-game.sh` is the Wayland "game". It runs inside `foot --fullscreen`, draws a checkerboard, repaints on resize, turns on xterm mouse (SGR 1006) and focus (1004) reporting, and logs every input byte.
  - `verify-gnome.sh` runs every check below and writes `results.txt`.
  - `toggle-reliability.sh` runs 10 mode-switch cycles per strategy.
  - `run-matrix.sh` runs all of the above against every GNOME version.
  - [`nix/gnome-51.nix`](../../spikes/x11-overlay/nix/gnome-51.nix) builds GNOME 51.0.
- **[`scripts/gnome/`](../../scripts/gnome/)**, a reusable headless-GNOME harness:
  - `session.sh`: start and stop a session;
  - `eval.sh`: `org.gnome.Shell.Eval`;
  - `windows.sh`: focus and the full stacking order, from Mutter;
  - `input.sh`: real input through Mutter's virtual devices;
  - `scale.sh`: monitor scale through `org.gnome.Mutter.DisplayConfig`;
  - `shot.sh`: `org.gnome.Shell.Screenshot`;
  - `audit.sh`: proof of isolation.

## Commands

```sh
nix develop .#gnome                     # gnome-shell 50.4, mutter 50.4, XWayland 24.1.14
(cd spikes/x11-overlay && cargo build)
spikes/x11-overlay/scripts/run-matrix.sh docs/verification/phase0/gnome   # everything below, ~25 min
IWR_S1_ONLY="gnome-51.0 toggle-51.0" spikes/x11-overlay/scripts/run-matrix.sh docs/verification/phase0/gnome

# One run by hand:
spikes/x11-overlay/scripts/verify-gnome.sh 110 /tmp/out                    # GNOME 50, Wayland game
IWR_S1_GAME=x11 spikes/x11-overlay/scripts/verify-gnome.sh 110 /tmp/out    # X11 game
spikes/x11-overlay/scripts/toggle-reliability.sh 110 /tmp/toggle.csv 10

# The harness, interactively:
scripts/gnome/session.sh start 110 .cache/sessions/gnome          # prints DISPLAY=:110, WAYLAND_DISPLAY=wayland-iwr
source .cache/sessions/gnome/env
foot --fullscreen &                                               # any Wayland client
.cache/target/x11-overlay/debug/x11-overlay run --x 580 --y 824 --scale auto &
scripts/gnome/windows.sh .cache/sessions/gnome | jq .focus_window.title
scripts/gnome/input.sh .cache/sessions/gnome click 960 922        # logical (stage) coordinates
scripts/gnome/scale.sh .cache/sessions/gnome 1.5
scripts/gnome/shot.sh .cache/sessions/gnome out.png
scripts/gnome/session.sh stop .cache/sessions/gnome
```

The other GNOME releases go through the same scripts. Set `IWR_GNOME_SHELL`, and for 48/49 also `IWR_GNOME_XSETTINGS` and `IWR_GNOME_MESA`, which must come from the same nixpkgs (see [harness notes](#harness-notes)). For example:

```sh
r=github:NixOS/nixpkgs/nixos-25.05      # GNOME 48
IWR_GNOME_SHELL=$(nix build --no-link --print-out-paths $r#gnome-shell)/bin/gnome-shell \
IWR_GNOME_XSETTINGS=$(nix build --no-link --print-out-paths $r#gnome-settings-daemon)/libexec/gsd-xsettings \
IWR_GNOME_MESA=$(nix build --no-link --print-out-paths $r#mesa) \
IWR_GNOME_FEATURES=scale-monitor-framebuffer,xwayland-native-scaling \
  spikes/x11-overlay/scripts/verify-gnome.sh 114 /tmp/out-48

IWR_GNOME_SHELL=$(nix build --impure --no-link --print-out-paths -f spikes/x11-overlay/nix/gnome-51.nix gnome-shell)/bin/gnome-shell \
  spikes/x11-overlay/scripts/verify-gnome.sh 110 /tmp/out-51
```

## Versions

| | gnome-shell | Mutter | XWayland | gsd-xsettings | Source |
|---|---|---|---|---|---|
| GNOME 51 | 51.0 | 51.0 | 24.1.14 | 50.1 | upstream tarballs released 2026-09-14, built by [`gnome-51.nix`](../../spikes/x11-overlay/nix/gnome-51.nix) on the flake's nixpkgs; no nixpkgs branch packages 51 yet |
| GNOME 50 | 50.4 | 50.4 | 24.1.14 | 50.1 | the flake's nixpkgs (`nix develop .#gnome`) |
| GNOME 49 | 49.4 | 49.4 | 24.1.12 | 49.1 | `github:NixOS/nixpkgs/nixos-25.11` |
| GNOME 48 | 48.2 | 48.3.1 | 24.1.9 | 48.1 | `github:NixOS/nixpkgs/nixos-25.05` |

`gnome-51.nix` changes only what 51.0 requires on top of nixpkgs' 50.4 packaging:

- `gsettings-desktop-schemas` 51.0 and `gnome-desktop` 51.0, which provides the new `GnomeQR` typelib;
- the new `libglycin`, `json-glib`, `librsvg`, `cairo` and `libgudev` inputs;
- removed meson options and patches, and the libmutter API version now being `51`.

Each run records the exact versions, the XWayland command line and the store paths in `00-versions.txt` and [`matrix-inputs.txt`](../verification/phase0/gnome/matrix-inputs.txt). Also used: foot 1.28.0, a 1920×1080 virtual monitor, and rendering on the Radeon 8060S render node (no KMS).

## How each claim is proven

Every check is an automated assertion in [`verify-gnome.sh`](../../spikes/x11-overlay/scripts/verify-gnome.sh). Each one writes a `PASS` or `FAIL` line in the run's `results.txt` and has a screenshot or a log next to it. Evidence for the main run is in [`gnome-50.4/`](../verification/phase0/gnome/gnome-50.4/); the other runs use the same file names.

- **Focus.** Read from three places:
  - GNOME Shell itself: `global.display.focus_window`, through `org.gnome.Shell.Eval`;
  - the game: foot's focus-in/out reports, or the X11 game's `FocusIn`/`FocusOut`;
  - the X server: `GetInputFocus` and `_NET_ACTIVE_WINDOW`.
- **Stacking.** Mutter's window-actor order (`global.get_window_actors()`, bottom to top). It includes Wayland and X11 windows alike.
- **Clicks.** Injected through Mutter's own virtual pointer (`Clutter.Seat.create_virtual_device`, the API behind Mutter's RemoteDesktop and the on-screen keyboard). Mutter picks the surface under the pointer and applies input regions exactly as it does for hardware. The game logs every press it gets; the overlay logs every X event it gets. `xdotool` was not used: XTEST only reaches X clients, so it could not show a click reaching the Wayland game underneath.
- **Pixels.** Compared with the expected composite: the panel colour (14, 16, 24) at alpha 204, blended over the game pixels from the screenshot taken without the overlay.

### 1. Above a fullscreen game

- [`02-overlay-above-fullscreen-game.png`](../verification/phase0/gnome/gnome-50.4/02-overlay-above-fullscreen-game.png) (I looked at it):
  - foot covers the whole 1920×1080 monitor, and GNOME's top bar is hidden because foot is fullscreen;
  - the dark, translucent, rounded panel with 「この先は危険だ。引き返せ！」 and "It's dangerous ahead. Turn back!" sits on top, and the checkerboard shows through it.
- [`11-windows-after-overlay-map.json`](../verification/phase0/gnome/gnome-50.4/11-windows-after-overlay-map.json): Mutter's stack is `iwr-game` (Wayland, fullscreen, focused) with `iwr-x11-overlay` (X11, `above: true`) on top. The game stays fullscreen.
- The pixel probe in [`results.txt`](../verification/phase0/gnome/gnome-50.4/results.txt) measured (0, 70, 25) for the game alone and (11, 27, 24) with the overlay, against an expected (11, 27, 24). So per-pixel alpha works, and nothing else is drawn on top.
- [`12-overlay-query-click-through.json`](../verification/phase0/gnome/gnome-50.4/12-overlay-query-click-through.json) is the X server's view:
  - depth 32;
  - `_NET_WM_STATE_ABOVE` set;
  - `WM_HINTS.input = false`, and no `WM_TAKE_FOCUS`;
  - the parent is the root, so Mutter did not frame the window;
  - the input shape is `[]`.
- **X11 games.** [`gnome-50.4-x11game/02-…png`](../verification/phase0/gnome/gnome-50.4-x11game/02-overlay-above-fullscreen-game.png) (I looked at it) shows the overlay above a fullscreen X11 window. That window has an orange and green 64-pixel checkerboard. The same result holds on 51.0 and 48.2. This is the case that matters for Wine/Proton visual novels.
- **Negative control: without `_NET_WM_STATE_ABOVE`, the overlay is stacked *below* the fullscreen game, on every version.**
  - [`04-control-no-above-crop.png`](../verification/phase0/gnome/gnome-50.4/04-control-no-above-crop.png) shows only the checkerboard where the panel should be.
  - Mutter's stack confirms it: [`20-control-no-above-windows.json`](../verification/phase0/gnome/gnome-50.4/20-control-no-above-windows.json).
  - ABOVE is what puts the window in Mutter's `META_LAYER_TOP`, above the `NORMAL` layer the fullscreen game is in. `meta_window_get_default_layer` is the same in Mutter 48.3.1, 49.4 and 50.4.

### 2. No focus theft

- **Mutter's focus.** The focus window is `iwr-game` before the overlay maps, after it maps, after a click through it, and after each click on it in interactive mode. The overlay's `has_focus` is always `false`. Evidence:
  - [`10-windows-before-overlay.json`](../verification/phase0/gnome/gnome-50.4/10-windows-before-overlay.json);
  - [`11-windows-after-overlay-map.json`](../verification/phase0/gnome/gnome-50.4/11-windows-after-overlay-map.json);
  - [`13-windows-after-click-through-click.json`](../verification/phase0/gnome/gnome-50.4/13-windows-after-click-through-click.json);
  - [`15-windows-after-interactive-click-1.json`](../verification/phase0/gnome/gnome-50.4/15-windows-after-interactive-click-1.json) and [`-2`](../verification/phase0/gnome/gnome-50.4/15-windows-after-interactive-click-2.json).
- **The game's view.** It never reported a focus-out after the overlay mapped, and the key typed after each click (`x`, then `y`) reached it ([`19-game-events.txt`](../verification/phase0/gnome/gnome-50.4/19-game-events.txt)).
- **The X server's view.** The overlay never received `FocusIn`, and was never the input focus or the active window ([`18-overlay-events-100.jsonl`](../verification/phase0/gnome/gnome-50.4/18-overlay-events-100.jsonl), [`16-overlay-query-after-interactive-click-1.json`](../verification/phase0/gnome/gnome-50.4/16-overlay-query-after-interactive-click-1.json)).
- **Negative control: with `WM_HINTS.input = True` and the NORMAL window type, clicking the overlay moves focus away from the game, on every version.** The overlay's log shows `focus-in` ([`21-control-input-hint-true-windows.json`](../verification/phase0/gnome/gnome-50.4/21-control-input-hint-true-windows.json), [`22-control-input-hint-true-events.jsonl`](../verification/phase0/gnome/gnome-50.4/22-control-input-hint-true-events.jsonl)). `input = False` without `WM_TAKE_FOCUS` is what prevents this.
- **No notification.** Mutter marks the overlay, which it refused to focus, `_NET_WM_STATE_DEMANDS_ATTENTION`. Without `SKIP_TASKBAR`, GNOME Shell would show a "“…” is ready" notification for that. With it, the shell ignores the hint (`windowAttentionHandler.js`), and the message tray had the same sources before and after the overlay mapped (the "no GNOME notification" check in `results.txt`).

### 3. Click-through

At 100 % the click at the panel's centre (logical 960, 922) reached the game at the expected cell, col 161 / row 71. The overlay logged no button event, and a control click elsewhere also reached the game ([`19-game-events.txt`](../verification/phase0/gnome/gnome-50.4/19-game-events.txt), [`18-overlay-events-100.jsonl`](../verification/phase0/gnome/gnome-50.4/18-overlay-events-100.jsonl)). The same check passes at 125 % and 150 % on every version: see the `[1.25]` and `[1.50] click-through` lines in each `results.txt`.

### 4. Switching between click-through and interactive

With the default `remap` strategy, every run passes two full cycles on every version. In each cycle:

- in interactive mode, the input region is `[[0,0,W,H]]` and ABOVE is kept;
- the overlay gets the click and the game does not;
- focus and keys stay with the game;
- back in click-through mode, the game gets the click.

Changing only the input shape of the mapped window (`IWR_TOGGLE_STRATEGY=shape`) is not reliable. [`toggle-reliability.sh`](../../spikes/x11-overlay/scripts/toggle-reliability.sh) ran 10 cycles per strategy over the fullscreen Wayland game:

| | `shape`: cycles fully correct | `remap`: cycles fully correct | Data |
|---|---|---|---|
| GNOME 51.0 | 1/10 | **10/10** | [csv](../verification/phase0/gnome/toggle-reliability-gnome-51.0.csv) |
| GNOME 50.4 | 2/10 | **10/10** | [csv](../verification/phase0/gnome/toggle-reliability-gnome-50.4.csv) |
| GNOME 49.4 | 1/10 | **10/10** | [csv](../verification/phase0/gnome/toggle-reliability-gnome-49.csv) |
| GNOME 48.2 | 1/10 | **10/10** | [csv](../verification/phase0/gnome/toggle-reliability-gnome-48.csv) |

In every `shape` failure the interactive switch is the part that fails. Switching back to click-through always worked, 40 of 40 times.

What the failure looks like:

- The X server holds the new rectangle (`x11-overlay query`), and even a fresh Clutter pick (`global.stage.get_actor_at_pos`) returns the overlay's surface at that point.
- Yet the click goes to the game, and the overlay gets neither `EnterNotify` nor `ButtonPress`.
- Moving the pointer away and back does not help, nor does damaging the window again or waiting.
- **Over the fullscreen X11 game the same `shape` switch worked in every in-run control** (3/3 on 51.0, 50.4 and 48.2, in `23-control-shape-toggle-events.jsonl`). So the failure is in handing pointer focus from a Wayland surface to an XWayland surface after a runtime input-region change.
- For XWayland windows Mutter applies X input-shape changes only on the window's next Wayland surface commit. The path is `meta_xwayland_surface_sync_actor_state` → `update_regions`, and `check_needs_reshape` skips XWayland windows. I did not trace further where the seat's pointer focus goes wrong.
- A re-mapped window goes through the same path as a first map, which is reliable.

A separate sender bug: an X client that sends a `ClientMessage` and exits at once had **10 of 20** messages dropped. This was `set-mode` without a final round trip; with `XSync` before exiting, 20 of 20 arrived.

### 5. Sharpness at 125 % and 150 %

The virtual monitor's scale was set through `org.gnome.Mutter.DisplayConfig.ApplyMonitorsConfig`, the call GNOME Settings makes. `scale.sh` records what an X11 client sees (e.g. [`scale-1.50.json`](../verification/phase0/gnome/gnome-50.4/scale-1.50.json)):

| | Logical monitor | X root | `UiScalingFactor` (Mutter) | `Xft.dpi` (gsd-xsettings) | Overlay renders at |
|---|---|---|---|---|---|
| 100 % | 1920×1080 | 1920×1080 | 1 | 96 | 1 |
| 125 %, native scaling | 1536×864 | 3072×1728 | 2 | 192 | 2 |
| 150 %, native scaling | 1280×720 | 2560×1440 | 2 | 192 | 2 |
| 125 % / 150 %, **no** native scaling (48/49 only) | 1536×864 / 1280×720 | same as logical | 1 | 96 | 1 |

**XWayland native scaling, by version:**

- **GNOME 50 and 51.** Native scaling is always on. Mutter 50 knows only the experimental features `kms-modifiers` and `autoclose-xwayland`. Mutter 51 moved those two into a separate `org.gnome.mutter.experimental` schema. `scale-monitor-framebuffer` and `xwayland-native-scaling` no longer exist as switches, and their behaviour is always on. At fractional scales, XWayland runs at the next integer scale (2) and X11 clients are told to render at 2 (`Xft.dpi` 192). Mutter then downsamples by 0.625 (125 %) or 0.75 (150 %).
- **GNOME 48 and 49.** Both experimental features are needed. gnome-control-center 48.2 and 49.5 never set them (neither display panel mentions them), so users add them with `gsettings`.

**Method.**

- The panel crop from each screenshot is compared with an *ideal* render: the same panel drawn directly at the monitor scale, which is what a fractional-scale-aware Wayland client would show. The ideal is composited over the same game pixels.
- *Edge energy* is the mean absolute Laplacian over the text area. A ratio of 1 means as crisp as the ideal.
- PSNR is measured against the ideal.

| Run | 100 % | 125 % | 150 % | Zoomed crops (4×; rows: ideal JA, actual JA, ideal EN, actual EN) |
|---|---|---|---|---|
| GNOME 51.0 / 50.4 / 49.4 / 48.2, native | 72.4 dB, 1.000 | 36.5 dB, 1.002 | 36.2 dB, 0.921 | 50.4: [125 %](../verification/phase0/gnome/gnome-50.4/43-zoom4x-rows-idealJA-actualJA-idealEN-actualEN-scale-1.25.png), [150 %](../verification/phase0/gnome/gnome-50.4/53-zoom4x-rows-idealJA-actualJA-idealEN-actualEN-scale-1.50.png); [51.0 150 %](../verification/phase0/gnome/gnome-51.0/53-zoom4x-rows-idealJA-actualJA-idealEN-actualEN-scale-1.50.png) |
| GNOME 49.4 / 48.2, **not native** | 72.4 dB, 1.000 | **29.3 dB, 0.730** | **28.0 dB, 0.638** | [49.4 150 %](../verification/phase0/gnome/gnome-49.4-nonnative/53-zoom4x-rows-idealJA-actualJA-idealEN-actualEN-scale-1.50.png), [48.2 150 %](../verification/phase0/gnome/gnome-48.2-nonnative/53-zoom4x-rows-idealJA-actualJA-idealEN-actualEN-scale-1.50.png) |
| X11 game, native (51.0, 50.4, 48.2) | 56.3 dB, 1.001 | 36.5 dB, 1.002 | 36.2 dB, 0.921 | [50.4 150 %](../verification/phase0/gnome/gnome-50.4-x11game/53-zoom4x-rows-idealJA-actualJA-idealEN-actualEN-scale-1.50.png) |

The numbers are identical across GNOME versions to every printed digit; raw values are in each run's `40-sharpness.csv`. What the images show (I looked at each one linked):

- **100 %.** The overlay matches the ideal to within rounding.
- **Native scaling, 125 %.** The actual rows of the zoomed crops cannot be told from the ideal rows.
- **Native scaling, 150 %.** Glyph edges are a little softer (edge ratio 0.92) but still crisp. This is the same quality as any X11 app on GNOME, or any Wayland app that doesn't support fractional scaling. **Acceptable.**
- **No native scaling (48/49).** The actual rows are visibly blurred: strokes and outlines are smeared because Mutter upscales a 1× buffer by 1.25 or 1.5. **Not acceptable for small text.**
  - An X11 client cannot fix this, because XWayland runs at 1×.
  - The app should detect this case and suggest enabling native scaling, or the Shell-extension fallback. The case: a fractional monitor scale (from DisplayConfig) while `xwayland-native-scaling` is missing from `org.gnome.mutter experimental-features`.
- **The 1-pixel stripe target** at the panel's bottom right stays pure black and white only at 100 %. At fractional scales, no GNOME version maps X11 buffer pixels 1:1 to the screen.
- **The X11-game run's lower 100 % PSNR (56 dB)** comes from compositing over different background colours. Its edge ratio is still 1.001.

## Recommended X11 window recipe for the Phase 2 backend

Every item is backed by a check or a negative control above.

1. **Visual.**
   - Pick a depth-32 `TrueColor` visual from the screen's `allowed_depths` and create a colormap for it.
   - Create the window with depth 32, `border_pixel 0` (required, because the parent's depth differs), `background_pixel 0` and that colormap.
   - Upload **premultiplied** ARGB, as little-endian ZPixmap bytes in B, G, R, A order.
   - Split `PutImage` under the maximum request size (`x11rb::image::Image::put` does this), or use MIT-SHM or Present later.
2. **Managed, not override-redirect.** Mutter must manage the window to put it in the ABOVE layer. Override-redirect was not tested.
3. **Before mapping, set:**
   - `_NET_WM_WINDOW_TYPE = _NET_WM_WINDOW_TYPE_UTILITY`.
   - `_NET_WM_STATE = ABOVE, STICKY, SKIP_TASKBAR, SKIP_PAGER`. ABOVE is what keeps it above fullscreen windows. SKIP_TASKBAR stops GNOME's "is ready" notification.
   - `WM_HINTS` with flags `InputHint|StateHint`, `input = False` and `initial_state = NormalState`.
   - `WM_PROTOCOLS = WM_DELETE_WINDOW` only. Never `WM_TAKE_FOCUS`.
   - `_NET_WM_USER_TIME = 0`.
   - `_MOTIF_WM_HINTS = {flags: DECORATIONS, decorations: 0}`, so Mutter does not frame the window.
   - `WM_NORMAL_HINTS` with `USPosition|PPosition` and min size = max size, so Mutter keeps the exact position.
   - `_NET_WM_DESKTOP = 0xFFFFFFFF`.
   - `WM_CLASS` and `_NET_WM_NAME`.
   - The XShape **input** region: `ShapeRectangles(SET, Input, [])` for click-through, or `[panel rect]` for interactive.
4. **Switching modes at run time: withdraw and re-map.**
   1. `UnmapWindow`.
   2. Wait until `WM_STATE` is Withdrawn or deleted; Mutter deletes `_NET_WM_STATE` and `_NET_WM_DESKTOP` before that. Across 28 re-maps this took 0–5 ms.
   3. Set `_NET_WM_STATE`, `_NET_WM_DESKTOP`, `_NET_WM_USER_TIME = 0` and the new input shape again.
   4. `MapWindow`, and repaint on `Expose`.

   Without step 2, Mutter wipes the freshly set `_NET_WM_STATE`. The window then comes back without ABOVE, below the game; this was observed.

   An alternative that avoids the unmap, not tested: keep a second, interactive-only window mapped just during Arrange mode.
5. **Scale.**
   - Render at `Xft.dpi / 96` from `RESOURCE_MANAGER`. Watch `PropertyNotify` on it and RandR screen changes; the spike reads it only at start.
   - Position the window in X root pixels, which are logical pixels × `UiScalingFactor`.
   - If `Xft.dpi` is missing (no gsd-xsettings), read `org.gnome.Mutter.X11.UiScalingFactor` from the session bus. Mutter 48–51 have it whenever XWayland is up.
   - Fractional scales still render at 2. The input region and positions use the same X pixels.
6. **Round-trip IPC.** An X11 client that sends events must round-trip (`XSync`) before it exits.
7. **No keyboard focus, ever.** All hotkeys must come from elsewhere: the GlobalShortcuts portal on GNOME 48+, or the CLI verbs.

## Isolation

The coordinator required that nested and headless compositors never touch the real login session or the real buses.

**What the harness does:**

- **Private buses.** It runs its own session bus and its own, empty "system" bus, both from [`bus.conf`](../../scripts/gnome/bus.conf). The stock `session.conf` can't be used: it includes the NixOS `/etc/dbus-1/session.conf`, whose policy rejects every reply on a private bus.
- **No bus activation.** Nothing is started on demand from either bus.
- **No login session.** `XDG_SESSION_ID`, `XDG_SEAT` and `XDG_VTNR` are unset. An `LD_PRELOAD` shim makes `sd_pid_get_user_unit()` report "not systemd-managed" inside the compositor.
- **No locking or blanking.** Screen lock, the lock screen and idle blanking are off in the scratch settings.
- **Scratch state.** Scratch `XDG_*` directories and `HOME`, and `GSETTINGS_BACKEND=keyfile`.
- **No logind calls.** No `loginctl` and no logind method was ever called.

**Audit.** [`scripts/gnome/audit.sh`](../../scripts/gnome/audit.sh) runs on every start, and the harness refuses to hand out a session that fails it.

- For every session process it resolves each connected Unix socket to its listening path.
- Anything outside the session's runtime directory, other than the session's own X sockets, fails the audit. So does any process naming a login session.
- All nine final runs pass, each listing eight processes: both buses, bwrap, gnome-shell, XWayland, the frames client, gsd-xsettings and the start script. See `00-isolation-audit.txt` in each run, e.g. [GNOME 50.4](../verification/phase0/gnome/gnome-50.4/00-isolation-audit.txt).

**Two problems found and fixed during the spike:**

- **Bus activation reached the real system bus.** An early version allowed bus activation and exported the private bus addresses only *after* starting the daemons. The session bus then started xdg-desktop-portal, the permission store and the document portal from the dev shell's `XDG_DATA_DIRS`. Those helpers opened the real system bus (through the sandbox's proxy), and the document portal mounted a FUSE file system. The session was stopped, the mount went with it, and the harness was fixed: the bus addresses are now exported before any daemon starts, and `bus.conf` has no service directories.
- **The first audit skipped processes.** It used `tr | grep -q` under `pipefail` (see harness notes), which made it skip processes with large environments at random. Every audit in the final evidence comes from the fixed script.

## Harness notes

What headless GNOME needed in this sandbox. Each item is in [`scripts/gnome/session.sh`](../../scripts/gnome/session.sh) with a comment.

- **Command line.** `gnome-shell --wayland --headless --unsafe-mode --virtual-monitor 1920x1080 --wayland-display wayland-iwr`. `--unsafe-mode` is a hidden Mutter option, not listed in `--help`. It turns on `org.gnome.Shell.Eval` and lets any caller use `org.gnome.Shell.Screenshot`. GNOME 48–51 all accept it.
- **Private `/tmp` through bwrap.** `/tmp/.X11-unix` is read-only in the agent sandbox, and Mutter aborts XWayland if it cannot create `X<n>` there. So gnome-shell runs under `bwrap --dev-bind / / --tmpfs /tmp --perms 1777 --dir /tmp/.X11-unix --bind $XDG_RUNTIME_DIR $XDG_RUNTIME_DIR`. Mutter 48 refused to start XWayland until the directory already existed.
- **Pinning the X display number.** Mutter always takes the lowest free display from `:0` and gives up after 50 lock files. In this sandbox that would take `:0`, the abstract socket that every other process here reaches with `DISPLAY=:0`.
  - The shim [`xwayland-display.c`](../../scripts/gnome/xwayland-display.c) calls libmutter's exported `meta_xwayland_override_display_number(N)`, the same call Mutter's own tests use. XWayland then gets `:N`, and `:N+1` for Mutter's private connection.
  - Clients outside bwrap reach it through the abstract socket.
  - The shim is built without `-ldl`, so it also loads into builds against older glibc.
- **The systemd unit check.** GNOME 49.4 (libsystemd 258.7) aborted X11 setup with "Error fetching own systemd unit: No such file or directory" in the sandbox's transient scope.
  - Mutter then never initialised its X11 display: XWayland ran, but no X11 window was managed or composited, and the overlay was invisible.
  - The shim's `sd_pid_get_user_unit() → -ENODATA` takes GNOME's documented "not systemd-managed" path. The harness then starts gsd-xsettings itself, as gnome-session would.
  - The shim is used for every version.
- **No input devices.** A headless Mutter has none, so clients never get a `wl_keyboard`; foot reported focus-out until this was fixed. `session.sh` creates a virtual keyboard and pointer at start.
  - The first absolute motion on a new virtual pointer lands at x = 0, and motion is asynchronous. `input.sh` resends the motion until `global.get_pointer()` reaches the target.
- **gsd-xsettings sets `Xft.dpi`**, from Mutter's `org.gnome.Mutter.X11.UiScalingFactor`. Without it, an X11 client sees 96 dpi at every scale.
- **Matching Mesa for older releases.** GNOME 48/49 from older nixpkgs cannot load the host's `/run/opengl-driver` Mesa, which is built against a newer glibc. `IWR_GNOME_MESA` points GBM, EGL and DRI at the Mesa from the same nixpkgs, and drops the dev shell's `LD_LIBRARY_PATH` for the compositor.
- **Failed starts clean up.** A failed `start` now stops what it had started; a leaked dbus-daemon from a failed start was found and fixed. It also fails fast if the compositor exits.
- **Shell gotchas:**
  - `tr | grep -q` under `pipefail` fails at random, because grep exits early and tr gets SIGPIPE.
  - A process substitution resets `$!`.
  - A background job in a non-interactive shell reads `/dev/null` unless stdin is redirected.
  - Never `pkill -f` a pattern that also appears in your own command line.

## Evidence index

All of it is under [`docs/verification/phase0/gnome/`](../verification/phase0/gnome/):

- [`matrix-summary.txt`](../verification/phase0/gnome/matrix-summary.txt) and [`matrix-inputs.txt`](../verification/phase0/gnome/matrix-inputs.txt).
- One directory per run: `gnome-51.0`, `gnome-51.0-x11game`, `gnome-50.4`, `gnome-50.4-x11game`, `gnome-49.4-native`, `gnome-49.4-nonnative`, `gnome-48.2-native`, `gnome-48.2-nonnative` and `gnome-48.2-native-x11game`. Each contains:
  - `results.txt`, with every check;
  - `00-versions.txt` and `00-isolation-audit.txt`;
  - screenshots `01`–`04`, `32`, `42` and `52`;
  - zoomed and panel crops `33`–`35`, `43`–`45` and `53`–`55`;
  - Mutter window state in `*windows*.json`;
  - X state in `*overlay-query*.json`;
  - event logs `18-`, `19-`, `22-`, `23-`, `36-`, `46-` and `56-`;
  - `40-sharpness.csv`;
  - `99-gnome-shell.log`.
- `toggle-reliability-gnome-{51.0,50.4,49,48}.csv`.
