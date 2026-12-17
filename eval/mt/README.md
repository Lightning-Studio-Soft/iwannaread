# MT eval set: visual-novel lines, v1

300 original Japanese visual-novel lines with English reference translations, for comparing translation backends (spike S3 and the default-model decision) and for regression-testing the context engine.

> **Status: model-authored references, pending human review.** Claude Opus 5.5 wrote the Japanese lines and the English references on 2026-10-08. A second model pass then checked every line. It found two reference errors, which were fixed: s19-06 (god → goddess, per the scene glossary) and s04-11 (an added "sir"). It also suggested three tighter references (s13-06, s17-06, s17-14), one grammar fix (s06-06), and a stricter honorific flag; all of these were applied. **No human has reviewed the set yet.** Treat the scores as relative comparisons between systems, not absolute quality. A fluent reviewer should check every line before v1 is used as a CI gate.

## Files

| File | Contents |
|---|---|
| `vn-lines-v1.jsonl` | 300 lines, one JSON object per line, in scene order |
| `vn-scenes-v1.jsonl` | 20 scenes: title, a one-paragraph summary, and a glossary |

SHA-256 at the time of writing:

```
384787b9fe75a3125d475bd20b2677dca1d27be75ba8c5e9cd8de39f5d555577  vn-lines-v1.jsonl
e9d054279f1dbebb1beaa63e209e82aac37070eb153527d7de65813248551660  vn-scenes-v1.jsonl
```

v1 is frozen once it has been reviewed. Fixes after that go into a `v2` file, so earlier scores stay comparable.

## Licence

**CC0 1.0 Universal** (public-domain dedication): <https://creativecommons.org/publicdomain/zero/1.0/>. CC0 was chosen over "the project licence" because the app licence is still an open decision in `ROADMAP.md`. CC0 is compatible with either outcome, and lets anyone reuse the set without attribution.

Everything in the set is original. No line is copied from a game, anime, manga or novel. Some lines use stock genre phrasing that is not specific to any work: the tsundere denial in s14-05, よくぞここまで辿り着いた in s19-01, 面を上げよ in s06-02, 苦しゅうない in s13-14 and あと五分だけ in s17-02.

## Format

`vn-lines-v1.jsonl`, one object per line:

```json
{"id":"s01-02","scene":"s01","line":2,"speaker":"美緒","speaker_en":"Mio","register":"casual","honorific":false,
 "ja":"あ、やっぱりここにいた。ハル、またパンだけ？","en":"Ah, I knew you'd be here. Haru, just bread again?"}
```

| Field | Meaning |
|---|---|
| `id` | `<scene>-<NN>`, unique and stable |
| `scene`, `line` | Scene id and 1-based position. Lines within a scene are consecutive dialogue, so earlier lines are valid context for later ones. |
| `speaker` | The label a game's name box would show, in Japanese. `ナレーション` marks narration (no name box). |
| `speaker_en` | The speaker's English name; `Narration` for narration |
| `register` | One of `casual`, `polite` (teineigo), `keigo` (sonkeigo/kenjougo, service or business speech), `rough` (delinquent or yakuza), `archaic` (royal, samurai, witch, demon lord), `dialect` (Kansai), `narration` |
| `honorific` | `true` when the Japanese line contains a name suffix or a title of address: 先輩, 先生, 様, 殿, 坊ちゃま, 陛下, 師匠, 親父, 兄貴, さん, くん, ちゃん. Kinship words (母さん, 父ちゃん, じいちゃん, ばあちゃん) and look-alikes (様子, ちゃんと, くんじゃ) are excluded. The flag is computed by that rule and checked by hand. |
| `ja` | Source text as it appears in the text box, without 「」 |
| `en` | Reference translation. It never contains double quotes; single quotes are used instead. |

`vn-scenes-v1.jsonl`, one object per scene: `scene`, `title_ja`, `title_en`, `summary` (English, one paragraph: the "block C" scene summary), `glossary` (a list of `{ja, en, notes}`: "block B"), and `lines` (the count).

### Coverage

| Register | Lines | | Register | Lines |
|---|---|---|---|---|
| casual | 103 | | rough | 33 |
| polite | 55 | | narration | 27 |
| keigo | 37 | | dialect | 8 |
| archaic | 37 | | **honorific flag** | **49** |

