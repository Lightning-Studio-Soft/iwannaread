# AGENTS.md

For any coding agent or human. Each area has a note in `agent-notes/` (index below): commands, gotchas, failed approaches. **Before changing an area, read its note's sections for your change**: list them with `grep -n '^## ' agent-notes/<note>.md` and Read those line ranges. Code and docs cite sections as AGENTS.md "<title>": find one with `grep -rn '^## <title>' AGENTS.md agent-notes/`.

## What this is

iwannaread is a real-time screen translator for visual novels, games, manga and books. It captures a game window, OCRs changed text, translates it with context, and shows the result in a movable, click-through overlay. GPL-3.0-or-later. For people: README.md and CONTRIBUTING.md.

- Plan and checklist: [`ROADMAP.md`](ROADMAP.md). Tick items only with evidence. Design rationale: [`reports/Real time screen translator design.md`](reports/Real%20time%20screen%20translator%20design.md). Spikes: [`docs/spikes/README.md`](docs/spikes/README.md). Evidence index: [`docs/verification/README.md`](docs/verification/README.md). Surface API: [`docs/surface-api.md`](docs/surface-api.md). Area reports: `docs/phase1/`, `docs/phase2/`.

## Scope rules

- Targets: desktop Linux first (Wayland layer-shell compositors, then X11 and GNOME via XWayland), then Windows, then macOS.
- Out of scope: gamescope, Steam Deck and other handhelds.
- UI stack: the playtron-os forks of `iced` and `iced_layershell` (exwlshelleventloop), and no other crate from their organisation.
- The overlay runs on iced_layershell on every platform. Other platforms are added as new backends behind a platform-neutral surface API, never through winit.

## Correctness bar: verify everything, keep the evidence

The goal is to verify correctness 100%. A claim without evidence is not done.
- Every visual or behavioural claim (overlay renders, click goes through, focus never moves, text is legible, capture excludes the overlay) needs evidence committed to the repo: screenshots in `docs/verification/<phase>/<topic>/NN-short-description.png`, logs or data next to them, and a report in `docs/spikes/` that links each image and states exactly what it proves.
- Look at every screenshot yourself before claiming it shows something: a blank, black or wrong image is a failure to report, not a pass.
- Record the exact commands used, and failures and partial results as they are. Never mark a ROADMAP item done because the code compiles.
- Prefer automated assertions (pixel probes, window-property queries, event counters), with a screenshot as the human-checkable proof.
- `oxipng` evidence PNGs before committing, never a golden. More: agent-notes/testing.md "Evidence".

## Rules for every task

