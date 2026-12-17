# 0003: The app is licensed GPL-3.0-or-later

2026-12-04 · Accepted

## Context

The app licence was an open decision (ROADMAP "Open decisions": "permissive, or GPL-3.0, which would let us reuse code from LunaTranslator, owocr and Yomitan"). Packaging was waiting on it: the Flathub metainfo, the `.deb` copyright file and the AUR PKGBUILD held a placeholder, and nothing in `Cargo.toml` or a `LICENSE` file named one.

What stood on 2026-12-04:
- Most of this tool's ecosystem is GPL-3.0: LunaTranslator, owocr, mokuro, meikipop, Yomitan, Textractor (`research_notes/Real time screen translator design/prior_art.md`). Until now their behaviour was studied and re-implemented, never copied.
- Every dependency is permissive or MPL-2.0 (`deny.toml`); the default models are Apache-2.0 (`models.toml`); the bundled and loaded fonts are OFL-1.1. All of these may be combined into a GPL-3.0 work. Apache-2.0 is not compatible with GPL-2.0, which is why it is version 3.
- meikiocr's weights are LGPL-3.0-only and were waiting on this decision before bundling.
- Lightning Studio LLC owns all of the code. The studio's other open project, Camstead, is MPL-2.0 for its app and hub (its ADR 0105).

The options were GPL-3.0-or-later (reuse the ecosystem's code; no closed derivative), MPL-2.0 (file-level copyleft, as Camstead), or permissive (MIT/Apache-2.0). GPL-3.0-or-later was chosen, so that code from the ecosystem's GPL-3.0 projects can be reused.

## Decision

- iwannaread is licensed **GPL-3.0-or-later**. Copyright 2026 Lightning Studio LLC. The licence text is `LICENSE`; `Cargo.toml` says `license = "GPL-3.0-or-later"` for every workspace crate, and for the separate workspace `tools/mt-eval`. `tools/synth-ocr`, a test-data generator outside the app, keeps the Apache-2.0 it has had since Phase 0.
- The packages say so: `<project_license>` in the AppStream metainfo, `packaging/deb/copyright`, and the PKGBUILD's `license`. ONNX Runtime keeps its own MIT notice beside it.
- Code from GPL-3.0 projects (LunaTranslator, owocr, mokuro, Yomitan and the rest) may now be ported. A ported file keeps its original copyright and licence notice, says where it came from, and stays under that project's terms: a file from a GPL-3.0-only project is GPL-3.0-only, which makes the combined program effectively GPL-3.0-only while it is in.
- Dependencies must stay GPL-3.0-compatible: the permissive licences, MPL-2.0, LGPL and GPL-3.0 (`deny.toml`). GPL-2.0-only, AGPL and non-commercial licences are refused.
- meikiocr's LGPL-3.0 weights are compatible with the app's licence. Whether to bundle or download them is still a product decision (`models.toml`), not a licence one.
- No contributor licence agreement for now. Outside contributions come in under GPL-3.0-or-later (sign-off), as Camstead does.

## What it rules out

- **The Mac App Store.** Its terms are widely held to conflict with the GPL. A macOS build ships from the studio's own site or another channel, which a screen-capturing overlay likely needs anyway.
- **A closed-source edition** of anything containing ported GPL code or outside contributions. Charging for the app, or for a hosted translation relay, is still allowed.
- **Relicensing later** of code the LLC does not own alone (ported files, contributions without an agreement). The LLC's own code can still be offered under other terms.
- Publishing is a separate decision: making the repository public, tagging `v0.1.0`, the Flathub submission, the AUR upload and a GitHub release each need the maintainer's yes.
