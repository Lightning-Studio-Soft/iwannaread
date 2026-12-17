# Dev environment
Read before changing `flake.nix`, a dev shell or a `.nix` file, when a tool seems missing, or before timing anything on the GPU.

## Nix shells

Everything runs through the flake from the repo root: `nix develop -c <command>`. The shells are:
- default;
- `.#gnome`: GNOME Shell and Mutter (agent-notes/capture.md "Headless GNOME");
- `.#llm`: llama.cpp with Vulkan;
- `.#flatpak`: flatpak-builder, plus `appstreamcli` (agent-notes/packaging.md "Flatpak builds");
- `.#nightly`: the latest nightly Rust that ships Miri, plus cargo-fuzz (L0: `scripts/fuzz.sh`, `scripts/asan.sh`, `cargo miri test`). Its target dirs (`target/asan`, `target/miri`, `fuzz/target`) are large: delete them when done;
- `.#windows`: MinGW linker and Wine. `cargo test --target x86_64-pc-windows-gnu` runs Windows test binaries under Wine. The shell clears `DISPLAY`/`WAYLAND_DISPLAY` so Wine never opens dialogs on the live desktop, and keeps its prefix in `/tmp/iwr-wineprefix-<uid>`, or `IWR_WINEPREFIX` (agent-notes/wine.md).

The shell sets `LD_LIBRARY_PATH` for the libraries wgpu, winit and iced dlopen. `IWR_FONT_REGULAR`/`IWR_FONT_BOLD` point at Noto Sans CJK, which the overlay loads explicitly so text renders the same everywhere.

## Nix gotchas

- New files must be `git add`-ed before the flake can see them.
- `nix build` and `nix develop` can offload builds to the remote builders in `/etc/nix/machines`, one of which may be someone's Windows PC: pass `--builders ''` (or `--option builders ''`) for anything that may build. A lane once built two derivations there for minutes.
- `nixpkgs#…` resolves to the system's local nixpkgs, not the `flake.lock` pin. Use `nix build --inputs-from . nixpkgs#<pkg>` to pin to the flake.
- Never call `builtins.getFlake` on the repo path from a `.nix` file. It copies the whole working tree, `target/` and `.cache/` included, into the store on every call. To use the locked inputs, read `flake.lock` and `fetchTarball` them by `narHash`, as `spikes/hooked-wine/toolchain.nix` does.

## Rust toolchain

Rust is stable (1.99) from rust-overlay, with std for `x86_64-pc-windows-msvc`, `aarch64-apple-darwin` and `x86_64-apple-darwin`. Cross-checks and Windows tests: agent-notes/wine.md "Tests that fail only elsewhere". The Nix package builds with a toolchain without `rust-src` (agent-notes/packaging.md "Nix package").

## GPU

The pipeline's OCR can run on the GPU through WebGPU/Vulkan (agent-notes/pipeline.md "OCR on the GPU"); a machine with a small VRAM carve-out and shared memory (an iGPU) shares it with other sessions, so check what is free before a GPU run. Without a usable Vulkan device everything falls back to the CPU.


## Python

There is none on the system path. `nix shell nixpkgs#python3Packages.<pkg>` does not give an importable package; use `python3.withPackages` through `nix shell --impure --expr …` (see `tools/mt-eval/README.md`). Run downloaded Python with `-I -B`.

## Flatpak on this machine

The Flathub user remote and the freedesktop 26.08 runtimes are installed. Under the harness, `FLATPAK_USER_DIR` is exported, because the scratch `XDG_DATA_HOME` would otherwise hide the user installation.

## Disks

- Cargo target dirs, model downloads, VM disks and packaging output are big (tens of GB). Keep them on a disk with room and reach them through symlinks, so every path in scripts and docs stays the same: `target` (per checkout and worktree), `.cache/models` (worktrees link to the main checkout's), `.cache/vm`, `.cache/packaging`.
- A new worktree's `target` should be a symlink from the start; remove the directory it points to when the worktree goes. Never move a `target` while cargo runs there.
