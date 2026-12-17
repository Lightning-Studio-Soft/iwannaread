# Pipeline e2e: vn (cosmic-live, engine opus-mt)

Load average: start `1.41 2.81 4.83 4/6067 131376`, end `1.87 2.80 4.76 4/6094 132858`. CPUs: `taskset -c 0-3`.

## Latency (fresh translations)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 10 | 15.1 | 25.8 | 25.8 |
| Capture: compositor present → frame in hand | (part of capture) | 21 | 1.9 | 7.4 | 11.3 |
| Change gate: compute per frame | (part of capture + gate) | 38 | 0.4 | 0.6 | 0.8 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 10 | 150.1 | 150.2 | 150.2 |
| OCR detection | 30–60 ms | 10 | 39.8 | 46.8 | 46.8 |
| OCR recognition, whole box |  | 10 | 15.6 | 21.6 | 21.6 |
| OCR recognition per line | 5–25 ms per line | 10 | 7.8 | 10.8 | 10.8 |
| OCR stage: gate settled → OCR done |  | 10 | 57.8 | 89.0 | 89.0 |
| Translation: OCR done → first token | time to first token | 10 | 11.7 | 12.8 | 12.8 |
| Present: first token → overlay presented |  | 10 | 3.8 | 10.6 | 10.6 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 10 | 220.9 | 265.1 | 265.1 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 10 | 238.4 | 287.6 | 287.6 |
| Gate settled → first words presented |  | 10 | 73.3 | 111.6 | 111.6 |
| Line shown → translation done |  | 10 | 323.1 | 420.4 | 420.4 |

## Latency (translation-memory hits)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 2 | 6.2 | 12.4 | 12.4 |
| Capture: compositor present → frame in hand | (part of capture) | 21 | 1.9 | 7.4 | 11.3 |
| Change gate: compute per frame | (part of capture + gate) | 38 | 0.4 | 0.6 | 0.8 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 2 | 150.1 | 150.1 | 150.1 |
| OCR detection | 30–60 ms | 2 | 39.1 | 40.9 | 40.9 |
| OCR recognition, whole box |  | 2 | 18.8 | 20.6 | 20.6 |
| OCR recognition per line | 5–25 ms per line | 2 | 9.4 | 10.3 | 10.3 |
| OCR stage: gate settled → OCR done |  | 2 | 59.9 | 60.0 | 60.0 |
| Translation: OCR done → first token | time to first token | 2 | 0.2 | 0.3 | 0.3 |
| Present: first token → overlay presented |  | 2 | 1.1 | 1.2 | 1.2 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 2 | 216.1 | 222.5 | 222.5 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 2 | 217.6 | 223.8 | 223.8 |
| Gate settled → first words presented |  | 2 | 61.3 | 61.4 | 61.4 |
| Line shown → translation done |  | 2 | 216.4 | 222.7 | 222.7 |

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
| no_click_reached_the_overlay | pass |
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
| 0 | 葵 | 雨がやっと止んだね。川沿いを歩いて帰ろうか？ | It's finally stopped raining. Shall we walk along the river? | 2760 | 2898 |  |
| 1 | 陽斗 | いいね。でも、その前に駅前の本屋に寄りたい。 | Nice, but I want to stop at the bookstore in front of the station before that. | 265 | 288 |  |
| 2 | 葵 | また漫画を買うの？もう棚に入らないでしょう。 | Are you buying comic books again? You won't be on the shelf again. | 238 | 253 |  |
| 3 | 陽斗 | 今日は参考書だよ。来週から試験なんだ。 | It's a reference book today. It's next week's exams. | 223 | 238 |  |
| 4 |  | 遠くで電車の音が聞こえた。 | I heard the train in the distance. | 213 | 234 |  |
| 5 | 葵 | ねえ、明日の朝も一緒に学校へ行かない？ | Hey, why don't you come to school with me tomorrow morning? | 219 | 236 |  |
| 6 | 陽斗 | もちろん。七時半に家の前で待ってるよ。 | Of course. I'll be waiting in front of the house at 7:30. | 231 | 245 |  |
| 7 | 美緒 | 二人とも、こんなところで何をしているの？ | What are you two doing here? | 221 | 240 |  |
| 8 | 葵 | 美緒ちゃん！驚かさないでよ。 | You're surprised, Miho! | 214 | 235 |  |
| 9 | 陽斗 | ちょうど帰るところだったんだ。 | I was just leaving. | 214 | 226 |  |
| 10 | 美緒 | じゃあ、私も途中まで一緒に行くね。 | Then I'll go with you on the way. | 224 | 246 |  |
| 11 | 葵 | 雨がやっと止んだね。川沿いを歩いて帰ろうか？ | It's finally stopped raining. Shall we walk along the river? | 216 | 218 | hit |
| 12 | 陽斗 | いいね。でも、その前に駅前の本屋に寄りたい。 | Nice, but I want to stop at the bookstore in front of the station before that. | 222 | 224 | hit |
| 13 | 葵 | また漫画を買うの？もう棚に入らないでしょう。 | Are you buying comic books again? You won't be on the shelf again. | 2433 | 2451 | hit |
