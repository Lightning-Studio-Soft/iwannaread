# Packaging
Read before working on the Flatpak and Flathub form, the Nix package, the .deb, AppImage and AUR package, the Windows installer, the macOS app and DMG, the desktop file and metainfo, or the first-run model download.

## Packaging: what to know

Report: `docs/phase2/packaging.md`. Files: `packaging/` (desktop file, metainfo, icon, `flatpak/`, `nix/`), `scripts/packaging/`, `scripts/e2e/packaging.sh`.
- Commands:
  ```sh
  nix build .#iwannaread && nix run .#iwannaread -- run --translator opus-mt   # the Nix package; nixosModules.default; nix build .#checks.x86_64-linux.nixos-module
  nix develop .#flatpak -c scripts/packaging/flatpak.sh deps|build|bundle|install|lint   # the Flatpak, in scratch installations under .cache/packaging
  nix develop -c scripts/e2e/packaging.sh flatpak-kde|flatpak-sway|flatpak-cosmic-raw|nix-cosmic|nix-cosmic-default-engine|appimage-cosmic <display> docs/verification/phase2/packaging   # all: scripts/e2e/packaging-all.sh
  ```
- Displays 240–249: 240 flatpak-kde, 241 flatpak-sway, 242 flatpak-cosmic-raw, 243 nix-cosmic, 244 appimage-cosmic, 245 nix-cosmic-default-engine; runtime dirs iwr-rt247 podman, iwr-rt248 the ONNX Runtime source build, iwr-rt249 flatpak-builder.
- The app id is `com.lightningstudiosoft.iwannaread`; packages must install `<APP_ID>.desktop` for the GlobalShortcuts portal.
  - **It was `<old-app-id>` until 2026-12-05** (docs/decisions/0005). Anything that names the id changes with it: the five files in `packaging/` (their names too), `shell::APP_ID`, KDE's shortcut component, the control socket, `~/.var/app/<id>`. Old-id mentions that stay are the rename's own: `crates/app/src/id_move.rs`, the metainfo's `<provides>`/`<replaces>`, the desktop file's `X-Flatpak-RenamedFrom`, and dated evidence.
  - **The Flatpak moves the old id's files itself** (`id_move.rs`, once, through `flatpak-spawn --host`): Flatpak's own migration needs an end-of-life rebase from a remote, which a bundle does not have. `nix develop -c scripts/vm/fedora/id-move.sh OUT` plays it on the Fedora VM with an old-id bundle (`.cache/packaging/old-id.flatpak`, from a build before the rename) and the new one. Run anything detached over its ssh with `setsid -f sh -c '…' </dev/null >/dev/null 2>&1`, or the call never returns.
  - **flatpak-builder wants `fb-state`, `fb-build` and `repo` on one file system** (real directories in `.cache/packaging`; a symlink to `/mnt` for one of them fails with "not on the same filesystem"), while the build installation `flatpak-build-user` can be a symlink to `/mnt`.
- **Models are not in any package.** `iwannaread run` downloads OCR and OPUS-MT (134 MB) on first use into the models directory (`crates/app/src/first_run.rs`), showing the progress in the overlay alone; `iwannaread download-models` does it on its own; `IWR_NO_MODEL_DOWNLOAD=1` turns it off.
  - The pipeline finds OPUS-MT only in the developer layout (`<root>/Xenova__opus-mt-ja-en`) or through `IWR_OPUS_MT_DIR`, which `first_run` sets for the installed layout.
  - Tests seed the models from the main checkout's `.cache/models` and check them with `iwr-models verify`.

## Flatpak builds

