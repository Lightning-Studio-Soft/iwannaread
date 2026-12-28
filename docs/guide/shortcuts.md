# Shortcuts

| Shortcut | Does |
|---|---|
| **Alt+Shift+A** | Arrange mode: move or resize the overlay |
| **Alt+Shift+S** | Select an area to translate |
| **Alt+Shift+R** | Read the text now |
| **Alt+Shift+P** | Hold to hide the translations |

On a Mac each is **Control+Shift** with the same letter.

The tray icon (on a Mac, the menu-bar item) and Settings have the same actions, and Quit.

## What your desktop does

- **KDE Plasma, GNOME and Hyprland** ask your permission before they bind the shortcuts. On
  a first start the shortcuts are bound after the setup ends.
- **X11 and Windows** bind them directly. A key another program holds is left unbound, and Settings
  says so.
- **COSMIC, sway and niri** have no shortcut service for apps. Bind these commands in your
  compositor's config instead:

  | Command | Does |
  |---|---|
  | `iwannaread ctl toggle` | move or resize the overlay |
  | `iwannaread ctl select` | select an area |
  | `iwannaread ctl read-now` | read the text now |
  | `iwannaread ctl peek on` | hide the translations |

  For the Flatpak, start each with
  `flatpak run --command=iwannaread com.lightningstudiosoft.iwannaread ctl …`.

## If it goes wrong

A shortcut does nothing: [Troubleshooting](troubleshooting.md#the-shortcuts-do-nothing-cosmic-sway-niri).
