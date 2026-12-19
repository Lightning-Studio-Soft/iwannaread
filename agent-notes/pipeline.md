# Pipeline, OCR and translation
Read before working on iwr-pipeline (`iwannaread run`), OCR (iwr-vision, ort), translation (iwr-translate, prompts, engines), models or game glossaries.

## Pipeline threads and latency

Reports: `docs/phase1/{capture,vision,translate,bus,store-models,pipeline}.md`. Evidence lives in `docs/verification/phase1/<crate>/`.
- Threads: capture (backend + change gate), OCR (worker), translation (Tokio). Outputs are `PipelineOutput`s, the app turns them into `OverlayInput`s; overlay events come back as `PipelineEvent`s. `Pipeline::start_with_source` takes any `CaptureSource` (the headless test in `crates/pipeline/tests/fake_capture.rs` plays scripted frames).
- **Capture never waits for OCR** (`ocr::slot`): one settled job waits, and a newer one replaces it (`stale_reads` in the summary, `ocr_skip` "stale" in the log). A read is new text when its whole text differs from the previous read's (`iwr_vision::fusion::text_changed`), not line by line: 「うん。」 after 「うん、行こう。」 is new. A resume forgets what counts as shown (`Job::resume`).
- **Report timings since 2026-12-02:** `translate_ready` means lines are being translated; with an online engine it no longer waits for OPUS-MT, so it comes 3–9 s earlier and `iwr-pipeline-report` times lines from there. A line before `tier0_ready` had no stand-in, so a slow engine there is not cut off at `fallback_after`: compare first lines with older runs knowing that. `translate_ready.translator` still names `engine+fallback:opus-mt`; `stand_in_loading` says the stand-in was still loading (agent-notes/pipeline.md "Stand-in answers").
- Latency is measured on `CLOCK_MONOTONIC` across processes: the stimulus logs `line_shown`, the pipeline emits debug events (`IWR_DEBUG_EVENTS=file:…`), and the overlay emits `overlay_presented` on its first redraw after new text. `iwr-pipeline-report vn|area DIR` turns a run into the budget table and checks.
- **Per-span times:** `IWR_SPAN_LOG=FILE` makes `iwannaread` append one JSON line per closed `iwr_core::spans` span (`dur_ns` creation to close, `busy_ns` entered; `iwr_pipeline::span_log`, independent of `RUST_LOG`); `iwr-pipeline-report spans FILE [--budget JSON]` gives p50/p95. `overlay.present` marks the present call and measures about 0; `translate` is wall time with busy 0 (the stream is polled outside it). `scripts/e2e/latency.sh` wraps it (docs/phase2/quality.md "Latency").
- `iwr-stimulus --cjk-font` draws with Noto Sans CJK. Without it the release binary got a pixel fallback font in the harness, whose kana the tiny detector splits or misses.
- Never run two pipeline runs at once: each pins the app to CPUs 0-3 (`taskset`), so they would measure each other. Record `/proc/loadavg`; another user's load once pushed one OCR read from 40 to 167 ms.
- Commands: `scripts/e2e/pipeline.sh`, `pipeline-all.sh` (displays 201–209), `pipeline-live.sh` (agent-notes/testing.md "Commands", "Live runs").

## Debugging reads

- `IWR_PIPELINE_DUMP=DIR` writes every region OCR read as a PPM: a window capture's pixels, so the game without the overlay.
- **A folder of frames as the card:** `--capture card:frames:DIR` (`crates/app/src/frames.rs`, 30 fps, looped; symbolic links make a playlist). `IWR_FRAMES_LOG=FILE` logs each change of picture with `mono_ns`, and every overlay log line carries `mono_ns` too, so `scripts/e2e/mirror-timing.jq` times how long old translations stayed after the picture changed. `scripts/e2e/mirror.sh 131 <out> [FRAMES_DIR]` tests it. Game footage stays under `.cache/`.
- **Replay a card's footage through the real pipeline:** `cargo run --release -p iwr-pipeline --example replay -- DIR --fps 30 --seconds 40 --out OUT`, then `scripts/replay/summary.sh OUT` (reads, relayouts, requests started and cancelled, live frames, text moves). `IWR_ECHO_DELAY_MS=800` makes the echo translator as slow as Claude, which cancellation bugs need. `scripts/replay/animate.sh` animates a screenshot into a noisy clip. Recording a card: agent-notes/machines.md "Real KDE desktops".

