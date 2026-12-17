# Mini games: `iwr-novel` and `iwr-rhythm`

Two small original games that iwannaread is tested against. They run on Linux, Windows and macOS, know what text they put on screen and where, and log it together with a reference English translation. A test can then score what iwannaread read, and where it drew. The code is in `tools/minigames` (package `iwr-minigames`). Controls, flags and the log format are in the crate docs (`tools/minigames/src/lib.rs`), and the agent note is agent-notes/testing.md "Mini games".

Evidence: [`docs/verification/phase2/minigames/`](../verification/phase2/minigames/). Headless renders are in `snapshots/`, and the end-to-end run on nested sway is at the top level.

## What each game has

| | `iwr-novel`: 「灯台守の手紙」 | `iwr-rhythm` |
|---|---|---|
| Content | 37 script lines, about 30 per playthrough; speakers 湊, 灯 and 源三; every line has its English | 3 songs of 64–66 s (128, 160 and 96 BPM), 12–20 lyric lines each with English; the choruses repeat |
| Screens | chapter title card in large type, dialogue, a three-way choice with a branch, backlog (9 rows), a pause menu that dims the scene, end card | song select (titles, singers, BPM, かんたん / ふつう / むずかしい with levels), play, results (stats and a rank) |
| Text features | name plate separate from the box; typewriter (`--cps`, default 30); furigana `{base\|reading}` over six words; kinsoku wrapping; English quick menu (Auto Skip Log Save Load Menu) and toasts | the lyric now and the next one smaller, changing on the beat; judgement words パーフェクト / グレート / グッド / ミス; スコア and コンボ counters |
| Input | click, Enter or Space to advance; ↑↓, 1–3 or click to choose; Esc or right click for the menu; wheel up or L for the backlog; A for auto | D F J K or click a lane; ↑↓ ←→ Enter on the select screen; Esc to leave a song |

Both games take `--autoplay`, `--speed`, `--seed`, `--hold MS`, `--quit-at-end`, `--log`, `--truth`, `--size`, `--fullscreen`, `--title` and `--font`/`--font-family`. Autoplay depends only on the seed: the novel's choices, and the rhythm game's charts and hit plan, are drawn from a seeded RNG. Tick size does not matter: unit tests run each game at 16.7 ms and at 5 ms (novel) or 3 ms (rhythm) ticks and check that the backlog, choices and overlays (novel) and every song's stats (rhythm) match. The layout is expressed as fractions of the window, and text sizes follow `min(h, w)`.

## Fonts on each OS

The games use the first of these that applies:

1. `--font FILE`, which can be repeated.
2. `$IWR_FONT_REGULAR` / `$IWR_FONT_BOLD`. The dev shell sets these to Noto Sans CJK, and the tests use them.
3. A Japanese system family, set by name:
   - **Windows:** the first one installed of Yu Gothic, Meiryo and MS Gothic.
   - **macOS:** Hiragino Sans.
   - **Linux:** none is named. fontconfig's sans-serif and cosmic-text's fallback apply, which gives Noto Sans CJK JP when it is installed.

The family has to be named because cosmic-text picks its Han fallback from the locale. On an English Windows, kanji would come out in Microsoft YaHei, and on an English macOS in PingFang SC: Chinese glyph shapes, while kana go to a Japanese face. The Windows and macOS paths are compile-checked only (see "Not verified").

## Headless render + OCR (`tests/ocr.rs`)

Each screen is rendered through `iced_test` at scale 2 (1280×800 logical, and 960×600 for the small-window test). The test crops every text rect the game logged, padded by 4 px, and runs PP-OCR (`iwr_vision`, General) through `TextReader` and its furigana filter. Bounds: each read must be at most CER 0.05 or one edit; titles, speakers, counters and labels must be exact. Each test's total CER must be ≤ 0.01.

```sh
IWR_REQUIRE_MODELS=1 IWR_SNAPSHOT_DIR=$PWD/docs/verification/phase2/minigames/snapshots nix develop -c cargo test -p iwr-minigames
```

Run 2026-12-02 with loadavg 21.66 23.78 19.60. All 23 unit tests and 3 OCR tests pass.

| Test | Reads | Characters | Edits | Total CER | Worst |
|---|---|---|---|---|---|
| `ocr_reads_the_novel` | 31 | 325 | 1 | 0.0031 | 0.059: backlog-28 read てっペん (katakana ペ) for てっぺん |
| `ocr_reads_the_rhythm_game` | 42 | 244 | 0 | 0 | 0 |
| `ocr_reads_a_smaller_window` | 2 | 22 | 0 | 0 | 0 |

