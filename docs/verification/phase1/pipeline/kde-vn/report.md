# Pipeline e2e: vn (kde, engine opus-mt)

Load average: start `3.04 2.56 4.41 3/5396 3010207`, end `2.62 2.50 4.32 4/5457 3011845`. CPUs: `taskset -c 0-3`.

## Latency (fresh translations)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 10 | 5.4 | 5.9 | 5.9 |
| Capture: compositor present → frame in hand | (part of capture) | 61 | 144.5 | 546.2 | 673.4 |
| Change gate: compute per frame | (part of capture + gate) | 62 | 0.3 | 0.6 | 0.6 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 10 | 150.1 | 150.1 | 150.1 |
| OCR detection | 30–60 ms | 10 | 23.0 | 25.0 | 25.0 |
| OCR recognition, whole box |  | 10 | 18.3 | 23.8 | 23.8 |
| OCR recognition per line | 5–25 ms per line | 10 | 9.1 | 11.9 | 11.9 |
| OCR stage: gate settled → OCR done |  | 10 | 42.3 | 48.7 | 48.7 |
| Translation: OCR done → first token | time to first token | 10 | 12.8 | 13.5 | 13.5 |
| Present: first token → overlay presented |  | 10 | 3.3 | 20.0 | 20.0 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 10 | 196.9 | 204.2 | 204.2 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 10 | 216.8 | 235.5 | 235.5 |
| Gate settled → first words presented |  | 10 | 60.9 | 79.7 | 79.7 |
| Line shown → translation done |  | 10 | 299.9 | 355.0 | 355.0 |

## Latency (translation-memory hits)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 2 | 4.6 | 4.9 | 4.9 |
| Capture: compositor present → frame in hand | (part of capture) | 61 | 144.5 | 546.2 | 673.4 |
| Change gate: compute per frame | (part of capture + gate) | 62 | 0.3 | 0.6 | 0.6 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 2 | 150.1 | 150.1 | 150.1 |
| OCR detection | 30–60 ms | 2 | 17.3 | 18.5 | 18.5 |
| OCR recognition, whole box |  | 2 | 16.9 | 20.4 | 20.4 |
| OCR recognition per line | 5–25 ms per line | 2 | 8.4 | 10.2 | 10.2 |
| OCR stage: gate settled → OCR done |  | 2 | 34.4 | 39.0 | 39.0 |
| Translation: OCR done → first token | time to first token | 2 | 0.3 | 0.3 | 0.3 |
| Present: first token → overlay presented |  | 2 | 2.3 | 2.3 | 2.3 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 2 | 189.3 | 193.7 | 193.7 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 2 | 191.8 | 196.2 | 196.2 |
| Gate settled → first words presented |  | 2 | 36.9 | 41.6 | 41.6 |
| Line shown → translation done |  | 2 | 189.6 | 194.0 | 194.0 |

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
| 0 | 葵 | 雨がやっと止んだね。川沿いを歩いて帰ろうか？ | It's finally stopped raining. Shall we walk along the river? | 5097 | 5110 |  |
| 1 | 陽斗 | いいね。でも、その前に駅前の本屋に寄りたい。 | Nice, but I want to stop at the bookstore in front of the station before that. | 193 | 218 |  |
| 2 | 葵 | また漫画を買うの？もう棚に入らないでしょう。 | Are you buying comic books again? You won't be on the shelf again. | 204 | 219 |  |
| 3 | 陽斗 | 今日は参考書だよ。来週から試験なんだ。 | It's a reference book today. It's next week's exams. | 202 | 236 |  |
| 4 |  | 遠くで電車の音が聞こえた。 | I heard the train in the distance. | 187 | 202 |  |
| 5 | 葵 | ねえ、明日の朝も一緒に学校へ行かない？ | Hey, why don't you come to school with me tomorrow morning? | 200 | 215 |  |
| 6 | 陽斗 | もちろん。七時半に家の前で待ってるよ。 | Of course. I'll be waiting in front of the house at 7:30. | 199 | 217 |  |
| 7 | 美緒 | 二人とも、こんなところで何をしているの？ | What are you two doing here? | 202 | 224 |  |
| 8 | 葵 | 美緒ちゃん！驚かさないでよ。 | You're surprised, Miho! | 195 | 209 |  |
| 9 | 陽斗 | ちょうど帰るところだったんだ。 | I was just leaving. | 194 | 218 |  |
| 10 | 美緒 | じゃあ、私も途中まで一緒に行くね。 | Then I'll go with you on the way. | 197 | 213 |  |
| 11 | 葵 | 雨がやっと止んだね。川沿いを歩いて帰ろうか？ | It's finally stopped raining. Shall we walk along the river? | 194 | 196 | hit |
| 12 | 陽斗 | いいね。でも、その前に駅前の本屋に寄りたい。 | Nice, but I want to stop at the bookstore in front of the station before that. | 189 | 192 | hit |
| 13 | 葵 | また漫画を買うの？もう棚に入らないでしょう。 | Are you buying comic books again? You won't be on the shelf again. | 2890 | 2893 | hit |
