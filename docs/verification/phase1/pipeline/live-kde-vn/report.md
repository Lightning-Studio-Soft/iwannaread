# Pipeline e2e: vn (kde-live, engine opus-mt)

Load average: start `0.12 0.23 0.13 1/513 4107`, end `0.88 0.44 0.21 3/515 5165`. CPUs: `taskset -c 0-3`.

## Latency (fresh translations)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 10 | 10.7 | 12.8 | 12.8 |
| Capture: compositor present → frame in hand | (part of capture) | 46 | 138.4 | 168.3 | 551.4 |
| Change gate: compute per frame | (part of capture + gate) | 61 | 0.2 | 0.4 | 0.5 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 10 | 150.2 | 150.4 | 150.4 |
| OCR detection | 30–60 ms | 10 | 25.9 | 41.1 | 41.1 |
| OCR recognition, whole box |  | 10 | 19.3 | 29.5 | 29.5 |
| OCR recognition per line | 5–25 ms per line | 10 | 9.6 | 14.7 | 14.7 |
| OCR stage: gate settled → OCR done |  | 10 | 46.0 | 71.1 | 71.1 |
| Translation: OCR done → first token | time to first token | 10 | 16.0 | 26.5 | 26.5 |
| Present: first token → overlay presented |  | 10 | 4.4 | 14.6 | 14.6 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 10 | 206.8 | 234.0 | 234.0 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 10 | 227.1 | 266.5 | 266.5 |
| Gate settled → first words presented |  | 10 | 67.2 | 103.6 | 103.6 |
| Line shown → translation done |  | 10 | 332.8 | 542.2 | 542.2 |

## Latency (translation-memory hits)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 2 | 10.4 | 11.0 | 11.0 |
| Capture: compositor present → frame in hand | (part of capture) | 46 | 138.4 | 168.3 | 551.4 |
| Change gate: compute per frame | (part of capture + gate) | 61 | 0.2 | 0.4 | 0.5 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 2 | 150.1 | 150.1 | 150.1 |
| OCR detection | 30–60 ms | 2 | 22.9 | 23.6 | 23.6 |
| OCR recognition, whole box |  | 2 | 21.4 | 22.0 | 22.0 |
| OCR recognition per line | 5–25 ms per line | 2 | 10.7 | 11.0 | 11.0 |
| OCR stage: gate settled → OCR done |  | 2 | 45.2 | 46.3 | 46.3 |
| Translation: OCR done → first token | time to first token | 2 | 1.1 | 1.4 | 1.4 |
| Present: first token → overlay presented |  | 2 | 7.6 | 13.6 | 13.6 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 2 | 206.3 | 206.9 | 206.9 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 2 | 215.6 | 221.3 | 221.3 |
| Gate settled → first words presented |  | 2 | 55.0 | 60.2 | 60.2 |
| Line shown → translation done |  | 2 | 207.7 | 208.0 | 208.0 |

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
| 0 | 葵 | 雨がやっと止んだね。川沿いを歩いて帰ろうか？ | It's finally stopped raining. Shall we walk along the river? | 6333 | 6374 |  |
| 1 | 陽斗 | いいね。でも、その前に駅前の本屋に寄りたい。 | Nice, but I want to stop at the bookstore in front of the station before that. | 234 | 266 |  |
| 2 | 葵 | また漫画を買うの？もう棚に入らないでしょう。 | Are you buying comic books again? You won't be on the shelf again. | 207 | 227 |  |
| 3 | 陽斗 | 今日は参考書だよ。来週から試験なんだ。 | It's a reference book today. It's next week's exams. | 205 | 224 |  |
| 4 |  | 遠くで電車の音が聞こえた。 | I heard the train in the distance. | 195 | 222 |  |
| 5 | 葵 | ねえ、明日の朝も一緒に学校へ行かない？ | Hey, why don't you come to school with me tomorrow morning? | 207 | 227 |  |
| 6 | 陽斗 | もちろん。七時半に家の前で待ってるよ。 | Of course. I'll be waiting in front of the house at 7:30. | 218 | 239 |  |
| 7 | 美緒 | 二人とも、こんなところで何をしているの？ | What are you two doing here? | 222 | 252 |  |
| 8 | 葵 | 美緒ちゃん！驚かさないでよ。 | You're surprised, Miho! | 204 | 222 |  |
| 9 | 陽斗 | ちょうど帰るところだったんだ。 | I was just leaving. | 203 | 229 |  |
| 10 | 美緒 | じゃあ、私も途中まで一緒に行くね。 | Then I'll go with you on the way. | 208 | 231 |  |
| 11 | 葵 | 雨がやっと止んだね。川沿いを歩いて帰ろうか？ | It's finally stopped raining. Shall we walk along the river? | 207 | 216 | hit |
| 12 | 陽斗 | いいね。でも、その前に駅前の本屋に寄りたい。 | Nice, but I want to stop at the bookstore in front of the station before that. | 206 | 221 | hit |
| 13 | 葵 | また漫画を買うの？もう棚に入らないでしょう。 | Are you buying comic books again? You won't be on the shelf again. | 2624 | 2642 | hit |
