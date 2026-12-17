# 0004: Local AI ships in Linux 1.0

2026-12-05 · Accepted

## Context

ROADMAP Phase 2 held "Local LLM tier via llama.cpp Vulkan with a first-run hardware benchmark (can slip to 1.x)". What stood on 2026-12-05:
- The app's "Local model" engine talks to a llama.cpp server the user starts and keeps running themselves (Settings: "advanced"). The real-card PC runs one, set up over SSH with `scripts/remote/local-model.sh`, since 2026-10-18.
- The October comparison ([`docs/phase2/translators.md`](../phase2/translators.md)) found Gemma 4 12B, run locally, translating better than Claude Haiku 5.5 (chrF2 66.2 against 63.0 on the 300-line set) and estimated it at about 0.3–0.4 s a line on a 12 GB NVIDIA card. It is Apache-2.0, 7.1 GB as Q4_K_M. Hy-MT2-7B (Apache-2.0, 4.6 GB) was the fastest and smallest, at chrF2 about 56.
- S3 had already chosen local as the low-latency path, because the cloud fails the 400 ms first-token target.

After the release QA, local AI was moved into Linux 1.0 instead of slipping to 1.x: run locally, a model translated better than the cloud one in the October comparison, and local is the low-latency path S3 chose.

## Decision

- **Linux 1.0 ships a local AI engine the app runs itself.** The user picks it in the setup or in Settings. The app checks the GPU, says how much it will download, downloads the model, starts and stops llama.cpp's server, and translates with it. No terminal, no service to install.
- The engine the user runs themselves stays, as the advanced choice, so the real-card PC's setup keeps working.
- The ROADMAP item no longer slips to 1.x: Linux 1.0 is not released without it.
- The design, the model per hardware tier and how each package carries llama.cpp are in the work's report (`docs/phase2/local-ai.md`, once written).
- **A PC with no usable graphics card runs the small model on the processor** (amended 2026-12-05). The December survey ([`docs/phase2/local-models-2026-12.md`](../phase2/local-models-2026-12.md) "CPU only") measured Hy-MT3 1.8B at under a second a line on four cores. Local AI runs it there rather than refusing. Without a card, Local AI offers only that model, and the speed check says so when lines are slow. Built and shown: [`docs/phase2/local-ai.md`](../phase2/local-ai.md) "Part 5".

## What it rules out

- Tagging Linux 1.0 before this engine passes its gates: the release QA matrix gains local AI rows.
- A model whose licence forbids redistribution or commercial use as a download the app offers (AGENTS.md "Conventions").
