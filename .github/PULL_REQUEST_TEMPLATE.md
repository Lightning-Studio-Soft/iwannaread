<!-- The title becomes the commit (the repo squash-merges), and this description its message.
     Write the title like the subjects in `git log`: "overlay: keep the bar above the sheet".
     Fill in each section in plain words, then delete these comments. -->

## Summary

<!-- One to three sentences: what this pull request does and why it matters to someone using
     iwannaread. Fixes #123, if there is an issue. -->

## Problem

<!-- What was wrong or missing. For a bug: what happened, what should have happened, and where
     (distro, desktop, Wayland or X11, package, engine). For a feature: what someone could not do. -->

## Fix

<!-- What changed and how it solves the problem: the idea, the main files, and any choice a reviewer
     should know about (what you considered and didn't do). -->

## Steps to reproduce

<!-- Numbered steps a reviewer can follow to see the problem before this change and see it gone
     after it. For a feature: steps to try it. Name the exact commands, the test game
     (tools/minigames) or harness (scripts/e2e) used. -->

1.
2.
3.

## How it was tested

<!-- The exact commands you ran and on which system. A fix comes with a test that fails without it;
     say which. CI is limited (see CONTRIBUTING.md), so say what you ran locally. -->

## Screenshots

<!-- REQUIRED for any change a person sees: the overlay, the settings, the setup, the picker, the tray,
     the phone view, a theme, the guide's pictures. Put a before and an after, same size and scale.
     Commit them under docs/verification/<phase>/<topic>/ and embed them with
     https://github.com/Lightning-Studio-Soft/iwannaread/blob/<commit>/<path>?raw=true
     or attach them here. Look at each picture first, and blur or crop anything personal.
     Not a visible change? Write "None: not visible". -->

| Before | After |
|---|---|
|  |  |

## Not checked

<!-- What you did not run or could not test (a desktop, a GPU, a package, a real capture card), and
     anything left for later. "Nothing" is a fine answer when it is true. -->

- [ ] Tests: a fix has a test that failed before it; `nix develop -c cargo test --workspace` passes
- [ ] The gates in AGENTS.md "Build and test": `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo deny check`
- [ ] Windows and macOS still build: `nix develop .#windows -c cargo check --workspace --all-targets --target x86_64-pc-windows-gnu` (gate new Linux-only code)
- [ ] The docs say what the code now does (the area's note in `agent-notes/`, the guide, the CHANGELOG)
- [ ] Screenshots above for anything a person sees, each one looked at
- [ ] No personal information in the diff, the commits or this text (names, emails, home folders, machine addresses), no chat or agent session links, and no API keys or tokens
