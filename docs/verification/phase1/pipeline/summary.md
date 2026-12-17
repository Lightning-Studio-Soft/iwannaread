| Run | Desktop | Test | Engine | Checks passed | Failed | (a) shown→OCR p95 ms | (b) shown→first words p50 / p95 ms | gate settled→first words p95 ms | Load average (start → end) |
|---|---|---|---|---:|---:|---:|---:|---:|---|
| cosmic-vn | cosmic | vn | opus-mt | 26 | 0 | 206.4 | 214.9 / 222 | 55 | 2.64 2.38 4.48 → 3.08 2.54 4.43 |
| kde-vn | kde | vn | opus-mt | 27 | 0 | 204.2 | 216.8 / 235.5 | 79.7 | 3.04 2.56 4.41 → 2.62 2.50 4.32 |
| cosmic-area | cosmic | area | opus-mt | 29 | 0 | 145.9 | 141.6 / 149.5 | 26.6 | 3.94 6.71 4.55 → 3.39 6.27 4.48 |
| kde-area | kde | area | opus-mt | 30 | 0 | 133.1 | 127 / 135.4 | 30.6 | 3.19 6.09 4.45 → 2.95 5.84 4.40 |
| cosmic-vn-llama | cosmic | vn | sugoi-14b-ultra-q4km+fallback:opus-mt | 26 | 0 | 208 | 388.6 / 466.3 | 305.4 | 4.84 3.26 4.41 → 4.80 3.56 4.46 |
| kde-vn-llama | kde | vn | sugoi-14b-ultra-q4km+fallback:opus-mt | 27 | 0 | 221.6 | 412.3 / 465.4 | 310.6 | 4.24 3.52 4.43 → 2.93 3.30 4.32 |
| cosmic-vn-openrouter | cosmic | vn | anthropic/claude-haiku-5.5+fallback:opus-mt | 25 | 0 | 206.2 | 1057.8 / 1119.2 | 952.3 | 2.86 3.27 4.30 → 2.30 3.06 4.17 |
| cosmic-guard | cosmic | guard | opus-mt | 11 | 0 | – | – / – | – | 3.18 5.79 4.40 → 3.00 5.62 4.37 |
| cosmic-area-pixel-font | cosmic | area | opus-mt | 28 | 1 (expected: known_lyrics_shown_at_once_from_memory) | 165.3 | 170.5 / 172.7 | 50.7 | 3.24 5.63 4.38 → 4.80 5.80 4.47 |
