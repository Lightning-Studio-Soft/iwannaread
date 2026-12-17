# Pipeline e2e: area (kde, engine opus-mt)

Load average: start `3.19 6.09 4.45 1/5039 3439422`, end `2.95 5.84 4.40 3/5082 3440808`. CPUs: `taskset -c 0-3`.

## Latency (fresh translations)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 5 | 5.0 | 5.5 | 5.5 |
| Capture: compositor present → frame in hand | (part of capture) | 31 | 133.5 | 627.3 | 656.6 |
| Change gate: compute per frame | (part of capture + gate) | 38 | 0.1 | 0.3 | 0.6 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 5 | 100.1 | 100.1 | 100.1 |
| OCR detection | 30–60 ms | 5 | 7.6 | 8.5 | 8.5 |
| OCR recognition, whole box |  | 5 | 11.6 | 19.4 | 19.4 |
| OCR recognition per line | 5–25 ms per line | 5 | 5.8 | 9.7 | 9.7 |
| OCR stage: gate settled → OCR done |  | 5 | 19.8 | 27.5 | 27.5 |
| Translation: OCR done → first token | time to first token | 5 | 0.8 | 0.9 | 0.9 |
| Present: first token → overlay presented |  | 5 | 1.6 | 2.2 | 2.2 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 5 | 124.5 | 133.1 | 133.1 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 5 | 127.0 | 135.4 | 135.4 |
| Gate settled → first words presented |  | 5 | 22.2 | 30.6 | 30.6 |
| Line shown → translation done |  | 5 | 200.5 | 237.3 | 237.3 |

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
