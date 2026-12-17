# Pipeline e2e: vn (cosmic, engine opus-mt)

Load average: start `2.64 2.38 4.48 2/5416 3008226`, end `3.08 2.54 4.43 2/5551 3009585`. CPUs: `taskset -c 0-3`.

## Latency (fresh translations)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 10 | 16.5 | 22.7 | 22.7 |
| Capture: compositor present → frame in hand | (part of capture) | 60 | 1.3 | 1.8 | 4.5 |
| Change gate: compute per frame | (part of capture + gate) | 74 | 0.2 | 0.3 | 0.4 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 10 | 150.1 | 150.1 | 150.1 |
| OCR detection | 30–60 ms | 10 | 17.8 | 18.8 | 18.8 |
| OCR recognition, whole box |  | 10 | 16.2 | 19.6 | 19.6 |
| OCR recognition per line | 5–25 ms per line | 10 | 8.1 | 9.8 | 9.8 |
| OCR stage: gate settled → OCR done |  | 10 | 33.7 | 38.2 | 38.2 |
| Translation: OCR done → first token | time to first token | 10 | 12.4 | 13.8 | 13.8 |
| Present: first token → overlay presented |  | 10 | 3.8 | 6.2 | 6.2 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 10 | 196.8 | 206.4 | 206.4 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 10 | 214.9 | 222.0 | 222.0 |
| Gate settled → first words presented |  | 10 | 51.4 | 55.0 | 55.0 |
| Line shown → translation done |  | 10 | 321.1 | 388.0 | 388.0 |

## Latency (translation-memory hits)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 2 | 10.1 | 16.9 | 16.9 |
| Capture: compositor present → frame in hand | (part of capture) | 60 | 1.3 | 1.8 | 4.5 |
| Change gate: compute per frame | (part of capture + gate) | 74 | 0.2 | 0.3 | 0.4 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 2 | 150.1 | 150.1 | 150.1 |
| OCR detection | 30–60 ms | 2 | 17.8 | 18.2 | 18.2 |
| OCR recognition, whole box |  | 2 | 18.2 | 20.1 | 20.1 |
| OCR recognition per line | 5–25 ms per line | 2 | 9.1 | 10.1 | 10.1 |
| OCR stage: gate settled → OCR done |  | 2 | 36.7 | 38.1 | 38.1 |
| Translation: OCR done → first token | time to first token | 2 | 0.2 | 0.3 | 0.3 |
| Present: first token → overlay presented |  | 2 | 3.9 | 4.8 | 4.8 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 2 | 198.2 | 203.7 | 203.7 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 2 | 202.3 | 208.7 | 208.7 |
| Gate settled → first words presented |  | 2 | 41.7 | 42.2 | 42.2 |
| Line shown → translation done |  | 2 | 198.4 | 203.9 | 203.9 |

## Checks

| Check | Result |
|---|---|
| every_line_read_once_and_translated_once | pass |
| one_translated_generation_per_line_shown | pass |
| speaker_names_read | pass |
| ocr_cer_below_2_percent | pass |
| enough_measured_lines | pass |
| a_pipeline_overhead_p95_within_settle_plus_150ms | pass |
| b_first_words_presented_p95_within_budget | pass |
| overlay_shows_each_lines_translation | pass |
| clicks_through_the_overlay_reach_the_game | pass |
| overlay_drawn_over_the_ocr_region_in_cover_steps | pass |
| no_ocr_result_contains_a_drawn_translation | pass |
| ocr_never_reads_english_words | pass |
| self_ocr_guard_never_needed | pass |
| capture_is_a_window_source_excluding_the_overlay | pass |
| no_pipeline_errors | pass |
| typed_keys_reach_the_game | pass |
| overlay_never_receives_a_key | pass |

## Lines

| n | speaker | read (OCR) | translation | shown→OCR | shown→presented | TM |
|---:|---|---|---|---:|---:|---|
| 0 | 葵 | 雨がやっと止んだね。川沿いを歩いて帰ろうか？ | It's finally stopped raining. Shall we walk along the river? | 2977 | 3373 |  |
| 1 | 陽斗 | いいね。でも、その前に駅前の本屋に寄りたい。 | Nice, but I want to stop at the bookstore in front of the station before that. | 198 | 215 |  |
| 2 | 葵 | また漫画を買うの？もう棚に入らないでしょう。 | Are you buying comic books again? You won't be on the shelf again. | 204 | 220 |  |
| 3 | 陽斗 | 今日は参考書だよ。来週から試験なんだ。 | It's a reference book today. It's next week's exams. | 206 | 222 |  |
| 4 |  | 遠くで電車の音が聞こえた。 | I heard the train in the distance. | 192 | 207 |  |
| 5 | 葵 | ねえ、明日の朝も一緒に学校へ行かない？ | Hey, why don't you come to school with me tomorrow morning? | 192 | 209 |  |
| 6 | 陽斗 | もちろん。七時半に家の前で待ってるよ。 | Of course. I'll be waiting in front of the house at 7:30. | 197 | 215 |  |
| 7 | 美緒 | 二人とも、こんなところで何をしているの？ | What are you two doing here? | 205 | 222 |  |
| 8 | 葵 | 美緒ちゃん！驚かさないでよ。 | You're surprised, Miho! | 196 | 213 |  |
| 9 | 陽斗 | ちょうど帰るところだったんだ。 | I was just leaving. | 191 | 209 |  |
| 10 | 美緒 | じゃあ、私も途中まで一緒に行くね。 | Then I'll go with you on the way. | 200 | 216 |  |
| 11 | 葵 | 雨がやっと止んだね。川沿いを歩いて帰ろうか？ | It's finally stopped raining. Shall we walk along the river? | 198 | 202 | hit |
| 12 | 陽斗 | いいね。でも、その前に駅前の本屋に寄りたい。 | Nice, but I want to stop at the bookstore in front of the station before that. | 204 | 209 | hit |
| 13 | 葵 | また漫画を買うの？もう棚に入らないでしょう。 | Are you buying comic books again? You won't be on the shelf again. | 3406 | 3411 | hit |
