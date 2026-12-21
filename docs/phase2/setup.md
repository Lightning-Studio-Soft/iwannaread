# First-run setup, engines and API keys

What someone who is not a developer sees the first time they start iwannaread. The first job was a console, a capture card and the console game.

## What it does

- **When it opens:** `iwannaread run` with no settings file yet, or with `setup_complete = false` in it (a setup quit before its end), opens the settings sheet as a setup (eight steps on the PC path, seven for a console):
  1. the language to read in;
  2. a preset card: Visual novel, Game, Manga, Books & web, Learning ([`presets.md`](presets.md));
  3. a game on this PC, or a console and its capture card;
  4. on the PC path, the permission: a sketch of the desktop's "Share a window" dialog under the portal; "nothing to allow" on X11, on compositors with ext-image-copy-capture and on Windows, where the user clicks the game's window after Start; on macOS "Allow Screen Recording" with a button that asks macOS while iwannaread lacks that permission, "nothing to allow" and the window click once it has it (`CaptureAsk::detect`);
  5. who translates;
  6. a game glossary;
  7. the phone view;
  8. done.
- **After the sheet, on the PC path** (`crates/app/src/overlay/setup_flow.rs`):
  - **Click the game window:** on X11 and ext-image-copy-capture, the screen dims under "Click the game's window · right-click to skip". The click's point goes to `iwr_pipeline::window_at`, which finds the window there, and only that window is read (`WindowTarget::Picked`). Under the portal the desktop's own dialog is this step.
  - **The box:** once the window is known, the picker opens with the preset's region already drawn, tightened to the detected text. The user drags another box or keeps it with the bar's buttons.
  - `ctl status` reports `setup_step` `window` and `area`, and the overlay logs `setup_window_pick`, `setup_window_click` or `setup_window_skip`, then `setup_area`.
