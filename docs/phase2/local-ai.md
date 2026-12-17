# Local AI in Linux 1.0: part 1 (the engine, setup, Settings, tests)

Design: ADR `docs/decisions/0004-local-ai-ships-in-1.0.md`. Branch `lane/local-ai`. Part 2 (Hugging Face) is described at the end; part 3 (llama-server in every Linux package, proven in the packages and VMs) after that.

## What exists

- **`crates/local-ai` (`iwr-local-ai`)**: no UI dependency.
  - `server.rs`: finds llama-server (`$IWR_LLAMA_SERVER`, next to the binary, `<prefix>/libexec/iwannaread/`, `PATH`), starts it on 127.0.0.1 and a free port (`-ngl 999 -c 4096*slots -np 2 -fa auto --jinja --swa-full --ctx-checkpoints 0`), waits for `/health`, restarts it once if it dies, then gives up. `PR_SET_PDEATHSIG` and a kill on quit leave no child.
  - `devices.rs`: parses `llama-server --list-devices` (a recorded real output of this machine's 8060S iGPU is a test fixture); needed memory = file size * 1.2 + 2048 MiB. `IWR_LOCAL_AI_DEVICES=<file>` fakes the output.
  - `detect.rs`: the usual ports (9931, 8080, 18473, 1234, 5001, 1337, 8000), Ollama (`OLLAMA_HOST`, else 11434; `/api/tags`, keep-alive, `/api/pull`), and the `.gguf` files on disk (the app's models dir, the Hugging Face cache, LM Studio).
  - `speed.rs`: translates 6 lines of `eval/mt/vn-lines-v1.jsonl` and stores cold, first-text and whole-line p50/p95; "slow" is a line p50 over 1.5 s.
  - `manager.rs`: one `Manager` for the three ways (`Managed`, `Ollama`, `Server`), phases `Off, Starting, Checking, Ready, Restarting, Failed`.
- **Settings**: `Engine::LocalAi { way, model, url }` in the store (config kind `local-ai`). The old `engine = "local"` still loads and means "a server I run" at `advanced.openai_compatible_url` (default `http://127.0.0.1:18473/v1`), and stays on disk unchanged until the user changes the engine (fixture `settings-old-local-server.toml`, with that shape).
- **App**: Settings and the setup's engine step offer Built in / Local AI / Online AI; Local AI shows the three ways, what is found, a model file box, "Look again" and "Check the speed". `ctl setting engine local-ai`, `local-way managed|ollama|server`, `local-model`, `local-url`; `ctl status` has `local_ai` (phase, pid, reason, speed). While Local AI is starting, failed or gone, the built-in engine translates under a notice, and Local AI takes over when ready.
- **Translator**: `OpenAiCompatConfig::ollama` (`reasoning_effort: "none"`, temperature 0.1). Local llama-server keeps the existing thinking-off kwargs.

## What passed (this worktree, 2026-12-05)

Gates: `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, `IWR_REQUIRE_MODELS=1 cargo test --workspace` (859 passed, 0 failed, 10 ignored), `cargo deny check`, and the Windows cross-check (`cargo check ... --target x86_64-pc-windows-gnu`), all exit 0.

Unit and integration tests: device parsing (recorded output), fit, server args, `find_server_in`, migration and round trip of a user's config, lifecycle against `fake-llama` (start, health, crash then one restart then failure, quit leaves no child), the manager over the three ways with fakes, detection, Ollama against an in-process fake.

Nested e2e (`scripts/e2e/local-ai.sh <part> <display> <dir>`, model Qwen3-0.6B Q4_K_M, mini novel; evidence in `docs/verification/phase2/local-ai/<part>/`, every screenshot looked at):

| Part | Result | Shows |
|---|---|---|
| `baseline` | pass | the old "Local model" engine with a hand-started llama-server (d2d9263f behaviour) |
| `managed` | 8/8 | iwannaread starts llama-server on the .gguf, ready, speed check (cold 1.5 s, first text 104 ms, line p50 302 ms, p95 416 ms), lines translated, back to Built in stops the server, again starts a new one, quit leaves no llama-server |
| `killed` | 6/6 | server killed -9: restarted once; killed again: Failed, built-in engine translates, notice in the overlay |
| `nogpu`, `smallgpu` | 4/4 each | faked PC: "Local AI is not available: no graphics card found" / "needs a graphics card with 2.4 GB of free memory; this PC has 0.9 GB free"; built-in keeps translating |
| `ollama` | 5/5 | private Ollama 0.40.0 (port 19411, models under `.cache/ollama-models`, never the user's own Ollama on 11434): found and listed, translated through `/v1`, stopped mid-run: "Ollama stopped answering", built-in takes over; no ollama left |
| `server` | 5/5 | wrong URL fails with its reason; a running llama-server (port 19412) is used, the app starts none of its own |
| `setup` | 3/3 | the setup's engine step offers Local AI; a pick starts it; lines are translated after Finish |
| `edges` | 4/4 | a corrupt .gguf fails with a plain reason; a server that lists no models says so; back to Built in works |

## Not checked, or not conclusive

- **Windows cross-check** passed (`nix develop .#windows -c cargo check --workspace --all-targets --target x86_64-pc-windows-gnu`); no Windows run of Local AI.
- **Ollama speed**: one run (line p50 2.4 s, first text 1.6 s, flagged slow) at load average 63 with another lane's pipeline running, and whether the private Ollama used the GPU was not checked. Not a verdict on Ollama. `/v1` with `reasoning_effort: "none"` was not compared with `/api/chat` `think:false`.
- **Latency numbers under taskset**: the machine stayed at load 50-70 and other lanes' runs were active, so the speed figures above are single runs, not a benchmark.
- **A second run handing over**: a second `iwannaread run` never starts (`hand_over`), so the first one's llama-server is untouched; no Local-AI-specific run.
- **The real-card PC, the Windows PC, the Mac, the Fedora VM, the Flatpak** (llama-server's path, FileChooser portal): not touched.
- **The Settings text in es, pt, fr, de, ru**: the sheet is English only; target-language output of Local AI depends on the prompt fix in the iwr-target-lang lane.
- **Hugging Face (search, download, sign-in), the recommended list, Remove, models.toml entries**: part 2.
- Not wired: the managed way's model list shows files found on disk only; there is no download button yet.

## Review fixes after the merge (2026-12-05)

- **Plain notices**: the user sees "Local AI is not available: the model server stopped working. Translating with the built-in engine. Settings, under Engine, has Try again." The exit status and llama-server's log tail go to the app's log only (`Manager::fail_detail`, `plain_server_reason`). A "Try again" button (Settings, setup; `ctl setting local-retry`) shows after a failure that is not a hardware limit. Checked in `killed` (`reason_has_no_server_log`, `reason_is_plain`; `killed-02-fallback-notice.png` is taken while the notice shows) and `nogpu`.
- **Plain model names**: the model list shows models by a plain name and size from `crates/local-ai/data/models.toml` ("Qwen3 0.6B (tiny), 0.4 GB"); file names, the list of every file found and the path box are under "Advanced". "Choose a model file…" opens the file chooser portal (`ashpd` `file_chooser`, already in the workspace and allowed by deny.toml). `ctl setting local-file <path>` does what a choice does. The portal itself was not exercised: the nested sway has no portal (the path-to-URI step has a unit test).
- **Greyed model row**: when iwannaread cannot run a model here, the row reads "No model can run here" in muted text with the reason above it, and Choose, Advanced and Try again are not offered (`nogpu-01-greyed-with-reason.png`).
- Not checked: the Advanced fold open (no screenshot), the Choose button through a real portal.

# Part 2: Hugging Face, sign-in, models already on disk, Remove (2026-12-05)

Part 3 (packaging, the Fedora VM, release-qa rows) is below. Branch `lane/local-ai`, rebased on phase-2 `3fe98fba`.

## What exists

- **Small fixes**: with no usable graphics card the reason is said once and "Try again" is not offered when a retry cannot help (`Status.retry_helps`: a missing file, not a model, no llama-server, no or software GPU are final; too little free memory on a real card still offers it). The red notice over the bar wraps (`BADGE_MAX_WIDTH`).
- **Hugging Face** (`crates/local-ai/src/hf.rs`, `hf_get.rs`): search of GGUF repos by downloads; a repo's files with plain sizes ("Q4_K_M, 397 MB"), split sets as one choice, `mmproj`/`imatrix` not offered, "fits this PC" from the graphics card's free memory (`Fit::Yes/No/Unknown`); the commit `sha` and every file's `lfs.sha256` from `/api/models/<repo>?blobs=true`; downloads with the `iwr-models` downloader (resume, 429 backoff, hash check, a mismatch deletes the file) from `/resolve/<commit>/<file>`; one manifest line per file in `<models dir>/hf-downloads.jsonl`; free disk checked first (nothing starts under 2 GB free after the file). A finished download is picked and started.
- **Sign-in** (`hf_auth.rs`, `crates/app/src/hf.rs`): a pasted token (checked with `whoami-v2`, kept in the keyring), OAuth with PKCE (S256, loopback `http://127.0.0.1:<port>/callback`, scopes `openid profile gated-repos`, state checked, refresh token), and the device-code flow as the fallback. The client id is iwannaread's own OAuth app (`hf_auth::DEFAULT_CLIENT_ID`, registered 2026-12-05, public, no secret); `IWR_HF_CLIENT_ID` or `advanced.hf_client_id` replace it, and an empty value hides the OAuth buttons. Sign out deletes both keyring entries. The token is a `Secret` that prints as `<redacted>`.
- **Models already on disk**: the managed way's model list shows every `.gguf` found (the app's folder, the Hugging Face cache, LM Studio), by a plain name when known, else "name (where)", with its size; the Hugging Face downloads are listed under "Downloaded from Hugging Face" with "Remove the model", which deletes the files, empty folders and the manifest line and, if it was the chosen model, un-chooses it (the server stops).
- Settings: `settings_hf.rs`; ctl keys `hf-open`, `hf-search`, `hf-repo`, `hf-get`, `hf-cancel`, `hf-back`, `hf-token`, `hf-signin`, `hf-signin-code`, `hf-signout`, `hf-remove`; `ctl status` has an `hf` object (never a token).
- The Ollama engine now carries the target language like the others (`stand_in_dir`); covered in `crates/translate/tests/target_language.rs`.

## What passed

Unit and integration tests: `crates/local-ai/tests/hf.rs` (10 tests against `examples/fake-hf`: search and file list from a recorded real answer, pinned download and manifest and Remove, split model, resume with Range, 429 wait, gated repo with and without the token, hash mismatch, OAuth code+PKCE+refresh, OAuth refused / forged state / wrong client / cancel, device flow), unit tests in `hf.rs`, `hf_get.rs`, `hf_auth.rs` (RFC 7636 test vector), `manager.rs` (retry_helps), and `settings_hf.rs` (ctl keys, listing, token handling).

Nested e2e, `scripts/e2e/local-ai.sh <part> <display> <dir>`; evidence in `docs/verification/phase2/local-ai/<part>/`, every screenshot looked at:

| Part | Result | Shows |
|---|---|---|
| `hf` | all checks pass | mirror = `fake-hf` serving the recorded repo and search answers and the real file. No client id: OAuth hidden. A wrong token is refused in plain words; the right one names the account. Search, the repo pinned to commit `50968a44`, Q4_K_M = 396,705,472 B, "fits this PC", free disk. Download with a progress bar and Cancel; sha256 equals the Hub's; one manifest line; the model starts, is listed and translates the game. Remove: file, folder and manifest line gone, server stopped. Sign out. No token in any file, log or status; the mirror saw it only as a Bearer header |
| `hf-oauth` | all checks pass | client id set: buttons shown. The "browser" is a script that follows the authorize URL's redirect to the loopback callback; scopes and redirect are the ones asked for; PKCE exchange; account named; sign out. The code flow shows the code and finishes. "Deny" says "Signing in was cancelled." and signs nobody in |
| `hf-real` | all checks pass | one real fetch from huggingface.co (no mirror): search finds `unsloth/Qwen3-0.6B-GGUF`, 26 files, Q4_K_M 396,705,472 B, real download of 397 MB, sha256 `ac2d9771...524a` equals the Hub's and the byte-equal cached copy, Remove |
| `nogpu` | pass | the reason once, no Try again (`nogpu-01-greyed-with-reason.png`) |
| `managed` | pass | the red notice with the sheet closed wraps inside the bar and is whole (`managed-01-notice-sheet-closed.png`); with the sheet open the sheet itself covers the right edge of the bar, as it does for every subtitle |

Screenshots that matter: `hf/hf-03-hf-search-results.png`, `hf/hf-05-hf-downloading.png` (48 MB of 397 MB, 12 %), `hf/hf-06-hf-model-in-use.png` (Downloaded list with Remove), `hf-oauth/hf-oauth-03-hf-device-code.png`, `hf-real/hf-real-02-hf-real-downloading.png`.

## Not checked, or not conclusive

- **Real OAuth against huggingface.co** (2026-12-05, `scripts/e2e/local-ai.sh hf-signin-real`, [evidence](../verification/phase2/local-ai/hf-signin-real/)): iwannaread's own OAuth app (`hf_auth::DEFAULT_CLIENT_ID`, a public app registered on huggingface.co: no secret, redirect `http://127.0.0.1/callback`, scopes `openid profile gated-repos`, tokens for 8 hours) shows the buttons with no setting; the authorize URL went to a signed-in browser, Hugging Face's consent screen named iwannaread "a local application running at 127.0.0.1:45747" and asked only for gated repositories, Authorize sent the browser to the app's random-port loopback callback (so huggingface.co accepts any loopback port), the PKCE exchange gave a token, the app named the account, and Sign out cleared it. The token lived only in the memory keyring; no file or log of the run holds it. Not run for real: the device-code flow and the token refresh after 8 hours.
- **A real gated repo and a real signed-in download, and the real 429**: not tried (needs a signed-in account); gating and 429 ran against the fake server.
- **The real keyring**: tests use `IWR_HF_MEMORY_KEYRING=1`; no Secret Service in the nested sessions. The keyring calls are the same `SecretStore` as the API keys.
- **The desktop portal's OpenURI** (`ashpd`, feature added) and `xdg-open`: the e2e used `IWR_BROWSER`; the portal path was not run (Flatpak untested).
- **Hugging Face search ordering and `Fit` for models beyond the card's memory**: unit tests only; the e2e machine's card fits everything it lists.
- **Split-GGUF download in the app**: an integration test with the mirror, not a nested run.
- **Settings text in es, pt, fr, de, ru**: English only.
- **Windows and macOS**: the Windows cross-check passes. (It failed for a while on this branch: `mod hf;` was inserted under the `#[cfg(target_os = "linux")]` that gated `mod history;`, which left `history` ungated; main restored the gate.) Free disk uses `statvfs` on Unix only (elsewhere the check is skipped).
- **Packaging, the Fedora VM, licence notices for llama.cpp**: done in part 3 below. The recommended-models list and downloaded models' licences: not part of it.

# Part 3: llama-server in every Linux package (2026-12-05)

Branch `lane/local-ai`, on phase-2 `d6cde398`. ADR 0004 says Local AI ships in 1.0, so "Run by iwannaread" must work for a user with no terminal: every Linux package now carries `llama-server`, and the app finds it through the search order it already had (`$IWR_LLAMA_SERVER`, next to the binary, `<prefix>/libexec/iwannaread/`, `PATH`). No Rust code changed.

## What exists

| Package | Where `llama-server` comes from | Found at |
|---|---|---|
| Flatpak | built from source, offline, with Vulkan: `packaging/flatpak/llama-cpp.yml` (a nested `spirv-headers` module, because the 26.08 SDK has glslc and the Vulkan headers but no SPIRV-Headers cmake config; the web UI is off because it needs npm) | `/app/libexec/llama-server` -> `llama/llama-server` |
| Nix | nixpkgs' `llama-cpp-vulkan` overridden to the pin (`packaging/nix/llama-server.nix`, package `.#llama-server`) | `$out/libexec/iwannaread/llama-server` -> the store's `bin/llama-server` |
| .deb, AppImage | the official `ubuntu-vulkan-x64` tarball of the pinned tag, sha256 checked, unpacked into `<prefix>/lib/iwannaread/llama/` (`llama-server` plus `libllama-server-impl.so`, `libllama*`, `libggml*`, the CPU variants and `libggml-vulkan.so`) | `<prefix>/lib/iwannaread/bin/llama-server` -> `../llama/llama-server` |
| AUR | Arch's own `llama-cpp` and `ggml-vulkan` (both 1.0.0, in `extra`), new `depends` | `/usr/bin/llama-server` on `PATH` |

- **One pin**: `packaging/llama-cpp.toml` (b13007 = llama.cpp 1.1.1, commit, the source and tarball sha256, the SPIRV-Headers tag). `scripts/packaging/llama-pin.sh check` fails when the Flatpak module or `native-build.sh` names anything else, or when another `bNNNNN` appears in the packaging files; CI runs it after `flatpak-sources-check.sh`. The AUR package follows Arch's version on purpose (Arch's build 12359 accepted every flag the app passes: Arch VM run below).
- **Layout**: b13007 splits `llama-server` into the executable and `libllama-server-impl.so`, with the ggml backends loaded at run time from the executable's real directory (`GGML_BACKEND_DL`). `$ORIGIN` and that directory resolve through `/proc/self/exe`, so the symlinked `bin/llama-server` works (it runs in every proof below).
- **.deb Depends** (read by `dpkg-shlibdeps` from the llama libraries too, and checked by `native-build.sh deb`): `libvulkan1`, `libgomp1`, `libssl3` joined the list; `Recommends` has `mesa-vulkan-drivers`. On Ubuntu 24.04 `apt install` resolves `libssl3` (provided by `libssl3t64`).
- **Notices**: llama.cpp's and ggml's MIT notice is in `THIRD-PARTY-NOTICES` (new `packaging/notices/llama-cpp.txt`, `scripts/notices.sh`; `--check` passes). The Flatpak installs llama.cpp's `LICENSE` under `/app/share/licenses/llama-cpp/`, the native packages under `share/doc/iwannaread/llama-cpp/`.
- **Tests added**: `scripts/e2e/local-ai.sh packaged` (a package's own binary, no overrides), `IWR_PKG_LOCAL_AI=1` in `scripts/e2e/packaging.sh`, `vm-test.sh local-ai deb|appimage`, `aur.sh local-ai`, and `first-start.sh`'s Local AI check. Their commands: agent-notes/packaging.md "llama-server in every package".

## What passed

A small model (Qwen3 0.6B Q4_K_M) was used everywhere; the game was the mini novel (`iwr-novel`) except in the Flatpak run, which plays the stimulus VN. Every screenshot was looked at. The common checks: the server's executable path is the package's, `IWR_LLAMA_SERVER` is not in the app's or the server's environment, the Vulkan backend is mapped in the server, the pipeline's translations are the model's (`translator` = the model's name), and quitting the app leaves no `llama-server`.

| Where | Result | Evidence |
|---|---|---|
| Nix package, nested sway (`local-ai.sh packaged`, the package binary without the dev shell's libraries and fonts; the server is the store's `llama-cpp-b13007`; stop and restart too) | pass; 9 translations by the model, 8 lines read | [`packaged-nix/`](../verification/phase2/local-ai/packaged-nix/) ([sheet](../verification/phase2/local-ai/packaged-nix/packaged-01-sheet-run-by-iwannaread.png), [translated](../verification/phase2/local-ai/packaged-nix/packaged-02-translated.png)) |
| Flatpak built here, nested KWin 6.7 (`IWR_PKG_LOCAL_AI=1 packaging.sh flatpak-kde`) | **37/37**: the server runs as `/app/libexec/llama/llama-server` inside the sandbox, with `libggml-vulkan` mapped; the model's translations drive the bar | [`packaged-flatpak/`](../verification/phase2/local-ai/packaged-flatpak/) ([translated](../verification/phase2/local-ai/packaged-flatpak/packaging-flatpak-kde-20-local-ai-translated.png), [server](../verification/phase2/local-ai/packaged-flatpak/packaging-flatpak-kde-llama-server.txt)) |
| .deb, Ubuntu 24.04 Xfce VM | installs with apt (Depends resolve); `/usr/lib/iwannaread/llama/llama-server` runs. As the VM is: "Local AI is not available: no graphics card found" ([shot](../verification/phase2/local-ai/packaged-noble/noble-deb-local-ai-1-unavailable.png)). With a faked device list: the real server loads the model on Mesa's software Vulkan and the bar shows the model's English ([shot](../verification/phase2/local-ai/packaged-noble/noble-deb-local-ai-2-translated.png)) | [`packaged-noble/`](../verification/phase2/local-ai/packaged-noble/) (`noble-deb-local-ai-*`) |
| AppImage, the same VM (never on the host) | the same two results from `/tmp/.mount_*/usr/lib/iwannaread/llama/llama-server` | `noble-appimage-local-ai-*` in the same directory |
| AUR, Arch VM, `makepkg` (340 s) | `.SRCINFO` lists `llama-cpp` and `ggml-vulkan`; pacman installs both with the package; `/usr/bin/llama-server` is Arch's 1.0.0-dev (build 12359) and it accepts the app's flags: with the faked card it translated 3 lines; as the VM is, "no graphics card found" (headless sway, `grim` shots) | [`packaged-arch/`](../verification/phase2/local-ai/packaged-arch/) |
| Fedora 44 KDE VM, the rebuilt Flatpak | **42/42** (the 38 of a first start plus four new: Local AI "Run by iwannaread" shows "no graphics card found" in the bar and in `ctl status`, no retry offered, no `llama-server` left running). The notice is [cropped from the shot](../verification/phase2/local-ai/fedora/fedora-15-local-ai-notice.png), because the full shot shows the game's art | [`fedora/`](../verification/phase2/local-ai/fedora/) |

- **"No usable GPU" is shown in plain words**: in every VM (Ubuntu, Arch, Fedora), where llama-server's `--list-devices` lists no card (ggml's Vulkan backend does not list Mesa's CPU renderer), Local AI says "no graphics card found. Translating with the built-in engine.", and a retry is not offered. That sentence is produced from the packaged server's own output, so it also proves the server was found and ran in the Flatpak and in the AppImage.
- **The faked device list is a test hook** (`IWR_LOCAL_AI_DEVICES`, the one the `nogpu` and `smallgpu` e2e parts use): the app believes the VM has a 16 GB card, the server then loads the model on the software Vulkan device, and 0.6B is fast enough on 6 CPUs to translate (first text p50 0.9 s, line p50 2.4 s, p95 5.0 s in the Ubuntu .deb run at load average 10: not a benchmark). Some lines fell back to the built-in engine ("no first token within 3000 ms"), as designed.
- **Latent bugs found in the scripts, not the app**: `first-start.sh` still clicked the old position of "Online AI" (the Engine row has had three buttons since Local AI joined it) and used a `ctl` older than the app, which dropped `local_ai` from `status`; both fixed. A worktree whose `.cache/vm` or `.cache/packaging` is a symlink to another disk cannot be read by the Fedora guest over 9p (agent-notes/packaging.md).

## Not checked, or not conclusive

- **A real GPU in a package**: the proofs on this host's GPU are the Nix package on sway and the Flatpak on KWin (Vulkan backend mapped, the model's translations). The .deb, AppImage and Arch packages ran the model only on Mesa's software Vulkan behind a faked device list; none ran on a real card (no VM has one).
- **Ollama or "A server I run" on the Fedora VM**: not shown (no Ollama or server in the VM; the e2e parts `ollama` and `server` covered them on the host in part 1).
- **The Fedora VM's "Run by iwannaread" with a real model**: the VM has no card, so the check uses a stand-in file with the GGUF magic; the server is started only to list devices.
- **The official tarball on distros other than Ubuntu 22.04 and 24.04**: it needs glibc 2.35 or newer, `libvulkan1`, `libgomp1` and `libssl3`; Debian 13 was not tried (its cloud image boot-loops here).
- **The Flathub submission copy** (`packaging/flathub/`) gained the module but was not rebuilt from the generated tree; `flatpak.sh flathub-tree` copies `llama-cpp.yml` with the others.
- **Updating the pin** is manual (the toml, then the Flatpak module's literals; `llama-pin.sh check` names what is stale). The bundled server is not auto-updated.
- **Package sizes**: the .deb is 37 MB and the AppImage 86 MB with the server (the tarball's libraries, including `libggml-vulkan.so` at 42 MB, are the bulk); the Flatpak bundle is 59 MB.

- **Packaging, the Fedora VM, licence notices for llama.cpp and downloaded models, the recommended-models list in the app**: part 3.

# The December 2026 picks (lane `lane/local-ai-picks`, 2026-12-05)

The survey ([local-models-2026-12.md](local-models-2026-12.md)) chose the models; this puts them into the app.

## What changed

- **`crates/local-ai/data/models.toml`** lists the picks, pinned (repo, commit, file, size, SHA-256, Apache-2.0), smallest first, under plain names: Hy-MT3 1.8B (small and fast), Gemma 4 E4B (good), Gemma 4 12B (very good), Gemma 4 26B (best). Every size and SHA-256 was checked with `sha256sum` against the survey's downloaded file. The Qwen3 0.6B entry stays for the tests and for people who already have the file, with `recommend = false`: it is recognised by name and never offered or picked.
- **`known::recommend(devices)`**: the best recommended model whose needed memory (the app's rule, file size x 1.2 + 2048 MiB: 3,590, 7,947, 10,030 and 18,572 MiB) fits the best card's free memory; with no usable card, Hy-MT3 1.8B. Test: `crates/local-ai/tests/recommend.rs` (6, 8, 12, 16, 24 GB, no card, a software renderer, two cards, the edge of every step, the real 8060S fixture).
- **Settings, Local AI, "Run by iwannaread"**: "Recommended for this PC" under Model: the models that fit, best first, each with its plain name, size and a line about it; "Get" downloads the pinned file (the same downloader as the Hugging Face part, hash checked, picked and started when done), "Use" appears when the file is already on this PC, "In use" for the chosen one. `ctl setting local-get <id>`; `ctl status` has `hf.recommended`. Code: `crates/app/src/settings_recommended.rs`.
- Two wording fixes from main: "Found 11 models on this PC." (was "11 model file(s) found"), and the dropdown reads "Choose a model".
- **Answer cleaner** (`crates/translate/src/clean.rs`): a closing quote nothing opened (the heretic fine-tune's habit, 116 of 300 lines) is dropped from the end; a full stop after a short on-screen label ("Help." to "Help") is dropped when the source is at most 24 characters with no punctuation of its own and no speaker, and the answer is at most 6 words with no stop inside. Unit tests use lines from the survey (`lm-local-qwen38-27b-heretic-jaen-product.jsonl`, `lm-screen-text-answers.tsv`). The English prompt goldens in `crates/translate/tests/data` are untouched.
- **`scripts/remote/local-model.sh`**: llama.cpp `llama-b13007`, SHA-256 `4370a434...7275379` from the report. Not run against any machine.

## Where the rule and the report disagree

- **8 GB cards.** The report says Gemma 4 E4B loads in 5.8 to 6.0 GB, so an 8 GB card does. The app's rule asks for 7,947 MiB free (weights, a fifth more, and 2 GiB for OCR and the game): an idle 8 GB card (8,100 MiB free) gets E4B, one with a desktop open (7,500 MiB free) gets Hy-MT3 1.8B. Neither was changed; `an_8gb_card_with_a_desktop_open_falls_to_the_small_model_by_the_rule` records it.
- **No graphics card.** The report's CPU-only pick is Hy-MT3 1.8B (0.82 s a line on 4 cores) and `recommend` says so, but the managed way then refused a PC with no usable card. It was decided (ADR 0004, amended 2026-12-05) that it runs on the processor: see "Part 5" below.

## Evidence (`docs/verification/phase2/local-ai/picks/`, every screenshot looked at)

`scripts/e2e/local-ai-picks.sh <part> <display> <dir>`; llama.cpp b13007 (`get-llama-version.txt`), the models dir holding only the OCR models, HOME empty; the `*-checks.txt` files are each run's output.

| Part | Result | Shows |
|---|---|---|
| `list` (7/7) | pass | this machine's real card (8060S, 37 GB free): four rows, best first, "Gemma 4 26B (best), 14.4 GB, best for this PC"; "Get" on each (`list-01-recommended-list.png`, `list-02-...with-engine.png`); no file name or format word in any name |
| `get` (18/18) | pass | "Get" on Hy-MT3 1.8B from a local mirror of the Hub (`fake-hf`, serving the real file by the pinned commit): progress at 25 % (`get-01-get-downloading.png`), size 1,348,432,160 and SHA-256 equal to models.toml, manifest line with the commit, llama-server b13007 starts, the row says "In use", the novel is translated by Hy-MT3 (speed check: first text 71 ms, line p50 328 ms, p95 627 ms at load 40; `get-02-get-in-use.png`), quit leaves no llama-server |
| `get-real` (17/17) | pass | the same against huggingface.co itself (a real 1.35 GB download, same hash and commit; line p50 200 ms at load 16) |
| `tiers` (6/6) | pass | `IWR_LOCAL_AI_DEVICES` fakes: 6 GB lists only Hy-MT3; 8 GB E4B first; 12 and 16 GB Gemma 4 12B first; 24 GB Gemma 4 26B first (`tiers-01..05`) |

Sample answers of the managed run: "I pulled out a faded envelope from my pocket.", "That's not a love letter?! It's something you can't just open!"

## Not checked

- Gemma 4 E4B, 12B and 26B were not run in the app (the survey ran them with the same flags); "Get" for them was not pressed (14 GB).
- Windows and macOS runs; the Fedora VM and the Flatpak. The Ollama way now suggests the official tags (Part 5).
- A translated speaker name before a colon (`Rey: "..."`): the final pass already strips it from a spoken line and leaves narration alone (tested), but while streaming with known names the label can show for a moment. A fix would hold more of the head and was not attempted.
- "best for this PC" wraps under the name on narrow rows (`tiers-01`, `tiers-02`); cosmetic.

# Part 5: no graphics card, the small model on the processor; Ollama's own tags (lane `lane/local-ai-cpu`, 2026-12-05)

It was decided to allow it (ADR 0004, amended 2026-12-05): with no usable graphics card, "Run by iwannaread" runs Hy-MT3 1.8B on the processor.

## What changed

- **Which models are fine without a card is data**: `cpu_ok = true` on a `crates/local-ai/data/models.toml` entry (only Hy-MT3 1.8B), matched by file name. No model id is in code.
- **`devices::place(devices, file_name, bytes)`** decides. With a card: the memory check as before (`-ngl 999`, a refusal there still offers Try again). With none, or only a software renderer: a `cpu_ok` file runs on the processor; any other file is refused with "this PC has no graphics card, and only Hy-MT3 1.8B runs without one (on the processor)" and no Try again (a retry cannot add a card). Nothing is started for a refused file.
- **The server's flags on the processor**: `--device none -ngl 0 -t N`, the rest unchanged (`-c 8192 -np 2 -fa auto --jinja ...`). `N = clamp(available threads - 1, 2, 4)`: one core stays for OCR, the overlay and the game, and 4 is the count the survey measured (817 ms a line at `taskset -c 0-3`, `-t 4`). A different count was not measured separately: `llama-bench` at host load 58 to 63 under `taskset -c 0-3` gave +-50 % noise (pp256 84 and 171 tokens/s for `-t 3` and `-t 4`), too noisy to choose by.
- **The speed check and its "slow" warning** (line p50 over 1.5 s) are unchanged and apply. `Status.on_processor` and `ctl status` `local_ai.on_processor` say where it runs; Settings adds "It runs on this PC's processor." and `local_ai.speed.summary` has the sentence the bar shows.
- **Settings**: with no card, "Recommended for this PC" is Hy-MT3 1.8B alone, tagged "runs on the processor"; the Hugging Face fit line says "runs on this PC's processor" for it and "needs a graphics card (only the small model runs without one)" for the rest.
- **The speed line** reads "under 0.1 s" where it would round to "0.0 s" (`speed::seconds`).
- **The Ollama way suggests the official tags** by the same memory tiers (`ollama_tag` in models.toml: `gemma4:e4b-it-qat`, `gemma4:12b-it-qat`, `gemma4:26b-a4b-it-qat`), best first, none with no card (Hy-MT3 has no official tag). Settings shows each as "Use" once Ollama lists it, or as the `ollama pull <tag>` command to run (the app does not pull). There is no `ctl` JSON for them: that would be in `overlay.rs`, which this lane does not touch.

Tests: `crates/local-ai` (`devices` place and threads, `known` cpu models and tags, `server` args, `speed::seconds`, `tests/manager.rs` with a fake device list: no card + Hy-MT3 name -> Ready on the processor with the flags in the fake server's `.args`; no card + a Gemma name -> refused, server never started; card -> `-ngl 999`, no `--device`; `tests/recommend.rs`), and the app's status JSON and Settings rows (`local_ai.rs`, `settings_recommended.rs`).

## Evidence (`docs/verification/phase2/local-ai/cpu/`, every screenshot looked at)

| Run | Result | Shows |
|---|---|---|
| `nogpu/` (nested sway, display 324; `local-ai.sh nogpu`) | 19/19 | no card (fake device list): Qwen refused with the Hy-MT3 reason and no retry (`nogpu-01`); Recommended is Hy-MT3 only, "runs on the processor"; then the real Hy-MT3 1.8B on the processor: the server's command line holds `--device none -ngl 0 -t 4` and no `-ngl 999` (`nogpu-llama-cmdline.txt`), status `on_processor`, the bar says "Ready. A line takes 2.7 s on this PC (the first text in 0.5 s). That is slow for reading along. It runs on this PC's processor." (`nogpu-02`), translated by `Hy-MT3-1.8B-Q4_K_M` (`nogpu-03`; the subtitle trails the game by a line, the model being slow at this load), and the server is gone when the engine is switched away |
| `ollama-tags/` (private Ollama 0.40.0 on 19411, models in `/data/iwannaread/ollama`) | 8 of 9 in the run; the ninth (`answers_are_clean`) failed on a bug in the script's own check (a grep locale error, then a rule that flagged a closing quote that is part of a sentence); the script is fixed and the check, run by hand on the saved answers, flags 0 of 5 | with a faked 8 GB card the Ollama way suggests `gemma4:e4b-it-qat` with its pull command (`ollama-tags-01`); `ollama pull gemma4:e4b-it-qat` really pulled it (188 s; 6.1 GB in `ollama list`, digest `ee6656...`); the same row then says "Use" (`-02`), and in use "Ready. A line takes 0.8 s ... (the first text in 0.3 s)" with the answers by `gemma4:e4b-it-qat` (`-03`); a direct `/v1` request with `reasoning_effort: none` came back with the translation and no reasoning (`ollama-tags-ollama-probe.json`); 5 answers, none with a think tag, a wrapping quote, Japanese text or an empty line (`ollama-tags-clean-check.txt`) |
| Fedora 44 KDE VM, a first start with the rebuilt Flatpak (`fedora/`) | 44/44, 0 failed | 38 first-start checks plus 6 for Local AI: no card, "Local AI is not available: this PC has no graphics card, and only Hy-MT3 1.8B runs without one (on the processor)", no Try again, `on_processor` false, no llama-server left. The stand-in file is not named like Hy-MT3, so nothing fake is loaded on the processor (`fedora-15-local-ai-notice.png`, `fedora-local-ai-status.json`) |
| Ubuntu 24.04 `.deb` (`packaged-noble/`, `vm-test.sh local-ai deb`) | **pass** | the `.deb` built in the jammy VM from this tree, `apt install --reinstall` on a clean Ubuntu 24.04 Xfce VM (6 cores, 5.9 GB, Mesa software Vulkan, no card, no faked list). **1**: Qwen refused with the Hy-MT3 reason from the packaged server's own `--list-devices` (`noble-deb-local-ai-1-unavailable.png`, `...-1-real-status.json`). **1b**: the real Hy-MT3 1.8B (no faked card): ready, `on_processor`, the packaged `/usr/lib/iwannaread/bin/llama-server` with `--device none -ngl 0 -t 4` (`...-1b-server.txt`), "A line takes 1.6 s ... That is slow for reading along" (cold 16.1 s, first text 0.5 s, VM load 5.7; `...-1b-cpu-status.json`), 3 translations by `Hy-MT3-1.8B-Q4_K_M` after 4 by the built-in engine during the 16 s cold start (`...-guest/pipeline-cpu.jsonl`, `...-1b-hy-mt3-on-the-processor.png`: the shot shows a Hy-MT3 line over the game with Settings open at its top, not the processor sentence; the status JSON has that), no server left. **2**: a faked card: Qwen with `-ngl 999` and no `--device`, line p50 1.5 s, 3 translations by the model (`...-2-translated.png`), no server left |


## Not checked, or not conclusive

- **Speed on the processor is a range, not a number.** `nogpu` read line p50 2.0 s, 2.4 s and 2.7 s on three passing runs at host load 38 to 64 (shared 32-thread machine, no `taskset`), the VM 1.6 s at load 5.7, the survey 0.82 s at `taskset -c 0-3` and lighter load. All but the survey's are "slow" by the 1.5 s rule, so the bar says so. A fourth run, at load 70 to 80, timed out its speed check (a 908-token first prompt took 44 s at 20 tokens/s; `cpu/nogpu-load-timeout/llama-server.log`, status log): Settings then shows the failure with Try again, and the pipeline keeps the built-in engine. Not run on a quiet 4-core laptop.
- **The thread count** (leave one core, at most 4) is a reason, not a measurement: see "What changed".
- **The Ollama tags**: only `gemma4:e4b-it-qat` was pulled and run (the pull is 6.1 GB); `12b` and `26b` were not (13 GB and more). The tags exist on the registry and are the report's. A first attempt without `OLLAMA_IGPU_ENABLE=1` (Ollama then drops this machine's integrated GPU and runs E4B on the loaded processor) timed out the speed check at 120 s a line; the e2e now sets it. The model's size in `ollama list` is the report's within the projector layer.
- **A processor-only machine for real**: the VMs have no card and show the real thing on the processor; a PC whose only Vulkan device is a software renderer is covered by unit tests (`recommend`, `place`), and by the VM where Mesa's lavapipe is the only device.
- **AppImage, AUR, Nix**: not rerun. Their `llama-server` is the same pinned binary, the rule is in the app, and only the `.deb` was rerun, as the brief asked.
- **Windows and macOS**: only the cross-check builds.
- The Ollama suggestions have no `ctl status` field (that is `overlay.rs`, untouched); they are in the Settings screenshots.
- A pre-existing race fixed on the way: `native-build.sh` piped `ldd --version | head -1` under `pipefail`, which killed the `deps` step with exit 141; it is `sed -n 1p` now.
