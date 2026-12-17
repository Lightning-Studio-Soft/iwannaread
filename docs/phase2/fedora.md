# Fedora KDE: the PC the user will use

The app's first user runs Fedora KDE. On it, the Flatpak is the package to use: KWin is the one compositor that gives a sandboxed app the layer-shell overlay (S4), and Flatpak is how Fedora KDE installs apps. Until today it had only run in nested sessions on NixOS. This report runs it on a real Fedora 44 KDE Plasma desktop, installed and set up the way a user would, on the console path (a capture card, here the fake one).

## The test machine

`scripts/vm/fedora/` builds a Fedora 44 KDE VM from Fedora's own images:
- **Base:** Fedora 44 Cloud Base, checked against Fedora's signed `CHECKSUM` (`run.sh image`).
- **Made into the KDE Plasma edition** (`provision.sh`), with the same packages Fedora's KDE image uses (fedora-kiwi-descriptions `teams/kde.xml`):
  - the `@kde-desktop-environment` group;
  - `fedora-release-kde` (with its weak dependencies);
  - `plasma-welcome-fedora`.
- **firewalld's zone redone as a KDE install sets it.** firewalld picks its zone from `VARIANT_ID` when first installed. A KDE install gets FedoraWorkstation, which leaves ports 1025–65535 open; the cloud image had installed it as "public".

What the desktop is (`fedora-system.txt`):

| | |
|---|---|
| Fedora | 44, kernel 7.2.9 |
| Plasma, KWin | 6.7.5 |
| Login | **Plasma Login Manager** 6.7.5 (Fedora 44 KDE no longer installs SDDM) |
| Flatpak | 1.18.4, remotes: `fedora` only (Flathub comes with third-party repositories, off by default) |
| Portals | xdg-desktop-portal-kde 6.7.5 |
| SELinux | enforcing |
| Firewall | firewalld, zone FedoraWorkstation |
| Keyring | `ksecretd` (Plasma 6.7's Secret Service, unlocked at login by PAM) |

**How the tests drive it:**
- **Logging in:** the test types the password at Plasma Login Manager on the VM's virtual keyboard. Logging in with the password is what unlocks the keyring, as on the real-card PC.
- **Input and screenshots** go through QEMU's monitor (QMP): keys and clicks reach KWin as a keyboard and a tablet would, and screenshots are the VM's display as shown.
- **Test-only extras:**
  - v4l2loopback from RPM Fusion is the fake capture card (`/dev/video20`, "iwr HDMI sim");
  - the host's `/nix/store` and the repository are mounted read-only for the test tools (the HDMI simulator, `ctl`, Chromium).

  The app under test is the Flatpak bundle, installed in the guest.

## How the user installs it

This is what the test does, step by step:

1. **Copy `iwannaread.flatpak`** (41 MB) to the real-card PC and install it:

   ```sh
   flatpak install --user ~/Downloads/iwannaread.flatpak
   ```

   On a stock Fedora KDE without Flathub, this adds Flathub (named in the bundle) and fetches the runtime and its Mesa drivers once (about 1.7 GB on disk). It took 15 s here (`fedora-install-stock.txt`).

   **Or double-click the file** in Dolphin. Fedora KDE opens `.flatpak` files with Discover, which shows the app's page with "Install from Local bundle" (`fedora-discover-02-bundle-page.png`). Discover installs for every user of the PC, so it asks for the user password twice:
   - to add Flathub, which the bundle names for its runtime (`fedora-discover-03-password-for-flathub.png`);
   - to install a file that is not from a repository (`fedora-discover-04-password-for-the-bundle.png`).

   About 4 minutes later it shows "Launch", and Launch opens the setup (`fedora-discover-05-installed.png`, `fedora-discover-06-launched-setup.png`). Nothing in the app needs to change for this. Discover shows the licence as "Unknown" until the app's licence is chosen.
2. **Start "iwannaread"** from the application menu (`fedora-01-menu.png`). The first start downloads the text-recognition and translation models (134 MB), with progress in the bar (`fedora-02-model-download.png`).
3. **The setup** (seven steps on a console, eight on a PC; [setup](setup.md)). The test went through it as follows:
   - the language (English) and the preset (Visual novel);
   - "A console", and the capture card;
   - "Online AI" (Claude), with the key pasted and saved;
   - "the console game" for names and terms;
   - phone view on;
   - **Start.**
4. **KDE then asks** to allow four shortcuts: Alt+Shift+P (hold to hide the translations), Alt+Shift+R (read now), Alt+Shift+S (pick an area) and Alt+Shift+A (move or resize). Click OK.
5. **Next starts** open straight into translating.

**The user's phone** must be on the same Wi-Fi: scan the QR code in Settings → Phone. Fedora KDE's firewall zone allows the phone view's port. If the user's zone was ever changed to "public", open the port:

```sh
sudo firewall-cmd --permanent --add-port=47615/tcp && sudo firewall-cmd --reload
```

**Updates:** install a newer bundle the same way.

## Results

**`scripts/vm/fedora/first-start.sh`: 29/29 on 2026-12-03, 37/37 on 2026-12-04, and 38/38 on 2026-12-05 with the bundle rebuilt at d34e54f6 and again at 8e526e42** after the setup grew to eight steps (language and preset first), the engine button became "Online AI" and KDE began asking about four shortcuts (Plasma 6.8.4; [release QA](release-qa.md), `docs/verification/phase2/release-qa/fedora/`). The table below is the 12-03 run; the 12-04 run adds the checks `the_fake_card_exists`, `preset_step_second`, `source_step_third`, `engine_step_after_the_card`, `names_step`, `phone_step`, `done_step` and `all_four_shortcuts_bound`, and the 12-05 run `download_bar_is_drawn`. The shots that show the game's art stay out of the repository (`.cache/vm/fedora/out/art/`). It starts clean (no app, no app data, no saved key, KDE has never seen the shortcuts), installs the bundle and plays a first start:

| Check | What it shows |
|---|---|
| `app_installed`, `console_on_the_card` | The bundle installs from Downloads; the fake console shows the console game's home screen on the card |
| `first_run_downloads_the_models`, `setup_opens_after_the_download` | Started from the menu: the 134 MB download with progress, then the setup |
| `no_shortcut_dialog_during_setup` | KDE asks nothing while the setup is open (`fedora-03`) |
| `no_error_choosing_claude_without_a_key` | Picking Claude before the key shows no error |
| `key_saved_in_the_kde_keyring`, `claude_through_openrouter_saved` | The key, typed into the field and saved, is in the KDE keyring (`service=iwannaread`, `username=openrouter`); the setting says Claude through OpenRouter (`fedora-06`) |
| `shortcut_dialog_after_setup`, `no_mirror_over_the_dialog`, `shortcuts_bound` | After Start: KDE's dialog on a clear screen (`fedora-10`), Enter accepts it, and the shortcuts are bound |
| `setup_started_the_card_with_claude`, `name_box_from_the_glossary`, `mirror_of_the_card`, `dialogue_translated`, `no_error_badge`, `no_commentary_in_translations` | The card read with Claude: the glossary's name in the name box, the dialogue and menus translated, no error, no commentary (that file held the game's text and is not published) |
| `shortcut_opens_arrange`, `shortcut_closes_arrange` | Alt+Shift+A on the keyboard toggles Arrange through KDE's portal |
| `tray_item_on_the_panel` | The tray item is registered with Plasma's panel (the blue icon in the system tray from the first start on) |
| `phone_page_through_the_firewall`, `phone_page_is_ours` | The phone page, fetched from outside the VM through firewalld, answers |
| `second_start_*` | Quit and start again from the menu: no setup, translating at once with the key from the keyring, no fallback |

