# A console, end to end (KDE Plasma VM)

The whole console path on a real desktop, with no real capture card:
1. `iwr-hdmi-sim` plays a fake console into the VM's v4l2loopback node `/dev/video20`.
2. `iwannaread run` reads the capture card chosen in Settings. It is started with no `--capture`; a private `config.toml` holds `[console] enabled = true, device = "/dev/video20"` and `[phone] enabled = true`.
3. The app shows the translated mirror on the Plasma screen and serves the phone view, which headless Chromium opens at phone size.

The console's lines advance one at a time. Each must be read from the card's frames, translated by OPUS-MT, and drawn in the mirror before the next.

The parts are reported on their own:
- the capture card source: [`capture-card.md`](capture-card.md);
- the mirror and its picker: [`external-source.md`](external-source.md);
- the phone view: [`phone-view.md`](phone-view.md).

## Result

Both scenes passed all 11 checks, in `docs/verification/phase2/console/console-{vn,rhythm}-results.json`. A twelfth, `mirror_fits_its_monitor`, came later from a real desktop.

| Scene | Lines | Read exactly (OCR = the line shown) | Line on the wire → translation drawn |
|---|---|---|---|
| VN (`scripts/e2e/pipeline-vn.txt`) | 4 | 4/4 | 640 ms (first line, models warming), then 345, 274, 295 ms |
| Rhythm (`scripts/e2e/pipeline-lyrics.txt`) | 4 | 4/4 | 733 ms (first), then 273, 332, 297 ms |

The time runs from the simulator's `line_shown`, when the frame's `write()` returned, to the overlay's `overlay_presented` for that generation. Both are `CLOCK_MONOTONIC` in the same VM.
- **What it covers:** capture at 15 fps (`CARD_MAX_FPS`), the change gate, whole-frame OCR at 1920×1080, OPUS-MT, and the redraw.
- **What it leaves out:** a real card's own USB and encoding delay.
- **Load:** the VM's load average stayed under 0.6 (recorded in the results).