- **The controls:** each step uses the same controls as Settings, and every choice applies and saves at once.
  - A console cannot continue without its card.
  - "Skip setup", or the sheet's close button, ends it from any step.
  - `ctl setup` (or the bus's `Setup`) opens it again later. Opening it detects again what the system asks, as a first start does (`SettingsForm::open_setup`).
- **Nothing is captured during setup.** The pipeline starts when the setup ends, reading the saved settings with the command line on top. Before, a first start on KDE opened the ScreenCast portal's window picker before the user had said they play on a console.
- **Saving:** the setup saves as the person chooses, and writes `setup_complete = false` with the first save; it writes the key away again (absent means done) when the setup ends: the sheet's end, and on the PC path the window click and the area box (done, skipped with a right click, or not placeable). Quitting before that opens the setup again at the next start, with the choices already made; a file without the key (written by an earlier build) never does. Tests opt out with `IWR_NO_SETUP=1` (`pipeline.sh`, `pipeline-live.sh`).

**Honest engine choices.** The engine buttons now say what they do:
- **"Built in":** stored as `online`, it is the offline OPUS-MT translator; there is no keyless online engine yet.
- **"Claude":** your own Anthropic key (`sk-ant-…`) or OpenRouter key (`sk-or-…`); an OpenRouter key runs Claude through OpenRouter.
- **"Local model":** a llama.cpp server you run.

Each choice has a one-line hint. Changing the engine restarts the pipeline with it.

**API keys are saved now.** The key field was shown before, but nothing saved what was typed.
- **Saving:** "Save" (or Enter) stores the key in the system keyring, off the UI thread because the keyring blocks on D-Bus. The field then clears and says a key is saved.
- **When it is used:** a saved key for the engine in use takes effect at once.
- **Opening the sheet:** it asks the keyring (or the environment) whether a key is there.
- **Logging:** the key is never logged; only the provider is.

**No empty sliver.** Until there is a line, a speaker or a badge, the subtitle bar is not drawn and takes no clicks. Before, it sat on screen as a narrow dark pill, its grip over an empty tint. Arrange still shows it, so it can be placed.

## Evidence (`docs/verification/phase2/setup/`)

The whole first run in the KDE Plasma VM. `console.sh` with `IWR_FIRST_RUN=1`, the rhythm scene and a game glossary passed 18/18 checks (`setup-results.json`). The script makes the setting changes the setup's buttons make (`ctl setting setup next`, `source console`, `card /dev/video20`, `engine built-in`, `glossary real-game`, `phone on`, `setup finish`).

| Image | What it shows |
|---|---|
| `setup-01-welcome.png` | The setup open on first start, step 1 (no Back on the first step), and no empty bar on the desktop. |
| `setup-02-source.png` | "A console" with the capture card listed from sysfs: "iwr HDMI sim (/dev/video20)". |
| `setup-03-engine.png` | "Built in" chosen, with its hint. |
| `setup-04-names.png` | The names step with a game glossary picked (the glossary's name is blurred in the published copy). |
| `setup-05-phone.png` | The phone view on, its QR code and link. The test binds it to 127.0.0.1, and the token is a throwaway from inside the VM. |
| `setup-06-done.png` | The last step: no Skip, "Start". |
| `setup-07-after-setup-mirror.png` | After setup: the card read and mirrored, translated with the glossary ("If you get a microphone, we'll be free."). |

`setup-saved-config.toml` is the file the setup wrote: `glossary = "real-game"`, `[engine] kind = "online"`, `[console] enabled, device = "/dev/video20"`, `[phone] enabled`.

The checks:
- `setup_opens_on_first_run`;
- `nothing_captured_during_setup` (no pipeline log until the end);
- `setup_reaches_its_last_step` and `setup_closes`;
- `setup_saved_the_choices`;
- then every console check on the pipeline the setup started.

The first line's time (about 42 s) is the time spent in setup: that line was on the console before the pipeline started. The lines after it took 265–330 ms.

**Other tests:**
- Unit: the steps, the card gate, Back and Finish, the `ctl` hooks, and the key-saved state.
- Goldens:
  - `crates/app/tests/golden/setup-<step>-tiny-skia.png` (every step);
  - the settings sheet in every theme, now with the engine hints and the key's Save button.
- Phase 1 again on the final build: `overlay.sh sway` 53/53, `area.sh sway` 47/47, `pipeline.sh cosmic vn` 26/26.

## First run under 60 seconds (`docs/verification/phase2/setup/first-run/`)

`scripts/e2e/first-run.sh sway|x11|kde <display> <out> [preset]` (build: `cargo build --release -p iwannaread -p iwr-minigames --bins; cargo build -p iwr-wl-input`) does the following:
- It starts the iwr-novel mini game and shows its first line.
- At t0 it starts `iwannaread run` with a fresh config (no `IWR_NO_SETUP`).
- It walks the setup at a person's pace: about 3–5 s on each step, choices through `ctl setting`, and real pointer clicks for the window and the picker bar.
- It takes a screenshot at each step (`NN-*.png`) and writes `*-timing.json`, `*-results.json` and the load averages.

| Session | Result | Sheet done | First translated line | Load average at start |
|---|---|---|---|---|
| nested sway, ext-image-copy-capture | 15/15 | 32.7 s | **41.0 s** | 53.9 |
| X11 (`scripts/x11/session.sh`) | 15/15 | 36.2 s | **46.1 s** | 45.1 |
| KDE Plasma VM, the real ScreenCast portal | 16/16 | 33.9 s | **46.6 s** (43.1 s without the test's 4.0 s of screenshots) | host 26.1 |

**The KDE run** happens inside the VM (agent-notes/machines.md "KDE Plasma VM", with the VM's `/repo` pointed at the checkout under test):

```sh
scripts/vm/kde/run.sh build && scripts/vm/kde/run.sh start && scripts/vm/kde/run.sh wait
scripts/vm/kde/run.sh ssh 'IWR_LIVE_STATE=/tmp/fr-state bash /repo/scripts/e2e/first-run.sh kde 0 /tmp/fr-out >/tmp/fr-out/run.log 2>&1'
scripts/vm/kde/run.sh fetch /tmp/fr-out OUT; scripts/vm/kde/run.sh stop
```

How it differs from the other two:
- Input is KWin's fake input (`iwr-wl-input`), screenshots are `spectacle`, and the window list comes from a KWin script.
- The window step is KDE's own dialog. The script clicks the game's card, 504 px below the dialog's top, and the check is `capture_started_on_a_window_stream` (the portal, a window, the overlay excluded) instead of the clicked window's title.
- **The suggested box was drawn in the wrong place under the portal** in this run: [`kde-visual-novel-07-suggested-box.png`](../verification/phase2/setup/first-run/kde-visual-novel-07-suggested-box.png). It sat at the screen's left edge, not over the game at 80,50, because the portal's window was never placed (it was assumed to be at 0,0). The line was still read and translated right. **Fixed** on `lane/kde-box`: KWin now finds the picked window, and the box lands on the game, windowed, maximized and fullscreen. Where no window can be placed, the setup skips the box and translates in the subtitle bar with a notice ([`kde-box.md`](kde-box.md)).

Earlier KDE tries while the host's load was 68–76 passed every other check but took 79–120 s: the VM's CPUs were starved (each shell step took about 0.1 s, and each `spectacle` shot 3–7 s). The timed run above was made at load 26.

**Fixed in the script:** its waits on log counts (`wait_until 300 test "$(countlog …)" -gt 0`) worked out the count once, so they spun to their timeout. They now re-read the log. The sway and X11 times above were measured with the old waits. They hold as upper bounds: the translation was already in the log when the script looked, so a wait that re-reads would have returned no later. `preset-pages.sh` had the same fault and is fixed too. Screenshot time is now counted apart (`screenshots_s` in `*-timing.json`), and the 60 s check uses the time without it.

The checks are:
- the setup opens on first run, with the preset step second and the permission preview on the PC path;
- nothing is captured during the sheet, nor before the window click;
- the click lands on the game, and `capture_started` names the clicked window;
- the area step offers a suggested box, which is kept as the area;
- the box lies on the game's window and holds the start of its line (`suggested_box_on_the_game_window`, `suggested_box_holds_the_line`); with an in-place preset, the blocks lie over the line (`blocks_over_the_line`). On KDE, the pipeline's rect is KWin's frame (`game_placed_by_kwin`), and `IWR_FR_WINDOW=windowed|maximized|fullscreen|twins` sets the game's window ([`kde-box.md`](kde-box.md));
- the display is the preset's;
- the first `translation` comes in under 60 s, from opus-mt;
- `preset` is saved in `config.toml`.

What the screenshots show (each one inspected):
- [`sway-visual-novel-04-permission.png`](../verification/phase2/setup/first-run/sway-visual-novel-04-permission.png): "Nothing to allow", step 4 of 8.
- [`sway-visual-novel-06-click-the-game.png`](../verification/phase2/setup/first-run/sway-visual-novel-06-click-the-game.png): the dimmed screen with the click hint.
- [`sway-visual-novel-07-suggested-box.png`](../verification/phase2/setup/first-run/sway-visual-novel-07-suggested-box.png): the text box already drawn, 1116×256.
- [`sway-visual-novel-08-first-translation.png`](../verification/phase2/setup/first-run/sway-visual-novel-08-first-translation.png): the subtitle bar with the line in English.
- The X11 counterparts look the same, with the "X11 session: no dialog" note.

The KDE screenshots, each inspected:
- [`kde-visual-novel-04-permission.png`](../verification/phase2/setup/first-run/kde-visual-novel-04-permission.png): "Your desktop will ask", with the sketch of a "Share a window" dialog.
- [`kde-visual-novel-06-portal-dialog.png`](../verification/phase2/setup/first-run/kde-visual-novel-06-portal-dialog.png): KDE's real "Share screen with" dialog, with the game's window under "Windows". A KDE "Request for Donation" notification also shows, beside it.
- [`kde-visual-novel-08-first-translation.png`](../verification/phase2/setup/first-run/kde-visual-novel-08-first-translation.png): the subtitle bar over the game with "A whistle sounded long in the harbor town at dusk."

## Not done

- **The suggested box under the portal**: fixed on KDE ([`kde-box.md`](kde-box.md)). Other portal desktops (GNOME) have no way to place a picked window: they now get the subtitle bar and a notice instead of a box at the corner.
- **The keyring path with a real keyring and a real key.** Done since on Fedora 44 KDE: an OpenRouter key typed into the field and saved in KDE's keyring from inside the Flatpak ([`fedora.md`](fedora.md)). The nested sessions have no Secret Service.
- **Picking the API provider in the form:** DeepL or OpenAI-compatible are still set in `config.toml`.

## Changes from Fedora KDE

Running the setup as a user would, on Fedora 44 KDE, changed it ([`fedora.md`](fedora.md)):
- **The first engine offered is "Built in".** It works with nothing else installed; the stored default, a local model, needs a llama.cpp server.
- **The desktop asks about global shortcuts after the setup, not during it.** KDE's dialog had opened under the sheet, then under the mirror. Translating now starts once the dialog is answered, at most 2 minutes later.
- **Picking Claude before pasting a key shows no error.** If the setup ends without a key, the built-in engine translates under a notice until a key is saved.
