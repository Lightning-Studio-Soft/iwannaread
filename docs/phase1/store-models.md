# Phase 1: persistence (`iwr-store`) and models (`iwr-models`)

Two new crates for the Phase 1 ROADMAP items "SQLite translation memory keyed on NFKC text, speaker and game", "Model downloader: `models.toml`, Range resume, SHA-256 verification, atomic rename, licence gate in CI", "API keys stored in the OS keyring (Secret Service)", and the storage half of "Settings window … with the eight top-level settings" and "Per-game profiles".

**Status (2026-10-08): built and verified.** All evidence is in [`docs/verification/phase1/store-models/`](../verification/phase1/store-models/). Nothing here is wired into the app yet; see [Integration](#integration).

| Claim | Evidence | Result |
|---|---|---|
| fmt, clippy `-D warnings`, `cargo test --workspace`, `cargo deny` | [checks-linux.txt](../verification/phase1/store-models/checks-linux.txt) | all exit 0; workspace 120 passed, 0 failed |
| Both crates' tests on Linux | [tests-linux.txt](../verification/phase1/store-models/tests-linux.txt) | 92 passed, 0 failed, 6 ignored by design |
| The same tests as Windows binaries (MinGW, Wine) | [tests-windows-wine.txt](../verification/phase1/store-models/tests-windows-wine.txt) | 91 passed, 0 failed |
| The same tests natively on macOS 26.6, Apple silicon | [tests-macos-native.txt](../verification/phase1/store-models/tests-macos-native.txt) | 91 passed, 0 failed |
| Downloader fault injection (local HTTP server) | [models-fault-injection.txt](../verification/phase1/store-models/models-fault-injection.txt) | 18/18 |
| Live fetch from Hugging Face, hash verified, Range resume against the real CDN | [models-live-fetch.txt](../verification/phase1/store-models/models-live-fetch.txt) | pass |
| Every revision, size, SHA-256 and licence in `models.toml` matches Hugging Face | [models-check-remote.txt](../verification/phase1/store-models/models-check-remote.txt) | 35/35 checks |
| Licence gate passes on `models.toml`, fails on an NC fixture | [models-licences.txt](../verification/phase1/store-models/models-licences.txt) | exit 0 / exit 1 |
| Secret Service round trip in an isolated session; the real keyring is untouched | [keyring-isolated.txt](../verification/phase1/store-models/keyring-isolated.txt) | pass |
| The key proptests fail when the key is wrong | [store-proptest-mutation.txt](../verification/phase1/store-models/store-proptest-mutation.txt) | both mutants caught |
| A WAL setup race found under Wine, fixed | [store-wine-wal-race.txt](../verification/phase1/store-models/store-wine-wal-race.txt) | 13/20 failed before, 20/20 pass after |
| Why the Linux-hosted MSVC/macOS type-check cannot include these crates | [cross-check-limits.txt](../verification/phase1/store-models/cross-check-limits.txt) | C build scripts fail there |

## `iwr-store`

### Translation memory (`tm.rs`, `normalize.rs`)

```rust
let tm = TranslationMemory::open(paths::translation_memory_file().unwrap())?;  // WAL, schema
let key = TmKey::new(text, speaker, &game_id.as_key(), "en");                 // normalises
if let Some(hit) = tm.get(&key)? { /* hit.translation, hit.hits, ... */ }     // counts a hit
tm.put(&key, &translation, "anthropic:claude-haiku-5-5")?;
```

- **Key:** `key_text(text)`, `key_text(speaker)`, the game id (trimmed) and the target language (lower-cased). `key_text` applies NFKC, folds OCR confusables, collapses whitespace, and repeats until nothing changes:
  - **Confusables** (key only; the displayed and translated text is never folded), 69 pairs in `CONFUSABLES`:
    - the long-vowel mark and its look-alikes: ー/一 and the dashes;
    - katakana and kanji look-alikes: ロ/口, カ/力, エ/工, ニ/二, ハ/八, タ/夕, ト/卜, オ/才, チ/千, and a few radicals;
    - へ/ヘ, べ/ベ, ぺ/ペ, り/リ;
    - small and large kana;
    - 〇/○, middle dots, wave dashes, `,`/`、`, `.`/`。`;
    - 已/己/巳, 未/末, 土/士, 日/曰.

    Unit tests check that every canonical form is NFKC-stable and is never itself folded.
  - **Whitespace:** zero-width characters are dropped, runs become one space, and a space touching kana, Han or CJK punctuation is dropped. Hangul keeps its spaces. Line breaks inside a dialogue box therefore vanish for Japanese.
  - **Fixed point:** dropping a space or folding can create a composable pair; for example, `八` + U+3099 folds to `ハ` + U+3099, which NFKC composes to `バ`. Repeating makes the key idempotent by construction.
- **Entry:** translation, provider, hit count, created/updated/last-hit timestamps (Unix ms). `get` counts a hit atomically (`UPDATE … RETURNING`); `peek` is a pure read. `put` upserts, keeping hits and the creation time.
- **Concurrency:** bundled SQLite 3.53 in WAL mode, `synchronous=NORMAL`, 5 s busy timeout. Every statement is a single autocommit write, so no transaction ever upgrades from read to write. A handle is `Sync` (an internal mutex), and any number of handles or processes can share the file.
- **Schema version** lives in `PRAGMA user_version`; a newer file is refused (`TmError::SchemaTooNew`).

### Settings (`settings.rs`)

`config.toml` at `$XDG_CONFIG_HOME/iwannaread/config.toml` (`dirs`: `%APPDATA%` on Windows, `~/Library/Application Support` on macOS).

| Top level (8) | Default | Source |
|---|---|---|
| `target_language` | `en` | first run preselects the OS language |
| `setup_complete` | absent = `true` | written only as `false` while the first-run setup is unfinished (`docs/phase2/setup.md`) |
| `mode` | `subtitle-bar` (also `cover`, `snapshot`, `reader`, `lookup`) | ROADMAP: subtitle bar until Cover lands |
| `text_size` | 46 px at 1080p, clamped to 18–200 | readability defaults |
| `background_opacity` | 0.55 | 50–60% backplate |
| `font` | `Noto Sans CJK JP` | |
| `show_original` | `off` (also `below`, `hover`) | |
| `hotkeys` | `toggle-arrange`, `toggle-overlay`, `retranslate`, `snapshot` → `Alt+Shift+…`; `""` disables one | |
| `engine` | `{ kind = "local", model = "sugoi-14b-ultra-q4km" }`; or `{ kind = "online" }`, `{ kind = "api-key", provider = "anthropic" \| "deepl" \| "openai-compatible" }` | S3: local is the low-latency default |

Everything else is under `[advanced]`, for example:

- source language and preset;
- settle 150 ms with a 1 s cap;
- dedup thresholds 0.65/0.55;
- OCR threads 4 (clamped to 1–4, from S2);
- furigana filter, translation memory on/off;
- context turns and summary refresh;
- translate timeout;
- the Anthropic model (`claude-haiku-5-5`), the OpenAI-compatible URL and model;
- outline, crossfade, shimmer delay, snap distance 10;
- Textractor port 6677;
- model mirrors and models dir;
- log filter.

- **Versioned.** `version = 2`. Older files are migrated in memory step by step (`migrate`); a newer file is refused (`SettingsError::TooNew`), so an old build never overwrites a newer build's settings. Loading never writes; the caller decides to `save`.
- **v1 is a pre-release draft that never shipped:** flat `font_size`/`opacity`, boolean `show_original`, `mode = "subtitle"`, and `engine = "<provider>"` with a separate `local_model`. A file without `version` reads as v1. It exists so the migration path is exercised before the first release (`tests/fixtures/settings-v1.toml`).
- **Defaults everywhere.** Any missing key takes its default. Out-of-range values are clamped with a warning (`LoadReport::warnings`). Missing hotkeys are restored; deliberately emptied ones stay empty. A wrongly typed value is a parse error, not a silent default.
- **Atomic save:** temp file in the same directory, fsync, rename, fsync of the directory. API keys never go in the file.

### Per-game profiles (`profiles.rs`)

`$XDG_CONFIG_HOME/iwannaread/profiles.toml`, rewritten atomically on every `put`/`remove`.

- **Key:** `GameId` plus `MonitorLayout`.
  - `GameId::from_window(exe, class, app_id)` prefers the executable's file name (so a moved install keeps its profile), then the X11 `WM_CLASS`, then the Wayland `app_id`.
  - `MonitorLayout::from_outputs` is a sorted fingerprint, for example `DP-1:2560x1440@1.25+0+0;HDMI-A-1:1920x1080@1+2560+0`.
- **Value:** `GameProfile`:
  - the anchor (`stay`, `follow`, `cover`);
  - `panel` and optional `ocr_region`, in logical units relative to the game window;
  - `StyleOverrides`: mode, text size, opacity, font, show original;
  - `updated_unix_ms`.
- **API:**
  - `get(&key)` returns an exact match.
  - `find(&game, &layout)` returns the exact layout, else the game's most recently saved profile on any layout. The caller clamps it to the visible bounds.
  - `put` rejects non-finite or negative geometry and empty ids, and rolls memory back if the write fails.
  - `list()` and `remove()` complete the set.
- **One writer.** Two processes writing the file would each replace it whole (last writer wins), never corrupt it.

### API keys (`secrets.rs`)

`SecretStore::platform()` uses keyring-core with one store per OS. The `keyring` v4 crate's own docs tell applications to link keyring-core and the stores they need, rather than the all-in-one crate:

- **Linux and BSD:** `zbus-secret-service-keyring-store`, the freedesktop Secret Service (gnome-keyring, KWallet 6, KeePassXC, oo7-daemon). It uses an encrypted DH/AES transfer session and the async-io runtime, so it needs no caller runtime.
- **Windows:** `windows-native-keyring-store` (Credential Manager).
- **macOS:** `apple-native-keyring-store` (keychain).

Keys are stored under service `iwannaread`, user `<provider id>`, so `secret-tool search service iwannaread` finds them. `get`/`set`/`delete` act per provider. `resolve(provider)` prefers `ANTHROPIC_API_KEY`/`DEEPL_API_KEY`/`OPENAI_API_KEY`/`OPENROUTER_API_KEY` (as AGENTS.md requires), then the keyring. `SecretStore::in_memory()` is for tests and keyring-less sessions. `Debug` never prints a secret.

## `iwr-models`

### `models.toml`

The repo-root manifest is embedded in the binary (`Manifest::builtin()`). Each `[[model]]` has:

- `id`, `repo`, and `revision` (the full 40-hex commit);
- an SPDX `license`, `commercial_use` and `default_download`;
- `purpose` (`ocr-detect`, `ocr-recognize`, `tokenizer`, `translate`);
- optional `requires`, and a `description`;
- `files`, each with `path`, `size` and `sha256`.

Validation collects every problem: formats, duplicates, unknown or cyclic `requires`, unknown fields.

| id | repo @ revision | licence | default | size |
|---|---|---|---|---|
| `ppocrv6-tiny-det` | PaddlePaddle/PP-OCRv6_tiny_det_onnx @ `2ba1506c0380` | Apache-2.0 | yes | 1.8 MB |
| `ppocrv6-small-rec` | PaddlePaddle/PP-OCRv6_small_rec_onnx @ `b8f84f0b80c5` | Apache-2.0 | yes | 21.3 MB |
| `korean-ppocrv5-mobile-rec` | PaddlePaddle/korean_PP-OCRv5_mobile_rec_onnx @ `5c6f574b8e22` | Apache-2.0 | yes | 13.5 MB |
| `meikiocr-det` | rtr46/meiki.text.detect.v0 @ `a9cffa4f60cb` | LGPL-3.0-only | no | 28.6 MB |
| `meikiocr-rec` (requires det) | rtr46/meiki.txt.recognition.v0 @ `a28cf5874dc2` | LGPL-3.0-only | no | 31.5 MB |
| `manga-ocr-base-onnx` (requires tokenizer) | onnx-community/manga-ocr-base-ONNX @ `f9023406bb2f` | Apache-2.0 | no | 460.9 MB |
| `manga-ocr-base-tokenizer` | kha-white/manga-ocr-base @ `aa6573bd10b0` | Apache-2.0 | no | 24.7 KB |
| `sugoi-14b-ultra-q4km` | sugoitoolkit/Sugoi-14B-Ultra-GGUF @ `d8dd836bf519` | Apache-2.0 | no | 9.0 GB |

The hashes come from `.cache/models/MANIFEST.tsv` and the S2/S3 reports. `iwr-models check-remote` re-checked all 35 facts against the Hugging Face API at each pinned revision: LFS SHA-256 from the API, and small non-LFS files downloaded and hashed. The default bundle is S2's recommendation: PP-OCRv6 tiny det, small rec and the Korean rec, 36.6 MB, all Apache-2.0. The `.yml` files carry the preprocessing config and the recogniser's character dictionary.

meikiocr's model cards say `lgpl-3.0` without "only" or "or later"; the manifest records the narrower `LGPL-3.0-only`. It stays optional until the licence decision in the ROADMAP is made.

### Licence gate

`cargo run -p iwr-models -- check-licences` exits 1 if any model a default download would fetch (`default_download` plus everything it `requires`):

- has `commercial_use = false`;
- has a non-commercial licence (any `-NC` id);
- or has a licence not on the permissive list (Apache-2.0, MIT, BSD-2/3-Clause, ISC, CC0-1.0, CC-BY-4.0, Unlicense, Zlib). Copyleft therefore needs an explicit decision.

Any model whose licence is NC but whose flag says `commercial_use = true` also fails. Optional copyleft or NC models print warnings. CI tier 1 now runs the gate.

### Downloader

`Downloader::for_manifest(root, &manifest).mirror(url).build()?.fetch(&manifest, &["ppocrv6-tiny-det"], &mut progress).await?`

1. If the installed file verifies, nothing is downloaded. A damaged installed file is deleted and fetched again.
2. Endpoints are tried in order: Hugging Face first, then mirrors (`--mirror`, or `advanced.model_mirrors`). The URL is `<endpoint>/<repo>/resolve/<revision>/<path>`.
3. Data streams to `<file>.partial`. An existing `.partial` is hashed first, then resumed with `Range: bytes=N-`.
   - A `206` must carry a matching `Content-Range`; otherwise the download starts over.
   - A `200` means the server ignored the Range: truncate and start over.
   - A stream that ends early is resumed on the same endpoint; an attempt that added bytes is not counted as a failure.
   - 5xx, 408, 429 and connection errors are retried 3 times with backoff, then the next endpoint is tried. Other 4xx move to the next endpoint at once.
   - A body longer than the manifest size is deleted, and the next endpoint is tried.
4. The SHA-256 is computed as the bytes arrive. A mismatch deletes the `.partial` and tries the next endpoint.
5. The file is fsynced, renamed over `<models dir>/<id>/<revision>/<path>`, and the directory is fsynced. A new revision installs beside the old one.
6. A per-model `.lock` (`File::try_lock`) refuses a concurrent download (`DownloadError::Busy`).

If every attempt was a connection or DNS failure, the error is `DownloadError::Offline` ("are you offline?"); otherwise `Failed` lists every attempt. Progress events go to a callback: `Request` (with `range_from`), `Bytes`, `Restarted`, `Retry`, `Verifying`, `Rejected`, `Installed`, `AlreadyInstalled`.

The models dir is `$IWR_MODELS_DIR`, else `$XDG_DATA_HOME/iwannaread/models` (`dirs::data_local_dir`: `%LOCALAPPDATA%` on Windows, `~/Library/Application Support` on macOS).

**TLS:** reqwest 0.13 with `rustls-no-provider` and the ring provider, installed with `install_default()` unless the process already chose one. reqwest's default provider, aws-lc-rs, builds AWS-LC, a much larger C library. Certificates come from the platform verifier, which reads `/etc/ssl/certs` on NixOS.

### CLI

```
iwr-models [--manifest FILE] list | check-licences | check-remote [ID...] | fetch ID... [--dir D] [--mirror URL]... [--endpoint URL]... | verify [ID...] [--dir D] | path ID [FILE]
```

Exit status: 0 for ok, 1 for a failed check, 2 for a usage error. `verify` with no ids checks the installed models and fails on corruption. With ids, it also fails on anything not fully installed.

## What the verification found

1. **SQLITE_BUSY while switching a fresh database to WAL.** Running the store tests as Windows binaries under Wine hung `concurrent_writers_queue_instead_of_failing`: four connections creating the file at once.
   - `PRAGMA journal_mode=WAL` returned "database is locked" at once; the busy handler never ran. The step was found by naming it in `TmError::Open`.
   - Linux hides the race, because connections in one process share SQLite's lock table.
   - **Fix:** switch only if not already WAL, and retry the whole setup with backoff up to the busy timeout.
   - **Result:** under Wine, 13 of 20 runs failed before the fix; 20 of 20 pass after it, with 19 retries recorded.
2. **A test assumed `/` separators.** It built an expected path with `join("a/b/c")`; Wine showed the library correctly uses `\`. The test is fixed.
3. **The key proptests have teeth.** Two mutants of `normalize.rs` were caught. The shrunk input `八` + U+3099 is now a unit test and is kept in the proptest regressions file.
4. **Hugging Face's CDN honours Range.** In the live resume test, the `Range: bytes=1000000-` request was answered from byte 1,000,000; the first progress report came at 1,016,375, one chunk later, and the result verified.
5. **`gnome-keyring-daemon` calls `syslog()`.** It runs under `bwrap --tmpfs /run/systemd/journal`, so nothing reaches the host journal. The user journal was readable: 5,653 entries from all processes over the window, none mentioning gnome-keyring or the run.
6. **The C build scripts fail on Linux-hosted cross-checks.** Bundled SQLite and ring do not build for `x86_64-pc-windows-msvc` or `aarch64-apple-darwin` from Linux (no target SDK). The crates are therefore checked by the Wine job and natively instead. CI was changed accordingly.

## Limits

- **Keyring backends exercised at runtime:**
  - The Windows Credential Manager and macOS keychain stores compile and link (Wine build and native Mac build), but did not run. The user's Mac keychain must not be touched, and there is no Windows machine.
  - Only the Secret Service ran, against gnome-keyring 50.0. KWallet and oo7-daemon were not tried.
- **Journal check:** the host's system journal is not readable from this account. Only the user journal was checked, and no positive control was run, since that would write to the host journal.
- **Settings:** unknown keys are dropped silently on the next save.
- **Translation memory:** it has no size cap or eviction yet.
- **Downloader:**
  - It sends no Hugging Face token; none of the pinned repos is gated.
  - `check-remote` only understands the Hugging Face API.
  - No mirror is configured by default. A third-party mirror would see which models a user downloads, so mirrors are opt-in; hashes make them safe for integrity.
- **Concurrency:** across processes only one writer is supported for `profiles.toml`; the translation memory supports many.

## Integration

- **Workspace dependencies.** Add `iwr-store = { path = "crates/store" }` and `iwr-models = { path = "crates/models" }` to `[workspace.dependencies]` when the app starts using them. This change left the root `Cargo.toml` alone.
- **Keyring calls from async code.** They block on D-Bus. In async code use `tokio::task::spawn_blocking`: zbus's blocking API cannot run on a tokio runtime thread.
  - If another crate (for example ashpd for the portal) turns on zbus's `tokio` feature, the blocking API switches to an internal tokio runtime. Re-run `scripts/secrets/isolated-keyring.sh` after integrating.
- **Cross-checks.** Once `iwannaread` depends on these crates, the Phase 0 cross-check `cargo check --target x86_64-pc-windows-msvc|aarch64-apple-darwin -p iwannaread` will fail in the C build scripts. Keep using the Wine job and native builds for those targets, or drop `iwannaread` from the Linux-hosted cross-check.
- **Game ids.** Use `GameId::as_key()` as the translation memory's game id, so profiles and the TM agree.
- **Settings window.** It can edit `Settings` directly. `Settings::load_report` returns the migration and clamp notes to show.
- **Models for the vision crate.** It should resolve model files with `iwr_models::file_path(root, model, file)` and fetch missing defaults with `Downloader::fetch` at first run.

## Reproduce

```sh
scripts/evidence/store-models.sh all             # Linux evidence: checks, tests, faults, licences, live, keyring, wine
nix develop -c scripts/secrets/isolated-keyring.sh 171 out.txt   # Secret Service only (private bus, scratch gnome-keyring)
IWR_LIVE_NET=1 nix develop -c cargo test -p iwr-models --test live_hf -- --ignored --nocapture
nix develop .#windows -c cargo test --no-fail-fast --target x86_64-pc-windows-gnu -p iwr-store -p iwr-models
# macOS: git archive HEAD | ssh mac 'tar -x -C ~/iwannaread-phase0/wt-store-models'; then on the Mac:
#   cargo test -p iwr-store -p iwr-models && cargo run -q -p iwr-models -- check-licences
```

`isolated-keyring.sh` builds gnome-keyring and libsecret from the flake's pinned nixpkgs when they are not on `PATH`. Adding `gnome-keyring` and `libsecret` to the dev shell's `testTools` makes that instant.
