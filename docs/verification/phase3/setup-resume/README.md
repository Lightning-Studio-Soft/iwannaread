# Setup resume: a setup quit before its end comes back

A first setup that is quit before its end opens again at the next start; a finished one does not. Before, `run` decided only from whether `config.toml` existed, and the setup saves after its first step, so quitting mid-setup skipped it for good.

Script: `scripts/e2e/setup-resume.sh` (nested headless sway, display 77, runtime dir `/tmp/claude-1000/iwr-rt77`, `taskset -c 0-3`). It reads the app's own `ctl status` (`setup_step`, `settings_open`), the overlay's event log (`settings_open` is logged when the sheet opens) and the saved `config.toml`, and takes one screenshot at the second start.

```sh
IWR_MODELS_DIR=<models dir> IWR_RT_BASE=/tmp/claude-1000 nix develop --builders '' -c \
  taskset -c 0-3 scripts/e2e/setup-resume.sh 77 <out-dir>
```

Steps: (1) start with no settings, press "next", pick the Game preset, quit; (2) start again: the sheet must be on `welcome` and have logged `settings_open`; finish it, skip the window click with a right click, wait for the `setup_complete` event, quit; (3) start again: the sheet must stay shut (no `setup_step`, `settings_open` false, and no `settings_open` event within 4 s).

| Run | Result | Files |
|---|---|---|
| with the fix (0dfa2bc6 and the script of this commit) | 11 of 11 checks pass | `with-fix-checks.txt`, `with-fix/` |
| `main` (238a0670's `crates/` checked out in the same worktree, same script) | 4 checks fail: the second start skips the setup (`quit_setup_opens_again_at_the_next_start`, `the_reopened_sheet_logs_settings_open`), and the key and the event do not exist there (`the_file_says_the_setup_is_not_over`, `finishing_the_setup_ends_it`) | `on-main-checks.txt`, `on-main/` |

On `main` the run-3 checks pass too: its setup never came back, so there was nothing to finish.

| Before (`main`): the second start | After: the second start |
|---|---|
| ![No setup: only the bar, which has no game to read](before-02-second-start.png) | ![The setup is back at Welcome, step 1 of 8](after-02-second-start.png) |

Both are 1280×800 grabs of the nested sway (`grim`), taken right after the second start's wait for the setup. Before, the setup is gone and the bar says it found no window to capture (no game runs in this test). After, the setup sheet is back at its first step.

The first version of this script read a status field that does not exist (`settings`) and an event the sheet never logs (`setup_…`), so two run-3 checks could not fail; a review found it. Both runs here use the corrected script.

`/proc/loadavg` (1, 5, 15 min, runs and idle checks): `on-main/loadavg-start.txt`, `on-main/loadavg-end.txt`, `with-fix/loadavg-start.txt`, `with-fix/loadavg-end.txt`: 18 to 33; nothing here is timed.

`config-after-one-choice.toml` in each directory is the file after step 1 (the fix has `setup_complete = false`); `config-after-setup.toml` after step 2 (the key is gone).
