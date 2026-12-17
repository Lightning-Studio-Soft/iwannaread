# OCR Engines for a Real-Time Rust Screen Translator (state as of October 2026)

Scope: OCR options for on-screen text (games, VNs, manga, e-books, UI) on Windows/macOS/Linux, called from Rust, with a target of well under ~500 ms from screen to translation on ordinary laptops and AMD-APU handhelds (Steam Deck, ROG Ally, Legion Go), no NVIDIA GPU required. Primary content: Japanese (horizontal and vertical, furigana, stylized and outlined fonts), plus Chinese, Korean, English and European languages.

Research note: the shared web-search budget ran out partway through. The later findings come from direct fetches of primary pages (GitHub, Microsoft Learn, Apple, crates.io API, PaddleOCR docs, Google and Anthropic pricing pages). Items that could not be checked are listed under the Gaps headings.

---

## Q1. Platform-native engines: Windows.Media.Ocr, Windows AI TextRecognizer, Snipping Tool OneOCR, Apple Vision / Live Text, Chrome Screen AI, and Linux

### Takeaway
- **Windows.** The best local Japanese engine is OneOCR, the undocumented engine inside Snipping Tool. It is not licensed for third-party use. The documented Windows.Media.Ocr (WinRT) runs everywhere but is regarded as weaker. The newer Windows AI `TextRecognizer` runs **only on Copilot+ NPUs**, which rules it out for most target hardware (no CPU or GPU fallback).
- **macOS.** Apple Live Text (VisionKit) is among the best local engines and has read vertical text since Sonoma. The Vision `RecognizeTextRequest` is the documented API.
- **Linux.** There is no OS OCR engine. The closest equivalent is Chrome's proprietary "Screen AI" library, which owocr rates as "possibly the best local engine to date" but which has no license for redistribution.

### Cited Findings