1. **Every change reaches `main` through a pull request**: branch from `main`, push, open the PR (CONTRIBUTING.md "Sending a pull request"). Never push to `main`; never merge without the go-ahead of the person you work for (with a merge queue, add an approved PR to the queue instead of merging it directly). The repo squash-merges, so **the PR title is the commit subject and its description the commit message**: fill in every section of `.github/PULL_REQUEST_TEMPLATE.md` (Summary, Problem, Fix, Steps to reproduce, How it was tested, Screenshots, Not checked) in plain words, and delete its comments.
2. **A pull request that changes anything a person sees carries before-and-after screenshots in its description**. Commit them as evidence under `docs/verification/` and embed them with `https://github.com/Lightning-Studio-Soft/iwannaread/blob/<commit>/<path>?raw=true`, or attach them on GitHub. Read each PNG first; blur anything personal.
3. **Don't commit or push unless the person you work for asks**; commit by explicit path. Never push to the playtron-os fork repositories: changes for them go in `patches/` (plus a vendored copy in `third_party/` if the build needs it now).
4. **Nothing personal goes into any tracked line**: commits, PR text, code comments, test names, fixtures, docs. No person's name, email, account, home folder, machine name or address, no chat or agent session link, nothing about a particular person's machine or what someone said. Write the case in general words.
5. **Never touch your own live desktop.** Test in the nested harness (agent-notes/testing.md "Test in nested sessions, not on the live desktop"). Open no windows, overlays or fullscreen surfaces on a session people use (no screenshots, no test clients) unless the person you work for said so for that run.
6. **Your shell points at the live session** (`WAYLAND_DISPLAY`, `DISPLAY`, the session bus). Always `source <state>/env` from the harness before a client. Never write `start && source env && client &`: the `&` backgrounds the whole chain, so the client connects to the live session. Never run `loginctl` lock or unlock, nor call logind, nor a desktop's internal D-Bus API on a live session before the same call has worked in a VM.
7. **Never open `/dev/video0` or `/dev/video1`** (a webcam may switch on), and never guess a capture device: use the one the task names or a loopback or simulator device you made.
8. **Other people's machines are theirs.** Use a machine you don't own only when the person you work for says so for that task; its address and credentials never go into the repo or memory; captures show only the test's own windows (agent-notes/machines.md).
9. **Parallel jobs** each get their own X display number, state dir and short runtime dir (`$IWR_RT_BASE/iwr-rt<N>`, default `/tmp/iwr-<uid>`, from `scripts/rt.sh`: socket paths max 108 bytes). Numbers taken: agent-notes/testing.md "Parallel jobs".
10. **The machine may be shared**: record `/proc/loadavg` with every latency measurement, use `taskset -c 0-3` (4 physical cores) as a laptop proxy, never run two pipeline runs at once.
11. `pgrep -f` / `pkill -f` match your own shell and kill it: use `pgrep -x <name>`, a `[b]racket` pattern, or saved PIDs.
12. **`/tmp` fills up** (a shared tmpfs): on ENOSPC write under `.cache/` and run e2e scripts with `TMPDIR=$PWD/.cache/tmp`. Cargo target dirs and models are big: keep them on a disk with room behind a symlink (agent-notes/dev-env.md "Disks").
13. **Edit code with the Edit tool, not `perl`/`sed`, when the text contains `|`** (closures, match arms): an escaped `perl s|…|…|` rewrote the wrong place. `sed` is fine for single-line swaps without `|`.
14. **A change keeps its docs current in the same commit**.
15. A git-ignored `CLAUDE.local.md` and `internal/` may exist in a checkout: one person's private rules and notes. Never commit them; everything above holds without them.

## Dev environment

- Everything runs through the Nix flake from the repo root: `nix develop -c <command>`. Shells: default, `.#gnome`, `.#llm`, `.#flatpak`, `.#nightly`, `.#windows` (MinGW, Wine). New files must be `git add`-ed before the flake sees them. Details: agent-notes/dev-env.md.
- Rust is stable (1.99) from rust-overlay. The shell sets `LD_LIBRARY_PATH`.
- **ONNX Runtime** comes from nixpkgs (1.27.1): `ort = { version = "=2.0.0-rc.13", default-features = false, features = ["std", "ndarray", "api-27"] }`, `oar-ocr` with `default-features = false`; intra-op threads 4 or fewer and `session.intra_op.allow_spinning=0` (the defaults were 2–6× slower). Downloaded models: agent-notes/pipeline.md "Models".

## Build and test

```sh
nix develop -c cargo build --workspace
nix develop -c cargo fmt --all -- --check && nix develop -c cargo clippy --workspace --all-targets -- -D warnings
nix develop -c cargo test --workspace
nix develop -c cargo deny check
nix develop .#windows -c cargo check --workspace --all-targets --target x86_64-pc-windows-gnu   # Windows and macOS must keep building: gate new Linux-only crates and code
```

Every e2e, live, VM, Wine, fuzz, snapshot and packaging command: agent-notes/testing.md "Commands". The binary: `iwannaread run|overlay|probe|ctl <verb>` (agent-notes/app.md "The binary and ctl").

## Repository layout