There are 20 scenes of 14–16 lines each:

| Scene | Setting | Scene | Setting |
|---|---|---|---|
| s01 | rooftop lunch | s11 | rainy walk home (narration-heavy) |
| s02 | student council room | s12 | yakuza family office |
| s03 | breakfast with a little sister | s13 | summer festival, shrine maiden and a fox deity |
| s04 | café part-time job (service keigo) | s14 | tsundere class rep after school |
| s05 | back-alley delinquents | s15 | starship AI |
| s06 | royal throne room | s16 | Kansai-dialect grandpa |
| s07 | witch and apprentice | s17 | head maid and young master |
| s08 | Edo-period samurai | s18 | late-night phone call (fragments) |
| s09 | sales department (business keigo) | s19 | demon lord's last battle |
| s10 | police interrogation | s20 | graduation day |

## Reference policy

Every reference follows the same rules, so it is fair to any system that is given the same instructions:

- Natural English localisation, kept moderately close to the source, with no added or dropped meaning.
- **Honorifics are kept.** Name suffixes stay romanised after names: Haruto-kun, Koharu-chan, Kaede-senpai, Ofuku-dono, Leon-sama, Mori-sensei. お兄ちゃん used as a form of address becomes Onii-chan. 先輩 and 先生 used alone become Senpai and Sensei.
- Titles and kinship terms used alone are translated: 会長 → President, 委員長 → class rep, 陛下 → Your Majesty, 師匠 → Master, 坊ちゃま → Young Master, 親父 → Pops, 部長 → sir, 母さん → Mom, じいちゃん → Grandpa.
- Each scene's glossary decides names and terms. For example, 兄貴 is "boss" in s05 but "big bro" in s12, so a system needs the scene context to match the reference.
- Stutters, ellipses (…… → ...) and interrupted-speech dashes (―― → —) are kept.

A system told to drop honorifics will lose chrF points on the 49 flagged lines. Report the `honorific` bucket separately when you compare such systems.

## How to use it

Use one hypothesis record per line, keyed by `id`. Any JSONL with `id` and `hyp` fields works; the S3 harness (`spikes/ttft`) writes this format directly.

```sh
# Score (chrF and chrF++, plus per-register, per-honorific and per-scene buckets)
nix develop -c cargo run --release --manifest-path tools/mt-eval/Cargo.toml -- \
  score --hyps my-run.jsonl --out-json scores.json --out-csv per-line.csv

# Translate the set and record time to first token (see docs/spikes/S3-time-to-first-token.md)
spikes/ttft/target/release/ttft run --backend openai --base-url http://127.0.0.1:18473/v1 --out my-run.jsonl
```

Context is part of the task. Translate scenes in order, and give the translator the scene's glossary, its summary and the earlier lines. Scoring lines in isolation measures a different and easier-to-fail task.

## Metrics

- **chrF (chrF2) and chrF++**, computed by `tools/mt-eval` with sacreBLEU's defaults: character order 6, beta 2, and word order 0 (chrF) or 2 (chrF++). The implementation matches sacreBLEU 2.6.0 bit for bit; see `docs/verification/phase0/ttft/chrf-sacrebleu-parity.*`. The signature has the form `nrefs:1|case:mixed|eff:yes|nc:6|nw:0|space:no|impl:mt-eval-0.1.0 (sacreBLEU-2.6.0-compatible)`.
- **No Japanese tokenizer is involved.** The references are English. chrF removes whitespace and counts character n-grams, and chrF++'s word n-grams split on whitespace. The report's `ja-mecab` applies to **BLEU on Japanese output** (an EN→JA direction this set does not cover), because BLEU needs word segmentation and Japanese has no spaces.
- **MetricX-24** (`google/metricx-24-hybrid-large-v2p6`, Apache-2.0) is the planned learned metric; see `tools/mt-eval/README.md` for its status.

## Known limitations

- There is one reference per line, written by a model. chrF penalises valid paraphrases, so compare systems on the same set rather than reading absolute numbers.
- The dialect bucket is small (8 lines), so per-bucket scores below about 30 lines are noisy.
- The text is clean. OCR noise (misread kana, stray furigana) belongs to the synthetic OCR set, not this one.
