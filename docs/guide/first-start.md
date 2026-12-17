# First start

From a fresh install to a game translating on your screen: the model download, a short
setup, and picking the game.

## 1. The models download

Start iwannaread from your applications menu, or run `iwannaread run`.

No package contains the models, so the first start downloads the text recognition
(PP-OCRv6) and the built-in translator (OPUS-MT, Japanese to English): about 134 MB from
Hugging Face. Every file's SHA-256 is checked against [`models.toml`](../../models.toml).

**What you'll see:** the progress, in the overlay. When it ends, the setup opens.

To download without starting the app: `iwannaread download-models`.

**If it stops or fails:** start iwannaread again. The download resumes where it stopped.
[More](troubleshooting.md#the-first-run-download-stops-or-fails).

## 2. The setup

The setup is a short run of questions in the settings sheet. Nothing is captured until it
ends. Every choice applies at once, and you can change all of them later in Settings.
**Skip setup** (or the sheet's close button) ends it from any step; `iwannaread ctl setup`
opens it again.

![The setup's engine step: Built in, Local AI and Online AI to choose from](../media/setup.png)

1. **Welcome.** Pick the language to translate into. The built-in translator writes
   English only; Online AI and Local AI also write Spanish, Portuguese, French, German
   and Russian.
2. **What are you reading?** A preset: **Visual novel**, **Game**, **Manga**,
   **Books & web** or **Learning**. Each sets how the translation shows, what is read and
   how often ([the presets](showing-translations.md#presets)).
3. **What are you playing on?** **A game on this PC**, or **A console** and its capture
   card ([Consoles](consoles.md)).
4. **Your desktop will ask** (a game on this PC only). It tells you what to expect: on
   KDE Plasma and GNOME your desktop opens its own "share a window" dialog; on X11 and on
   desktops that need no permission it says "Nothing to allow".
5. **Who translates?** Built in, Local AI or Online AI ([the engines](engines.md)).
6. **Names and terms.** An optional [glossary](glossaries.md).
7. **Read on your phone?** The [phone view](phone-view.md), off unless you turn it on.
8. **You are set.** Press **Start**.

A console skips step 4, so its setup has seven steps.

## 3. Pick the game

This is for a game on this PC. (For a console, the picture comes from the capture card
instead: [Consoles](consoles.md).) iwannaread reads only the window you pick.

1. **Allow the capture, if your desktop asks.** KDE Plasma and GNOME show their own
   window-sharing dialog: pick the game's window and confirm (Share or OK). On X11 and on
   desktops with their own capture feature there is no dialog.
2. **Click the game's window.** Where there is no dialog, the screen dims under "Click
   the game's window"; click it (right-click to skip).
3. **Check the box.** The picker opens with a box drawn on the part of the window your
   preset reads, tightened to the text it found. Drag another box if you like, or keep
   it with the bar's buttons.

**What you'll see:** translations as soon as the game shows text.

Later, **Alt+Shift+S** (or Select area in Arrange mode) picks another box
([Shortcuts](shortcuts.md)).

## Closing it

The overlay never takes the keyboard from a game, so Alt+F4 does not close it. Use the
close mark on a copy or mirror, the tray icon's Quit, or Quit in Settings or the Arrange
toolbar.

## If it goes wrong

- No translation appears: [Troubleshooting](troubleshooting.md).
- The overlay does not show at all on your desktop: the same page; `iwannaread probe`
  says which overlay backend and capture method your desktop gets and why.
