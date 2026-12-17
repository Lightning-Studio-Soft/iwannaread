# Pipeline e2e: area (cosmic, engine opus-mt)

Load average: start `72.67 68.39 55.39 74/12512 2534782`, end `89.09 74.02 58.28 71/12790 2541655`. CPUs: `taskset -c 0-3`.

## Latency (fresh translations)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 5 | 164.4 | 250.5 | 250.5 |
| Capture: compositor present → frame in hand | (part of capture) | 31 | 1.6 | 16.0 | 17.7 |
| Change gate: compute per frame | (part of capture + gate) | 82 | 0.0 | 52.1 | 107.4 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 5 | 100.2 | 102.9 | 102.9 |
| OCR detection | 30–60 ms | 5 | 60.2 | 80.0 | 80.0 |
| OCR recognition, whole box |  | 5 | 141.0 | 177.0 | 177.0 |
| OCR recognition per line | 5–25 ms per line | 5 | 50.8 | 70.5 | 70.5 |
| OCR stage: gate settled → OCR done |  | 5 | 289.8 | 360.1 | 360.1 |
| Translation: OCR done → first token | time to first token | 5 | 166.6 | 237.9 | 237.9 |
| Present: first token → overlay presented |  | 5 | 69.2 | 104.8 | 104.8 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 5 | 565.6 | 596.2 | 596.2 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 5 | 771.5 | 903.3 | 903.3 |
| Gate settled → first words presented |  | 5 | 506.9 | 612.0 | 612.0 |
| Line shown → translation done |  | 5 | 1170.2 | 2425.1 | 2425.1 |

## Checks

| Check | Result |
|---|---|
| each_lyric_read_once_into_blocks | pass |
| enough_measured_lyrics | pass |
| a_pipeline_overhead_p95_within_settle_plus_150ms | **FAIL** |
| b_first_words_presented_p95_within_budget | **FAIL** |
| known_lyrics_shown_at_once_from_memory | **FAIL** |
| in_place_blocks_drawn_inside_the_area | pass |
| ocr_of_screenshots_never_reads_the_original | pass |
| original_glyphs_all_covered_by_blocks | pass |
| detected_boxes_offered_to_the_picker | pass |
| area_frames_read | pass |
| no_ocr_result_contains_a_drawn_translation | pass |
| ocr_never_reads_english_words | pass |
| self_ocr_guard_never_needed | pass |
| capture_is_a_window_source_excluding_the_overlay | pass |
| no_pipeline_errors | pass |
| typed_keys_reach_the_game | pass |
| overlay_never_receives_a_key | pass |
