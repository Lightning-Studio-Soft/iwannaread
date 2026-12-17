# Pipeline e2e: area (cosmic, engine opus-mt)

Load average: start `59.01 69.30 78.70 31/10925 5117`, end `49.77 65.83 77.19 34/11040 7665`. CPUs: `taskset -c 0-3`.

## Latency (fresh translations)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 5 | 33.3 | 101.8 | 101.8 |
| Capture: compositor present → frame in hand | (part of capture) | 30 | 0.7 | 3.2 | 15.7 |
| Change gate: compute per frame | (part of capture + gate) | 51 | 3.0 | 7.0 | 8.6 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 5 | 100.1 | 100.1 | 100.1 |
| OCR detection | 30–60 ms | 5 | 14.8 | 49.5 | 49.5 |
| OCR recognition, whole box |  | 5 | 29.4 | 94.5 | 94.5 |
| OCR recognition per line | 5–25 ms per line | 5 | 13.2 | 31.5 | 31.5 |
| OCR stage: gate settled → OCR done |  | 5 | 66.0 | 178.0 | 178.0 |
| Translation: OCR done → first token | time to first token | 5 | 35.6 | 144.5 | 144.5 |
| Present: first token → overlay presented |  | 5 | 5.3 | 11.7 | 11.7 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 5 | 199.4 | 379.9 | 379.9 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 5 | 264.0 | 536.1 | 536.1 |
| Gate settled → first words presented |  | 5 | 130.6 | 334.2 | 334.2 |
| Line shown → translation done |  | 5 | 440.7 | 1064.8 | 1064.8 |

## Checks

| Check | Result |
|---|---|
| each_lyric_read_once_into_blocks | pass |
| enough_measured_lyrics | pass |
| a_pipeline_overhead_p95_within_settle_plus_150ms | **FAIL** |
| b_first_words_presented_p95_within_budget | pass |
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
