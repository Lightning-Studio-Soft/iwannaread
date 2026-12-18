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
| Local AI runtime | New `iwr_local_ai::runtime`: `ensure()` downloads the asset for this OS, checks its hash, unpacks it into `<data dir>/iwannaread/llama/b13007/` (`$IWR_LLAMA_DIR` overrides), and `server::find_server()` finds it there (order: `$IWR_LLAMA_SERVER`, next to the exe, the downloaded one, `PATH`). Linux gets `None` from `runtime::asset()`: its packages carry the server. |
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

The Local AI test runs the app's own code end to end, from nothing: `runtime::ensure()` downloads llama-server for
the OS (Windows 38.6 MB in 1.2 s; macOS 17.1 MB in 0.8 s), verifies it, and `llama-server --version` reports build 13007
(commit 8f50b1db9); a second `ensure` downloads nothing. The model is the smallest the app offers
(`known::cpu_models()`: Hy-MT3 1.8B Q4_K_M, 1.35 GB, pinned by commit and SHA-256), downloaded with `hf_get::download`.
The `Manager` starts the server (Starting, Checking, Ready: Windows 3.8 s, macOS 9.6 s after the model was in place;
it is on the graphics card, Vulkan and Metal), runs its own speed check, and one line "うるさいな。" comes back as
"Ugh, this is so annoying!" through `OpenAiCompatTranslator`. `Manager::deactivate` then ends the server, and the test
checks the pid is gone (`tasklist` on Windows, `ps` on macOS).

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
- **Local AI in the app**: the settings and setup code must call `iwr_local_ai::runtime::asset()` and, when it is
  `Some` and `server::find_server()` is `None`, offer the download (the size is `asset.size`) and call
  `runtime::ensure(&mut |done, total| ...)` on a runtime before activating `Way::Managed`. Its error strings are for the
  user.
- **`.github/`**: the Windows and macOS native jobs already install ONNX Runtime with `scripts/ci/ort.sh`, so
  `iwr-translate`'s opus-mt tests (skipped without a model) now compile there; no change needed. `scripts/ci/changes.sh`
  does not treat `crates/local-ai/src/runtime.rs` as a packaging file, so a hash drift there is only caught when a
  packaging file changes too (a one-line rule would fix it; `scripts/ci/changes_test.sh` could not be run here, it
  fails on `main` in this checkout too).
- **Packages (wave 3)**: the Windows installer must put `onnxruntime.dll` next to `iwannaread.exe`, and the macOS app
  `libonnxruntime.dylib` where the rpath finds it; a Windows machine can also have an old `onnxruntime.dll` in
  `System32`, which the exe's own folder shadows only if ours is there. Licence notice for the downloaded llama.cpp
  (MIT) is `packaging/notices/llama-cpp.txt`; the first-run text should say where it is from.
- **Not tried**: Windows on a PC with no Vulkan driver (the server should fall back to the CPU backends; untested),
  macOS Gatekeeper on a download through a browser (the app's own download carries no quarantine flag and ran), an
  Ollama on Windows or macOS (the detection is plain HTTP on 127.0.0.1:11434, covered by the platform-neutral unit tests,
  which pass on both).
