# CI: what runs when, and what it costs

Written 2026-12-17 on `lane/ci`. The method is the one the studio's Zig engine repository uses (a classifier of the changed paths, gate jobs as the required checks, the merge queue running everything, caches saved by branch runs and restored by pull requests); the code is this repository's own, for a Rust and Nix workspace.

**Since 2026-12-17 it runs on GitHub.** The repository is public, so GitHub-hosted runners cost nothing and the minute multipliers below (Windows 2x, macOS 10x) applied only while it was private; the classifier still saves wall-clock time. The first fully green run is in "Measured on GitHub". Before that, no job of this repository started after 2026-12-06 (the organisation's Actions billing), so the "before" and "after" figures further down are the last run that did start (cold caches) and a model, and say so.

## Measured on GitHub

Run 50177555541 (2026-12-17, the pull request that made CI pass on the public repository), everything run because the change touched the workflow. The caches were cold: pull requests restore caches but only pushes to `main` save them, and none had run yet.

| Job | Wall time |
|---|---|
| `changes` | 41 s |
| `linux` (fmt, clippy, the workspace tests, deny, licences, notices, Wine, cross-checks) | 36 min 28 s |
| `quality` | 14 min 9 s |
| `native (windows-2025)` (ONNX Runtime, build, core tests) | 19 min 2 s |
| `native (macos-26)` (the same) | 12 min 40 s |
| the whole run, `changes` to `ci` | about 57 min, plus the macOS rerun below |

GitHub sometimes finds no macOS arm64 runner: twice in the first nine runs the job was cancelled after 15 minutes with "The job was not acquired by Runner of type hosted even after multiple attempts" and a notice about capacity. Rerun that job (`gh run rerun <id> --failed`); a merge-queue entry it hits drops out of the queue and has to be added again.

## What was wrong

| Finding | Evidence |
|---|---|
| Every push ran twice (`push` on every branch, then `pull_request`) and every run ran every job. | run list: a `push` and a `pull_request` run for one commit |
| One run of everything cost about 313 minute-equivalents: Linux 21, notices 4, quality 24, Windows 42 (x2), macOS 18 (x10). | run 47586937189 (2026-12-06), step times in "Estimates" |
| The Windows and macOS jobs could not link: `ort-sys` downloads no ONNX Runtime and only the Nix shell supplies one (`unresolved external symbol OrtGetApiBase`, `Undefined symbols … ort-sys could not link to ONNX Runtime`). They cost 60 minutes to fail. | same run, `native` jobs, "Core unit tests" |
| `magic-nix-cache-action@v8` was broken: it logged `Unable to authenticate to FlakeHub`, the GitHub cache answered `Failed to restore: Cache service responded with 400` and later `rate limit exceeded` (HTTP 418, "substituter … is disabled"). It also bought nothing: the whole dev shell (558 store paths, 5.7 GB) comes from cache.nixos.org in 72 s with no local builds. | nightly run 47516976872 and run 47586937189 logs |
| The nightly died of disk space (83 MB free) with the cosmic, niri and kwin e2e runs exiting 1, after a cold 14 min 15 s `cargo build`; the Phase 0 `nightly-e2e` workflow on `main` is what GitHub schedules (a schedule runs the default branch's file), and from 2026-12-06 its job no longer starts (billing). | runs 47516976872 (2026-12-05) and 47646099470 |
| `cargo deny check` fails today: `serde_json 1.0.151` carries RUSTSEC-2026-0649, 0650 and 0659 (fixed in 1.0.157). The advisory database moves, so this job goes red on a date, not on a change. | local run, below |
| No job had a timeout (a hung job holds a runner for six hours), no concurrency group, every job logged to a broken cache, artifacts kept 90 days. | the old workflows |

## What runs when

| Event | What runs |
|---|---|
| Pull request | `changes` classifies the paths; then only the jobs the change needs. A new push to the pull request cancels the old run. |
| Merge queue (`merge_group`) | everything: Linux (whole workspace, deny, notices, Wine, cross-checks), Windows and macOS, quality. Never cancelled. |
| Push to `main` | everything, unless the merge queue already ran everything on this very tree (`scripts/ci/tree-verified.sh`: a squash of a queue entry lands the tree the queue checked); then every job is skipped and the run says which queue run vouches for it. Never cancelled. |
| `workflow_dispatch` | everything. |
| Nightly (03:17 UTC) | `nightly.yml`: only if the commit differs from the one the last green scheduled run checked (`scripts/ci/since-last-run.sh`; a failed last run runs again): the e2e matrix, the L0 checks (fuzz, Miri, ASan, fault injection) and the criterion benchmarks. It repeats no test of `ci.yml`. |
| Weekly (Monday) | `weekly.yml`: the model canary with downloads. It now holds the HEAD checks too: the daily HEAD-only canary the nightly ran was a subset of it. |
| `rerecord.yml` | by hand, as before. |

`ci` is the one required check. It is green when every job under it passed or was skipped on purpose, red when any failed or was cancelled or when the classifier did not finish (`scripts/ci/gate.sh`, `gate_test.sh`). It reports on `merge_group` too. `scripts/github/ruleset-main.json` lists it; `apply-rules.sh` leaves it out unless run with `REQUIRE_CI=1` (a required check that never reports would block every merge); it has been required here since 2026-12-18.

Concurrency: a pull request's group is its ref and cancels superseded runs; every other event has a group of its own (the run id), so no main or merge-queue run is cancelled or held behind another.

## The classifier

`scripts/ci/changes.sh` reads the changed paths (`git diff --no-renames --name-only HEAD^1 HEAD` on the pull request's merge commit) and prints `key=value` lines for `$GITHUB_OUTPUT`. The first matching rule of its table wins; **a path no rule names runs everything**, as does no input, a workspace it cannot read (`cargo metadata --no-deps --offline` fails) and a path under `crates/` or `tools/` that is no workspace member: it fails open. `changes_test.sh --live` fails until every tracked file has a rule.

| Path | Decision |
|---|---|
| `.github/workflows/`, `scripts/ci/`, `Cargo.toml`, `Cargo.lock`, `flake.nix`, `flake.lock`, `clippy.toml`, `rust-toolchain*`, `rustfmt.toml`, `.cargo/`, `third_party/` | **everything** |
| `crates/<x>/…`, `tools/<x>/…` (a workspace member) | that package and every package that depends on it, at any depth (from `cargo metadata`, dev- and build-dependencies included): clippy and tests for exactly those (`-p a -p b`, or `--workspace` when it is all of them) |
| a crate's own `*.md` | nothing |
| `models.toml` | `iwr-models` and its dependents, the licence gate, the notices check, the OCR quality steps |
| `LICENSE`, `THIRD-PARTY-NOTICES` | `iwannaread` (it embeds both with `include_str!`) and the notices check |
| `eval/ocr/`, `docs/verification/phase0/ocr/samples/`, `docs/verification/phase2/real-game/` | `iwr-vision` (its tests read them) and the OCR quality steps |
| `eval/mt/` | `iwr-translate`, `iwr-local-ai` and the MT quality steps |
| `scripts/nested/dbus-session.conf` | `iwr-bus` (its tests read it) |
| `tools/synth-ocr/`, `tools/mt-eval/`, `scripts/eval/`, `scripts/canary/dev-models.tsv` | the quality steps they feed |
| `deny.toml` | cargo-deny |
| `packaging/notices/`, `scripts/notices.sh` | the notices check |
| `packaging/`, `scripts/packaging/{llama-pin,flatpak-sources-check}.sh` | the llama.cpp pin and Flatpak sources checks, which need no Nix shell and run inside `changes` |
| other `docs/`, `README`, `AGENTS`, `CONTRIBUTING`, `agent-notes/`, `reports/`, `research_notes/`, `.github/` templates, `spikes/`, `fuzz/`, `patches/`, the scripts only the e2e, VM, Mac, Windows and release work use | **nothing** (no link checker exists; none was invented) |

Derived decisions, each a list of the affected packages intersected with the one the old workflow hard-coded: the **Wine** tests and `.exe` probe (`iwr-core`, `-capture`, `-vision`, `-translate`, `-bus`, `-surface`, `-store`, `-models`; `iwr-ui` and `iwannaread` for the snapshots and the probe), the **Windows and macOS type-checks** (`cargo check --target …`, Linux only, minutes not multipliers), **cargo-deny** (a manifest changed, which is `everything` above) and the **licence gate**.

**Quality** (`quality` job) runs steps, not a block: the OCR models, the synthetic set and the CER gates when `iwr-vision`, `iwr-models`, `models.toml`, OCR data or the OCR scripts changed (the package's own files, not its dependents'); the mini games' OCR when `iwr-minigames`, `iwr-ui`, `iwr-vision` or `iwr-models` changed; the MT eval when `iwr-translate`, `iwr-local-ai`, `eval/mt` or `tools/mt-eval` changed. The merge queue runs all of it, so a distant effect is caught before it lands. The criterion benchmarks (no gate, report only) moved to the nightly.

**Native Windows and macOS** (macOS costs 10x a Linux minute, Windows 2x, on a private repository) run on the merge queue, a push to `main` that the queue did not check, and by hand; on a pull request only when `native` is true: a changed file of a package they build that has a platform `cfg` (`windows`, `target_os`, `unix`, `macos`…), a name that says a platform, a crate manifest or a build script. Everything else is type-checked for both targets and, for Windows, run under Wine, on Linux. They also wait for the Linux job (`needs`), so a change that fails clippy never pays for them. This is the one place the rule is a judgement: widen it by editing `platform_re` and `native_pkgs` in `changes.sh`.

## Jobs

| Job | Runs | Timeout | Notes |
|---|---|---|---|
| `changes` | always | 10 min | the classifier, its tests, the packaging checks (no Nix), the tree check on pushes |
| `linux` | a Rust, deny, licence or notices change | 75 min | one Nix install and one cache for fmt, clippy, tests, deny, licences, notices, Wine, cross-checks; each step has its own condition; `fmt` is cheap, clippy before tests |
| `native` (Windows, macOS) | as above, after `linux` | 60 / 45 min | `fail-fast: false` and `cargo test --no-fail-fast`: each platform reports every failing crate in one run (the repository is public, so neither runner costs anything) |
| `quality` | as above, after `linux` | 60 min | |
| `ci` | always | 5 min | the gate |
| nightly `decide`, `e2e`, `l0`, `bench` | | 5, 60, 60, 45 min | `decide` is one minute that skips about 120 on a night nothing moved |
| weekly `model-canary-full`, `rerecord` | | 30 min | |

Every artifact has a retention (7 to 30 days), every action is pinned to a commit.

## Caches

- **The Nix store: cache.nixos.org alone.** The default shell is 5.7 GB (589 store paths); the Windows shell 4.9 GB; the nightly one 4.8 GB. In the last nightly that ran, fetching 558 paths and unpacking the flake inputs took 72 s before the first `Compiling`. A GitHub-cache copy of it would take about as long to restore, would eat a fifth or more of the 10 GB the repository gets, and the only action that offered it failed on every run. The FlakeHub and Cachix routes need an account and a secret (CI has none). So no Nix cache action; the Nix installer is pinned at v16, the version that ran.
- **Cargo**: `Swatinem/rust-cache` per job (`linux`, `quality`, `l0`, `native-<os>`), keyed on `Cargo.lock` by the action and on `flake.lock` by us (the toolchain is Nix's, which the action cannot see). Saved only by a push or a run by hand, restored by pull requests and the nightly (`save-if`). The nightly e2e job restores the `linux` cache (a dev build of the same dependencies), the benchmark job the `quality` one. `CARGO_INCREMENTAL=0` and `CARGO_PROFILE_DEV_DEBUG=line-tables-only` keep the caches and the disk small; the dependencies build at `opt-level = 2`, which is what makes a cold build slow.
- **Cache scope**: a pull request reads its base branch's caches, and a merge-queue run only the default branch's. Both are `main`, so both start from what a push to `main` saved.
- **Models and fonts**: `actions/cache` for the OCR models (keyed on `dev-models.tsv`) and the synthetic-set fonts (keyed on `fetch-fonts.sh`), as before, now only for the steps that read them.
- **What defeats a cache across runners**: nothing in the repository sets `target-cpu` or `RUSTFLAGS`; the workspace path is the same on every GitHub runner of an OS; the Windows MinGW flag names a Nix store path that changes only with `flake.lock`, which is in the key. Verified by `git grep`, not by a run.
- **Disk**: a bare runner has about 14 GB free. `scripts/ci/free-disk.sh` deletes the preinstalled Android, .NET, Haskell, Boost and CodeQL toolchains in the background (about 25 GB) in the jobs that build.

## Problems found by running the jobs here, and their fixes

Every job that can run here was run on this branch with the commands the workflow uses (`nix develop -c …`, the same environment variables). What broke or would have broken:

| # | Found by | Problem | Fix |
|---|---|---|---|
| 1 | the 2026-12-06 log | `native` on Windows and macOS could not link: `ort-sys` is told not to download ONNX Runtime and nothing provided it | `scripts/ci/ort.sh` downloads the pinned NuGet package, checks its sha256 and prints `ORT_LIB_LOCATION` and, on macOS, an rpath; the `native` job feeds it to `$GITHUB_ENV` (and the DLL directory to `$GITHUB_PATH`). **Run on the Mac here**: `ort.sh osx-arm64`, then the portable crates built (2 min 33 s) and tested (464 tests passed) with that environment |
| 2 | `cargo deny check` here | `advisories FAILED`: `serde_json` 1.0.151 carries RUSTSEC-2026-0649, -0650 and -0659 | `cargo update -p serde_json` to 1.0.157, and the same version and checksum in `packaging/flatpak/cargo-sources.json` (`flatpak-sources-check.sh` still passes); `deny` now reports advisories, bans, licences and sources ok. Yanked-crate warnings remain (warnings only) |
| 3 | `cargo test --workspace` here | three `iwannaread` snapshot tests failed: the committed goldens predate the move to the studio organisation (the About section's source link) and the engine labels in setup ("Online AI", "Local model") | goldens regenerated with `IWR_SNAPSHOT_DIR`; `sheet-about` and the pixel difference of `setup-engine` were looked at, the theme sheets differ by 0.2 to 0.8 percent of their pixels (the link line) |
| 4 | `actionlint`-clean but wrong | `dtolnay/rust-toolchain` pinned by commit has no branch to name the toolchain | `with: toolchain: stable` |
| 5 | the 2026-12-06 and earlier logs | `magic-nix-cache` failed to authenticate to FlakeHub, answered 400 on restore and HTTP 418 (rate limit) on fetch, which broke `notices` | removed: the dev shell comes from cache.nixos.org (72 s cold) |
| 6 | run history | the nightly on `main` ran out of disk (83 MB left); the debug-info of a full dev build is large | `free-disk.sh`, `CARGO_PROFILE_DEV_DEBUG=line-tables-only`, and a `target` cache restored but never saved by the nightly |
| 7 | run history | every branch push ran the workflow twice (`push` and `pull_request`) | `push` only for `main` and `phase-2`; PRs and the merge queue have their own triggers |
| 8 | `tree-verified.sh` review | the "successful runs" query asked for `conclusion=success` as a filter the API does not take | `status=success` |
| 9 | `canary/models.sh` here | none: `models.toml` and `dev-models.tsv` (37 files, `--full` included) all pass against Hugging Face | the weekly and nightly keep working as they are |
| 10 | the Wine step here | `iwr-vision`'s tests could not link for `x86_64-pc-windows-gnu` (the Nix shell offers only the Linux ONNX Runtime), and `round_trip_over_a_real_socket` fails under Wine (its named pipe lets a second server claim the name; it passes natively) | the Wine step runs `ort.sh win-x64` and sets `ORT_LIB_LOCATION` and `WINEPATH`, and skips that one test. Run here: the eight portable crates, 458 tests passed under Wine |
| 11 | the cross-check here | `cargo check --target x86_64-pc-windows-msvc` (and darwin) failed in `onig_sys`, a C build through `iwr-vision`'s tokenizer that needs the target's compiler; the old workflow named the same packages, so that step could never pass | the cross-check lists the six packages without that dependency (`iwr-core`, `-capture`, `-translate`, `-bus`, `-surface`, `-ui`: 36 s and 26 s here); `iwr-vision` and the app are built by the Wine step and the native jobs |

## Estimates

Minute-equivalents: a Linux minute is 1, a Windows minute 2, a macOS minute 10, every job rounded up to whole minutes.

**Before** (the last run of the old workflow that started, run 47586937189, 2026-12-06, phase-2, cold caches; its jobs failed part-way, so each figure is a floor: the Wine, cross-check, deny, licence and benchmark steps never ran):

| Job | Measured | Steps |
|---|---|---|
| `linux` | 20 min 43 s | checkout 10 s, Nix 11 s, cache action 13 s, fmt 77 s, clippy 692 s, tests 432 s (failed) |
| `notices` | 3 min 52 s | Nix install, notices check 194 s (failed) |
| `quality` | 23 min 48 s | models 66 s, synthetic set 127 s, CER gates 478 s, mini games 712 s, MT eval 10 s (failed) |
| `native (windows-2025)` | 42 min 20 s (x2 = 84) | build 1,673 s, tests 827 s (failed to link) |
| `native (macos-26)` | 17 min 46 s (x10 = 178) | build 662 s, tests 369 s (failed to link) |
| **one run** | **about 313** | |

and the old workflow ran once for the push and once more for the pull request.

**After**, per decision, with these assumptions (all unmeasured on GitHub; edit the constants at the top of `scripts/ci/replay-history.sh`): `changes` and the gate 1 minute each; `linux` setup 3 minutes (the 72 s shell fetch, the installer, the cache restore) plus the lint and test minutes scaled by the share of the 21 packages affected, from the local runs on a loaded machine (load 70 and more, slower than a runner): clippy over the workspace 204 s, the workspace tests 485 s with a cold build; `LINT_TEST_FULL` is 12 minutes cold, and the model scales it down for a change touching a few packages; notices 1.5, deny 0.5, licences 0.5, Wine 10, cross-checks 3; Windows 17 minutes (x2) and macOS 8 (x10) with warm caches, against 42 and 18 cold; quality as measured on 2026-12-06 (the models, set, CER gates and mini games ran in full there, and the release dependencies it builds are cold in those numbers).

`scripts/ci/replay-history.sh origin/phase-2 60` replays the classifier on the last 60 first-parent commits of `phase-2` and prices them:

Minute-equivalents over the last 60 first-parent commits of `phase-2` (59 commits after the root), in total and per commit by what the classifier decided:

| | Total | Per commit |
|---|---|---|
| Before, one run per commit (the old workflow ran two: `push` and `pull_request`) | 18,467 | 313 |
| Before, push plus pull-request run | 36,934 | 626 |
| **After**, the pull-request run | **2,864** | 49 |
| **After**, pull-request run plus a full merge-queue run | **12,540** | 213 |

| What the classifier ran | Commits | PR run, avg | PR run + queue run, avg |
|---|---|---|---|
| `changes` and the gate only (docs, scripts, notes) | 32 | 2 | 166 |
| plus the packaging checks | 4 | 2 | 166 |
| plus `linux` only | 2 | 20 | 184 |
| plus `linux` and `quality` | 4 | 26 | 190 |
| plus `linux` and `native` | 3 | 133 | 297 |
| everything | 14 | 161 | 325 |

The "everything" commits are the ones touching `iwr-core`, `app` or the workspace files, which is how this project's history looks right now (phase-2 landing in big steps). The merge-queue run (164) is priced as a full run each time, and that is the biggest line left: the pull-request run costs 85 percent less than one old run (2,864 against 18,467), and with a full queue run on top the total is 66 percent below the old push plus pull-request pair (12,540 against 36,934) and 32 percent below a single old run.

Read it with its limits: "before" is one run per commit (the old workflow ran two); a merge-queue run is priced as a full run (164) because `native` is the bulk of it and the squash lands it once; the real figure depends on the caches, which no run has shown yet.

## What is not measured

- Warm-cache timings: the one measured run (above) was cold, so the "after" columns are still a model, not a measurement.
- Whether `Swatinem/rust-cache` restores across the `linux` and nightly jobs the way it should, and how large the caches get against the 10 GB limit (the `linux` cache holds the dev-profile dependencies and the MinGW target; if GitHub evicts it, the Wine step is the first to split into its own job).
- `act`: not run; it needs Docker images pulled from the network and cannot run the Nix, Windows or macOS jobs anyway. The workflow logic is covered by `actionlint`, `shellcheck` and the script tests instead.
- The Nix installer action v16 is what ran last; newer majors exist and are untested here.

## Owner tasks

None open. Done: the repository went public on 2026-12-17 (its jobs start, on free runners), `main` holds the current workflows (a schedule runs the default branch's files), and `ci` has been a required check since 2026-12-18 (`REQUIRE_CI=1 scripts/github/apply-rules.sh Lightning-Studio-Soft/iwannaread`, after the first green run).

## Checked locally, and what only GitHub can prove

Run on this branch with the workflow's commands, on a machine at load 50 to 95 (so slower than a runner):

| Job or step | Result |
|---|---|
| script tests (`changes_test.sh --live`, gate, since-last-run, tree-verified) | 238 checks and 3 suites pass; `actionlint` on all workflows and `shellcheck -x` on `scripts/ci/*.sh` clean |
| `linux`: notices, llama pin, Flatpak sources, fmt, licence gate, `cargo deny` (after the `serde_json` bump) | pass |
| `linux`: clippy `--workspace --all-targets -D warnings` | pass, 204 s |
| `linux`: `cargo test --workspace` (tiny-skia) | pass after the golden fix, 936 tests, 16 min cold at nice 10 |
| `linux`: Wine tests (eight portable crates, `ort.sh win-x64`, one test skipped), Wine snapshots, Wine build and `probe` | pass, 458 tests |
| `linux`: cross-check for msvc and darwin (six packages) | pass, 36 s and 26 s |
| `quality`: model fetch (also the 37-file canary, `--full` included), synthetic set, CER gates, mini games, MT replay, MT-eval tests | pass: 8 s, 66 s, 159 s, 256 s, 49 s, 3 s |
| `native` macOS, on the test Mac (`ort.sh osx-arm64`, build and test of the portable crates) | pass: build 2 min 33 s, 464 tests |
| warm one-package runs (touch one file, then clippy and test of that package) | `iwr-wl-input`: 32 s and 34 s; the store set: clippy 31 s |

**Only GitHub can prove**: that a runner starts at all (the billing block); the caches (their restore across jobs, their size against the 10 GB limit, the merge-queue scope); the Nix installer action on a fresh runner; `native` on a hosted Windows runner (`ort.sh win-x64` with PowerShell or `unzip`, the DLL on `PATH`) and on a hosted macOS image; the real minutes behind every "after" figure; the gate and the concurrency rules (they need events); the `ci` check name appearing in the ruleset (`REQUIRE_CI=1`).

**Proven on GitHub since** (run 50177555541): a runner starts; the Nix installer on a fresh runner; `native` on hosted Windows and macOS, after the fixes the first runs needed (`ort.sh` reading its checksum from stdin and unpacking under a `.zip` name on Windows, LF checkouts through `.gitattributes`, a hotkey test that no longer depends on timing); the gate; `ci` in the ruleset. Still open: the caches and the warm-cache minutes.
