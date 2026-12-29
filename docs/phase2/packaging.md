# Packaging: Flatpak, Flathub, Nix, AppImage, .deb, AUR

First run on 2026-10-09 on branch `packaging` (from `phase-2` at 447f80b). The Flathub form, the conventional AppImage, the `.deb` and the AUR package were added on 2026-12-02 on branch `lane/packaging` (from `phase-2` at 64b29a47). They were built and tested in throwaway VMs made from the distributions' own cloud images ([Native packages](#native-packages-deb-appimage-aur)); nothing was published. Every run used nested or headless compositors started by the harness, with private buses and scratch Flatpak installations. Nothing ran on the live desktop.

## Verdict

| | Builds | Overlay | `ctl status` | Translates the fake VN | First-run download | Where it works |
|---|---|---|---|---|---|---|
| **Nix package** (`nix build .#iwannaread`, `nix run`) | yes | yes | yes | yes, 4 lines with OPUS-MT, also with the default engine falling back | not needed in the test (seeded); same code as the Flatpak's | Tested on COSMIC. It is the same program the dev-shell e2e suites run on KDE, sway, Hyprland and niri. NixOS; elsewhere it needs nixGL for the GPU. |
| **NixOS module** (`nixosModules.default`) | evaluated by `nix build .#checks.x86_64-linux.nixos-module` | | | | | NixOS |
| **Flatpak** (`com.lightningstudiosoft.iwannaread`, built from source, ONNX Runtime included) | yes | **KDE Plasma only** | yes, from a second sandbox and from the host | yes, on KWin through the ScreenCast portal from inside the sandbox | **yes, 134 MB from Hugging Face inside the sandbox, with progress in the overlay** | KDE Plasma. COSMIC, sway and niri hide layer-shell from sandboxed apps; the app then exits with a message. A documented override restores it. |
| **AppImage** (conventional, built on Ubuntu 22.04) | yes, 59 MB | yes, on X11 (Xfce) with the host's Mesa | yes | yes, 3 lines with OPUS-MT | **yes, 134.2 MB, on a clean Ubuntu 24.04 desktop** | Any x86_64 distribution with **glibc 2.35 or newer** and `libpipewire-0.3.so.0`; FUSE 3, or `APPIMAGE_EXTRACT_AND_RUN=1`. Also run on Arch with headless sway (Wayland). |
| **`.deb`** (built on Ubuntu 22.04) | yes, 21 MB (77 MiB installed) | yes, on X11 (Xfce) | yes | yes, 3 lines | yes | Ubuntu 22.04 and newer, Debian 12 and newer (glibc 2.35). Installed, run and purged on Ubuntu 24.04. |
| **AUR** (`packaging/aur/PKGBUILD`, from source) | yes, makepkg from git in an Arch VM, 29 MB (76 MiB installed); namcap: PKGBUILD clean, package no errors | yes, on headless sway | yes | yes, 3 lines | yes | Arch Linux; installed, run and removed in the VM |
| *Old AppImage* (Nix closure via nix-appimage) | yes, 453 MB | drawn, but **the game behind it is black** | yes | yes | | Not shipped: the bundle finds no GPU driver. Replaced by the conventional build. |

- **For you (NixOS on COSMIC), use the Nix package.** The Flatpak cannot show the overlay on COSMIC without the raw-socket override (below).
- **For the user (Fedora KDE), use the Flatpak.** It was installed and run on a real Fedora 44 KDE Plasma desktop in a VM: menu, first-run download, setup, Claude through OpenRouter with the key in KDE's keyring, global shortcuts, tray, a fake capture card and the phone view through Fedora's firewall, 29/29 checks ([`fedora.md`](fedora.md), which also has the install steps).
- **GNOME: not run here.** Mutter has no layer-shell. In October the X11 backend had not landed, and every package took the exit seen in the `flatpak-sway` run (`no implemented overlay backend here`, status 3). It has landed since: the `.deb` and the AppImage drew the overlay on an X11 Xfce desktop on 2026-12-02. GNOME through XWayland was not tested with any package. The Flatpak has no X11 permission yet, so it still shows the overlay on KDE Plasma only.
- **For Debian, Ubuntu and other non-Nix distributions:** use the `.deb`, or the AppImage. Both run with the host's own GPU drivers.

## Install and run

### Nix (NixOS, or any Linux with Nix)

```sh
nix run .#iwannaread -- run                       # in a checkout of this branch
nix profile install .#iwannaread                  # puts iwannaread, its .desktop file and icon in your profile
# once it is on GitHub's default branch: nix run github:Lightning-Studio-Soft/iwannaread#iwannaread -- run
```

The saved default engine is a local llama.cpp server (Sugoi-14B). Without one, every line falls back to OPUS-MT as soon as the server refuses the connection, which is what a menu launch gets (the `nix-cosmic-default-engine` run). `run --translator opus-mt` uses OPUS-MT directly.

NixOS module:

```nix
{
  inputs.iwannaread.url = "github:Lightning-Studio-Soft/iwannaread";
  outputs = { nixpkgs, iwannaread, ... }: {
    nixosConfigurations.myhost = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        iwannaread.nixosModules.default
        { programs.iwannaread.enable = true; }
        # programs.iwannaread.phoneView.openFirewall = true;   # TCP 47615 for the phone view
      ];
    };
  };
}
```

- The package (`packaging/nix/package.nix`) builds with the dev shell's Rust release (1.99, without `rust-src`), links nixpkgs' ONNX Runtime 1.27.1, and wraps the binary with the libraries wgpu and winit load at run time and with Noto Sans CJK (`IWR_FONT_REGULAR`/`IWR_FONT_BOLD` as defaults; your own values win).
- GPU drivers come from the system: `/run/opengl-driver` on NixOS. On another distribution, run it through nixGL.
- Closure: 1.0 GiB, mostly shared with a NixOS desktop: PipeWire with its plugins (FFmpeg and the like), ICU, and Python and OpenVINO pulled in by nixpkgs' onnxruntime. The package itself is 61 MB.
- `nix build .#checks.x86_64-linux.nixos-module` evaluates the module in a minimal system and asserts that the package is installed and the port opened.

### Flatpak

There is no Flathub release yet. Build and install a bundle:

```sh
nix develop .#flatpak -c scripts/packaging/flatpak.sh deps      # once: SDK, rust-stable, llvm22 and the Flathub linter into .cache/packaging/flatpak-build-user
nix develop .#flatpak -c scripts/packaging/flatpak.sh build     # flatpak-builder → .cache/packaging/repo (about 10 min; 2 min once ONNX Runtime is cached)
nix develop .#flatpak -c scripts/packaging/flatpak.sh bundle    # → .cache/packaging/iwannaread.flatpak (41 MB when first measured; 0.1.0's is 58.7 MB)
flatpak install --user iwannaread.flatpak                       # on the target machine; fetches org.freedesktop.Platform//26.08 from Flathub
flatpak run com.lightningstudiosoft.iwannaread                       # = iwannaread run; the menu entry does the same
```

`scripts/packaging/flatpak.sh install` does the last two steps into the scratch test installation (`.cache/packaging/flatpak-test-user`). The script never touches your own `~/.local/share/flatpak`.

**On COSMIC, sway or niri** the Flatpak needs the compositor's own Wayland socket. This bypasses the sandbox's Wayland filtering, so it is an opt-in, never a default ([S4](../spikes/S4-flatpak-sandbox.md)):

```sh
flatpak override --user --nosocket=wayland --filesystem=xdg-run/wayland-1 \
  --env=IWR_WAYLAND_DISPLAY=wayland-1 com.lightningstudiosoft.iwannaread
```

Flatpak unsets `WAYLAND_DISPLAY` when its own socket is not granted, so the launcher copies `IWR_WAYLAND_DISPLAY` into it. With the override, capture uses ext-image-copy-capture as the native build does.

**Hotkeys and `ctl` from the host**: the control socket is `$XDG_RUNTIME_DIR/app/com.lightningstudiosoft.iwannaread/iwannaread.sock`, shared by every instance of the app and visible from the host. Bind `flatpak run --command=iwannaread com.lightningstudiosoft.iwannaread ctl toggle` in the compositor. The desktop file's actions (Move or Resize, Settings, Quit) do the same.

### `.deb`, AppImage, AUR

0.1.0's are on the [release page](https://github.com/Lightning-Studio-Soft/iwannaread/releases/tag/v0.1.0): the `.deb` is 37.1 MB and the AppImage 86.4 MB, both carrying llama.cpp for Local AI, so they are larger than the sizes measured in the table above. To build them yourself, use an Ubuntu 22.04 VM (glibc 2.35, the oldest baseline the PipeWire bindings build on), then install where you like:

```sh
scripts/vm/distro/run.sh jammy image                 # once: Ubuntu's cloud image, checked against its SHA256SUMS
scripts/packaging/native.sh up && scripts/packaging/native.sh all   # → .cache/packaging/native/{iwannaread_0.1.0_amd64.deb, iwannaread-0.1.0-x86_64.AppImage}
scripts/packaging/native.sh down
sudo apt install ./iwannaread_0.1.0_amd64.deb        # on the target; pulls fonts-noto-cjk and the libraries
chmod +x iwannaread-0.1.0-x86_64.AppImage && ./iwannaread-0.1.0-x86_64.AppImage   # = iwannaread run
```

