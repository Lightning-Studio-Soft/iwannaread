# Furigana filter variants

Japanese CER (%) per bucket of `ocr-synth-v1` for the same recognised lines under each filter (`ocr_bench filters`). "median": thinner than the ratio × the character-weighted median line thickness (S2). "adjacent base": thinner than the ratio × a line it sits right above (or right of, for columns). "no kanji": lines containing a kanji are never dropped.

## ppocr-v6

| Filter | ja-clean | ja-outline | ja-ruby | ja-pixel | ja-vertical | ja-typewriter |
|---|---:|---:|---:|---:|---:|---:|
| none | 0.27 | 1.77 | 34.03 | 1.54 | 8.33 | 2.14 |
| S2: 0.75 × median | 0.27 | 1.77 | 3.89 | 1.62 | 8.33 | 2.14 |
| 0.75 × median, no kanji | 0.27 | 1.77 | 4.04 | 1.62 | 8.33 | 2.14 |
| 0.75 × adjacent base | 0.27 | 1.77 | 2.52 | 1.54 | 8.33 | 2.14 |
| 0.75 × adjacent base, no kanji (meikiocr default) | 0.27 | 1.77 | 2.74 | 1.54 | 8.33 | 2.14 |
| 0.80 × adjacent base, no kanji | 0.27 | 1.77 | 2.24 | 1.54 | 8.33 | 2.14 |
| 0.85 × adjacent base | 1.54 | 3.61 | 0.65 | 5.68 | 10.13 | 2.14 |
| 0.85 × adjacent base, no kanji (PP-OCR default) | 0.27 | 1.77 | 0.72 | 1.54 | 8.33 | 2.14 |
| 0.90 × adjacent base, no kanji | 0.27 | 1.91 | 0.50 | 1.54 | 8.33 | 2.14 |

## meikiocr

| Filter | ja-clean | ja-outline | ja-ruby | ja-pixel | ja-vertical | ja-typewriter |
|---|---:|---:|---:|---:|---:|---:|
| none | 2.47 | 1.62 | 32.37 | 4.87 | 16.03 | 2.85 |
| S2: 0.75 × median | 2.61 | 1.62 | 1.44 | 4.87 | 16.24 | 3.28 |
| 0.75 × median, no kanji | 2.61 | 1.62 | 1.59 | 4.87 | 16.24 | 3.28 |
| 0.75 × adjacent base | 2.47 | 1.62 | 1.44 | 4.87 | 16.03 | 2.85 |
| 0.75 × adjacent base, no kanji (meikiocr default) | 2.47 | 1.62 | 1.59 | 4.87 | 16.03 | 2.85 |
| 0.80 × adjacent base, no kanji | 2.47 | 1.62 | 1.59 | 4.87 | 16.03 | 2.85 |
| 0.85 × adjacent base | 2.47 | 1.77 | 1.44 | 5.03 | 16.03 | 2.85 |
| 0.85 × adjacent base, no kanji (PP-OCR default) | 2.47 | 1.77 | 1.59 | 5.03 | 16.03 | 2.85 |
| 0.90 × adjacent base, no kanji | 2.47 | 1.77 | 1.59 | 5.35 | 16.03 | 2.85 |
