# Pipeline e2e: vn (kde, engine sugoi-14b-ultra-q4km+fallback:opus-mt)

Load average: start `4.24 3.52 4.43 4/5485 3024975`, end `2.93 3.30 4.32 1/5503 3026488`. CPUs: `taskset -c 0-3`.

## Latency (fresh translations)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 10 | 4.8 | 5.2 | 5.2 |
| Capture: compositor present → frame in hand | (part of capture) | 60 | 140.3 | 548.0 | 642.3 |
| Change gate: compute per frame | (part of capture + gate) | 72 | 0.3 | 0.6 | 0.6 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 10 | 150.1 | 150.1 | 150.1 |
| OCR detection | 30–60 ms | 10 | 22.8 | 28.3 | 28.3 |
| OCR recognition, whole box |  | 10 | 20.7 | 38.2 | 38.2 |
| OCR recognition per line | 5–25 ms per line | 10 | 10.4 | 19.1 | 19.1 |
| OCR stage: gate settled → OCR done |  | 10 | 43.6 | 66.8 | 66.8 |
| Translation: OCR done → first token | time to first token | 10 | 181.7 | 263.6 | 263.6 |
| Present: first token → overlay presented |  | 10 | 7.5 | 17.3 | 17.3 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 10 | 198.3 | 221.6 | 221.6 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 10 | 412.3 | 465.4 | 465.4 |
| Gate settled → first words presented |  | 10 | 257.6 | 310.6 | 310.6 |
| Line shown → translation done |  | 10 | 800.4 | 1062.2 | 1062.2 |

## Latency (translation-memory hits)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 2 | 4.4 | 4.4 | 4.4 |
| Capture: compositor present → frame in hand | (part of capture) | 60 | 140.3 | 548.0 | 642.3 |
| Change gate: compute per frame | (part of capture + gate) | 72 | 0.3 | 0.6 | 0.6 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 2 | 150.1 | 150.1 | 150.1 |
| OCR detection | 30–60 ms | 2 | 23.8 | 24.6 | 24.6 |
| OCR recognition, whole box |  | 2 | 22.9 | 24.5 | 24.5 |
| OCR recognition per line | 5–25 ms per line | 2 | 11.4 | 12.2 | 12.2 |
| OCR stage: gate settled → OCR done |  | 2 | 47.7 | 48.5 | 48.5 |
| Translation: OCR done → first token | time to first token | 2 | 0.3 | 0.3 | 0.3 |
| Present: first token → overlay presented |  | 2 | 1.1 | 2.8 | 2.8 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 2 | 202.1 | 203.0 | 203.0 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 2 | 204.4 | 205.2 | 205.2 |
| Gate settled → first words presented |  | 2 | 50.0 | 50.7 | 50.7 |
| Line shown → translation done |  | 2 | 202.4 | 203.3 | 203.3 |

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
| 0 | 葵 | 雨がやっと止んだね。川沿いを歩いて帰ろうか？ | The rain finally stopped. Want to walk home along the river? | 5294 | 5475 |  |
| 1 | 陽斗 | いいね。でも、その前に駅前の本屋に寄りたい。 | Sounds good, but I want to stop by the bookstore near the station first. | 222 | 412 |  |
| 2 | 葵 | また漫画を買うの？もう棚に入らないでしょう。 | You're buying more manga? You already have so much it won't fit anywhere. | 202 | 440 |  |
| 3 | 陽斗 | 今日は参考書だよ。来週から試験なんだ。 | It's a study guide today. I've got exams next week. | 201 | 437 |  |
| 4 |  | 遠くで電車の音が聞こえた。 | I can hear the train in the distance. | 188 | 324 |  |
| 5 | 葵 | ねえ、明日の朝も一緒に学校へ行かない？ | Hey, wanna go to school together tomorrow morning? | 200 | 424 |  |
| 6 | 陽斗 | もちろん。七時半に家の前で待ってるよ。 | Of course. I'll be waiting in front of my house at seven thirty. | 198 | 383 |  |
| 7 | 美緒 | 二人とも、こんなところで何をしているの？ | What are you two doing here? | 201 | 389 |  |
| 8 | 葵 | 美緒ちゃん！驚かさないでよ。 | Mio-chan! Don't scare me like that. | 193 | 464 |  |
| 9 | 陽斗 | ちょうど帰るところだったんだ。 | We were just heading home. | 195 | 387 |  |
| 10 | 美緒 | じゃあ、私も途中まで一緒に行くね。 | Then I'll walk with you guys for a bit. | 197 | 465 |  |
| 11 | 葵 | 雨がやっと止んだね。川沿いを歩いて帰ろうか？ | The rain finally stopped. Want to walk home along the river? | 203 | 204 | hit |
| 12 | 陽斗 | いいね。でも、その前に駅前の本屋に寄りたい。 | Sounds good, but I want to stop by the bookstore near the station first. | 202 | 205 | hit |
| 13 | 葵 | また漫画を買うの？もう棚に入らないでしょう。 | You're buying more manga? You already have so much it won't fit anywhere. | 2901 | 2902 | hit |