On Arch: `makepkg -si` in a directory holding `packaging/aur/PKGBUILD` (it builds the tagged release from git, so it works once `v0.1.0` is tagged and the repository is public).

### The old Nix AppImage

Not shipped. `scripts/packaging/appimage.sh` bundles the Nix closure with nix-appimage, and the result runs and translates, but the overlay finds no GPU: `Available adapters: []`. iced then falls back to its software renderer, which presents without alpha, so the whole screen around the bar turns black ([screenshot](../verification/phase2/packaging/packaging-appimage-cosmic-03-line-01.png)). The bundle replaces `/nix`, so even on NixOS `/run/opengl-driver` points at store paths that are not in it. On other distributions the bundled loader would have to load the host's drivers with Nix's glibc and dynamic loader, which nix-appimage's own README lists as unsupported (it recommends nixGL).

A conventional build (compiled on an old glibc, ONNX Runtime and the fonts bundled, Mesa, Vulkan, Wayland and PipeWire from the host) now exists: see [Native packages](#native-packages-deb-appimage-aur), made in a VM because rootless podman fails in this sandbox (`Error: no such file or directory`, with scratch `--root`/`--runroot` too).

## What the app needs at run time, and where each package gets it

| Need | Nix package | Flatpak |
|---|---|---|
| ONNX Runtime 1.27 (`ort` 2.0.0-rc.13, `api-27`, linked dynamically through `ORT_LIB_LOCATION` + `ORT_PREFER_DYNAMIC_LINK`) | nixpkgs `onnxruntime` 1.27.1, in the RUNPATH (CPU only) | **Microsoft's WebGPU build** since 2026-10-18 (`packaging/flatpak/onnxruntime-webgpu.yml`: 1.27.0 from the `onnxruntime-webgpu` wheel, sha256 = PyPI's digest), so OCR runs on the GPU ([`ocr-gpu.md`](ocr-gpu.md)). Before that, and still a drop-in: **built from source**, offline, by `packaging/flatpak/ort-source/onnxruntime.yml`: 1.27.1 and the 12 pinned dependencies from its `cmake/deps.txt`, each a sha256-pinned source. Its outputs on our five models are bit-identical to Microsoft's release build ([evidence](#onnx-runtime-from-source)). `onnxruntime-prebuilt.yml` is a drop-in that unpacks the release (sha256 = GitHub's digest) for quick local builds. |
| OCR and OPUS-MT models (134 MB) | downloaded on first `run` into `$XDG_DATA_HOME/iwannaread/models` | the same, inside the sandbox: `~/.var/app/com.lightningstudiosoft.iwannaread/data/iwannaread/models` |
| A CJK font | Noto Sans CJK 2.004 from nixpkgs, through the wrapper's `IWR_FONT_*` defaults | Noto Sans CJK 2.004 Regular and Bold (OFL-1.1, the same files and hashes as the dev shell's) in `/app/share/fonts/noto-cjk`, set by `--env`, so the overlay loads them by path. The 26.08 runtime has no CJK font. fontconfig sees the bundled files and the host's fonts, which Flatpak exposes under `/run/host/fonts`. On this host, `fc-match "Noto Sans CJK JP"` picks the host's variable font ([facts](../verification/phase2/packaging/packaging-facts.txt)), but the overlay does not go through that lookup. |
| Wayland with layer-shell, GPU | the session; `/run/opengl-driver` | `--socket=wayland`, `--device=all` (DRI); Mesa from the GL extension |
| Capture | ext-image-copy-capture or the ScreenCast portal | the ScreenCast portal (ext-image-copy-capture is hidden from sandboxed apps) |
| Hotkeys | GlobalShortcuts portal; needs the `.desktop` file, which both packages install | the same |
| Tray | StatusNotifierItem on the session bus | `--talk-name=org.kde.StatusNotifierWatcher`, `--own-name=org.kde.StatusNotifierItem-2-1` |
| Capture cards (`/dev/video*`) | direct | `--device=all` |
| Phone view, online translators, model download | the network | `--share=network` |
| `llama-server` (Local AI, "Run by iwannaread") | built from source with Vulkan, `$out/libexec/iwannaread/llama-server` | built from source with Vulkan, `/app/libexec/llama-server`; the GPU through `--device=all` |

### llama-server for "Run by iwannaread" (2026-12-05)

