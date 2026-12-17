# Themes

A theme colours everything iwannaread draws around the translated text: the settings sheet, and the overlay's chrome (toolbar, picker, handles, speaker names, and the tint of the backplate).

The translated text itself is always white with a dark outline, in every theme, so a theme never costs readability.

Pick one under **Settings → Appearance → Theme**, or run `iwannaread ctl setting theme sakura`. The choice is saved as `theme = "sakura"` in `config.toml`.

## Built-in themes

| Id | Name | Look | Header ornament |
|---|---|---|---|
| `midnight` | Midnight (default) | Cool blue on near-black glass; the overlay's original colours | – |
| `sakura` | Sakura | Cherry-blossom pink on white, with a deep plum backplate | petals |
| `yozora` | Yozora | Night sky: indigo and soft violet | stars |
| `matcha` | Matcha | Whisked green tea on cream | – |
| `momiji` | Momiji | Autumn maple: ember orange on dark bark | sparks |
| `umi` | Umi | Sea: teal and foam | waves |
| `fuji` | Fuji | Wisteria lavender on white | petals |
| `washi` | Washi | Warm paper with a brown ink accent | – |
| `sumi` | Sumi | Ink: black and white with a vermilion seal | – |
| `contrast` | High contrast | White on black, with a yellow accent | – |

Every built-in theme passes WCAG 2.2 AA, which a unit test checks (`builtin_themes_meet_wcag_aa` in `crates/ui/src/theme.rs`):
- text is at least 7:1 on the page and the cards;
- secondary text and the accent's text are at least 4.5:1;
- controls are at least 3:1 against the page;
- on the overlay, white text and speaker names are at least 7:1 on the backplate's tint.

The measured ratios are in [`docs/verification/phase1/themes/contrast.txt`](verification/phase1/themes/contrast.txt).

## Your own themes

Put a TOML file in `themes/` next to `config.toml` (on Linux, `~/.config/iwannaread/themes/`). The file name is the theme's id. A theme starts from a built-in theme and overrides whatever you list:

```toml
# ~/.config/iwannaread/themes/neko.toml
name = "Neko"          # shown under the swatch (default: the file name)
base = "sakura"        # the built-in theme to start from (default: midnight)
mark = "猫"            # the header badge: one character
dark = false           # dark or light base for anything not listed below
ornament = "petals"    # none, petals, stars, waves or sparks

[colors]               # #rgb, #rrggbb or #rrggbbaa
accent = "#d0306a"
speaker = "#ffc0d8"
```

| Colour | Used for |
|---|---|
| `background` | The settings page |
| `surface` | Cards on the page |
| `field` | Inputs, lists and the track of segmented controls |
| `text` | Text |
| `muted` | Hints and section titles |
| `border` | Hairlines around cards and fields |
| `accent` | Selected and active things: sliders, toggles, the chosen segment, the Arrange border and handles |
| `on_accent` | Text on the accent |
| `header_from`, `header_to` | The settings header's gradient |
| `plate` | The tint of the backplate behind translations (its opacity is a setting of its own) |
| `chrome` | The plates behind toolbars and the picker's hint |
| `chrome_button` | Toolbar buttons at rest |
| `speaker` | Speaker names before a line |

A file with an unknown key, colour or ornament is skipped, and the log says why. A file can't replace a built-in theme: rename it instead. Your themes are not contrast-checked, so check them yourself.