The reading つくえ over 机 on line 7 is dropped by the furigana filter, so the line reads exact (`furigana_dropped` in `snapshots/novel/cer.jsonl`). Each image below was looked at.

| Image | Shows |
|---|---|
| [novel/01-title-card](../verification/phase2/minigames/snapshots/novel/01-title-card-wgpu.png) | 第一章 / 灯台守の手紙 in large bold type with a drop shadow, on a bokeh background |
| [novel/02-dialogue-furigana](../verification/phase2/minigames/snapshots/novel/02-dialogue-furigana-wgpu.png) | name plate 灯 above the box, つくえ over 机, the English quick menu, the "line done" dot |
| [novel/03-narration](../verification/phase2/minigames/snapshots/novel/03-narration-wgpu.png) | narration with no plate; ふうとう over 封筒 |
| [novel/04-typing](../verification/phase2/minigames/snapshots/novel/04-typing-wgpu.png) | a line partway through typing (「湊くん、遅いよ), with no dot |
| [novel/05-choice](../verification/phase2/minigames/snapshots/novel/05-choice-wgpu.png) | 選んでください and three options, the first highlighted |
| [novel/06-backlog](../verification/phase2/minigames/snapshots/novel/06-backlog-wgpu.png) | 9 rows of speaker and line, and the hint |
| [novel/07-menu](../verification/phase2/minigames/snapshots/novel/07-menu-wgpu.png) | the scene dimmed under システムメニュー and six items |
| [novel/08-end-card](../verification/phase2/minigames/snapshots/novel/08-end-card-wgpu.png) | 第一章　完 |
| [rhythm/01-song-select](../verification/phase2/minigames/snapshots/rhythm/01-song-select-wgpu.png) | three song cards, difficulty labels with levels, the key hint |
| [rhythm/02–04-play-*](../verification/phase2/minigames/snapshots/rhythm/) | each song mid-play: lanes and notes, judgement word, スコア and コンボ, the lyric and next lyric, progress bar |
| [rhythm/05-results](../verification/phase2/minigames/snapshots/rhythm/05-results-wgpu.png) | リザルト: counts for each judgement, 最大コンボ, 達成率, スコア, rank A, クリア！ |
| [small/01-dialogue-960x600](../verification/phase2/minigames/snapshots/small/01-dialogue-960x600-wgpu.png) | the same dialogue layout scaled to 960×600 |

## End to end: `iwannaread run` reading the games on nested sway

`scripts/e2e/minigames.sh` runs these steps for each part:

1. Starts the game windowed with autoplay (`--hold 9000`; the novel also gets `--auto-delay 3000`) and makes it floating in sway at 1120×700. Its content area is 1116×673 at 82,75.
2. Starts `iwannaread run --window <title> --translator echo --tm off` (a debug build).
3. Polls `ctl status` once a second and takes screenshots at fixed moments.
4. Scores the run with `tools/minigames/examples/score.rs`:
   - a line counts as read when its CER is ≤ 0.05 or one character;
   - the CER of the lines read must be ≤ 0.02;
   - there are no partial (typewriter-prefix) reads;
   - 90 % of the lines must be read.
   - Subtitle mode also checks that each line read is translated once, the speakers, and that the panel is on the game.
   - Area mode also checks that the centre of every drawn block is within 12 px of a text rect the game logged.

The overlay must never receive a key.

```sh
nix develop -c cargo build -p iwannaread -p iwr-wl-input -p iwr-minigames --bins --examples
TMPDIR=$PWD/.cache/tmp nix develop -c scripts/e2e/minigames.sh all docs/verification/phase2/minigames
# (`all` includes novel-default on display 259 since the UI-label fix)
```

Run 2026-12-02, after the two fixes in "Found": `novel-default`, then `all`. Both exit 0; `results.json` holds all four parts.

| Part | Display | loadavg | Lines read | CER of read lines | Other |
|---|---|---|---|---|---|
| `novel-subtitle`: subtitle panel, region picked on the box (plate and text) | 256 | 23.71 | 30/30 | 0.0033 | each translated once 30/30; speakers 21/21; panel on the game 121/121; 0 partial; 0 unmatched |
| `novel-area`: area in place on the dialogue text | 257 | 19.30 | 12/12 | 0 | blocks on text 36/36; 0 partial |
| `rhythm-area`: 放課後ネオン, area in place on the lyric and next lyric | 258 | 17.49 | 40/40 (20 lyrics + 20 next) | 0 | blocks on text 133/133; 6 unmatched reads: UI text on the select and results screens |
| `novel-default`: run's default dialogue region (bottom 38 %, the quick menu included) | 259 | 19.99 | 28/30 | 0.0053 | each translated once 28/28; speakers 21/21; panel on the game 123/123; 0 partial; 2 unmatched: lines 4 and 9 lost their ……, see "Found". Before the fixes: 0/30 |