**The console test in the Flatpak** (`console.sh` with `IWR_APP=flatpak`, the synthetic VN scene): 11/11 (`fedora-console-vn-results.json`). Every line was read from the card, translated and drawn in the mirror 261–677 ms after it appeared, and shown on the phone page in headless Chromium.

**The firewall,** both ways (`fedora-firewall.txt`): the phone page answers in the FedoraWorkstation zone (HTTP 200), and gets no answer at all in "public".

## What Fedora KDE showed, and the fixes

All of these came from running it as a user would; none showed in the nested sessions.

1. **KDE's shortcut dialog opened under the setup.**
   - *What happened:* the app asked for its global shortcuts at start. KDE's "Global Shortcuts Requested" dialog came up beside the setup sheet, which covered its OK and Cancel buttons.
   - *Fix:* during a first start the shortcuts wait for the setup to end (`shell::start`).
2. **Then the mirror covered the dialog.**
   - *What happened:* the setup's end started translating, and with a console the mirror opened over the screen at the same moment as KDE's dialog.
   - *Fix:* translating now waits for the dialog's answer (registering returns when it is closed), at most 2 minutes.
3. **The setup offered "Local model" first.** That is the stored default, which needs a llama.cpp server the user would have to run. *Fix:* a first start offers "Built in", which works with nothing else installed (`SettingsForm::first_run`).
4. **Claude needed an Anthropic key, and the household key is OpenRouter's.**
   - *Fix:* "Claude" now takes either key. An `sk-or-` key is kept under `openrouter` and Claude runs through OpenRouter (`Provider::OpenRouter`; the hint says "Needs an Anthropic or OpenRouter key").
