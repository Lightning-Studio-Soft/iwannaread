# Changelog

Each release lists what it contains, checked against the ticked items of
[ROADMAP.md](ROADMAP.md) and their evidence. The date is set when the release
is tagged (`scripts/packaging/release-date.sh`, docs/phase2/packaging.md
"Release steps").

## 0.2.0 (2026-12-29)

The first release for Windows 11, signed by Lightning Studio LLC. The Linux packages get
the fixes below too. macOS works in tests and has no download yet.

### Reading and translating

- On Windows, iwannaread reads a game window or a whole monitor: the
  window's own picture without its title bar, following it when it moves,
  resizes, is minimised or goes to a monitor with a different scale. The
  overlay is left out of what it reads. A monitor set to HDR is read too.
- On Windows, `iwannaread run` now works as on Linux: it reads the game,
  translates with the built-in translator or Local AI, and shows the result
  in the overlay, with shortcuts, the tray icon, Settings, the setup, the area
  picker, the phone view and `iwannaread ctl`. The first start downloads the
  models, and Local AI downloads its server the first time it is used, with
  its progress in Settings. Enter or a click in the game reads the next line,
  and the key still reaches the game.
- On macOS, `iwannaread run` works the same way: it reads the game through
  ScreenCaptureKit, translates with the built-in translator or Local AI, and
  shows the overlay, with shortcuts (Control+Shift), the menu-bar icon,
  Settings, the setup, the area picker, the phone view and `iwannaread ctl`.
  Without Screen Recording, Settings opens with a sentence that says where
  to allow it, also when it was started from Finder.
- A minimised game on Windows and macOS gets a sentence saying so; the area
  stays set up over the game and comes back with its window.
- Two small fixes in what the app accepts: a control command whose block
  holds a number too large to use is refused, and a speaker label in
  brackets is dropped the same way whether the answer is read whole or as it
  streams.

### Overlay

- The overlay works on Windows: over a game, including a full-screen one,
  with clicks going through, Arrange mode to move it, and Settings taking the
  keyboard only when you click it. It follows a game to a monitor with a
  different scale, and stays out of screen captures.
- `--output` opens the overlay on the monitor you name even when the system is
  slow to list its monitors. Before, it could move to another one for a few
  seconds.

### Settings and first run

- The Hugging Face sign-in reads the browser's answer whole even when it
  arrives in several pieces. Before, it could take the answer for an empty
  request, ignore it, and wait until the sign-in timed out.
- If you quit in the middle of the first setup, the next start opens the setup
  again. Before, it was skipped for good and left you with half-chosen
  settings. A finished setup never reopens.
- When Windows or X11 refuses one shortcut (a key the keyboard does not have,
  or one the system keeps), only that shortcut is left unbound, with a
  sentence in Settings saying why, and the others keep working. Before, one
  odd shortcut turned them all off.
- The setup shows the right permission page on every system. Before, a setup
  opened again showed the Linux desktop's sharing page and skipped the click
  on the game's window, and on Windows even the first setup did.

### Platforms and packages

- Windows: a setup program that installs for one user without administrator
  rights (Start menu entry, removal under Settings, Apps, optional desktop
  shortcut and `iwannaread` on the PATH), and a portable .zip. Both are signed
  by Lightning Studio LLC. Microsoft's Visual C++ runtime is not in them:
  setup checks for it and offers Microsoft's installer.
- Windows: typing `iwannaread` in a command prompt or PowerShell waits for
  the app and gives its exit code, and starting it from the Start menu opens
  no console window.
- macOS: `iwannaread.app` in a DMG for Apple-silicon Macs with macOS 14 or
  later: drag it to Applications, and move it to the Bin to remove it. It is
  ad-hoc signed, not notarised, so the first start has to be allowed in
  System Settings, Privacy & Security (Open Anyway). It is not published yet.
- Linux: a malformed message on the desktop bus can no longer cut the app off
  from it (its shortcuts, tray icon and screen sharing use it): `zbus` 5.19.1,
  RUSTSEC-2026-0724.
- Building from source works again: the forks of iced it needs have a new
  address. The source of 0.1.0 still names the old one and no longer builds.

### Known limits

- Windows: SmartScreen can still warn about the download until enough people
  have run it.
- Windows: tested on one Windows 11 PC. Not checked: Windows 10, ARM PCs,
  HDR games, exclusive full-screen games. Capture cards and the OCR on the
  graphics card are Linux only for now, and the app does not restart itself
  when the desktop is lost.