## OCR

- **OCR keeps a line only at recognizer confidence 0.6 or more** (`ocr::MIN_CONFIDENCE`). Logo art read as text scored 0.10–0.56; no transcribed line of real game text scored below 0.6.
- **Subtitle mode leaves UI labels out of a Japanese line** (`layout::split_labels`): a line with no Japanese that is neither stacked with a Japanese line (`group_lines`) nor on its row is a label (a quick menu's "Auto Skip Log Save Load Menu" was joined to every line, and dedup dropped the lines as alike). Mixed lines, words boxed apart in a sentence and an English speaker name stay; a read with no Japanese stays whole. Labels are remembered per region, so a read of only them is no line. Tests: `layout::tests`, `fake_capture.rs` `ui_labels_and_an_empty_region_are_not_lines`; docs/phase2/minigames.md "Found".
- **Subtitle mode shows no line with no Japanese and one letter or digit at most** (`ocr::too_little`): bokeh read as `•8.` scored 0.88. Area mode keeps such reads (it draws nothing without Japanese).
- **The self-OCR guard filters only captures that can see the overlay** (output capture). Through a window or a capture card, a line that matches a drawn translation is the game's own: English menu labels translate to themselves.
- **ort:** in 2.0.0-rc.13, `Session::run` takes `&mut self`, so share sessions behind a `Mutex`. `TextReader::read` is 20–50 ms of blocking CPU: run it on a worker thread. OCR boxes are relative to the crop; add the region's origin.
- ONNX Runtime version, `ort` features and thread settings: AGENTS.md "Dev environment".

## OCR on the GPU

[`docs/phase2/ocr-gpu.md`](../docs/phase2/ocr-gpu.md):
- It runs through ONNX Runtime's WebGPU provider (Dawn over Vulkan). nixpkgs' ONNX Runtime has no WebGPU, so the dev shell and the Nix package read on the CPU. The Flatpak ships Microsoft's 1.27.0 WebGPU build (`packaging/flatpak/onnxruntime-webgpu.yml`).
- Time it with `crates/vision/scripts/webgpu-bench.sh`. A binary linked against nixpkgs' 1.27.1 cannot load 1.27.0 (symbol version `VERS_1.27.1`), so the script links against the wheel's library itself.
- **Ask for WebGPU only where Vulkan lists a GPU** (`gpu::ocr_on_gpu`). Without one, ONNX Runtime 1.27.0 falls back to the CPU but dies at exit (SIGSEGV in `ReleaseEnv`, from `ort`'s `.fini_array` hook).
- Let it warm up for a few reads before timing it: new input sizes compile shaders.
- This machine's GPU: agent-notes/dev-env.md "GPU".

## Models

- `models.toml` is the source of truth. `cargo run -p iwr-models -- check-licences` runs in CI, and `check-remote` re-checks every entry against Hugging Face.
- Tests find models in `$IWR_MODELS_DIR`, else the nearest `.cache/models`, so worktrees use the main checkout's cache. `IWR_REQUIRE_MODELS=1` turns "skipped" into a failure.
- `Xenova/opus-mt-*`'s `tokenizer.json` is broken: use `source.spm` with `vocab.json`.
- **Downloaded models** go in `.cache/models/<owner>__<repo>/`, one line per file in `.cache/models/MANIFEST.tsv` (repo, revision, file, size, sha256). Pin Hugging Face downloads to a commit: `https://huggingface.co/<repo>/resolve/<sha>/<file>`.
- Licence rules: AGENTS.md "Conventions"; meikiocr's LGPL-3.0 weights are licence-compatible, and bundling them is still a product decision. What packages download on first use: agent-notes/packaging.md "Packaging: what to know".

## Shown blocks

- **A shown block's text is watched on every frame** (`crate::probe`): its ink in the read frame against each new frame; when 60% of it flipped, `Command::BlocksGone` hides it at once and the tracker drops it. One reported gone but read again in place is `Shown::noisy` and no longer watched. Only for captures that cannot see the overlay.
- **A translation is drawn no larger than the original's line** (`BlockIn::line_height`, `TEXT_PER_LINE`), in a box grown from the original only as far as the text needs (`Overlay::place`). `ctl status` gives each block's `original` box and `line_height`.
- **A new area resends every block** (`Shared::area_epoch`): the overlay drops its blocks with a new area, and the pipeline otherwise sends nothing while the text is unchanged. The same area again keeps the overlay's blocks (`fake_capture.rs` `a_new_area_sends_the_same_blocks_again`, `close.sh`).

## Area mode

**Area mode translates per text, not per read** (`translate.rs`, `track.rs`; found on a real card, `docs/phase2/capture-card.md "Real hardware"`):
- blocks are tracked across reads (same place, nearly the same text): they keep their place and translation, and a read that changes nothing sends nothing;
- each new text is asked for once (`AreaState::pending`) through `TranslationSession::translate_block`, which no newer generation cancels; a superseding gate there re-asked and cut off the same labels every second;
- text with no Japanese is not drawn in area mode.
- the area keeps its offset from the game window's corner when the window moves (`capture.rs` `place`, as the overlay moves it); the overlay's echo of the moved area is the same area, so nothing is read again.
- Speaker pairing: `layout::speakers` decides which block is a line's speaker; `blocks_sent` logs the pairs as `speakers`. **A speaker is horizontal** (height at most 1.5 × width): a vertical column's height counts as its line height and reached a manga caption 230 px below, so the column was taken for its name and never translated (`a_vertical_column_is_never_a_speaker`).
- **A block grows over its own line only** (`layout::ink_extent`, `docs/phase2/ink-extent.md`): the detector's box can stop short and OCR can miss a line's end, so the block grows over text-coloured ink, but a column counts only if the pixels around it (half a line height each side, the line's rows) are at least 25% fill (`INK_FILL_SHARE`), and no side grows past the larger of 6 line heights and 0.75 of the box's width (`INK_REACH_LINES`, `INK_REACH_WIDTH`). Without the fill guard a menu's white text colour, all over the art beside its buttons, carried the block 787 px wide (`a_block_does_not_grow_over_artwork_beside_its_plate`; the lyric tail and the hint block tests keep the growth). Limits: a button's dark margin and outline still count as its own, and text straight on artwork has no plate to test.
- Vertical (tategaki) text: `layout::group_text` joins columns of similar width (`COLUMN_WIDTHS`, 0.6; a ruby column is about a third) right to left into one block; its `line_height` is the column width, it is centred, gets no `ink_extent`, and carries `vertical` to the overlay (`place_vertical`: English wrapped to the columns, widened across the bubble). e2e `scripts/e2e/manga-vertical.sh`.

## The change gate's settle

**Quiet is judged on when frames were drawn, and a stall is not quiet** (`iwr_vision::gate`, docs/phase2/followups.md):
- a frame drawn `settle` after the last change (100 ms area, 150 ms subtitle), still unchanged, settles; the time is `Frame::timestamp` (`observe_at`), not arrival, and an idle repeat's old time proves nothing;
- a source drawing more often than `settle` (median of the last 9 intervals) that sends nothing needs `stall_grace` more by the clock (250 ms, `run --stall-grace MS`, 0 = the old clock-only settle): at load 40–70 one late game frame in a typewriter pause read half a line;
- the cost: up to one frame interval for a game that keeps drawing; `stall_grace` for one that stops drawing when its line is out.
- Tests: `gate::tests`, `capture::settle_tests` (fails on the old gate).

## A line typing out

**A line typing out is asked for once, whole** (`track::typing`, `translate::after_typing`, `PipelineConfig::typing_wait`, 350 ms). A block that grew since the last read, ends in a comma or an open bracket, or is dialogue-length (more than 12 glyphs) without ending a sentence waits until it stops changing; one that ends a sentence goes at once, and so do labels. A read that extends the shown text by two or more glyphs is new text, not OCR noise (`track::grew`), and an older read handled after a newer one is dropped (`read_stale`).

## Read on press

`advanced.read_on` / `--read-on changes|presses|shortcut` (docs/phase2/read-on-press.md):
- **Gating:** with `presses` or `shortcut`, `capture::Loop::settle` reads a settled change only within `PRESS_WINDOW` (3 s) of a press or `Control::ReadNow`; others log `settled_unread`. Reading also starts armed, so the line on screen is read once.
- **The watcher** is `iwr_bus::press::watch(backend, handle, sink)`: the X11 one (`x11-xinput2`) only for the `x11` capture backend on an X11 session; on Windows Raw Input (`windows-rawinput`, `winpress.rs`) for any window capture (the handle is the `HWND`). Raw Input with `RIDEV_INPUTSINK` needs no hook in the input path: never switch it to `WH_*_LL` hooks. Anything else logs `press_watch` `watching:false` with the reason, and reads on changes.
- **Read-now:** `ctl read-now`, `Command::ReadNow`, and the `retranslate` hotkey all end in `PipelineEvent::ReadNow`.
- **Never log which key:** a press is `Press::Key` or `Press::Click`. Keep it so; `read-on-press.sh` greps the logs for keycodes.
- **Test:** `scripts/e2e/read-on-press.sh x11 301 OUT` (start picom, or the root screenshot is black under the GL game) and `read-on-press.sh sway 302 OUT`. xdotool's XTEST presses make real raw events.

## A capture card in the pipeline

- **A capture card's mirror is live:** `PipelineOutput::LiveFrame` up to 30 fps, `V4l2Options::every_frame` (the change check alone passed 4 fps), no stills per read; the overlay takes block backdrops from the live picture when blocks arrive.
- **A capture card is retried** every 2 s while it cannot be read and after it stops, with the reason sent as `Command::CardTrouble` (diagnosed from sysfs: `iwr_capture::v4l2::sysfs::usb_power`). Test it with `Pipeline::start_with_card_opener`.
- For an external source the pipeline sends `External { width, height }` instead of `GameRect`, sends no `SourceRect`, and hands the overlay whole frames (agent-notes/app.md "External sources").
- The card itself: agent-notes/capture.md "Capture cards (V4L2)".

## Stand-in answers

**A stand-in answer is provisional** (area mode): when tier 0 answers for a failed or slow primary, the overlay gets a notice, and the primary alone is asked again while the text is on screen (`retry_stand_in`). Test translators go in through `TranslatorChoice::Custom`. The notice follows the stand-ins on screen (`sync_notice`): one that left before it was replaced no longer keeps the notice up.
- **A failed block with no stand-in is asked again the same way** (`ask_again`: without OPUS-MT, every engine error). A static screen sends no new read, so nothing else would ask; the screen is done at once, the original showing meanwhile.
- **Lines never wait for the stand-in** (`translate.rs` `LateStandIn`, `load_stand_in`): with an online engine, OPUS-MT loads and warms up on its own task after the job loop starts, and stands in from `tier0_ready` on. Until then the engine answers alone: a failure shows as it does without OPUS-MT (subtitle error, area `ask_again`). Only OPUS-MT as the engine is loaded and warmed before `translate_ready`; Echo and `Custom` never load it. A test stand-in that loads late: `CustomTranslators::stand_in_ready` (`fake_capture.rs` `lines_do_not_wait_for_a_stand_in_still_loading`).
- **The engine's pre-warm runs on its own task** (`prewarm`, `TranslationSession::start_scene`): on a black-holed network it takes up to a minute, and lines are translated meanwhile. `translate_ready` comes before the pre-warm ends; `prewarm`/`prewarm_failed` log when it does.
- **A test whose second frame must come after the first is read** gates it (`Scripted::gated` in `fake_capture.rs`): under load averages of ~100 the first read came after the second frame's time.

## The translation memory

- **Engines have a quality tier** (`iwr_translate::Tier::of(id)`: OPUS-MT and echo < DeepL < every model and unknown translator). An entry from a lower tier than the engine in use is no hit (`TranslationMemory::get_if`): the engine is asked, and its answer replaces the entry. The schema is unchanged: the tier comes from the stored `provider`.
- **Never kept:** stand-in answers, unfit answers, and answers cut off at the output limit (`FormatIssue::Truncated`, Anthropic `max_tokens`, OpenAI-compatible `length`: shown, logged as `truncated_answer`, and kept out of block D too).
- **Every call runs off the runtime's two worker threads** (`tm_lookup`, `Ctx::remember`: `spawn_blocking`): a hit is a write that waits up to 5 s for another writer. Area mode looks up a read's keys before locking the area (`tm_wanted`).

## Translation prompts

- **Text with no kana or kanji is shown as read by every engine** (`iwr_translate::has_japanese`; a lone `・` doesn't count). OPUS-MT invents sentences for it, and Claude answered English menu labels with requests for "the Japanese line".
- **The system prompt is for dialogue first.** On-screen text (menus, titles, notices) and 「」 without a name confused Claude into describing lines. Check prompt changes with the live screen-text test (`live_screen_text.rs`, 20 real screen texts: `set -a; . ./.env; set +a; nix develop -c cargo test -p iwr-translate --test live_screen_text -- --ignored --nocapture`) and the live VN chrF (`crates/translate/scripts/live-openrouter.sh`). The chrF varies by about ±0.8 between runs on 20 lines.
- **The system prompt follows the target language** (`iwr_translate::prompt::system_prompt_for`, `crates/translate/src/prompt.rs`): English instructions that name the language ("Always respond in Spanish: …"), with that language's register rules (tú/usted, tu/vous, du/Sie, ты/вы, gender agreement), examples of a reply in it, and the honorific policy in its terms. `ContextEngine::set_target` (the session's `with_languages` calls it) rewrites block A, drops block D (its answers are in the old language) and keeps the source note; a hand-built request with no context gets the prompt for `TranslationRequest.target` (`Context::for_target`).
  - **The English prompt is frozen.** `SYSTEM_PROMPT` (and the DROP variant) must stay byte for byte what `crates/translate/tests/data/system_prompt_en_{keep,drop}.txt` hold, or the cassettes, prompt caching and the MT and CER gates change under you; the template in `prompt.rs` must reproduce them (`the_english_prompt_is_byte_identical_to_the_original`). Change English only on purpose, with the goldens, and re-record.
  - **Names:** the glossary (`JP | EN | notes`) and the `(New terms: …)` notes stay English whatever the target, so they stay a stable protocol. Latin-script targets keep a name's Latin spelling exactly and translate ordinary words in an entry; Russian writes names in Cyrillic by the Polivanov system (one fixed rule, so a name is the same every time), and the honorifics as -сан, -кун, -тян.
  - **The scene summary prompt stays English** (internal context, never shown); it holds target-language translations as its "source → translation" lines.
  - **The cleaner knows the target's quotes:** `«…»` (also with a space inside), `»…«` and `„…“` wrap like `"…"` (a French answer arrived as « … » before).
  - **The built-in engine writes English only** (OPUS-MT): with another target the pipeline says so in the overlay (`built_in_target` in the log) and never stands in for an AI engine (`stand_in_dir`), so an English line is never shown under a Spanish setting; Settings' language row names the limit under the built-in engine.
  - Live check: `scripts/qa/live-langs.sh <lang> <display> <out> [model]`, then `live-langs-check.py` (docs/phase2/release-qa.md "Live AI in every target language").
- **Short area blocks carry the rest of their screen** (labels of 12 characters or fewer; `Segment::screen`, sent as a self-explaining `<screen note="…">` block before the label), because a screen's blocks are translated side by side. The system prompt does not mention it, so dialogue requests are unchanged.
  - Test a wording over 10 rounds, with the blocks in the pipeline's order (`live_screen_text.rs`, `screen_labels`). A 2-round run passed a wording that failed 10 of 10 in the real order.
  - An example in the prompt taken from the test screen leaked into every block of that screen.
  - A `(… / …)` list in parentheses got a line starting with "-" read as part of the list.
  - On 2026-10-15 the old prompt's live VN chrF alone spanned 52.9–59.7 in four runs. On such a day, alternate the variants and run each several times.

## OpenRouter and local models

- **Give non-streaming OpenRouter requests at least 1024 `max_tokens`.** Haiku 5.5 with reasoning effort low once spent all 400 on reasoning and returned `content: null` with `finish_reason: length`.
- Sugoi-14B for `--translator llama`: start llama.cpp's `baseline|managed|packaged|killed|nogpu|smallgpu|ollama|ollama-tags|server|edges|setup|hf|hf-oauth|hf-real <display> <dir>` (`nogpu` also runs Hy-MT3 1.8B for real on the processor; `ollama-tags` pulls `gemma4:e4b-it-qat` into `/data/iwannaread/ollama` and needs `OLLAMA_IGPU_ENABLE=1`, or Ollama drops the iGPU and E4B times the speed check out on the CPU). Private Ollama: as `spikes/ttft/scripts/llama-server.sh` does, with the model path of the main checkout's `.cache/models` (worktrees have none).
- **A local model on a user's PC:** `scripts/remote/local-model.sh` (llama.cpp's official Vulkan build plus a GGUF, a systemd user service on 127.0.0.1:18473, no root; `slots N`, `status`, `bench`, `uninstall`). Gemma 4 12B needs thinking off (the llama.cpp preset sends it) and `--swa-full --ctx-checkpoints 0`. Two slots let a screen's lines translate together (`scripts/remote/slots-test.sh`).
- **llama-server on Windows and macOS** is not packaged: `Manager::bring_up_managed` calls `iwr_local_ai::runtime::ensure` when `find_server` finds nothing (progress: `Manager::engine_progress`), which downloads llama.cpp's official asset (pinned in `packaging/llama-cpp.toml`, named again in `crates/local-ai/src/runtime.rs`; `llama-pin.sh check` compares them) into `<data dir>/iwannaread/llama/<tag>/`, and `server::find_server` finds it there. Windows keeps the server in a kill-on-close job object; macOS has no parent-death signal, so a pid file lets the next start end a leftover. Native proof: `cargo test -p iwr-local-ai --test native_engine -- --ignored --nocapture` on each machine, `cargo test -p iwr-pipeline --test tier0_native -- --ignored --nocapture` for OPUS-MT (docs/phase3/engines.md).
- The user's model choice and per-family request settings: agent-notes/app.md "First-run setup".

## Game glossaries

Report: `docs/phase2/glossary.md`.
- **Where they live:** built-in glossaries are TOML in `crates/store/glossaries/`, embedded with `include_str!`, so rebuild after editing one. The user's own go in `$XDG_CONFIG_HOME/iwannaread/glossaries/<id>.toml`.
- **How to use one:** `iwannaread run --glossary <id|file>`, or `ctl setting glossary <id|none>`. `scripts/vm/kde/console.sh` takes `IWR_GLOSSARY` (an id, or a `.toml` path in the repo).
- **OPUS-MT has no prompt:** the glossary reaches it by substitution. `Context::line_terms` holds every entry in the line, even one not yet in block B. Test new terms against the real model before shipping them: it kept a character's name (once a letter was corrected) and "microphone", but rewrote "mic" as "music".
- **`also_a_word`:** mark a name that is also an ordinary word (灯, 湊, 零). Otherwise OPUS-MT puts the name into every lyric that uses the word.
- **Speaker pairing in area mode:** `layout::speakers` decides which block is a line's speaker; `blocks_sent` logs the pairs as `speakers`.
- **The live LLM check:** `set -a; . ./.env; set +a; cargo test -p iwr-pipeline --test fake_capture live_glossary_names -- --ignored --nocapture`. It costs about $0.001, and the key never leaves the environment.

### Local AI engine (`crates/local-ai`, `crates/app/src/local_ai.rs`)

- Report and evidence: `docs/phase2/local-ai.md`, `docs/verification/phase2/local-ai/`. Three ways (`Way::Managed|Ollama|Server`) behind one `Manager`; config kind `local-ai`, the old `engine = "local"` loads as "a server I run".
- Test hooks: `IWR_LLAMA_SERVER` (binary), `IWR_LOCAL_AI_DEVICES=<file>` (fake `--list-devices` output). Unit tests use the `fake-llama` example (directives in the "model" file: `startup_ms`, `die_after_ms`, `die_first_only`, `alias`, `answer`, `no_models`); it writes the flags it was started with to `<model>.args`.
- **No usable graphics card (ADR 0004, amended 2026-12-05)**: `devices::place(devices, file_name, bytes)` decides. With a card: the memory check, `-ngl 999`. With none (an empty `--list-devices`, or only a software renderer): a model whose entry in `crates/local-ai/data/models.toml` has `cpu_ok = true` (Hy-MT3 1.8B, matched by file name) runs on the processor (`server::Spec::on_processor`: `--device none -ngl 0 -t N`, `N = clamp(threads - 1, 2, 4)` so one core stays for OCR and the game; `Status.on_processor`, `ctl status` `local_ai.on_processor`), and any other file is refused with "this PC has no graphics card, and only Hy-MT3 1.8B runs without one (on the processor)" (no Try again). The speed check's "slow" warning (line p50 over 1.5 s) applies as ever; under load 40 to 70 on 4 cores it reads 2 s. To add a model that is fine without a card, set `cpu_ok` in models.toml, never an id in code. A card that is too small for the model is still refused ("needs a graphics card with ..."): it is not "no card".
- **Ollama suggestions**: `known::ollama_tags(devices)` gives the official tags (`ollama_tag` in models.toml: `gemma4:e4b-it-qat`, `gemma4:12b-it-qat`, `gemma4:26b-a4b-it-qat`) that fit by the same memory rule, best first; none with no card or for Hy-MT3 (it has no official tag). Settings shows them under the Ollama way ("Suggested for this PC": the command to run, or "Use" once Ollama lists the tag); the app does not pull. They are not in `ctl status` (that is `overlay.rs`).
- e2e: `scripts/e2e/local-ai.sh baseline|managed|packaged|killed|nogpu|smallgpu|ollama|server|edges|setup|hf|hf-oauth|hf-real <display> <dir>`. Private Ollama: `nix build --builders "" nixpkgs#ollama-vulkan`, `OLLAMA_HOST=127.0.0.1:19411`, `OLLAMA_MODELS` under `/data/iwannaread/local-ai/`; never the user's own Ollama on 11434. `wait_until N cmd` re-runs `cmd` each time: pass a function, never `test "$(...)"` (expanded once, it waits the whole timeout).
- Ollama thinking off: `reasoning_effort: "none"` on `/v1` (`OpenAiCompatConfig::ollama`), or `think:false` on `/api/chat`.
- **Hugging Face (part 2)**: `iwr_local_ai::hf` (search, repo files, what fits), `hf_get` (download, manifest, remove, free-disk check), `hf_auth` (PKCE, device code, refresh). Search is `GET /api/models?filter=gguf&sort=downloads&search=`; a repo is `GET /api/models/<repo>?blobs=true`, whose `sha` pins the commit and `siblings[].lfs.sha256` is the hash every download is verified against. Files land in `<models dir>/hf/<owner>--<name>/<commit>/<file>` (the `iwr-models` downloader: `.partial`, Range resume, 429 backoff); `<models dir>/hf-downloads.jsonl` has one line per file (repo, rev, file, group, size, sha256, path). Under 2 GiB free after the download, nothing starts. Split `-0000N-of-0000M` files are one choice; `mmproj` and `imatrix` files are not offered.
- **Hugging Face sign-in**: a pasted token or the OAuth tokens live in the keyring (`huggingface`, `huggingface-refresh`), never in a file or log, and `Secret`/`Token` print as `<redacted>`. OAuth is PKCE S256 with a loopback redirect `http://127.0.0.1:<port>/callback` and scopes `openid profile gated-repos`, plus the device-code flow as the fallback. The OAuth client id is iwannaread's own public app (`hf_auth::DEFAULT_CLIENT_ID`, registered on huggingface.co 2026-12-05; redirect `http://127.0.0.1/callback`, scopes `openid profile gated-repos`, token lifetime 8 hours). `IWR_HF_CLIENT_ID` or `advanced.hf_client_id` replace it; an empty value hides the OAuth buttons (the `hf` e2e part does that).
- **Hugging Face test hooks**: `IWR_HF_ENDPOINT` (a mirror instead of huggingface.co), `IWR_HF_MEMORY_KEYRING=1` (in-process keyring, for sessions without Secret Service), `IWR_BROWSER=<program>` (gets the sign-in URL instead of the desktop portal), `IWR_MODELS_DIR`. `cargo build -p iwr-local-ai --examples` then `crates/local-ai/examples/fake-hf` serves a mirror (`DIR/api/search.json`, `DIR/api/models/<owner>/<name>.json`, `DIR/files/<owner>/<name>/<path>`, `DIR/fake.json` re-read per request: `gated`, `token`, `client_id`, `rate_limit_first`, `chunk_ms`, `device_pending`, `deny`; `/__stats`). Its fixtures are recorded real answers in `crates/local-ai/tests/data/`. Build the examples before `cargo test -p iwr-local-ai --test hf`.
- e2e parts `hf` (mirror: token, search, files, download, the model runs, Remove, sign out), `hf-oauth` (PKCE and device code against the fake server), `hf-real` (one real fetch from huggingface.co; needs the network, downloads 397 MB to `/data/iwannaread/local-ai/e2e-models`).