5. **"cannot switch translator: no API key for anthropic"** showed in red as soon as Claude was picked in the setup, and stayed over the translations.
   - *During the setup,* engine changes no longer try to switch anything; the setup's end reads the saved engine.
   - *Without its key,* the saved engine no longer stops the app from starting (a locked keyring would have done that). The built-in engine translates instead, under a notice: "Claude needs an API key: paste it in Settings, under Engine."
   - *When an engine starts,* the notice is cleared; an empty error message now clears the badge.
   - *In the sheet,* "No key saved yet: Claude starts translating once you save one."
6. **Claude answered English labels with requests.** "COLLECTION" came back as "I'm sorry, but I can't tell what you want translated… Please send the Japanese line…".
   - *Fix:* text with no kana or kanji is shown as read by every engine, without a request (`iwr_translate::has_japanese`, used by the pipeline and by OPUS-MT).
   - *Test:* `fake_capture.rs::a_block_without_japanese_is_shown_as_read`, real OCR, fails on the old code.
7. **Claude described a line instead of translating it.**
   - *What happened:* for a product tagline in 「」 brackets, Claude wrote "This is on-screen text, a product tagline. Translate it as…" on the first line and the translation on a later one, and only the first line is shown. The 「」 without a name looked like a malformed dialogue line.
   - *Fix:* the system prompt now says that 「」 with no name before them are quotation marks, that on-screen text (menus, buttons, titles, notices) is translated as such, and never to say what kind of text a line is.
   - *New live check:* `live_screen_text.rs`, 20 real screen texts. Before the fix the line failed in both rounds; after it, 60 of 60 answers were translations (the logs held the game's text and are not published).
   - *The VN lines are unaffected:* chrF2 on the 20 live lines was 55.3 before, and 55.0, 56.5 and 56.0 in three runs after (`fedora-live-vn-chrf.txt`).

Also found on the way:
- Fedora 44 KDE logs in with Plasma Login Manager, not SDDM.
- KDE's first-boot wizard (`plasma-setup`) runs until `/etc/plasma-setup-done` exists.
- Plasma 6.7 keeps secrets in `ksecretd`. After a password login the key was saved with no prompt at all.

## The user's GPU: a 12 GB NVIDIA card

**The risk.** The overlay is a transparent surface drawn with Vulkan. A Vulkan surface that can only present opaque paints all of it black, and the game with it.
- An NVIDIA forum report found the proprietary driver's Wayland WSI reporting `supportedCompositeAlpha` = OPAQUE only ([NVIDIA forums](https://forums.developer.nvidia.com/t/wayland-vulkan-ignores-vkcompositealphaflagskhr/202227)).
- The 570–590 release notes say nothing about it either way.
- The iced fork prefers the GPU that drives the screen, so on the real-card PC the overlay would use NVIDIA's Vulkan driver.

**The safeguard** (`crates/app/src/gpu.rs`):
- **When it runs:** before the overlay starts, on a machine where NVIDIA's driver is loaded (`/dev/nvidiactl`, also visible in the Flatpak).
- **What it does:** the app makes a Wayland surface that is never shown, and asks Vulkan which alpha modes it offers.
- **The decision:** with no transparent mode (premultiplied, postmultiplied or inherit), the overlay draws with OpenGL instead. EGL keeps the buffer's alpha, and wgpu asks for an 8-bit alpha config.
- **Overrides:** a `WGPU_BACKEND` the user set always wins.
- **Logging:** the decision is logged (`graphics gpu={…}`), and `iwannaread probe` reports it.

**What was tested** (on this machine's AMD GPU, and in the Fedora VM). The test-only `IWR_GPU_PROBE=pretend-opaque` treats the answer as opaque-only, which forces the fallback.
- **The probe** (`fedora-gpu-probe.txt`):
  - it asks Vulkan on nested KWin and in the Flatpak on Fedora; llvmpipe offers Opaque and PreMultiplied, so nothing changes;
  - with pretend-opaque it picks OpenGL;
  - on a machine without NVIDIA it does nothing.
- **The overlay e2e on nested KWin with the fallback:** 53/53, including `game_visible_through_overlay` (game luma 148). The bar is drawn over the visible game (`fedora-gpu-gl-kwin-01-overlay.png`).
- **The console test in the Flatpak on Fedora with the fallback:** 11/11, the mirror drawn with the desktop visible around it (`fedora-gpu-gl-console-vn-02-line.png`).
- **The decision itself:** unit-tested (`gpu::tests`).

**On a real NVIDIA desktop**, the probe gave `Opaque` and `PreMultiplied` with NVIDIA 580.173.02, so the overlay uses Vulkan there. Before the user plays:
- One command shows what the user's driver offers and what the overlay will use:

  ```sh
  flatpak run --command=iwannaread com.lightningstudiosoft.iwannaread probe
  ```

  `gpu.vulkan_alpha_modes` lists the driver's answer, and `gpu.overlay_backend` says `default` (Vulkan) or `gl`.
- Flatpak needs the GL extension that matches the user's NVIDIA driver (`org.freedesktop.Platform.GL.nvidia-<version>`, from Flathub); install and update fetch it. After a driver update from RPM Fusion: reboot, then update Flatpaks (Discover does both).
- If Flathub has not yet published that driver version, Flatpak should fall back to software rendering, which is slower but still works (expected from how Flatpak picks GL drivers, not tried). OCR runs on the CPU anyway.

## Evidence (`docs/verification/phase2/fedora/`)

| File | What it shows |
|---|---|
| `fedora-system.txt`, `fedora-facts.txt` | The desktop as tested: edition, versions, SELinux, the firewall zone, the Flatpak remotes before and after the install, the Secret Service, the login |
| `fedora-install-stock.txt`, `fedora-install-app.txt` | The first install on stock Fedora KDE (Flathub added from the bundle, runtime fetched, permissions), and the app's install in the final run |
| `fedora-01-menu.png` … `fedora-10-shortcuts-dialog-after-setup.png` | The first start: the menu, the model download, each setup step, KDE's dialog after the setup |
| `fedora-results.json`, `fedora-firewall.txt` | The 29 checks; the phone page through firewalld in both zones |
| `fedora-journal-first-start.txt`, `fedora-journal-second-start.txt` | The app's log in the user journal: tray, shortcuts after the setup, Claude through OpenRouter. No key is in it (checked) |
| `fedora-console-vn-*.png`, `fedora-console-vn-results.json`, `-lines.jsonl` | The console test in the Flatpak: a line in the mirror, the phone page, Settings with the card |
| `fedora-live-vn-chrf.txt` | The VN chrF of every prompt version (the live screen-text logs held the game's text and are not published) |
| `fedora-regressions.txt` | The pipeline e2e on nested COSMIC after these changes |
| `fedora-discover-01-dolphin.png` … `fedora-discover-06-launched-setup.png` | Installing by double-click: Dolphin, Discover's page for the bundle, the two password prompts, installed, launched into the setup |
| `fedora-gpu-probe.txt` | The overlay's graphics probe on nested KWin and in the Flatpak on Fedora, normal and with the fallback forced |
| `fedora-gpu-gl-kwin-overlay-results.json`, `fedora-gpu-gl-kwin-01-overlay.png` | The overlay e2e on nested KWin drawn with the OpenGL fallback: 53/53, the game visible through the overlay |
| `fedora-gpu-gl-console-vn-results.json`, `fedora-gpu-gl-console-vn-02-line.png` | The console test in the Flatpak on Fedora with the OpenGL fallback: 11/11 |

The screenshots of the mirror translating the console game (`fedora-11` to `fedora-13`) show the game's art, so they stay in `.cache/vm/fedora/out/final/`. They were looked at for this report:
- `fedora-11`: the menus and the dialogue translated, with nothing wrong in them;
- `fedora-12`: Arrange opened by the shortcut;
- `fedora-13`: the second start translating straight away.

## Limits

- **Graphics:** the VM has a virtio GPU with software rendering. The real-card PC has a 12 GB NVIDIA card (see below), which was not available here.
- **Autologin:** with autologin the keyring stays locked. The app then falls back to the built-in engine with the notice above; that path is unit-tested, not run in the VM.
- **Not run here:**
  - a real capture card;
  - the user's own Wi-Fi and phone.
- **Translation:** a katakana menu word once came out as a homophone of the English word printed beside it; a glossary entry would pin it.

## Reproduce

```sh
scripts/vm/fedora/run.sh image && scripts/vm/fedora/run.sh create && scripts/vm/fedora/run.sh start
scripts/vm/fedora/run.sh provision          # about 30 min; reboots
scripts/vm/fedora/run.sh login              # the password at Plasma Login Manager
nix develop .#flatpak -c scripts/packaging/flatpak.sh build && nix develop .#flatpak -c scripts/packaging/flatpak.sh bundle
nix develop -c scripts/vm/fedora/first-start.sh .cache/vm/fedora/out/final   # types the key from .env
chromium=$(nix build --inputs-from . nixpkgs#chromium --no-link --print-out-paths)/bin/chromium
scripts/vm/fedora/run.sh ssh "IWR_APP=flatpak IWR_CHROMIUM=$chromium bash /repo/scripts/vm/kde/console.sh /tmp/fedora-console-vn vn"
set -a; . ./.env; set +a
IWR_LIVE_ROUNDS=3 nix develop -c cargo test -p iwr-translate --test live_screen_text -- --ignored --nocapture
```
