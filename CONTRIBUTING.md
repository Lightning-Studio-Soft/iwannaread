# Contributing to iwannaread

Bug reports, ideas and fixes are welcome. For anything bigger than a fix, open an issue first, so nobody builds
something that can't be merged. A security problem is [reported privately](SECURITY.md). Everyone here follows
[How we treat each other](#how-we-treat-each-other).

New here? Read the [README](README.md) and the [guide](docs/guide/README.md) first. For depth,
[AGENTS.md](AGENTS.md) describes how the repository works (it is written for coding agents; people can read it
too) and `agent-notes/` has one note per area. This page links to their sections instead of copying them.

## Report a bug

Open an issue with:

- what happened and what you expected, in plain words;
- your distribution, desktop (KDE Plasma, GNOME, COSMIC, sway, Hyprland, niri or other), Wayland or X11, how you
  installed iwannaread and its version (`iwannaread --version`);
- the output of **`iwannaread probe`**: it says which overlay and capture method your desktop gets, and why (with
  the Flatpak: `flatpak run --command=iwannaread com.lightningstudiosoft.iwannaread probe`);
- the translator (Built in, Local AI, Online AI), the Local AI model and your graphics card, and for a console
  the make and model of the capture card and splitter;
- the log: start it from a terminal (`iwannaread run`), repeat the problem and paste what it printed.
  `iwannaread run --log run.jsonl --overlay-log overlay.jsonl` saves two event logs you can attach.

Leave out API keys and Hugging Face tokens, and check screenshots for anything private. A picture of just the game
and the translation is enough. To suggest a feature, say what you are trying to do and for which game or kind of
text; the [ROADMAP](ROADMAP.md) lists what is planned and what is out of scope.

## Build it

The supported way to build is the Nix flake: the right Rust toolchain, ONNX Runtime and fonts, on any Linux.
Install [Nix](https://nixos.org/download) with flakes, then:

```sh
git clone https://github.com/Lightning-Studio-Soft/iwannaread && cd iwannaread
nix develop -c cargo build --workspace      # the first build of the iced forks takes minutes
```

New files must be `git add`-ed before the flake sees them. Other shells and the toolchain are in
`agent-notes/dev-env.md`; the layout is `AGENTS.md` "Repository layout".

## Test it

A pull request must pass these (CI runs them on every push; `AGENTS.md` "Build and test"):

```sh
nix develop -c cargo fmt --all -- --check && nix develop -c cargo clippy --workspace --all-targets -- -D warnings
nix develop -c cargo test --workspace
nix develop -c cargo deny check
nix develop .#windows -c cargo check --workspace --all-targets --target x86_64-pc-windows-gnu
```

The last line keeps Windows and macOS building: gate new Linux-only code. If you touch `models.toml`, also run
`nix develop -c cargo run -p iwr-models -- check-licences`; for a new dependency, model or font,
`nix develop -c scripts/notices.sh --check`. Every test, end-to-end and packaging command is in
`agent-notes/testing.md` "Commands".

**Test without touching your own desktop.** The app draws over other windows, so the repository has a harness that
runs a compositor of its own, with a private session bus:

```sh
nix develop -c scripts/nested/session.sh start sway 120 .cache/sessions/sway   # a display number nobody uses
source .cache/sessions/sway/env      # in the shell that runs the app, or it reaches your real desktop
nix develop -c scripts/nested/session.sh stop .cache/sessions/sway
```

Never test with `ICED_BACKEND=tiny-skia` (it paints the game black). More: `agent-notes/testing.md` "Test harness".
For a console without one, `iwr-hdmi-sim` plays a fake capture card (`agent-notes/capture.md`).

**Prove a visual change.** If a change alters what is drawn or how the overlay behaves, "it compiles" is not
enough: run it in the harness, take screenshots (`scripts/nested/shot.sh`) and **look at every one**: a blank or
black picture is a failure to report, not a pass. Prefer a check a script can repeat (a pixel probe, an event
counter) with a screenshot beside it. Commit the evidence under `docs/verification/<phase>/<topic>/` as
`NN-short-description.png`, shrunk with `oxipng` (never the golden images in `tests/golden/`). The rule is
`AGENTS.md` "Correctness bar" and `agent-notes/testing.md` "Evidence". Docs, typos and pure logic fixes need none.

## Code style

- Rust, edition 2024; `rustfmt` and `clippy -D warnings` clean.
- No `unwrap()` or `expect()` on a path that can fail at run time in a library crate.
- Platform code lives behind traits (`CaptureSource`, `OcrEngine`, `Translator`, `HotkeyProvider`, the surface
  API); open overlay surfaces through `iwr_surface`.
- API keys come from the environment or the keyring and are never written to files.
- What you learn goes in the area's note under `agent-notes/`, with a title that stays the same.

## Licence and sign-off

iwannaread is **GPL-3.0-or-later** ([LICENSE](LICENSE), [ADR 0003](docs/decisions/0003-app-licence-gpl-3.0-or-later.md)),
and a contribution comes in under the same licence. Sign off each commit to say you may contribute it that way:
`git commit -s` adds the `Signed-off-by:` line.

- Dependencies must be GPL-3.0 compatible (`cargo deny check`, `deny.toml`). Models and fonts must allow
  redistribution and commercial use, with the licence recorded where they are used (`models.toml`).
- Code ported from another project keeps its original notice and says where it came from.
- Do not contribute code you cannot license this way, such as an employer's.

## The iced forks

The overlay is built on forks of `iced` and `iced_layershell` that this repository does not maintain. **Do not push
to them.** A change that belongs in a fork goes in `patches/` as a patch file, and, when the build needs it now, as
a patched copy under `third_party/`, each with a note on what it fixes. Look at the existing entries for the shape.

## Sending a pull request

- **Branch from `main`**, one change per pull request.
- **It is squash-merged:** the title becomes the commit's subject and the description its message, so write the
  title like the subjects in `git log`: what changed and why it matters, in plain words.
- **Fill in the [template](.github/PULL_REQUEST_TEMPLATE.md)'s sections**, short and in plain words:
  **Summary** (what it does and why it matters), **Problem** (what was wrong or missing; for a bug, what
  happened and what should have), **Fix** (what changed and how it solves it), **Steps to reproduce** (numbered
  steps to see the problem before and gone after, or to try a feature), **How it was tested** (the exact
  commands), **Screenshots**, and **Not checked**. A claim without evidence is treated as not done.
- **A change to anything a person sees** (the overlay, Settings, the setup, the phone view, pictures in the docs)
  includes **before and after screenshots in the description.** Commit them under
  `docs/verification/<phase>/<topic>/` and embed them with
  `https://github.com/Lightning-Studio-Soft/iwannaread/blob/<commit>/<path>?raw=true`, or drag them into the pull
  request on GitHub.
- **Sign off** every commit (`git commit -s`).
- AI-written code is fine. You answer for it, so read it and run it first. Do not put a link to a chat or agent
  session in a commit or a pull request.
- Tick a `ROADMAP.md` item only when your change includes its evidence.

## How we treat each other

Be kind and patient: people here range from players reporting their first bug to long-time developers, and many
write in a second language. Stay on the topic of iwannaread, criticise code and ideas rather than people, and keep
harassment, insults and personal attacks out. The maintainer may edit, lock or remove comments, issues and pull
requests that break this, and block people who keep doing it.