**Windows.Media.Ocr (WinRT `OcrEngine`)**
- The API has been available since Windows 10 (10.0.10240). `RecognizeAsync(SoftwareBitmap)` returns `OcrResult`, which contains lines (`OcrLine`), which contain words (`OcrWord`) with text and position. Other members: `AvailableRecognizerLanguages`, `IsLanguageSupported`, `TryCreateFromLanguage`, `TryCreateFromUserProfileLanguages` and `MaxImageDimension`. — [Microsoft Learn: OcrEngine](https://learn.microsoft.com/en-us/uwp/api/windows.media.ocr.ocrengine)
- Recognition languages are those installed on the device (`AvailableRecognizerLanguages`, "Returns a collection of all available OCR languages on the device"). — [Microsoft Learn: OcrEngine](https://learn.microsoft.com/en-us/uwp/api/windows.media.ocr.ocrengine)
- Microsoft calls it "legacy": the Windows AI text recognition APIs are described as "faster and more accurate than the legacy Windows.Media.Ocr.OcrEngine APIs". — [Microsoft Learn: Text recognition in Windows App SDK](https://learn.microsoft.com/en-us/windows/ai/apis/text-recognition) (page dated 2026-10-01)
- owocr supports "WinRT OCR" (Windows 10/11, also usable on a remote VM), but marks only OneOCR as "Recommended" on Windows. — [owocr README](https://github.com/AuroraWright/owocr)
- Translumo, a real-time game translator, recommends that users "always keep Windows OCR turned on as it's the most effective OCR for primary text detection with less impact on performance". Its highest-precision mode combines Tesseract, Windows OCR and EasyOCR. — [Translumo README (mirror)](https://cdn.jsdelivr.net/gh/ramjke/translumo@master/README.md), via search summary

**Windows AI APIs `TextRecognizer` (Windows App SDK, `Microsoft.Windows.AI.Imaging`)**
- "They run exclusively on devices with a neural processing unit (NPU)". The API reports characters, words, lines, polygon boundaries and per-word `MatchConfidence`. `TextRecognizer.EnsureReadyAsync()` installs the model if needed. Microsoft notes that "Characters that are illegible or small in size can generate inaccurate results." — [Microsoft Learn: Text recognition](https://learn.microsoft.com/en-us/windows/ai/apis/text-recognition) (2026-10-01)
- Hardware support table (as of 2026-10-02): Text Recognition (OCR) is "✅ Available" on NPU (Copilot+ PC), "❌ Not supported" on GPU and "❌ Not supported" on CPU. Other Windows AI APIs (Phi Silica, Speech, VSR) have been extended to GPU or CPU, but OCR has not. The text-recognition APIs ship in Windows App SDK 1.7.1+ ("All other APIs"). — [Microsoft Learn: What are Windows AI APIs?](https://learn.microsoft.com/en-us/windows/ai/apis/)
- No supported-language list for `TextRecognizer` was found on the Microsoft Learn pages fetched. — [Text recognition page](https://learn.microsoft.com/en-us/windows/ai/apis/text-recognition)

**Snipping Tool "OneOCR" (`oneocr.dll`)**
- owocr calls OneOCR "Windows 10/11 only - Recommended" and "One of the best local engines to date". On Windows 11, setup is automatic when Snipping Tool from the Microsoft Store is installed. Windows 10 "requires copying 3 system files from Windows 11". It can also run as a server on a Windows VM that other machines reach over the network. — [owocr README (raw)](https://raw.githubusercontent.com/AuroraWright/owocr/master/README.md)
- The `oneocr` Python wrapper (v1.0.12, released 2026-02-22, MIT-licensed) needs `oneocr.dll`, `oneocr.onemodel` and `onnxruntime.dll`. Users obtain them by downloading the `Microsoft.ScreenSketch` (Snipping Tool) package through store.rg-adguard.net, extracting it, and copying the files to `~/.config/oneocr`. Output includes the overall text, a `text_angle`, lines with bounding rectangles, and words with quad boxes and `confidence`. The page carries **no legal disclaimer** about the Microsoft binaries. — [PyPI: oneocr](https://pypi.org/project/oneocr/)
- The wrapper's MIT license covers only the wrapper code. Redistributing the DLL and model files extracted from Snipping Tool "may be subject to different licensing terms set by Microsoft." — [PyPI: oneocr](https://pypi.org/project/oneocr/), via search summary

**Apple Vision / VisionKit Live Text**
- Swift `RecognizeTextRequest.supportedRecognitionLanguages` is available on macOS 15.0+, iOS/iPadOS 18.0+ and visionOS 2.0+. Supported languages are queried at runtime. — [Apple Developer: supportedRecognitionLanguages](https://developer.apple.com/documentation/vision/recognizetextrequest/supportedrecognitionlanguages.md)
- owocr on Apple Live Text: "macOS only - Recommended", "One of the best local engines to date", built on VisionKit, with vertical text reading added in Sonoma. "Apple Vision framework" is listed separately as the older predecessor. — [owocr README](https://github.com/AuroraWright/owocr)
- vnclub's guide (updated 2026-02-16) calls Apple Live Text the "best local engine on Mac, vertical text support on Sonoma+". — [vnclub OwOCR guide](https://vnclub.org/owocr-guide/)
- **Measured (ocrmac Python wrapper, MacBook Pro M3 Max, ocrmac's own sample image):** Vision `accurate` took 207 ms ± 1.49 ms, Vision `fast` 131 ms ± 0.7 ms, and `livetext` 174 ms ± 4.12 ms. LiveText needs macOS Sonoma or later, exposes no `recognition_level` or `confidence_threshold`, and always reports confidence = 1. `fast` mode supports fewer languages than `accurate`. — [ocrmac README](https://github.com/straussmaximilian/ocrmac)
- Japanese (ja-JP), Korean, and Simplified and Traditional Chinese appear among VNRecognizeTextRequest languages according to secondary search summaries. Verify at runtime. — [Apple Developer forum thread](https://developer.apple.com/forums/thread/651054) (secondary; content not fetched directly)

**Chrome Screen AI (the closest thing Linux has)**
- "Chrome Screen AI library provides two on-device functionalities: Main Content Extraction and OCR". It is built for ChromeOS, Linux, Mac and Windows. ChromeOS gets it as a DLC; Linux, Mac and Windows get it "on-demand through the component updater". Processing is fully on-device. — [Chromium services/screen_ai README](https://chromium.googlesource.com/chromium/src/+/main/services/screen_ai/README.md)
- The library is developed in Google's internal repository (google3), and the README gives no license statement for it. — [Chromium services/screen_ai README](https://chromium.googlesource.com/chromium/src/+/main/services/screen_ai/README.md)
- owocr on Chrome Screen AI: "Possibly the best local engine to date". It is cross-platform, sets itself up automatically, and can be installed manually by extracting a zip to `.config/screen_ai`. — [owocr README](https://github.com/AuroraWright/owocr)
- meikipop on Chrome Screen AI: Windows and Linux only, "Good for general text", manual setup, and it "auto-resizes images to maximum 2000x2000 pixels". — [meikipop docs: OCR providers](https://mintlify.wiki/rtr46/meikipop/advanced/ocr-providers)
- A third-party .NET project (Vellum) loads `chrome_screen_ai.dll` / `libchromescreenai.so` directly, which shows the library can be called without a browser. — search summary referencing [NuGet Ocr.Vellum.Cli](https://www.nuget.org/packages/ocr.vellum.cli)

**Linux**
- vnclub's guide recommends meikiocr as "best for Linux, supports GPU acceleration". It names no OS-native Linux engine. — [vnclub OwOCR guide](https://vnclub.org/owocr-guide/)

### Inferences
- **The Windows AI `TextRecognizer` is out of scope for the target hardware.** It requires a Copilot+ NPU. Steam Deck and older handhelds lack one, and Microsoft has explicitly not extended OCR to GPU or CPU. At most it is an optional path on Copilot+ laptops.
- **OneOCR should not be bundled.** Redistributing `oneocr.dll` or `oneocr.onemodel` would mean shipping Microsoft binaries with no license grant. A defensible option is an opt-in "use the Snipping Tool engine already installed on this PC" mode that loads the files from the user's own installation, as owocr does. Even so, it depends on an undocumented private ABI that can break with any Snipping Tool update, and Microsoft's license terms may forbid it. This needs legal review.
- **Chrome Screen AI is in the same legal position.** It is a proprietary Google binary delivered by the component updater, so the app should not redistribute it. Using an existing local copy is an opt-in grey area.
- **On Linux, "native OCR" means bundling an engine.** In practice that is ONNX models such as PaddleOCR or meikiocr.
- Windows.Media.Ocr is a reasonable zero-download fallback for Latin scripts and possibly Japanese on Windows. Its quality for stylized Japanese game text was not measured in any source found.

### Gaps
- No quantitative accuracy comparison of Windows.Media.Ocr and OneOCR on Japanese game or VN text was found. Whether Windows.Media.Ocr handles vertical Japanese was not confirmed.
- The exact PowerShell or OCR-capability language-pack installation steps were not verified from a primary source this session. The commonly cited `Add-WindowsCapability -Online -Name "Language.OCR~~~ja-JP~0.0.1.0"` is unverified.
- The Snipping Tool / Microsoft Store license text was not reviewed. The legality of loading OneOCR remains inference.
- The supported-language list for Windows AI `TextRecognizer` was not found.
- Whether the Vision (non-Live-Text) `RecognizeTextRequest` supports vertical Japanese, and what `MaxImageDimension` returns, were not confirmed.

---

## Q2. Cross-platform local engines: PaddleOCR PP-OCRv5/v6 and PaddleOCR-VL, RapidOCR, manga-ocr, meikiocr, NDLOCR-Lite, Tesseract, EasyOCR, Surya, docTR, Florence-2, and small VLMs (accuracy, speed, size, license, languages, vertical text)

### Takeaway
- **Classic two-stage detector + recognizer engines** (PaddleOCR PP-OCRv5/v6, meikiocr) are the only bundled options that fit a sub-500 ms CPU budget on APUs. They are Apache-2.0 licensed and small: a few MB to about 80 MB.
- **PP-OCRv6** (released 2026-06-11) unifies Chinese, English, Japanese and 46 Latin-script languages in tiny, small and medium sizes. Korean needs the separate `korean_PP-OCRv5_mobile_rec` model.
- **meikiocr** is the Japanese-game specialist: Apache-2.0, ONNX, "comparable to OneOCR". Its vertical-text support is beta.
- **manga-ocr** is still the reference for manga and vertical Japanese crops, but at about 400 MB it is a heavier, recognition-only model.
- **Document VLMs** (PaddleOCR-VL-1.5/1.6, GLM-OCR, MinerU, dots.ocr, DeepSeek-OCR-2, HunyuanOCR-1.5) lead document benchmarks such as OmniDocBench. They are 0.9–3B parameters and too slow for real-time use on APUs. Their benchmarks are document-centric, not game- or manga-centric.

### Cited Findings

**PaddleOCR PP-OCRv5 (PaddleOCR 3.0, 2025)**
- PP-OCRv5 handles "Simplified Chinese, Chinese Pinyin, Traditional Chinese, English, and Japanese" with a single model. — [PP-OCRv5 docs](https://www.paddleocr.ai/latest/en/version3.x/algorithm/PP-OCRv5/PP-OCRv5.html)
- **Measured by PaddleOCR on internal sets.** PP-OCRv5_server_det Hmean: Japanese 0.772 (v4: 0.685), vertical text 0.800, artistic text 0.673, printed Chinese 0.945. PP-OCRv5_server_rec accuracy: Japanese 0.7372, vertical text 0.9314, artistic text 0.6397, printed Chinese 0.9013, printed English 0.8679. — [PP-OCRv5 docs](https://www.paddleocr.ai/latest/en/version3.x/algorithm/PP-OCRv5/PP-OCRv5.html)
- **End-to-end per image, measured by PaddleOCR on 200 general and document images including disk I/O:** V100 GPU 0.62 s (mobile) and 0.74 s (server); CPU 1.75 s (mobile) and 4.34 s (server). — [PP-OCRv5 docs](https://www.paddleocr.ai/latest/en/version3.x/algorithm/PP-OCRv5/PP-OCRv5.html)
- **Module-level timings, as normal / high-performance mode, on an Intel Xeon Gold 6271C and a Tesla T4 with paddleocr 3.0.3:**

  | Model | Accuracy | CPU (ms) | GPU (ms) | Size |
  |---|---|---|---|---|
  | PP-OCRv5_mobile_det | 79.0% Hmean | 57.77 / 28.15 | 10.67 / 6.36 | 4.7 MB |
  | PP-OCRv5_server_det | 83.8% Hmean | 383.15 | 89.55 / 70.19 | 84.3 MB |
  | PP-OCRv5_mobile_rec | 81.29% | 21.20 / 5.32 | 5.43 / 1.46 | 16 MB |
  | PP-OCRv5_server_rec | 86.38% | 31.21 | 8.46 / 2.36 | 81 MB |

  — [PaddleOCR text detection module](https://www.paddleocr.ai/latest/en/version3.x/module_usage/text_detection.html); [PaddleOCR text recognition module](https://www.paddleocr.ai/latest/en/version3.x/module_usage/text_recognition.html)
- Multilingual recognizers: `korean_PP-OCRv5_mobile_rec` 88.0% accuracy, 14 MB; `latin_PP-OCRv5_mobile_rec` 84.7%, 14 MB. The old `japan_PP-OCRv3_mobile_rec` scores only 45.69%, so the unified v5/v6 model should be used for Japanese. — [PaddleOCR text recognition module](https://www.paddleocr.ai/latest/en/version3.x/module_usage/text_recognition.html)

**PP-OCRv6 (PaddleOCR 3.7.0, released 2026-06-11)**
- Three tiers: tiny (1.5M params), small (7.7M) and medium (34.5M). One unified model covers Chinese, English, Japanese and 46 Latin-script languages.
- PaddleOCR's claims: "+4.6% detection and +5.1% recognition over PP-OCRv5_server", "5.2× CPU speedup (OpenVINO), 6.1× on Apple M4".
- License: Apache-2.0.
- — [PaddleOCR GitHub README](https://github.com/PaddlePaddle/PaddleOCR)
- Discrepancy: a Chinese news article reports the detection gain as +4.9%. — [80aj.com, 2026-06-12](https://www.80aj.com/2026/06/12/paddleocr-v6-update/)
- Model files on disk:

  | Tier | Detector | Recognizer |
  |---|---|---|
  | tiny | 1.9 MB, Hmean 80.6% | 4.4 MB, 73.5% |
  | small | 9.6 MB, Hmean 84.1% | 20.4 MB, 81.3% |
  | medium | 59.4 MB, Hmean 86.2% | 73.3 MB, 83.2% |

  v6 metrics come from a new internal dataset and are "not directly comparable" to v5 numbers. The docs give no v6 CPU or GPU timings. — [text detection module](https://www.paddleocr.ai/latest/en/version3.x/module_usage/text_detection.html); [text recognition module](https://www.paddleocr.ai/latest/en/version3.x/module_usage/text_recognition.html)
- Deployment: ONNX conversion is supported, with acceleration via OpenVINO, ONNX Runtime and TensorRT. — [PaddleOCR GitHub](https://github.com/PaddlePaddle/PaddleOCR)

**PaddleOCR-VL (0.9B VLM)**
- **PaddleOCR-VL-1.5** (2026-01-29): 94.5% on OmniDocBench v1.5 and 111 languages. Architecture is a NaViT-style dynamic-resolution ViT plus ERNIE-4.5-0.3B. — [PaddleOCR GitHub](https://github.com/PaddlePaddle/PaddleOCR); [arXiv 2601.21957](https://arxiv.org/pdf/2601.21957)
- **PaddleOCR-VL-1.6** (2026-05-28): 96.3% on OmniDocBench v1.6. — [PaddleOCR GitHub](https://github.com/PaddlePaddle/PaddleOCR)

**RapidOCR (ONNX packaging of PaddleOCR models)**
- Backends: ONNX Runtime, OpenVINO, MNN, PaddlePaddle, TensorRT and PyTorch. SDKs exist for Python, C++, Java and C#; the README mentions none for Rust.
- License: Apache-2.0; the models follow PaddleOCR's license. About 8.1k GitHub stars.
- — [RapidOCR GitHub](https://github.com/RapidAI/RapidOCR)

**manga-ocr (kha-white)**
- Architecture: an end-to-end VisionEncoderDecoder model, about 400 MB to download, that reads multi-line text in a single pass.
- Content handled: vertical and horizontal text, furigana, text over images, varied fonts and low-quality images.
- **Recognition only**: the caller must supply crops.
- License: Apache-2.0.
- "The longer the text, the more likely some errors are to occur."
- — [manga-ocr GitHub](https://github.com/kha-white/manga-ocr)
- owocr bundles manga-ocr with an optional comic-text-detector segmenter. vnclub calls Manga OCR ideal for "small text areas". — [owocr README](https://github.com/AuroraWright/owocr); [vnclub guide](https://vnclub.org/owocr-guide/)

**meikiocr (from the meikipop project)**
- Built for "high-speed, high-accuracy, local ocr for japanese video games". It runs in two stages: `meiki.text.detect.v0` finds line boxes and `meiki.text.recognition.v0` reads each crop. Both run on ONNX Runtime, with GPU support via onnxruntime-gpu.
- Limits: 64 boxes per image and 48 characters per line, "sufficient for over 99% of video game scenarios".
- Japanese only. Vertical text is "in beta".
- License: Apache-2.0 for code and models.
- The README's benchmarks are charts only, with no figures in the text.
- — [meikiocr GitHub](https://github.com/rtr46/meikiocr)
- owocr: "Comparable to OneOCR in accuracy and CPU latency". — [owocr README](https://github.com/AuroraWright/owocr)
- meikipop calls it "possibly the fastest local ocr", optimized for horizontal game text. It auto-downloads models and chooses CUDA, CoreML or CPU. meikipop itself is GPL-3.0, but meikiocr is Apache-2.0. — [meikipop GitHub](https://github.com/rtr46/meikipop); [meikipop docs](https://mintlify.wiki/rtr46/meikipop/advanced/ocr-providers)
- Conflict on vertical text: vnclub (2026-02-16) says meikiocr "Cannot process vertical text", while the current meikiocr README lists vertical as beta. — [vnclub guide](https://vnclub.org/owocr-guide/) vs [meikiocr GitHub](https://github.com/rtr46/meikiocr)

**NDLOCR-Lite**
- An engine from the National Diet Library (Japan) lab, "mostly suited to documents and book scans", available in owocr. — [owocr README](https://github.com/AuroraWright/owocr)

**Tesseract 5**
- The Tesseract 4+ LSTM "only outputs garbage when trying to recognize vertical Japanese text without jpn_vert", so the separate `jpn_vert` traineddata is required. — [Arch Linux bug FS#60951](https://bugs.archlinux.org/task/60951), via search summary
- Translumo integrates Tesseract 5.2 and uses it together with Windows OCR and EasyOCR. — [Translumo README](https://cdn.jsdelivr.net/gh/ramjke/translumo@master/README.md), via search summary

**Surya (datalab)**
- Code is Apache-2.0. Weights use a "modified AI Pubs Open Rail-M license", free for research, personal use and startups under $5M in funding or revenue; others need a commercial license.
- Size: a single 650M-parameter model.
- Datalab's own figures: 91 languages; pass rates of Japanese 86.2%, Chinese 82.5% and Korean 86.7%; olmOCR-bench 83.3%; 5 pages/s on an RTX 5090.
- The README does not mention vertical text.
- — [Surya GitHub](https://github.com/datalab-to/surya)

**Small VLMs used as OCR (2025–2026)**
- **Qwen3-VL-2B-Instruct.** Apache-2.0. OCR covers "32 languages (up from 19); robust in low light, blur, and tilt; better with rare/ancient characters". The model card gives no OCRBench number. — [HF: Qwen3-VL-2B-Instruct](https://huggingface.co/Qwen/Qwen3-VL-2B-Instruct)
- **OmniDocBench v1.5, per secondary sources:** GLM-OCR (0.9B, Apache-2.0) 94.62; PaddleOCR-VL-1.5 94.50; DeepSeek-OCR-2 (3B, January 2026) 91.1; dots.ocr (~1.7B, MIT, ~100 languages) 88.41. — [Spheron blog](https://www.spheron.network/blog/best-open-source-ocr-vlm-self-host-gpu-cloud-2026/) / [Roboflow blog](https://blog.roboflow.com/best-open-source-ocr-models/), via search summary
- **OmniDocBench v1.6, per the same secondary sources:** PaddleOCR-VL-1.6 96.34%; MinerU2.5-Pro 95.75%; GLM-OCR 95.22%. — [Spheron blog](https://www.spheron.network/blog/best-open-source-ocr-vlm-self-host-gpu-cloud-2026/), via search summary
- **HunyuanOCR-1.5** (arXiv 2607.04884, submitted 2026-07-06, revised 2026-09-17). Claims a "6.37x Transformer inference speedup and a 2.14x speedup under vLLM" and "top-tier" results on OmniDocBench v1.6. The weights are only promised ("will release"), and the paper is CC BY-NC-SA. — [arXiv abs 2607.04884](https://arxiv.org/abs/2607.04884)
- oar-ocr's VL crate runs PaddleOCR-VL 1.5/1.6, GLM-OCR, HunyuanOCR, jina-ocr-v1 and MinerU variants (0.6B–4B) natively through Candle. — [oar-ocr GitHub](https://github.com/GreatV/oar-ocr)

**Manga benchmark: MangaOCR / MangaVQA (EACL 2026 Findings)**
- The MangaOCR set has about 209K text instances (148K dialogue, 61K onomatopoeia) on two-page spreads.
- The metric is end-to-end Hmean: a box must match at IoU > 0.5, and text is scored by normalized edit distance.
- Results: MangaLMM (fine-tuned Qwen2.5-VL) 71.5%, with detection 78.6%. GPT-4o, Gemini 2.5 Flash and Claude Sonnet 4.5 all scored 0.0%; Qwen2.5-VL-7B base scored 0.9%.
- — [arXiv 2505.20298v2](https://arxiv.org/html/2505.20298v2)
- Caveat: the general models' 0% largely reflects failure to produce correctly localized boxes in the required format, not necessarily failure to read the text.

**EasyOCR, docTR, Florence-2, GOT-OCR2, olmOCR**
- EasyOCR is available in owocr and Translumo. — [owocr README](https://github.com/AuroraWright/owocr); [Translumo](https://cdn.jsdelivr.net/gh/ramjke/translumo@master/README.md)
- GOT-OCR 2.0 is listed among production-ready open-source OCR VLMs. — [Spheron blog](https://www.spheron.network/blog/best-open-source-ocr-vlm-self-host-gpu-cloud-2026/), via search summary
- No current benchmark numbers were gathered for these.

### Inferences
- **Latency budget on CPU.** On a server-class Xeon, PP-OCRv5 *mobile* detection takes about 28–58 ms and mobile recognition about 5–21 ms per line. A typical VN or game text box (1–4 lines at 1–2 MP) should then fit a sub-150 ms CPU OCR step on modern laptop and APU CPUs. The roughly 1.75 s "per image" end-to-end figure is for full document pages with I/O and does not represent dialogue boxes. Re-measure on Zen 2 (Steam Deck) and Zen 4 (ROG Ally Z1E or Legion Go).
- **Server and medium models.** PP-OCRv5 server and PP-OCRv6 medium detectors are probably too slow on CPU for real time (the v5 server detector takes 383 ms on a Xeon). Their recognizers may be affordable on small crops.
- **Japanese accuracy on artistic fonts is the weak point.** PaddleOCR's own Japanese (0.737) and artistic-text (0.640) recognition scores are well below printed Chinese (0.90). Expect a game-specialized model (meikiocr) or a manga-specialized model (manga-ocr) to beat generic PP-OCR on stylized Japanese. No head-to-head public numbers were found.
- **Vertical Japanese.** PP-OCRv5 reports 0.93 vertical recognition. manga-ocr handles vertical crops natively. meikiocr vertical is beta. A robust plan uses PP-OCR or a manga text detector for boxes and routes vertical crops to manga-ocr or PP-OCR.
- **VLMs as OCR.** 0.9–2B models (Qwen3-VL-2B, GLM-OCR, PaddleOCR-VL) are realistic only as an optional "high quality" mode on GPUs. Their autoregressive decoding of hundreds of tokens is likely to exceed 500 ms on APU iGPUs. This is not measured and needs benchmarking.
- **Licensing ranking for bundling:**
  - Apache-2.0: PaddleOCR (v5/v6/VL), RapidOCR, meikiocr, manga-ocr, Qwen3-VL, GLM-OCR.
  - MIT: dots.ocr.
  - Restricted: Surya weights (revenue threshold); HunyuanOCR-1.5 (paper CC BY-NC-SA, weights not yet released).

### Gaps
- There are no independent public benchmarks comparing meikiocr, OneOCR, manga-ocr, PP-OCRv5/v6 and Live Text on Japanese game or VN screenshots. The meikiocr charts were not machine-readable, and its Hugging Face model card returned HTTP 401.
- No v6 latency numbers were published in the docs fetched.
- No measured CPU latency on AMD handheld APUs (Steam Deck Van Gogh, Z1 Extreme, Z2) was found for any engine.
- Tesseract jpn/jpn_vert accuracy on game text, EasyOCR/docTR/Florence-2 numbers, and OCRBench v2 results were not collected because the search budget ran out.

---

## Q3. Cloud OCR and multimodal LLMs: Google Cloud Vision, Google Lens (unofficial), Bing, Azure Read, and Claude/Gemini/GPT doing OCR and translation in one call (latency and cost)

### Takeaway
- **Accuracy.** Community tools rate unofficial Google Lens as "arguably the best OCR engine" and Bing as a "close second". Both are scraped, unofficial endpoints, and Google's Terms of Service restrict automated access and reverse engineering. That makes them unsuitable as a shipped default.
- **Paid alternatives.** Google Cloud Vision costs $1.50 per 1,000 images.
- **Multimodal LLMs** can OCR and translate in one call for roughly $0.0005–$0.01 per screenshot, depending on model and crop size. Latency was not measured in any source found.

### Cited Findings
- **Google Lens (unofficial).** owocr calls it "Arguably the best OCR engine to date" and Bing a "Close second best". — [owocr README](https://github.com/AuroraWright/owocr)
  - meikipop's default provider is Google Lens: "Excellent accuracy", "Fast, but depends on network latency", "Images are sent to Google servers". — [meikipop docs](https://mintlify.wiki/rtr46/meikipop/advanced/ocr-providers)
  - Unofficial clients such as chrome-lens-py (using the `crupload` endpoint) and the npm package chrome-lens-ocr "use Google Lens OCR for free, via API used in Chromium… no need for Google account". — [chrome-lens-ocr](https://github.com/dimdengd/chrome-lens-ocr), via search summary
- **Google Terms of Service** (effective 2026-07-30) prohibit:
  - "using automated means to access content from any of our services in violation of the machine-readable instructions on our web pages (for example, robots.txt…)"
  - "reverse engineering our services or underlying technology, such as our machine learning models, to extract trade secrets…"

  — [Google Terms of Service](https://policies.google.com/terms)
- **Google Cloud Vision.** TEXT_DETECTION and DOCUMENT_TEXT_DETECTION cost the same: the first 1,000 units per month are free, then $1.50 per 1,000 up to 5M, then $0.60 per 1,000. — [Cloud Vision pricing](https://cloud.google.com/vision/pricing)
- **Azure Vision (Foundry Tools) Read.** The free tier F0 gives 5,000 transactions per month. Paid Read is "Group 2" tiered (0–1M and 1M+), but the prices did not render on the page. — [Azure Computer Vision pricing](https://azure.microsoft.com/en-us/pricing/details/computer-vision/)
- **owocr "two pass" mode.** A local engine watches the screen and "only the changed areas get sent to the online engine, improving speed and accuracy". — [vnclub guide](https://vnclub.org/owocr-guide/); [owocr README](https://raw.githubusercontent.com/AuroraWright/owocr/master/README.md)
- **Claude image tokens.**
  - Formula: an image costs ⌈width/28⌉ × ⌈height/28⌉ visual tokens.
  - Tiers: "High-resolution" (Claude 4.7 and later models) allows a 2576 px long edge and 4,784 tokens; "Standard" (other models) allows 1568 px and 1,568 tokens.
  - Examples: a 1920×1080 image costs 1,560 tokens on standard (downsized to 1456×819) and 2,691 on high-res; a 1000×1000 image costs 1,296.
  - Accuracy guidance: Claude "might hallucinate or make mistakes when interpreting low-quality, rotated, or very small images under 200 pixels"; heavy JPEG compression "can make text difficult to read".
  - Per-image size limit: 10 MB (base64).

  — [Claude Vision docs](https://platform.claude.com/docs/en/build-with-claude/vision)
- **Claude prices per 1M tokens, input / output** (Anthropic skill model table cached 2026-09-25):
  - Haiku 4.5 (`claude-haiku-4-5`): $1 / $5
  - Sonnet 5.5 (`claude-sonnet-5-5`): $2 / $10
  - Opus 5.5 (`claude-opus-5-5`): $4 / $20

  Anthropic's own example puts a 1000×1000 image on Haiku 4.5 at about $1.30 per 1,000 images. — [Claude Vision docs](https://platform.claude.com/docs/en/build-with-claude/vision); Anthropic API model table in the claude-api skill, consistent with [claude.com/pricing](https://claude.com/pricing)
- **Gemini prices per 1M tokens, input / output** (page updated 2026-10-07):
  - Gemini 3.5 Flash-Lite: $0.30 / $2.50
  - Gemini 3.1 Flash-Lite: $0.25 / $1.50
  - Gemini 3.5 Flash: $1.50 / $9.00
  - Gemini 3.7 and 3.8 Flash: $0.75 / $3.75 through 2026-12-31, then $1.50 / $7.50

  — [Gemini API pricing](https://ai.google.dev/gemini-api/docs/pricing)
- **Gemini image tokens.** "258 tokens if both dimensions <= 384 pixels. Larger images are tiled into 768x768 pixel tiles, each costing 258 tokens". Gemini 3 adds a `media_resolution` parameter that caps tokens per image; the page gives no exact counts. Bounding boxes come back normalized to 0–1000. — [Gemini image understanding](https://ai.google.dev/gemini-api/docs/image-understanding)

### Inferences
Worked cost examples, computed from the cited pricing (not measured):

| Model | Image | Input tokens | Output | Approx. cost per call |
|---|---|---|---|---|
| Claude Haiku 4.5 | 1000×300 dialogue crop | 36×11 = 396 (≈ $0.0004) | ~150 tokens of JSON + translation (≈ $0.00075) | ~$0.001 |
| Claude Haiku 4.5 | full 1080p frame | 1,560 | ~150 tokens | ~$0.0023 |
| Claude Sonnet 5.5 (high-res tier) | full 1080p frame | 2,691 (≈ $0.0054) | ~200 tokens (≈ $0.002) | ~$0.0074 |
| Gemini 3.5 Flash-Lite | full 1080p frame | ≈ 6 tiles × 258 = 1,548 (≈ $0.00046) | ~200 tokens (≈ $0.0005) | ~$0.001 |
| Google Cloud Vision | any image | — | — | $0.0015 per image (OCR only; translation billed separately) |

- At one call per new dialogue line, LLM OCR+translate costs fractions of a cent per line. This makes it viable as an opt-in "quality" mode with user-supplied keys, not as the default real-time path, especially given unmeasured latency.
- Cropping to the user-selected region before sending cuts token cost 4–10× and should cut latency too.
- **Shipping Google Lens or Bing scraping in a distributed app is a significant ToS and legal risk.** The endpoints are undocumented, can change or be blocked, and send user screenshots to third parties. Offer it only as an explicit opt-in plugin, if at all, and prefer official APIs.
- **Hallucination risk.** LLMs may "fix" or hallucinate text, and the general VLMs scored 0% on MangaOCR localization. Use the LLM path for text and translation, and keep a local detector for boxes and overlay placement.

### Gaps
- No measured end-to-end latency for Claude, Gemini, GPT, Google Vision or Azure Read on screenshot OCR was found. These need in-house benchmarking (time-to-first-token and total, from the user's region).
- Azure Read per-1,000 prices did not render on the page fetched.
- OpenAI GPT image pricing and token formula were not collected.
- No Japanese-specific accuracy comparison of cloud OCR (Google Vision vs Azure vs LLMs) on game text was found.

---

## Q4. Rust integration: ort (ONNX Runtime) and execution providers, tract, candle, burn, rten + ocrs, oar-ocr, paddle-ocr-rs, Tesseract bindings, windows-rs, objc2-vision (best latency/portability tradeoff, and bundling vs download)

### Takeaway
- **Recommended backbone: the `ort` crate** (2.0.0-rc.13, ONNX Runtime 1.28). It covers every target platform, has the broadest set of execution providers (DirectML, CoreML, WebGPU over Vulkan or D3D12, MIGraphX, OpenVINO, XNNPACK, CUDA), falls back to CPU silently, and is what oar-ocr and manga-ocr-rs build on.
- **Ready-made pipelines:** `oar-ocr` (PP-OCRv4/v5/v6 plus VL models through Candle) is the most complete Rust OCR crate. `pure-onnx-ocr` offers a no-C++ alternative.
- **Platform engines:** reach them through the `windows` crate (WinRT OCR) and `objc2-vision` (Apple Vision).
- **Not suitable:** `ocrs`/`rten` reads Latin script only. The Tesseract crates are dated or wrap the command-line tool.

### Cited Findings

**ort (pyke)**
- Version 2.0.0-rc.13, updated 2026-07-28: "A safe Rust wrapper for ONNX Runtime 1.28", about 21.2M downloads. There is still **no stable 2.0** release (`max_stable_version` is null). — [crates.io API: ort](https://crates.io/api/v1/crates/ort)
- Release history, per the ort GitHub releases page (the fetch tool's summary garbled the years; the version and ONNX Runtime mapping matches crates.io):
  - rc.13: ONNX Runtime 1.28; EP structs gated behind Cargo features; CUDA 13 binaries only; adds VSINPU EP; WebGPU, Azure and TensorRT-RTX EPs available.
  - rc.12: ONNX Runtime 1.24; `api-*` multiversioning for ONNX Runtime 1.17–1.24; automatic device selection including NPU.
  - rc.11: ONNX Runtime 1.23.2; `ort-web` (WebNN/WASM); iOS and Android binaries; Intel macOS dropped; x86-64-v3 baseline.
  - rc.10: alternative backends API (tract, candle); `no_std`.
  - Binaries are statically linked and LZMA2-compressed. Prebuilt GPU binaries are listed for CUDA 12/13, TensorRT, ROCm, DirectML and CoreML.

  — [ort GitHub releases](https://github.com/pykeio/ort/releases)
- EPs are enabled through Cargo features (e.g. `cuda`, `coreml`). On Windows, WebGPU supports DirectX 12/11; on Linux it supports Vulkan and OpenGL/GLES. CUDA needs CUDA ≥ 13.2 and cuDNN ≥ 9.23. "ort will silently fail and fall back to executing on the CPU if all execution providers fail to register", and `.error_on_failure()` changes that. — [ort docs: Execution providers](https://ort.pyke.io/perf/execution-providers)

**ONNX Runtime EP status** ([onnxruntime.ai EP list](https://onnxruntime.ai/docs/execution-providers/))

| Status | Execution providers |
|---|---|
| Deprecated | AMD ROCm |
| GA | AMD MIGraphX, DirectML, WebGPU, XNNPACK, OpenVINO, NNAPI |
| Preview | CoreML, Vitis AI |

**Windows ML**
- Windows ML is "the Windows-supported and maintained copy of ONNX Runtime" and keeps the same ONNX APIs. Windows can download IHV execution providers dynamically through Windows Update, so the app does not bundle them. CPU and GPU via DirectML work on all supported versions; IHV NPU/GPU EPs need Windows 11 24H2 (build 26100)+. — [Microsoft Learn: What is Windows ML?](https://learn.microsoft.com/en-us/windows/ai/new-windows-ml/overview) (2026-09)

**OCR pipeline crates** (versions and dates from the crates.io API)
- **oar-ocr** 0.10.0 (updated 2026-10-03), Apache-2.0, about 310K downloads.
  - Models: PP-OCRv4/v5/v6 detection and v3–v6, SVTRv2 and RepSVTR recognition; 15+ languages including Japanese, Korean and Chinese; layout, table and formula models.
  - `oar-ocr-vl` runs PaddleOCR-VL 1.5/1.6, GLM-OCR, HunyuanOCR and MinerU through Candle.
  - Runs on ort with CUDA, DirectML, CoreML and OpenVINO via Cargo features.
  - Models can be auto-downloaded from ModelScope or Hugging Face, or embedded with `include_bytes!`.
  - — [crates.io: oar-ocr](https://crates.io/api/v1/crates/oar-ocr); [oar-ocr GitHub](https://github.com/GreatV/oar-ocr)
- **pure-onnx-ocr** 0.3.1 (2026-10-08): "Pure Rust OCR pipeline that runs PaddleOCR (PP-OCRv5 / PP-OCRv6) DBNet + CTC ONNX models without C/C++ dependencies". Very new, about 1.7K downloads. — [crates.io: pure-onnx-ocr](https://crates.io/api/v1/crates/pure-onnx-ocr)
- **paddle-ocr-rs** 0.6.1: calls Paddle OCR models via ONNX Runtime. Last updated 2025-08-31. — [crates.io: paddle-ocr-rs](https://crates.io/api/v1/crates/paddle-ocr-rs)
- **manga-ocr-rs** 1.0.0 (2026-07-09), MIT.
  - Uses the `mayocream/manga-ocr-onnx` export (ViT encoder + BERT decoder), about 441 MB in total (328 MB encoder, 113 MB decoder). Recognition only.
  - Suggested quality gate: `confidence >= 0.80 && !truncated`.
  - Its published timings come from a *debug* build: 1.8–2.0 s per image, and 5–39 s on full manga pages. These are not representative of release builds.
  - Only 386 downloads.
  - — [manga-ocr-rs GitHub](https://github.com/CodeMonkeyNinja/manga-ocr-rs); [crates.io](https://crates.io/api/v1/crates/manga-ocr-rs)
- **ocrs** 0.13.1 (2026-09-13) and **rten** 0.27.0 (2026-10-02) by Robert Knight. ocrs is in "early preview" and "currently recognizes the Latin alphabet only"; CJK is not supported, though multilingual support is planned (issue #8). Models are trained in PyTorch, exported to ONNX and run on RTen, a pure-Rust runtime. License: Apache-2.0/MIT. — [ocrs GitHub](https://github.com/robertknight/ocrs); [crates.io: rten](https://crates.io/api/v1/crates/rten)

**General ML runtimes (crates.io)**
- tract-onnx 0.23.8 (2026-09-21) — [crates.io](https://crates.io/api/v1/crates/tract-onnx)
- candle-core 0.11.0 (2026-06-26) — [crates.io](https://crates.io/api/v1/crates/candle-core)
- burn 0.22.0 (2026-10-06) — [crates.io](https://crates.io/api/v1/crates/burn)

**Tesseract bindings**
- leptess 0.14.0 (last updated 2023-02-21) — [crates.io](https://crates.io/api/v1/crates/leptess)
- rusty-tesseract 1.1.10 (2024-03-25), a wrapper around the Tesseract tool — [crates.io](https://crates.io/api/v1/crates/rusty-tesseract)
- tesseract-rs 0.4.0 (2026-07-31), "with optional built-in compilation" — [crates.io](https://crates.io/api/v1/crates/tesseract-rs)

**Platform bindings**
- `windows` (windows-rs) 0.62.2: Microsoft's official Rust projection, covering WinRT `Windows.Media.Ocr`. — [crates.io: windows](https://crates.io/api/v1/crates/windows)
- `objc2-vision` 0.3.2 (2025-10-04): "Bindings to the Vision framework", from the objc2 project. — [crates.io: objc2-vision](https://crates.io/api/v1/crates/objc2-vision)

**Model sizes for bundling decisions**

| Model | Size |
|---|---|
| PP-OCRv6 tiny (det + rec) | ≈ 6.3 MB |
| PP-OCRv6 small (det + rec) | ≈ 30 MB |
| PP-OCRv5 mobile (det + rec) | ≈ 20.7 MB |
| PP-OCRv5 server (det + rec) | ≈ 165 MB |
| Korean / Latin v5 mobile recognizer | 14 MB each |
| manga-ocr ONNX | ≈ 441 MB |
| Surya | 650M params |
| PaddleOCR-VL / GLM-OCR | 0.9B params |

— [PaddleOCR detection module](https://www.paddleocr.ai/latest/en/version3.x/module_usage/text_detection.html); [PaddleOCR recognition module](https://www.paddleocr.ai/latest/en/version3.x/module_usage/text_recognition.html); [manga-ocr-rs](https://github.com/CodeMonkeyNinja/manga-ocr-rs)

### Inferences
- **Best latency and portability: `ort` with per-platform EPs.**
  - Windows: DirectML, or Windows ML's EPs on 24H2+.
  - macOS: CoreML, which is still "Preview" in ONNX Runtime, so verify each model and fall back to CPU.
  - Linux and Steam Deck: CPU (default or XNNPACK). WebGPU over Vulkan is a portable iGPU path. MIGraphX targets AMD, but ROCm support for handheld iGPUs is uncertain, and ROCm EP itself is deprecated.

  For small det/rec models, CPU is likely enough. A GPU EP pays off mainly for larger recognizers or VLMs.
- **Pure-Rust runtimes trade speed for build simplicity.** tract, rten, burn and candle avoid the C++ ONNX Runtime dependency. pure-onnx-ocr and RTen make a "no native dependencies" fallback build possible. No performance comparison against ORT was found.
- **Packaging.** Bundle a small default model, such as PP-OCRv6 tiny/small or v5 mobile plus meikiocr (sizes unknown, ONNX). Download larger optional models on first use, with hash-checked caching: manga-ocr about 441 MB, PP-OCRv5 server or v6 medium, VLMs.
- **Platform engines from Rust.**
  - WinRT OCR: `windows` crate (`Windows_Media_Ocr`, `Windows_Graphics_Imaging` features).
  - Apple Vision: `objc2-vision`, or a thin Swift shim for the Swift-only `RecognizeTextRequest`, since objc2 binds the Objective-C `VNRecognizeTextRequest`.
  - Live Text (VisionKit `ImageAnalyzer`): likely needs a Swift or ObjC bridge.
  - OneOCR: would need `libloading` against the user's installed DLL (see the legal caveats in Q1).

### Gaps
- No benchmarks were found comparing ort, tract, rten and candle on PP-OCR models.
- No DirectML maintenance or deprecation statement was verified this session; the search budget was exhausted. ONNX Runtime still lists DirectML as GA.
- Whether `objc2-vision` exposes the Swift-only `RecognizeTextRequest` (macOS 15+) was not checked.
- MIGraphX and WebGPU EP behavior on Steam Deck (RDNA2 Van Gogh) and Z1/Z2 APUs is unverified.

---

## Q5. Pre- and post-processing techniques: detection/recognition split, region restriction, upscaling, binarization and outline removal, furigana removal, vertical detection, cross-frame de-dup, detecting when typewriter text has finished, confidence thresholds, combining engines, and line/paragraph reassembly

### Takeaway
The mature community tools (owocr, GameSentenceMiner, meikipop, Translumo) converge on the same techniques:
- restrict capture to a user-selected region or window;
- run a cheap local pass to detect change and wait until text is **stable** before OCR;
- filter furigana;
- re-order and regroup lines yourself rather than trusting engine order;
- de-duplicate across frames;
- optionally send only changed regions to a stronger, slower engine (two-pass), or score several engines' outputs (Translumo).

### Cited Findings
- **Two-pass engines.** Set up a secondary engine so "only the changed areas get sent to the online engine, improving speed and accuracy". — [vnclub OwOCR guide](https://vnclub.org/owocr-guide/)
- **Text stabilization and line recovery.** "Wait for stable text before processing" and recover missed lines from unstable frames. — [vnclub OwOCR guide](https://vnclub.org/owocr-guide/)
- **Reordering.** "Regroup and reorder text instead of using OCR engine order." — [vnclub OwOCR guide](https://vnclub.org/owocr-guide/)
- **Furigana filter.** owocr's "Furigana filter, works by default with Japanese text (both vertical and horizontal)". — [owocr README (raw)](https://raw.githubusercontent.com/AuroraWright/owocr/master/README.md)
  - GameSentenceMiner's bundled owocr fork is older and "new features such as text reordering and furigana filtering may not be present". — [vnclub guide](https://vnclub.org/owocr-guide/), via search summary
- **De-duplication across frames, and screen/window capture**, are core owocr features. — [owocr README](https://github.com/AuroraWright/owocr)
- **Region restriction.** meikipop's region mode ("select a specific screen area (such as a game window)… improves performance"). — [meikipop GitHub](https://github.com/rtr46/meikipop)
- **Engine limits.**
  - meikiocr: 64 boxes and 48 characters per line. — [meikiocr](https://github.com/rtr46/meikiocr)
  - Chrome Screen AI: auto-resized to at most 2000×2000. — [meikipop docs](https://mintlify.wiki/rtr46/meikipop/advanced/ocr-providers)
  - Claude: downscales above a 1568 or 2576 px long edge and is unreliable on images under 200 px. — [Claude Vision docs](https://platform.claude.com/docs/en/build-with-claude/vision)
- **Combining engines.** Translumo "allows combining multiple OCR engines simultaneously and uses a machine learning model to score each OCR result and select the best one". — [Translumo README](https://cdn.jsdelivr.net/gh/ramjke/translumo@master/README.md), via search summary
- **Confidence thresholds.**
  - Windows AI exposes per-word `MatchConfidence`; Microsoft's sample colors words below 0.33 red and below 0.67 yellow. — [Microsoft Learn](https://learn.microsoft.com/en-us/windows/ai/apis/text-recognition)
  - manga-ocr-rs suggests `confidence >= 0.80 && !truncated`. — [manga-ocr-rs](https://github.com/CodeMonkeyNinja/manga-ocr-rs)
  - Apple Live Text via ocrmac always reports confidence 1, so it is unusable for thresholding. — [ocrmac](https://github.com/straussmaximilian/ocrmac)
- **Multi-line recognition and bubble crops.** manga-ocr reads a whole bubble, multi-line, in one pass and tolerates furigana, but errors grow with text length. owocr pairs it with a comic-text-detector segmenter. — [manga-ocr](https://github.com/kha-white/manga-ocr); [owocr README](https://github.com/AuroraWright/owocr)
- **Small text and compression.** Both Microsoft's and Anthropic's docs warn that small or illegible characters and heavy compression degrade OCR. — [Microsoft Learn](https://learn.microsoft.com/en-us/windows/ai/apis/text-recognition); [Claude Vision docs](https://platform.claude.com/docs/en/build-with-claude/vision)
- **Vertical Japanese in Tesseract** needs the dedicated `jpn_vert` model. — [Arch bug FS#60951](https://bugs.archlinux.org/task/60951), via search summary

### Inferences (design recommendations not directly sourced)
- **Pipeline split.**
  1. Capture the region.
  2. Cheap change detection: perceptual hash or downscaled pixel diff of the region.
  3. Run a text detector (DBNet / meiki detector) only when the region changes.
  4. Wait N frames (~150–300 ms) until the detected boxes and a crop hash stay unchanged. This marks the end of typewriter animation.
  5. Recognize the crops.
  6. De-duplicate (normalized edit distance against recent lines).
  7. Assemble paragraphs.
  8. Translate.
- **Typewriter detection.** Treat text as "done" when the recognized string, or the crop hash, is identical for k consecutive samples. Alternatively, translate partial text speculatively and cancel and replace it when it grows. owocr's "wait for stable text" and "recover missed lines" are the reference behaviors.
- **Furigana removal.** Drop detected boxes whose height (horizontal text) or width (vertical text) is below about 0.6× the median line size and that sit adjacent to a larger line. Alternatively, use manga-ocr, which tolerates furigana inside a bubble crop.
- **Outlined, shadowed text and busy backgrounds.**
  - Try recognition on the raw RGB crop first, since modern CNN/transformer recognizers handle color well.
  - Fall back to a 2–3× upscale (Lanczos or a small SR model) for glyphs under about 20 px tall.
  - Optional adaptive binarization, or color quantization that keeps the dominant text color, so outline strokes are removed before the recognizer sees them.
  - Run several variants only when confidence is low.
- **Vertical detection.** Use box aspect ratio (h ≫ w) from the detector, or PP-OCR's text-line orientation classifier. Route vertical crops to a vertical-capable recognizer (manga-ocr, PP-OCRv5/v6, Live Text), and read columns right to left.
- **Reassembly for translation.** Sort lines into reading order (left-to-right/top-to-bottom for horizontal; right-to-left columns for vertical). Merge lines whose gaps are below about 1.5× line height into a paragraph. Join Japanese and Chinese lines without spaces and Latin lines with spaces, then send whole paragraphs to the translator so it has context.
- **Combining engines.** Run the fast local engine always. When its confidence is low, or for "quality mode", run a second engine (manga-ocr or a VLM) on just that crop. Pick by confidence or by agreement (edit-distance voting), Translumo-style.

### Gaps
- No published measurements quantify how much each pre-processing step (upscaling, binarization, outline removal) improves Japanese game OCR for the specific engines.
- The exact owocr and GSM stabilization algorithms and parameters (frame counts, thresholds) were not extracted.

---

## Q6. Recommended OCR strategy for the Rust translator

### Takeaway
Use a **tiered, pluggable OCR layer**:
1. **A bundled, Apache-2.0, ONNX-based local default** running on `ort` (CPU first, GPU EP optional):
   - PP-OCRv6 or v5 mobile det/rec for general CJK and Latin;
   - meikiocr as the Japanese game engine;
   - the Korean PP-OCRv5 recognizer.
2. **Optional platform engines where they excel:**
   - Apple Live Text / Vision on macOS;
   - WinRT OCR as a zero-download fallback on Windows;
   - Windows AI `TextRecognizer` only on Copilot+ NPUs;
   - OneOCR and Chrome Screen AI only as user-opt-in "use what is installed" adapters, never redistributed.
3. **Optional downloadable specialists:** manga-ocr (≈441 MB) for vertical and manga crops, and small VLMs on capable GPUs.
4. **Optional cloud "quality mode"** with user-supplied keys: Google Cloud Vision, or a multimodal LLM doing OCR and translation in one call. Unofficial Google Lens or Bing endpoints are not recommended as a shipped default because of the ToS.

### Cited Findings
- Community consensus on the best local engines per platform:
  - macOS: Apple Live Text ("best local engine on Mac, vertical text support on Sonoma+")
  - Windows: OneOCR ("fast and accurate")
  - Linux: meikiocr ("best for Linux")
  - Best overall: Google Lens

  — [vnclub OwOCR guide, 2026-02-16](https://vnclub.org/owocr-guide/)
- meikiocr is "Comparable to OneOCR in accuracy and CPU latency" and Apache-2.0. — [owocr README](https://github.com/AuroraWright/owocr); [meikiocr](https://github.com/rtr46/meikiocr)
- PP-OCRv6 (2026-06-11) is Apache-2.0 and covers Chinese, English, Japanese and 46 Latin languages at 1.5M–34.5M parameters. — [PaddleOCR GitHub](https://github.com/PaddlePaddle/PaddleOCR)
- Windows AI text recognition runs on NPU only. — [Microsoft Learn: Windows AI APIs](https://learn.microsoft.com/en-us/windows/ai/apis/)
- `ort` has broad EP coverage and CPU fallback. — [ort docs](https://ort.pyke.io/perf/execution-providers)
- oar-ocr provides PP-OCRv4–v6 and VLM pipelines in Rust. — [oar-ocr](https://github.com/GreatV/oar-ocr)

### Inferences
- **Default path per OS, all via ort CPU with an optional GPU EP:**

  | OS | Default path | Optional additions |
  |---|---|---|
  | Linux / Steam Deck | PP-OCR mobile/small det + meikiocr rec (ja) or PP-OCRv6 rec (zh/en/ja/Latin) or korean_PP-OCRv5 rec (ko) | WebGPU-Vulkan for VLMs |
  | Windows | Same bundled pipeline | WinRT OCR adapter; OneOCR opt-in adapter (user's Snipping Tool) |
  | macOS | Apple Vision/Live Text through a Swift shim, with the bundled pipeline as fallback | — |

  Language routing comes from user settings or script detection.
- **Expected budget (to be validated on the target APUs):**
  - capture + change detection: <10 ms
  - detection: ~30–60 ms
  - recognition: ~5–25 ms per line
  - stabilization wait: ~150–300 ms (only for animated text)
  - local MT or cloud translation: the remainder

  This leaves room under 500 ms only if OCR runs on cropped regions and translation is fast. Cloud LLM OCR+translate is unlikely to meet 500 ms reliably (no measurements found).
- **Abstraction.** Define an `OcrEngine` trait returning lines with quads, text, confidence, orientation, and `is_vertical`. Then the fusion layer (confidence voting, furigana filtering, reading-order reassembly) is engine-agnostic. This mirrors owocr's architecture.
- **Licensing hygiene.**
  - Bundle only Apache-2.0 or MIT models: PaddleOCR, meikiocr, manga-ocr (model card license to be verified for the ONNX re-export), Qwen3-VL, GLM-OCR.
  - Avoid Surya weights (revenue-gated) and HunyuanOCR-1.5 (NC license, weights pending).
  - Never redistribute oneocr.dll or Chrome Screen AI.

### Gaps
- The recommended default needs an in-house benchmark: a few hundred labeled crops of Japanese VN, game, manga and UI text, measuring CER and latency on Steam Deck, ROG Ally and a mid-range laptop. No public dataset for this exists according to the sources found.
- The meikiocr ONNX model sizes and per-crop latency were not obtained.
- The exact license of the `mayocream/manga-ocr-onnx` re-export was not verified.
