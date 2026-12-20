# Setup resume: a setup quit before its end comes back

A first setup that is quit before its end opens again at the next start; a finished one does not. Before, `run` decided only from whether `config.toml` existed, and the setup saves after its first step, so quitting mid-setup skipped it for good.

Script: `scripts/e2e/setup-resume.sh` (nested headless sway, display 77, runtime dir `/tmp/claude-1000/iwr-rt77`, `taskset -c 0-3`). It reads the app's own `ctl status` (`setup_step`), the overlay's event log and the saved `config.toml`; no screenshot is needed.

```sh
IWR_MODELS_DIR=<models dir> IWR_RT_BASE=/tmp/claude-1000 nix develop --builders '' -c \
  taskset -c 0-3 scripts/e2e/setup-resume.sh 77 <out-dir>
```

Steps: (1) start with no settings, press "next", pick the Game preset, quit; (2) start again, the sheet must be on `welcome`; finish it, skip the window click with a right click, wait for the `setup_complete` event, quit; (3) start again, the sheet must stay shut.

| Run | Result | Files |
|---|---|---|
| with the fix | 10 of 10 checks pass | `with-fix-checks.txt`, `with-fix/` |
| `main` (238a0670, source of `crates/` stashed, same script) | `quit_setup_opens_again_at_the_next_start` FAILS (the second start skips the setup), as do `the_file_says_the_setup_is_not_over` and `finishing_the_setup_ends_it` (the key and event do not exist there) | `on-main-checks.txt`, `on-main/` |

`on-main-checks.txt` also lists `no_settings_before_a_choice` as failed: that check was racy (the sheet saves on its first step) and was dropped from the script afterwards; it is not part of the fix's verdict.

`/proc/loadavg` (1, 5, 15 min, runs and idle checks): `on-main/loadavg-start.txt`, `on-main/loadavg-end.txt`, `with-fix/loadavg-start.txt`, `with-fix/loadavg-end.txt`. The machine was loaded (about 45-60) throughout; nothing here is timed.

`config-after-one-choice.toml` in each directory is the file after step 1 (the fix has `setup_complete = false`); `config-after-setup.toml` after step 2 (the key is gone).
