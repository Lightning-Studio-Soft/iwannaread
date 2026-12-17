# The three engines

The engine is the translator. Choose one in Settings, under Translation → Engine, or in
the setup. Open Settings from the tray icon, the Arrange toolbar or
`iwannaread ctl settings`.

| Engine | What it is | Needs | Cost |
|---|---|---|---|
| **Built in** (the default) | A small translation model that runs on your PC (OPUS-MT). Offline. Rough with lyrics and jokes. Japanese to English only. | Nothing beyond the first-run download | Free |
| **[Local AI](local-ai.md)** | An AI model that runs on your own PC, started and stopped by iwannaread. Private, no key. iwannaread recommends a model for your PC. | A graphics card for the better models; any PC for the small one. A download from 1.3 GB to 14.4 GB, and that much disk. | Free |
| **[Online AI](online-ai.md)** | A large language model through your own API key: **Anthropic** (Claude; Claude Haiku 5.5 unless you pick another model) or **OpenRouter** (any model it lists). It gets the recent lines for context, which helps with names and tone. | Your own key, saved in your system keyring, or `ANTHROPIC_API_KEY` / `OPENROUTER_API_KEY` in the environment | You pay the provider for what you use |

If an AI engine fails to answer a line, or answers too late, the built-in translator does
that line instead. The command line also has DeepL and any OpenAI-compatible server
(`iwannaread run --translator deepl|openai-compatible`).

## Which one?

- **Just want it to work, offline, on any PC:** Built in.
- **Better translations, nothing leaves your PC:** Local AI.
- **Better translations on a PC without a good graphics card, and you do not mind a
  provider seeing the text:** Online AI.

## Other languages

Online AI and Local AI can write Spanish, Portuguese, French, German and Russian (checked
live with Online AI). With another language chosen, Settings says the built-in translator
writes English only.
