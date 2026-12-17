# Game glossaries and speaker context

So that a game's names come out right every time, whichever translator runs. This was prompted by OPUS-MT turning 葵 into "all", a three-kanji name into a literal reading of its kanji, and マイク into "Mike".

## What it does

- **Glossary files** (`iwr_store::glossary`, TOML).
  - **Built in:** the console game (`crates/store/glossaries/lighthouse-letter.toml`) holds every main character (surname and given name as separate entries), the teams, the districts and マイク → "microphone".
  - **The user's own:** files in `$XDG_CONFIG_HOME/iwannaread/glossaries/<id>.toml`. One with the same id replaces a built-in glossary.
  - **Entry format:** `jp`, `en`, a short `note` (role, gender), and `also_a_word` for names that are also ordinary words (灯 "light", 湊 "harbour", 零 "zero").
- **Choosing one:**
  - Settings → GAME → "Names and terms" (stored as `glossary = "<id>"`);
  - or `iwannaread run --glossary <id|file.toml>`.
  
  Changing it in Settings restarts the pipeline with it, as switching the source does.
- **What each translator gets:**
  - **The LLM engines (Claude, Sugoi, OpenAI-compatible):** the glossary goes into the context engine (`add_glossary`), so each term enters the prompt the first time it appears.
  - **OPUS-MT:** it has no prompt, so before it reads a line, each glossary term in the line is replaced by its English form, longest first. The model carries a Latin name through a Japanese sentence.
    - A small fixer then corrects near misses of glossary names, one finished word at a time ("Harto" → "Haruto"), so streamed text is never taken back.
    - Entries marked `also_a_word` are replaced only where the line is just that word (a name box), never inside a sentence.
  - **Every engine:** a text that is exactly a glossary name (a name box, a speaker) is shown as the glossary says, with no translator. The subtitle bar shows the speaker's glossary name.
- **Speakers in area mode** (`layout::speakers`).
  - **The rule:** a short block (at most 10 characters, no sentence punctuation) just above a longer block, near its left edge, is that block's speaker. The line is then translated as `Name「line」` with the speaker in mind, and its translation-memory key includes the speaker.
  - **With OPUS-MT alone:** a speaker's name without a glossary entry stays as the game writes it, as the subtitle bar does, because OPUS-MT guesses at lone names.
- **OCR fix:** the recognizer reads the one-stroke kanji 一 as a hyphen ("-葉" for 一葉). A hyphen-like character next to a kanji becomes 一. Long dashes (―, —), which Japanese uses for pauses, are left alone.

## Evidence (`docs/verification/phase2/glossary/`)

| File | What it shows |
|---|---|
| (test) | The real OPUS-MT model on six lines with character names, without and with the glossary: `opus_mt.rs`, `glossary_names_survive_translation`, asserts all six. The first run's printout used a commercial game's names and is not published. |
| (live test) | Claude on OpenRouter through the whole pipeline: a VN screen drawn with names, real OCR, speaker pairing and a glossary (the ignored live test in `iwr-pipeline`). Its log used a commercial game's names and is not published. |
| `glossary-console-vn-0{1,2}-line.png`, `-results.json` | The KDE VM console run (`console.sh vn` with `IWR_GLOSSARY=scripts/e2e/pipeline-vn-glossary.toml`). The name boxes read "Aoi" and "Haruto", where OPUS-MT alone gave "all" and "Ayoshi". 13/13 checks, including `speakers_named_by_the_glossary`. |
| `glossary-console-rhythm-0{1,2}-line.png`, `-results.json` | The rhythm scene with a game glossary: "If you get a microphone, we'll be free." (before: "If we hold Mike…"). 13/13 checks, including `lyrics_say_mic_not_mike`. |

**Choosing "microphone":** first tried "mic". OPUS-MT rewrote it as "music" ("If we hold the music"). A test of eight spellings on three lines found "microphone" survives, so that is the entry.

**Timings:** the rhythm glossary run took 670–890 ms from frame to translation, against about 300 ms before. The host's load average was 25.9 during it (other users and a parallel packaging build), and the VM shares the host's CPUs. The glossary itself costs a string replacement; `docs/phase2/console.md` has the quiet-machine timings.

**Tests:**
- `iwr-store`: glossary parsing, built-in example, user override, broken file.
- `iwr-translate`: substitution, `also_a_word`, the name fixer, and the OPUS-MT model test.
- `iwr-pipeline`:
  - `speakers` and `kanji_one`;
  - `fake_capture.rs::glossary_names_and_speakers_in_area_mode` (real OCR; the name box from the glossary, the line paired with its speaker);
  - the live test, ignored by default.
- app: `--glossary` and the setting, and the sheet goldens with "Names and terms".

## Limits

- **Pairing:** speaker pairing is a layout heuristic. A game that puts names to the right of the text, or centres them far from the line, gets no pairing (the name is still translated or kept).
- **OPUS-MT quality:** the glossary fixes names, not OPUS-MT's grasp of lyrics ("You shot him in the night with a bullet in his mouth" for 言葉の弾丸で夜を撃ち抜け). For lyrics and dialogue that read well, use an LLM engine.
- **Real game:** not tried on a commercial game's screens yet.
