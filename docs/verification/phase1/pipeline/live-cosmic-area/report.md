# Pipeline e2e: area (cosmic-live, engine opus-mt)

Load average: start `2.78 2.96 4.77 2/6065 133024`, end `2.76 2.94 4.73 8/6049 133848`. CPUs: `taskset -c 0-3`.

## Latency (fresh translations)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 5 | 13.0 | 25.0 | 25.0 |
| Capture: compositor present → frame in hand | (part of capture) | 13 | 2.0 | 7.1 | 7.1 |
| Change gate: compute per frame | (part of capture + gate) | 23 | 0.2 | 0.4 | 0.8 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 5 | 100.1 | 100.1 | 100.1 |
| OCR detection | 30–60 ms | 5 | 13.0 | 15.0 | 15.0 |
| OCR recognition, whole box |  | 5 | 11.8 | 14.4 | 14.4 |
| OCR recognition per line | 5–25 ms per line | 5 | 5.9 | 7.2 | 7.2 |
| OCR stage: gate settled → OCR done |  | 5 | 25.9 | 28.6 | 28.6 |
| Translation: OCR done → first token | time to first token | 5 | 1.2 | 1.2 | 1.2 |
| Present: first token → overlay presented |  | 5 | 1.8 | 2.2 | 2.2 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 5 | 138.7 | 153.3 | 153.3 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 5 | 141.3 | 156.6 | 156.6 |
| Gate settled → first words presented |  | 5 | 28.5 | 31.5 | 31.5 |
| Line shown → translation done |  | 5 | 212.5 | 250.1 | 250.1 |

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
