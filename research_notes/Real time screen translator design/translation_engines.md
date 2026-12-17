# Translation Engines for a Real-Time Screen Translator (Rust; JA→EN VN focus) — state as of 2026-10-08

Research notes. Prices and model line-ups were checked against live pages on 2026-10-08 unless stated otherwise. Rule of thumb used in cost maths below (an ASSUMPTION, not a cited fact): one hour of VN reading ≈ 500 text boxes ≈ 15,000 Japanese characters in, ≈ 33,000 English characters out. Scale the numbers linearly for faster or slower readers.

NOTE ON RESEARCH LIMITS: the shared web-search budget ran out near the end of this research. WMT25 human-eval details, the Apple Translation language list, Shisa/Tower+ details and OpenRouter pricing could not be checked. These are listed under Gaps.

---

## 1. Cloud MT APIs (DeepL, Google, Azure, Papago, Yandex, Amazon): pricing, free tiers, context/glossary features, latency

### Takeaway
DeepL is still the strongest classic MT API for JA→EN dialogue. It has a free 500k chars/month tier, a free-of-charge `context` parameter, glossaries and (new) `custom_instructions` for EN/JA/KO/ZH targets. Azure has the largest free tier (2M chars/month) and a new 2026 API version that mixes NMT and LLM. Google offers NMT plus a "Translation LLM" priced per character. At VN reading volume, every MT API costs roughly $0.06–0.40 per hour after the free tier. On the VNTL JA→EN benchmark, classic MT (Google, Papago) falls well below LLMs.