The 6 unmatched reads in `rhythm-area` are UI text: the area stays where it was put, so before the song starts it reads the song select (うた：ハルカゼ, BPM 96, the key hint) and after it the results (スコア, the score, part of the hint).

The novel parts never see the backlog or the menu: autoplay without `--tour` leaves them closed, and the subtitle part checks "translated once".

Each image below was looked at.

| Image | Shows |
|---|---|
| [novel-subtitle-00](../verification/phase2/minigames/novel-subtitle-00-game-only.png) | the floating game on sway before `run` starts |
| [novel-subtitle-01](../verification/phase2/minigames/novel-subtitle-01-first-line.png) | the panel shows [夕暮れの港町に、汽笛が長く響いた。] over the bottom of the box |
| [novel-subtitle-02](../verification/phase2/minigames/novel-subtitle-02-choice.png) | the choice is up; the panel shows 灯 [「……どうする？」], the line before it |
| [novel-subtitle-03](../verification/phase2/minigames/novel-subtitle-03-line-14.png) | the night scene: line 13 finished in the box (とうだい over 灯台), and the same line in the panel |
| [novel-subtitle-04](../verification/phase2/minigames/novel-subtitle-04-line-22.png) | the panel raised above the box with a two-line translation (源三 […]) while the next line starts typing |
| [novel-subtitle-05](../verification/phase2/minigames/novel-subtitle-05-end-card.png) | the end card, with the last line (湊 [「うん。今度は、きっと」]) still in the panel |
| [novel-area-00](../verification/phase2/minigames/novel-area-00-game-only.png) | the title card before `run` starts |
| [novel-area-01](../verification/phase2/minigames/novel-area-01-line-2.png) | [「湊くん、遅いよ! もう日が沈んじゃう」] drawn in place over line 2, under the name plate 灯 |
| [novel-area-02](../verification/phase2/minigames/novel-area-02-line-6.png) | line 7 has just started typing (「) under 灯; the block of the line before is gone with its line |
| [novel-area-03](../verification/phase2/minigames/novel-area-03-line-12.png) | a line of 湊's has just started typing (「); no block is left over it |
| [rhythm-area-00](../verification/phase2/minigames/rhythm-area-00-game-only.png) | the song select (放課後ネオン, ふつう Lv.7 picked) |
| [rhythm-area-01–03](../verification/phase2/minigames/rhythm-area-01-play-15s.png) | at 15, 35 and 55 s: the lyric and the next lyric drawn in place on their bars, with notes, judgement, スコア and コンボ live |
| [rhythm-area-04](../verification/phase2/minigames/rhythm-area-04-results.png) | the results screen, with the area still in place reading its labels ([スコア], and [erで曲選択] over part of the hint) |
| [novel-default-01–05](../verification/phase2/minigames/novel-default-01-first-line.png) | the default region, quick menu included: [夕暮れの港町に、汽笛が長く響いた。] alone in the panel (01); at the choice, 灯 [どうする？」], line 9 without its 「…… (02); line 13 in the panel while line 14 types (03); the two-line 源三 translation above the box (04); the end card with 湊 [「うん。今度は、きっと」] and nothing read from its bokeh (05). Before the fixes these showed •8. over the title card and each line joined to "Auto Skip Log Save Load Menu" |

Logs are next to the images, for each part:
- `-game.jsonl`: what the game showed;
- `-pipeline.jsonl` and `-overlay.jsonl`: `run --log` and `--overlay-log`;
- `-status.jsonl`: the `ctl status` samples;
- `-lines.json`: the score for each line;
- `-score.json`: the checks, with loadavg.


## On a real Windows desktop (2026-12-02)

Both games built natively (MSVC, Rust 1.99.1) and ran on a Windows 11 PC (25H2, a 3840×2160 monitor at 175%) in autoplay, with no input injected: `tools/minigames/scripts/windows-desktop.ps1`, started on the desktop through `spikes/win32-overlay/scripts/windows-session.ps1` (agent-notes/machines.md "Windows test machine"). Each window was captured only after `iwr-w32-probe covered` confirmed the game's own window was all that showed there (`IWR_PROBE_OURS=iwr-novel,iwr-rhythm`).