The checks:
- **Source:** `settings_card_is_read` (the device saved in Settings is opened), `capture_is_external` (`source: external`, `excludes_overlays: true`).
- **Mirror:** `overlay_mirrors_the_1920x1080_frame`, `the_mirror_is_shown` (display `copy`), `mirror_inside_its_monitor`, `mirror_fits_its_monitor` (the frame's aspect fitted into 80% of the monitor, centred; the VM's 1280×800 hid a mirror sized for the wrong monitor).
- **Phone:** `phone_view_on_from_settings`, then later `phone_shows_the_latest_translation`, from Chromium's DOM.
- **Lines:** `every_line_read_from_the_card` (CER ≤ 5% against the simulator's log), `every_line_translated_in_the_mirror`, `every_line_presented`.
- **Health:** `app_still_running`.

## Screenshots

All are whole-screen captures of the VM's Plasma desktop (Spectacle); nothing private is on it.

| Image | What it shows |
|---|---|
| `console-vn-01-line.png` … `-04-line.png` | The mirror (80% of the monitor, the frame's 16:9) with each VN line translated in place in the dialogue box. The speaker's name, in its own colour, sits above the line. |
| `console-vn-settings.png` | The settings sheet over the mirror. GAME is set to "A console", and the capture card is "iwr HDMI sim (/dev/video20)", as listed from sysfs. |
| `console-vn-phone.png` | The phone view after the last line: the area's two blocks (the name and the line) with their originals, and a map of where they sit in the frame. |
| `console-rhythm-01-line.png` … `-04-line.png` | The rhythm screen mirrored with every block translated: the song title, "Score 1,284,500", "Combo 128", "Perfect!", and the lyric and next lyric, which advance one step per image. |
| `console-rhythm-phone.png` | The phone view of the same screen, with all six blocks. |

## What this run found and fixed

The first runs passed their checks, but the screenshots showed four faults. All four are fixed and covered by unit tests:

1. **A stale "Translating…" line on the phone.**
   - *Cause:* the pipeline read the first frame in subtitle mode before the overlay echoed the first area. That line was superseded and never finished.
   - *Fix:* the pipeline now reads the area it asked for from the first frame on (`capture.rs`, `place`).
2. **A shape read as text.** The moon in the VN scene was read as "_".
   - *Fix:* lines with no letter, digit, kana or kanji are dropped (`ocr.rs`, `has_text`).
3. **The speaker's name was hidden.** The line's room, the flat text box its translation may use, covered the name above it, and two rooms on one background overlapped.
   - *Fix:* rooms now meet halfway between blocks (`layout::keep_rooms_apart`).
   - Also, a room that runs into the frame's edge found no chip or box edge, which happens on a gradient, so on that side it stays at the text (`layout::flat_room`). Before, "Perfect!" filled the whole width.
4. **"Perfect!" was drawn as "Perfe / ct!".** The text fitter accepted a size at which a word only fits by being broken.
   - *Fix:* a size now fits only if every word stays whole; CJK runs may still break anywhere (`iwr_ui::area::fit_text`).

Points 3 and 4 change in-place drawing on PC games too. The Phase 1 area tests still pass on the final build: `area.sh` on sway 47/47, and `pipeline.sh cosmic … area` (real OCR in place over the rhythm game) 29/29.

## Known limits

- **Speaker names:** OPUS-MT, translating a speaker's name on its own, gets it wrong ("葵" → "all", "陽斗" → "Ayoshi"). Area mode translates blocks one by one. The LLM engines get the line as context; Sugoi and Claude were not run here.
- **Real hardware:** first run on a real desktop with a Switch and an MS2109 USB stick: the pause dialog read exactly and translated in the mirror. The card's own delay, unplugging and a phone over Wi-Fi are still untested.

## Replaying real screenshots

Before a capture card arrives, the real game can be tested from screenshots. On a Switch, press the Capture button, then use System Settings → Data Management → Manage Screenshots and Videos to send them to a phone or PC.
- `iwr-hdmi-sim --images DIR` plays a folder of PNG/JPEG screenshots as the console's picture, one per step, scaled to fit 1920×1080 and centred on black. A Switch screenshot is 1280×720, exactly 1.5×.
- `IWR_IMAGES=DIR console.sh OUT images` runs the whole path on them. With a `truth.tsv` beside the images (file name, a tab, one line the screen shows; one row per line), each expected line is scored by CER against the blocks OCR read (`truth_lines_read`: all ≤ 10%). The truth is transcribed by looking at each screenshot.
- **Keep real screenshots out of the repository.** They are the game's art: put them under `.cache/` (gitignored) and commit only text results (CER, translations).
- **The real game:** a commercial game's official screenshots through this path, with both engines, are in the real-game report, which is not published: it shows a commercial game.

**Checked on synthetic screenshots:** the first four VN screens, rendered at 1280×720 and replayed at 1080p with the test glossary, 13/13 checks.
- All eight expected lines (four names, four lines) were read at CER 0.
- Each was translated, with the speaker shown by the glossary's name ("Aoi", "Haruto").
- Evidence in `docs/verification/phase2/console/`: `console-images-results.json`, `-lines.jsonl`, `-truth.tsv`, and `console-images-03-line.png`, the mirror of the third screenshot.

## Reproduce

```sh
nix develop -c cargo build --release -p iwannaread -p iwr-hdmi-sim
cp target/release/{iwannaread,iwr-hdmi-sim} .cache/vm/kde/bin/
scripts/vm/kde/run.sh build && scripts/vm/kde/run.sh start && scripts/vm/kde/run.sh wait
chromium=$(nix build --inputs-from . nixpkgs#chromium --no-link --print-out-paths)/bin/chromium
for s in vn rhythm; do
  scripts/vm/kde/run.sh ssh "IWR_CHROMIUM=$chromium bash /repo/scripts/vm/kde/console.sh /tmp/console-$s $s"
  scripts/vm/kde/run.sh fetch /tmp/console-$s .cache/vm/kde/out/console-$s
done
```