| Path | Contents |
|---|---|
| `crates/` | The product: `core`, `capture`, `vision`, `translate`, `bus`, `store`, `models`, `ui`, `surface`, `pipeline`, `remote` (phone view), `app` |
| `tools/` | Test tools: `stimulus` (fake VN game), `wl-input` (virtual input), `capture-probe`, `pipeline-report`, `hdmi-sim` (fake capture card); `synth-ocr` and `mt-eval` are own workspaces |
| `spikes/`, `eval/` | Phase 0 experiments (each its own Cargo workspace); licence-clean evaluation data |
| `scripts/` | Harness (`nested`, `gnome`), `e2e`, VMs (`vm`), `packaging`, `replay`, `remote` |
| `third_party/`, `patches/` | Vendored, patched crates (the forks' `layershellev`, `iced_layershell`, `iced_winit`, and `ort-sys`), each documented; patch files to upstream |
| `packaging/` | Desktop file, metainfo, icon, Flatpak, Nix |
| `docs/` | Spike and area reports, evidence, surface API |
| `.github/` | CI (tier 1 every push, tier 2 nightly headless e2e), the PR and issue templates |

## Conventions

- Rust edition 2024, `rustfmt`, `clippy -D warnings`. No `unwrap()`/`expect()` on fallible runtime paths in library crates; tests and spikes may. `allow-unwrap-in-tests` covers only `#[test]` functions: integration-test files with helpers start with `#![allow(clippy::unwrap_used, clippy::expect_used)]`.
- Platform code lives only behind traits (`CaptureSource`, `OcrEngine`, `Translator`, `HotkeyProvider`, the surface API). `core`, `capture`, `vision` and `translate` have no UI dependencies.
- Capture frames carry `Frame::source` (`Window`, `Output`, or `External` for a capture card: never the overlay, no screen geometry) and `Frame::geometry` (the global logical rectangle, plus the scale). Anything drawn over the source text needs `CaptureSource::excludes_overlays()`, or OCR reads the overlay's own drawing. Map OCR boxes with `Frame::to_logical`.
- Tracing span names are fixed (`iwr_core::spans`): `capture.frame`, `preprocess`, `ocr.detect`, `ocr.recognize`, `translate`, `overlay.layout`, `overlay.present`.
- Fork revisions are pinned through `Cargo.lock`: git dependencies name the fork URL without a `rev`, so every crate shares one copy. Patched fork crates come in through `[patch]` in the root `Cargo.toml`.
- Model and font licences must allow redistribution; nothing non-commercial ships or downloads by default. Record each licence where it is used. The app is GPL-3.0-or-later (docs/decisions/0003): dependencies must be GPL-3.0-compatible (deny.toml), and code ported from GPL-3.0 projects (LunaTranslator, owocr, Yomitan) keeps its original notice and says where it came from.
- API keys come from the environment (`ANTHROPIC_API_KEY`, `DEEPL_API_KEY`) and are never written to files. Live tests load the gitignored `.env` with `set -a; . ./.env; set +a`.

## Notes index

| Note | Read before working on |
|---|---|
| `testing.md` | all test commands, evidence, the nested harness, live runs, input, leftovers, keyring tests |
| `capture.md` | iwr-capture, capture cards (V4L2), the console path, portals, headless GNOME |
| `pipeline.md` | the pipeline, OCR and ort, models, area mode, prompts, OpenRouter and local models, glossaries |
| `app.md` | the binary and `ctl`, displays, external sources, Settings, setup, the overlay's GPU, picker, themes, auto-contrast |
| `iced.md` | the iced forks, shaders, iced_test snapshots |
| `phone-view.md` | iwr-remote and its headless Chromium tests |
| `packaging.md` | Flatpak, Nix package, AppImage, Windows installer, first-run model download |
| `wine.md` | Windows tests and cross-checks, Textractor, the Win32 overlay |
| `machines.md` | the KDE and Fedora VMs, real KDE desktops, Windows and Mac test machines |
| `dev-env.md` | Nix shells and gotchas, toolchain, GPU, Python |

Common failures: overlay paints the game black (never `ICED_BACKEND=tiny-skia`; NVIDIA: app.md "The overlay's graphics API"); an e2e `check` silently skipped (jq 1.8: testing.md "Harness facts"); setup sheet over an e2e (`IWR_NO_SETUP=1`); 5 s hang on private buses (`IWR_NO_HOTKEYS=1`); `wine … | tail` hangs (wine.md); fork clones fail on LFS (packaging.md "Flatpak builds").

## Keeping these notes useful

Put new knowledge in the area's note (or a new note added to the index), not here: this file loads into every session. Each `## ` section of a note stands alone: put a rule where it applies and point to other sections instead of relying on the note's top. Write the rule, the reason in a few words, the paths, commands and evidence; leave out how it was found. Keep `## ` titles stable: code and docs cite them.