`scripts/packaging/flatpak.sh`:
- Everything lives in scratch installations, `.cache/packaging/flatpak-build-user` (SDK, rust-stable, llvm22) and `flatpak-test-user` (the bundle; installing it fetches the runtime from Flathub). The user's own `~/.local/share/flatpak` is never touched.
- flatpak-builder runs `appstreamcli` on the host; the `.#flatpak` shell has it.
- **The user's git config has an LFS filter but no git-lfs binary**, and the cosmic-text fork has LFS fonts, so every clone fails. The script sets `GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1`. Cargo (libgit2) never runs LFS either.
- flatpak-cargo-generator clones git dependencies into `$XDG_CACHE_HOME/flatpak-cargo` (default `~/.cache`); the script points `XDG_CACHE_HOME` into `.cache/packaging`.
- Regenerate `packaging/flatpak/cargo-sources.json` whenever `Cargo.lock` changes: `IWR_FP_GEN_REV=9d86d336a39b9af38b86f114b6ce5820fe260f91 nix develop -c scripts/packaging/flatpak.sh sources` (the flatpak-builder-tools commit used on 2026-12-01; its output matched the earlier file in every unchanged crate). Check that `git diff` touches only the crates `Cargo.lock` changed.
- `scripts/packaging/flatpak-sources-check.sh` (CI `notices` job) fails when `cargo-sources.json` misses a crate in `Cargo.lock`: the Flatpak build failed at the 0.1.0 candidate that way (docs/phase2/release-qa.md).
- The Rust build takes about 2 minutes inside flatpak-builder on this machine; the first `deps` download is about 1.5 GB.
- The Flatpak ships Microsoft's ONNX Runtime 1.27.0 WebGPU build (`packaging/flatpak/onnxruntime-webgpu.yml`; agent-notes/pipeline.md "OCR on the GPU").

## Running the Flatpak in tests