Every package carries `llama-server`, pinned in `packaging/llama-cpp.toml` (b13007), so Local AI's "Run by iwannaread" needs no terminal. The Flatpak and the Nix package build it from source with Vulkan (`packaging/flatpak/llama-cpp.yml`, `packaging/nix/llama-server.nix`); the `.deb` and the AppImage unpack the official `ubuntu-vulkan-x64` tarball into `<prefix>/lib/iwannaread/llama/` (`native-build.sh`, sha256 checked, `libvulkan1`, `libgomp1` and `libssl3` in Depends); the AUR package depends on Arch's `llama-cpp` and `ggml-vulkan`. The MIT notice is in `THIRD-PARTY-NOTICES`. Layouts, the pin check, how each was proven and what was not: [local-ai.md "Part 3"](local-ai.md#part-3-llama-server-in-every-linux-package-2026-12-05) and agent-notes/packaging.md "llama-server in every package".

### Flatpak permissions

| Permission | Why |
|---|---|
| `--socket=wayland` | The overlay is a Wayland layer-shell surface. There is no X11 permission because the X11 backend does not exist yet; add `--socket=fallback-x11` when it does. |
| `--device=all` | The GPU (wgpu, Vulkan or GL), and V4L2 capture cards for consoles. Flatpak has no narrower permission for video devices (OBS Studio on Flathub uses `--device=all` for the same reason). The app never opens a device the user did not pick, and the settings sheet lists cards from sysfs without opening them. Users who never use a console can narrow it: `flatpak override --user --nodevice=all --device=dri com.lightningstudiosoft.iwannaread`. |
| `--share=network` | The first-run model download (Hugging Face), the online translators (OpenRouter, Anthropic, DeepL, OpenAI-compatible), a local llama.cpp server on 127.0.0.1, Textractor's WebSocket, and the phone view's LAN server. |
| `--talk-name=org.kde.StatusNotifierWatcher` | Registering the tray item. |
| `--own-name=org.kde.StatusNotifierItem-2-1` | ksni owns `org.kde.StatusNotifierItem-<pid>-<n>`, and the app is PID 2 in the sandbox (the launcher `exec`s it). In the KWin run, ksni failed only at "failed to register to the StatusNotifierWatcher: ServiceUnknown": there is no Plasma shell in the test session. ksni requests the name before it registers, so the name request was allowed. |
| `--talk-name=org.freedesktop.secrets` | API keys for the online translators live in the Secret Service (`iwr-store`, keyring-core). Used only when the user picks an API-key engine. The Secret portal would be the sandbox-friendly alternative; `zbus-secret-service-keyring-store` does not speak it. |
| `--env=IWR_FONT_REGULAR=…`, `--env=IWR_FONT_BOLD=…` | The bundled Noto Sans CJK. |

Not requested: no filesystem access (settings, themes, models and the translation memory are in the app's own `~/.var/app` directories), no PipeWire socket (the portal hands over the stream's fd), no X11, no `--share=ipc`, no session-bus or system-bus wildcard. The portals (ScreenCast, GlobalShortcuts) need no permission.

## First run: the models

No package contains the models. `iwannaread run` checks whether the pipeline would find them, and if not, downloads the three it needs before starting (`crates/app/src/first_run.rs`):

- PP-OCRv6 tiny detector and small recogniser (Apache-2.0), and OPUS-MT ja→en int8 (Apache-2.0 on Hugging Face; the OPUS-MT project says CC-BY-4.0, so credit it): 134.2 MB from Hugging Face at the commits pinned in `models.toml`, resumable, SHA-256-verified and installed atomically by `iwr-models`' downloader. OPUS-MT is new in `models.toml`; its five files and hashes come from the dev cache's `MANIFEST.tsv`.
- Into the models directory: `--models DIR`, else `advanced.models_dir`, else `$IWR_MODELS_DIR`, else `$XDG_DATA_HOME/iwannaread/models`.
- A desktop launch has no terminal, so progress also shows in the overlay ([screenshot](../verification/phase2/packaging/packaging-flatpak-kde-00b-first-run-download.png)). If the download fails, the overlay says so for 10 seconds and `run` exits.
- `iwannaread download-models [--models DIR] [--all]` does the same without starting anything. `IWR_NO_MODEL_DOWNLOAD=1` turns the automatic download off.
- In the KWin run, the sandboxed app downloaded all three in 8.5 s, and `iwr-models verify` then re-hashed every file against `models.toml`.

## Tests and evidence

All files are in [`docs/verification/phase2/packaging/`](../verification/phase2/packaging/), each prefixed `packaging-<kind>-`. One script runs every case on displays 240–245: `nix develop -c scripts/e2e/packaging-all.sh` (summary in `packaging-summary.txt`). Each case:

1. starts a nested compositor and the fake visual novel (`iwr-stimulus --cjk-font --fullscreen`);
2. starts the **packaged** app, `run --window "Stimulus VN" --translator opus-mt` (no `--translator` in the default-engine case), without the dev shell's font and library variables;
3. waits for the first translation, then advances three lines with real clicks through the overlay.

The checks cover:

- `ctl status` answering, the overlay being `wayland-layer-shell`, and its text being English;
- the capture backend;
- every line translated;
- no click reaching the overlay;
- the models coming from the app's own directory, with OPUS-MT loaded;
- the font coming from the package;
- pixel probes showing the game still visible beside the bar.

| Run (display) | Package and session | Checks | Capture | Evidence |
|---|---|---|---|---|
| `flatpak-kde` (240) | The Flatpak bundle installed into a scratch installation (the runtime fetched from Flathub), on KWin `--virtual` with xdg-desktop-portal-kde, PipeWire and WirePlumber on a private bus. **No models at the start.** | **21/21** | ScreenCast portal, window stream; the KDE picker names the sandboxed app | [download notice](../verification/phase2/packaging/packaging-flatpak-kde-00b-first-run-download.png), [picker](../verification/phase2/packaging/packaging-flatpak-kde-01-portal-picker.png), [first line](../verification/phase2/packaging/packaging-flatpak-kde-02-first-line.png), [line 3](../verification/phase2/packaging/packaging-flatpak-kde-05-line-03.png), [download verify](../verification/phase2/packaging/packaging-flatpak-kde-models-downloaded-verify.txt), [app env](../verification/phase2/packaging/packaging-flatpak-kde-app-env.txt), [results](../verification/phase2/packaging/packaging-flatpak-kde-results.json) |
| `flatpak-sway` (241) | The same Flatpak on headless sway | **5/5** | none: `probe` reports no layer-shell, and `run` exits with status 3 and "no implemented overlay backend here: Wayland compositor has no layer-shell…" | [probe](../verification/phase2/packaging/packaging-flatpak-sway-probe.json), [run](../verification/phase2/packaging/packaging-flatpak-sway-run.stderr), [screen](../verification/phase2/packaging/packaging-flatpak-sway-01-no-overlay.png) (only the empty desktop: nothing was drawn) |
| `flatpak-cosmic-raw` (242) | The same Flatpak on nested COSMIC with the raw-socket override | **19/19** | ext-image-copy-capture, the game's toplevel | [first line](../verification/phase2/packaging/packaging-flatpak-cosmic-raw-02-first-line.png), [line 3](../verification/phase2/packaging/packaging-flatpak-cosmic-raw-05-line-03.png), [results](../verification/phase2/packaging/packaging-flatpak-cosmic-raw-results.json) |
| `nix-cosmic` (243) | `nix run .#iwannaread -- run …` on nested COSMIC, without the dev shell's variables | **19/19** | ext-image-copy-capture | [first line](../verification/phase2/packaging/packaging-nix-cosmic-02-first-line.png), [line 3](../verification/phase2/packaging/packaging-nix-cosmic-05-line-03.png), [package](../verification/phase2/packaging/packaging-nix-cosmic-package-info.txt), [app env](../verification/phase2/packaging/packaging-nix-cosmic-app-env.txt), [results](../verification/phase2/packaging/packaging-nix-cosmic-results.json) |
| `nix-cosmic-default-engine` (245) | The Nix package started as a menu launch does, with no `--translator`: the saved engine, a local llama.cpp server that is not running | **20/20**; every line says `fallback: primary failed: … Connection refused` and was translated by OPUS-MT, shown about 12 ms after OCR | ext-image-copy-capture | [line 3](../verification/phase2/packaging/packaging-nix-cosmic-default-engine-05-line-03.png), [pipeline log](../verification/phase2/packaging/packaging-nix-cosmic-default-engine-pipeline.jsonl), [results](../verification/phase2/packaging/packaging-nix-cosmic-default-engine-results.json) |
| `appimage-cosmic` (244) | The nix-appimage bundle on nested COSMIC | **15/19**: the four "game visible beside the bar" probes fail (luma 0 where the game shows 95 and 146) | ext-image-copy-capture | [first line, game black](../verification/phase2/packaging/packaging-appimage-cosmic-02-first-line.png), [pixel probes](../verification/phase2/packaging/packaging-appimage-cosmic-pixel-probes.txt), [`Available adapters: []`](../verification/phase2/packaging/packaging-appimage-cosmic-app.stderr) |

- **Every translating run read and translated the same four lines** (`packaging-<kind>-translations.json`), for example 雨がやっと止んだね。川沿いを歩いて帰ろうか？ → "It's finally stopped raining. Shall we walk along the river?". The three clicks went through the bar to the game (the game's own counter reads `clicks: 3`), and the overlay counted none.
- **`ctl status` reached the overlay from a second sandbox and from the host.** The second sandbox ran `flatpak run --command=iwannaread … ctl status`; the host used the socket in `$XDG_RUNTIME_DIR/app/com.lightningstudiosoft.iwannaread/` (`packaging-flatpak-*-status-from-host.json`).
- **The app's own environment** (`packaging-<kind>-app-env.txt`, read from `/proc`) shows:
  - in the Flatpak: `IWR_FONT_*` at `/app/share/fonts/noto-cjk`, the shared control socket, and an empty `LD_LIBRARY_PATH`;
  - in the Nix package: the wrapper's Noto path and its library path, with no onnxruntime in it. The dev shell's variables were removed.
- **Models:** the pipeline's own `models` event names the app's models directory, and `opus_mt` names the installed `opus-mt-ja-en/<revision>` (through `IWR_OPUS_MT_DIR`).
  - In the final KWin run that directory started empty. The download took 8.5 s (7.0–7.2 s in earlier runs), and the real overlay was up 9.0 s after the launch.
  - The seeded runs were checked with `iwr-models verify` before starting (`packaging-<kind>-models-seeded.txt`).
- `seconds_to_overlay` for `nix-cosmic` includes `nix run`'s own work: evaluating the flake, copying the working tree into the store, and building the package when its sources changed. Run from the store path, the app itself showed the overlay 0.2 s after launch.
- Load average was 10.8 at the batch's start and 6.5 at its end (`packaging-summary.txt`). No latency was measured: these runs check function, not the budget.

### ONNX Runtime from source

`packaging/flatpak/ort-source/` ([README](../../packaging/flatpak/ort-source/README.md)) builds ONNX Runtime 1.27.1 with ORT's CMake reading every dependency from a local mirror tree, so its own SHA1 checks and patches still apply, and nothing is patched.

- A C smoke test ran inside the build sandbox: version 1.27.1, `GetApi(27)`, a session and one run ([log](../verification/phase2/packaging/packaging-ort-source-build-test.txt)). It passed again with only the Platform's loader and libraries ([log](../verification/phase2/packaging/packaging-ort-source-verify-platform.txt)).
- Against Microsoft's release build, on PP-OCRv6 small and medium detection, small recognition, and the OPUS-MT encoder in int8 and fp32, every output is bit-identical ([outputs](../verification/phase2/packaging/packaging-ort-source-outputs.txt), [timings](../verification/phase2/packaging/packaging-ort-source-compare.txt)). Latency is the same within noise.
- The library is 26.2 MB, against upstream's 23.7 MB, because it is built without LTO. It needs only libc, libm, libstdc++ and libgcc_s.
- The first build took 15 min 43 s with 16 jobs on the shared machine ([load](../verification/phase2/packaging/packaging-ort-source-build.load.txt)).

### Build facts

[`packaging-facts.txt`](../verification/phase2/packaging/packaging-facts.txt) holds the evidence for the build itself:

- the bundle's size, and `flatpak info --show-permissions`;
- the files in `/app` and `ldd` inside the sandbox;
- fontconfig finding the bundled font;
- the Nix package's closure, references and RUNPATH;
- the NixOS module check;
- `desktop-file-validate` and `appstreamcli validate`, both clean.

Two more files:

- [`packaging-models-manifest.txt`](../verification/phase2/packaging/packaging-models-manifest.txt): `iwr-models check-remote opus-mt-ja-en` against the live Hugging Face API. All 7 checks pass: the revision, the licence through the base model's card, and every file's size and hash. `check-licences` also passes, with OPUS-MT now in the default set.
- [`packaging-checks.txt`](../verification/phase2/packaging/packaging-checks.txt): `cargo fmt --check`, workspace `clippy -D warnings`, the `iwr-models` and `iwannaread` tests (including the new `first_run` and base-model licence tests), and `cargo deny check`, all passing.

## Flathub

The submission is prepared, not made. `packaging/flathub/` holds what goes in the `flathub/com.lightningstudiosoft.iwannaread` repository:

- `com.lightningstudiosoft.iwannaread.yml`: the same permissions and modules as `packaging/flatpak`, with the app from `type: git` (`https://github.com/Lightning-Studio-Soft/iwannaread.git`, `tag: v0.1.0`, `commit: RELEASE_COMMIT`, to fill in at release) and every crate from `cargo-sources.json`;
- `flathub.json` (`only-arches: [x86_64]`: ONNX Runtime's wheel is x86_64 only).

`flatpak.sh flathub-tree` assembles the directory (with `onnxruntime-webgpu.yml` and `cargo-sources.json`) in `.cache/packaging/flathub`. `flathub-tree local` points the git source at this checkout's HEAD and the screenshots at a local server, so the build runs before anything is public.

```sh
nix develop .#flatpak -c scripts/packaging/flatpak.sh flathub-build    # serves packaging/screenshots on 127.0.0.1:47681, builds with --compose-url-policy=full and --mirror-screenshots-url=https://dl.flathub.org/media, as Flathub does
nix develop .#flatpak -c scripts/packaging/flatpak.sh flathub-lint     # flatpak-builder-lint manifest, repo and appstream (org.flatpak.Builder), appstreamcli, desktop-file-validate
```

| Check | Result ([`flathub-lint.txt`](../verification/phase2/packaging/flathub/flathub-lint.txt)) |
|---|---|
| `flatpak-builder-lint manifest` (the release form) | 1 error, `appid-url-not-reachable`: `github.com/Lightning-Studio-Soft/iwannaread` is a 404 while the repository is private. Warnings: `finish-args-flatpak-spawn-access`, `finish-args-only-wayland`. |
| `flatpak-builder-lint repo` (the build of HEAD) | the same 1 error and 2 warnings. The screenshot and icon mirroring errors of the first build (relative URLs) are gone: the composed AppStream points at `https://dl.flathub.org/media/<old-app-id>/…` ([`composed-appstream.xml`](../verification/phase2/packaging/flathub/composed-appstream.xml), [mirrored sizes](../verification/phase2/packaging/flathub/mirrored-screenshots.txt)). |
| `flatpak-builder-lint appstream` (with network) | 6 warnings, all URLs that answer 404 until the repository is public and `v0.1.0` is pushed: homepage, bugtracker, vcs-browser, the three screenshots. |
| `appstreamcli validate --no-net`, `desktop-file-validate` | clean |

The two warnings need an answer in the submission. `finish-args-flatpak-spawn-access` is `--talk-name=org.freedesktop.Flatpak`, which Settings' "Fix" for a capture card stopped by USB power saving uses to run `flatpak-spawn --host pkexec` with the bundled helper; Flathub asks for a justification of it, and the fallback is to show the command for a terminal instead (agent-notes/capture.md). `finish-args-only-wayland` is right until the X11 backend is tested inside the sandbox; then add `--socket=fallback-x11`.

**Screenshots** (`packaging/screenshots/`, 1280×800, in the metainfo at `raw.githubusercontent.com/Lightning-Studio-Soft/iwannaread/v0.1.0/…`): the app translating the studio's own mini games on headless sway, nothing staged. `nix develop -c scripts/packaging/screenshots.sh all docs/verification/phase2/packaging/screenshots` (displays 312–314) runs the release binary with `run --window <game> --translator opus-mt --tm off`; logs for each next to the images in [`screenshots/`](../verification/phase2/packaging/screenshots/).

| Image | Shows |
|---|---|
| [`01-novel-bar.png`](../../packaging/screenshots/01-novel-bar.png) | `iwr-novel`, the bar under the text box: 灯 "I'll blame the cat again..." "So, what's your letter?" |
| [`02-novel-inplace.png`](../../packaging/screenshots/02-novel-inplace.png) | `iwr-novel`, in-place mode over the text box: "The title only says "Master"" |
| [`03-rhythm-inplace.png`](../../packaging/screenshots/03-rhythm-inplace.png) | `iwr-rhythm`, in place over the lyrics. OPUS-MT's translation of the lyric is poor ("I was in school, so I was like, "Oh, yeah, yeah…""); the image shows what the offline engine really does. A language-model engine would read better, but that is a different, paid configuration. |

**Waiting on the maintainer before a submission:**

1. **The app licence:** decided 2026-12-04, GPL-3.0-or-later ([ADR 0003](../decisions/0003-app-licence-gpl-3.0-or-later.md)). It is in the metainfo, `packaging/deb/copyright`, the PKGBUILD, `Cargo.toml` and `LICENSE`.
2. **The repository public, and the `v0.1.0` tag pushed** (both done: public 2026-12-17, the tag 2026-12-18, and `flathub-lint` passes against them apart from the two expected warnings). Left: the tag's commit in the manifest's `commit:` (release steps, step 7).
3. **The submission itself** (a pull request to `flathub/flathub`), an outward action.

**ONNX Runtime's GitHub repository answers 404** (since 2026-12-02 here): the release tarballs and `ort-source`'s source archive cannot be fetched. Every package now takes ONNX Runtime from Microsoft's `onnxruntime-webgpu` 1.27.0 wheel on PyPI (sha256 `fe5e49e0…`). If Flathub asks for a source build, `ort-source` needs another source for ONNX Runtime 1.27.1.

## Native packages: .deb, AppImage, AUR

All three install the same tree under `<prefix>/lib/iwannaread/`: `bin/iwannaread` (RUNPATH `$ORIGIN/../lib`, set with patchelf), `lib/libonnxruntime.so.1.27.0` (Microsoft's WebGPU build from the wheel, kept private: the app needs the 1.27 C API), and `libexec/iwannaread-usb-power-fix`. `<prefix>/bin/iwannaread` is `packaging/linux/iwannaread`, a launcher that sets `IWR_FONT_REGULAR`/`IWR_FONT_BOLD` to the first Noto Sans CJK it finds (bundled, then Debian's, Fedora's and Arch's paths) and runs `run` when given no arguments. The desktop file, metainfo and icon go in the usual places.

**What the binary needs** ([`native-facts.txt`](../verification/phase2/packaging/native/native-facts.txt)): NEEDED is only `libonnxruntime.so.1`, `libpipewire-0.3.so.0`, `libgcc_s`, `libm`, `libc`. Wayland, libxkbcommon, X11, Vulkan and EGL are loaded at run time. Symbol versions: **GLIBC_2.35** (the binary; built on Ubuntu 22.04), GLIBC_2.27, GLIBCXX_3.4.22 and CXXABI_1.3.11 (ONNX Runtime). So both packages need **glibc 2.35 or newer**: Ubuntu 22.04, Debian 12, Fedora 36, RHEL 10 and later; not RHEL 9 (2.34).

**Building on Ubuntu 22.04 needs PipeWire 0.3.65 headers.** The `libspa` 0.9.2 crate reads `spa_video_info_raw.flags`, which appeared in PipeWire 0.3.65; jammy ships 0.3.48. `native-build.sh deps` fetches the 0.3.65 source (sha256-pinned) and the build uses only its headers through custom `.pc` files; the binary links jammy's own `libpipewire-0.3.so.0` (ABI-stable), and ran against 1.0.5 on noble.

The VMs (`scripts/vm/distro/run.sh`): cloud images checked against each distribution's checksum file, a cloud-init user `tester`, 6 GiB, 6 CPUs, virtio GPU without 3D (Mesa's software rasterisers), SSH on a local port, screenshots by QMP `screendump` (the VM's screen as shown). jammy release-20261109 builds; noble release-20261017 is the clean desktop; Arch v20261201.633489 for the AUR. Debian 13's cloud image (20261130-2678) boot-loops right after GRUB in this QEMU (tried with the `host` and `max` CPU models), so Ubuntu 24.04 stands in as the Debian-family test.

### `.deb`

`native-build.sh deb`: `dpkg-shlibdeps` on the binary and ONNX Runtime, `packaging/deb/control.in`, `dpkg-deb --root-owner-group`. No maintainer scripts.

- `iwannaread_0.1.0_amd64.deb`: 21,408,552 bytes, Installed-Size 78,984 KiB ([`deb-info.txt`](../verification/phase2/packaging/native/deb-info.txt), [contents](../verification/phase2/packaging/native/deb-contents.txt), [sha256](../verification/phase2/packaging/native/sizes.txt)).
- Depends: `libc6 (>= 2.35), libgcc-s1 (>= 4.3), libpipewire-0.3-0 (>= 0.3.1), libstdc++6 (>= 10.2)` from `dpkg-shlibdeps`, plus `fonts-noto-cjk, libwayland-client0, libxkbcommon0, libvulkan1 | libegl1` for what is loaded at run time. Recommends: `mesa-vulkan-drivers, xdg-desktop-portal, pipewire, pkexec | policykit-1` (the tested build had the two alternatives the other way round; on noble that pulled the transitional `policykit-1` too).

Tested on a clean Ubuntu 24.04 Xfce desktop (X11, lightdm autologin; [package versions](../verification/phase2/packaging/native/noble-desktop-packages.txt)): `scripts/packaging/vm-test.sh provision`, then `scripts/packaging/vm-test.sh deb <out>`.

- `apt install ./iwannaread_0.1.0_amd64.deb` pulled `fonts-noto-cjk`, `xdg-desktop-portal`, `bubblewrap`, `pkexec`, `policykit-1` ([log](../verification/phase2/packaging/native/noble-deb-install.txt)).
- `iwannaread run --window iwr-novel-test --translator opus-mt --tm off` against the `iwr-novel` mini game: first-run download of 134.2 MB, then 3 translated lines ([pipeline log](../verification/phase2/packaging/native/noble-deb-pipeline.jsonl), [`ctl status`](../verification/phase2/packaging/native/noble-deb-status.json)). The running process loaded `/usr/lib/iwannaread/lib/libonnxruntime.so.1.27.0`, the system's Mesa EGL and Vulkan loader, and the launcher's fonts from `/usr/share/fonts/opentype/noto` ([loaded](../verification/phase2/packaging/native/noble-deb-loaded.txt)).
- Screens: [first start](../verification/phase2/packaging/native/noble-deb-01-first-start.png), [first line](../verification/phase2/packaging/native/noble-deb-02-first-line.png), [line 3](../verification/phase2/packaging/native/noble-deb-03-line-3.png): 「ごめん。坂の上で、変な猫に道をふさがれてさ」 → 湊 "I'm sorry. I was on the hill and a strange cat kept me out of the way." in the bar over the game, the game visible around it.
- `apt-get remove --purge iwannaread && apt-get autoremove --purge`: afterwards `dpkg -s` knows no `iwannaread`, and `/usr/lib/iwannaread`, `/usr/bin/iwannaread` and the desktop file are gone ([remove](../verification/phase2/packaging/native/noble-deb-remove.txt), [after](../verification/phase2/packaging/native/noble-deb-after-remove.txt)). The models in `~/.local/share/iwannaread` stay, as user data does.

### AppImage

`native-build.sh appimage`: the staged `/usr` tree plus Noto Sans CJK Regular and Bold (OFL-1.1) in `usr/share/fonts/noto-cjk`, `packaging/appimage/AppRun`, packed by appimagetool with the static type-2 runtime (no libfuse2 needed; both from AppImage's `continuous` releases, pinned by sha256 in the script). Nothing from the graphics or desktop stack is bundled: Mesa, Vulkan, EGL, Wayland, X11, libxkbcommon and PipeWire come from the host.

- `iwannaread-0.1.0-x86_64.AppImage`: 59,177,464 bytes. Needs **glibc 2.35+**, `libpipewire-0.3.so.0` and `libstdc++`, and FUSE 3 (`fusermount3`) to mount itself; without FUSE, `APPIMAGE_EXTRACT_AND_RUN=1`.
- Tested with `scripts/packaging/vm-test.sh appimage <out>` on the same clean noble desktop, with neither `fonts-noto-cjk` nor any ONNX Runtime installed ([clean](../verification/phase2/packaging/native/noble-appimage-clean.txt)). It started, [showed the download in the overlay](../verification/phase2/packaging/native/noble-appimage-01-first-start.png) ("Downloading the text-recognition and translation models: 25.5 MB of 134.2 MB (18%)"), downloaded 129 MiB of models ([models](../verification/phase2/packaging/native/noble-appimage-models.txt)), and translated 3 lines: [first line](../verification/phase2/packaging/native/noble-appimage-02-first-line.png) 夕暮れの港町に、汽笛が長く響いた。 → "A whistle sounded long in the harbor town at dusk.", [line 3](../verification/phase2/packaging/native/noble-appimage-03-line-3.png).
- The process ran from the FUSE mount (`APPDIR=/tmp/.mount_…`), with the bundled ONNX Runtime and fonts and the host's `libEGL_mesa`, `libvulkan.so.1` and its ICDs ([loaded](../verification/phase2/packaging/native/noble-appimage-loaded.txt)).
- The VM's X server has no DRI3, so Mesa logged "DRI3 error: Could not get DRI3 device" and rendered in software; the overlay still drew with alpha, the game visible around it. A real GPU was not tried with these packages.

### AUR

`packaging/aur/PKGBUILD` builds the tagged release from git with the system's `cargo` and installs the same layout as the `.deb`. ONNX Runtime comes from the same wheel (a second `source`, sha256-pinned). Tested in an Arch Linux VM (cloud image v20261201.633489, updated: glibc 2.44, Rust 1.100.1, sway 1.12, Mesa 26.3.1, namcap 3.6.0) with `scripts/packaging/aur.sh`.

- **The test source:** the repository is private and has no `v0.1.0` tag, so `aur.sh build` clones this checkout bare, tags HEAD (`4c234ba4`) `v0.1.0` in that clone only, and changes the test copy's `source=` to `git+file:///home/tester/iwannaread.git#tag=v$pkgver`, its only difference ([diff](../verification/phase2/packaging/aur/arch-aur-pkgbuild-test-diff.txt)).
- **makepkg -s**, as an AUR helper would run it: 1,420 s with 6 jobs ([log](../verification/phase2/packaging/aur/arch-aur-makepkg.txt)). Two failures came first, both fixed in the PKGBUILD:
  - `CARGO_TARGET_DIR=target` (relative, as the Arch Rust guidelines show) made ort-sys's build script fail; it is now absolute.
  - **ort-sys 2.0.0-rc.13 panics with Cargo 1.100** (`dynamic_link.rs:45`, `No such file or directory`): `copy-dylibs` links the library into `OUT_DIR`'s third ancestor and its `examples/` and `deps/`. Cargo 1.100's build-dir layout (`build/<crate>/<hash>/out`) makes that `release/build`, where neither directory exists. Fixed for every build since 2026-12-04 by a vendored ort-sys ([ort-sys and Cargo 1.100](#ort-sys-and-cargo-1100)); the PKGBUILD's workaround is gone.
- After `depends` and `options` changes, `makepkg -R` repackaged the finished build ([log](../verification/phase2/packaging/aur/arch-aur-repackage.txt)): `iwannaread-0.1.0-1-x86_64.pkg.tar.zst`, 28,957,922 bytes, 75.93 MiB installed.
- **namcap** ([output](../verification/phase2/packaging/aur/arch-aur-namcap.txt), [.SRCINFO](../verification/phase2/packaging/aur/arch-aur-SRCINFO.txt)): the PKGBUILD is clean. The package has no errors and 8 warnings, each understood:
  - 4 "unused shared library": `libdl`, `librt`, `libpthread` in Microsoft's ONNX Runtime, and the dynamic loader in the binary;
  - 4 "dependency may not be needed": `libxkbcommon`, `wayland` and `vulkan-icd-loader` are loaded with dlopen, and `noto-fonts-cjk` is read by path. The app needs all four.
  - The first package also had a `-debug` split package, whose `.build-id` links point into the main package; namcap reports those as errors, so the PKGBUILD sets `!debug`. `gcc-libs` became `libgcc` and `libstdc++`, plus `bash` for the launcher.
- **Install, run, remove** (`aur.sh run <out> pkg`): `pacman -U` ([log](../verification/phase2/packaging/aur/arch-pkg-install.txt)), then on headless sway (pixman, 1280×800, its own runtime dir in the guest) `iwannaread run --window iwr-novel-test --translator opus-mt --tm off`. It downloaded the models ([first start](../verification/phase2/packaging/aur/arch-pkg-guest/01-first-start.png), 22.9 of 134.2 MB in the overlay) and translated 3 lines ([pipeline](../verification/phase2/packaging/aur/arch-pkg-guest/pipeline.jsonl)). [`02-first-line.png`](../verification/phase2/packaging/aur/arch-pkg-guest/02-first-line.png) caught OPUS-MT's line streaming in (`灯 "It'`; the log has the whole "It's late, sir! It's getting dark.", 1.4 s on the VM's CPU); [`03-line-3.png`](../verification/phase2/packaging/aur/arch-pkg-guest/03-line-3.png) shows 湊 "I'm sorry. I was on the hill and a strange cat kept me out of the way." over the game. The process loaded `/usr/lib/iwannaread/lib/libonnxruntime.so.1.27.0`, Mesa's lavapipe Vulkan and Wayland, with fonts from `/usr/share/fonts/noto-cjk` ([loaded](../verification/phase2/packaging/aur/arch-pkg-loaded.txt)). `pacman -Rns iwannaread` removed it and the dependencies it had pulled; none of its files remain ([remove](../verification/phase2/packaging/aur/arch-pkg-remove.txt), [after](../verification/phase2/packaging/aur/arch-pkg-after-remove.txt)).
- **The AppImage on Wayland** (`aur.sh run <out> appimage`, the same VM after the removal, no `noto-fonts-cjk`):
  - First try: `error while loading shared libraries: libpipewire-0.3.so.0` ([log](../verification/phase2/packaging/aur/arch-appimage-without-libpipewire.txt)). The removal had taken `libpipewire` with it, and a minimal Arch has none. This is the AppImage's documented host requirement; every desktop with PipeWire has it.
  - With `libpipewire` installed: model download ([first start](../verification/phase2/packaging/aur/arch-appimage-guest/01-first-start.png)), 3 lines translated ([first line](../verification/phase2/packaging/aur/arch-appimage-guest/02-first-line.png), [line 3](../verification/phase2/packaging/aur/arch-appimage-guest/03-line-3.png): 灯 "I'll blame the cat again..." "So, what's your letter?"), the bundled ONNX Runtime and fonts and the host's lavapipe and Wayland ([loaded](../verification/phase2/packaging/aur/arch-appimage-loaded.txt)).

### Commands and evidence

```sh
scripts/vm/distro/run.sh jammy image && scripts/packaging/native.sh up && scripts/packaging/native.sh all && scripts/packaging/native.sh down
scripts/vm/distro/run.sh noble image && scripts/vm/distro/run.sh noble create && scripts/vm/distro/run.sh noble start && scripts/vm/distro/run.sh noble wait
scripts/packaging/vm-test.sh provision
scripts/packaging/vm-test.sh appimage docs/verification/phase2/packaging/native
scripts/packaging/vm-test.sh deb docs/verification/phase2/packaging/native
scripts/vm/distro/run.sh noble stop
scripts/vm/distro/run.sh arch image && scripts/packaging/aur.sh up
scripts/packaging/aur.sh build docs/verification/phase2/packaging/aur
scripts/packaging/aur.sh run docs/verification/phase2/packaging/aur pkg
scripts/packaging/aur.sh down
```

The noble runs happened with the VM's load at 0.42 and 2.21 ([appimage](../verification/phase2/packaging/native/noble-appimage-vm-load.txt), [deb](../verification/phase2/packaging/native/noble-deb-vm-load.txt)); these check function, not latency. In the jammy VM the release build of the app took 4 min 0 s (6 jobs).

## ort-sys and Cargo 1.100

`oar-ocr-core` 0.10 turns on ort's `copy-dylibs`, and ort-sys 2.0.0-rc.13's build script symlinks ONNX Runtime into `OUT_DIR`'s third ancestor plus its `examples/` and `deps/`. Under Cargo 1.100's build-dir layout (`target/<profile>/build/ort-sys/<hash>/out`) that ancestor is `target/<profile>/build`, and the build script panics (`build/dynamic_link.rs:45`, ENOENT). Every build with Cargo 1.100 failed: Arch's, and this workspace's once its toolchain moves past 1.99.

- **Fix:** `third_party/ort-sys`, rc.13 with two pieces of ort-sys 2.0.0-rc.15 backported (its target-directory logic and its skip of a missing link directory) (`patches/ort-sys/0001-copy-dylibs-build-dir-layout.patch`; `[patch.crates-io]` in the root `Cargo.toml`). It recognises both layouts. The PKGBUILD's `mkdir` workaround is gone.
- **Not an upgrade:** rc.15 fixes it upstream and keeps `api-27`, but `oar-ocr-core` 0.10 pins `ort = "=2.0.0-rc.13"`. Moving to oar-ocr 0.11.1 (which pins rc.15) changes the OCR stack and needs the CER gates re-run; when that happens, drop the vendored copy.
- **Checked 2026-12-04:** with Cargo 1.100.0 from rust-overlay (`rust-bin.stable."1.100.0".minimal`), the unpatched crate panicked building `iwr-vision`; patched, `iwannaread` built and ONNX Runtime was linked into `target/debug/` as before. The dev shell's 1.99 builds and tests the workspace as usual (the gates). Log: [`ort-sys-cargo-1.100.txt`](../verification/phase2/packaging/notices/ort-sys-cargo-1.100.txt).
- `packaging/flatpak/cargo-sources.json` still lists ort-sys from crates.io; the Flatpak build uses the vendored path (an unused download). Regenerate it with the next `Cargo.lock` change (agent-notes/packaging.md "Flatpak builds").

## Third-party notices

`THIRD-PARTY-NOTICES` (repository root) holds every licence the packages must carry, in four parts: ONNX Runtime (MIT), the models (from `models.toml`), Noto Sans CJK (OFL-1.1), and every Rust crate compiled into `iwannaread`, grouped by licence text with the crates that use it. `scripts/notices.sh` generates it from `packaging/notices/` (the hand-written parts, cargo-about's `about.toml` and `about.hbs`), `models.toml` and `Cargo.lock`; cargo-about is in the default dev shell.

```sh
nix develop -c scripts/notices.sh            # regenerate after a Cargo.lock, models.toml or packaging/notices change
nix develop -c scripts/notices.sh --check    # CI's `notices` job: fails when the file is out of date
```

- The binary embeds it: `iwannaread --credits` prints it, `--licence` prints the GPL notice and text, `--version` the short notice (`crates/app/src/about.rs`). Settings ends with an About section with the copyright, the no-warranty notice, the licence and its link, and the source link (golden `crates/app/tests/golden/sheet-about-tiny-skia.png`).
- Where each package installs it: the `.deb` and the AppImage in `/usr/share/doc/iwannaread/` (the AppImage also the GPL's `LICENSE`; the `.deb`'s `copyright` points at it), the AUR package in `/usr/share/licenses/iwannaread/`, the Nix package in `$out/share/licenses/iwannaread/` with `LICENSE`, the Flatpak in `/app/share/licenses/com.lightningstudiosoft.iwannaread/iwannaread/` with `LICENSE` (`license-files` in both manifests).
- Checked on 2026-12-04 ([`notices/`](../verification/phase2/packaging/notices/)): the `.deb` and the AppImage built on this host by `scripts/packaging/host-contents.sh` (native-build.sh's own `stage`, `deb` and `appimage` steps with the Nix package's binary standing in for the jammy build, the real ONNX Runtime wheel, and a stand-in `dpkg-shlibdeps`; file lists only, never for shipping), and the Nix package built with `nix build .#iwannaread --builders ''`. In all three the file is byte-identical to the repository's, and so is `iwannaread --credits`. Not built: the Flatpak and the AUR package (their manifests gained one entry each, the same mechanism as their ONNX Runtime and font licences).
- **Never execute an AppImage on this workstation to inspect it**: NixOS runs AppImages through appimage-run (binfmt), which starts the app. `host-contents.sh` unpacks it with `unsquashfs -o <runtime size>`.
- **`nix build` here offloads to remote builders by default**, including a Windows PC. Build the package with `--builders ''`.

## The app id (2026-12-05, docs/decisions/0005)

The app id changed from `<old-app-id>` to `com.lightningstudiosoft.iwannaread` before any release. The real-card PC runs a bundle of the old id, so the move had to keep the user's data. What Flatpak and Flathub do for a renamed app, and what we do on top:

**What Flatpak does** (read in Flatpak's source, `common/`, on 2026-12-05):
- `flatpak-transaction.c` `flatpak_transaction_add_rebase_and_uninstall()`: when an installed app's ref carries `end-of-life-rebase`, `flatpak update` offers to install the new app and uninstall the old one, and records the old id as the new deployment's `previous-ids`.
- `flatpak-run.c`, when the new app starts and `~/.var/app/<new id>` does not exist: it renames the newest existing `~/.var/app/<previous id>` to the new name, leaves a symlink under the old name, and mounts the old directory into the sandbox. "Any data managed by Flatpak will also be migrated automatically" is how [Flathub's maintenance page](https://docs.flathub.org/docs/for-app-authors/maintenance) puts it.
- `flatpak-dir.c`: with `previous-ids` known, Flatpak adds `X-Flatpak-RenamedFrom=<old>.desktop;` to the exported desktop file, so GNOME Shell's favourites and similar lists follow the rename ([GNOME Shell's change](https://lists.gnome.org/archives/commits-list/2020-May/msg09680.html)).
- **Not covered:** `previous-ids` exists only through the end-of-life rebase of an old ref in the same remote. A bundle installed with `flatpak install --bundle` (the real-card PC) has no such link, so installing the new bundle moves nothing.

**What Flathub asks** (same page, "Renaming the ID"): the app is resubmitted under the new id; "the old ID must be added to the `provides` and `replaces` tags of the new Metainfo file"; the old Flathub app, if one was ever published, is then end-of-life rebased to the new id in its `flathub.json`. Nothing under the old id was ever published, so there is no rebase to make.

**What the repository does**:
- `packaging/com.lightningstudiosoft.iwannaread.metainfo.xml`: `<provides><id>` and `<replaces><id>` name the old id, and the developer is Lightning Studio LLC (`com.lightningstudiosoft`).
- `packaging/com.lightningstudiosoft.iwannaread.desktop`: `X-Flatpak-RenamedFrom=<old-app-id>.desktop;`, so the rename is declared even where Flatpak did not add it.
- `crates/app/src/id_move.rs`: the new Flatpak's first `run` or `overlay` moves `config/iwannaread` and `data/iwannaread` of `~/.var/app/<old id>` to the new id's, each only when the new one is missing or empty, by `mv` on the host through `flatpak-spawn --host` (the permission the USB power fix already needs). The sandbox cannot see another app's directory, so the app asks the host; no new permission, and no `--filesystem` for the old app's folder (Flathub reviews access to another app's data folder closely). A marker `data/.moved-from-old-app-id` makes it once; a host that could not be asked leaves no marker and is asked again at the next start. When Flatpak's own migration already ran (the old directory is a symlink), the script says "nothing to move". Unit tests: `cargo test -p iwannaread id_move`.
- **The keyring needs nothing:** the keys are items of the service `iwannaread` on the host's Secret Service, not per app id.
- **Native packages** (`.deb`, AppImage, AUR, Nix) keep `~/.config/iwannaread` and `~/.local/share/iwannaread`; nothing there is named by the app id.

**Proof on the Fedora 44 KDE VM** (`scripts/vm/fedora/id-move.sh`, [evidence](../verification/phase2/app-id/)): the old-id bundle installed and started for the first time (models downloaded, 129 MB), language and preset chosen, the user's own glossary file, a dummy key in the keyring through `secret-tool`; then the new-id bundle installed beside it and started.
- The new app logs `files of the old app id said="moved config; moved data"`; every file of the old `config/` and `data/` is in the new one with the same size and hash (the new app adds the translation memory); no download, no setup sheet again; the old folders are gone; the key is still in the keyring and the app uses it (an OpenRouter run does not say "no API key", and says so with the key removed).
- `flatpak uninstall --user --delete-data <old id>` then removes the old app, and the new one starts again with everything, still without a download.

**Linters and e2e under the new id** (2026-12-05, [evidence](../verification/phase2/app-id/)): `flatpak.sh flathub-lint` on the release form: no errors in the manifest or the repo, and the old `appid-url-not-reachable` is gone (the id's domain, `lightningstudiosoft.com`, answers; `flathub-lint.txt`); the remaining findings are the two expected warnings and, in the appstream check, the repository's own URLs and screenshots answering 404 until the transfer and the public step. `appstreamcli validate` and `desktop-file-validate` pass (the new `<provides>`, `<replaces>` and `X-Flatpak-RenamedFrom` are accepted). `scripts/e2e/first-run.sh sway` (17 checks) and `scripts/e2e/packaging.sh flatpak-kde` (fail=0, host `ctl` through the new socket path) pass.

**What changes for the user, because KDE keys things by app id** (shot `05-new-first-start.png`, and `08-kglobalshortcutsrc.txt`):
- **Shortcuts:** KDE treats the new id as a new app. Its "Global Shortcuts Requested" dialog opens at the first start, and until someone accepts it the four actions have no keys (`hotkey id=… how=`; agent-notes/machines.md "Real KDE desktops"). The old id's keys stay in `~/.config/kglobalshortcutsrc` under `[<old-app-id>]` and are not moved. A desktop that ran the old id moves its shortcuts by hand (the id move above).
- **Screen sharing:** the ScreenCast permission and its restore token are the portal's per app id, so KDE asks "Screen Sharing Requested" once more (same shot).
- **The tray:** one item, `org.kde.StatusNotifierItem-2-1`, from the running instance (`09-tray-and-hotkeys.txt`). The old one disappears when the old app quits; after the uninstall, a pinned launcher of the old id may stay in the panel until the user replaces it (GNOME Shell reads `X-Flatpak-RenamedFrom` to carry favourites over; not tested here on either desktop).
- **The control socket and `flatpak override`s** are per app id too: `$XDG_RUNTIME_DIR/app/<new id>/iwannaread.sock`, so the user's compositor key bindings or scripts that call `flatpak run --command=iwannaread <old id> ctl …` must name the new id, and overrides made for the old id (for example a `--filesystem=` for a game folder) must be made again.
- **A later update on the real-card PC:** no store or remote carries that bundle, so "updating" is installing the next bundle of the new id over the new id; the old id gets none. If the app is ever published on Flathub, the Flathub app starts fresh under the new id and a user with the bundle keeps updating by bundle until the user reinstalls from Flathub (no data moves then: `previous-ids` would need the old app on Flathub).

## Release steps

Each step that publishes something needs the maintainer's yes for that step (AGENTS.md studio rule 2). In order:

1. **Gates on the release commit**: AGENTS.md "Build and test", `nix develop -c scripts/notices.sh --check`, `nix build --builders '' .#iwannaread` (no CI job builds the Nix package, so an old fork hash in `packaging/nix/package.nix` shows only here), and `nix develop .#flatpak -c scripts/packaging/flatpak.sh flathub-build` then `flathub-lint`. `flathub-lint` runs Flathub's linter from `org.flatpak.Builder`, which `flatpak.sh deps` installs. Done for 0.1.0 on the tag (2026-12-18): the Rust gates in the merge queue, `notices.sh --check`, and `flathub-lint`, clean once the tag was on GitHub apart from the two expected warnings.
2. **Set the date** (done 2026-12-18, pull request #4) that the tag will carry, everywhere it is written, and commit it:
   ```sh
   scripts/packaging/release-date.sh 0.1.0 YYYY-MM-DD    # metainfo <release> (removes the RELEASE_DATE marker), CHANGELOG.md, packaging/deb/changelog
   scripts/packaging/release-date.sh --check 0.1.0
   git commit -am "Release 0.1.0"
   ```
   Until then the metainfo carries a stand-in date (AppStream requires one) under a `RELEASE_DATE` comment, and CHANGELOG.md says `0.1.0 (RELEASE_DATE)`.
   A new version number also changes the settings pictures the tests compare with (the About section shows it). Render them again, check that only the digit changed, and copy the `sheet-*` files over `crates/app/tests/golden/` (never through `oxipng`):
   ```sh
   ICED_TEST_BACKEND=tiny-skia IWR_SNAPSHOT_DIR=$PWD/.cache/golden nix develop -c cargo test -p iwannaread snapshots
   ```
   Without `ICED_TEST_BACKEND=tiny-skia` the comparison is skipped and the tests pass with old pictures.
3. **Transfer the repository** (done 2026-12-05 with the maintainer's yes; the repo is `Lightning-Studio-Soft/iwannaread`, and the local remote points at it) to `Lightning-Studio-Soft` while it is still private (docs/decisions/0005; `gh api -X POST repos/<old-owner>/iwannaread/transfer -f new_owner=Lightning-Studio-Soft`, or Settings, Transfer ownership). The README, guide, metainfo, Nix and AUR links already name the org and start working from here. Afterwards point the local remotes at the new URL and update `~/dev/docs/STUDIO.md`, the workspace `AGENTS.md` row and `GITHUB_MIGRATION.md` (studio rule 7).
4. **Make the repository public** (done 2026-12-17, as one fresh commit) (`Lightning-Studio-Soft/iwannaread`, GitHub settings, or `gh repo edit Lightning-Studio-Soft/iwannaread --visibility public --accept-visibility-change-consequences`), with the release commit on the default branch.
4a. **Apply the GitHub rules** right after it is public: `scripts/github/apply-rules.sh Lightning-Studio-Soft/iwannaread` (an admin's `gh` login; run it once, it updates by name when run again). It sets squash-only merges (title and message from the pull request, branches deleted on merge) and two rulesets, `scripts/github/ruleset-main.json` (a pull request is required, no force push or deletion, a **merge queue** with squash, admins bypass only through a pull request) and `ruleset-tags.json` (`v*` tags can't be moved or deleted). GitHub refuses rulesets and merge queues on this repository while it is private (Free plan), which is why this waits for step 4. **The required check is `ci`**, the one gate job of `.github/workflows/ci.yml` (green when every job under it passed or was skipped on purpose; it reports on `merge_group` too: [`docs/phase2/ci.md`](ci.md)). `ruleset-main.json` lists it, but the script leaves it out unless you run it with `REQUIRE_CI=1`, because a required check that never reports would block every merge. Done: the rules on 2026-12-17, and `REQUIRE_CI=1` on 2026-12-18 after the first green `ci` run, so the merge queue waits on `ci`.
5. **Turn on private vulnerability reporting** (done 2026-12-17) right after it is public (Settings, Code security, Private vulnerability reporting; or `gh api -X PUT repos/Lightning-Studio-Soft/iwannaread/private-vulnerability-reporting`). SECURITY.md tells reporters to use it, so it must be on before the first release is announced.
6. **Tag and push the tag** (done 2026-12-18, on the commit of pull request #4): `git tag -a v0.1.0 -m "iwannaread 0.1.0" <commit> && git push origin v0.1.0`. The metainfo's screenshot URLs and the AUR source point at this tag.
7. **Flathub pull request**: set `commit:` in `packaging/flathub/com.lightningstudiosoft.iwannaread.yml` to the tag's commit (`RELEASE_COMMIT` until then), run `flatpak.sh flathub-tree` and `flathub-lint` again (the URL checks pass once the repository is public), then open the pull request against `flathub/flathub`'s `new-pr` branch with `.cache/packaging/flathub`'s files, answering the two expected warnings ([Flathub](#flathub)).
8. **AUR upload**: in a clone of `ssh://aur@aur.archlinux.org/iwannaread.git`, copy `packaging/aur/PKGBUILD`, run `makepkg --printsrcinfo > .SRCINFO`, build once with `makepkg -si` from the public tag, commit both files and push (the maintainer's AUR account and SSH key).
9. **GitHub release with the artifacts** (done 2026-12-18: [v0.1.0](https://github.com/Lightning-Studio-Soft/iwannaread/releases/tag/v0.1.0), the `.deb` 37.1 MB, the AppImage 86.4 MB, the Flatpak bundle 58.7 MB), built from the tag in a worktree checked out at it. Write the notes from the version's CHANGELOG.md section with its links made absolute (`https://github.com/Lightning-Studio-Soft/iwannaread/blob/<tag>/…`; relative links don't resolve on a release page), and add a short table of which file suits which desktop:
   ```sh
   scripts/vm/distro/run.sh jammy image   # once: native.sh up needs the Ubuntu image
   scripts/packaging/native.sh up && scripts/packaging/native.sh all && scripts/packaging/native.sh down   # .deb and AppImage, .cache/packaging/native/
   nix develop .#flatpak -c scripts/packaging/flatpak.sh build && nix develop .#flatpak -c scripts/packaging/flatpak.sh bundle   # .cache/packaging/iwannaread.flatpak
   sha256sum iwannaread_0.1.0_amd64.deb iwannaread-0.1.0-x86_64.AppImage iwannaread.flatpak > SHA256SUMS
   gh release create v0.1.0 --title "iwannaread 0.1.0" --notes-file <the 0.1.0 section of CHANGELOG.md> \
     iwannaread_0.1.0_amd64.deb iwannaread-0.1.0-x86_64.AppImage iwannaread.flatpak SHA256SUMS
   ```
10. **Afterwards** (done 2026-12-18 for 0.1.0; Flathub and the AUR, steps 7 and 8, are still open): the README's "No release is published yet" paragraph, ROADMAP's Packaging items, and `~/dev/docs/STUDIO.md` and the workspace AGENTS.md row (stage: released), as studio rule 7 asks.

## What was not tested

- **Real desktops.** Here every run was nested: KWin `--virtual` with the KDE portal stack, cosmic-comp on Xvfb, and headless sway. Since then the Flatpak has run on a real Fedora 44 KDE Plasma session in a VM ([`fedora.md`](fedora.md)); no real COSMIC or GNOME session yet, and no real GPU driver stack other than this machine's RADV and the VM's software rendering.
- **Flatpak on niri and Hyprland.** S4 found that niri hides layer-shell like sway; Hyprland was not tested.
- **The tray inside the Flatpak against a real StatusNotifierWatcher.** Done since on Fedora KDE: the item is registered with Plasma's panel and its icon shows ([`fedora.md`](fedora.md)).
- **GlobalShortcuts from the Flatpak.** Done since on Fedora KDE: KDE's dialog after the setup, then Alt+Shift+A toggling Arrange ([`fedora.md`](fedora.md)).
- **The Secret Service from the Flatpak.** Done since on Fedora KDE: an OpenRouter key saved in `ksecretd` from the setup, and read back at the next start ([`fedora.md`](fedora.md)).
- **Capture cards from the Flatpak.** A v4l2loopback card works from the Flatpak on Fedora KDE (`--device=all`, the seat's access to `/dev/video20`; [`fedora.md`](fedora.md)). A real card is still untested.
- **The Flatpak on a distribution other than NixOS.** Done since: Fedora 44 KDE with SELinux enforcing and firewalld ([`fedora.md`](fedora.md)).
- **Flathub submission.** Prepared and linted ([Flathub](#flathub)); waiting on a public repository with the `v0.1.0` tag, and the maintainer's yes to submit.
- **The native packages on a real GPU, on Wayland desktops other than headless sway, on GNOME, on Fedora (they need its `pipewire-libs`; no `.rpm` exists), and the AppImage on a distribution without FUSE 3.** The `.deb` and AppImage ran on X11 Xfce in a VM with software rendering only.
- **The overlay's click-through, focus and capture exclusion in the native packages.** The VM runs checked start, download, translation and the screen; the e2e suites check the rest on the same code from the dev shell.
- **The Nix package on KDE, sway, Hyprland or niri** (only COSMIC here; the dev-shell builds of the same code pass those e2e suites), **on a non-NixOS host (nixGL), and the NixOS module in a booted system.** The module was evaluated only.

## Changes outside `packaging/`

For merging into `phase-2`. None touches `crates/pipeline`, `crates/translate`, `crates/ui` or `crates/app/src/{overlay,settings,run}.rs`.

| File | Change |
|---|---|
| `crates/app/src/first_run.rs` (new) | The first-run model download, the download notice in the overlay, `download-models`, and `IWR_OPUS_MT_DIR` for the installed OPUS-MT. Three unit tests. |
| `crates/app/src/main.rs` | `run` calls `first_run::prepare` first. New `download-models` verb. Usage text. |
| `crates/app/Cargo.toml`, `Cargo.lock` | `iwr-models` and `tokio` (`rt`, `time`) for the app on Linux, `tempfile` for tests. All were already in the lock. |
| `models.toml` | New `opus-mt-ja-en` entry (`default_download = true`, Apache-2.0, five files with sizes and SHA-256). |
| `crates/models/src/remote.rs`, `crates/models/tests/remote.rs` | `check-remote`: a model card with no licence is checked against its `base_model`'s card (the transformers.js export has none). New test. |
| `crates/models/src/licence.rs`, `crates/models/src/manifest.rs` | Tests expect `opus-mt-ja-en` in the default set. |
| `flake.nix` | `packages.x86_64-linux.{iwannaread,default}`, `nixosModules.default`, `checks.x86_64-linux.nixos-module`, and `appstream` plus `desktop-file-utils` in the `.#flatpak` shell. |
| `ROADMAP.md`, `docs/verification/README.md` | Packaging items and the evidence index. |
| `AGENTS.md`, `CLAUDE.md` | Commands, displays 240–249, "Packaging: what to know", and the worktree guard's command limits. |
| `scripts/e2e/packaging.sh`, `scripts/e2e/packaging-all.sh`, `scripts/packaging/*` (new) | Build, test and fact-collection scripts. |

Added on 2026-12-02 (`lane/packaging`; no file under `crates/` changed):

| File | Change |
|---|---|
| `packaging/flathub/` (new) | The Flathub manifest (`type: git`) and `flathub.json`. |
| `packaging/com.lightningstudiosoft.iwannaread.metainfo.xml` | Licence placeholder marked as waiting on the maintainer, vcs-browser URL, three screenshots with captions, branding colours, the overlay's Wayland or X11 needs. |
| `packaging/screenshots/` (new) | The three store screenshots. |
| `packaging/linux/iwannaread`, `packaging/deb/`, `packaging/appimage/AppRun`, `packaging/aur/PKGBUILD` (new) | The launcher and the `.deb`, AppImage and AUR files. |
| `scripts/vm/distro/run.sh` (new) | Throwaway VMs from cloud images (jammy, noble, trixie, arch). |
| `scripts/packaging/{native,native-build,vm-test,aur,screenshots}.sh` (new), `scripts/packaging/flatpak.sh` | Builds, VM tests, screenshots; `flathub-tree`, `flathub-build`, `flathub-lint`. |
| `flake.nix` | `python3` in the `.#flatpak` shell (the screenshot server for `flathub-build`). |

**Suggested follow-up in `crates/pipeline/src/models.rs`** (yours to merge): find the installed OPUS-MT (`<root>/opus-mt-ja-en/<revision>/`) like the installed OCR models, through `iwr_models::model_dir`. Then `first_run` no longer needs to set `IWR_OPUS_MT_DIR`.

## Problems found on the way

- **The Nix package's closure was 3.5 GiB.** With `rust-src` in the toolchain, rustc writes the toolchain's store path into std's panic locations, so the package kept the whole compiler and its docs alive. The package is now built with `rust-bin.stable.latest.minimal`, and `disallowedReferences` fails any build that references the compiler.
- **`allowBuiltinFetchGit` re-fetched every fork at evaluation** whenever `XDG_CACHE_HOME` changed (under the harness, on every `nix run`). The six forks now have `outputHashes`.
- **ort's `copy-dylibs` made the Nix package ship a second ONNX Runtime** in `$out/lib`. It is deleted in `postInstall`.
- **The user's git config has an LFS filter but no git-lfs.** flatpak-cargo-generator's clone of the cosmic-text fork failed until the scripts set `GIT_CONFIG_GLOBAL=/dev/null`.
- **flatpak-cargo-generator cloned into `~/.cache/flatpak-cargo`.** Those clones were removed, and the script now points `XDG_CACHE_HOME` into `.cache/packaging`.
- **`flatpak run` passes the host's environment into the sandbox.** The harness's `IWR_CONTROL_SOCKET` overrode the launcher's shared-directory socket, so the host could not reach the overlay. The e2e script unsets it; a user who sets it on purpose gets their own value.
- **The AppImage run passed every functional check while the game was black.** Only looking at the screenshot caught it, so every run now has pixel probes beside the bar.
- **nix-appimage's runtime drops the app's arguments with `--appimage-extract-and-run`.** Without FUSE it unpacks anyway (into `$XDG_CACHE_HOME/appimage-run`), and the unpacked tree is read-only, so the e2e script makes it writable before deleting a session.
- **The first `nix-cosmic` attempt lost its compositor**: cosmic-comp logged `XOpenDisplayFailed` against its Xvfb, and the game could not connect. The retry passed. This is a harness flake, not a packaging problem.
- **github.com/microsoft/onnxruntime answers 404** (2026-12-02): release tarballs and `ort-source`'s source cannot be fetched. Every package now takes ONNX Runtime from the `onnxruntime-webgpu` wheel on PyPI ([Flathub](#flathub)).
- **jammy's PipeWire 0.3.48 is too old for `libspa` 0.9.2** (`spa_video_info_raw` has no `flags`). The build uses PipeWire 0.3.65's headers against jammy's library ([Native packages](#native-packages-deb-appimage-aur)).
- **flatpak-builder only writes full screenshot URLs with `--compose-url-policy=full`**, and a cached build skips the compose step: the first `flathub-build` left relative URLs, and the repo lint failed with `appstream-external-screenshot-url` and `appstream-remote-icon-not-mirrored`. A trailing slash on `--mirror-screenshots-url` gives `media//io/…`. `flathub-build` now passes the policy and no slash; rebuild with `IWR_FP_EXTRA=--disable-cache` after changing them.
- **The test game needs `libxkbcommon-x11`** on X11 (winit panics without it); the app itself does not. `vm-test.sh provision` installs it.
- **Debian 13's cloud image boot-loops after GRUB** in this QEMU; Ubuntu 24.04 is the clean test desktop instead.
- **ort-sys 2.0.0-rc.13's `copy-dylibs` panics with Cargo 1.100's build-dir layout** (Arch's Rust). Fixed by the vendored `third_party/ort-sys` ([ort-sys and Cargo 1.100](#ort-sys-and-cargo-1100)).
- **The AppImage needs `libpipewire-0.3.so.0` from the host**: on a minimal Arch without it, it fails at load time. Desktop installs with PipeWire have it.
