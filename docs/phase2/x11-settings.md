# X11: the settings sheet takes the keyboard; clipboard, cursors, per-monitor DPI, window readback

Phase 2, ROADMAP "Normal window for settings; DPI via RandR/Xft". It follows
[`x11-overlay.md`](x11-overlay.md) (the X11 backend, ADR 0001). The code is in
the vendored `third_party/iced_layershell/src/x11/` (patch 0004), with
`crates/app` (cursor zones, widget ids for tests, the X11 GPU probe) and
`crates/capture` (the same DPI rules for capture geometry).

## What changed

- **Keyboard on demand.** A layer surface with `KeyboardInteractivity::OnDemand`
  (the settings sheet and the setup sheet) is an X window with `WM_HINTS`
  input = True. It is override-redirect where the overlay is (Openbox and other
  plain window managers), and managed on Mutter. Mapping never takes the
  focus: `_NET_WM_USER_TIME` is 0, as for the overlay. A click in it calls
  `SetInputFocus` and remembers who had the focus (`_NET_ACTIVE_WINDOW` and the
  input focus). When it closes while it still has the focus, the focus goes
  back through a `_NET_ACTIVE_WINDOW` request (source 2, a pager), or through
  `SetInputFocus` when no window manager runs. On Mutter the click focuses the
  managed sheet by itself, and Mutter gives the focus back to the game when
  the sheet closes. This matches layer-shell's on-demand semantics.
- **Keys type text.** X keysyms for printable characters became
  `Key::Character` with their text: Latin-1, the keypad and Unicode keysyms.
  Before, the xkb table left them `Unidentified`, so text inputs got no text.
  `ModifiersChanged` is now sent when the modifiers change. iced's text input
  reads Ctrl+C, Ctrl+V and Ctrl+A from that event, not from the key event.
- **Clipboard.** iced's clipboard actions (read and write, CLIPBOARD and
  PRIMARY) go through `window_clipboard`'s X11 backend on its own connection,
  as on the layer-shell path (`LayerShellClipboard::connect_handle`).
- **Cursor shapes.** iced's `mouse::Interaction` sets the window's cursor:
  Xcursor theme names first, then the core cursor font (`x11/cursor.rs`).
  The overlay had no shapes on any backend. It now lays transparent
  `mouse_area` zones over what the pointer acts on (`cursor_zones` in
  `overlay.rs`):
  - a hand over the grip and the close mark while reading;
  - grab or grabbing over the panel in Arrange;
  - diagonal resize arrows over its corners.
