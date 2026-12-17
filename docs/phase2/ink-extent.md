# A block grows over its own line, not over the artwork beside it

Report for the lane `iwr-ink-extent` (2026-12-04). Evidence: [`docs/verification/phase2/ink-extent/`](../verification/phase2/ink-extent/).

## The fault

A screenshot of a console game's title menu, translated in place: the first title button's translation sat far to the right of its button while the dark cover was over the Japanese label. The menu's buttons are stylised English words with a small Japanese label each. OCR's boxes were right (the English word x 68–248, missing its first letter; the Japanese label x 97–201); the block sent to the overlay was not: x 0, y 158, w 787, h 57, so the translation was centred in a rect 787 px wide.

Cause: `layout::ink_extent` (the whole-line growth added in overlay-polish session 2, called from `ocr.rs` `blocks()`) walks columns outward while they hold ink, pixels near the text colour, across gaps up to 1.2 line heights. White and grey, this menu's text colours, are all over the character art next to the buttons, so the walk crossed the art to x 787. Block 2 `コレクション` grew to x 0..275 the same way.

## The fix (`crates/pipeline/src/layout.rs`)

Growth now stays on the line's own background, in two guards (documented on `ink_extent`):

1. **Fill.** A column continues the line only if a window around it (half a line height to each side, across the line's rows) is at least `INK_FILL_SHARE` = 25% fill pixels. A fill pixel is nearer the fill than the text colour and within 15% of the fill-to-text distance of the fill (at least 40 in summed channels; the ink's own tolerance is 30%). A window and not the column: a glyph's upright stroke fills its column's rows with ink, but beside it is the plate. Artwork has no such background and ends the walk; a window straddling the plate's edge passes only about 6 px past it.
2. **Reach.** No side grows past the larger of `INK_REACH_LINES` = 6 line heights and `INK_REACH_WIDTH` = 0.75 of the box's width, beyond the box. The pixel-font lyric's unread tail was 134 px past a 160 px box at 24 px line height (5.6 lines, 84% of the box), so 6 lines is the least round value that covers it; a tail longer than that is not recovered.

Measures considered and not used: the fill share of the column alone (a stroke column's rows are all ink, so it would cut the lyric's tail); a count of two ink pixels per column (the plate's white outline and the starfield margin would still pass it, and it moves the lyric's last column).

## Tests

- `layout::tests::a_block_does_not_grow_over_artwork_beside_its_plate`: a dark plate x 20..290 with glyphs to x 280 (the box x 40..200, so 80 px unread), then glyph-like light strokes on a magenta picture x 300..560 with no fill, 20 px from the plate (under one gap). The block must stop at x 270..290. With the fill guard off (`INK_FILL_SHARE` = 0) it fails: the walk crosses the picture to the cap, x 323 (before this lane there was no cap). It also checks the cap on both sides (the same strokes over a plate that does continue: the right stops at 120 px past the box, the left too).
- Unchanged and passing: `a_room_covers_the_unread_end_of_a_line` (lyric tail, right edge 329) and `a_block_is_never_shorter_than_its_glyphs` (hint block, rule, no text colour).

## The menu frame, before and after

`replay` of the frame (not committed: the game's art; rects only, with the game's text replaced by labels, [`menu-rects.json`](../verification/phase2/ink-extent/menu-rects.json)), `--translator opus-mt`:

| Block | Before (x, w) | After (x, w) |
|---|---|---|
| Title button 1 (y 158, h 57) | 0, 787 | 0, 267 |
| A menu item | 0, 275 | 1.7, 272.6 |
| Title button 2 | 12.8, 220 | 12.8, 202 |
| A menu description line | 9.7, 259.6 | 9.7, 208.6 |
| A character's name plate | 339, 532 | 339, 221 |
| the other blocks | unchanged | unchanged |

The title button 1 block now ends at x 267, the button's right edge (about 270). **Not as tight as hoped on the left:** it starts at x 0, not about 40 (the first letter, which OCR missed). The button's left side is a black margin with starfield dots, which is fill-coloured with light dots, and the button's own white outline is a slanted line the rule check does not see; the walk crosses both within one gap. The block is then 17 px wider on the left than the button, over black, so the translation sits about 8 px left of the button's centre. Closing it needs the plate's outline as a stop (a slanted rule), not done here.

The footer hint line (762 px) is one OCR box that wide and is unchanged: its fill is the whole black bar.

## Regression

On nested sway (displays 305, 306) and nested cosmic (309), debug build, machine load 40 to 60 (`/proc/loadavg` in each score file):

| Run | Result |
|---|---|
| `minigames.sh rhythm-area 305` | pass, [score](../verification/phase2/ink-extent/rhythm-area-score.json), [shot](../verification/phase2/ink-extent/rhythm-area-02-play-35s.png): 40/40 lines read, blocks on text 117/117 |
| `minigames.sh novel-area 306` | pass, [score](../verification/phase2/ink-extent/novel-area-score.json), [shot](../verification/phase2/ink-extent/novel-area-02-line-6.png): 12/12 lines, blocks on text 28/28 |
| pixel-font control (`IWR_E2E_PROFILE=debug IWR_PIXEL_FONT=1 pipeline.sh cosmic 309 … area`) | `original_glyphs_all_covered_by_blocks` and `ocr_of_screenshots_never_reads_the_original` pass ([lyric 3](../verification/phase2/ink-extent/pixelfont-07-lyric-03.png): "I don't want to wait for tomorrow." over the whole line, no ていられない left; [report](../verification/phase2/ink-extent/pixelfont-report.md), [results](../verification/phase2/ink-extent/pixelfont-results.json)). Two checks fail, both as before this lane: `a_pipeline_overhead_p95…` (debug build at load 57) and `known_lyrics_shown_at_once_from_memory` (pixel-font OCR varies) |

Looked at: the three screenshots committed (blocks over the lyric and next lyric; the dialogue line in its box; lyric 3), and the menu frame (to find why the left edge reaches x 0).

## Limits

- The fill guard needs a line on a plate or a flat colour. Text straight on artwork (a caption over a picture) has no fill to compare with: `ink_extent` takes the sampled fill, the median of the block's pixels, so a window of artwork around the caption may count as fill when the picture is dark and even; the reach cap is the only guard there.
- The reach cap bounds a missed tail at about 6 line heights.
