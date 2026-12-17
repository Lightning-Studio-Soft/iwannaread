# Spike S4: do sandboxed (Flatpak) builds keep the overlay and capture?

**Question.** Flatpak ≥ 1.15 puts each app's Wayland connection behind `wp_security_context_v1`, and compositors may hide privileged protocols from such clients. Does a Flatpak build of iwannaread still get a layer-shell overlay and a capture path?

**Pass criterion** (`ROADMAP.md`, Phase 0, S4): Flatpak gets layer-shell and portal capture on KDE, COSMIC, Hyprland and GNOME. The design report's fallback for S4 is "native packages first on the affected compositors; xdg-toplevel fallback".

Run on 2026-10-08, entirely in nested or headless compositors started by `scripts/nested/session.sh`. No window was opened on the live desktop.

## Verdict

**S4 fails as stated. We adopt the planned fallback, and the evidence supports it.**

| | KDE (KWin 6.7.5) | COSMIC (cosmic-comp 1.9.0) | sway 1.12 | niri 26.04 | GNOME (Mutter 50.4) | Hyprland 0.56.2 |
|---|---|---|---|---|---|---|
| Flatpak uses `wp_security_context_v1` | yes | yes | yes | yes | no: Mutter does not offer it | untested |
| Layer-shell in Flatpak | **yes** | **no (hidden)** | **no (hidden)** | **no (hidden)** | no, and not natively either | untested |
| Compositor-native capture in Flatpak | none; KWin offers none to any client | **no (hidden)** | **no (hidden)** | **no (hidden)** | none to any client | untested |
| Portal capture in Flatpak | not tested | not tested | **yes**, with xdg-desktop-portal-wlr | not tested | not tested | not tested |

