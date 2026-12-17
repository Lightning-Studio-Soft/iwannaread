# External-source mode (consoles through a capture card)

When the picture comes from outside the PC (a Switch through a capture card), nothing on this screen sits under the text, so the overlay cannot draw over it. External-source mode turns the overlay into a translated **mirror** of the console's picture on the PC monitor.

## What the mode does

`Command::External { width, height }` (`iwannaread ctl external W H`, `ctl external off`) tells the overlay the frame size.

- Areas and blocks are in frame pixels, not screen coordinates.
- "In place" becomes the mirror: the area's picture, with the translated blocks drawn over it, in a panel sized by `placement::mirror_panel_rect`. The panel fits the frame's aspect into the monitor inset by 10% on each side, so 80% of its width and height.
- The overlay ignores game-window rects (`game_rect_ignored_external` in the log).
- The picker works on the mirror:
  - opening the picker shows the whole frame in the mirror;
  - the detector's boxes are mapped onto the mirror's picture;
  - the selection is mapped back to frame pixels.
- Frames from an external source are always the whole picture. Changing the area keeps the last frame and crops it, so the mirror never goes blank between picks.
- `ctl external off` returns to the subtitle bar.

## Evidence

`scripts/e2e/area.sh` section 11 runs these checks on headless sway, 14 of 14 passing, in `docs/verification/phase2/external/external-checks.json`. Five of them are phone-view checks: the phone page, served by the overlay itself, opened in headless Chromium.

```sh
nix develop -c scripts/e2e/area.sh sway 124 <out>
```

The "console frame" in this test is a still of the stimulus game (`external-00-frame.png`, cropped from the game-only screenshot), sent with `ctl frame`. The stimulus window stays on screen behind the mirror, so each screenshot shows the picture twice: full size behind, and at 0.8 scale inside the mirror. With a real capture card, the PC desktop would be behind the mirror instead.

| Image | What it shows |
|---|---|
| [external-00-frame.png](../verification/phase2/external/external-00-frame.png) | The 1280×800 frame fed to the overlay. |
| [external-01-mirror.png](../verification/phase2/external/external-01-mirror.png) | `area 0 0 1280 800 in-place` in external mode. It gives the mirror: the frame at 0.8 scale, inset by 128,80, with the two lyric lines translated in place in the mirror ("Shoot through the night with bullets of words", "Grab the mic and we are free"). The checks `external_in_place_is_the_mirror`, `mirror_fits_its_monitor` and `mirror_blocks_inside_the_mirror` assert the same geometry from `ctl status`. |
| [external-02-picking-on-the-mirror.png](../verification/phase2/external/external-02-picking-on-the-mirror.png) | `ctl select` in external mode. The bare mirror is drawn under the picker's dim. The two detector boxes, given in frame pixels, sit exactly on the mirror's two lyric lines, and the first is highlighted under the pointer. |
| [external-03-mirror-of-the-picked-line.png](../verification/phase2/external/external-03-mirror-of-the-picked-line.png) | After a click on the first line and "Translate here", the area becomes that line in frame pixels: 153.6,592 972.8×72, equal to the block's rect (`mirror_pick_sets_the_frame_area`). The mirror shows that line, cropped from the kept frame. It has no translation, because no pipeline runs in this test. |

| [external-04-phone-view.png](../verification/phase2/external/external-04-phone-view.png) | The phone view during the same mirror, as a phone sees it: headless Chromium at 390×844 opened the link from `ctl status` (`phone_url`). It shows "Live", the two blocks where they sit in the frame, and their translations. The checks: the server listens on 127.0.0.1 only (`IWR_PHONE_BIND`); the page is 403 without its token and 200 with it; the rendered DOM holds both translations; after `ctl setting phone off` the link no longer connects. |

`external-overlay-events.jsonl` is the overlay's own log for the section:
- `phone` on (the address only; logs never carry the token);
- `external`, `game_rect_ignored_external` and `picker_on_mirror`;
- `pick_done`, with the area in frame pixels;
- `external` off, then `phone` off.

## Choosing the console in Settings

The settings sheet's first group, GAME, offers "A game on this PC" or "A console". For a console it lists the capture devices and keeps the chosen one in `config.toml` (`[console] enabled, device`).
- Choosing a card restarts the pipeline on that card, without restarting the app (`run.rs`, `forward_events`), and choosing the PC again goes back to the window.
- `iwannaread run` with no `--capture` reads the console saved in Settings.
- The sheet's goldens (`crates/app/tests/golden/sheet-*.png`) show the console chosen and a card picked.

The phone group, PHONE, has the toggle, the QR code and the link. Its code decodes back to the link (checked with `zbarimg` on the rendered sheet).

## Not yet covered here

- A real frame source here: this test sends frames with `ctl frame`. The capture card itself, end to end, is in [`console.md`](console.md).
- A real capture card. Testing so far uses v4l2loopback in the KDE VM.