- **DPI per monitor** (`x11/dpi.rs`, also compiled into iwr-capture):
  - When `Xft.dpi` is set, it gives the scale of every monitor (the
    desktop's chosen scale, followed at runtime).
  - Without it, each RandR 1.5 monitor gets its own DPI from its pixel and
    millimetre width, rounded to a quarter, never below 1. A monitor
    narrower than 100 mm, or one whose DPI falls outside 48–480, gets scale 1.
  - Logical rects: the origin is the pixel origin divided by the smallest
    scale; the size is the pixels divided by the monitor's own scale.
  - Each window lays out in its output's logical pixels at that output's
    scale. A window that moves to another output is rescaled.
- **Readback.** On every ConfigureNotify the backend asks X where the window
  really is and compares that with where it asked for it ("x11 window moved by
  the window manager"). A window the window manager moved or resized is
  adopted. When a managed window covering a whole output is moved (Mutter
  keeping it below the top bar), that output is cut to where the window was
  allowed. `IWR_X11_WORKAREA=0` turns off the work-area cut, to test this.
- **The GPU probe on X11.** When detection picks X11, `gpu.rs` probes a hidden
  1×1 depth-32 X window (never mapped) instead of a Wayland surface
  (`probe_target: "x11"` in the report). The probe is unit-tested
  (`the_probe_asks_the_windowing_system_the_overlay_uses`,
  `the_probe_window_takes_the_argb_visual`). No NVIDIA GPU was reachable for a
  live run; only Mesa on Xvfb ran it.

## How it was tested

```sh
nix develop -c scripts/e2e/x11-settings.sh 270 <out>                         # Openbox + picom
nix develop .#gnome -c scripts/e2e/x11-settings-gnome.sh 272 <out> foot      # GNOME 50.4, Wayland game
nix develop .#gnome -c scripts/e2e/x11-settings-gnome.sh 272 <out> stimulus  # GNOME 50.4, X11 game
IWR_X11_WORKAREA=0 nix develop .#gnome -c scripts/e2e/x11-settings-gnome.sh 272 <out>
nix develop -c scripts/e2e/x11-monitors.sh 271 <out>                         # two RandR monitors
```

- Keys and clicks come from xdotool (XTest) on Xvfb, and from Mutter's virtual
  devices on GNOME. `scripts/gnome/input.sh` gained `scroll` and `type`.
- The clipboard's other side is `xclip` (`$IWR_XCLIP`).
- The cursor on screen is read through XFixes: `iwr-x11-probe` now reports
  `cursor` with a pixel checksum, and `IWR_X11_PROBE_CURSOR=FILE` saves its
  image.
- `ctl status` now reports the settings text fields' on-screen rects
  (`settings_fields`, via iced's selector), the API-key length
  (`api_key_chars`, never the key) and the model field's text
  (`model_entry`).
- Each run's `loadavg.txt` records the load (71–84 on the shared machine).

Settings has no glossary text entry: the glossary is a pick list. The second
typed field is the model id.

## Results

All checks passed in each run (`results.json` next to the images).

### Openbox + picom ([`openbox/`](../verification/phase2/x11-settings/openbox/), 27 checks)

- [`01-settings-open.png`](../verification/phase2/x11-settings/openbox/01-settings-open.png):
  `ctl settings` opened the sheet on the right, above the fullscreen game and
  the subtitle.
  - The X server reports the sheet as override-redirect, viewable,
    `WM_HINTS` input = True, and top of the stacking order.
  - The focus and `_NET_ACTIVE_WINDOW` stayed on the game, which logged no
    focus loss.
- [`02-typed-and-pasted.png`](../verification/phase2/x11-settings/openbox/02-typed-and-pasted.png):
  the sheet scrolled to Translation (wheel: no focus change), then a click in
  the API-key field (the X focus moved to the sheet).
  - The masked key holds 31 characters: 16 typed, then 15 pasted with Ctrl+V
    from an xclip owner.
  - The model field reads `my-org/model-1-pasted` (typed, then pasted).
  - The game counted no keys ("keys: 0").
  - Ctrl+A Ctrl+C in the model field put its text on the CLIPBOARD, read back
    with xclip (`copied.txt`).
- [`03-closed-game-has-keys.png`](../verification/phase2/x11-settings/openbox/03-closed-game-has-keys.png):
  - Escape, typed into the sheet, closed it.
  - The focus and the active window went back to the game: "x11 focus handed
    back (activate)" in `focus-back.txt`, and the game logged
    `focused: true`.
  - Two keys typed next reached the game ("keys: 2").
- [`04-cursors-game-text-grip-handle.png`](../verification/phase2/x11-settings/openbox/04-cursors-game-text-grip-handle.png),
  the cursor as XFixes reads it, left to right:
  - an arrow over the game;
  - an I-beam over the text field;
  - a hand over the grip (Reading);
  - a diagonal resize arrow over the panel's corner handle (Arrange).
  - The four checksums differ (`cursors.txt`).

### GNOME 50.4 with a Wayland game ([`gnome-foot/`](../verification/phase2/x11-settings/gnome-foot/), 18 checks)

- [`05-gnome-settings-open.png`](../verification/phase2/x11-settings/gnome-foot/05-gnome-settings-open.png):
  the sheet is a managed X window that Mutter stacks above the fullscreen foot
  game. Mutter's focus stayed on the game.
  - `sheet-geometry.txt`: the X geometry `[1400,32,520,1048]` equals the app's `settings_rect` (a check from the work-area-off run on): the
    sheet's own work-area placement, below the top bar.
- [`06-gnome-typed-and-pasted.png`](../verification/phase2/x11-settings/gnome-foot/06-gnome-typed-and-pasted.png):
  a click gave the sheet Mutter's focus.
  - The 16 typed and 15 pasted characters reached the API-key field, and
    `my-org/model-1` reached the model field.
  - The game got none of the keys.
  - The selected model text was copied with Ctrl+A Ctrl+C.
- [`07-gnome-closed-game-has-keys.png`](../verification/phase2/x11-settings/gnome-foot/07-gnome-closed-game-has-keys.png):
  Escape closed the sheet, Mutter's focus went back to `iwr-game`, and the
  next keys reached it.

### GNOME 50.4 with an X11 game ([`gnome-stimulus/`](../verification/phase2/x11-settings/gnome-stimulus/), 18 checks)

Every check from the Wayland-game run also passed with iwr-stimulus as an X11
client.
[`07-gnome-closed-game-has-keys.png`](../verification/phase2/x11-settings/gnome-stimulus/07-gnome-closed-game-has-keys.png)
shows the game after Settings closed: it counted the two keys typed next
("keys: 2"). This run kept only that screenshot; the earlier steps match the
Wayland-game run. On Mutter the click focus and the focus hand-back are Mutter's own:
`focus.txt` shows "focus taken on click … from=None", and the sheet already
had the focus when the backend asked for it.

### GNOME with the work area off ([`gnome-workarea0/`](../verification/phase2/x11-settings/gnome-workarea0/), 20 checks)

- With `IWR_X11_WORKAREA=0` the backend placed the full-output overlay at
  (0,0 1920x1080), over the top bar.
- Mutter moved it to y 32. The backend logged "x11 window moved by the window
  manager wanted=(0, 0, 1920, 1080) real=(0, 32, 1920, 1080)", and its
  outputs became (0,32 1920x1048), the same rect the work area gives
  (`backend.log`).
- The settings sheet then opened where Mutter keeps it, and the app's rect
  matches X's.
- The keyboard checks passed as above.

### Two monitors, two scales ([`monitors/`](../verification/phase2/x11-settings/monitors/), 14 checks)

The test layout, in `monitors.txt`: Xvfb 3200x1080 cut into two RandR
monitors:

| Monitor | Pixels | Width | DPI | Scale | Logical rect |
|---|---|---|---|---|---|
| left | 1280x800 | 338 mm | 96 | 1 | (0,0 1280x800) |
| right | 1920x1080 | 339 mm | 144 | 1.5 | (1280,0 1280x720) |

`ctl status` and the backend's log report exactly these two outputs.

- [`08-left-monitor-scale-1.png`](../verification/phase2/x11-settings/monitors/08-left-monitor-scale-1.png),
  the windowed game on the left:
  - The X11 capture geometry (`iwr-capture-probe geometry`) is its root rect.
  - After `ctl game-rect` with that geometry, the overlay's window covers
    exactly (0,0 1280x800), and the subtitle draws at scale 1.
- [`09-right-monitor-scale-1.5.png`](../verification/phase2/x11-settings/monitors/09-right-monitor-scale-1.5.png),
  the game moved to root px (1581,170 960x540):
  - The capture geometry is logical (1481,113 640x360) = 1280 + (px − 1280)/1.5, px/1.5.
  - The overlay moved to the right monitor: its window covers exactly
    (1280,0 1920x1080), opened at `scale=1.5`.
  - The subtitle's text is 1.5 times as large in pixels.
- [`10-copy-on-the-other-monitor.png`](../verification/phase2/x11-settings/monitors/10-copy-on-the-other-monitor.png):
  with an area over the game, `ctl display copy` put the copy panel on the
  left monitor at scale 1. No pipeline runs in this test, so the panel
  waits for a capture. `ctl display subtitle` brought it back to the right.
- Setting `Xft.dpi: 192` while running made both monitors scale 2, and the
  app's outputs halved (`backend-outputs-xft192.txt`).

The unit test
`without_xft_dpi_each_monitor_has_its_own_randr_dpi` (iwr-capture) checks the
same layout's logical rects and window mapping.

### The GPU probe on X11

`IWR_GPU_PROBE=always iwannaread probe` on Xvfb (Mesa, no Wayland display)
reports `probe_target: "x11"`
([`gpu-probe-x11-xvfb.json`](../verification/phase2/x11-settings/gpu-probe-x11-xvfb.json)).
This shows only that the X11 path runs. The case it exists for, NVIDIA's
alpha modes, was not run.

## Regression and gates

- These pass after the change, logged with the load in
  [`regressions-1.txt`](../verification/phase2/x11-settings/regressions-1.txt) and
  [`regressions-2.txt`](../verification/phase2/x11-settings/regressions-2.txt):
  - `x11-overlay.sh`, `x11-run.sh` (27 checks), `x11-gnome.sh foot` (47 checks);
  - `shell.sh` on sway;
  - `area.sh` on sway with one and with two outputs.
- The first chain's x11-overlay, shell and area runs stopped at setup:
  `iwr-hdmi-sim` and `iwr-wl-input` had not been built. They passed after
  `cargo build --workspace`.
- Gates ([`gates.txt`](../verification/phase2/x11-settings/gates.txt)):
  - `cargo fmt --check`, clippy `-D warnings` and `cargo deny check` pass.
  - `cargo test --workspace` with the models passes: 70 test binaries, no
    failures.
  - The Windows check passes (`nix develop .#windows -c cargo check --workspace --all-targets --target x86_64-pc-windows-gnu`).
    Its warnings are the vendored iced_winit's existing ones.
- Everything new that is Linux-only is gated: the app's `x11rb` is a Linux
  target dependency, the probe's X11 code is behind
  `#[cfg(target_os = "linux")]`, and the backend is in the Linux-only module.

## Not done

- `Xft.dpi` wins over RandR. The brief asked for RandR first with `Xft.dpi` as
  the fallback. GNOME, KDE and Xfce set `Xft.dpi` to the scale the user chose,
  and RandR-first would override that choice with a computed one. RandR DPI
  applies only when no `Xft.dpi` is set. Reverting it is one line in
  `dpi::monitor_scale`.
- The focus hand-back through `_NET_ACTIVE_WINDOW` was seen on Openbox only.
  Mutter handles the focus itself. No window manager without EWMH was tried.
- No live NVIDIA run of the X11 GPU probe: no NVIDIA GPU was reachable.
- IME and compose sequences: keysyms map one to one. There is no XIM or IBus
  input.
- The sheet is a full-height side sheet; on Openbox it is override-redirect,
  so the user cannot move it with the window manager.