- **Overlay.** Only KWin lets a Flatpak client create a layer-shell surface. COSMIC, sway and niri remove `zwlr_layer_shell_v1` from the registry of every client that comes through Flatpak's security-context socket. A Flatpak build therefore cannot draw the overlay on three of the four layer-shell compositors we could test. In every case the same client could still map an `xdg_toplevel` window.
- **Capture.** COSMIC, sway and niri also hide `ext_image_copy_capture_manager_v1`, `zwlr_screencopy_manager_v1` and the foreign-toplevel lists from Flatpak clients. Inside Flatpak the ScreenCast portal is therefore the only capture path, and that path works from inside the sandbox. On nested sway the sandboxed client got frames of the real screen, and xdg-desktop-portal identified it as `org.flatpak app 'dev.iwannaread.FlatpakProbe'`. A new sandbox instance could reuse the restore token. The portal was not tested against the KDE, COSMIC or GNOME backends.
- **Decision.**
  - Ship native packages first for layer-shell desktops.
  - Make the Flatpak a supported but degraded build: layer-shell where offered (KDE), an `xdg_toplevel` window elsewhere, and portal-only capture.
  - [Recommended fallbacks](#recommended-fallbacks) has the details.

## Matrix

Each cell comes from the probe's own log (`watch:` and `surface.` lines) and a screenshot pixel probe. The probe colours its surface magenta (`#FF00FF`) natively and cyan (`#00FFFF`) in the Flatpak, and prints its mode, surface kind and visible globals on it. The *raw socket* column is a Flatpak given the compositor's own socket instead of the security-context one; see [fallbacks](#recommended-fallbacks).

| Compositor | Build | Globals | Layer-shell visible | Overlay shown | `ext_image_copy_capture_manager_v1` | `ext_foreign_toplevel_list_v1` | `zwlr_screencopy_manager_v1` | Capture from the probe | Evidence |
|---|---|---|---|---|---|---|---|---|---|
| sway 1.12 | native | 57 | yes | **layer-shell overlay**, 218,910 px | yes | yes | yes | output 1280×800 and the foot toplevel captured | [log](../verification/phase0/flatpak/sway-native.log), [png](../verification/phase0/flatpak/sway-native.png) |
| | Flatpak | 37 | **no** | **xdg_toplevel fallback**, tiled into the right half, 138,171 px | **no** | **no** | **no** | unavailable | [log](../verification/phase0/flatpak/sway-flatpak.log), [png](../verification/phase0/flatpak/sway-flatpak.png) |
| | Flatpak, raw socket | 57 | yes | layer-shell overlay, 216,822 px | yes | yes | yes | output captured; 216,822 cyan px in the frame | [log](../verification/phase0/flatpak/sway-flatpak-rawsocket.log), [png](../verification/phase0/flatpak/sway-flatpak-rawsocket.png) |
| KWin 6.7.5 | native | 61 | yes | **layer-shell overlay**, 218,388 px | no | no | no | none offered | [log](../verification/phase0/flatpak/kwin-native.log), [png](../verification/phase0/flatpak/kwin-native.png) |
| | Flatpak | 60 | **yes** | **layer-shell overlay**, 217,902 px | no | no | no | none offered | [log](../verification/phase0/flatpak/kwin-flatpak.log), [png](../verification/phase0/flatpak/kwin-flatpak.png) |
| | Flatpak, raw socket | 61 | yes | layer-shell overlay, 216,300 px | no | no | no | none offered | [log](../verification/phase0/flatpak/kwin-flatpak-rawsocket.log), [png](../verification/phase0/flatpak/kwin-flatpak-rawsocket.png) |
| niri 26.04 | native | 42 | yes | **layer-shell overlay**, 218,730 px | no (niri has none) | yes | yes | not exercised (the probe drives only ext-image-copy-capture) | [log](../verification/phase0/flatpak/niri-native.log), [png](../verification/phase0/flatpak/niri-native.png) |
| | Flatpak | 29 | **no** | **xdg_toplevel fallback**, in a column, configured 960×768, 219,297 px | no | **no** | **no** | unavailable | [log](../verification/phase0/flatpak/niri-flatpak.log), [png](../verification/phase0/flatpak/niri-flatpak.png) |
| | Flatpak, raw socket | 42 | yes | layer-shell overlay, 216,642 px | no | yes | yes | not exercised | [log](../verification/phase0/flatpak/niri-flatpak-rawsocket.log), [png](../verification/phase0/flatpak/niri-flatpak-rawsocket.png) |
| cosmic-comp 1.9.0 | native | 54 | yes | **layer-shell overlay**, 218,415 px | yes | yes | no | output 1280×800 and the foot toplevel captured | [log](../verification/phase0/flatpak/cosmic-native.log), [png](../verification/phase0/flatpak/cosmic-native.png) |
| | Flatpak | 31 | **no** | **xdg_toplevel fallback**, floating with a server-side title bar, 217,409 px | **no** | **no** | no | unavailable | [log](../verification/phase0/flatpak/cosmic-flatpak.log), [png](../verification/phase0/flatpak/cosmic-flatpak.png) |
| | Flatpak, raw socket | 54 | yes | layer-shell overlay, 216,327 px | yes | yes | no | output and toplevel captured; 216,327 cyan px in the frame | [log](../verification/phase0/flatpak/cosmic-flatpak-rawsocket.log), [png](../verification/phase0/flatpak/cosmic-flatpak-rawsocket.png) |
| Mutter 50.4, headless | native | 40 | no | xdg_toplevel fallback, drawn (log only) | no | no | no | none offered | [log](../verification/phase0/flatpak/gnome-native.log) |
| | Flatpak | 40 | no | xdg_toplevel fallback, drawn (log only) | no | no | no | none offered | [log](../verification/phase0/flatpak/gnome-flatpak.log) |
| Hyprland 0.56.2 | | | | | | | | **untested**: could not be nested | [blocked](../verification/phase0/flatpak/hyprland-blocked.txt) |

"N px" is the count of pixels of exactly the probe's colour in the screenshot. A 960×260 surface less its black text is about 216–219 k. The sway Flatpak fallback window was tiled to 636 px wide, so only part of it shows. Pixel-probe lines: [sway](../verification/phase0/flatpak/sway-pixel-probe.txt), [kwin](../verification/phase0/flatpak/kwin-pixel-probe.txt), [niri](../verification/phase0/flatpak/niri-pixel-probe.txt), [cosmic](../verification/phase0/flatpak/cosmic-pixel-probe.txt).

The probe's own capture also matches the screen. For example, the native sway probe's output frame contains 218,910 magenta pixels, the same count as the screenshot.

### What each compositor hides from Flatpak clients

These are the globals the native probe saw and the Flatpak probe did not, in the same session and seconds apart:

- **sway 1.12** (20 hidden):
  - shell and session control: `zwlr_layer_shell_v1`, `ext_session_lock_manager_v1`, `ext_workspace_manager_v1`;
  - capture and window lists: `ext_image_copy_capture_manager_v1`, `zwlr_screencopy_manager_v1`, `zwlr_export_dmabuf_manager_v1`, `ext_foreign_toplevel_list_v1`, `zwlr_foreign_toplevel_manager_v1`;
  - outputs: `zxdg_output_manager_v1`, `zwlr_output_manager_v1`, `zwlr_output_power_manager_v1`, `zwlr_gamma_control_manager_v1`;
  - input and clipboard: `zwp_virtual_keyboard_manager_v1`, `zwlr_virtual_pointer_manager_v1`, `zwp_input_method_manager_v2`, `zwp_keyboard_shortcuts_inhibit_manager_v1`, `ext_transient_seat_manager_v1`, `zwlr_data_control_manager_v1`, `ext_data_control_manager_v1`;
  - `wp_security_context_manager_v1` itself.

  The two capture-*source* managers stay visible, but they are useless without the copy-capture manager.
- **niri 26.04** (13 hidden): `zwlr_layer_shell_v1`, `zwlr_screencopy_manager_v1`, `ext_foreign_toplevel_list_v1`, `zwlr_foreign_toplevel_manager_v1`, `ext_session_lock_manager_v1`, `ext_workspace_manager_v1`, `zwlr_output_manager_v1`, `zwlr_virtual_pointer_manager_v1`, `zwp_virtual_keyboard_manager_v1`, `zwp_input_method_manager_v2`, both data-control managers, and `wp_security_context_manager_v1`.
- **cosmic-comp 1.9.0** (23 hidden):
  - shell and session control: `zwlr_layer_shell_v1`, `ext_session_lock_manager_v1`, `cosmic_session_lock_layer_manager_v1`, `ext_workspace_manager_v1`, `zcosmic_workspace_manager_v2`;
  - capture and window lists: `ext_image_copy_capture_manager_v1`, `ext_output_image_capture_source_manager_v1`, `ext_foreign_toplevel_image_capture_source_manager_v1`, `zcosmic_workspace_image_capture_source_manager_v1`, `ext_foreign_toplevel_list_v1`, `zcosmic_toplevel_info_v1`, `zcosmic_toplevel_manager_v1`, `zcosmic_overlap_notify_v1`;
  - outputs: `zcosmic_output_manager_v1`, `zwlr_output_manager_v1`, `zwlr_output_power_manager_v1`;
  - input, clipboard and accessibility: `zwp_virtual_keyboard_manager_v1`, `zwp_input_method_manager_v2`, `zcosmic_keyboard_layout_manager_v1`, `cosmic_a11y_manager_v1`, both data-control managers;
  - `wp_security_context_manager_v1` itself.
- **KWin 6.7.5** (1 hidden): only `wp_security_context_manager_v1`. Even natively, KWin offers no ext-image-copy-capture, wlr-screencopy or foreign-toplevel list, and no `zkde_screencast_unstable_v1`, to an ordinary client.
- **Mutter 50.4** (0 hidden): there is no security context, so the Flatpak gets the plain socket and the same 40 globals. Mutter offers neither layer-shell nor any capture protocol, natively or not.

## How we know Flatpak really used the security context

Three independent observations, per compositor:

1. **The launcher's own Wayland requests.** `flatpak run` ran with `WAYLAND_DEBUG=1`, unset inside the sandbox. The trace shows `wp_security_context_manager_v1.create_listener(...)`, then `set_sandbox_engine("org.flatpak")`, `set_app_id("dev.iwannaread.FlatpakProbe")`, `set_instance_id(...)` and `commit()`. Logs: [sway](../verification/phase0/flatpak/sway-flatpak-launcher.log), [kwin](../verification/phase0/flatpak/kwin-flatpak-launcher.log), [niri](../verification/phase0/flatpak/niri-flatpak-launcher.log), [cosmic](../verification/phase0/flatpak/cosmic-flatpak-launcher.log).
2. **Flatpak's own decision**, from `flatpak run -vv`:
   - on sway, KWin, niri and COSMIC it logs `Created Wayland socket with security context: $XDG_RUNTIME_DIR/.flatpak/wl/wayland-XXXX`;
   - on Mutter it logs `Wayland display does not support security_context_manager_v1` and `Using ordinary Wayland socket, without security context`.
3. **What the sandbox mounts.** The sandbox's `/run/flatpak/wayland-*` (symlinked from `/run/user/1000/`) is a bind of the security-context listener `…/.flatpak/wl/wayland-XXXX`. On Mutter it is the compositor's own socket. See the `*-flatpak-sandbox-socket.txt` files: [sway](../verification/phase0/flatpak/sway-flatpak-sandbox-socket.txt), [kwin](../verification/phase0/flatpak/kwin-flatpak-sandbox-socket.txt), [niri](../verification/phase0/flatpak/niri-flatpak-sandbox-socket.txt), [cosmic](../verification/phase0/flatpak/cosmic-flatpak-sandbox-socket.txt), [gnome](../verification/phase0/flatpak/gnome-flatpak-sandbox-socket.txt).

The probe also prints `/.flatpak-info` (`flatpak-version=1.18.4`, `sockets=wayland;`) at the top of every Flatpak log. The raw-socket runs connect to the compositor's own socket, and there every hidden global comes back (57, 61, 42 and 54 globals, the same as native). That shows the filtering is the security context, not something else in the sandbox.

## Portal capture inside the sandbox (stretch goal)

**Setup.** The stack ran on nested sway 1.12 on the session's private bus:
- xdg-desktop-portal 1.22.1;
- xdg-desktop-portal-wlr (xdpw) 0.8.4, configured with `chooser_type=none` and `output_name=HEADLESS-1`, so no dialog is needed;
- PipeWire 1.6.9;
- WirePlumber 0.5.18, with every hardware monitor disabled.

The Flatpak (only `--socket=wayland`, plus a `--filesystem` grant for its output directory) runs `portal-probe`:
1. `CreateSession`;
2. `SelectSources` with `types=MONITOR` and `persist_mode=2`;
3. `Start`;
4. `OpenPipeWireRemote`, then five buffers through the runtime's `gst-launch-1.0 pipewiresrc fd=… path=<node> always-copy=true`, keeping the last.

**Results.**
- **The sandboxed app reaches the portal through Flatpak's D-Bus proxy.** xdg-desktop-portal logs `Adding XdpAppInfo: org.flatpak app 'dev.iwannaread.FlatpakProbe'` ([xdp log](../verification/phase0/flatpak/portal-sway-xdp.log)).
- **Frames arrive inside the sandbox.** The last buffer is 1280×800 and contains exactly 217,731 magenta pixels: the native overlay that was on screen, with the foot clock behind it ([frame](../verification/phase0/flatpak/portal-sway-flatpak-portal-frame.png), [log](../verification/phase0/flatpak/portal-sway-flatpak.log), [pixel probe](../verification/phase0/flatpak/portal-sway-pixel-probe.txt)).
- **A second sandbox instance can use the restore token from the first.**
  - xdg-desktop-portal logs `Replacing 'restore_token' with portal-specific data`, and the session starts and streams ([frame](../verification/phase0/flatpak/portal-sway-flatpak-portal-frame-restored.png), [log](../verification/phase0/flatpak/portal-sway-flatpak-restore.log)).
  - With `chooser_type=none` there is never a dialog, so this shows the token is *accepted*, not that it *suppresses a dialog*.
  - The portal returned the same token string again. The design report's rule to save the fresh token from every `Start` still stands.
- **Stability: 11 runs.** Each run did two Flatpak sessions and the same two steps natively, with the same script run by nix's python3 ([table](../verification/phase0/flatpak/portal-sway-stability.txt)).
  - Good frames: Flatpak 17/22, native 20/22. With the order alternated (runs 7–10): 7/8 each.
  - All 7 missed frames (5 Flatpak, 2 native) look the same: pipewiresrc reports `target not found`, and xdpw exits with status 0 or 1 right after starting the stream. Run 7's xdpw log shows it was disconnected from Wayland at that moment ([excerpt](../verification/phase0/flatpak/portal-sway-xdpw-run7-disconnect.txt)).
  - Separately, xdpw segfaulted 5 times at stream teardown after running `out of buffers`. Those sessions still delivered a frame.
  - Run 7 failed identically for Flatpak and native. We see nothing sandbox-specific, but 22 sessions per side cannot rule out a small effect.
  - This is an xdpw 0.8.4 + sway 1.12 robustness issue, for the Capture spike to track.

**Still needed for the full criterion.** Run the same `portal-probe` against xdg-desktop-portal-kde on KWin, xdg-desktop-portal-cosmic on cosmic-comp, and xdg-desktop-portal-gnome on gnome-shell, in nested sessions:
- the portal and backend on the session's private bus;
- PipeWire and WirePlumber with the hardware monitors disabled;
- `XDG_CURRENT_DESKTOP` set, and a `portals.conf` that picks the backend.

The KDE and COSMIC backends show a picker dialog on the first `Start`, which needs xdotool input in the nested session. The token-restore path is exactly what would avoid that dialog.

## GNOME and Hyprland

- **GNOME.**
  - Headless Mutter 50.4 offers no `wp_security_context_manager_v1`, so a Flatpak sees exactly what a native client sees: 40 globals, no layer-shell and no capture protocol. The overlay plan for GNOME is S1's X11 window through XWayland, and in Flatpak that needs plain `--socket=x11`. `fallback-x11` is meant to expose X11 only when there is no Wayland session; flatpak 1.17+ writes this as `if:x11:!has-wayland`. **Untested here.** We expect GNOME portal capture to behave as it did on sway, but that is also **untested**.
  - Run with `spikes/flatpak-probe/run-gnome.sh` in `nix develop .#gnome`. Mutter runs headless beside a weston harness session (for the private bus and runtime dir), under the same device-hiding `bwrap` as Hyprland. Headless Mutter has no screenshot path without gnome-shell, so the evidence is the logs only.
- **Hyprland: untested.**
  - Hyprland 0.56.2 aborts in `CBackend::create()` under every harness host:
    - sway 1.12 offers `xdg_wm_base` v5, but Aquamarine binds v6;
    - niri on Xvfb offers `zwp_linux_dmabuf_v1` v3, but Aquamarine binds v4;
    - cosmic-comp logs "Wayland backend cannot start: Missing protocols" and "no allocator";
    - KWin aborts the same way.
  - **Hazard.** Under cosmic, Aquamarine also created a DRM/libseat backend and tried to open the real `/dev/dri/card1` and `/dev/input/event*`. The agent sandbox blocked it.
  - `run-probe.sh hyprland` now hides those device nodes with `bwrap` ([details](../verification/phase0/flatpak/hyprland-blocked.txt)).

## Recommended fallbacks

1. **Native packages first** (Nix flake, AUR, `.deb`, AppImage) on the compositors that hide layer-shell: COSMIC, sway, niri, and probably the rest of the wlroots family, which this spike has not verified. KDE users can take either channel.
2. **The Flatpak build degrades rather than fails.** This is part of ROADMAP's "iced_layershell groundwork".
   - When `zwlr_layer_shell_v1` is absent, `layershellev` must return an error instead of panicking. That is now a hard requirement, not a nicety.
   - The surface API must then fall back to an `xdg_toplevel` window. The probe shows the client can still map and draw one on every compositor tested.
   - That window cannot position itself or stay on the overlay layer. Tiling compositors tile it: sway gave it half the output, and niri put it in a column. Focus, click-through and stacking above fullscreen are **not tested**.
   - Present it as a "floating window" mode, and tell the user why.
3. **Capture in Flatpak is portal-only.**
   - Use `ScreenCast` with `persist_mode=2` and save the fresh restore token from every `Start`.
   - Detect the Flatpak (`/.flatpak-info`) or the missing `ext_image_copy_capture_manager_v1`, and skip the ext-image-copy-capture fast path.
   - Window geometry for Follow and Cover (S5) cannot come from `ext_foreign_toplevel_list_v1` or `zcosmic_toplevel_info_v1` in the Flatpak: both are hidden.
4. **Advanced opt-in: give the Flatpak the raw compositor socket.**
   - The user grants it with `flatpak override --user --nosocket=wayland --filesystem=xdg-run/<socket> dev.iwannaread.App`. The app must then set `WAYLAND_DISPLAY` itself, because Flatpak unsets it when the Wayland socket is not granted, even when `--env` is given.
   - `xdg-run/NAME` is exposed at its host path. On a real desktop that is `/run/user/$UID/wayland-N`; in the harness it is `$XDG_RUNTIME_DIR/<socket>`.
   - It restored layer-shell and capture on all four compositors.
   - Drawbacks:
     - It deliberately bypasses the sandbox's Wayland restrictions, including session lock, virtual input and clipboard managers.
     - It depends on the socket name.
     - It would probably draw objections in Flathub review (unverified).
   - Document it; never default to it.
5. **Not explored.**
   - Flatpak's `inherit-wayland-socket` socket, which takes an already-connected `WAYLAND_SOCKET`. It would need an unsandboxed launcher, which a Flathub app does not have.
   - Compositor-side allow-lists for specific app ids. None is known for COSMIC, sway or niri.

## Commands

All from the repo root. The probe is its own Cargo workspace in `spikes/flatpak-probe/`.

```sh
# One-time Flatpak setup (user installation; reversible, see below)
flatpak --user remote-add --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak --user install -y flathub runtime/org.freedesktop.Platform/x86_64/26.08 \
  runtime/org.freedesktop.Sdk/x86_64/26.08 runtime/org.freedesktop.Sdk.Extension.rust-stable/x86_64/26.08

# Native build, inside the dev shell
(cd spikes/flatpak-probe && nix develop ../.. -c cargo build --release)

# Flatpak build: offline cargo from vendored crates, same Cargo.lock
(cd spikes/flatpak-probe && nix develop ../.. -c cargo vendor --locked vendor)
nix shell nixpkgs#flatpak-builder -c env -u WAYLAND_DISPLAY -u DBUS_SESSION_BUS_ADDRESS \
  DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/iwr-no-system-bus XDG_RUNTIME_DIR=/tmp/claude-1000/iwr-rt139 \
  flatpak-builder --user --install --force-clean --state-dir=.cache/flatpak-probe/fb-state \
  .cache/flatpak-probe/build spikes/flatpak-probe/dev.iwannaread.FlatpakProbe.yml

# Matrix: native, Flatpak and Flatpak-with-raw-socket against one nested compositor each
nix develop -c spikes/flatpak-probe/run-probe.sh sway 134
nix develop -c spikes/flatpak-probe/run-probe.sh kwin 132
nix develop -c spikes/flatpak-probe/run-probe.sh niri 133
nix develop -c spikes/flatpak-probe/run-probe.sh cosmic 131
nix develop .#gnome -c spikes/flatpak-probe/run-gnome.sh 138
IWR_HYPR_HOST=cosmic nix develop -c spikes/flatpak-probe/run-probe.sh hyprland 137   # aborts, see above

# Portal capture inside the sandbox (nested sway + xdp + xdpw + PipeWire + WirePlumber)
nix develop -c spikes/flatpak-probe/run-portal.sh 136 [flatpak-first|native-first]

# Revert the Flatpak side
flatpak --user uninstall -y dev.iwannaread.FlatpakProbe
flatpak --user remote-delete flatpakprobe-origin   # added by flatpak-builder --install
flatpak --user uninstall -y org.freedesktop.Sdk.Extension.rust-stable//26.08 org.freedesktop.Sdk//26.08 org.freedesktop.Platform//26.08
flatpak --user remote-delete flathub
```

**Notes on the commands.**
- **Offline build.** The vendored crates go in `spikes/flatpak-probe/vendor/` (gitignored). The manifest builds with `cargo --offline` and `--config source.crates-io.replace-with="vendored-sources"`, with no `--share=network`. flatpak-builder itself downloads one pinned, sha256-checked file: the jeepney 0.9.0 wheel (MIT), used by `portal-probe.py`.
- **Isolation.** Every `flatpak run` used the nested session's env file: its private runtime dir and private session bus (xdg-dbus-proxy runs on it), and a dead system-bus address. With the harness setting `XDG_DATA_HOME` to a scratch dir, Flatpak needs `FLATPAK_USER_DIR=$HOME/.local/share/flatpak` to find the user installation; the scripts set it. Flatpak runs without any system bus.
- **Runtime branch.** The task named 25.08 or 24.08, but Flathub's current freedesktop branch on 2026-10-08 is **26.08** (25.08 is also listed), so we used 26.08.

## Versions

| Component | Version |
|---|---|
| Flatpak (NixOS system) | 1.18.4, built with Wayland security-context support (strings and `libwayland-client` in `.flatpak-wrapped`) |
| flatpak-builder (nixpkgs) | 1.4.10 |
| `org.freedesktop.Platform//26.08` | freedesktop-sdk-26.08.2, commit `92659297…`, 2026-09-28 |
| `org.freedesktop.Sdk//26.08` | freedesktop-sdk-26.08.2, commit `b2da32d6…` |
| `org.freedesktop.Sdk.Extension.rust-stable//26.08` | Rust/cargo 1.98.0, commit `14774ceb…` |
| App `dev.iwannaread.FlatpakProbe` | commit `dd7797f2…`, the same build for every log (`app-commit` in each Flatpak log) |
| Native toolchain | rustc 1.99.0 (nix develop) |
| Probe crates | smithay-client-toolkit 0.21.1 (no default features: no calloop, no xkbcommon), wayland-client 0.31.15 (pure-Rust backend), wayland-protocols 0.32.13, font8x8 0.3.1, png 0.18.1 |
| Compositors | sway 1.12 (headless), KWin 6.7.5, niri 26.04, cosmic-comp 1.9.0 (upstream nixpkgs, not the system's Playtron build), all nested on Xvfb; Mutter 50.4 headless; Hyprland 0.56.2 (did not start) |
| Portal stack | xdg-desktop-portal 1.22.1, xdg-desktop-portal-wlr 0.8.4, PipeWire 1.6.9, WirePlumber 0.5.18; GStreamer from the runtime (Flatpak) and nixpkgs 1.28.7 (native) |

The binaries link what they should ([build-and-linkage.txt](../verification/phase0/flatpak/build-and-linkage.txt)). The native probe links Nix's glibc. The Flatpak probe links `/usr/lib/x86_64-linux-gnu/libc.so.6` from the runtime, and its only permission is `sockets=wayland;`.

## Evidence index

All files are in `docs/verification/phase0/flatpak/`.

| File | Proves |
|---|---|
| `<comp>-native.log`, `<comp>-flatpak.log`, `<comp>-flatpak-rawsocket.log` | full sorted global list, `watch:` summary, surface kind and configure, capture results, and `/.flatpak-info` in Flatpak runs |
| `<comp>-native.png`, `<comp>-flatpak.png`, `<comp>-flatpak-rawsocket.png` | crops around the probe surface (magenta native, cyan Flatpak); the text on the surface names its mode and surface kind |
| `<comp>-pixel-probe.txt` | exact-colour pixel counts and bounding boxes in the full screenshots |
| `<comp>-flatpak-launcher.log` | the launcher's `wp_security_context_v1` requests (`WAYLAND_DEBUG`) |
| `<comp>-flatpak-sandbox-socket.txt` | the sandbox's socket mount and Flatpak's `-vv` decision |
| `<comp>-versions.txt` | compositor and Flatpak versions per run |
| `gnome-*.log`, `gnome-flatpak-sandbox-socket.txt`, `gnome-versions.txt` | Mutter: identical globals; no security context |
| `hyprland-blocked.txt` | why Hyprland could not be tested, and the device-access hazard |
| `portal-sway-*.log`, `portal-sway-*.png`, `portal-sway-pixel-probe.txt` | portal capture from inside the Flatpak and the native control, last run |
| `portal-sway-stability.txt`, `portal-sway-xdpw.log`, `portal-sway-xdpw-run7-disconnect.txt`, `portal-sway-xdp.log`, `portal-sway-versions.txt` | eleven-run stability, xdpw failure modes, app identification |
| `build-and-linkage.txt` | `ldd` of both builds, app permissions, runtime commits |

Full-size screenshots and the probe's own capture PNGs stay in `.cache/flatpak-probe/<comp>/` (gitignored).

## Problems found on the way

- **Nested KWin showed "The screen locker is broken".** At first the harness passed the live `XDG_SESSION_ID`, the session bus and the system bus to nested compositors. KScreenLocker follows logind's `LockedHint`, and the live session was locked, so the nested KWin locked itself; even without `XDG_SESSION_ID`, KScreenLocker found the session by PID over the system bus. The coordinator fixed `session.sh`: a private bus, a dead system bus and no `XDG_SESSION_ID`.
- **The first private-bus version hung every client.** `dbus-daemon --session` with the stock config includes NixOS's `/etc/dbus-1/session.conf`, and Hello got no reply for 25 s. The harness now uses the minimal `scripts/nested/dbus-session.conf`.
- **WirePlumber touched real hardware.** By default a nested WirePlumber enumerates and opens the host's ALSA cards, cameras (V4L2/libcamera) and BlueZ. One early run tried an ALSA PCM ("busy") and enumerated the webcam. `run-portal.sh` disables `monitor.alsa`, `alsa-midi`, `v4l2`, `libcamera`, `bluez` and `bluez-midi`.
- **The first portal buffer was empty.** The first buffer xdpw delivers can be all zero with alpha 0, and pipewiresrc can starve xdpw's two buffers. Hence `always-copy=true`, five buffers, the last one kept, and pixel probes run with `-alpha off`.
- **Two early runs touched the live session.**
  - The first smoke test ran `flatpak run --command=sh org.freedesktop.Platform//26.08` with no Wayland and no window, but against the live session bus. It reached `flatpak-session-helper`, and bwrap then failed on its monitor path.
  - The first sway and KWin matrix runs started their compositors through the old `session.sh`, which still passed the live buses. That is how the KWin lock above appeared.
  - Every run behind the committed evidence used the fixed harness: a private session bus and no system bus.

## Limitations

- **Nested sessions only.** Every result comes from nested or headless compositors with upstream nixpkgs builds. The live Playtron COSMIC build may filter differently.
- **The `xdg_toplevel` fallback is only proven to map and draw.** Focus, click-through (empty input region), stacking over fullscreen windows and placement are not tested.
- **Not every capture protocol was exercised.** The probe drives ext-image-copy-capture only. wlr-screencopy on sway and niri was checked for visibility, not exercised.
- **Portal capture: one backend only.** It was verified only with xdpw on sway, with no picker.