| Check | Result |
|---|---|
| The window opens and the game runs 24 s | novel PASS, rhythm PASS |
| The log has the texts put on screen, with their reference English | novel 81 texts (title card, dialogue, choice, backlog), rhythm 126 (song select, play) |
| The log is on the shared clock (`QueryPerformanceCounter`) | PASS both |
| Japanese drawn with a Japanese system font, no Chinese shapes, furigana above 便箋 | seen in [novel-14](../verification/phase2/minigames/windows/novel-14-s.png), [novel-24](../verification/phase2/minigames/windows/novel-24-s.png), [rhythm-24](../verification/phase2/minigames/windows/rhythm-24-s.png) |

The captures are the game windows at half size (the 2240×1440 physical windows scaled to 1120×720). iwannaread itself does not run on Windows yet (no Win32 overlay backend), so this proves the targets, not the reading. macOS: `cargo check --target aarch64-apple-darwin -p iwr-minigames` passes from Linux; the Mac refused SSH at its noted address on 2026-12-02, so no native Mac build yet.

## Found (in `crates/pipeline`)

**1. The default dialogue region plus English UI labels lost most lines. Fixed.**
- *Cause:* with run's default region (the bottom 38 %), the novel's quick-menu row was joined to every line read, for example `夕暮れの港町に、汽笛が長く響いた。 Auto Skip Log Save Load Menu`. Two different lines that share that 28-character suffix came out 0.66–0.68 similar, and the duplicate filter (`ocr_skip`, `reason: duplicate`) dropped them: only 9 of 30 lines reached `line_found`, and none of them matched its line.
- *Fix:* subtitle mode splits each read into its dialogue and its UI labels (`layout::split_labels`) before the speaker, the duplicate filter and translation see it. When a read has Japanese in it, a line with none that is a text of its own is a label: it is not stacked with a Japanese line as a paragraph's lines are (`layout::group_lines`), and not on a Japanese line's row (its column, for vertical text). So a mixed line (`HPが残り少ない！`), an English word boxed apart inside a sentence, an English line wrapped under a Japanese one, and an English speaker name above the line (`[Aoi]`) all stay. A read with no Japanese is left whole, so English text through a capture card is still shown as read. The labels' keys are remembered for the region, so a later read of only those labels (the box empty under its menu) is no line (`ocr_skip`, `reason: labels only`). `line_found` lists the labels it left out (`labels`). Area mode is unchanged: it already keeps separate texts apart as blocks, and draws none without Japanese.
- *After:* `novel-default` reads 28 of 30 lines, each translated once, and passes.

**2. An empty region was read as garbage. Fixed.**
- *Cause:* on the title card, the region holds only bokeh circles, and OCR read them as `•8.` at 0.88 confidence, so the confidence floor (0.6) let it through. It was translated and shown over the card.
- *Fix:* in subtitle mode, a line with no Japanese and at most one letter or digit is not shown (`ocr::too_little`; `ocr_skip`, `reason: too little text`). Kana and kanji always count, so a one-kana reply (「え？」) is still a line. Area mode keeps every read: it draws no text without Japanese, so a score is read but never covered.
- *After:* in `novel-default`, both title-card reads of `•8.` are skipped, and the end card keeps the last line (`novel-default-05`).