### Cited Findings
**DeepL**
- DeepL API Free gives 500,000 characters/month at no cost. API Pro costs $5.49/month plus $25.00 per 1,000,000 characters. Custom-priced "API for Business" exists for high volume. These are third-party summaries; DeepL's own pro-api page did not show API prices when fetched — [G2](https://www.g2.com/products/deepl-api/pricing); [DeepL support: API Free](https://support.deepl.com/hc/en-us/articles/360021200939-DeepL-API-Free)
- `context` parameter: "Additional context that can influence a translation but is not translated itself. Characters included in the `context` parameter will not be counted toward billing." — [DeepL API reference /translate](https://developers.deepl.com/docs/api-reference/translate)
- `model_type`: `quality_optimized`, `latency_optimized`, or `prefer_quality_optimized` (tries the quality model and falls back if unavailable). The response reports `model_type_used`. DeepL publishes no latency benchmarks — [DeepL API reference](https://developers.deepl.com/docs/api-reference/translate)
- Glossaries: `glossary_id` (requires `source_lang`), or `glossary_ids` with up to 5 glossaries applied together. `style_id` applies style-rule lists. `custom_instructions`: up to 10 instructions of ≤300 characters each, for targets `de, en, es, fr, it, ja, ko, zh` (and variants). `formality` has `default/more/less/prefer_more/prefer_less`, depending on the target language — [DeepL API reference](https://developers.deepl.com/docs/api-reference/translate)

**Google Cloud Translation**
- NMT: first 500,000 characters/month free (applied as a $10 monthly credit), then $20 per 1M characters — [Google Cloud Translation pricing](https://cloud.google.com/translate/pricing)
- Translation LLM: "$10 per million characters input and $10 per million characters output, making it cost equivalent with NMT". Adaptive Translation (LLM): $25/M input chars + $25/M output chars — [Google Cloud Translation pricing](https://cloud.google.com/products/translate/pricing). This came from search snippets of the official page; a direct fetch was truncated before the price table.

**Microsoft Azure Translator**
- F0 free tier: "2 million characters of any combination of standard translation and custom translation training free per month" — [Azure Translator pricing](https://azure.microsoft.com/en-us/pricing/details/translator/)
- Above 2M chars/month the S1 rate is $10 per 1M characters. The free tier excludes document translation — [Microsoft Q&A](https://learn.microsoft.com/en-us/answers/questions/248750/translator-free-tier-s1). The official page showed "$-" placeholders when fetched, so check the regional calculator.
- Translator API version 2026-06-06 (GA) puts NMT and "LLM-based deployments" behind one endpoint. Models are selected at runtime through a deployment name. "Adaptive custom translation" takes reference examples or dataset IDs at runtime. LLM mode adds tone and gender controls (e.g., `Tone: "formal"`, `Gender: "female"`). LLM pricing and the underlying LLM were not disclosed — [Microsoft Foundry blog](https://devblogs.microsoft.com/foundry/?p=2200)

**Amazon Translate**
- $15 per 1M characters (real-time and batch text). Free tier: 2M characters/month for 12 months after sign-up. Active Custom Translation costs $60/M — [AWS Translate pricing](https://aws.amazon.com/translate/pricing/)

**Naver Papago (Naver Cloud)**
- Billed per character in units of 1,000,000 characters. Limits are 1B chars/month and 300M chars/day per application. The English spec page lists "Korean, English, and Japanese" and gives no price — [Naver Cloud Papago spec](https://guide.ncloud-docs.com/docs/en/papagotranslation-spec)
- A Japanese blog reports 0.0005 USD/char and a 150,000 chars/month free allowance. That would be $500/M chars, which looks implausible; UNVERIFIED — [app-tatsujin](https://app-tatsujin.com/?p=27883)

**Yandex Translate (Yandex Cloud)**
- $3.9376 per 1M characters (no VAT) for USD-billed customers (Serbian/Dubai contracting entities). Russian customers pay ₽492.20 per 1M including VAT. Language detection is billed too — [Yandex Cloud Translate pricing](https://yandex.cloud/en/docs/translate/pricing)

**Quality reference: VNTL leaderboard (JA→EN visual novel lines)**
- Method: 256 VN lines (128 public VNTL eval + 128 unpublished). Each output is scored by cosine similarity to a human reference with an embedding model; chrF is also reported. The authors call it "narrow in scope" and say the embedding metric is imperfect — [VNTL leaderboard (HF)](https://huggingface.co/datasets/lmg-anon/vntl-leaderboard)
- Classic MT reference scores (accuracy / chrF): Sugoi Translator 0.6093 / 0.4329; Google Translate 0.5395 / 0.3714; Naver Papago 0.4560 / 0.3193; Alibaba Translate 0.4089 / 0.3027 — [VNTL leaderboard](https://huggingface.co/datasets/lmg-anon/vntl-leaderboard)
- Top LLM entries: gpt-4o-2024-05-13 0.7516; gpt-4o-2024-08-06 0.7497; claude-3-opus 0.7459; claude-3.5-sonnet-20240620 0.7440; deepseek-v3-chat 0.7424; claude-3.5-sonnet-20241022 0.7280. "Top models cluster within a narrow 3-point band." Page dated 2026-05-06, but no 2025–26 frontier models are listed — [benchmarklist VNTL mirror](https://benchmarklist.com/benchmarks/vntl/)
- DeepL does not appear in the VNTL reference rows that were fetched — [VNTL leaderboard](https://huggingface.co/datasets/lmg-anon/vntl-leaderboard)

### Inferences
- Cost per VN-hour, from the assumption above (15k JP chars in, ~33k EN chars out): DeepL Pro ≈ $0.38/h; Google NMT ≈ $0.30/h; Google Translation LLM ≈ $0.48/h (input + output billed); Azure S1 ≈ $0.15/h; Amazon ≈ $0.23/h; Yandex ≈ $0.06/h. Free tiers would cover about 33 h/month on DeepL Free or Google, and about 133 h/month on Azure F0.
- DeepL's free `context` parameter is the main lever for VN quality with classic MT. Send the previous 3–8 lines (and the speaker name) as `context` at no extra cost. Use `glossary_ids` for character names, and `custom_instructions` for things like "keep Japanese honorifics" or "casual register".
- Classic MT handles one segment per call and is stateless. It cannot keep pronouns, gender or register consistent across boxes without the context or glossary hacks above. VNTL shows Google/Papago 20+ points below GPT-4o-class LLMs on VN lines.
- Latency: typical classic-MT round trips are sub-second for short segments (general industry knowledge, not measured here). DeepL's `latency_optimized` mode exists, so the quality model is likely slower.

### Gaps
- No official DeepL API price page could be fetched (third-party sources only). Whether DeepL's next-gen/LLM model covers JA→EN under `quality_optimized` is unconfirmed (the `/v3/languages` endpoint lists it).
- No published latency (p50/p95) numbers for any MT API were found.
- Azure LLM-translation pricing and model identity are undisclosed. Papago pricing is unverified and conflicting.
- DeepL has no score on the VNTL leaderboard; no independent JA→EN fiction comparison of DeepL vs LLMs was found.

---

## 2. LLM APIs (Anthropic, OpenAI, Gemini, DeepSeek, OpenRouter): IDs, pricing, caching, streaming, cost per VN-hour

### Takeaway
Since 2026-10-07 the obvious default cloud LLM for this app is **Claude Haiku 5.5** (`claude-haiku-5-5`): $0.10 in / $0.50 out per MTok for prompts ≤100k tokens, $0.01/MTok cache reads, a 512-token cache minimum, and "Fastest" latency in the Claude line-up. **Claude Sonnet 5.5** ($2/$10) is the quality tier. Gemini Flash-Lite, GPT-5.4-nano/5-nano and DeepSeek Flash are comparable low-cost options. With prompt caching of the system prompt, glossary and rolling history, a VN-hour costs about **$0.03–0.10 on the cheap tier and about $0.5–1.2 on Sonnet/Opus** (estimates). Caching mainly matters for latency and for the Sonnet/Opus tiers.

### Cited Findings
**Anthropic (docs fetched 2026-10-08)**
- Current line-up: Claude Fable 5.1 `claude-fable-5-1` ($10/$50, "Slower"); Opus 5.5 `claude-opus-5-5` ($4/$20, "Moderate"); Sonnet 5.5 `claude-sonnet-5-5` ($2/$10, "Fast"); Haiku 5.5 `claude-haiku-5-5` (from $0.10/$0.50, "Fastest"). All have 1M context and 128K max output. Haiku 4.5 (`claude-haiku-4-5`, 200K context) is a legacy model that is still available — [Claude models overview](https://platform.claude.com/docs/en/about-claude/models/overview)
- Haiku 5.5 was released October 7, 2026 and targets "high-volume, latency-sensitive tasks such as classification, extraction, and routing". Pricing: input $0.10/MTok ≤100k-token prompts ($0.50 above); output $0.50 ($2.50 above); 5m cache write $0.125; 1h cache write $0.20; cache read $0.01 (≤100k). Batch is 50% off. Adaptive thinking is on by default, controlled by `effort` (default `medium`). "Omit `temperature`, `top_p`, and `top_k`, since a non-default value for any of them returns a 400 error." It uses the newer tokenizer: "approximately 30% more tokens than on Claude Haiku 4.5" — [Claude Haiku 5.5 overview](https://platform.claude.com/docs/en/models/haiku-5-5/overview)
- Full price table (per MTok, input / 5m write / 1h write / cache hit / output): Opus 5.5 $4 / $5 / $8 / $0.20 / $20; Sonnet 5.5 $2 / $2.50 / $4 / $0.10 / $10; Sonnet 5 $2 / $2.50 / $4 / $0.20 / $10; Haiku 4.5 $1 / $1.25 / $2 / $0.10 / $5. Cache hits cost 0.05x base on Opus 5.5 and Sonnet 5.5 and 0.1x on most others. Batch API is 50% off — [Anthropic pricing](https://platform.claude.com/docs/en/about-claude/pricing)
- Sonnet 5's $2/$10 price, announced as introductory, "is now the standard price"; the planned rise to $3/$15 on Sept 1, 2026 "will not occur" — [Anthropic pricing](https://platform.claude.com/docs/en/about-claude/pricing)
- Minimum cacheable prompt length: Haiku 5.5, Sonnet 5.5, Opus 5.5, Opus 5 = 512 tokens; Sonnet 5 = 1,024; **Haiku 4.5 = 4,096**. Shorter prefixes silently don't cache. Up to 4 breakpoints. TTL 5 min (write 1.25x) or 1 h (write 2x). Cache hits "generally" improve time-to-first-token. Pre-warming removes the first-request cache-miss latency — [Anthropic prompt caching](https://platform.claude.com/docs/en/build-with-claude/prompt-caching)
- A cache read refreshes the TTL at no extra cost, so requests that share a prefix and start <5 min apart keep the 5-minute cache warm indefinitely. Keep-alive pre-warming uses `max_tokens: 0`. Mid-conversation `{"role":"system"}` messages can add instructions without invalidating the cached prefix (listed for Opus 5/5.5, Sonnet 5.5, Fable; Haiku 5.5 not yet listed). Sonnet 5.5 rejects `thinking: {type:"disabled"}`; to turn thinking off use `{type:"between_tools"}`. Opus 5.5 thinking cannot be disabled (default effort `medium`). Anthropic ships no official Rust SDK (official: Python, TS, Java, Go, Ruby, C#, PHP) — Anthropic claude-api reference bundled with Claude Code (cached 2026-09-25); verify at [thinking docs](https://platform.claude.com/docs/en/build-with-claude/thinking) and [prompt caching](https://platform.claude.com/docs/en/build-with-claude/prompt-caching)

**OpenAI (official pricing page fetched 2026-10-08; Standard tier, per 1M tokens, input / cached input / output)**
- GPT-5.5 $5.00 / $0.50 / $30.00; GPT-5.4 $2.50 / $0.25 / $15.00; **GPT-5.4-mini $0.75 / $0.075 / $4.50; GPT-5.4-nano $0.20 / $0.02 / $1.25**; GPT-5-mini $0.25 / $0.025 / $2.00; GPT-5-nano $0.05 / $0.005 / $0.40 — [OpenAI API pricing](https://developers.openai.com/api/docs/pricing)

**Google Gemini API (page "last updated October 7, 2026")**
- Gemini 3.6/3.7/3.8 Flash: $0.75 input / $3.75 output / $0.075 cached. This is a promotional rate "through December 31, 2026; rates double January 1, 2027". Gemini 3.5 Flash $1.50 / $9.00 / $0.15 cached. Gemini 3.5 Flash-Lite $0.30 / $2.50 (no context caching). **Gemini 3.1 Flash-Lite $0.25 / $1.50 / $0.025 cached**. All Flash/Flash-Lite models have a free tier. Paid tiers do not use content for product improvement (the free tier does) — [Gemini API pricing](https://ai.google.dev/gemini-api/docs/pricing)
- Gemini 2.0 Flash/Flash-Lite were shut down on June 1, 2026 (third-party summary) — [morphllm Gemini pricing](https://www.morphllm.com/gemini-api-pricing)

**DeepSeek**
- The official docs list `deepseek-flash` (served by DeepSeek-V4.1-Flash) and `deepseek-v4-pro`. Legacy names `deepseek-v4-flash`… "are still accepted" but are billed at the Flash price — [DeepSeek API docs](https://api-docs.deepseek.com/quick_start/pricing)
- V4.1-Flash: $0.30/M input, $1.20/M output, off-peak $0.15/$0.60, cached input ~98% cheaper, 1M context. These numbers come from aggregators and were NOT verified on DeepSeek's own price table — [infrabase](https://infrabase.ai/models/deepseek-v4-1-flash); [anotherwrapper](https://anotherwrapper.com/tools/llm-pricing/deepseek-v4.1-flash)

**Benchmarks**
- VNTL's top band (GPT-4o 0.75, Claude 3 Opus 0.746, DeepSeek-V3 0.742) has not been updated with 2025–26 frontier models. No current VNTL scores exist for Claude 4.x/5.x, GPT-5.x, Gemini 3.x or DeepSeek V4 — [benchmarklist VNTL](https://benchmarklist.com/benchmarks/vntl/)

### Inferences
- **Per-line request shape (assumed):** cached prefix ≈ 4,000 tokens (system prompt + glossary + rolling history, grown append-only), ~100 new tokens written to cache, ~50 uncached input tokens, ~40 output tokens. Thinking is kept minimal (low effort). At 500 lines/hour:
  - Haiku 5.5 ≈ $0.00008/line → **≈ $0.04/h** (≈ $0.09/h if each line also uses ~200 thinking tokens).
  - Haiku 4.5 ≈ $0.00078/line → ≈ $0.39/h. Its 4,096-token cache minimum means short prompts don't cache at all.
  - Sonnet 5.5 ≈ $0.00115/line → **≈ $0.58/h**, plus any thinking tokens.
  - Opus 5.5 ≈ $0.0023/line → ≈ $1.15/h, plus thinking, which is always on.
  - GPT-5.4-mini ≈ $0.30/h; GPT-5.4-nano ≈ $0.08/h; GPT-5-nano ≈ $0.02/h.
  - Gemini 3.1 Flash-Lite ≈ $0.10/h; Gemini 3.x Flash ≈ $0.28/h (promo rate).
  - DeepSeek Flash ≈ $0.05/h (unverified prices).
  - All of these are rough estimates (±2x). Output tokens dominate once caching works.
- Haiku 5.5's 512-token cache minimum (vs 4,096 on Haiku 4.5) and $0.01 cache reads make it a far better fit than Haiku 4.5. Short VN prompts (system + glossary ≈ 1–2k tokens) now cache.
- Thinking is the hidden cost and latency risk for translation. On Haiku 5.5 and Sonnet 5.5, set `effort` to `low`. On Sonnet 5.5, `between_tools` effectively disables thinking for tool-less calls. Opus 5.5 cannot turn thinking off, which makes it a poor fit for <500 ms first-token targets.
- Haiku 5.5 rejects non-default sampling parameters, so determinism must come from the prompt (strict output format, examples), not from `temperature=0`.
- Japanese tokenization on Anthropic's newer tokenizer (~30% more tokens than Haiku 4.5 for the same text) inflates costs a little. It does not change the conclusions.
- OpenRouter can serve as a "one key, many models" BYOK option through its OpenAI-compatible API. Its per-model prices pass through provider prices plus a fee (not verified here).

### Gaps
- No measured TTFT or tokens/sec figures for Haiku 5.5, Gemini Flash-Lite, GPT-5.4-nano or DeepSeek Flash. Anthropic only publishes relative labels ("Fastest"). These must be benchmarked from the target regions.
- Whether Haiku 5.5 accepts `thinking: {type:"disabled"}` or mid-conversation system messages is not confirmed. Check `capabilities.thinking.types.disabled` via the Models API.
- DeepSeek official price table not fetched. OpenRouter pricing and fee not researched (search budget exhausted). Gemini context-caching storage fees and implicit-caching behaviour not captured.
- No 2026 independent JA→EN fiction benchmark covering current frontier models was found.

---

## 3. Offline / local options: Bergamot (Firefox Translations), OPUS-MT/CTranslate2, Sugoi, NLLB/MADLAD/Seamless, dedicated small MT LLMs, local general LLMs; hardware throughput on AMD handhelds

### Takeaway
Three offline tiers exist:
1. **Tiny NMT** (Firefox/Bergamot Marian models, MPL-2.0; OPUS-MT, Apache-2.0). Instant on CPU, freely redistributable, but weak for VN dialogue.
2. **Small dedicated MT LLMs** (0.35–7B): HY-MT1.5-1.8B/7B, TranslateGemma 4B/12B, LFM2-350M-ENJP-MT, Seed-X-7B. Good quality per watt, but each has its own licence caveat.
3. **14B+ JA→EN fine-tunes and general LLMs**: Sugoi-14B-Ultra (Apache-2.0, Qwen2.5-14B base), Gemma 3/4, Qwen3.5, Mistral-Small. Best offline quality, but need ≥12 GB VRAM.

On a Steam Deck or ROG Ally, llama.cpp/Vulkan runs a 7B Q4 model at only ~17–19 tokens/s generation and ~140–200 tokens/s prompt processing. That pushes handhelds toward ≤4B models with KV-cache reuse, or toward the cloud. Avoid shipping NLLB, SeamlessM4T, Sakura and PLaMo by default (non-commercial licences).

### Cited Findings
**Firefox Translations / Bergamot**
- Firefox supports Chinese, Japanese and Korean translation on desktop and Android, fully on-device and offline after the model download (Aug 2025 announcements). CJK "required us to rethink both the architecture and how we algorithmically segment text" — [Mozilla blog, 2025-08-18](https://blog.mozilla.org/en/firefox/cjk-translation-on-android/); [AlternativeTo news, Aug 2025](https://alternativeto.net/news/2025/8/firefox-now-supports-chinese-japanese-and-korean-translation-on-desktop-and-android/)
- Wikipedia says Firefox 135.0 added CJK, which conflicts with the Aug-2025 (≈Fx 142) announcements. Integrated translation shipped in Firefox 118 (Sept 2023) — [Wikipedia: Project Bergamot](https://en.wikipedia.org/wiki/Project_Bergamot)
- The `mozilla/firefox-translations-models` repo was deprecated and archived on Dec 15, 2025. Models now live in Google Cloud Storage with a Model Registry (UI + JSON). Model configs are `tiny`, `base` and `base-memory`, with int8 precision variants — [firefox-translations-models](https://github.com/mozilla/firefox-translations-models)
- `mozilla/translations` holds the training pipeline and models. Code is MPL-2.0, and "The model files are distributed under the MPL 2.0 license." Models use Marian and are "compatible with bergamot-translator" — [mozilla/translations](https://github.com/mozilla/translations)
- Release gate: models ship if they are within ~5% of Google Translate's COMET (dashboard description) — [Firefox models dashboard](https://mozilla.github.io/translations/firefox-models/). The dashboard data failed to load during fetch.

**OPUS-MT / CTranslate2**
- Helsinki-NLP/opus-mt-ja-en: licence apache-2.0; transformer-align; 41.7 BLEU, chrF 0.589 on Tatoeba ja-en (short, simple sentences); weights from 2019-12-18 — [HF opus-mt-ja-en](https://huggingface.co/Helsinki-NLP/opus-mt-ja-en)
- CTranslate2 (MIT) supports encoder-decoder models (Transformer/Marian, NLLB, M2M-100, Whisper), decoder-only models (Llama, Qwen2, Mistral) and encoders. Quantization: INT8, INT16, AWQ INT4. CPUs: x86-64 and ARM64. OPUS-MT on CPU runs at 525 tok/s (696 tok/s int8) vs Marian's 344.5 — [CTranslate2 README](https://github.com/OpenNMT/CTranslate2)

**Sugoi**
- Sugoi Translator (offline NMT) scored 0.6093 on VNTL, above Google Translate (0.5395) — [VNTL leaderboard](https://huggingface.co/datasets/lmg-anon/vntl-leaderboard)
- The community converted Sugoi v4 (fairseq) to CTranslate2 (~1.1 GB model file) — [HF entai2965/sugoi-v4-ja-en-ctranslate2](https://huggingface.co/entai2965/sugoi-v4-ja-en-ctranslate2/tree/main)
- Sugoi-14B-Ultra: base Qwen2.5-14B (via Instruct); licence Apache 2.0; GGUF Q2_K 5.77 GB / Q4_K_M 8.99 GB / Q8_0 15.7 GB. Recommended prompt "You are a professional localizer whose primary goal is to translate Japanese to English…". Sampling temp 0.1, top-k 40, top-p 0.95, min-p 0.05, repeat penalty 1.1. "Context length around 10 lines optimal; extended context may degrade quality." Claimed BLEU 21.38 vs 13.67 for its predecessor — [HF Sugoi-14B-Ultra-GGUF](https://huggingface.co/sugoitoolkit/Sugoi-14B-Ultra-GGUF)

**VNTL / community local models**
- lmg-anon/vntl-llama3-8b-v2 (based on rinna/llama-3-youko-8b) scored 69.52 on VNTL — [benchmarklist lmg-anon](https://benchmarklist.com/providers/lmg-anon/)
- r/LocalLLaMA thread (2025-12-24) on the "best small local model" for JA→EN manga OCR text recommended: Gemma-3-12B-IT-QAT; Sugoi-14B-Ultra ("the best small ja-en MTL model"); PLaMo 2 Translate (captures tone; poster says 12 GB VRAM, fast); LFM2-350M-ENJP-MT (tiny); Mistral-Small-3.1-24B (more accurate, larger) — [r/LocalLLaMA snapshot](https://reddit.sentinel-team.org/posts/1pubu7x/snapshots/2025-12-24T10%3A37%3A59.36957Z)

**Dedicated small MT LLMs (2025–26)**
- **TranslateGemma** (Google): released Jan 2026 in 4B/12B/27B on the Gemma 3 architecture. 55 languages incl. ja/zh/ko. Licence "gemma" (Gemma terms). **Context: 2K tokens total input.** 4B scores WMT24++ MetricX 5.32 and COMET 81.6. Supports image input ("text-extraction-and-translation from image"). GGUF via llama.cpp/Ollama/LM Studio — [HF translategemma-4b-it](https://huggingface.co/google/translategemma-4b-it); [Gemma releases](https://ai.google.dev/gemma/docs/releases)
- **HY-MT1.5** (Tencent), open-sourced 2025-12-30: 1.8B and 7B. "33 languages + 5 dialects" per press, "36 languages" per the model card (conflict). Features terminology intervention, contextual translation and formatted translation. FP8 and GPTQ-Int4 quants. ~1 GB memory quantized. "Average response time of about 0.18 seconds for Chinese inputs of around 50 tokens" — [HF HY-MT1.5-1.8B](https://huggingface.co/tencent/HY-MT1.5-1.8B); [MarkTechPost 2026-01-04](https://www.marktechpost.com/2026/01/04/tencent-researchers-release-tencent-hy-mt1-5-a-new-translation-models-featuring-1-8b-and-7b-models-designed-for-seamless-on-device-and-cloud-deployment/)
- HY-MT1.5 prompt templates: terminology "参考下面的翻译：{source_term} 翻译成 {target_term}…将以下文本翻译为{target_language}"; context "{context}参考上面的信息，把下面的文本翻译成{target_language}，注意不需要翻译上文". Parameters top_k 20, top_p 0.6, rep. penalty 1.05, temp 0.7, no default system prompt — [HF HY-MT1.5-7B](https://huggingface.co/tencent/HY-MT1.5-7B)
- Predecessor Hunyuan-MT-7B won first place in 30 of 31 WMT2025 categories it entered. It uses the TENCENT HUNYUAN COMMUNITY LICENSE — [DataLearner](https://www.datalearner.com/en/ai-models/pretrained-models/Hunyuan-MT-7B). That licence's "Territory" excludes the EU, UK and South Korea — [canirun.ai licence summary](https://canirun.ai/license/tencent-hunyuan-community/). The HY-MT1.5 card fetched did not show its licence.
- **Seed-X-PPO-7B** (ByteDance, July 2025): licence OpenMDW; Mistral-based 7B; 28 languages incl. ja/ko/zh. Prompt needs a target tag at the end (e.g., `<zh>`). Official GPTQ-8/AWQ-4 quants; the card warns against unofficial quants. Claims parity with "Gemini-2.5, Claude-3.5, GPT-4" — [HF Seed-X-PPO-7B](https://huggingface.co/ByteDance-Seed/Seed-X-PPO-7B)
- **LFM2-350M-ENJP-MT** (Liquid AI, 2025-11-28): 350M params, EN↔JA, licence LFM1.0 (commercial use restricted by revenue threshold). GGUF available. Aimed at "short-to-medium inputs", near real-time. Temp 0.5, rep. penalty 1.05 — [HF LFM2-350M-ENJP-MT](https://huggingface.co/LiquidAI/LFM2-350M-ENJP-MT)
- **PLaMo 2 Translate** (Preferred Networks): EN/JA. PLaMo community licence; commercial use requires a separate application. A vLLM recipe says ≥24 GB VRAM, which conflicts with a Reddit user's 12 GB — [Ollama mitmul/plamo-2-translate](https://ollama.com/mitmul/plamo-2-translate); [vLLM recipe](https://recipes.vllm.ai/pfnet/plamo-2-translate)

**Massively multilingual NMT (licences)**
- NLLB-200-distilled-600M: **CC-BY-NC**, "a research model and is not released for production deployment". Trained on ≤512-token inputs — [HF NLLB-200-distilled-600M](https://huggingface.co/facebook/nllb-200-distilled-600M)
- SeamlessM4T v2 large: **cc-by-nc-4.0**, 2.3B params, 96 text languages — [HF seamless-m4t-v2-large](https://huggingface.co/facebook/seamless-m4t-v2-large)
- MADLAD-400 MT models: Apache 2.0 — [HF madlad400-7b-mt README](https://huggingface.co/jbochi/madlad400-7b-mt/blob/9a574aeab2c10a86195408ee795eabab40aaf8a3/README.md)
- Sakura LLM (JA→ZH light-novel model, Qwen-based 14B): CC-BY-NC-SA-4.0; supports a terminology dictionary ("GPT Dictionary") — [PromptLayer Sakura-14B-Qwen2.5 v1.0](https://www.promptlayer.com/models/sakura-14b-qwen25-v10-gguf); [HF SakuraLLM](https://huggingface.co/SakuraLLM/models)

**Newer general open models**
- Gemma 4 released 2026-03-31 (E2B, E4B, 31B, 26B-A4B), MTP variants 2026-04-16, Gemma 4 12B Unified 2026-06-03 — [Gemma releases](https://ai.google.dev/gemma/docs/releases)
- Qwen3.5 Small (0.8B, 2B, 4B, 9B) released ~2026-03-03; "201 languages"; multimodal — [GIGAZINE](https://gigazine.net/gsc_news/en/20260303-qwen-3-5-small)

**Throughput on AMD APUs (llama.cpp Vulkan scoreboard, Llama-2-7B Q4_0)**
- Steam Deck (Van Gogh RDNA2): pp512 144.3 t/s, tg128 17.5 t/s. Ryzen Z1 Extreme: pp512 199.4, tg128 18.8. Ryzen 6000: 240.9 / 21.3. Ryzen 8000: 267.3 / 19.8. Ryzen AI 300: 479.1 / 22.4. Reference dGPU RX 7600: 1167 / 58.0 — [llama.cpp discussion #10879](https://github.com/ggml-org/llama.cpp/discussions/10879)

### Inferences
- **Handheld latency:** generation on APUs is memory-bandwidth-bound at ~17–22 t/s for a ~3.8 GB 7B Q4 model. A 30-token English line therefore takes ~1.5–2 s to finish, though the first token can come in <0.5 s if the prompt prefix is already in the KV cache. Without prefix reuse, an 800-token prompt (system + glossary + context) costs ~4–6 s of prompt processing on a Deck. Use llama.cpp's prompt/KV cache (`cache_prompt`/slot reuse) and an append-only prompt layout.
- Scaling by size: a 1.8B model at Q4 (~1.1 GB) should generate ~3x faster than 7B (~50–60 t/s on a Deck). That fits the <500 ms first-words goal. 14B models (Sugoi-14B Q4_K_M ≈ 9 GB) would run ~8–10 t/s and compete with the game for the Deck's 16 GB of shared memory. Treat 14B+ as a desktop-dGPU option.
- **Licence-driven default set for redistribution:**
  - Bundle-safe: Firefox/Bergamot models (MPL-2.0), OPUS-MT (Apache-2.0), MADLAD-400 (Apache-2.0), Sugoi-14B-Ultra (Apache-2.0).
  - Download-with-terms (user accepts the licence at download): TranslateGemma/Gemma 4 (Gemma terms), Qwen3.5 (check the per-model licence), Seed-X (OpenMDW), LFM2 (revenue-threshold licence), HY-MT1.5/Hunyuan (territory exclusion for EU/UK/KR, which matters for a global app).
  - Don't ship; let users point at their own files: NLLB, SeamlessM4T (NC), Sakura (NC-SA), PLaMo (commercial use needs approval).
- TranslateGemma's 2K-token context limits rolling-dialogue prompts to a handful of lines plus a small glossary. HY-MT1.5's explicit terminology and context templates suit the glossary and previous-lines design better.
- No offline model is known to match frontier cloud LLMs on VN dialogue. The VNTL gap between Sugoi NMT (0.61) and vntl-llama3-8b (0.695) and GPT-4o (0.75) suggests ~8B fine-tunes recover most of the gap. This is a weak inference from one narrow benchmark.

### Gaps
- The Firefox model registry could not be loaded, so the exact JA/ZH/KO↔EN pairs, sizes (MB) and COMET scores are unverified. Expect tens of MB per direction (unconfirmed).
- No JA→EN VN-specific scores for TranslateGemma, HY-MT1.5, Seed-X, Qwen3.5, Gemma 4, Shisa v2 or Tower+ were found. VNTL has not been updated for them.
- The licence of the Sugoi v4 offline NMT model (CT2 conversions) is unclear. HY-MT1.5's own licence text was not seen.
- No measured tokens/sec for Radeon 780M/890M/8060S with current Qwen3.5/Gemma 4 small models. ROG Ally X / Z2 Extreme numbers not found.
- WMT25 human-evaluation findings for EN↔JA could not be retrieved (search budget exhausted).

---

## 4. Platform-native translation (Apple Translation framework, Windows AI APIs, Chrome/Edge Translator API)

### Takeaway
macOS is the only desktop OS with a usable native offline translation API for a native app. From **macOS 26**, `TranslationSession(installedSource:target:)` works without any UI, provided the language packs are already installed. Downloading them still needs the SwiftUI `.translationTask` flow. Windows has **no** OS translation API (Windows AI APIs list "Live Translation" only as a planned audio-caption feature). The Chrome/Edge Translator APIs are web-only. Linux has nothing native.

### Cited Findings
- `TranslationSession` is available on macOS 15.0+, iOS 18.0+ and Mac Catalyst 26. "All translations using the `TranslationSession` class are processed on the user's device." Apple "may collect API usage and performance metrics including the app bundle ID and the original and translated language, but this data does not include the original or translated content". Methods: `translate(String)`, `translate(AttributedString)`, `translate(batch:)` (streams responses), `translations(from:)`, `prepareTranslation()`, `isReady`, `cancel()`, plus `Strategy` (preferred model) — [Apple TranslationSession](https://developer.apple.com/documentation/translation/translationsession)
- `init(installedSource:target:)` is available on iOS/iPadOS/macOS/Mac Catalyst **26.0+**. "If one or both of the languages aren't installed on the device already, attempting to translate will throw errors. In order to get the person's permission to download languages… translate using a TranslationSession provided by translationTask" — [Apple init(installedSource:target:)](https://developer.apple.com/documentation/translation/translationsession/init(installedsource:target:))
- Windows AI APIs (page updated 2026-10-02) cover Phi Silica (NPU; GPU on RTX 30+/RX 9060+ with Developer Mode), Text Recognition (OCR, NPU only), Speech Recognition, imaging APIs and Image Generation. "**Live Translation (Not yet supported)**" is listed as a planned captions feature. Phi Silica is being replaced by "Aion Instruct" (Insider rollout Nov 2026, retail Jan 2027) — [Windows AI APIs](https://learn.microsoft.com/en-us/windows/ai/apis/)
- Edge 148 ships the JavaScript Translator and Language Detector APIs: on-device, "145+ languages", free. The blog only mentions websites and extensions, with no OS-level API — [Microsoft Edge blog 2026-06-02](https://blogs.windows.com/msedgedev/2026/06/02/expanding-on-device-ai-in-microsoft-edge-new-models-and-apis-for-the-web/)
- Chrome's Translator API is stable from Chrome 138 and on-device ("expert model"). It works on desktop only ("These APIs don't work on mobile devices") and hides per-pair download status for privacy — [Chrome Translator API](https://developer.chrome.com/docs/ai/translator-api)

### Inferences
- macOS: wrap `TranslationSession` in a small Swift static library or helper exposed over a C ABI (e.g., swift-bridge or `@_cdecl`) and call it from Rust. Ship a tiny SwiftUI onboarding window that runs `.translationTask` once to download the JA/ZH/KO packs. After that, the headless initializer works. Treat it as a free offline tier with NMT-class quality; no VNTL score exists.
- Windows: native options are bundled or downloaded models (Bergamot/CT2/llama.cpp) or the cloud. Phi Silica could technically be prompted to translate, but it is a Limited Access Feature tied to Copilot+/specific GPUs and is being replaced. Not worth targeting in 2026.
- Browser Translator APIs are irrelevant to a native app (they could only be reached by embedding a browser runtime, which is not recommended).

### Gaps
- The Apple Translation language list and quality for JA→EN fiction were not verified. Whether `Strategy` exposes a higher-quality or LLM option on macOS 26 is not documented in what was fetched.
- No information on whether Apple Intelligence's Foundation Models framework is a better on-device JA→EN translator than the Translation framework.

---

## 5. Rust integration paths (CT2, Bergamot, llama.cpp, mistral.rs/candle, HTTP servers, cloud streaming) and bundling vs downloading

### Takeaway
- Cloud and local servers: use **reqwest + an SSE parser** against three wire formats (Anthropic Messages, OpenAI-compatible Chat Completions, DeepL/Google REST). OpenAI-compatible alone covers OpenAI, Gemini (compat mode), DeepSeek, OpenRouter, Ollama, LM Studio and llama-server.
- In-process local LLMs: **llama-cpp-2** (llama.cpp bindings with a `vulkan` feature), which is the only mainstream path with AMD-APU GPU acceleration on Linux and Windows.
- In-process NMT: **ct2rs** (CTranslate2). Bergamot has no maintained Rust crate and needs C++ FFI.
- mistral.rs lacks Vulkan, so it is a poor fit for AMD handhelds.

### Cited Findings
- `ct2rs` wraps `ctranslate2::Translator`, `Generator` and `Whisper`, with tokenizer-integrated helpers and "a streaming API that utilizes callback closures". Tested with BART, BLOOM, FALCON, Marian-MT, MPT, NLLB, GPT-2, GPT-J, OPT, T5 and Whisper. Tested on macOS and Linux; "Windows support is available experimentally". Needs CMake — [docs.rs ct2rs](https://docs.rs/ct2rs); [GitHub jkawamoto/ctranslate2-rs](https://github.com/jkawamoto/ctranslate2-rs)
- CTranslate2 is MIT-licensed, supports INT8/INT16/AWQ-INT4 and runs on x86-64 and ARM64 — [CTranslate2](https://github.com/OpenNMT/CTranslate2)
- Bergamot: no official Rust crate. `marek_translate_locally` binds translateLocally (a bergamot-translator wrapper). Bergamot is C++ and can be compiled to WASM — [lib.rs marek_translate_locally](https://www.lib.rs/crates/marek_translate_locally); [Rust users forum](https://users.rust-lang.org/t/crate-for-translating-text/93257). A maintained C# wrapper (BergamotTranslatorSharp) shows the FFI is practical — [NuGet BergamotTranslatorSharp](https://packages.nuget.org/packages/BergamotTranslatorSharp/)
- `llama-cpp-2` (utilityai) is "a safe, up-to-date Rust binding to llama.cpp" that tracks upstream closely. Feature flags cover CUDA, Metal, **Vulkan** (needs the Vulkan SDK at build time), OpenCL and OpenMP — [llama-cpp-2 crate info](https://rust-digger.code-maven.com/crates/llama-cpp-2); [GitHub utilityai/llama-cpp-rs](https://github.com/utilityai/llama-cpp-rs)
- mistral.rs (MIT): CUDA (FlashAttention), Metal and CPU backends; GGUF 2–8-bit, GPTQ/AWQ/HQQ/FP8. `mistralrs serve` exposes OpenAI-compatible `/v1` and Anthropic-compatible Messages endpoints. Rust SDK via `cargo add mistralrs`. **No Vulkan or AMD mention** — [GitHub mistral.rs](https://github.com/EricLBuehler/mistral.rs)
- Ollama's OpenAI-compatible endpoints at `http://localhost:11434/v1/` include `/v1/chat/completions` and `/v1/completions` with streaming (`stream_options.include_usage`). Unsupported: logprobs, `tool_choice`, image URLs (base64 only) — [Ollama OpenAI compatibility](https://docs.ollama.com/api/openai-compatibility)
- Anthropic has no official Rust SDK, so Rust code calls the HTTP Messages API with SSE streaming — Anthropic claude-api reference (cached 2026-09-25); see [streaming docs](https://platform.claude.com/docs/en/build-with-claude/streaming)

### Inferences
- Recommended architecture: a `Translator` trait with an async `translate_stream(segment, ctx) -> Stream<Delta>` method, implemented by:
  - (a) `AnthropicBackend` (raw reqwest + SSE);
  - (b) `OpenAICompatBackend`, one implementation for OpenAI, Gemini-compat, DeepSeek, OpenRouter, Ollama, LM Studio, llama-server and mistral.rs serve;
  - (c) `DeepLBackend`, `GoogleBackend`, `AzureBackend`, `AmazonBackend` (non-streaming, segment-level);
  - (d) `LlamaCppBackend` (in-process llama-cpp-2 with Vulkan, KV-cache slot reuse);
  - (e) `Ct2Backend` (ct2rs for Marian/OPUS-MT/Sugoi-v4 CT2);
  - (f) `BergamotBackend` (C++ FFI via `cxx`, behind a feature flag);
  - (g) `AppleBackend` (macOS 26 Swift shim).
- In-process llama-cpp-2 vs an external Ollama or LM Studio server:
  - In-process gives the lowest latency, control over KV-cache reuse and no extra install. It costs build complexity (Vulkan SDK, per-platform binaries) and the app has to track llama.cpp upstream.
  - An external server is zero-build and lets users manage models themselves. Its costs are another moving part and less control over prompt caching. llama-server's `cache_prompt` is controllable; Ollama's caching behaviour is not documented here.
  - Offer both: bundled llama.cpp for "it just works", plus an "OpenAI-compatible URL" option for power users.
- CTranslate2's GPU path is CUDA-only (general knowledge, not verified here), so on AMD handhelds CT2 runs on CPU. That is fine for Marian-size models but slow for decoder LLMs. Use llama.cpp Vulkan for LLMs.
- Bundling vs downloading:
  - Bundle only small, permissively licensed NMT: Bergamot JA→EN (MPL-2.0, tens of MB) and/or OPUS-MT CT2 (Apache-2.0, ~300 MB fp32 / smaller int8).
  - Download LLM weights on demand, with a model catalogue showing licence, size, VRAM need, measured t/s on the user's hardware, and a licence-acceptance step for Gemma/LFM/Hunyuan/OpenMDW terms.
  - Verify downloads with checksums. Use Hugging Face mirrors with resumable downloads.

### Gaps
- A maintained Bergamot C API and build recipe for Windows, macOS and Linux was not checked. Whether Mozilla's bergamot-translator fork still builds natively (vs WASM-only) is unknown.
- `candle` with Vulkan or AMD support was not researched.
- ct2rs's latest version is unclear (docs.rs shows both 0.9.17 and 0.10.0).

---

## 6. Quality techniques: segmentation, line joining, honorifics, translation memory, glossary injection, speaker detection, streaming display, OCR-error robustness

### Takeaway
Evidence from LLM manga translation research:
- Translating a **whole page or scene of lines together** beats line-by-line.
- More context **beyond** the current unit hurts unless it is compressed into a **rolling summary**.
- Visual context helps.

VN-specialised local models advise **~10 lines of context**. Combined with an exact-match and fuzzy translation memory, a speaker-name channel and glossary injection, this gives a concrete pipeline. Direct evidence on how robust LLM MT is to Japanese OCR noise is thin.

### Cited Findings
- Manga MT with multimodal LLMs (Lippmann et al., TU Delft and Mantra), all with GPT-4-Turbo:
  - Page-by-page translation beats line-by-line (BLEURT 0.565 vs 0.523 on JA→EN).
  - Feeding whole volumes gave the *lowest* visual-context scores. The best long-context variant kept "a rolling, fixed-length summary of the story" (chain-of-density).
  - Adding page images improved results (best: ChrF 36.8, BLEURT 0.582, xCOMET 0.776). That beat the prior SOTA scene-aware NMT (36.1 ChrF, xCOMET 0.670).
  - Human evaluation found fewer minor and major errors than the official translation, but "significantly higher number of critical errors".
  - [arXiv 2411.02589](https://arxiv.org/html/2411.02589v2)
- Sugoi-14B-Ultra: "Context length around 10 lines optimal; extended context may degrade quality" — [HF Sugoi-14B-Ultra-GGUF](https://huggingface.co/sugoitoolkit/Sugoi-14B-Ultra-GGUF)
- HY-MT1.5 natively supports terminology intervention, contextual translation (context marked "do not translate") and formatted translation (tags preserved) — [HF HY-MT1.5-1.8B](https://huggingface.co/tencent/HY-MT1.5-1.8B); [HF HY-MT1.5-7B](https://huggingface.co/tencent/HY-MT1.5-7B)
- DeepL `context` (free, untranslated), `glossary_ids` and `custom_instructions` are the MT-API equivalents — [DeepL API reference](https://developers.deepl.com/docs/api-reference/translate)
- Firefox's CJK work needed new segmentation, because CJK scripts "do not insert a space character between sentences" — [Mozilla blog](https://blog.mozilla.org/en/firefox/cjk-translation-on-android/); [Windows Report](https://windowsreport.com/firefox-brings-cjk-translation-to-android-with-local-privacy/)
- Sakura LLM uses a terminology dictionary to keep proper nouns and pronouns consistent in JA→ZH — [PromptLayer Sakura](https://www.promptlayer.com/models/sakura-14b-qwen25-v10-gguf)
- Prompt-cache reads refresh the TTL, so a prefix reused at least every 5 minutes stays warm. Pre-warming removes first-request latency — [Anthropic prompt caching](https://platform.claude.com/docs/en/build-with-claude/prompt-caching)

### Inferences (pipeline design)
1. **Text stabilisation:** VNs use typewriter text effects. Re-OCR until text is unchanged for ~150–300 ms or the box shows an "end" glyph, then dispatch. Optionally send a speculative partial translation earlier for very long boxes.
2. **Normalisation and memory:**
   - Normalise with NFKC, full/half-width folding and whitespace removal. Map common OCR confusables (ー/一/－, ロ/口, カ/力, ニ/二, へ/ヘ, ぱ/ば) only for the *cache key*, never for the text sent to the model.
   - Key = hash(normalised_text + speaker + game_id). Hit = instant display. Add fuzzy lookup (normalised Levenshtein ≤ ~10%) to absorb OCR jitter.
   - Persist per game (SQLite) so backlog or replay never retranslates.
3. **Segmentation and joining:**
   - Join lines inside one text box (VN line breaks are layout, not sentences).
   - Treat a box as a unit when it ends with 。！？…」』 or similar. If it ends mid-clause (no terminator, or a trailing 、/particle), buffer it and send as context with the next box. Or translate it now and mark it "continued", with the model told the next box continues the sentence.
   - For manga, group by page and send the page as one request with numbered bubbles (the page-by-page finding).
4. **Speaker detection:**
   - OCR the name-plate region separately (per-game ROI template).
   - Otherwise parse 【名前】, 「…」 or "名前「…」" patterns.
   - Pass the speaker as structured metadata. Auto-add unseen names to a pending glossary for the LLM to romanise once, then pin that romanisation.
5. **Glossary:** per-game JSON of JP term → EN term (+ gender/pronoun, honorific policy). Inject it in the cached system block for LLMs, as `glossary_ids` for DeepL, and with the terminology template for HY-MT. Append-only edits keep the LLM cache valid.
6. **Honorifics:** a user toggle ("keep -san/-chan/-senpai" vs "localise"), stated in the system prompt and DeepL `custom_instructions`. Default to keep for VN audiences (community convention; not a cited fact).
7. **Streaming display:** stream LLM tokens into the overlay as they arrive (first words in ~TTFT). MT APIs return whole segments, so show a spinner, then the full text. Keep the earlier translation visible until the new one starts streaming.
8. **OCR noise:** tell the LLM the input is OCR output that may contain misrecognised kana/kanji, and to infer the intended text from context while not "correcting" deliberate dialect or slang. Optionally send the OCR confidence per line. Classic NMT has no such recovery, so high-noise lines should prefer LLM backends.

### Gaps
- No controlled study was found on how robust current LLMs (or Bergamot/DeepL) are to *Japanese* OCR character errors in MT. The available studies cover OCR noise in QA or low-resource MT training data, not JA→EN inference.
- No measured benefit was found for passing screenshots (vision) to Haiku- or Flash-class models for VN translation. The manga study used GPT-4-Turbo only.

---

## 7. Synthesis for the report writer: comparison matrix, recommended tiered backend strategy, and LLM prompt/context design

### Takeaway
Recommended tiers:
- **Offline/free:** bundled Bergamot or OPUS-MT for instant baseline output, plus an optional downloaded small MT-LLM (HY-MT1.5-1.8B / TranslateGemma-4B / LFM2-350M-ENJP-MT on handhelds; Sugoi-14B-Ultra / Gemma 4 / Qwen3.5-9B on desktops) through llama.cpp Vulkan.
- **macOS 26:** Apple Translation as a zero-setup offline option.
- **BYO-key MT:** DeepL (with free `context` + glossary), Azure (2M free/month), Google, Amazon, Papago, Yandex.
- **BYO-key LLM (best quality):** Claude Haiku 5.5 by default (≈$0.04–0.09/VN-hour), Claude Sonnet 5.5 as the premium option (≈$0.6/h), plus Gemini Flash-Lite, GPT-5.4-nano/mini, DeepSeek Flash, and any OpenAI-compatible endpoint (OpenRouter, Ollama, LM Studio).

Use one append-only, cache-friendly prompt layout with a static system block, a glossary, a rolling ~10-line dialogue window and a periodically compressed scene summary.

### Cited Findings
(Consolidated from the sections above; see those sections for the sources.)

| Option | JA→EN VN quality evidence | Latency (expected) | HW need | Cost (2026-10) | Licence / redistribution | Languages | Rust path |
|---|---|---|---|---|---|---|---|
| Firefox/Bergamot Marian | No VNTL score; ships if within ~5% of Google COMET ([dashboard](https://mozilla.github.io/translations/firefox-models/)) | Fast on CPU (unmeasured) | CPU | Free | **MPL-2.0 models** ([mozilla/translations](https://github.com/mozilla/translations)) | Many pairs incl. CJK ([Mozilla](https://blog.mozilla.org/en/firefox/cjk-translation-on-android/)) | C++ FFI / no crate |
| OPUS-MT ja-en (CT2) | Tatoeba BLEU 41.7 ([HF](https://huggingface.co/Helsinki-NLP/opus-mt-ja-en)) | 525–696 tok/s CPU ([CT2](https://github.com/OpenNMT/CTranslate2)) | CPU | Free | Apache-2.0 | Many pairs | ct2rs |
| Sugoi NMT (CT2) | VNTL 0.609 ([VNTL](https://huggingface.co/datasets/lmg-anon/vntl-leaderboard)) | Fast (CPU/GPU) | ~1.1 GB | Free | Unclear | JA→EN | ct2rs |
| HY-MT1.5-1.8B / 7B | Claims > commercial APIs ([HF](https://huggingface.co/tencent/HY-MT1.5-1.8B)) | ~0.18 s / 50 tok (claimed) | ~1 GB (1.8B q) | Free | Hunyuan licence; EU/UK/KR excluded (Hunyuan-MT) | 33–36 langs | llama-cpp-2 |
| TranslateGemma 4B/12B/27B | WMT24++ COMET 81.6 (4B) ([HF](https://huggingface.co/google/translategemma-4b-it)) | — | 4B: APU-OK | Free | Gemma terms; **2K ctx** | 55 langs | llama-cpp-2 |
| LFM2-350M-ENJP-MT | "on par with 10x size" ([HF](https://huggingface.co/LiquidAI/LFM2-350M-ENJP-MT)) | near real-time | tiny | Free | LFM1.0 (revenue cap) | EN↔JA | llama-cpp-2 |
| Sugoi-14B-Ultra | Community "best small ja-en" ([Reddit](https://reddit.sentinel-team.org/posts/1pubu7x/snapshots/2025-12-24T10%3A37%3A59.36957Z)) | ~8–10 t/s on APU (inferred) | Q4 ≈ 9 GB | Free | **Apache-2.0** ([HF](https://huggingface.co/sugoitoolkit/Sugoi-14B-Ultra-GGUF)) | JA→EN | llama-cpp-2 |
| NLLB / SeamlessM4T | — | — | — | Free | **CC-BY-NC** (don't ship) | 200 / 96 | ct2rs |
| Apple Translation (macOS 26) | Unknown | On-device | Apple Silicon/Intel Mac | Free | OS API | Unverified list | Swift shim |
| DeepL API | Not on VNTL | Sub-second (unmeasured) | — | Free 500k/mo; $5.49 + $25/M | ToS | ~30+ | reqwest |
| Google NMT / Translation LLM | Google 0.540 on VNTL | Sub-second (unmeasured) | — | $20/M (NMT); $10/M in + $10/M out (LLM); 500k free | ToS | 100+ | reqwest |
| Azure Translator | — | — | — | 2M free/mo; $10/M | ToS | 100+ | reqwest |
| Amazon Translate | — | — | — | $15/M; 2M/mo free 12 mo | ToS | 75+ (not verified) | reqwest |
| Claude Haiku 5.5 | None yet (released 2026-10-07) | "Fastest" | — | $0.10/$0.50; cache read $0.01 | ToS | Multilingual | reqwest+SSE |
| Claude Sonnet 5.5 | Claude 3.x family 0.73–0.746 on VNTL (older gen) | "Fast" | — | $2/$10; cache read $0.10 | ToS | Multilingual | reqwest+SSE |
| Gemini 3.1 Flash-Lite / 3.x Flash | — | — | — | $0.25/$1.50; $0.75/$3.75 promo | ToS | Multilingual | OpenAI-compat |
| GPT-5.4-nano / mini | GPT-4o 0.75 on VNTL (older gen) | — | — | $0.20/$1.25; $0.75/$4.50 | ToS | Multilingual | OpenAI-compat |
| DeepSeek Flash (V4.1) | DeepSeek-V3 0.742 on VNTL (older gen) | — | — | ~$0.30/$1.20 (unverified) | ToS | Multilingual | OpenAI-compat |

### Inferences

**Recommended tiered backend strategy**
1. **Tier 0: instant, offline, bundled (always available).** Bergamot JA/ZH/KO→EN Marian models (MPL-2.0, small) via C++ FFI. If FFI is too costly, use OPUS-MT CT2 via ct2rs. Use it for first-paint, for a "draft" display while an LLM streams, and as the fallback when offline or out of quota. Never the default for VN quality.
2. **Tier 1: offline LLM, downloaded on demand.** Detect hardware at first run and benchmark t/s.
   - APU/handheld (Deck, Ally, Z2): HY-MT1.5-1.8B (if the licence is acceptable in the user's region), TranslateGemma-4B, LFM2-350M-ENJP-MT (JA only), or Qwen3.5-2B/4B / Gemma 4 E4B, all at Q4 on llama.cpp Vulkan with KV-prefix reuse.
   - Desktop dGPU ≥12 GB: Sugoi-14B-Ultra (Apache-2.0, JA→EN), Gemma 4 / Qwen3.5-9B for multilingual, HY-MT1.5-7B / Seed-X-7B.
   - Also expose "OpenAI-compatible local URL" for Ollama, LM Studio or llama-server users.
3. **Tier 2: BYO-key classic MT.** DeepL (default: send the previous 3–8 lines plus speaker as `context`, a glossary via `glossary_ids`, an honorific policy via `custom_instructions`), Azure (best free quota), Google NMT/Translation LLM, Amazon, Papago (KO), Yandex (RU/cheap). Segment-level and non-streaming. Good for users who want predictable, cheap output.
4. **Tier 3: BYO-key LLM (recommended for VN).**
   - Default: **Claude Haiku 5.5** at `effort: low` (cheapest Claude tier, 512-token cache minimum, $0.01/MTok cache reads).
   - "Best quality": **Claude Sonnet 5.5** (`effort: low`, or `thinking: {type:"between_tools"}`).
   - Alternatives: Gemini 3.1 Flash-Lite / 3.x Flash, GPT-5.4-nano/mini, DeepSeek Flash, OpenRouter (any model).
   - Avoid Opus 5.5 and Fable for live translation (thinking can't be turned off, slower). Offer them only for a "re-translate this scene carefully" action.
5. **Platform-native:** on macOS 26+, an "Apple (offline)" backend through a Swift shim with a one-time language-pack download UI. Nothing native on Windows or Linux.
6. **Orchestration:**
   - Check the translation memory first.
   - Then fire the selected backend, and optionally race Tier 0 for an instant draft.
   - Stream into the overlay.
   - Fall back on timeout or error (e.g., LLM TTFT > 1.5 s → show Tier 0 result).
   - Show a per-session spend meter for BYO keys, computed from `usage` fields.

**LLM prompt and context design (cache-friendly, append-only)**
- **Block A: static system prompt (cached, never changes within a session):**
  - Role: professional JA→EN VN localiser.
  - Output contract: only the English line, no notes, no quotes unless the source has 「」; keep the speaker prefix out of the output (the app renders it).
  - Style: natural casual English for dialogue; preserve tone/register differences (keigo vs casual, rough speech, dialect); honorific policy (toggle); keep sound effects and stutters ("e-eh?"); keep ellipses and em-dashes; translate sentence fragments as fragments, consistent with the following box; never add content.
  - OCR caveat: the input may contain OCR errors; infer intended words from context; leave furigana/ruby duplicates out.
  - Unknown names: romanise in Hepburn and reuse consistently.
  - Optional per-game notes: setting, POV character's gender, narrator voice.
  - Size ≈ 600–1,200 tokens, which already passes the 512-token cache minimum on Haiku 5.5, Sonnet 5.5 and Opus 5.5.
- **Block B: glossary (cached; append-only):**
  - Format: `JP | EN | notes` (e.g., `琴音 | Kotone | female, protagonist's childhood friend; calls MC "Yuu-kun"`).
  - New entries are appended (or sent as a mid-conversation system message where supported) so the prefix stays valid. Rebuild the whole block only at scene changes.
- **Block C: scene summary (cached until refreshed):** a 100–200-token rolling summary (who is present, relationships, what just happened). Refresh every ~40–60 lines with a cheap background call, mirroring the chain-of-density finding.
- **Block D: rolling dialogue as conversation turns.** Each turn: user = `{"speaker":"琴音","text":"…","cont":false}`, assistant = the English line. Keep the last ~10–20 turns (Sugoi's ~10-line guidance; the manga study's page-sized unit). Use automatic or top-level caching so each new request reads the whole prior history from cache and writes only the newest turn.
- **When the window overflows:** drop the oldest turns *in a batch* (e.g., every 20 lines). The cache then misses once, rather than on every line.
- **Request settings:**
  - `max_tokens` ~200 per line; streaming on; `effort: low`.
  - No temperature on Haiku 5.5 (400 error), so rely on the prompt for consistency.
  - Stop sequences on a newline if one line per request.
  - Use a 5-minute TTL during active reading. Switch to a 1-hour TTL, or a `max_tokens: 0` keep-alive, if the user pauses longer than 5 minutes.
  - Pre-warm the cache when a game session starts so the first line has no cache-miss latency.
- **Batch mode for manga pages or VN backlog:** send all bubbles of a page numbered (`1: …`, `2: …`) and request numbered output lines (page-by-page beats line-by-line). Optionally attach the page image on vision-capable models.
- **Same layout for local LLMs:** append-only messages so llama.cpp's KV-prefix cache reuses everything except the new line. For HY-MT1.5 use its terminology and context templates. For TranslateGemma, trim to fit 2K tokens (≈5 lines plus the top glossary terms).

### Gaps
- All latency figures for cloud backends are unmeasured. Before finalising tier defaults, the team should benchmark TTFT and full-line time for Haiku 5.5, Sonnet 5.5, Gemini Flash-Lite, GPT-5.4-nano, DeepSeek Flash and DeepL (`latency_optimized`) from EU, US and Asia.
- No up-to-date JA→EN VN benchmark ranks current models. Consider building an internal eval: ~300 VN lines with references, scored by xCOMET/MetricX plus LLM-judge pairwise ratings.
- Cost estimates depend on assumed reading speed (500 lines/h) and tokens per line. Verify with real sessions.
