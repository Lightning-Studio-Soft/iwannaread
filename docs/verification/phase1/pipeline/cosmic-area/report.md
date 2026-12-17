# Pipeline e2e: area (cosmic, engine opus-mt)

Load average: start `3.94 6.71 4.55 2/5112 3437971`, end `3.39 6.27 4.48 3/5225 3439003`. CPUs: `taskset -c 0-3`.

## Latency (fresh translations)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 5 | 17.1 | 24.9 | 24.9 |
| Capture: compositor present → frame in hand | (part of capture) | 30 | 1.4 | 3.8 | 4.3 |
| Change gate: compute per frame | (part of capture + gate) | 46 | 0.1 | 0.2 | 0.2 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 5 | 100.1 | 100.1 | 100.1 |
| OCR detection | 30–60 ms | 5 | 7.2 | 9.9 | 9.9 |
| OCR recognition, whole box |  | 5 | 12.7 | 13.9 | 13.9 |
| OCR recognition per line | 5–25 ms per line | 5 | 6.4 | 7.0 | 7.0 |
| OCR stage: gate settled → OCR done |  | 5 | 20.9 | 23.2 | 23.2 |
| Translation: OCR done → first token | time to first token | 5 | 0.8 | 0.9 | 0.9 |
| Present: first token → overlay presented |  | 5 | 2.7 | 2.8 | 2.8 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 5 | 138.4 | 145.9 | 145.9 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 5 | 141.6 | 149.5 | 149.5 |
| Gate settled → first words presented |  | 5 | 24.3 | 26.6 | 26.6 |
| Line shown → translation done |  | 5 | 229.4 | 261.4 | 261.4 |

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
