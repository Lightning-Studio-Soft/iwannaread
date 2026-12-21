![iwannaread](packaging/icons/com.lightningstudiosoft.iwannaread.svg)

# iwannaread

**Play a game in Japanese and read it in English, live: on your PC, or from a console through a capture card.**

[![GPL-3.0-or-later licence](https://img.shields.io/badge/licence-GPL--3.0--or--later-blue)](LICENSE)
![Linux](https://img.shields.io/badge/platform-Linux-555)
![Written in Rust](https://img.shields.io/badge/written%20in-Rust-dea584)

[Get it](#get-it) · [Quick start](#quick-start) · [Guide](docs/guide/README.md) ·
[Consoles](docs/guide/consoles.md) · [Local AI](docs/guide/local-ai.md) ·
[Contributing](CONTRIBUTING.md)

[![iwannaread translating the project's own test games as their lines appear](docs/media/iwannaread-loop.webp)](docs/media/iwannaread-film.mp4)

*iwannaread translating the project's own test games, live. [Watch the film](docs/media/iwannaread-film.mp4) (1 min 13 s, sped up and cut; with sound).*

iwannaread watches a game's window (or a console's picture, through a USB capture card),
reads the text when it changes, translates it, and shows the translation in a small bar over
the game, right over the original text, or in a translated copy of the picture. It works with
any visual novel, game, manga reader or e-book, and it never takes the keyboard or the mouse
from the game.

## Why iwannaread

- **Local AI that is private and good.** An AI model runs on your own PC, started by
  iwannaread, with no key and no account. On the project's 300-line test set, Gemma 4 12B
  scored chrF2 66.0 against Claude Haiku 5.5's 64.2 (a replay of recorded answers, 2026-12-02), at a
  median 1.2 s a line on a shared test machine. With no graphics card, a small model runs on the
  processor: 0.8 s a line on four cores of a fast desktop processor, and from under a second to a few
  seconds on a slower or busy one. The references were written by an AI and no person has reviewed them, so read it as a
  comparison ([the measurements](docs/phase2/local-models-2026-12.md#answer)).
- **Any game, because it reads pixels.** It needs no hook, patch or game file: it reads what
  is on screen with a text recogniser (PP-OCRv6), so a visual novel, a rhythm game, a menu
  or a manga page are all the same to it. Tested on the project's own mini games
  ([the games](docs/phase2/minigames.md)).
- **It never takes the keyboard or the mouse.** Every click passes through the overlay to
  the game, and the keyboard is never taken: in the tests, every typed key and click reached
  the game and none reached the overlay ([the checks](docs/phase1/pipeline.md)).
- **Consoles, through a capture card.** A Nintendo Switch or another HDMI console goes
  through a USB capture card, the TV keeps the live picture, and the translated mirror shows
  on your PC. With a simulated card a line was translated on screen about 0.3 s after it
  appeared; one real Switch and one cheap card have been tried ([the guide](docs/guide/consoles.md)).
- **An offline engine is built in.** The default translator (OPUS-MT, Japanese to English)
  runs on your PC after a first download of about 134 MB, and nothing leaves it.
- **Private by default.** Text recognition always runs on your computer, pictures of your
  screen never leave it, and there is no account, analytics or telemetry
  ([privacy](docs/guide/privacy.md)).

## Get it

**Version 0.1.0 is out** (2026-12-18): download the Flatpak bundle, the `.deb` or the AppImage
from the [release page](https://github.com/Lightning-Studio-Soft/iwannaread/releases/latest),
with a `SHA256SUMS` file to check them. It is not on Flathub or the AUR yet. The commands for
each package (Flatpak, `.deb`, AppImage, AUR, Nix, from source) are in the guide:
[Install](docs/guide/install.md).

## Quick start

1. **Install** a package for your desktop: [Install](docs/guide/install.md).
2. **Start** iwannaread from your applications menu, or run `iwannaread run`. The first start
   downloads the text recogniser and the built-in translator, about 134 MB.
3. **Answer the short setup:** the language, a preset (visual novel, game, manga, books,
   learning), a game on this PC or [a console](docs/guide/consoles.md) with its capture card,
   and a translator ([the three engines](docs/guide/engines.md)).
4. **Pick the game's window** when your desktop asks (nothing to allow on X11 and some desktops).
5. **Play.** Translations appear as soon as the game shows text. **Alt+Shift+A** moves the
   overlay (Control+Shift+A on a Mac); [the other shortcuts](docs/guide/shortcuts.md).

More: [First start](docs/guide/first-start.md).

## Platforms

| | Status |
|---|---|
| Linux, KDE Plasma, COSMIC, sway and other wlroots desktops, Hyprland, niri | Works |
| Linux, X11 sessions | Works |
| Linux, GNOME | Works through XWayland (GNOME has no way to draw a layer over other windows, so the overlay is an X11 window) |
| Windows 11 | Works in tests, not released yet. `iwannaread run` works end to end on a Windows 11 PC: it captures a game window, reads and translates the text (built-in translator or Local AI), and draws the overlay over the game, with shortcuts, the tray icon, setup and Settings (92 of 92 checks, [report](docs/phase3/app-windows.md)). A setup program and a portable .zip are built and tested by a workflow on GitHub's Windows runner and under Wine, not on a PC someone uses; they are not signed, and no release has them yet ([report](docs/phase3/windows-package.md)) |
| macOS | Works in tests, not released yet. `iwannaread run` works end to end on an Apple-silicon Mac with macOS 26.6: it captures a game window, reads and translates the text (built-in translator or Local AI), and draws the overlay over the game, with shortcuts, the menu-bar icon, setup and Settings (94 of 94 checks, [report](docs/phase4/app-macos.md)). A DMG with the app is built and tested by a workflow on GitHub's Mac runners and on a Mac; it is ad-hoc signed, not notarised, and no release has it yet ([report](docs/phase4/mac-package.md)) |

The Windows runs were on one Windows 11 PC (two monitors at different scales, an NVIDIA
graphics card). Not checked yet: Windows 10, ARM PCs, HDR games, capture cards (Linux only
for now) and the usual game engines beyond a test game. The Mac runs were on one Apple-silicon
Mac with macOS 26.6 and one screen. Not checked yet: macOS 14 and 15, Intel Macs, a second
screen. Capture cards and text recognition on the graphics card are Linux only for now.

The Flatpak shows the overlay on KDE Plasma only, unless you
[change one setting](docs/guide/troubleshooting.md#the-flatpak-shows-nothing-on-cosmic-sway-hyprland-or-niri)
on COSMIC, sway, Hyprland or niri. On GNOME and X11 sessions use the `.deb`, the AppImage,
the AUR or the Nix package instead. All packages are x86_64 only. It is built and tested for
Japanese text: the built-in translator writes English, and the AI engines can also write
Spanish, Portuguese, French, German or Russian.

## Documentation

- **Start here:** [the guide](docs/guide/README.md) · [install](docs/guide/install.md) ·
  [first start](docs/guide/first-start.md) · [consoles and capture cards](docs/guide/consoles.md)
- **Translating:** [the three engines](docs/guide/engines.md) · [Local AI](docs/guide/local-ai.md) ·
  [Online AI](docs/guide/online-ai.md) · [glossaries](docs/guide/glossaries.md)
- **Showing it:** [display modes, Arrange and themes](docs/guide/showing-translations.md) ·
  [phone view](docs/guide/phone-view.md) · [shortcuts](docs/guide/shortcuts.md)
- **When you need it:** [troubleshooting](docs/guide/troubleshooting.md) ·
  [privacy](docs/guide/privacy.md) · [uninstall](docs/guide/uninstall.md)
- **About the project:** [changelog](CHANGELOG.md) · [roadmap](ROADMAP.md) ·
  [design reports, test evidence and the surface API](docs/)

## Contributing

Bug reports, ideas and code are welcome: [CONTRIBUTING.md](CONTRIBUTING.md). A security
problem is [reported privately](SECURITY.md).

## Licence

Copyright © 2026 Lightning Studio LLC.

iwannaread is free software: you can redistribute it and/or modify it under the terms of the
GNU General Public License as published by the Free Software Foundation, either version 3 of
the License, or (at your option) any later version. It is distributed in the hope that it
will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of
MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See [LICENSE](LICENSE) for the full text.

The third-party software, models and fonts it uses keep their own licences:
[THIRD-PARTY-NOTICES](THIRD-PARTY-NOTICES), also printed by `iwannaread --credits` and
installed by every package. `iwannaread --licence` prints the licence notice and text. The
licence decision is [ADR 0003](docs/decisions/0003-app-licence-gpl-3.0-or-later.md).
