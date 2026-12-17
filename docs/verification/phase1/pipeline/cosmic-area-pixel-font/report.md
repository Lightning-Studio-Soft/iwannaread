# Pipeline e2e: area (cosmic, engine opus-mt)

Load average: start `3.24 5.63 4.38 3/4843 3441896`, end `4.80 5.80 4.47 3/5010 3442867`. CPUs: `taskset -c 0-3`.

## Latency (fresh translations)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 5 | 26.1 | 35.3 | 35.3 |
| Capture: compositor present → frame in hand | (part of capture) | 30 | 1.3 | 3.8 | 4.7 |
| Change gate: compute per frame | (part of capture + gate) | 45 | 0.1 | 0.2 | 0.3 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 5 | 100.1 | 100.1 | 100.1 |
| OCR detection | 30–60 ms | 5 | 6.9 | 9.2 | 9.2 |
| OCR recognition, whole box |  | 5 | 13.9 | 25.1 | 25.1 |
| OCR recognition per line | 5–25 ms per line | 5 | 5.7 | 6.9 | 6.9 |
| OCR stage: gate settled → OCR done |  | 5 | 21.6 | 45.5 | 45.5 |
| Translation: OCR done → first token | time to first token | 5 | 0.8 | 12.5 | 12.5 |
| Present: first token → overlay presented |  | 5 | 3.4 | 4.4 | 4.4 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 5 | 157.0 | 165.3 | 165.3 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 5 | 170.5 | 172.7 | 172.7 |
| Gate settled → first words presented |  | 5 | 37.3 | 50.7 | 50.7 |
| Line shown → translation done |  | 5 | 274.0 | 417.6 | 417.6 |

## Checks

| Check | Result |
|---|---|
| each_lyric_read_once_into_blocks | pass |
| enough_measured_lyrics | pass |
| a_pipeline_overhead_p95_within_settle_plus_150ms | pass |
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
