# Translation engines and model download on Windows and macOS

Wave 1 of "make Windows and macOS work the same as Linux" (2026-12-18). This report covers **both platforms**:
OPUS-MT and the translate tiers, Local AI's llama-server, and the model download. Logs are in
`docs/verification/phase3/engines/` (`windows-*` from the Windows PC, `macos-*` from the Mac). Paths in the logs have
the user's home folder replaced by `%USERPROFILE%` or `~`.

## What changed

| Area | Change |
|---|---|
| OPUS-MT | `ort` (and `ndarray`) are plain dependencies of `iwr-translate` on every OS, as `iwr-vision`'s already was; the `opus_mt` module and its tests are no longer Linux-only. `crates/pipeline/src/translate.rs` builds tier 0 on every OS. ONNX Runtime 1.27.1 is found the way `iwr-vision` finds it: linked dynamically through `ORT_LIB_LOCATION` at build time (`scripts/ci/ort.sh`, `scripts/windows/cargo.ps1`, `scripts/mac/cargo.sh`), and at run time `onnxruntime.dll` next to the exe (Windows loader order) or `libonnxruntime.dylib` through the rpath. |
| llama.cpp pin | `packaging/llama-cpp.toml` also names the b13007 Windows Vulkan x64 zip and macOS arm64 tar.gz with their SHA-256. Both hashes equal upstream's published digests **and** were checked by downloading the files (`sha256sum`: Vulkan zip `ee8d80dd...`, macOS `0b1f700a...`). `scripts/packaging/llama-pin.sh check` now requires both entries and that `crates/local-ai/src/runtime.rs` names the same files, hashes and tag. |
| Local AI runtime | New `iwr_local_ai::runtime`: `ensure()` downloads the asset for this OS, checks its hash, unpacks it into `<data dir>/iwannaread/llama/b13007/` (`$IWR_LLAMA_DIR` overrides), and `server::find_server()` finds it there (order: `$IWR_LLAMA_SERVER`, next to the exe, the downloaded one, `PATH`). **`Manager::bring_up_managed` calls it** when `find_server()` finds nothing, on Windows and macOS only (`runtime::asset()` is `None` on Linux: a from-source install refuses as before, since the Ubuntu build cannot start on NixOS): the status stays `Starting`, `Manager::engine_progress()` gives bytes done and in all and each step sends a `Notice::Changed`; a failure is a plain sentence in `Phase::Failed` with Try again allowed. A server named by `$IWR_LLAMA_SERVER` that is missing is never replaced by a download. |
| Starting and stopping | Windows: no console window for the server or `--list-devices`; the server joins a kill-on-close job object, so it ends with the app however the app ends (what `PR_SET_PDEATHSIG` does on Linux). macOS: no parent-death signal exists, so the server's pid is kept in a file next to its log, and a server left by a crashed run is ended (only if the process still runs this very binary) before the next start. `Managed::stop` and `Drop` already killed and waited on every OS. |
| Model download | `iwr-models` paths already follow `dirs` (`%LOCALAPPDATA%\iwannaread\models`, `~/Library/Application Support/iwannaread/models`, the same base as `iwr-store`'s data directory). New `Downloader::fetch_url` fetches one exact address to a chosen file with the same resume, size check and SHA-256 as a model file (and never sends the Hugging Face token); `runtime::ensure` uses it for GitHub's release asset. `hf_get::free_bytes` (the free-disk check before a model download) works on Windows; before, it returned "unknown" and the check was skipped. |

Archive format: macOS is a `tar.gz` upstream (not a zip), Windows a flat zip; `runtime::unpack` handles both (the
`zip` and `tar` crates, no shelling out; entries that climb out of the folder are refused) and installs the folder that
holds `llama-server` whole or not at all. The Vulkan Windows build contains the CPU backends too, so a PC with no usable
card runs the CPU model with `--device none`, as on Linux: no separate CPU asset is pinned.

## Proof

Commands are run from the repo root; the PC and the Mac each under their lock, with a clean remote copy.

| Check | Windows (x86_64, MSVC) | macOS (arm64) |
|---|---|---|
| `iwr-translate`, `iwr-pipeline`, `iwr-local-ai`, `iwr-models` tests (`scripts/windows/sync.sh test ...`, `scripts/mac/sync.sh test ...`) | all pass: `windows-crate-tests.log` | all pass: `macos-crate-tests.log` |
| Model download, the normal way: `iwr-models fetch ppocrv6-tiny-det ppocrv6-small-rec opus-mt-ja-en` into the platform models directory | `windows-models-fetch.log` (hash-verified, installed under `%LOCALAPPDATA%`) | `macos-models-fetch.log` (under `Application Support`) |
| OPUS-MT ja to en natively: `cargo test -p iwr-pipeline --test tier0_native -- --ignored --nocapture` (finds the models with `iwr_pipeline::models::resolve`, as the app does) | `windows-opus-mt.log`: "うるさいな。" gives "Shut up." in 95 ms, model load 1.0 s | `macos-opus-mt.log`: same line in 49 ms, load 0.3 s |
| Local AI natively: `cargo test -p iwr-local-ai --test native_engine -- --ignored --nocapture` | `windows-local-ai.log` | `macos-local-ai.log` |
| No process left | `windows-llama-server-after.txt` (`tasklist`: none) | `macos-llama-server-after.txt` (`pgrep -x`: none) |

The Local AI test runs the app's own code end to end, from an empty runtime folder, **through `Manager`**: no
llama-server is installed (the test asserts `find_server()` is `None`), the model is downloaded with
`hf_get::download` (the smallest the app offers, `known::cpu_models()`: Hy-MT3 1.8B Q4_K_M, 1.35 GB, pinned by
commit and SHA-256), then `Manager::activate(Way::Managed)` finds no server, downloads the pinned asset
(`runtime::ensure`: Windows 38.6 MB, macOS 17.1 MB; the log shows `engine_progress` counting up), verifies and
unpacks it, starts it (Starting, Checking, Ready, on the graphics card: Vulkan and Metal; Ready 7.1 s and 6.0 s after the
model was in place, the engine download included), runs its speed check, and the line "うるさいな。" comes back as
"Ugh, this is so annoying!" through `OpenAiCompatTranslator`. `llama-server --version` reports build 13007 (commit
8f50b1db9); a second `ensure` downloads nothing. `Manager::deactivate` then ends the server, and the test checks the pid
is gone (`tasklist` on Windows, `ps` on macOS).

The same path has a unit-level test that runs on every OS (`tests/engine_download.rs`, a zip holding the fake server
served from a local port): download, install, Ready; a second start downloads nothing; a wrong hash fails with a
sentence and installs nothing; a missing `$IWR_LLAMA_SERVER` is never answered with a download. It passed on Linux,
on the PC and on the Mac (`*-crate-tests.log`).

Linux unchanged: `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, the four crates' tests,
`cargo deny check`, `llama-pin.sh check`, and `nix develop .#windows -c cargo check --workspace --all-targets --target
x86_64-pc-windows-gnu` (also `clippy -D warnings` on the four crates for that target) all pass. The same
`tier0_native` test passes on Linux (load 2.0 s, 196 ms for the first line), so all three OSes give the same English.

New tests: `runtime` unit tests (the pin per OS, flat zip and tarball folder installs, no server in the archive, a
zip path that climbs out, `ensure` against a local server including a wrong hash), `fault_injection`'s
`an_exact_address_downloads_resumes_and_verifies_to_the_place_asked`, and the two `#[ignore]` native tests above.
Not run: a full `cargo test --workspace` on Linux (the four crates only).

## What the other lanes and main need

- **`crates/app/src/first_run.rs`** (win-backend's): it only uses `iwr-models` (the manifest, `Downloader`,
  `default_models_dir`) and spawns the exe's own `download-models` child, so it needs no engine change. It runs off Linux
  when `mod first_run` and the `download-models` and `run` arms in `main.rs` (`:20`, `:114-126`, `:241`) lose their
  `cfg(target_os = "linux")`, and the child start gets `CREATE_NO_WINDOW` on Windows
  (`iwr_local_ai::server::no_window` is `pub(crate)`; copy the five lines).
- **Local AI in the app** (`crates/app`, not touched here; **the app lane must change two things**, or the download
  never starts): (1) `crates/app/src/local_ai.rs:240-243` sets `managed_reason = "this install has no llama-server"`
  when `find_server()` finds nothing, and `crates/app/src/settings.rs:1691` turns that into `blocked` ("No model can
  run here"). When `iwr_local_ai::runtime::asset()` is `Some` (Windows x64, macOS arm64), a missing server must not be
  a blocker: `Manager` downloads it on the first start. On Linux `asset()` is `None`, so the refusal stays as it was.
  (2) While `Status.phase` is `Starting`, the UI shows `Manager::engine_progress()` (`Some((done, total))` during the
  download; `asset.size` is known beforehand for a consent line). Errors arrive as plain sentences in `Phase::Failed`.
- **`.github/`**: the Windows and macOS native jobs already install ONNX Runtime with `scripts/ci/ort.sh`, so
  `iwr-translate`'s opus-mt tests (skipped without a model) now compile there; no change needed. `scripts/ci/changes.sh`
  now classifies `crates/local-ai/src/runtime.rs` as packaging, so `llama-pin.sh check` runs on a pull request that
  changes only that file (`changes_test.sh --live` in the dev shell: 240 checks pass; outside the dev shell it fails
  only because `jq` is missing).
- **Packages (wave 3)**: the Windows installer must put `onnxruntime.dll` next to `iwannaread.exe`, and the macOS app
  `libonnxruntime.dylib` where the rpath finds it; a Windows machine can also have an old `onnxruntime.dll` in
  `System32`, which the exe's own folder shadows only if ours is there. Licence notice for the downloaded llama.cpp
  (MIT) is `packaging/notices/llama-cpp.txt`; the first-run text should say where it is from.
  `llama-server.exe` (the downloaded Vulkan build) needs `VCRUNTIME140.dll`, so the Windows installer must ship or check the
  VC++ runtime.
- **Not tried**: Windows on a PC with no Vulkan driver (the server should fall back to the CPU backends; untested),
  macOS Gatekeeper on a download through a browser (the app's own download carries no quarantine flag and ran), an
  Ollama on Windows or macOS (the detection is plain HTTP on 127.0.0.1:11434, covered by the platform-neutral unit tests,
  which pass on both).
