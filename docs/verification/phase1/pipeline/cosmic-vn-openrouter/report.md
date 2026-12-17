# Pipeline e2e: vn (cosmic, engine anthropic/claude-haiku-5.5+fallback:opus-mt)

Load average: start `2.86 3.27 4.30 2/5523 3026713`, end `2.30 3.06 4.17 2/5661 3028524`. CPUs: `taskset -c 0-3`.

## Latency (fresh translations)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 10 | 16.8 | 22.2 | 22.2 |
| Capture: compositor present → frame in hand | (part of capture) | 60 | 1.3 | 2.2 | 4.2 |
| Change gate: compute per frame | (part of capture + gate) | 86 | 0.2 | 0.3 | 0.5 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 10 | 150.1 | 150.1 | 150.1 |
| OCR detection | 30–60 ms | 10 | 19.2 | 21.9 | 21.9 |
| OCR recognition, whole box |  | 10 | 15.6 | 18.9 | 18.9 |
| OCR recognition per line | 5–25 ms per line | 10 | 7.8 | 9.5 | 9.5 |
| OCR stage: gate settled → OCR done |  | 10 | 37.2 | 39.1 | 39.1 |
| Translation: OCR done → first token | time to first token | 10 | 851.4 | 911.9 | 911.9 |
| Present: first token → overlay presented |  | 10 | 2.0 | 7.1 | 7.1 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 10 | 197.9 | 206.2 | 206.2 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 10 | 1057.8 | 1119.2 | 1119.2 |
| Gate settled → first words presented |  | 10 | 890.8 | 952.3 | 952.3 |
| Line shown → translation done |  | 10 | 1089.2 | 1278.7 | 1278.7 |

## Latency (translation-memory hits)

| Stage | Budget | n | p50 ms | p95 ms | max ms |
|---|---|---:|---:|---:|---:|
| Capture: line shown → first frame in the pipeline | capture + gate < 10 ms | 2 | 16.0 | 19.3 | 19.3 |
| Capture: compositor present → frame in hand | (part of capture) | 60 | 1.3 | 2.2 | 4.2 |
| Change gate: compute per frame | (part of capture + gate) | 86 | 0.2 | 0.3 | 0.5 |
| Settle: first frame → gate settled | 150–300 ms, only when text animates | 2 | 150.0 | 150.1 | 150.1 |
| OCR detection | 30–60 ms | 2 | 18.3 | 19.5 | 19.5 |
| OCR recognition, whole box |  | 2 | 17.7 | 20.2 | 20.2 |
| OCR recognition per line | 5–25 ms per line | 2 | 8.9 | 10.1 | 10.1 |
| OCR stage: gate settled → OCR done |  | 2 | 36.1 | 39.9 | 39.9 |
| Translation: OCR done → first token | time to first token | 2 | 0.2 | 0.3 | 0.3 |
| Present: first token → overlay presented |  | 2 | 4.1 | 4.3 | 4.3 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 ms | 2 | 202.2 | 209.2 | 209.2 |
| **(b)** line shown → first words presented | p95 ≤ 700 ms (local) | 2 | 206.7 | 213.6 | 213.6 |
| Gate settled → first words presented |  | 2 | 40.6 | 44.3 | 44.3 |
| Line shown → translation done |  | 2 | 202.4 | 209.5 | 209.5 |

## Checks

| Check | Result |
|---|---|
| every_line_read_once_and_translated_once | pass |
| one_translated_generation_per_line_shown | pass |
| speaker_names_read | pass |
| ocr_cer_below_2_percent | pass |
| enough_measured_lines | pass |
| a_pipeline_overhead_p95_within_settle_plus_150ms | pass |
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
| 0 | 葵 | 雨がやっと止んだね。川沿いを歩いて帰ろうか？ | The rain's finally stopped. Shall we walk home along the river? | 2937 | 4804 |  |
| 1 | 陽斗 | いいね。でも、その前に駅前の本屋に寄りたい。 | Sounds good. But before that, I want to stop by the bookstore in front of the station. | 206 | 1058 |  |
| 2 | 葵 | また漫画を買うの？もう棚に入らないでしょう。 | Are you buying more manga again? Your shelves won't fit any more, you know. | 205 | 1119 |  |
| 3 | 陽斗 | 今日は参考書だよ。来週から試験なんだ。 | It's a study guide today. Exams start next week. | 206 | 1105 |  |
| 4 |  | 遠くで電車の音が聞こえた。 | Somewhere far off, I heard the sound of a train. | 198 | 821 |  |
| 5 | 葵 | ねえ、明日の朝も一緒に学校へ行かない？ | Hey, want to walk to school together tomorrow morning too? | 206 | 1114 |  |
| 6 | 陽斗 | もちろん。七時半に家の前で待ってるよ。 | Of course. I'll wait for you in front of the house at seven-thirty. | 203 | 1073 |  |
| 7 | 美緒 | 二人とも、こんなところで何をしているの？ | What are you two doing standing around here? | 197 | 1048 |  |
| 8 | 葵 | 美緒ちゃん！驚かさないでよ。 | Mio-chan! Don't scare me like that. | 189 | 1096 |  |
| 9 | 陽斗 | ちょうど帰るところだったんだ。 | We were just about to head home. | 188 | 1043 |  |
| 10 | 美緒 | じゃあ、私も途中まで一緒に行くね。 | Then I'll walk with you guys part of the way. | 195 | 941 |  |
| 11 | 葵 | 雨がやっと止んだね。川沿いを歩いて帰ろうか？ | The rain's finally stopped. Shall we walk home along the river? | 209 | 214 | hit |
| 12 | 陽斗 | いいね。でも、その前に駅前の本屋に寄りたい。 | Sounds good. But before that, I want to stop by the bookstore in front of the station. | 202 | 207 | hit |
| 13 | 葵 | また漫画を買うの？もう棚に入らないでしょう。 | Are you buying more manga again? Your shelves won't fit any more, you know. | 3805 | 3809 | hit |
