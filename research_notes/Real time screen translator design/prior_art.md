# Prior Art & Competitive Landscape: Real-Time Screen / Game / VN / Manga / Book Translators (as of 2026-10-08)

Method note: compiled 2026-10-08 from primary sources (GitHub READMEs, source files, `releases.atom` feeds, issues, official docs, vendor blogs, Hugging Face model cards, community guides such as vnclub.org and learnjapanese.moe, Linux forums). Repo metadata (stars, last push, license, archived flag) was pulled from the GitHub REST API on 2026-10-08 unless noted. **Reddit could not be read**: the search tool returns "domains not accessible to our user agent" for reddit.com, and unauthenticated JSON requests get an HTML block page. User-complaint evidence therefore comes from GitHub issue trackers, vnclub/learnjapanese.moe guides and the Garuda/EndeavourOS Linux forums. WebFetch summaries of GitHub release pages twice gave the wrong year, so release years were re-checked against `releases.atom` feeds or PyPI upload times.

---

## Q1. Catalogue: what exists, how is each tool built, and what does each teach us?

### Takeaway
The field splits into six families:
- **Text hookers**: LunaTranslator, Textractor and forks, Agent, and VNR (now dead).
- **Continuous OCR screen translators**: Translumo, UGTLive, newer LLM/VLM tools, and Sugoi Lens.
- **One-shot OCR utilities**: ScreenTranslator, Capture2Text, Crow, PowerToys Text Extractor, NormCap.
- **Japanese-learner OCR/popup tools**: owocr, GSM, meikipop, YomiNinja, JL, mokuro.
- **Offline manga/image translators** that inpaint and re-typeset: manga-image-translator, comic-translate, Koharu, BallonsTranslator.
- **OS-native features**: Google Lens and Circle to Search, Windows Live Captions, Apple Live Text and the Translation framework.

LunaTranslator is the feature leader, but it is Windows-only. Nobody combines continuous LLM translation, a polished movable or in-place overlay, and first-class Linux Wayland, gamescope and macOS support.

### Cited Findings

#### Status snapshot (GitHub API, 2026-10-08)

| Project | Stars | Last push | License | Status |
|---|---|---|---|---|
| LunaTranslator | 13,633 | 2026-10-07 | GPL-3.0 | very active |
| Textractor (Artikash) | 2,699 | 2024-03-15 | GPL-3.0 | upstream dormant |
| Textractor (Chenx221 fork) | 120 | 2026-09-27 | GPL-3.0 | active |
| GameSentenceMiner | 865 | 2026-10-07 | GPL-3.0 | very active |
| meikipop | 681 | 2026-10-05 | GPL-3.0 | active, created 2025-07-28 |
| owocr | 302 | 2026-06-03 | GPL-3.0 | |
| manga-ocr | 2,799 | 2026-07-19 | Apache-2.0 | |
| mokuro | 1,744 | 2026-07-20 | GPL-3.0 | |
| ScreenTranslator | 1,297 | 2026-09-02 | MIT | |
| UGT (original) | 144 | 2026-08-16 | NOASSERTION | |
| Game2Text | 298 | 2023-09-19 | Apache-2.0 | |
| Crow Translate (GitHub) | 1,969 | 2024-07-04 | GPL-3.0 | **archived** |