- macOS: tested on one Apple-silicon Mac with macOS 26.6 and one screen. Not
  checked: macOS 14 and 15, Intel Macs (no build), a second screen. Capture
  cards and the OCR on the graphics card are Linux only for now.

## 0.1.0 (2026-12-18)

The first public release, for Linux. Licensed GPL-3.0-or-later
([ADR 0003](docs/decisions/0003-app-licence-gpl-3.0-or-later.md)).

### Reading and translating

- `iwannaread run`: capture, change detection, OCR and translation in one
  process, with the translation in the overlay.
- Capture of a game window or an output: ext-image-copy-capture or the
  ScreenCast portal on Wayland, XComposite and XShm on X11. Window capture
  never sees the overlay, and a guard keeps OCR from reading the overlay's own
  text.
- OCR on ONNX Runtime with PP-OCRv6 (Japanese, with a furigana filter).
- Translators: the built-in OPUS-MT (offline, Japanese to English), Anthropic
  and OpenRouter with your own key, Local AI, and on the command line DeepL
  and OpenAI-compatible servers. The AI engines get the
  scene as context (recent lines, glossary terms, a running summary) with
  prompt caching, and fall back to OPUS-MT when they fail or start too late.
- Local AI: a model that runs on your own PC, started and stopped by the app
  through llama.cpp's server, which every package carries (b13007; the AUR
  package uses Arch's). Settings recommends a model for the PC's graphics
  memory (Hy-MT3 1.8B, Gemma 4 E4B, 12B or 26B, all Apache-2.0), downloads it
  from Hugging Face with its SHA-256 checked, and checks the speed. Without a
  graphics card it runs Hy-MT3 1.8B on the processor. It can also use Ollama
  or a server you run, search Hugging Face, or use a model file already on the
  PC ([ADR 0004](docs/decisions/0004-local-ai-ships-in-1.0.md)).
- The AI engines translate into Spanish, Portuguese, French, German or
  Russian as well as English.
- A translation memory, so a line seen before is shown at once.
- Game glossaries: names and terms with fixed translations, built in or in
  your own TOML files.
- Text hooked from Windows games under Wine or Proton (Textractor's
  WebSocket, LunaTranslator's text API) instead of OCR.
- Reading on Enter or a click instead of on every change (X11), or on a
  shortcut.

### Overlay

- A subtitle bar; translations in place over a picked area; or a translated
  copy of the area in a movable panel, on another monitor if there is one.
- Reading mode (clicks go through to the game, the keyboard is never taken)
  and Arrange mode (move, resize, snap, a position grid, nudges), with anchors
  that stay, follow the game window or cover the source text.
- Blurred or solid backdrops, an opacity setting, themes checked for WCAG AA,
  and translation colours picked for 4.5:1 contrast against the game.
- Per-game profiles: display, placement, area and style, restored when the
  game comes back.
- Several monitors, and a compositor restart survived.

### Settings and first run

- A settings sheet (a layer-shell sheet over fullscreen games) and a first-run
  setup: language, preset, a PC game or a console, the engine, a glossary and
  the phone view.
- Presets: Visual novel, Game, Manga, Books & web, Learning.
- API keys kept in the system keyring (Secret Service).
- Global shortcuts through the GlobalShortcuts portal, `XGrabKey` on X11, and
  a tray icon.
- An About section with the licence notice; `iwannaread --version`,
  `--licence` and `--credits`.

### Consoles and phones

- Consoles through a USB capture card (V4L2: YUYV, NV12, MJPEG), shown as a
  translated mirror; the area picker works on the captured picture.
- The phone view: the translations live on a phone or tablet on your network,
  behind a random token in the link. Off by default.

### Platforms and packages

- Wayland compositors with layer-shell (KDE Plasma, COSMIC, sway and other
  wlroots compositors, Hyprland, niri), X11 sessions, and GNOME through
  XWayland.
- Packages: a Flatpak (built from source; the overlay shows on KDE Plasma
  inside the sandbox), a `.deb` and an AppImage (built on Ubuntu 22.04,
  glibc 2.35 or newer), an AUR PKGBUILD, and a Nix flake with a NixOS module.
- The OCR and translation models (134 MB) download on first use, from Hugging
  Face at pinned revisions, with every file's SHA-256 checked. No package
  contains them.
- THIRD-PARTY-NOTICES with every third-party licence, in every package.

### Known limits

- Windows and macOS are not supported yet.
- The Flatpak shows the overlay only on KDE Plasma unless you give it the
  compositor's socket (docs/guide/troubleshooting.md).
- Frosted fills behind in-place translations are not done (KWin 6.7 offers no
  blur the overlay can bind); in-place blocks use the app's own blur.