Tests: `layout::tests` (`a_row_of_english_labels_is_not_part_of_the_line`, `english_in_a_japanese_line_stays_in_it`, `an_english_speaker_name_is_not_a_label`, `a_read_with_no_japanese_is_all_dialogue`), `ocr::text_tests::a_lone_digit_or_letter_is_too_little_for_a_line`, and the headless pipeline test `fake_capture.rs` `ui_labels_and_an_empty_region_are_not_lines` (`•8.`, then two of the novel's lines under its quick menu, the empty box under the menu, then 「え？」), which fails on the code before the fix.

**Still open: an ellipsis lost in the default region.** The two lines `novel-default` misses both start or hold `……`, and both read whole in `novel-subtitle`, where the region is the box alone:
- line 4: the detector boxed `……` apart and the recognizer read it as `•` (0.58 confidence), which is dropped, so the line read `「また猫のせいにする。それで、例の手紙は？」`;
- line 9: the first read was `どうする？」`; the next read had `「……どうする?」` whole, but the line diff compares letters only (`text_changed`, `comparison_key`), so it counted as unchanged and was never sent.

## Displays

The parts use displays 256–259, with runtime dirs `/tmp/claude-1000/iwr-rt256` … `iwr-rt259`:

| Display | Part |
|---|---|
| 256 | novel-subtitle |
| 257 | novel-area |
| 258 | rhythm-area |
| 259 | novel-default |

They are not in AGENTS.md's list of taken displays yet; add "256–259 (mini games)" there.

## Checks run

- `cargo fmt --all -- --check` passes.
- `cargo clippy -p iwr-minigames --all-targets -- -D warnings` passes.
- `IWR_REQUIRE_MODELS=1 cargo test -p iwr-minigames` passes: 23 unit tests and 3 OCR tests.
- Cross checks of `cargo check -p iwr-minigames --all-targets` exit 0 for:
  - `x86_64-pc-windows-gnu` (`.#windows`)
  - `x86_64-pc-windows-msvc`
  - `aarch64-apple-darwin`

  The only warnings come from fork crates.

## Not verified

- The games have not been run on Windows or macOS. Those builds are compile-checked only, so the system-font choice there has not been seen on screen.
- The `--fullscreen` flag has not been run.
- Mouse input is covered by unit tests only, not by an e2e test.
- The novel's backlog and menu were not run under `iwannaread run` (`--tour` exists for that).
- The rhythm game was run end to end with one song only.

## Rerun on Windows (2026-12-05, commit d2d9263f): not run

Both games rebuilt on the PC at d2d9263f (`scripts/windows/sync.sh run build -p iwr-minigames --bins`, 28.5 GB free). The desktop run did not start: `windows-desktop.ps1` refused three times (now, +10 min, +20 min) because the desktop had been used 23 to 28 s before each attempt (`FAIL fatal: someone used this desktop ...`, [checks.txt](../verification/phase2/minigames/windows-2026-12-05/checks.txt)). No `-Force`. The 2026-12-02 results above (novel 81 texts, rhythm 126) are therefore not re-confirmed on the final code; NOT VERIFIED.


### Rerun (2026-12-05, commit d2d9263f, no `-Force`)

`windows-desktop.ps1` on a Windows PC (build 26300), games built from d2d9263f (the games' sources are unchanged since 2026-12-02): **8/8 PASS**, [checks.txt](../verification/phase2/minigames/windows-2026-12-05/checks.txt). Novel: 151 log events, 83 texts shown (81 on 12-02; screens title_card, dialogue, choice, backlog), 3 captures. Rhythm: 289 events, 126 texts (126 on 12-02), 3 captures. Both logs are on the QueryPerformanceCounter clock. All six captures were looked at: the novel shows a Japanese system font with the furigana ruby (びんせん) over 便箋 in [novel-14](../verification/phase2/minigames/windows-2026-12-05/novel-14-s.png), the rhythm game plays with a rising score (0, 19,313, 41,468). Each was captured only after `covered` said the game's window was all that showed.

Stray input: the logs hold no key, click or mouse event, only the games' own autoplay events (`choice`, `judgement`, `text_*`, `screen`, `resized`). So no input from other programs on the desktop reached the games, as far as the games log; OS-level input is not logged by them.

The two earlier runs of the same script that day (about 20 minutes before) logged nothing: no window titled for the game was ever listed and the logs were 0 bytes, with the process alive. Diagnosis run (`diag/diag.txt`, one novel run with stdout/stderr captured, RUST_LOG=info): the process is in session 1 (Console), Responding True, owns a main window titled as ours, `ours_listed 1`, 52 log lines, so it was not a GPU-init hang and the default backend works (no need to force DX12 or Vulkan). The cause of the two empty runs was not found; the code and the arguments are the same in both. Most likely: the desktop was in a state where the interactive task's windows were not created or listed during those minutes (other programs using the desktop), and it cleared up; not provable from the logs we kept (those runs had no stdout/stderr capture). If it recurs, run `diag.ps1`-style capture first.

### Why the second monitor was not covered (2026-12-05, `diag/diag2.txt`, `diag/diag3.txt`)

S7's second-monitor game (`GAME-M1`, `--fullscreen --monitor 0`) did open and did fill the 1440p monitor: its window rect is 3840,0,2560,1440, exactly the monitor's rect. `iwr-w32-probe covered` on the work area reported 3520 of 3520 grid points foreign, in every quadrant, with the game `TOPMOST` as well as without. `WindowFromPoint` returns a window of one foreign process (not in the probe's window list) that is `TOPMOST` and `LAYERED`, no title, and spans the monitor; a second `TOPMOST` window of the same process at the monitor's centre was the foreground window. So it is not the foreground lock and not the game's size: another process keeps topmost windows over that monitor. Making the test games `HWND_TOPMOST` does not help: the topmost run read the same 3520/3520. Forcing it to win (`--fight-ms` style re-assertion) would fight other programs' topmost windows on a desktop someone uses, which the guards exist to avoid. Whether the same process explains the two empty mini games runs is not shown: those games were not listed by title at all, a different symptom. Nothing was moved, closed or clicked.
