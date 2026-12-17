# The subtitle bar and the Settings sheet: no overlap

Lane `lane/sheet-overlap`, 2026-12-05. Rule: agent-notes/app.md "The settings sheet". Evidence: `docs/verification/phase2/sheet-overlap/`.

## What was seen

Two shots from the Local AI work showed the bar and the open sheet overlapping, in opposite orders:

- `docs/verification/phase2/local-ai/packaged-nix/packaged-01-sheet-run-by-iwannaread.png`: the bar (with a red notice) is drawn above the sheet and hides the left of the "How it runs" row.
- `docs/verification/phase2/local-ai/picks/list-01-recommended-list.png`: the bar is under the sheet and cut off mid-word ("...in the har").

## Cause

The bar's surface and the sheet's surface are both `overlay`-layer layer-shell surfaces (`OverlaySurfaceSpec::translator_overlay` and `::settings_sheet` both set `Layer::Overlay`; docs/surface-api.md). The protocol leaves the order of surfaces within one layer to the compositor, and sway and KWin stack them by when they were mapped: the one made later is on top. So which is on top depends on which surface was made last, and the app makes the bar's surface again whenever it needs a new one (a hand-off to another monitor, a surface the compositor closed, a first start where Settings opens before the bar's surface exists). The notice is not the cause: it is drawn inside the bar's surface.

Evidence:

- The two shots' own overlay logs. `packaged-overlay.jsonl`: `settings_open` (line 2) comes before the bar's `surface_requested` (line 5), so the bar is above. `picks/list-overlay.jsonl`: the bar's `surface_requested` (line 3) comes before `settings_open` (line 4), so the sheet is above.
- Reproduced on demand (sway, two monitors, `scripts/e2e/sheet-overlap.sh`, case `reorder`): with the sheet open, the bar is moved to the other monitor and back, which makes its surface after the sheet's. The old build then draws the bar over the sheet (`before-sway-1280x800/before-sway-1280x800-13-reorder-bar-surface-made-after-the-sheet.png`: the bar covers the theme grid) and the pixel probe fails (10,617 of 416,000 sheet pixels change when the bar is hidden: `...-probe.txt`; the log lines are in `...-reorder-events.txt`). Where the bar's surface is the older one (the cases `auto`, `manual`, `manual-right`) the sheet is above and the bar is cut off under it (`before-sway-1280x800-02-auto-sheet-open.png`, `before-kwin-1280x800-06-manual-sheet-open.png`), the probe passes (0 pixels) but the geometry check fails.
- Size is what makes it show: the bar wraps at 70% of the monitor and the sheet is 520 px wide, so on 1920 px a long line reaches under the sheet (`before-kwin-1920x1080`, `before-sway-1920x1080`), on 1280 px a bar in the middle does.

## Behaviour chosen

Nothing of the bar's surface may be on the sheet, whichever surface is on top; the stacking is left alone.

- Not "the sheet always above": layer-shell has no order inside a layer, so it would mean re-creating a surface to change the order, and the bar would still be cut off under it, unreadable. Not "put the bar on a lower layer": it has to stay above a fullscreen game.
- While Settings is open on the bar's monitor, the bar and the translated copy are narrowed and moved to the part of the monitor beside the sheet (`Overlay::keep_clear_of_sheet`; the automatic placement and the bar's wrap width use that part, `usable_in`). Its text stays whole and readable, and the notice with it.
- The bar's surface takes input only beside the sheet: its input rects are cut to it (`cut_by_sheet`), Arrange's whole-surface region and the blur region too. Clicks on the sheet are always the sheet's.
- `view` clips everything the bar's surface draws to the part beside the sheet (`beside_sheet`), so in-place text, outlines and the Arrange chrome cannot reach the sheet either.
- Closing the sheet puts the bar back where it was, unless the user moved it meanwhile (`sheet_saved`); the placement is not saved to the game's profile while the sheet holds it aside.
- Unchanged: the bar's surface is still click-through except its grip (the check below), the sheet still takes the keyboard only on demand, and nothing here touches focus.

## Checks

`scripts/e2e/sheet-overlap.sh <sway|kwin> <display> <out> [WxH]` (needs `iwr-stimulus`, `iwr-wl-input`; `IWR_SWAY_OUTPUTS=2` for `reorder`; `IWR_APP_BIN` runs another build). It runs the overlay alone over a fullscreen fake game with a 240-character line and the Local AI notice showing, and for each case (`auto`: where the bar places itself; `manual`: a wide bar dragged to the left half so the sheet opens on the right; `manual-right`: to the right half so it opens on the left; `reorder` on sway):

1. geometry: the bar's rect (`ctl status` `panel`) and every input rect of its surface are clear of `settings_rect`;
2. pixels: the sheet's pixels in a screenshot with the bar showing equal those with the bar hidden (a crop of the two, at most 1/2000 of the pixels differ);
3. the bar is back (x and width within 3 px) after the sheet is closed with its own close button.

Results (`*-run.txt`, `results.json` in each folder); "before" is the build at `a71b2880`, "after" this branch:

| Run | Before | After |
|---|---|---|
| sway 1280x800 (+ second monitor) | 24 pass, 5 fail (geometry in all four cases, the probe in `reorder`) | 29 pass, 0 fail |
| sway 1920x1080 (+ second monitor) | 25 pass, 4 fail | 29 pass, 0 fail |
| KWin 1280x800 | 22 pass, 3 fail (geometry) | 25 pass, 0 fail |
| KWin 1920x1080 | 23 pass, 2 fail | 25 pass, 0 fail |

Screenshots looked at (all of them with the Read tool):

- `before-sway-1280x800-02-auto-sheet-open.png`: the bar on the 1920 monitor, the sheet over its right part, "...they reached th", "...carried a l" cut off.
- `before-sway-1280x800-13-reorder-...png`: the bar drawn over the sheet's theme grid.
- `before-kwin-1280x800-06-manual-sheet-open.png`: the bar under the sheet, every line cut off at the sheet's edge.
- `after-sway-1280x800-02-auto-sheet-open.png`, `-10-manual-right-sheet-open.png`, `-13-reorder-...png`, `after-kwin-1280x800-06-manual-sheet-open.png`, `after-kwin-1920x1080-02-auto-sheet-open.png`: the bar narrower, with every word and the notice whole, ending where the sheet starts. (The white band under the left monitor in the sway shots is the empty part of the two-monitor screenshot.)

The other shots in the folders (`-sheet-open-bar-hidden`, `-sheet-closed`) are the probe's second image and the restore check; I did not look at each one: the probe and the restore are asserted by number.

The existing overlay e2e still passes on both compositors with this build: `scripts/e2e/overlay.sh sway 328` and `kwin 330`, 56 checks each, none failed (`regression-overlay-sh-sway.txt`, `regression-overlay-sh-kwin.txt`). It covers the bar's click-through, that clicks and keys reach the game, Arrange, and the settings window opening.

## Not covered

- KWin's `reorder` (the bar's surface made after the sheet's): nested KWin has one monitor here, so the hand-off round trip can't be made. On KWin the bar was always the older surface in these runs; the fix does not depend on the order.
- A bar that overlaps the sheet while the sheet is on another monitor is left alone (the strip only applies on the bar's monitor).
- Dragging the bar while the sheet is open: its drop is kept clear at the drop (`keep_visible`); during the drag the clip hides the part under the sheet.