Sources: [LunaTranslator](https://api.github.com/repos/HIllya51/LunaTranslator), [Textractor](https://api.github.com/repos/Artikash/Textractor), [Chenx221 fork](https://api.github.com/repos/Chenx221/Textractor), [GSM](https://api.github.com/repos/bpwhelan/GameSentenceMiner), [meikipop](https://api.github.com/repos/rtr46/meikipop), [owocr](https://api.github.com/repos/AuroraWright/owocr), [manga-ocr](https://api.github.com/repos/kha-white/manga-ocr), [mokuro](https://api.github.com/repos/kha-white/mokuro), [ScreenTranslator](https://api.github.com/repos/OneMoreGres/ScreenTranslator), [UGT](https://api.github.com/repos/SethRobinson/UGT), [Game2Text](https://api.github.com/repos/mathewthe2/Game2Text), [Crow](https://api.github.com/repos/crow-translate/crow-translate).

#### A. Text-hooking VN translators

**LunaTranslator (HIllya51)**: the current feature leader
- **Scope.** A Windows VN/game translator with HOOK, OCR and clipboard inputs. It also offers:
  - hooking inside emulators
  - "embedded" in-game translation for some titles
  - TTS, MeCab furigana, AnkiConnect and Yomitan integration
  
  It is GPLv3 with about 5,000 commits. [Source](https://github.com/HIllya51/LunaTranslator); [docs](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/index.md)
- **Release cadence.** v12.0.0 shipped 2026-10-03, v12.0.0.1 on 2026-10-05 and v12.0.1 on 2026-10-06. Frequent v10.17.1.x releases came out in September 2026. [Source](https://github.com/HIllya51/LunaTranslator/releases.atom)
  - v12.0.1 added Index-Translate 2B/9B GGUF models, more Vita3K hooks, and a fix for frameless-window hit-testing on mixed-DPI multi-monitor setups. [Source](https://github.com/HIllya51/LunaTranslator/releases)
- **Platforms.** Windows 10 1803+ and 11, x64. Legacy Win7 x64 and WinXP x86 builds are "more prone to false positives from antivirus software". There is no native Linux or macOS build. [Source](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/README.md)
- **Hook engine.** The engine is LunaHook, which now lives in-repo at `src/NativeImpl/LunaHook` and is split into an injected DLL and a host. [Source](https://github.com/HIllya51/LunaTranslator/tree/main/src/NativeImpl/LunaHook)
  - It has about 451 engine source files for 32-bit and 46 for 64-bit.
  - It has emulator modules for PCSX2, PPSSPP, RPCS3, Ryujinx, Vita3K and yuzu. [Source](https://github.com/HIllya51/LunaTranslator/tree/main/src/NativeImpl/LunaHook/LunaHook)
  - The old standalone `HIllya51/LunaHook` repo now returns 404.
  - A third-party Node wrapper exists. [Source](https://github.com/zzxdt/node-lunaHook)
  - Emulator support list: NS (Eden, Citron, formerly yuzu), PPSSPP ≥1.15, Vita3K, PCSX2, RPCS3. [Source](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/emusupportlist/all.md)
- **OCR engines.** [Source](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/useapis/ocrapi.md)
  - Built-in local engines:
    - PaddleOCR on onnxruntime: PP-OCRv5_mobile is the default; v5_server and v6 tiny/small/medium are optional downloads.
    - Windows SnippingTool OCR (OneOCR).
    - Manga-OCR, which is "poor on horizontal text".
    - WeChat/QQ OCR.
    - WindowsOCR and Tesseract5, both marked "not recommended".
  - Online engines: Baidu, Tencent, Youdao, Volcano, Xunfei, Google Vision, OCR.space.
  - Any vision LLM can be used through the generic LLM interface.
- **Overlay and window UX.** [Source](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/alltoolbuttons.md)
  - A frameless translation window with mouse click-through. Click-through is suspended near the toolbar.
  - One-click zero-opacity background and an auto-hiding toolbar.
  - "Bind to window": the window follows the game, unpins when the game loses focus, and includes built-in Magpie scaling.
  - Newer Chinese docs describe an optional translation overlay drawn *inside the OCR box*: [Source](https://github.com/HIllya51/LunaTranslator/blob/main/docs/zh/ocrparam.md)
    - Multiple boxes are handled independently.
    - Capture exclusion uses the OS mechanism on Win10 2004+; on older versions the overlay is hidden during capture.
    - Background colour can be auto-sampled.
- **Local API.** An HTTP/WebSocket server exposes `/api/ws/text/origin`, `/api/ws/text/trans`, `/api/translate`, `/api/ocr`, `/api/tts` and `/api/mecab`. [Source](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/apiservice.md)
- **Embedded translation.** It pauses the game thread inside the text function, waits for the translation, then rewrites memory. Slow MT therefore causes stutter, which is why there is a timeout. Font and charset fixes are needed. [Source](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/embedtranslate.md)
- **Perception.** vnclub calls it "more bloated than all of the other options, but may work when the others fail" and "controversial for stealing code from Agent and Textractor". [Source](https://vnclub.org/tools/)
- **Lesson.** The prompt-variable and glossary design, the WebSocket out, OCR-once-in-hook-mode and the in-box overlay are all worth copying. Its Windows-only web components (WebView2, QWebEngine) break under Wine (see Q6).

**Textractor (Artikash) and its forks**
- **What it is.** An "x86/x64 video game text hooker for Windows 7+ (and Wine)" based on ITHVNR. It auto-hooks many engines, accepts /H hook codes (most AGTH codes) and can search for hooks automatically. [Source](https://raw.githubusercontent.com/Artikash/Textractor/master/README.md)
- **Status.**
  - The last upstream release was v5.2.0 on 2022-01-31. [Source](https://github.com/Artikash/Textractor/releases.atom)
  - In April 2020 the author said he would do "minor bug fixes" only. [Source](https://github.com/Artikash/Textractor/releases)
  - There are 547 open issues, with new ones still arriving in October 2026 and no maintainer replies. [Source](https://github.com/Artikash/Textractor/issues)
  - **Effectively abandoned upstream.**
- **Chenx221 fork (branch x221Mod).** [Source](https://github.com/Chenx221/Textractor/releases.atom)
  - Active: "Textractor v260927" was released 2026-09-27.
  - Reportedly adds LLM and cloud translator extensions (DeepSeek, OpenAI, Claude, Gemini and others), "50+" engine hooks, Qt6, dark mode and a CLI. These details come from a summarized fetch and are approximate. [Source](https://github.com/Chenx221/Textractor/releases)
  - vnclub recommends it as "Best for most modern Windows VNs". [Source](https://vnclub.org/tools/)
- **Extensions.**
  - The ABI is a DLL that receives each sentence plus a `SentenceInfo` key/value array and can call `Skip()`. [Source](https://raw.githubusercontent.com/Artikash/Textractor/master/extensions/extension.h)
  - Shipped extensions: Bing, Google and DeepL translators; DevTools-driven DeepL, Papago and Systran; Copy to Clipboard; Extra Window; Lua; Regex Filter and Regex Replacer; Remove Repeated Characters, Phrases and Sentences; Thread Linker; Styler. [Source](https://github.com/Artikash/Textractor/tree/master/extensions)
- **Lesson.** Its hook-host → sentence pipeline → extension chain → WebSocket design is the de-facto ecosystem bus (see Q2).

**Agent (0xDC00/agent)** [Source](https://raw.githubusercontent.com/0xDC00/agent/master/README.md)
- A Frida + Electron "hooker with javascript" that uses per-game and per-engine JS scripts from an auto-updating script repo. Scripts cover yuzu, Vita3K, PPSSPP, RPCS3, Unity, MAGES and HCode.
- **Platforms.** [Source](https://github.com/0xDC00/agent/releases.atom)
  - A native **Linux build since v0.1.2 (2022-03-20)**.
  - Experimental macOS and "connect to remote frida-server (usecase: wine, vmware, emulator)" since v0.1.3 (2022-09).
  - Android through frida-server or Gadget.
- **Output.** Clipboard, WebSocket and a browser page at 127.0.0.1:9001.
- **Overlays.** An external desktop overlay, plus an in-game overlay for exclusive fullscreen made by injecting into the Discord overlay.
- **Status.** The last release, "v0.1.4+ Nightly (5/27/2024)", was updated 2024-05-31. It is **stale**: no release in 2025 or 2026. [Source](https://github.com/0xDC00/agent/releases.atom)

**Visual Novel Reader (VNR, jichi / sakuradite)**: abandoned
- The source survives as an archive at Artikash/VNR-Core (GPL-3.0, Python/Qt/QML/C++). [Source](https://github.com/Artikash/VNR-Core)
- Its modules show a very broad scope: [Source](https://github.com/Artikash/VNR-Core/tree/master/py/libs)
  - local MT (ATLAS, LEC, JBeijing, ezTrans, Dr.eye)
  - online MT (Google, Baidu, Naver, Microsoft, Systran, PROMT, Youdao, Excite)
  - TTS (SAPI, VOICEROID)
  - texthook, locale emulation, MeCab and EDICT
  - managers for terminology, forum, comments, OCR and TTS [Source](https://github.com/Artikash/VNR-Core/tree/master/py/apps/reader/managers)
- Users in 2020 reported freezes and failed hooks and moved to Textractor. [Source](https://community.wanikani.com/t/visual-novel-reader-adds-furigana-and-machine-translations-to-visual-novels/45482)
- sakuradite.com was unreachable on 2026-10-08.
- Its proper-noun placeholder trick survives in LunaTranslator. [Source](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/transoptimi.md)

**VNTranslator (fazx, itch.io)** [Source](https://fazx.itch.io/visual-novel-translator)
- Windows 10/11 x64, "name your own price", v0.9.0, "In development".
- Inputs: clipboard, TextractorCLI (it wraps Textractor), a Ren'Py script mode, and OCR.
- MT: Google, DeepL, Bing, Papago and custom. No LLM is mentioned.
- Has translation memory with pre-translation, import and export, a customizable overlay window, and JParser/Jisho add-ons.

**Legacy hookers (ITH, AGTH, ITHVNR)**
- Textractor is based on ITHVNR and keeps AGTH code compatibility. [Source](https://raw.githubusercontent.com/Artikash/Textractor/master/README.md)
- vnclub says ITHVNR has been "Replaced by textractor, but may work better with certain older games". [Source](https://vnclub.org/tools/)

#### B. Engine-level (in-game text replacement) translators

**XUnity.AutoTranslator** (MIT) [Source](https://github.com/bbepis/XUnity.AutoTranslator)
- Loads through BepInEx, MelonLoader, IPA or ReiPatcher. Supports Mono and IL2CPP (IL2CPP is "incomplete").
- Hooks UGUI, NGUI, TextMeshPro, IMGUI, FairyGUI and Utage text components.
- Caches translations in redistributable text files.
- Supports free and paid MT plus LLM endpoints (Ollama, ChatGPT).
- Waits **1 s before queuing** to detect changing (typewriter) text, and caps at 8,000 requests per session.
- 5.6.2 was released 2026-08-31. [Source](https://github.com/bbepis/XUnity.AutoTranslator/releases.atom)

**MTool** [Source](https://mtool.app/)
- Freemium, for Windows 7+ and Android 11+.
- Covers RPG Maker 2000 through MZ, Wolf RPG, Kirikiri, Ren'Py, TyranoBuilder and SRPG Studio.
- Works offline after the initial translation.

**Translator++ (Dreamsavior)**: a script-file translation GUI. The page fetched is an old early-development post; its current status is unverified. [Source](https://dreamsavior.net/translator-plusplus/)

#### C. Continuous / real-time OCR screen translators

**Translumo** (now `ramjke/Translumo`; `Danily07/Translumo` redirects there)
- About 5.8k stars, Apache-2.0. The original author stopped. Alexey Vekhov (ramjke, maker of the commercial Lookupper) took over and announced 1.0 on 2025-09-21. [Source](https://github.com/Danily07/Translumo); [Source](https://dtf.ru/software/4040522-translumo-1-0-obnovleniya-ekrannogo-perevodchika)
- **Releases.** v1.0.0 to v1.0.2 shipped 2025-09-13 to 15, and **v1.1.0 shipped 2026-09-22**. [Source](https://github.com/ramjke/Translumo/releases.atom)
  - v1.1.0 notes: "All three translators broke this year… Google moved its endpoint… DeepL went behind Cloudflare. Yandex now shows a captcha".
  - As a result, DeepL and Yandex now need official keys, and Papago, Tesseract and proxy support were removed. [Source](https://github.com/ramjke/Translumo/releases/tag/v.1.1.0)
- **Architecture.**
  - Windows-only WPF on .NET 8. [Source](https://github.com/ramjke/Translumo/blob/master/src/Translumo/Translumo.csproj)
  - Capture uses DXGI Desktop Duplication (`TryAcquireNextFrame(100ms)`) with a BitBlt fallback. [Source](https://github.com/ramjke/Translumo/blob/master/src/Translumo/Services/ScreenDXCapturer.cs)
  - OCR is Windows OCR plus EasyOCR (EasyOCR needs an NVIDIA GPU with CUDA 11.8, 8 GB RAM and 5 GB disk). An ML.NET model "score[s] each OCR result and selects the best one". [Source](https://github.com/ramjke/Translumo)
  - If 3 engines agree it returns immediately; otherwise it takes the highest score, with a minimum of 2.1. [Source](https://github.com/ramjke/Translumo/blob/master/src/Translumo.Processing/TranslationProcessingService.cs)
  - OCR covers only en/ru/ja/zh/ko; there are about 35 target languages.
  - Also includes Silero TTS, gamepad input and an Anki service. [Source](https://github.com/ramjke/Translumo/tree/master/src/Translumo/Services)
- **UX.**
  - Hotkeys: Alt+Q selects the area, `~` starts or stops, Alt+T hides the window. [Source](https://github.com/ramjke/Translumo)
  - Translations appear in a chat-style window that, since 1.0, can safely overlap the capture area. [Source](https://dtf.ru/software/4040522-translumo-1-0-obnovleniya-ekrannogo-perevodchika)
  - "Exclude from Capture" was added in v1.0.1. [Source](https://github.com/ramjke/Translumo/releases)

**UGT and UGTLive (Seth Robinson)**
- **Original UGT** (C++, Windows): [Source](https://github.com/SethRobinson/UGT); [Source](https://www.codedojo.com/?p=2426)
  - Ctrl+F12 takes a snapshot, sends it to Google Cloud Vision, then to Google Translate or DeepL. The translation is drawn over a frozen frame.
  - Dialog is translated as one block; menu items are translated individually.
  - Supports an HDMI capture-card "camera mode" for consoles, and gamepads.
  - About 1 to 2 s per image.
  - The last version was V0.74 Beta (November 2021).
  - PyUGT is a Linux/macOS Tesseract spin-off.
- **UGTLive** (rewrite): [Source](https://github.com/SethRobinson/UGTLive)
  - V1.28 released 2026-09-03, with releases every few weeks since November 2025.
  - **Requires Windows plus an NVIDIA RTX 20 to 50 series GPU with 8 GB+ VRAM.**
  - OCR: EasyOCR, Manga OCR, PaddleOCR, docTR, Windows OCR and GCV, with a Manga109 YOLO model for region detection.
  - LLMs: Ollama, llama.cpp, OpenAI, Gemini, OpenRouter, Anthropic, and Claude/Codex/Gemini CLI backends.
  - Overlay: an in-place overlay with "(fairly) accurate color detection", Passthrough (click-through), a separate Transcript window, and editable, movable overlays (v1.25).
  - Local LLM latency: about 6 s per screen on an RTX 5090, or about 3 s with Gemma 4 26B and thinking off.
  - Its own windows use `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`. [Source](https://github.com/SethRobinson/UGTLive/blob/main/src/WindowCaptureHelper.cs)
  - An unreleased "OpenAI All-in-One" snapshot mode sends the image to gpt-image-2 to redraw it translated. It is in the source only. [Source](https://github.com/SethRobinson/UGTLive/blob/main/src/OpenAIAllInOneImageService.cs)

**Sugoi Toolkit / Sugoi Lens (MingShiba)**: the most direct competitor for SteamOS
- Funded through Patreon: 937 paid members, about $4,415/month, from $6/month. [Source](https://www.patreon.com/mingshiba)
- Builds go to Patreon first and become public later. [Source](https://blog.sugoitoolkit.com/)
- **Sugoi Lens V1 (2026-07-21):** on-screen VN/JRPG translation, offline, works with fullscreen-windowed games, described as a "four-year development effort". [Source](https://blog.sugoitoolkit.com/sugoi-lens-v1-translate-visual-novels-and-jrpg-on-screen/)
- **Sugoi Lens V3 (2026-09-26):** "Enjoy, Linux users—Ubuntu, SteamOS, Arch, etc", plus a "Custom Area" (for example YouTube video) and experimental manga mode. **No capture, OCR, Wayland or gamescope details are published.** [Source](https://blog.sugoitoolkit.com/sugoi-lens-v3/)
- **Toolkit V25 (Patreon July 2026):** manga OCR at 0.26 s per text box (down from 0.63 s), plus an EPUB translator. [Source](https://blog.sugoitoolkit.com/sugoi-toolkit-v25/)
- **Models:**
  - Sugoi v4 JA→EN is fairseq under the NTT license. [Source](https://huggingface.co/entai2965/sugoi-v4-ja-en-ctranslate2)
  - Sugoi-14B-Ultra (GGUF, Apache-2.0 per its card) scores BLEU 21.38 against 13.67 for its predecessor and recommends about 10 lines of context. [Source](https://huggingface.co/sugoitoolkit/Sugoi-14B-Ultra-GGUF)

**Newer (2025–2026) LLM/VLM real-time translators**, almost all Windows-only:

| Tool | Platform | Pipeline | Notable | Size / license |
|---|---|---|---|---|
| [OverlayTrans](https://github.com/KaiyuanGONG/OverlayTrans) | Tauri 2 + Rust + React, Windows; GDI capture, Windows OCR | Three modes: Speed (OCR → text LLM), Quality (screenshot → VLM, for "stylized fonts, vertical text"), Local (bundled llama.cpp) | Streams tokens; dialogue history; monotonic generation IDs so stale replies cannot overwrite newer ones | 2★, MIT |
| [game-screen-translator](https://github.com/wwcExperiment/game-screen-translator) | Windows | VLM-only (no OCR) | Debounce with backoff during animations; per-game story archive with plot summarization | 0★ |
| [Translumo-LLM](https://github.com/Chaobs/Translumo-LLM) | Windows | Translumo fork with many LLMs including Ollama | — | Apache-2.0 |
| [game-translator](https://github.com/951946538/game-translator) | Windows | PaddleOCR → Ollama, LLM API or DeepL | — | not fetched |
| [overlay-translator](https://github.com/ciddwd/overlay-translator) | Android | MediaProjection or Shizuku; ML Kit, PaddleOCR v5–v6 or Manga OCR; local Sakura 1.5B or Hy-MT2 1.8B | "BLOCKS" in-place mode or a draggable floating window; SD 8 Gen 3: full OCR pipeline ~2.5 s, Sakura 1.5B ~10.3 s for 18 segments | 972★, Apache-2.0 |

- More are listed on the GitHub topic page [game-translator](https://github.com/topics/game-translator), e.g. [RSTGameTranslation](https://github.com/thanhkeke97/RSTGameTranslation). Not fetched.

**GameTranslate (godnoken, itch.io)** [Source](https://godnoken.itch.io/gametranslate)
- $5 minimum, Windows 10/11, offline, 40+ language pairs, v0.6.4 (May 2026).
- Has an "Internal mode (DirectX 9/11/12, OpenGL)" that hooks the graphics API.
- v0.5.4 (2025-10-05) added a "Still background" VN mode. [Source](https://godnoken.itch.io/gametranslate/devlog/1067137/update-054-visual-novel-improvements)

**Realtime Screen OCR Translator** (Alright Peaches Studio, Steam) [Source](https://steambase.io/games/realtime-screen-ocr-translator/info)
- $0.99. Released 2025-08-21, updated 2026-06-01.
- Lists Windows, Mac and Linux; Steam Deck status is unconfirmed.
- "Translations update automatically as the original text changes". Engines are not disclosed. Steambase player score: 55.

**GameTranslator Linux** (Teknolojikadam, itch.io, free) [Source](https://teknolojikadam.itch.io/gametranslatorlinux)
- "Real-time OCR translator with overlay for Linux", "Built for Linux (Wayland & X11)" via Grim and Spectacle, using Google Translate.
- The overlay is draggable and resizable. "Smart Auto-Mode" scans "every few seconds".
- Windowed or borderless games only.

#### D. One-shot OCR / translate utilities

**ScreenTranslator (OneMoreGres)** [Source](https://github.com/OneMoreGres/ScreenTranslator)
- The README says "**The project is almost abandoned.** I can only fix minor issues". The last release is 3.3.0 (2022-07-30). [Source](https://github.com/OneMoreGres/ScreenTranslator/releases.atom) The GitHub API still shows a push on 2026-09-02, meaning some commits but no release.
- Qt5 + Tesseract; Windows zip and Linux AppImage; no macOS.
- Capture uses `QScreen::grabWindow(0)`. [Source](https://github.com/OneMoreGres/ScreenTranslator/blob/master/src/capture/capturer.cpp)
- Translation works by **JS scripts that scrape translator websites in a hidden QWebEnginePage**. [Source](https://github.com/OneMoreGres/ScreenTranslator/blob/master/src/translate/webpage.cpp)
- Manual capture only. Supports editing the recognized text, auto-correction and saved areas. [Source](https://github.com/OneMoreGres/ScreenTranslator/blob/master/share/Changelog_en.md)

**Capture2Text** [Source](https://capture2text.sourceforge.net/); [Source](https://sourceforge.net/projects/capture2text/files/Capture2Text/)
- Hotkey OCR to the clipboard with modes for box (Win+Q), text line (Win+E), forward line (Win+W) and comic bubble (Win+S).
- Vertical Japanese with furigana stripping.
- Windows only. Last version v4.6.3 (2022-03-19), so **dormant**.

**Crow Translate**
- The GitHub repo was **archived 2024-07-04** and the project moved to KDE Invent. [Source](https://github.com/crow-translate/crow-translate)
- Current version is Qt6. [Source](https://invent.kde.org/office/crow-translate/-/raw/master/README.md)
  - Translation: the Mozhi proxy or LibreTranslate, plus a LocalAI backend (Ollama, LM Studio, OpenAI-compatible, Anthropic).
  - OCR: Tesseract with an invert option, or "any vision model reachable over an OpenAI-compatible endpoint".
  - TTS: Piper.
  - Wayland: "Improved screenshot integration with KWin ScreenShot2 API". "Wayland does not support global shortcuts registration", so it exposes D-Bus instead.
- 4.1.0 was released 2026-08-18. [Source](https://apps.kde.org/crowtranslate/); [Source](https://discuss.kde.org/t/crow-translate-4-1-0-released/49731)
- One-shot, not a continuous overlay.

**PowerToys Text Extractor** [Source](https://learn.microsoft.com/en-us/windows/powertoys/text-extractor)
- Win+Shift+T, drag a region, and the text goes to the clipboard. Uses `Windows.Media.Ocr`.
- Only recognizes languages whose OCR language pack is installed. No translation.
- **Advanced Paste** (docs dated 2026-08-25) adds local "Image to text" and optional "Paste with AI" (OpenAI, Azure, Mistral, Google, Foundry Local, Ollama, Phi Silica). Translation is one documented use. [Source](https://learn.microsoft.com/en-us/windows/powertoys/advanced-paste)

**ShareX**: offline Windows OCR since 14.0.0 (2022-07-01), with Google Translate and Lens links in the OCR window. [Source](https://getsharex.com/changelog)

**Snipping Tool Text actions**: local OCR with copy and redact; translation is not mentioned. [Source](https://support.microsoft.com/en-us/windows/use-snipping-tool-to-capture-screenshots-00246869-1843-655f-f220-97299b865f6b)

**NormCap**: about 2.7k★, GPLv3, Linux/macOS/Windows, PySide6 + Tesseract, OCR to clipboard with no translation. [Source](https://github.com/dynobo/normcap); [Source](https://dynobo.github.io/normcap/)

**Frog**: about 913★, MIT, GNOME OCR to clipboard. [Source](https://github.com/TenderOwl/Frog)

**Easydict** (macOS 13+, GPL-3.0, about 14.9k★) [Source](https://github.com/tisfeng/Easydict)
- Screenshot OCR translate, with 20+ engines including Apple Translate, LLMs and Ollama.
- Results show in a **popup, not in place**.

#### E. Japanese-learner OCR / popup tools

These are covered in depth in Q7. In brief:
- **owocr**: multi-engine OCR daemon with the best stable-text logic. [Source](https://github.com/AuroraWright/owocr)
- **GameSentenceMiner**: OBS + hook/OCR + Anki + Electron overlay with an embedded Yomitan. [Source](https://github.com/bpwhelan/GameSentenceMiner)
- **meikipop**: hover-OCR popup dictionary for Windows, Linux and macOS. [Source](https://github.com/rtr46/meikipop)
- **YomiNinja**: Electron selectable-text OCR overlay. It is stale: last release v0.9.3 on 2025-08-04. [Source](https://github.com/matt-m-o/YomiNinja/releases.atom)
- **JL**: Windows popup dictionary for texthookers. [Source](https://github.com/rampaa/JL)
- **Game2Text**: Eel browser UI, Tesseract, OCR.space, Textractor, DeepL/Google/Papago and Anki. **Dormant**: v0.4.9, about 2021-04. [Source](https://github.com/mathewthe2/Game2Text); [Source](https://github.com/mathewthe2/Game2Text/releases.atom)
- **Poricom**: PyQt5 manga reader with manga-ocr and Tesseract, cbz/cbr/pdf, Alt+Q OCR. **Dormant**: v1.2.0 on 2023-05-28. [Source](https://github.com/bluaxees/Poricom); [Source](https://github.com/bluaxees/Poricom/releases.atom)

#### F. Offline manga/image translators (detect → OCR → translate → inpaint → typeset)

**manga-image-translator** (10.5k★, GPL-3.0) [Source](https://github.com/zyddnys/manga-image-translator)
- Detectors: DBConvNext, CTD, CRAFT, Paddle.
- OCR: 32/48 px models, Manga OCR.
- Translators: offline Sugoi, NLLB, M2M100, Qwen2; API OpenAI, DeepSeek, Gemini, Sakura, DeepL and others.
- Inpainting: LaMa, Stable Diffusion.
- Runs as CLI, web, FastAPI or **WebSocket**. The Docker image is about 15 GB.
- The last README update shown is 2025-05-10.

**comic-translate** (3.0k★, Apache-2.0, Windows/macOS/Linux) [Source](https://github.com/ogkalu2/comic-translate)
- RT-DETR-v2 detector trained on 11k comic images.
- Per-language OCR: manga-ocr for Japanese, Pororo for Korean, PPOCRv5 for others, optional Gemini.
- LLMs receive "the entire page text… [and optionally] the Image".
- Inpainting with LaMa or AOT-GAN.

**Koharu** (5.8k★, all Rust, Windows/macOS/Linux) [Source](https://github.com/mayocream/koharu)
- RF-DETR detection → OCR → local LLMs (Qwen, Gemma and others) or cloud → FLUX.2 Klein, LaMa or AOT inpainting.
- WebGPU editor. GPU backends: CUDA, ROCm, Metal and Vulkan.
- License: the README says MIT/Apache-2.0, but an older listing said GPL-3.0. [alternativeto](https://alternativeto.net/software/koharu/about/)

**BallonsTranslator** (5.2k★, GPL-3.0) [Source](https://github.com/dmMaze/BallonsTranslator)
- WYSIWYG typesetting editor.
- LLM translators with "translation history and reusable glossaries", and Sakura-13B.

#### G. OS-native features

**Google Lens / Translate camera**
- Since 2022 it "smartly overlay[s] the translated text on top of the image, while also rebuilding the pixels underneath with an AI-generated background" using GANs. [TechCrunch 2022-09-28](https://techcrunch.com/?p=2408146)
- Google Translate's camera mode was folded into Lens. [Android Central](https://androidcentral.com/apps-software/google-lens-will-replace-google-translate-camera-mode)

**Circle to Search translate** (Android) [Google Help](https://support.google.com/websearch/answer/14508957?hl=en)
- Translates the whole screen or a circled selection.
- "Scroll and translate" keeps translating while you scroll or switch apps.
- Works on Pixel 6+. Does "not [work on] videos and GIFs".

**Windows 11 Live Captions translation** [Microsoft Support](https://support.microsoft.com/windows/b52da59c-14b8-4031-aeeb-f6a47e6055df)
- **Audio only.** Translates "from over 40 languages into English and 27 languages into Chinese (Simplified)".
- Requires a Copilot+ PC on Windows 11 24H2+. "All processing… occurs on-device".
- Placement options: "Above screen", "Below screen" (docked, reserving desktop space) or "Floating on screen".
- Microsoft's 2024-12-05 piece says 44 languages into English. [Microsoft](https://microsoft.com/en-us/windows/learning-center/impact-of-copilot-plus-pc-live-captions)

**Windows OCR API** (`Windows.Media.Ocr.OcrEngine`) [MS Learn](https://learn.microsoft.com/en-us/uwp/api/windows.media.ocr.ocrengine)
- Available since Windows 10 (10240). Returns lines and words with bounding boxes.
- Languages depend on installed packs, and there is a `MaxImageDimension` cap.

**Apple**
- The **Translation framework** (iOS 17.4+ / macOS 14.4+) is on-device. `TranslationSession(installedSource:target:)` (iOS 18 / macOS 15) works without UI and supports batch and streaming. [Apple docs](https://developer.apple.com/documentation/translation/translationsession.md); [WWDC24](https://developer.apple.com/videos/play/wwdc2024/10117/?time=241)
- **Vision `RecognizeTextRequest`** returns text with locations and accepts language hints and custom words. [Apple docs](https://developer.apple.com/documentation/vision/recognizetextrequest.md)
- **Live Text on Mac** (Monterey+) can "Translate" selected image text in a popup. The language list in that source is from 2021–22 and is outdated. [iGeeksBlog](https://www.igeeksblog.com/how-to-use-live-text-on-mac/)

#### H. Linux-native / handheld

**Decky Translator** (cat-in-a-box) [Source](https://github.com/cat-in-a-box/Decky-Translator)
- 143★, GPL-3.0. The de-facto Steam Deck **Game Mode** tool.
- Covered 2026-02-10. [SteamDeckHQ](https://steamdeckhq.com/news/decky-loader-plugin-translate-on-screen/)
- v0.9.0 (2026-05-11) added offline mode. [SteamDeckHQ](https://steamdeckhq.com/news/decky-translator-plugin-offline-translations/)
- **Capture** (from [main.py](https://raw.githubusercontent.com/cat-in-a-box/Decky-Translator/main/main.py)):
  1. It finds the PipeWire `gamescope` Video/Source node via `pw-dump`.
  2. It grabs a frame with `gst-launch-1.0 pipewiresrc … pngenc`.
  3. Fallbacks: Spectacle, then the xdg-desktop-portal via gdbus.
- **Rendering.** It renders a React overlay *inside Steam's own UI* via Decky `routerHook.addGlobalComponent`. [Source](https://raw.githubusercontent.com/cat-in-a-box/Decky-Translator/main/src/index.tsx)
- **OCR:** Chrome Screen-AI (local, 120 MB), RapidOCR (PP-OCRv5), Gemini, OCR.space, GCV.
- **MT:** offline NLLB-200 1.3B distilled (1.4 GB), Google, Gemini.
- **Interaction:** "Hold L4 button for a Quick Translation" (one-shot, not continuous). "No desktop mode support yet".
- **Accuracy:** in testing it "didn't find the main menu text" in a Japanese game. [SteamDeckHQ](https://steamdeckhq.com/news/decky-loader-plugin-translate-on-screen/)

**Others**
- Sugoi Lens V3 claims SteamOS (see C). GameTranslator Linux claims Wayland via grim/Spectacle (see C).
- Linux users still ask for "a Google Lens like application for linux" that works on video, not single images. A forum reply: "You will be very hard-pressed to find something with this functionality that does more than just a single image at a time" (2024-04-15). [Garuda forum](https://forum.garudalinux.org/t/is-there-a-google-lens-live-translation-of-text-program-for-desktop/36145)
- DIY grim + slurp + Tesseract + translate-shell setups fail on OCR: "the point of failure is always tesseract… Google lens is orders of magnitude better". [EndeavourOS forum](https://forum.endeavouros.com/t/is-there-an-application-that-can-translate-text-from-the-screen-automatically/53977)

### Inferences
- **LunaTranslator** is the incumbent to beat on features: hook + OCR + LLM context + glossary + VNDB + WebSocket API + in-box overlay. Its weaknesses are platform lock-in (Windows-only, Wine issues closed "not planned"), perceived bloat, and antivirus friction.
- **Sugoi Lens V3** is the closest competitor for the "works on SteamOS/Linux, offline, easy" pitch. Its distribution is Patreon-gated and closed, and its technical details are opaque. Openness, transparency and multi-language support are differentiators against it.
- **Abandonment is common**: Textractor upstream, ScreenTranslator, Capture2Text, Game2Text, Poricom, Agent, YomiNinja (Patreon-gated v0.10) and VNR. Users carry over a lot of goodwill when a tool ingests these ecosystems (hook codes, WebSocket protocols, Yomitan) rather than replacing them.
- **Licensing:** reusing code from most of the ecosystem (Luna, Textractor, owocr, GSM, meikipop, mokuro, Yomitan, BallonsTranslator, Decky Translator) would force GPL-3.0. MIT/Apache sources include Translumo, ScreenTranslator, manga-ocr, meikiocr, comic-translate, XUnity, JL and texthooker-ui.

### Gaps
- Sugoi Lens: OCR engine, capture API, overlay UX and Wayland/gamescope behaviour are unpublished outside Patreon.
- QTranslate: site 404. Microsoft Store "Screen Translator" and "Gaming Translator" apps and commercial mobile apps (Gaminik, Bubble Screen Translate, Papago, Yandex, Lingvanex, DeepL desktop OCR) could not be verified within budget.
- Pixel "Screen translate", Google Translate "Tap to Translate" and Chrome "translate image" specifics; Google Lens latency numbers.
- Windows Click to Do / Copilot Vision text-translation features.
- Current Apple Live Text translation language list, and Vision OCR quality on vertical Japanese.
- Translation Aggregator specifics; MTool and Translator++ current versions; Agent's license.
- Star counts for some repos came from fetched HTML pages after the GitHub API rate limit was hit.

---

## Q2. Input sources: region/window OCR, text hooking, clipboard, WebSocket, accessibility APIs; and how hooking works on Linux via Wine/Proton

### Takeaway
The mature tools converge on a "text bus":
- **Inputs:** a hook, OCR or clipboard feeds sentences.
- **Bus:** a localhost WebSocket (Textractor and Chenx221 extensions on port 6677, LunaTranslator `/api/ws/text/*`, Agent, owocr, GSM) carries them.
- **Consumers:** texthooker pages, overlays and miners subscribe to it.

On Linux, hooking works only by running the Windows hooker inside the *same Wine/Proton prefix and wineserver* as the game, then bridging out through the WebSocket. Agent (Frida) is the only native Linux and macOS hooker, and it is stale. I found no tool that uses OS accessibility APIs (UIA, AT-SPI, AX) as a text source.

### Cited Findings
**Hooking mechanics (Textractor).** [Source](https://raw.githubusercontent.com/Artikash/Textractor/master/README.md)
- "The host injects texthook into the target process and connects to it via 2 pipe files. texthook … injects a few instructions into any text outputting functions (e.g. TextOut, GetGlyphOutline) that cause their input to be sent through the pipe. Additional information about hooks is exchanged via shared memory."

**Hook code grammar** (from `host/hookcode.cpp`). [Source](https://raw.githubusercontent.com/Artikash/Textractor/master/host/hookcode.cpp)
- **/H codes:** `H{A|B|W|H|S|Q|V|M}[F][null_length<][N][codepage#][padding+]data_offset[*deref1][:split_offset[*deref2]]@addr[:module[:func]]`.
- Encodings:
  - A/B: MBCS char (big- or little-endian).
  - W: UTF-16 char.
  - S/Q/V: MBCS, UTF-16 or UTF-8 string.
  - F: full string.
  - N: no context.
- `split_offset` separates threads by a second argument, such as speaker or text box.
- **/R read codes** read text from a memory address directly.
- AGTH compatibility includes the note "ITH has registers offset by 4 vs AGTH".

**LunaTranslator hooking**
- LunaHook has about 500 engine modules plus emulator hooks (PCSX2, PPSSPP, RPCS3, Ryujinx, Vita3K, yuzu). [Source](https://github.com/HIllya51/LunaTranslator/tree/main/src/NativeImpl/LunaHook/LunaHook)
- Optional Win32 "universal" hooks (GDI, D3DX, string functions) are off by default because they slow the game. Delayed injection handles late-loaded DLLs. [Source](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/hooksettings.md)
- "Perform OCR once" lets the user OCR a menu while staying in HOOK mode. [Source](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/gooduse/useocrinhook.md)

**Agent (Frida)**
- Per-engine JS scripts.
- "Connect to remote frida-server (usecase: wine, vmware, emulator)".
- Native Linux and experimental macOS builds.
- Linux may need root or ptrace changes.

[Source](https://github.com/0xDC00/agent/releases.atom); [Source](https://github.com/0xDC00/agent/releases)

**Graphics-API hooking**: GameTranslate's "Internal mode (DirectX 9/11/12, OpenGL)". [Source](https://godnoken.itch.io/gametranslate)

**Engine-level hooking**: XUnity hooks Unity UI components (UGUI, TMP and others) through BepInEx/MelonLoader. [Source](https://github.com/bbepis/XUnity.AutoTranslator)

**WebSocket bus**
- Textractor WebSocket extensions on port 6677:
  - kuroahna/textractor_websocket: Rust, Apache-2.0/MIT, x86 and x64 DLLs. [Source](https://github.com/kuroahna/textractor_websocket)
  - AuroraWright/textractor-websocket: "tested in Wine". [Source](https://github.com/AuroraWright/textractor-websocket)
- LunaTranslator serves `/api/ws/text/origin` and `/api/ws/text/trans`. [Source](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/apiservice.md)
- GSM accepts WebSocket text from Textractor, Agent and Luna, plus clipboard and built-in OCR. [Source](https://docs.gamesentenceminer.com/docs/overview)
- **owocr**:
  - Inputs: clipboard, folders, WebSocket, a unix socket at `/tmp/owocr.sock`, screen capture and OBS.
  - Outputs: clipboard, text file and WebSocket.
  - `-of json` emits text plus coordinates.
  
  [Source](https://github.com/AuroraWright/owocr); [Source](https://github.com/rtr46/meikipop)
- vnclub's 2026 guide: Textractor (Chenx221) → WebSocket extension → texthooker page at `ws://localhost:6677`. [Source](https://vnclub.org/textractor-guide/)

**Clipboard path is fading.** Chrome's removal of Manifest V2 broke the Clipboard Inserter extension that older texthooker pages relied on. Guides now recommend WebSocket. [Source](https://learnjapanese.moe/vn/)

**OCR input modes**
- **Region OCR** is near-universal: Translumo Alt+Q, Luna, UGTLive, owocr.
- **Whole-window or whole-screen:** YomiNinja, UGT snapshot, Circle to Search full-screen. [YomiNinja](https://github.com/matt-m-o/YomiNinja); [Google Help](https://support.google.com/websearch/answer/14508957?hl=en)
- **Cursor-relative auto-regions:** Capture2Text "text line" and "bubble" modes. [Source](https://capture2text.sourceforge.net/)
- **HDMI capture card** for consoles: UGT. [Source](https://www.codedojo.com/?p=2426)
- **OBS as a capture source:** GSM, owocr. [Source](https://docs.gamesentenceminer.com/docs/getting-started/linux)

**Linux via Wine/Proton**
- "Both programs need to run from the same bottle for Textractor to see and hook the game process". vnclub's guide (updated 2026-02-16) recommends:
  - the `sys-wine` runner
  - `cjkfonts`
  - `LANG`/`LC_ALL=ja_JP.UTF-8`
  - keeping files in `drive_c` because of Flatpak sandboxing
  - Agent's Linux build or OwOCR as alternatives
  
  [Source](https://vnclub.org/bottles-guide/)
- learnjapanese.moe: [Source](https://learnjapanese.moe/vn-linux/)
  - Set `LC_ALL=ja_JP.UTF-8` and `TZ=Asia/Tokyo`.
  - Opening a prefix with a different Wine version can break it.
  - "Proton is designed to only launch 1 program at a time in a single prefix". The workaround is a ReactOS `cmd.exe` batch file that starts both the VN and Textractor.
  - When using a VM, forward port 6677.
- LunaTranslator under Wine works when the VN and Luna share a Bottle with `LC_ALL=ja_JP.UTF-8`. This is a user report at search-snippet level. [Source](https://lemmy.linuxuserspace.show/comment/2056598)
- An AUR `luna-translator` package with a Wine dependency exists. [Source](https://aur.archlinux.org/packages/luna-translator)
- A LunaTranslator PR (#2019) proposed a Decky plugin that renders Luna's WebSocket output as a gamescope overlay in Gaming Mode. It was closed 2025-11-22 without visible maintainer rationale. [Source](https://github.com/HIllya51/LunaTranslator/issues/2019)
- PPSSPP needs 32-bit Textractor paired with 32-bit PPSSPP. [Source](https://learnjapanese.moe/vn/)

### Inferences
- A new tool should **ingest** the existing hook ecosystem rather than replace it on day one:
  - Textractor/Chenx221 WebSocket on 6677
  - Luna `/api/ws/text/origin`
  - Agent's WebSocket
  - owocr JSON
  - clipboard
- For Linux and Steam Deck, the realistic hooking path is a small Windows-side helper (or stock Textractor/Luna) launched inside the game's Proton prefix that emits to a localhost WebSocket. A native Linux overlay consumes it.
- The "one program per Proton prefix" limit means we need a launcher wrapper, such as a batch or wrapper launch option.
- Hooking should be an optional, separately distributed component, so the default OCR install never triggers antivirus.
- Accessibility APIs (UIA, AT-SPI, AX) are an unexplored text source for e-reader and desktop apps. That is a possible differentiator for "books", but it is unverified (see Gaps).

### Gaps
- No source found on any screen translator that uses accessibility APIs. Whether e-reader apps (Kindle for PC/Mac, Kobo, Apple Books) expose text through UIA or AX was not researched.
- Steam Deck-specific protontricks or launch-option recipes for running a hooker alongside a Proton game were not verified from a primary guide; Reddit was inaccessible.
- How Agent's remote frida-server works under Proton in practice.

---

## Q3. Detecting that text changed and is stable, avoiding re-translation, and handling typewriter text

### Takeaway
There are two separate problems:
- **Hook mode:** detect sentence boundaries in a character stream. The tools use per-thread buffering with a flush timeout plus repetition filters.
- **OCR mode:** decide when a region is "settled".

The best OCR designs layer several checks: a cheap change gate (pixel or frame identity, or a fast OCR pass), then a settle window with a max-settle cap, then a text-level diff with fuzzy similarity against the last translated text. owocr additionally sends only *changed lines* to an expensive second engine. Self-capture of the overlay must be excluded.

### Cited Findings
**Hook mode: Textractor**
- Each hook plus its context is a thread.
- Characters are buffered and flushed after `flushDelay = 500` ms of silence or at `maxBufferSize = 3000`.
- An optional `filterRepetition` drops sentences that repeat.

[Source](https://raw.githubusercontent.com/Artikash/Textractor/master/host/textthread.cpp)
- The FAQ adds three points: [Source](https://github.com/Artikash/Textractor/wiki/FAQ)
  - "Remove Repeated Phrases" is "pretty expensive computationally".
  - Unity/Mono games produce many hooks.
  - Thread Linker merges split threads.

**Hook mode: LunaTranslator settings** [Source](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/hooksettings.md)
- "Refresh delay": raise it when text arrives a character or line at a time, which is the typewriter case.
- "Max buffer length", for threads that refresh endlessly.
- "Max output length", to drop bursts when skipping or opening the backlog.

**Hook mode: LunaTranslator filter catalogue, with root causes** [Source](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/textprocess.md)
- `AAABBB→AB`: text, shadow and outline are drawn separately. The docs call this "the most commonly used filter".
- `ABCDABCD→ABCD`: the line is refreshed repeatedly.
- `S1S1S1S2S2→S1S2`: sentences repeat a variable number of times.
- `ABCDBCDCDD→ABCD`: the pointer advances one character per call.
- `AABABC→ABC`: the prefix is redrawn with each new character.
- Further filters remove non-Shift-JIS garbage, control characters, `{漢字/かな}` ruby markup and HTML tags (TyranoScript), and a Python `POSTSOLVE(line)` hook allows custom processing.

**OCR mode: LunaTranslator's four triggers** [Source](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/ocrparam.md)
1. **Periodic** capture.
2. **Analyze image update:**
   - The "Image Stability Threshold" compares consecutive frames until they are stable, waiting out typewriter text or Live2D animation.
   - The "Image Consistency Threshold" compares against the image at the *last OCR*; lower similarity triggers OCR.
3. **Mouse/keyboard trigger:** left-click, Enter or Ctrl/Shift/Alt release while the game is focused, then a delay of 0.1 s plus a stability check.
4. **Text Similarity Threshold:** edit distance against the previous OCR result, to suppress noise retranslations.

**OCR mode: Translumo** [Source](https://github.com/ramjke/Translumo/blob/master/src/Translumo.Processing/TranslationProcessingService.cs)
- Adaptive polling sleeps:
  - 115 ms after a cheap "short" iteration
  - 320 ms after a full multi-engine pass
  - 620 ms while "sequential text" (typewriter) is detected
- Each frame first runs only the primary OCR; if the text is cached, the frame is skipped.
- "Sequential" means text growth of more than 3 letters.
- At most 4 translation tasks run concurrently.
- **Text cache:** [Source](https://github.com/ramjke/Translumo/blob/master/src/Translumo.Processing/TextProcessing/TextResultCacheService.cs)
  - 20 entries with a 3 s lifetime.
  - Fuzzy similarity is the mean of Jaro and Dice, with a threshold of 0.65 for alphabetic languages and 0.55 for Asian ones.
  - Output is de-duplicated when Jaro > 0.955.

**OCR mode: UGTLive** [Source](https://github.com/SethRobinson/UGTLive/blob/main/src/Logic.cs); [defaults](https://github.com/SethRobinson/UGTLive/blob/main/src/ConfigManager.cs)
- The OCR result is hashed after block detection; if it equals the last rendered hash, it is skipped.
- Otherwise it must stay identical for a "settle time" (default 0.15 s), with translation forced after a "max settle time" (default 1.0 s).
- The capture timer runs at 1/60 s.
- V1.06 (2026-01-18) "Fixed issues with constant retranslations in live mode, works much better with visual novels now". [Source](https://github.com/SethRobinson/UGTLive)

**OCR mode: owocr**, the most refined design [Source](https://github.com/AuroraWright/owocr/blob/master/owocr/run.py); [Source](https://github.com/AuroraWright/owocr)
- **Diffing is on OCR output lines, not pixels.** Lines are normalized (including small and large kana variants) and checked as substrings of the previous stable frame's text.
- "Frame stabilization" requires two consecutive matching frames plus a time threshold.
- "Line recovery" re-checks the frame before last, so typewriter lines are not lost.
- Byte-identical screenshots are skipped.
- **Two-pass:** a fast local engine runs continuously. Only changed lines are cropped into a "differential image" for an accurate engine such as Lens, "allowing for both speed and accuracy".
- **Furigana filter:** a kana-only line adjacent to a kanji line is dropped if its character size is under 0.85× that of the kanji line.
- 1.26.x (Feb–Mar 2026) added paragraph merging and alignment-based reordering. [Source](https://github.com/AuroraWright/owocr/releases)

**OCR mode: GSM** [Source](https://docs.gamesentenceminer.com/docs/features/ocr); [Source](https://github.com/bpwhelan/GameSentenceMiner/releases)
- OCR1 (OneOCR or Meiki Text Detector) is a fast stability detector; OCR2 (Lens, Bing, Gemini or Azure) refines the result.
- Default scan rate is 0.5 s.
- Zones: dialogue, exclusion, menu, and "black hole" zones that void a result.
- It learns OCR capture timing from text-hook triggers.

**Other tools**
- texthooker-ui's "Prevent Last Line Duplicate" is used to tame OCR spam when an engine keeps misreading a character. [Source](https://github.com/AuroraWright/owocr/issues/72)
- XUnity waits 1 s to detect changing text before queuing. [Source](https://github.com/bbepis/XUnity.AutoTranslator)
- game-screen-translator uses debounce plus "backoff during animations". [Source](https://github.com/wwcExperiment/game-screen-translator)
- OverlayTrans uses monotonic generation IDs so stale replies are dropped. [Source](https://github.com/KaiyuanGONG/OverlayTrans)
- GameTranslate has a "Still background" mode and a "New background" hotkey for slow-printing VN text. [Source](https://godnoken.itch.io/gametranslate/devlog/1067137/update-054-visual-novel-improvements)

**Self-capture**
- UGTLive uses `WDA_EXCLUDEFROMCAPTURE`, with the side effect that its windows vanish from the user's screenshots and recordings. [Source](https://github.com/SethRobinson/UGTLive)
- Translumo added "Exclude from Capture" in v1.0.1. [Source](https://github.com/ramjke/Translumo/releases)
- LunaTranslator uses OS exclusion on Win10 2004+ and otherwise hides the overlay during capture. It also pauses OCR while its own menus cover the region. [Source](https://github.com/HIllya51/LunaTranslator/blob/main/docs/zh/ocrparam.md)

**Manual-only tools.** ScreenTranslator, Capture2Text, Crow, PowerToys and Poricom have no change detection. [Source](https://github.com/OneMoreGres/ScreenTranslator); [Source](https://capture2text.sourceforge.net/)

### Inferences
Recommended pipeline (synthesis):
1. Cheap frame-change gate: identical-buffer check or a downscaled pixel diff or perceptual hash at 10 to 30 Hz.
2. Settle window (about 150 ms) with a max-settle cap (about 1 s) and a typewriter state that lengthens polling.
3. Fast local OCR, with line-level normalization and a furigana filter.
4. Line-level diff against the last stable text, with line recovery.
5. Optionally, send only the changed-line crops to an accurate engine.
6. Fuzzy dedup (edit distance or Jaro/Dice with per-script thresholds) against recent translations.
7. Translate with stale-request cancellation.

Also offer an input-triggered mode (click or Enter) for VNs. Ship LunaTranslator-style repetition filters as presets for hook input.

For a VN overlay placed directly on top of the dialogue box, capture exclusion is mandatory. On Windows that is `WDA_EXCLUDEFROMCAPTURE`. Linux and macOS need an equivalent:
- capture before drawing, or hide during capture; or
- on macOS, ScreenCaptureKit's window exclusion; or
- on Linux, a capture path that excludes our own surface.

The macOS and Linux mechanisms are unverified; see Gaps.

### Gaps
- No measured end-to-end latency figures for Translumo or LunaTranslator OCR mode. Translumo only claims "low latency".
- No source found that compares perceptual-hash and pixel-diff gating for game text.
- Whether xdg-desktop-portal ScreenCast or gamescope's PipeWire node can exclude a specific overlay surface was not researched. macOS ScreenCaptureKit exclusion was not verified in this pass.

---

## Q4. Translation backends and how tools use context (previous lines, glossaries, character names)

### Takeaway
State of the art is:
- an OpenAI-compatible "bring your own LLM" interface;
- with N previous source/translation pairs;
- a glossary injected **only when its terms occur** in the current line;
- speaker and character names, often auto-seeded from VNDB;
- streaming, with thinking disabled for speed.

Free scraped MT endpoints are breaking: Google, DeepL and Yandex all broke for Translumo in 2026. Local models are viable but GPU-heavy, and the best domain models carry non-commercial licenses.

### Cited Findings
**LunaTranslator "General LLM Interface"** [Source](https://github.com/HIllya51/LunaTranslator/blob/main/docs/en/guochandamoxing.md)
- Settings:
  - streaming
  - "Number of contextual messages"
  - custom system and user prompts
  - prefill
  - temperature and top_p
  - reasoning-effort mapping (Gemini thinkingBudget none→0)
  - multi-key rotation with error weighting
- Prompt variables:
  - `{sentence}`, `{srclang}`, `{tgtlang}`
  - `{contextOriginal[N]}`, `{contextTranslation[N]}`, `{contextBoth[N]}`
  - `{DictWithPrompt[...]}`, which injects only matching proper-noun entries and is cleared when nothing matches.
- Providers:
  - OpenAI, Gemini, Claude, Groq, OpenRouter, Mistral, xAI, Cerebras
  - DeepSeek, Moonshot, Zhipu, Qwen/Bailian and other Chinese providers
- Offline-model interface: Hy-MT2, Index-Translate, SakuraLLM/GalTransl.

**LunaTranslator glossary and post-processing** [Source](https://github.com/HIllya51/LunaTranslator/blob/main/docs/en/transoptimi.md)
- Proper nouns go through `DictWithPrompt` for LLMs and VNR-style placeholder masking (`ZX?Z`) for classic MT.
- **VNDB metadata auto-fills character names.**
- Pre and post regex substitution and per-game dictionaries.

**LunaTranslator traditional APIs**: Baidu, Tencent, Youdao, Alibaba, Caiyun, Volcengine, Google, DeepL, Azure, NiuTrans, Yandex, Huawei. [Source](https://github.com/HIllya51/LunaTranslator/blob/main/docs/en/useapis/tsapi.md)

**UGTLive** [Source](https://github.com/SethRobinson/UGTLive/blob/main/src/Logic.Translation.cs); [Source](https://github.com/SethRobinson/UGTLive/blob/main/src/ConfigManager.Translation.cs); [Source](https://github.com/SethRobinson/UGTLive)
- Sends JSON `{source_language, target_language, text_blocks[{id,text,rect}], previous_context, game_info}`.
- `previous_context` defaults to a maximum of 3 pieces with a minimum of 20 characters, which keeps UI words out of context.
- The prompt tells the model it is reading "OCR of a screenshot from a video game… infer which parts are menu or dialog".
- The LLM gets all blocks with their positions, so it can merge or split them.
- The author's pick is gemini-3.1-flash-lite.

**GSM**: context is "the last 10 lines of text received by GSM", with translation and scene-summary prompts. Providers: Gemini, Groq, OpenAI/OpenRouter, Ollama, LM Studio. [Source](https://docs.gamesentenceminer.com/docs/features/ai-features) A PR added VN character context. [Source](https://github.com/bpwhelan/GameSentenceMiner/pull/338)

**GalTransl** (offline patching tool; its patterns transfer) [Source](https://github.com/xd2333/GalTransl)
- Name/message JSON input; extracting the speaker name improves quality.
- GPT dictionary format `日文<TAB>中文<TAB>note`, with entries injected only when the term appears. Its advice:
  - split surname and given name into separate entries;
  - define the protagonist;
  - keep notes short to avoid hallucinated additions.
- Persistent translation cache.
- Automatic checks for:
  - leftover kana
  - lost or extra newlines
  - output more than 1.3× the length of the source
  - glossary terms not applied
  - wrong language
  - repetition
- Multi-turn mode reseeds the last 8 translations.
- v8 (2026-08) added an Agent mode.

**manga-image-translator**: `--context-size` (prior pages) and glossary auto-extraction compatible with the Sakura and GalTransl dictionary formats. [Source](https://github.com/zyddnys/manga-image-translator)

**OverlayTrans**: dialogue history for pronoun and tone consistency; streams tokens so users "start reading before the line finishes". [Source](https://github.com/KaiyuanGONG/OverlayTrans)

**Offline models**
- **SakuraLLM** (JA→ZH only, **CC BY-NC-SA 4.0**, no commercial use): [Source](https://github.com/SakuraLLM/SakuraLLM)
  - 14B, 7B and 1.5B Qwen2.5-based v1.0 models, as GGUF.
  - 7B iq4xs needs 8–10 GB VRAM; 14B iq4xs needs 11–16 GB.
  - Glossary lines use the `src->dst #note` format.
- **Sakura-GalTransl-14B** v3.8 (2025-09): RL reduced pronoun errors. [Source](https://huggingface.co/SakuraLLM/Sakura-GalTransl-14B-v3)
- **VNTL** (JA→EN): `vntl-llama3-8b-v2` has a metadata header (`[character] Name: … | Gender: …`), temperature 0, and Q8_0 at 8.54 GB. [Source](https://huggingface.co/lmg-anon/vntl-llama3-8b-v2-gguf)
- **Sugoi:** v4 (NTT license) and Sugoi-14B-Ultra (Apache-2.0). [Source](https://huggingface.co/entai2965/sugoi-v4-ja-en-ctranslate2); [Source](https://huggingface.co/sugoitoolkit/Sugoi-14B-Ultra-GGUF)
- **NLLB-200**: **CC-BY-NC**, "not released for production deployment". [Source](https://huggingface.co/facebook/nllb-200-distilled-600M)
- **Argos Translate / LibreTranslate**: pivots through English. [Source](https://github.com/argosopentech/argos-translate)
- **Firefox Translations (Bergamot)**: CPU models of about 44–60 MB per direction, including ja→en. [Source](https://firefox.settings.services.mozilla.com/v1/buckets/main/collections/translations-models/records)
- **Decky Translator**: ships NLLB-200 1.3B distilled (1.4 GB) offline. [Source](https://github.com/cat-in-a-box/Decky-Translator)

**Quality evidence**
- **VNTL leaderboard** (JA→EN VN lines; **stale**, dataset last modified 2025-01-02): [Source](https://huggingface.co/datasets/lmg-anon/vntl-leaderboard); [Data](https://huggingface.co/datasets/lmg-anon/vntl-leaderboard/raw/main/leaderboard.jsonl)

  | Model | Score |
  |---|---|
  | GPT-4o | 0.7516 |
  | Claude 3 Opus | 0.7459 |
  | DeepSeek-V3 | 0.7424 |
  | Qwen2.5-32B | 0.7066 |
  | vntl-llama3-8b-v2 | 0.6952 |
  | Sugoi | 0.6093 |
  | Google Translate | 0.5395 |
  | Papago | 0.4560 |

- **JP-TL-Bench** (arXiv, 2026-01-01; LT on a 0–10 scale): Qwen3-4B falls to 4.10, so very small models drop off sharply. [Source](https://arxiv.org/abs/2601.00223)

  | Model | LT |
  |---|---|
  | gemini-2.5-pro | 9.94 |
  | gemini-2.5-flash | 9.89 |
  | **Qwen3-30B-A3B-Instruct-2507** (local MoE, 3B active) | **9.63** |
  | gpt-4o | 9.12 |
  | Qwen3-4B | 4.10 |

**Known pitfalls**
- Pronouns and zero-pronoun ambiguity, keigo, and name inconsistency. [Source](https://github.com/SakuraLLM/SakuraLLM); [Source](https://arxiv.org/abs/2601.00223)
- Content filters on adult VNs: Gemini lets you set harm categories to OFF (the default for 2.5 and 3), but child-safety blocks are non-adjustable. [Source](https://ai.google.dev/gemini-api/docs/safety-settings)

**Cloud MT**
- DeepL's `context` parameter is **not billed**; DeepL also offers `model_type` latency/quality options and up to 5 glossaries per request. [Source](https://developers.deepl.com/api-reference/translate)
- Azure Translator's free tier is 2M characters per month. [Source](https://azure.microsoft.com/en-us/pricing/details/translator/)
- OpenRouter `:free` models allow 20 requests/min and 50/day (1,000/day after $10 of credit). [Source](https://openrouter.ai/docs/api/reference/limits)
- Textractor's FAQ warns free APIs "temporarily ban your IP if you use them too much". [Source](https://github.com/Artikash/Textractor/wiki/FAQ) A "Captcha trouble" issue was filed 2026-09. [Source](https://github.com/Artikash/Textractor/issues)
- Translumo v1.1.0 says all three free scrapers broke in 2026. [Source](https://github.com/ramjke/Translumo/releases/tag/v.1.1.0)

**Latency and cost**
- Gemini 2.5 Flash-Lite: 0.31 s TTFT at 251 tok/s, against a peer median of 1.82 s. [Source](https://artificialanalysis.ai/models/gemini-2-5-flash-lite)
- UGTLive made thinking off by default "for speed". [Source](https://github.com/SethRobinson/UGTLive)
- Gemini API prices per 1M input/output tokens: [Source](https://ai.google.dev/gemini-api/docs/pricing) (model names and prices came through a summarizer; re-check before quoting)
  - gemini-2.5-flash-lite: $0.10 / $0.40
  - gemini-3.1-flash-lite: $0.25 / $1.50
- deepseek-flash: $0.15–0.30 input on a cache miss and $0.60–1.20 output, per 1M tokens. [Source](https://api-docs.deepseek.com/quick_start/pricing/)

**VLM end-to-end**
- LunaTranslator lets you pick an LLM as the OCR engine. [Source](https://github.com/HIllya51/LunaTranslator/blob/main/docs/en/useapis/ocrapi.md)
- Crow accepts any OpenAI-compatible vision model for OCR. [Source](https://invent.kde.org/office/crow-translate/-/raw/master/README.md)
- OverlayTrans has a "Quality" VLM mode. [Source](https://github.com/KaiyuanGONG/OverlayTrans)
- Qwen3-VL (2B to 235B open weights) claims OCR in 32 languages. [Source](https://github.com/QwenLM/Qwen3-VL)
- Research on multimodal context for manga MT reports SOTA JA→EN. [Source](https://arxiv.org/abs/2411.02589)

### Inferences
- **Default cloud path:** a fast non-reasoning model (Flash-Lite or DeepSeek class) with streaming, about 3 to 10 lines of context, speaker names, match-only glossary injection, and a cache keyed on normalized source text.
- **DeepL with free `context`** is a strong non-LLM option.
- **Rough cost estimate** (assumes about 500 lines/hour, about 800 input tokens and 50 output tokens per line, and the prices above): about $0.05/hour on gemini-2.5-flash-lite and about $0.15/hour on deepseek-flash at peak. Cloud LLM cost is negligible for the use case.
- **Local path:**
  - JA→EN: Qwen3-30B-A3B-class or a VNTL/Sugoi fine-tune.
  - JA→ZH: Sakura or GalTransl, which are non-commercial.
  - Tiny CPU fallback: Bergamot ja→en.
- **Licensing:** NLLB (CC-BY-NC) and Sakura (CC BY-NC-SA) can't be bundled in a commercial product. Downloading them on the user's demand is the safer pattern.
- Never depend on scraped free endpoints as the default.

### Gaps
- No 2025–2026 VN-specific JA→EN benchmark covering GPT-5-, Claude 4.x- or Gemini 3.x-class models; VNTL is stale.
- Refusal rates on adult VN content for OpenAI and Anthropic APIs were not verified.
- DeepL Free quota and Pro price pages returned 403. Google Cloud Translation pricing did not load.
- No measured VLM OCR+translate accuracy or latency on Japanese game screens.
- Whether LunaTranslator supports Sugoi offline is unverified.

---

## Q5. The most common user complaints

### Takeaway
The most-documented complaints, in order:
1. **Platform lock-in**: Windows-only, NVIDIA-only, Linux bugs closed "not planned".
2. **Fullscreen and capture failures**: exclusive fullscreen, black captures.
3. **Antivirus false positives** for DLL-injecting hookers.
4. **Fragile installs**: Python, pytorch, CUDA, dbus.
5. **Breaking free MT endpoints**.
6. **Wayland problems**: focus stealing, hotkeys, cursor position, overlays.
7. **OCR accuracy limits**: vertical text, stylized or low-contrast fonts, Tesseract.
8. **Duplicate and garbage lines**.
9. **Overlay mechanics**: click-through stuck, positions not remembered, multi-monitor/DPI.

Reddit could not be read, so this ranking reflects GitHub, guides and forums.

### Cited Findings
**Antivirus.** LunaTranslator's docs say LunaSubprocess32.exe and LunaHost32.dll "are particularly likely to be considered as viruses" and tell users to add Defender exclusions. [Source](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/README.md) There are repeated issues: #525, #901, #1066, #1261 (Chrome blocked the download), #1353. [Source](https://github.com/HIllya51/LunaTranslator/issues?q=virus)

**Admin rights**
- Some games need Luna's `_admin.exe`, and installing under Program Files breaks it. [Source](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/README.md)
- YomiNinja's overlay turns black unless it runs as admin (30 comments). [Source](https://github.com/matt-m-o/YomiNinja/issues/15)

**Unhookable games.** H-code requests dominate Textractor's tracker: Malie, Emote/Artemis x64, Waffle. [Source](https://github.com/Artikash/Textractor/issues)

**Fullscreen**
- Translumo requires borderless or windowed mode; "translation window is under the game"; "Failed to capture screen" unless the target is active. [Source](https://github.com/ramjke/Translumo)
- ScreenTranslator's "Add support for full-screen applications" (#59) has been open since 2021, plus #166 "can't use the tool while in game". [Source](https://github.com/OneMoreGres/ScreenTranslator/issues?q=is%3Aissue+game)
- Translumo-LLM: "full-screen exclusive mode is incompatible with the overlay". [Source](https://github.com/Chaobs/Translumo-LLM)
- OverlayTrans: same point. [Source](https://github.com/KaiyuanGONG/OverlayTrans)
- Agent works around it by injecting into the Discord overlay. [Source](https://github.com/0xDC00/agent/releases.atom)
- GSM offers a hotkey-only mode for exclusive fullscreen. [Source](https://docs.gamesentenceminer.com/docs/features/overlay)

**Install fragility**
- UGTLive: "RTX 3070 detected as UNSUPPORTED" (#38), and repeated pytorch/pip install fixes in its changelog. [Source](https://github.com/SethRobinson/UGTLive/issues)
- Translumo: "EasyOCR package download failed… try VPN". [Source](https://github.com/ramjke/Translumo)
- owocr: "dbus-1 not found" and wl-paste dependency issues. [Source](https://github.com/AuroraWright/owocr/issues/73)
- YomiNinja fails to start on Arch, Debian and Mint. [Source](https://github.com/matt-m-o/YomiNinja/issues/77)

**MT breakage.** Translumo 2026: Google returns 404, DeepL is behind Cloudflare, Yandex shows a captcha. Many "Translator failed" issues were filed 2026-09-19 to 22. [Source](https://github.com/ramjke/Translumo/releases/tag/v.1.1.0); [Source](https://github.com/ramjke/Translumo/issues/312)

**Wayland and Linux**
- owocr: focus stealing. [Source](https://github.com/AuroraWright/owocr/issues/38)
- owocr: Wayland clipboard failures. [Source](https://github.com/AuroraWright/owocr/issues/25)
- meikipop: popups only over XWayland windows, multi-monitor broken. [Source](https://github.com/rtr46/meikipop/issues/94)
- meikipop on Hyprland: the PipeWire stream delivered only its first frame. [Source](https://github.com/rtr46/meikipop/issues/115)
- ScreenTranslator: "Can't run application in Gnome Wayland" (#124) and a black screen (#152). [Source](https://github.com/OneMoreGres/ScreenTranslator/issues?q=wayland)
- LunaTranslator: OCR black on Wayland under Wine (#909) and WebView2 broken under Wine/Proton (#1962), both closed "not planned". [Source](https://github.com/HIllya51/LunaTranslator/issues/909); [Source](https://github.com/HIllya51/LunaTranslator/issues/1962)

**OCR accuracy**
- Tesseract "can't even read perfectly solid text from a screenshot"; "Google lens is orders of magnitude better". [EndeavourOS forum](https://forum.endeavouros.com/t/is-there-an-application-that-can-translate-text-from-the-screen-automatically/53977)
- meikiocr has "poor accuracy for vertical text". [Source](https://github.com/rtr46/meikipop)
- In UGTLive, Manga OCR is the only vertical option and can't do horizontal text. [Source](https://github.com/SethRobinson/UGTLive)
- Decky missed Japanese menu text. [Source](https://steamdeckhq.com/news/decky-loader-plugin-translate-on-screen/)
- Crow needs an "invert" option for dark or low-contrast text. [Source](https://invent.kde.org/office/crow-translate/-/raw/master/README.md)
- Translumo supports only 5 OCR languages. [Source](https://github.com/ramjke/Translumo)

**Duplicates.** owocr produces endless near-duplicate lines when an engine can't read a character. [Source](https://github.com/AuroraWright/owocr/issues/72)

**Overlay mechanics**
- LunaTranslator #2367 (2026-06): "mouse click-through window cannot be released". [Source](https://github.com/HIllya51/LunaTranslator/issues?q=wine)
- Translumo issues: window position not remembered, opacity slider, multi-monitor, requests for multi-region capture. [Source](https://github.com/ramjke/Translumo/issues)
- UGTLive requests: multiple OCR regions (#34), disk cache (#33). [Source](https://github.com/SethRobinson/UGTLive/issues)
- YomiNinja: a request to keep focus on the previous window (#3). [Source](https://github.com/matt-m-o/YomiNinja/issues/3)
- GSM: Yomitan popup works only in the overlay's main window (#290). [Source](https://github.com/bpwhelan/GameSentenceMiner/issues/290)
- Capture exclusion makes overlays vanish from the user's own screenshots and recordings. [Source](https://github.com/SethRobinson/UGTLive)

**Bloat and trust.** LunaTranslator is called "more bloated than all of the other options" and "controversial for stealing code". [Source](https://vnclub.org/tools/)

**Abandonment.** "Has this been abandoned?" (YomiNinja; v0.10.0 stuck in Patreon early access). [Source](https://github.com/matt-m-o/YomiNinja/issues/79)

### Inferences
- The top pain points are about **plumbing**, not translation quality: capture, overlay, install, antivirus and platform.
- A single signed binary that installs cleanly, captures reliably, never steals focus, remembers per-game layouts and works on Wayland would address most documented complaints.

### Gaps
- **Reddit (r/visualnovels, r/LearnJapanese, r/SteamDeck, r/pcgaming) was inaccessible** to the research tools, so frequency and sentiment from Reddit are unconfirmed. In particular, complaints about latency, CPU/GPU load and stylized or outlined fonts in Reddit threads were not captured.
- No quantitative survey of complaint frequency exists. The ordering above is a judgment from issue-tracker volume.

---

## Q6. Linux / macOS capability, and what is missing for Wayland and handheld (Steam Deck / gamescope) users

### Takeaway
**Linux capture** is mostly solved: xdg-desktop-portal ScreenCast → PipeWire with a persisted restore token, the gamescope PipeWire node in Game Mode, or KWin/Spectacle. The **overlay** is the unsolved part:
- On Wayland, apps cannot freely position always-on-top windows, except through wlr-layer-shell, which GNOME/Mutter lacks.
- gamescope shows only one external overlay window per context, and it must be an X11 window tagged `GAMESCOPE_EXTERNAL_OVERLAY`.
- None of the learner tools surveyed uses layer-shell. GSM's overlay doesn't work on Linux, meikipop works only over XWayland windows, and Steam Deck Game Mode is unsupported by everything except Decky Translator (one-shot, inside Steam's UI) and possibly Sugoi Lens V3 (details unknown).

**macOS** is supported by owocr, meikipop (community), GSM (Apple Silicon only), Easydict (popup only), comic-translate and Koharu. There is no in-place real-time game overlay.

### Cited Findings
**Wayland capture**
- **owocr:** portal ScreenCast → PipeWire → GStreamer `pipewiresrc`. [Source](https://github.com/AuroraWright/owocr/blob/master/owocr/wayland_mss_shim.py)
  - The portal picker becomes a "virtual screen"; window names can't be used on Wayland.
  - 1.26.8 dropped python-dbus and persists the portal selection with a restore token. [Source](https://github.com/AuroraWright/owocr/releases)
  - Wayland clipboard needs `ext-data-control` (KDE yes, GNOME no), and the wl-clipboard fallback "will try to steal your focus constantly".
  - Hotkeys may fail on GNOME; the workaround is uinput.
  - On X11 it "partially works" with no window capture.
  
  [Source](https://github.com/AuroraWright/owocr)
- **meikipop:** the same shim. [Source](https://github.com/rtr46/meikipop/blob/main/src/meikipop/screenshot/wayland_mss_shim.py)
- **Crow:** KWin ScreenShot2; no global shortcuts on Wayland. [Source](https://invent.kde.org/office/crow-translate/-/raw/master/README.md)
- **GameTranslator Linux:** grim and Spectacle. [Source](https://teknolojikadam.itch.io/gametranslatorlinux)
- **Screenshot portal:** `org.freedesktop.portal.Screenshot` v3 has `interactive`, `modal` and `target` and returns a file URI, which suits one-shot capture rather than streaming. [Source](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Screenshot.html)

**Wayland overlays**
- YomiNinja's README says "Wayland is not supported due to its limitations with global shortcuts and window positioning" (X11 needs xdotool). [Source](https://github.com/matt-m-o/YomiNinja) Its v0.9.1 notes claim "Initial support for the Wayland window system (tested on Nobara KDE and Ubuntu GNOME)", which contradicts the README. [Source](https://github.com/matt-m-o/YomiNinja/releases/tag/v0.9.1)
- meikipop calls Wayland "alpha" and advises testing "on a windowed xwayland application". Its Wayland contributor: "no easy way I can fully support Wayland… isn't 100% guaranteed to be possible with QT". [Source](https://github.com/rtr46/meikipop); [Source](https://github.com/rtr46/meikipop/issues/94)
- GSM's Linux docs say "The game overlay feature is not functional on Linux at this time"; global hotkeys are disabled and GNOME can steal focus. [Source](https://docs.gamesentenceminer.com/docs/getting-started/linux)
- **wlr-layer-shell** offers background, bottom, top and overlay layers, an empty input region for click-through, and keyboard interactivity of none, exclusive or on-demand. Support per [wayland.app](https://wayland.app/protocols/wlr-layer-shell-unstable-v1):
  - **Full:** Hyprland, KWin, niri.
  - **Partial:** Sway, labwc, river, Wayfire, COSMIC, Mir, and gamescope.
  - **None:** Mutter (GNOME), Weston, Cage.
- Mutter's "Implement layer_shell protocol" issue #973 was opened and closed on 2019-12-14. [Source](https://gitlab.gnome.org/GNOME/mutter/-/issues/973)

**gamescope** [Source](https://raw.githubusercontent.com/ValveSoftware/gamescope/master/src/steamcompmgr.cpp)
- Two X11 atoms exist: `STEAM_OVERLAY` and `GAMESCOPE_EXTERNAL_OVERLAY`.
- Only one external-overlay window is chosen per context: the highest-opacity untagged one. **It competes with MangoHud's mangoapp.**
- Set the atom with `xprop -f GAMESCOPE_EXTERNAL_OVERLAY 32c -set GAMESCOPE_EXTERNAL_OVERLAY 1 -id <win>`. A PR to add this to Electron (#45387) was closed unmerged on 2025-01-31. [Source](https://github.com/electron/electron/pull/45387)
- The feature was originally requested in 2021. [Source](https://github.com/ValveSoftware/gamescope/issues/288)
- A 2026-09-22 bug showed that an overlay window that becomes Withdrawn stops being treated as the external overlay (fixed via PR #2431). `GAMESCOPE_NO_FOCUS` is the no-focus hint. [Source](https://github.com/ValveSoftware/gamescope/issues/2430)

**Steam Deck**
- **GSM:** "Using GSM in Game mode is not currently supported… As long as GSM uses OBS for capture, it will likely not be supported without some major rewrite". Desktop Mode only, and the overlay there is "experimental". [Source](https://docs.gamesentenceminer.com/docs/getting-started/deck)
- **meikipop:** broke on SteamOS 3.8.1, where Wayland became the default desktop session. It worked again after switching to legacy X11; a later flatpak "for wayland (and therefore steam os)" fixed it, and users avoid installing system deps on immutable SteamOS. [Source](https://github.com/rtr46/meikipop/issues/93); [Source](https://github.com/rtr46/meikipop/releases/tag/v2.0.3)
- **Decky Translator:** Game Mode only, one-shot via L4, rendered inside Steam's UI. There is a `pause_game_on_overlay` option and known black-screen captures. [Source](https://github.com/cat-in-a-box/Decky-Translator)
- **LunaTranslator** Decky/gamescope overlay PR closed. [Source](https://github.com/HIllya51/LunaTranslator/issues/2019)

**Linux packaging status**
- ScreenTranslator ships an AppImage but is broken on GNOME Wayland. [Source](https://github.com/OneMoreGres/ScreenTranslator/issues?q=wayland)
- GSM ships a Linux AppImage. [Source](https://github.com/bpwhelan/GameSentenceMiner/releases)
- Agent has a native Linux build, but it is stale. [Source](https://github.com/0xDC00/agent/releases.atom)
- Translumo's Linux request (#91) was closed. [Source](https://github.com/ramjke/Translumo/issues?q=linux)

**macOS**
- **owocr:** packaged builds, Apple Live Text/VisionKit (vertical text on Sonoma) and Apple Vision engines. Needs Accessibility and Screen Capture permissions. [Source](https://github.com/AuroraWright/owocr)
- **meikipop:** macOS through community contributions. [Source](https://github.com/rtr46/meikipop)
- **GSM:** Apple Silicon only; Intel was dropped. [Source](https://github.com/bpwhelan/GameSentenceMiner/releases)
- **YomiNinja:** Apple Vision engine. [Source](https://github.com/matt-m-o/YomiNinja)
- **Easydict:** popup results only. [Source](https://github.com/tisfeng/Easydict)
- **ScreenTranslator:** "OS X: currently not supported". [Source](https://github.com/OneMoreGres/ScreenTranslator)
- **Game2Text:** needed the screen-recording permission. [Source](https://github.com/mathewthe2/Game2Text)
- **Apple frameworks:** Vision plus `TranslationSession(installedSource:)` give an on-device pipeline with no model downloads. [Source](https://developer.apple.com/documentation/translation/translationsession.md)

### Inferences
**Missing for Wayland users**
- A click-through, always-on-top, freely movable overlay that works on GNOME as well as KDE and wlroots compositors.
- Global hotkeys without uinput hacks: portal GlobalShortcuts, where available, is the natural route, though it is unverified here.
- Cursor-position access for hover lookups.
- Multi-monitor and fractional-scaling correctness.
- No focus stealing.
- A one-time capture consent with a persisted restore token.

**Missing for Steam Deck / gamescope users**
- Continuous, not one-shot, translation in Game Mode.
- An overlay window that is a proper `GAMESCOPE_EXTERNAL_OVERLAY` X11 window, or a Decky-integrated renderer, without fighting mangoapp for the slot.
- Gamepad-only control.
- Capture from the gamescope PipeWire node without a portal prompt.
- Offline models that fit the Deck's APU and 16 GB of shared RAM. Decky ships NLLB 1.3B and Screen-AI as a precedent.
- Flatpak distribution for immutable SteamOS.

**Backend plan:** an architecture with per-environment overlay backends:
- Win32 layered window
- macOS NSPanel
- X11 override-redirect
- wlr-layer-shell
- GNOME Shell extension
- gamescope external overlay
- Decky/Steam UI

This would be unique in the field.

### Gaps
- Whether gamescope actually implements layer-shell (wayland.app lists it as "partial") was not verified in gamescope source.
- Maintainer rationale on Mutter #973 could not be read.
- xdg-desktop-portal GlobalShortcuts availability across GNOME and KDE versions was not researched in this pass.
- NormCap's and Frog's exact Wayland capture backends are unconfirmed.
- r/SteamDeck user practices are unconfirmed (Reddit inaccessible).
- Sugoi Lens V3's SteamOS implementation is unknown.

---

## Q7. Learning-oriented features users love (hover dictionary, furigana, Anki mining, history/backlog)

### Takeaway
Learners love three things:
1. **Instant hover lookup directly on the game text.** Yomitan-compatible text in the DOM or an embedded Yomitan, or meikipop-style hover OCR.
2. **One-keystroke Anki cards** with the sentence, a screenshot and voice audio (GSM).
3. **Mining from history/backlog.**

The winning architectural pattern is to put real, selectable text, with geometry, over the image so that existing browser dictionary extensions (Yomitan) work unchanged. Alternatively, call the Yomitan API.

### Cited Findings
**Texthooker workflow**
- Textractor → WebSocket extension (`ws://localhost:6677`) → texthooker page (Renji-XD texthooker-ui) → Yomitan → Anki. vnclub guide updated 2026-03-26. [Source](https://vnclub.org/textractor-guide/)
- Readers then "hold Shift to look up a word". [Source](https://learnjapanese.moe/vn/)
- **texthooker-ui** (MIT): [Source](https://github.com/Renji-XD/texthooker-ui)
  - Inputs: multiple WebSocket sources, a clipboard monitor, or paste.
  - Dedup against the last n lines, character counts, a timer, a floating window and custom CSS.
  - "Not actively worked on"; it points users to GSM.

**Yomitan.** The successor to Yomichan (sunset 2023-02-26). GPL-3.0, release 26.9.8.0 in September 2026. [Source](https://github.com/yomidevs/yomitan); [Source](https://github.com/yomidevs/yomitan/releases.atom)
- The opt-in **Yomitan API** native-messaging bridge serves `http://127.0.0.1:19633` with `/termEntries`, `/kanjiEntries`, `/tokenize` and `/ankiFields`. External apps can query the user's own dictionaries. [Source](https://github.com/yomidevs/yomitan-api)

**GameSentenceMiner**: "sits between your game and Anki, handling audio recording, screenshots, and OCR". [Source](https://github.com/bpwhelan/GameSentenceMiner)
- **Mining:** VAD-trimmed voice lines from the OBS replay buffer, screenshots or GIFs, mining from history, multi-line cards, a stats dashboard and a kanji grid.
- **Overlay:** [Source](https://docs.gamesentenceminer.com/docs/features/overlay)
  - "Transparent, always-on-top window", click-through except over detected text.
  - Word-level OCR boxes mapped to screen coordinates, accounting for Magpie scaling.
  - "A modified Yomitan fork is built into the overlay".
  - In-game furigana, a minimum character size setting that filters furigana, and gamepad word navigation via MeCab.
- **Status:** Electron ^43. [Source](https://github.com/bpwhelan/GameSentenceMiner/blob/main/package.json) v2026.10.0 was released 2026-10-04. [Source](https://pypi.org/project/GameSentenceMiner/)

**meikipop.** A "universal japanese ocr popup dictionary": hover the mouse (with a hotkey, or with no hotkey in auto mode) to get a popup. [Source](https://github.com/rtr46/meikipop)
- Explicitly "not an srs-mining tool".
- OCR options: meikiocr (local ONNX, trained on game text, Apache-2.0, pitched as "a much-needed local ocr solution for linux users"), Lens, Screen AI, or owocr. [Source](https://github.com/rtr46/meikiocr)
- v2.0.5 released 2026-09-25. [Source](https://github.com/rtr46/meikipop/releases.atom)

**YomiNinja.** "The extracted text overlays the original content", so 10ten and Yomitan (bundled as Chrome extensions in Electron) work on it. Anki, history and translation were planned but never shipped. [Source](https://github.com/matt-m-o/YomiNinja) Users call it "convenient… popping text windows directly on top of the game text". [Source](https://github.com/matt-m-o/YomiNinja/issues/79)

**mokuro and mokuro-reader**
- mokuro stores per-page blocks as `{box, vertical, font_size, lines_coords, lines}`, chunks long lines and rotates vertical crops before OCR. [Source](https://github.com/kha-white/mokuro/blob/master/mokuro/manga_page_ocr.py)
- The legacy reader overlays absolutely positioned divs with `writing-mode: vertical-rl`; text is hidden until hover so Yomitan can scan real DOM text. [Source](https://github.com/kha-white/mokuro/blob/master/mokuro/legacy/overlay_generator.py)
- mokuro-reader (now Gnathonic) adds AnkiConnect cards with image cropping, cloud sync and reading-speed stats. v1.10.0 released 2026-10-03. [Source](https://github.com/Gnathonic/mokuro-reader); [Source](https://github.com/Gnathonic/mokuro-reader/releases.atom)
- manga-ocr reads multi-line vertical and horizontal text with furigana in one pass. [Source](https://github.com/kha-white/manga-ocr)

**JL** (Windows, .NET 9, Apache-2.0). A popup dictionary fed by clipboard or WebSocket. [Source](https://github.com/rampaa/JL)
- Features: Anki mining, backlog, pass-through mode, stays topmost (works with Magpie), focus-less operation, stats.
- 4.3.0 released 2026-03-22.

**LunaTranslator**: MeCab furigana, AnkiConnect, Yomitan integration and a `/api/mecab` endpoint. [Source](https://github.com/HIllya51/LunaTranslator); [Source](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/apiservice.md)

**Translumo** has an AnkiService. [Source](https://github.com/ramjke/Translumo/tree/master/src/Translumo/Services)

**Game2Text**: AnkiConnect cards with screenshots and audio. [Source](https://github.com/mathewthe2/Game2Text)

**Books**
- **ッツ (ttu) Ebook Reader**: web EPUB reader for Yomitan, vertical and horizontal, furigana settings, "maintenance only", BSD-3. [Source](https://github.com/ttu-ttu/ebook-reader)
- **Hoshi Reader**: iOS, Android and desktop EPUB readers with Yomitan lookup and Anki mining. [Source](https://github.com/Manhhao/Hoshi-Reader); [Source](https://github.com/HuangAntimony/Hoshi-Reader-Android)
- **Jidoujisho**: mobile immersion suite, last push 2025-10-20. [Source](https://github.com/arianneorpilla/jidoujisho)
- **Sugoi Toolkit V25**: added an EPUB translator. [Source](https://blog.sugoitoolkit.com/sugoi-toolkit-v25/)

### Inferences
- A screen translator that also renders OCR/hook text as an invisible-but-selectable text layer with per-word geometry gets several things almost for free:
  - hover dictionary
  - "show original / show translation / show both" toggles
  - furigana rendering
  - Anki export
- It should also expose a texthooker-compatible WebSocket and the Yomitan API, which keeps power users' existing setups working.
- Translation users and learners overlap: GSM added AI translation and Luna added Anki. Offering a "learn mode" (original + furigana + hover lookup) and a "read mode" (translation only) in one overlay is a differentiator.

### Gaps
- No Reddit or TMW opinion data on which learning features matter most (Reddit inaccessible; TMW pages 404'd for the learner agent).
- How GSM's overlay behaves on macOS was not verified.
- Kanjitomo desktop details: only the stale library (last push 2021) was found.

---

## Q8. Synthesis: gaps & opportunities, and must-have features for a serious competitor

### Takeaway
The open position is a polished, open, cross-platform (Windows, macOS, X11, Wayland including GNOME, gamescope Game Mode) **continuous** translator. It would:
- ingest hooks, OCR and clipboard;
- use best-in-class stability detection;
- use context-aware LLM or local translation with streaming;
- render a beautiful, freely movable overlay with an in-place mode and a selectable-text layer for learners.

Every existing tool misses at least two of these. LunaTranslator and UGTLive are Windows-only, the learner tools are weak on Wayland and Game Mode, Decky is one-shot, Sugoi Lens is closed and opaque, and the manga tools are offline-only.

### Cited Findings
**Real-time LLM/OCR translators are Windows-only**
- LunaTranslator. [Source](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/README.md)
- Translumo. [Source](https://github.com/ramjke/Translumo/blob/master/src/Translumo/Translumo.csproj)
- UGTLive (NVIDIA only). [Source](https://github.com/SethRobinson/UGTLive)
- OverlayTrans. [Source](https://github.com/KaiyuanGONG/OverlayTrans)
- GameTranslate. [Source](https://godnoken.itch.io/gametranslate)

**Linux and handheld coverage is thin or one-shot**
- Decky: L4 one-shot, Game Mode only. [Source](https://github.com/cat-in-a-box/Decky-Translator)
- Crow: one-shot. [Source](https://invent.kde.org/office/crow-translate/-/raw/master/README.md)
- GameTranslator Linux: "every few seconds", Google only. [Source](https://teknolojikadam.itch.io/gametranslatorlinux)
- Sugoi Lens V3: claims SteamOS, Patreon-first. [Source](https://blog.sugoitoolkit.com/sugoi-lens-v3/)
- Linux users report nothing does "more than just a single image at a time". [Source](https://forum.garudalinux.org/t/is-there-a-google-lens-live-translation-of-text-program-for-desktop/36145)

**The rendering-quality bar is Google Lens's erase-and-replace.** [Source](https://techcrunch.com/?p=2408146) Among real-time tools, only UGTLive does colour-matched in-place replacement. [Source](https://github.com/SethRobinson/UGTLive) The manga tools inpaint offline. [Source](https://github.com/ogkalu2/comic-translate)

**Demand for on-device or private translation:** Live Captions, which is audio-only and requires a Copilot+ PC. [Source](https://support.microsoft.com/windows/b52da59c-14b8-4031-aeeb-f6a47e6055df)

**Free-endpoint fragility.** [Source](https://github.com/ramjke/Translumo/releases/tag/v.1.1.0)

**Many maintenance-mode or dormant projects**

| Project | State | Source |
|---|---|---|
| Textractor | last upstream release 2022 | [Source](https://github.com/Artikash/Textractor/releases.atom) |
| ScreenTranslator | "almost abandoned" | [Source](https://github.com/OneMoreGres/ScreenTranslator) |
| Capture2Text | last version 2022 | [Source](https://sourceforge.net/projects/capture2text/files/Capture2Text/) |
| Game2Text | last release 2021 | [Source](https://github.com/mathewthe2/Game2Text/releases.atom) |
| Poricom | last release 2023 | [Source](https://github.com/bluaxees/Poricom/releases.atom) |
| Agent | last release 2024 | [Source](https://github.com/0xDC00/agent/releases.atom) |
| YomiNinja | last release 2025-08 | [Source](https://github.com/matt-m-o/YomiNinja/releases.atom) |
| texthooker-ui | "not actively worked on" | [Source](https://github.com/Renji-XD/texthooker-ui) |

**Paying audience for an offline, easy JA→EN product:** Sugoi has about 937 patrons. [Source](https://www.patreon.com/mingshiba)

**Cross-platform GPU pipeline is feasible:** Koharu ships a Rust pipeline with CUDA, ROCm, Metal and Vulkan. [Source](https://github.com/mayocream/koharu)

### Inferences

**Gaps & opportunities** (synthesis, ranked by our judgment of impact):
1. **Continuous translation on Linux Wayland, including GNOME, and gamescope Game Mode.**
   - Nobody ships it well.
   - Needs per-compositor overlay backends: layer-shell for KDE/Hyprland/Sway/niri/COSMIC, a GNOME Shell extension, an XWayland fallback, and a gamescope `GAMESCOPE_EXTERNAL_OVERLAY` window or Decky/Steam-UI renderer.
   - Needs portal ScreenCast with a restore token, plus the gamescope PipeWire node for capture.
2. **Overlay polish as a first-class product.** Today's overlays are utilitarian chat boxes (Translumo), Qt panels (Luna) or Electron windows (GSM, YomiNinja). The polish includes:
   - Typography: font, outline/shadow and auto-contrast.
   - Behaviour: snap-to-dialogue-box, per-game remembered layout, and a Live Captions-style docked/floating choice.
   - Smooth streaming text and no focus stealing.
   - Gamepad control and HiDPI/multi-monitor correctness.
3. **An "on top of the dialogue box" mode that works.**
   - Needs self-capture exclusion on every OS.
   - Needs auto-sampled background (Luna) or colour detection (UGTLive).
   - Optionally fast inpainting for static VN boxes.
   - This approaches Lens-quality in place without a full manga pipeline.
4. **Best-of-breed stability detection, combined:**
   - owocr's line-diff, line recovery, furigana filter and two-pass changed-region re-OCR
   - Translumo's adaptive typewriter polling and fuzzy cache
   - UGTLive's settle and max-settle
   - Luna's input-triggered mode
   - OverlayTrans's stale-generation IDs
5. **Hook ecosystem without antivirus pain.**
   - Ingest the Textractor, Chenx221, Luna and Agent WebSockets plus the clipboard.
   - Optionally ship a separately signed hook helper, with Proton-prefix launch helpers for Linux.
   - Keep the default install injection-free.
6. **Zero-friction install.**
   - No Python, pytorch or CUDA. Use ONNX Runtime, DirectML, CoreML or Vulkan backends in a single signed binary.
   - Use OS OCR where it is good: Windows OneOCR/Windows OCR, Apple Vision.
   - Bundle a local Japanese-capable OCR such as PaddleOCR, manga-ocr or meikiocr-class models via ONNX.
7. **Robust translation backends.**
   - Official APIs: DeepL (free `context`), Azure, Google.
   - BYO OpenAI-compatible LLM, including Ollama, llama.cpp and LM Studio.
   - An offline CPU fallback (Bergamot-class), plus optional local LLMs downloaded on demand to respect NC licenses.
   - Never default to scraped endpoints.
8. **Context engine:**
   - N previous lines and speaker names.
   - A per-game glossary injected only on match, VNDB auto-seeding, and a translation cache or memory.
   - Optional scene summary (GSM, game-screen-translator), streaming, and thinking off.
9. **Learner layer in the same overlay:**
   - Selectable text with geometry and a Yomitan-compatible DOM, or the Yomitan API.
   - Furigana, hover dictionary, backlog/history, and Anki export with a screenshot, optionally with audio.
   - A texthooker-compatible WebSocket out.
10. **macOS in-place game and manga overlay.** It is under-served. Vision OCR and the Translation framework allow a fully on-device default.
11. **Books and e-readers.** Accessibility-API text extraction from reader apps is an unexplored route (unverified). The existing book tools are separate readers (ttu, Hoshi).
12. **Openness and longevity.** An open, well-maintained project with a stable plugin and WebSocket API addresses the "abandoned/Patreon-gated" fatigue (YomiNinja, Sugoi, Textractor).

**Must-have features for any serious competitor** (synthesis):

*Input*
- Multiple saved OCR regions per game.
- Whole-window capture that follows the window.
- Hotkey and gamepad "translate once".
- Continuous mode.
- Click/Enter-triggered mode.
- Hook ingest via WebSocket (6677 and Luna formats) and the clipboard.
- Optional VLM "read the image directly" mode for stylized or vertical text.

*Detection*
- Change gate, then settle/max-settle, then line-level text diff with fuzzy dedup.
- Typewriter handling, furigana filtering and repetition-filter presets for hooks.
- Exclusion zones.
- Self-capture exclusion.
- Pause while our own UI covers the region.

*OCR*
- Strong local Japanese OCR for both vertical and horizontal text.
- OS-native engines where good.
- Optional cloud (Lens, Bing, GCV) and two-pass refinement.
- Editable OCR text.

*Translation*
- Official MT APIs plus a BYO LLM (OpenAI-compatible, local servers).
- Offline fallback.
- Streaming; context lines; speaker names; glossary with match-only injection; VNDB names.
- Cache.
- Stale-request cancellation.
- Pre/post regex.

*Overlay*
- Frameless, freely movable and resizable anywhere, including over the dialogue box.
- Click-through toggle that can always be released, via hotkey or a toolbar hover zone.
- Opacity and background styling with outline/shadow; font choice.
- Docked or floating modes.
- In-place per-block mode with colour sampling.
- Original/translation/both toggle.
- Transcript/backlog window.
- Per-game remembered layout.
- No focus stealing.
- Multi-monitor and HiDPI correctness.
- Gamepad navigation.

*Platform*
- **Windows:** borderless guidance, `WDA_EXCLUDEFROMCAPTURE`, a signed binary.
- **macOS:** proper permission onboarding.
- **Linux:**
  - X11
  - Wayland via portal with restore token, layer-shell and a GNOME extension
  - gamescope external overlay or Decky
  - Flatpak
- Gamepad-first UX for handhelds.

*Learner*
- Hover dictionary or Yomitan compatibility.
- Furigana.
- Anki export.
- History.
- WebSocket and local HTTP API out.

### Gaps
- The impact ranking above is a judgment, not data. There is no user survey or Reddit sentiment (Reddit inaccessible).
- Sugoi Lens V3's actual Linux and gamescope capabilities are unknown, and they determine how "open" the SteamOS niche really is.
- Feasibility of capture-exclusion on Wayland and gamescope, and of a GNOME Shell extension overlay, needs dedicated technical research.
