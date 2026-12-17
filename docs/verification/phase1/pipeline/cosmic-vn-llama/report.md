# Pipeline e2e: vn (cosmic, engine sugoi-14b-ultra-q4km+fallback:opus-mt)

Load average: start `4.84 3.26 4.41 2/5509 3022355`, end `4.80 3.56 4.46 2/5634 3024527`. CPUs: `taskset -c 0-3`.

## Latency (fresh translations)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 10 | 9.2 | 16.9 | 16.9 |
| Capture: compositor present → frame in hand | (part of capture) | 60 | 1.2 | 1.7 | 5.2 |
| Change gate: compute per frame | (part of capture + gate) | 85 | 0.2 | 0.2 | 0.3 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 10 | 150.1 | 150.1 | 150.1 |
| OCR detection | 30–60 ms | 10 | 18.3 | 19.7 | 19.7 |
| OCR recognition, whole box |  | 10 | 15.0 | 21.2 | 21.2 |
| OCR recognition per line | 5–25 ms per line | 10 | 7.5 | 10.6 | 10.6 |
| OCR stage: gate settled → OCR done |  | 10 | 33.6 | 41.0 | 41.0 |
| Translation: OCR done → first token | time to first token | 10 | 182.2 | 269.7 | 269.7 |
| Present: first token → overlay presented |  | 10 | 2.9 | 3.7 | 3.7 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 10 | 193.2 | 208.0 | 208.0 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 10 | 388.6 | 466.3 | 466.3 |
| Gate settled → first words presented |  | 10 | 222.6 | 305.4 | 305.4 |
| Line shown → translation done |  | 10 | 808.5 | 1121.2 | 1121.2 |

## Latency (translation-memory hits)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 2 | 10.0 | 17.2 | 17.2 |
| Capture: compositor present → frame in hand | (part of capture) | 60 | 1.2 | 1.7 | 5.2 |
| Change gate: compute per frame | (part of capture + gate) | 85 | 0.2 | 0.2 | 0.3 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 2 | 150.1 | 150.1 | 150.1 |
| OCR detection | 30–60 ms | 2 | 18.7 | 18.8 | 18.8 |
| OCR recognition, whole box |  | 2 | 17.7 | 20.8 | 20.8 |
| OCR recognition per line | 5–25 ms per line | 2 | 8.9 | 10.4 | 10.4 |
| OCR stage: gate settled → OCR done |  | 2 | 36.6 | 39.8 | 39.8 |
| Translation: OCR done → first token | time to first token | 2 | 0.2 | 0.3 | 0.3 |
| Present: first token → overlay presented |  | 2 | 4.1 | 4.3 | 4.3 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 2 | 196.6 | 207.0 | 207.0 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 2 | 201.2 | 211.4 | 211.4 |
| Gate settled → first words presented |  | 2 | 41.2 | 44.1 | 44.1 |
| Line shown → translation done |  | 2 | 196.9 | 207.3 | 207.3 |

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
| 0 | 葵 | 雨がやっと止んだね。川沿いを歩いて帰ろうか？ | The rain finally stopped, huh? Want to walk home along the river? | 2970 | 3422 |  |
| 1 | 陽斗 | いいね。でも、その前に駅前の本屋に寄りたい。 | Sounds good. But I want to stop by the bookstore near the station first. | 204 | 389 |  |
| 2 | 葵 | また漫画を買うの？もう棚に入らないでしょう。 | You're buying more manga? You already have so much it won't fit anywhere else. | 208 | 435 |  |
| 3 | 陽斗 | 今日は参考書だよ。来週から試験なんだ。 | It's a study guide today. I've got exams starting next week. | 193 | 417 |  |
| 4 |  | 遠くで電車の音が聞こえた。 | I can hear the train in the distance. | 183 | 318 |  |
| 5 | 葵 | ねえ、明日の朝も一緒に学校へ行かない？ | Hey, do you want to go to school together tomorrow morning too? | 204 | 428 |  |
| 6 | 陽斗 | もちろん。七時半に家の前で待ってるよ。 | Of course. I'll be waiting in front of my house at seven thirty. | 193 | 377 |  |
| 7 | 美緒 | 二人とも、こんなところで何をしているの？ | What are you two doing here? | 195 | 380 |  |
| 8 | 葵 | 美緒ちゃん！驚かさないでよ。 | Mio-chan! Don't scare me like that. | 188 | 459 |  |
| 9 | 陽斗 | ちょうど帰るところだったんだ。 | We were just heading home. | 198 | 382 |  |
| 10 | 美緒 | じゃあ、私も途中まで一緒に行くね。 | Then I'll walk with you guys for a bit. | 193 | 466 |  |
| 11 | 葵 | 雨がやっと止んだね。川沿いを歩いて帰ろうか？ | The rain finally stopped, huh? Want to walk home along the river? | 207 | 211 | hit |
| 12 | 陽斗 | いいね。でも、その前に駅前の本屋に寄りたい。 | Sounds good. But I want to stop by the bookstore near the station first. | 197 | 201 | hit |
| 13 | 葵 | また漫画を買うの？もう棚に入らないでしょう。 | You're buying more manga? You already have so much it won't fit anywhere else. | 3412 | 3417 | hit |