- `HOME=<scratch>` (the app's data goes to `$HOME/.var/app/<id>`) and `FLATPAK_USER_DIR=<test installation>`; give it the harness's buses and runtime dir. `--filesystem=<evidence dir>` for logs is test-only, never in the manifest.
- The control socket is `$XDG_RUNTIME_DIR/app/com.lightningstudiosoft.iwannaread/iwannaread.sock` (the launcher `packaging/flatpak/iwannaread.sh` sets `IWR_CONTROL_SOCKET`), shared by every instance and by the host.
- **Only KWin shows the overlay inside the sandbox** (S4): COSMIC, sway and niri hide layer-shell and ext-image-copy-capture from Flatpak apps, so `run` exits with status 3 there. The documented opt-in override (`--nosocket=wayland --filesystem=xdg-run/<socket> --env=IWR_WAYLAND_DISPLAY=<socket>`) gives the app the compositor's own socket.
- Under the harness, `FLATPAK_USER_DIR` is exported, because the scratch `XDG_DATA_HOME` would otherwise hide the user installation.

## Nix package

`packaging/nix/package.nix`:
- The fork git dependencies need `cargoLock.outputHashes`; after a fork update, set the changed one to `lib.fakeHash` and copy the hash from the error. No CI job builds this package: run `nix build --builders '' .#iwannaread` after every fork update. (`allowBuiltinFetchGit` re-fetched every repository at evaluation whenever `XDG_CACHE_HOME` changed, e.g. under the harness.)
- `ort-sys` copies the ONNX Runtime it linked next to the binary and the cargo install hook ships it; `postInstall` deletes `$out/lib` so the RUNPATH keeps nixpkgs' onnxruntime.
- **Build the package with a toolchain without `rust-src`** (`rust-bin.stable.latest.minimal`). With `rust-src` present, rustc writes the toolchain's store path into std's panic locations, and the closure gained the whole toolchain, docs included (3.5 GiB instead of 1.0). `disallowedReferences` now fails such a build.
- **The dev shell leaks into package tests**: `IWR_FONT_*` and `LD_LIBRARY_PATH` (with onnxruntime) would hide a broken package. `packaging.sh` unsets them for the app.

## Flathub form

`packaging/flathub/` is what goes in the Flathub repo: the manifest with `type: git` (tag `v0.1.0`, `commit: RELEASE_COMMIT` to fill in) and `flathub.json`. Report: docs/phase2/packaging.md "Flathub".
- `nix develop .#flatpak -c scripts/packaging/flatpak.sh flathub-build` builds it with the git source pointed at HEAD (`flathub-tree local`) and the screenshots served on 127.0.0.1:47681 (`IWR_FP_SHOTS_PORT`); `flathub-lint` runs the Flathub linter, appstreamcli and desktop-file-validate.
- **Full screenshot URLs need `--compose-url-policy=full`, and a cached build skips the compose**: after changing compose options, rebuild with `IWR_FP_EXTRA=--disable-cache`. `--mirror-screenshots-url` without a trailing slash (else `media//io/…`).
- **flatpak-builder-lint**: `flatpak run --command=flatpak-builder-lint org.flatpak.Builder` from the build installation (`flatpak.sh deps` installs org.flatpak.Builder there), with `HOME` set to a scratch dir (else "mkdirat: Read-only"). Running flatpak-builder itself through org.flatpak.Builder does not find the SDK there; use nix's flatpak-builder. Run it in a private session (`dbus-run-session` with `XDG_RUNTIME_DIR` set to a scratch dir, `WAYLAND_DISPLAY` and `DISPLAY` unset): from the agent shell, `flatpak run` reached the live session bus for flatpak-session-helper (2026-12-05; it failed and changed nothing).
- Expected while the repo is private: error `appid-url-not-reachable`, appstream `url-not-reachable` and `screenshot-image-not-found`. Expected warnings: `finish-args-flatpak-spawn-access` (the USB power fix), `finish-args-only-wayland`.
- The app is GPL-3.0-or-later (docs/decisions/0003): `<project_license>` in the metainfo, `packaging/deb/copyright`, the PKGBUILD and `Cargo.toml`. `flathub-lint` still prints NOT READY TO SUBMIT if the old placeholder `LicenseRef-pending-owner-decision` ever comes back.
- Screenshots: `nix develop -c scripts/packaging/screenshots.sh all <out>` (displays 312–314) translates the mini games with the release binary; copy the chosen ones to `packaging/screenshots/` and oxipng them.

## Native packages: .deb, AppImage, AUR

Report: docs/phase2/packaging.md "Native packages". Built in VMs from cloud images (`scripts/vm/distro/run.sh jammy|noble|arch image|create|start|wait|ssh|put|fetch|shot|stop`; one VM at a time, 6 GiB; state in `.cache/vm/<distro>`).
- Build: `scripts/packaging/native.sh up && scripts/packaging/native.sh all` in Ubuntu 22.04 (glibc 2.35) → `.cache/packaging/native/` (the `.deb`, the AppImage, facts, and `tools/` with the mini games for the test VMs). Guest side: `scripts/packaging/native-build.sh`.
- Test: `scripts/packaging/vm-test.sh provision`, then `appimage|deb <out>` on Ubuntu 24.04 Xfce (X11). AUR: `scripts/packaging/aur.sh up|build <out>|run <out> pkg|appimage|down` on Arch, headless sway in the guest.
- One install layout everywhere: `<prefix>/lib/iwannaread/{bin,lib,libexec}`, RUNPATH `$ORIGIN/../lib` (patchelf), and `packaging/linux/iwannaread` as `<prefix>/bin/iwannaread` (sets `IWR_FONT_*`, runs `run` with no arguments). The app finds the USB helper at `<exe dir>/../libexec/`.
- **ONNX Runtime comes from the `onnxruntime-webgpu` 1.27.0 wheel on PyPI** (sha256 `fe5e49e0…`) in every package: github.com/microsoft/onnxruntime answers 404 since 2026-12-02.
- **Ubuntu 22.04's PipeWire (0.3.48) is too old for `libspa` 0.9.2's bindings**: `native-build.sh` uses PipeWire 0.3.65's headers through custom `.pc` files and links the system library.
- The binary needs GLIBC_2.35; keep building on jammy, not newer.
- Debian 13's cloud image boot-loops after GRUB in this QEMU: don't use `trixie`.
- The VM has no DRI3 or 3D: Mesa renders in software; the mini game needs `libxkbcommon-x11-0` on X11.
- **ort-sys 2.0.0-rc.13 panicked under Cargo 1.100** (copy-dylibs and the new build-dir layout): fixed by the vendored `third_party/ort-sys` (`[patch.crates-io]`; docs/phase2/packaging.md "ort-sys and Cargo 1.100"). Drop it when oar-ocr moves to ort rc.15+. Keep `CARGO_TARGET_DIR` absolute.
- namcap on the package: 8 warnings are expected (4 unused libraries from ONNX Runtime and the loader, 4 dependencies used through dlopen or by path). `!debug`: a split `-debug` package gives namcap errors on its `.build-id` links.
- The AppImage needs the host's `libpipewire-0.3.so.0`; a minimal Arch without it fails at load time.
- Never tag the real repository for a test: `aur.sh build` tags a bare clone under `.cache/packaging/aur-src` and points a copy of the PKGBUILD at it.

## llama-server in every package

Report: docs/phase2/local-ai.md "Part 3". "Run by iwannaread" needs `llama-server` (found by `crates/local-ai/src/server.rs` `find_server`: `$IWR_LLAMA_SERVER`, next to the binary, `<prefix>/libexec/iwannaread/`, `PATH`).
- **One pin: `packaging/llama-cpp.toml`** (tag, commit, source and tarball sha256, SPIRV-Headers tag). The Windows and macOS assets the app downloads itself are in it too (`crates/local-ai/src/runtime.rs` repeats them; `check` compares). `scripts/packaging/llama-pin.sh get KEY|check` reads it; `check` (CI, after `flatpak-sources-check.sh`) fails when the Flatpak module, `native-build.sh` or any other file names another release. Bump: edit the toml, then the literals `check` names in `packaging/flatpak/llama-cpp.yml`, and `source_nix_hash` (build `.#llama-server` with a fake hash and copy the real one from the error).
- **Flatpak and Nix build it from source with Vulkan** (`packaging/flatpak/llama-cpp.yml`: `buildsystem: simple`, cmake by hand, `GGML_BACKEND_DL`, `GGML_CPU_ALL_VARIANTS`, a nested `spirv-headers` module because the 26.08 SDK has glslc and the Vulkan headers but no SPIRV-Headers cmake config; `LLAMA_BUILD_UI=OFF` and `LLAMA_USE_PREBUILT_UI=OFF` because the web UI needs npm and the network. `packaging/nix/llama-server.nix` overrides nixpkgs' `llama-cpp-vulkan` to the pin and drops npm). `llama-server` alone is 795 ninja steps.
- **.deb and AppImage carry the official `ubuntu-vulkan-x64` tarball** (sha256 in the toml), unpacked by `native-build.sh stage` into `<prefix>/lib/iwannaread/llama/` (`llama-server`, `libllama-server-impl.so`, `libllama*`, `libmtmd`, `libggml*`, the 14 CPU variants and `libggml-vulkan.so`; its RPATH is `$ORIGIN`). `bin/llama-server` is a symlink to `../llama/llama-server`: `$ORIGIN` and ggml's backend directory both resolve through `/proc/self/exe`, so the symlink works. `dpkg-shlibdeps` reads the llama libraries too; `deb` fails when Depends lacks libvulkan1, libgomp1 or libssl3.
- **AUR uses Arch's own `llama-cpp` + `ggml-vulkan`** (1.0.0, `/usr/bin/llama-server` on `PATH`), not the pin; the app's flags work on it (Arch VM run).
- Layouts: Flatpak `/app/libexec/llama-server` -> `llama/llama-server`; Nix `$out/libexec/iwannaread/llama-server` -> the store's `bin/llama-server`; native `<prefix>/lib/iwannaread/bin/llama-server`.
- **The version differs from the AUR's**: 1.1.1 (b13007) in the others, 1.0.0 (build 12359) in Arch. Both start with the same flags.
- Tests: `scripts/e2e/local-ai.sh packaged <display> <out>` with `IWR_LA_APP=<package binary> IWR_LA_EXPECT=<regexp for the server path>` (Nix package on nested sway); `IWR_PKG_LOCAL_AI=1 scripts/e2e/packaging.sh flatpak-kde …` (the Flatpak: the server is found from the host by scanning `/proc` for `comm=llama-server` with the run's `IWR_DEBUG_EVENTS` value, because the sandbox has its own PID namespace); `scripts/packaging/vm-test.sh local-ai deb|appimage <out>` and `scripts/packaging/aur.sh local-ai <out>` (after `deb`/`appimage`, or `run <out> pkg`). A VM has no graphics card, so `vm-test.sh local-ai` runs three times: as is with Qwen3 (refused: "this PC has no graphics card, and only Hy-MT3 1.8B runs without one", from the packaged server's own `--list-devices`); as is with the real Hy-MT3 1.8B and no faked card (it runs on the processor, `--device none -ngl 0 -t N`, and translates: the 6 GiB VM's answer is slow, see docs/phase2/local-ai.md "Part 4"); and with `IWR_LOCAL_AI_DEVICES` faking a card, where the real server runs Qwen3 on Mesa's software Vulkan. `first-start.sh`'s stand-in file must never be named like a `cpu_ok` model, or the Flatpak loads a fake file on the processor. The `translator` field of a translation is the model's name (`Qwen3-0.6B-Q4_K_M`), not `model`.
- **The Fedora VM's guest reads `/repo` over 9p, which does not follow host symlinks**: `.cache/packaging/iwannaread.flatpak` and `.cache/vm/kde/` must sit in real directories of the checkout (a worktree whose `.cache/vm` links to `/mnt/data` needs a real `.cache/vm` with links for the other entries and a real copy of `kde`).

## AppImage

The shipped AppImage is the conventional one ("Native packages" above). The old nix-appimage bundle (`scripts/packaging/appimage.sh`) finds no GPU (`Available adapters: []`) and paints the game black: don't revive it. Rootless podman does not work in this sandbox (`Error: no such file or directory`, even with scratch `--root`/`--runroot`): use the VMs.

## Windows installer

Report: docs/phase3/windows-package.md; decision: docs/decisions/0006. Files: `packaging/windows/` (the NSIS script, README, finish bitmap), `scripts/packaging/windows.sh` (build|stage|setup|zip|tools), `scripts/packaging/windows-wine-test.sh`, `scripts/packaging/windows-test.ps1` (runner only), `.github/workflows/windows-package.yml`, `crates/cli` (`iwannaread-start`, `iwannaread-setup-helper`, `windows/resources.rs` and the `.ico`, also linked into `iwannaread.exe` by `crates/app/build.rs`).
- **Signing** (report, "Signing"): `scripts/packaging/windows.sh sign BIN` before `stage`, and `IWR_SIGN=1` for `setup`; `scripts/windows/sign.sh --check` first. It needs `IWR_WIN_HOST` and `IWR_WIN_SIGNING` (a metadata file kept outside the repository; never write the account's names here). Sign before packing: a file changed after packing no longer matches `SHA256SUMS`. `makensis` calls `sign.sh` itself for the uninstaller (`!uninstfinalize`) and the setup program (`!finalize`).
- Here, without Windows: build the programs with MinGW (`nix develop .#windows -c cargo build --target x86_64-pc-windows-gnu -p iwannaread -p iwannaread-cli`, with `ORT_LIB_LOCATION` from `scripts/ci/ort.sh win-x64`), then `scripts/packaging/windows.sh tools bash scripts/packaging/windows.sh stage|setup|zip …`. The Wine test needs an "older" setup: copy the stage dir to `<stage>-old` (and `<stage>.helper.exe` to `<stage>-old.helper.exe`), add `old-only.txt`, `setup <stage>-old OUT 0.0.9`; then `nix shell --inputs-from . nixpkgs#wineWow64Packages.stable -c scripts/packaging/windows-wine-test.sh NEW OLD`. The setup program is 32-bit: the `.#windows` shell's `wine64` cannot run it.
- **No Microsoft runtime DLL in any package** (the FSF's GPL FAQ; 0006): our programs are `+crt-static` (`windows.sh build` sets it for MSVC), and `windows-test.ps1` fails if one imports `VCRUNTIME140`.
- NSIS reads `/D=` and `_?=` to the end of the command line, unquoted: under Wine pass a path with a space as two arguments, or Wine quotes it. `_?=` runs an uninstaller in place, so the caller waits; without it the uninstaller copies itself to TEMP and returns at once.
- The overlay does not run under Wine (`iced_wgpu image shader … E5008`, with vulkan, gl and tiny-skia alike): the "the app quits when asked" path is the runner's. A busy app for the forced close: `HTTPS_PROXY=http://10.255.255.1:9 wine iwannaread.exe download-models`.
- Never run `windows-test.ps1` or a setup on a machine someone uses: it installs, edits the user's PATH and Credential Manager. It refuses outside a GitHub-hosted runner.
- The app takes its font only from `IWR_FONT_*` and prints usage with no arguments, which is why `iwannaread-start.exe` exists; if the app learns both, the Start menu can point at `iwannaread.exe` and `iwannaread-start.exe` can go.

## macOS app and DMG

Report: `docs/phase4/mac-package.md`. Files: `scripts/packaging/mac.sh` (`build`, `app OUT`, `dmg APP OUT`, `all OUT`, `icon`), `scripts/packaging/mac-test.sh DMG OUT`, `packaging/macos/` (`Info.plist` template, `iwannaread.icns`, `icns.py`), `.github/workflows/mac-package.yml`.
- **arm64 only**: ONNX Runtime's NuGet package (`scripts/ci/ort.sh`) has no `osx-x64`. The layout is the one `crates/app/src/mac.rs` reads: `Contents/MacOS/iwannaread`, `Contents/Frameworks/libonnxruntime.1.dylib` (the library's install name, a real file, found through build.rs's `@executable_path/../Frameworks` rpath), the Noto `.ttc` files in `Contents/Resources`.
- **`build` does not take ort.sh's `RUSTFLAGS`**: its rpath names the download folder, and `mac-test.sh` fails any absolute `LC_RPATH`. It sets `MACOSX_DEPLOYMENT_TARGET=14.0` (Info.plist's `LSMinimumSystemVersion`) and remaps the checkout and home paths out of the program.
- **Signing is ad hoc and without the hardened runtime**: the library first, then the bundle. With an ad-hoc signature the hardened runtime's library validation would refuse the Frameworks dylib; it belongs to Developer ID signing (report, "What signing and notarising need"). An ad-hoc signature changes per build, so macOS asks for Screen Recording again after every update.
- **`DYLD_PRINT_LIBRARIES` must be set by bash itself**, not through `env`: SIP strips `DYLD_*` whenever a system program starts. dyld prints `dyld[PID]: PATH`.
- **The icon is committed**, made from `packaging/icons/<id>.svg` by `mac.sh icon` (Nix's rsvg-convert, PNG entries 16 to 1024 px): macOS has no SVG renderer to make it at build time. Regenerate when the SVG changes.
- **A test Mac**: a run on a shared Mac checks its session is unlocked first (`scripts/mac/overlay-e2e.sh`) and opens only test windows; the runner workflow needs neither. A workflow runs by `workflow_dispatch` only once it is on `main`; before that, a pull request that touches its paths runs it.
- `scripts/ci/changes.sh` sends `packaging/macos/` and `scripts/packaging/` to no ci.yml job: `mac-package.yml` names its own paths.

## Third-party notices and the release

Report: docs/phase2/packaging.md "Third-party notices" and "Release steps".
- `THIRD-PARTY-NOTICES` is generated: `nix develop -c scripts/notices.sh` after any `Cargo.lock`, `models.toml` or `packaging/notices/` change; CI's `notices` job runs `--check`. The binary embeds it (`iwannaread --credits`, `crates/app/src/about.rs`), so the Nix package's fileset must list it and `LICENSE`.
- Every package installs it (native-build.sh `stage`, the PKGBUILD, both Flatpak manifests' `license-files`, package.nix, `mac.sh app` in `Contents/Resources`). File lists without a VM: `nix shell nixpkgs#dpkg nixpkgs#fakeroot nixpkgs#patchelf nixpkgs#unzip nixpkgs#binutils nixpkgs#file nixpkgs#squashfsTools -c scripts/packaging/host-contents.sh <binary>`.
- **Never execute an AppImage here to inspect it**: NixOS runs AppImages through appimage-run (binfmt), which starts the app (with your arguments). Unpack with `unsquashfs -o <runtime ELF size>`, as `host-contents.sh` does.
- **`nix build` offloads to remote builders by default, one of them possibly a Windows PC you do not own**: build with `--builders ''`.
- The metainfo `<release>` date is a stand-in under a `RELEASE_DATE` comment until the tagging step runs `scripts/packaging/release-date.sh VERSION DATE` (also CHANGELOG.md and `packaging/deb/changelog`); `flathub-lint` says NOT READY TO SUBMIT while it is there.
