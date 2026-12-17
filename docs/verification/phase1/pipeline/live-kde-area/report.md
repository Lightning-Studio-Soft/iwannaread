# Pipeline e2e: area (kde-live, engine opus-mt)

Load average: start `0.88 0.44 0.21 1/515 5207`, end `0.78 0.46 0.22 3/523 5948`. CPUs: `taskset -c 0-3`.

## Latency (fresh translations)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 5 | 11.0 | 13.3 | 13.3 |
| Capture: compositor present → frame in hand | (part of capture) | 22 | 130.5 | 163.7 | 603.5 |
| Change gate: compute per frame | (part of capture + gate) | 32 | 0.1 | 0.3 | 0.4 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 5 | 100.3 | 100.4 | 100.4 |
| OCR detection | 30–60 ms | 5 | 12.2 | 14.3 | 14.3 |
| OCR recognition, whole box |  | 5 | 16.5 | 18.9 | 18.9 |
| OCR recognition per line | 5–25 ms per line | 5 | 8.3 | 9.5 | 9.5 |
| OCR stage: gate settled → OCR done |  | 5 | 32.6 | 32.8 | 32.8 |
| Translation: OCR done → first token | time to first token | 5 | 1.8 | 2.0 | 2.0 |
| Present: first token → overlay presented |  | 5 | 16.9 | 19.5 | 19.5 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 5 | 142.5 | 146.2 | 146.2 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 5 | 158.5 | 163.8 | 163.8 |
| Gate settled → first words presented |  | 5 | 48.8 | 52.5 | 52.5 |
| Line shown → translation done |  | 5 | 234.6 | 277.7 | 277.7 |

## Checks

| Check | Result |
|---|---|
| each_lyric_read_once_into_blocks | pass |
| enough_measured_lyrics | pass |
| a_pipeline_overhead_p95_within_settle_plus_150ms | pass |
| b_first_words_presented_p95_within_budget | pass |
| known_lyrics_shown_at_once_from_memory | pass |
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
