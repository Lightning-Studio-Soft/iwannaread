# Showing translations

How the translation appears over (or beside) the game, how to move it, and the presets
that choose for you. Open Settings from the tray icon, the Arrange toolbar or
`iwannaread ctl settings`.

## Three display modes

| Mode | What you see |
|---|---|
| **Subtitle bar** | A bar with the translation, which you place anywhere |
| **In place** | Every block of text in the picked area is translated right over the original |
| **Translated copy** | A copy of the picked area, translated, in a panel (on another monitor if you have one) |

In place needs a game window that iwannaread can capture without seeing its own overlay.
On a console, "in place" becomes the translated mirror ([Consoles](consoles.md)).

The presets choose a mode for you; change it any time in Settings.

![The translation bar above a visual novel's dialogue box](../../packaging/screenshots/01-novel-bar.png)

*The bar under a line of dialogue.*

![A translation drawn in place, over the original text](../../packaging/screenshots/02-novel-inplace.png)

*A line translated in place, over the original.*

The pictures show the project's own test games (`tools/minigames`), not commercial ones.

## Presets

| Preset | Display | Reads | Notes |
|---|---|---|---|
| Visual novel | Subtitle bar | The text box (the bottom of the window) | Reading on Enter or a click is suggested on X11 |
| Game | In place | The whole window | |
| Manga | In place | The whole window | Waits longer for a page to settle, and tells the AI it is a manga page |
| Books & web | Translated copy | The whole window | Waits longer, and tells the AI it is prose |
| Learning | Subtitle bar | The text box | Shows the Japanese line under each translation |

Furigana are dropped before reading, and vertical text is read, in every preset. Through a
capture card, the display is the mirror for every preset.

## Reading mode and Arrange mode

- **Reading mode** (the normal state): every click passes through the overlay to the game,
  and the keyboard is never taken.
- **Arrange mode** lets you move and resize the bar, copy or area. Enter it with
  **Alt+Shift+A**, the tray icon, or Settings.

![Arrange mode: the translation bar with its toolbar, being moved over the game](../media/arrange.png)

In Arrange mode:

- Drag the bar by its grip to move it, and its corner handles to resize it. It snaps into
  place as you drag.
- The toolbar has **Select area**, **Position** (a 3 by 3 grid to snap the bar to a
  corner, edge or the centre), **Over source** (put the translation over the original
  text), **A−** and **A+** (smaller and larger text), **Settings**, **Quit** and **Done**.
- Press **Done** to go back to Reading. Arrange also ends by itself after about 6 seconds
  without input.

Each game keeps its own display, placement, area and style, and gets them back when it
returns.

## When the text is read

Under **Read the text** in Settings: on every change (the default), right after Enter,
Space or a click in the game (X11 sessions), or only on the **read now** shortcut.

## Themes and looks

Themes, a blurred or solid backdrop and an opacity setting are in Settings. The
translation's colours are picked so they stay readable (4.5:1 contrast) against the game
behind them. Your own themes: [themes.md](../themes.md).

## If it goes wrong

- The bar is in the wrong place: **Alt+Shift+A**, then drag it, or use **Position**.
- Translations are hard to read: try another theme or a solid backdrop, or **A+**.
- A copy or mirror will not go away: use its close mark, or the tray icon's Quit.
- More: [Troubleshooting](troubleshooting.md).
