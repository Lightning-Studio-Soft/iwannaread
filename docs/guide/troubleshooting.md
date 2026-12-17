# Troubleshooting

Find your problem below. Capture-card problems are on their own page:
[Consoles, troubleshooting](consoles.md#troubleshooting).

Still stuck? [Open an issue](../../CONTRIBUTING.md#report-a-bug) with the output of
`iwannaread probe`. It says which overlay backend and capture method your desktop gets, and why.

### The Flatpak shows nothing on COSMIC, sway, Hyprland or niri

The sandbox hides the compositor's overlay feature from the app, so the app exits with a
message. To give it the compositor's own socket (this bypasses the sandbox's Wayland
filtering, so it is your choice to make):

```sh
flatpak override --user --nosocket=wayland --filesystem=xdg-run/wayland-1 \
  --env=IWR_WAYLAND_DISPLAY=wayland-1 com.lightningstudiosoft.iwannaread
```

`wayland-1` is the usual socket name; `echo $WAYLAND_DISPLAY` shows yours. Or use the
`.deb`, AppImage, AUR or Nix package.

### The Flatpak does nothing on GNOME or on an X11 desktop

The Flatpak cannot draw the overlay there: it exits with a message (status 3). Use the
`.deb`, the AppImage, the AUR or the Nix package. On GNOME the game is picked in GNOME's own
Share dialog.

### The shortcuts do nothing (COSMIC, sway, niri)

These desktops have no shortcut service for apps. Bind the commands in your compositor's
own config: [Shortcuts](shortcuts.md#what-your-desktop-does). On KDE Plasma, GNOME and
Hyprland a dialog asks before the shortcuts are bound; on X11 a key another program holds
stays unbound, and Settings says so. The tray icon has the same actions.

### Local AI says there is no graphics card, or lines are slow

With no usable graphics card, Local AI runs the small model (Hy-MT3 1.8B) on the processor
and offers nothing bigger. A virtual machine's software graphics do not count as a card. If
lines come late, open Settings → Local AI and press **Check the speed**; Built in or
[Online AI](online-ai.md) may be better on that PC. If Local AI stops, the built-in
translator keeps translating, and a **Try again** button appears when trying again can help.

### The first-run download stops or fails

Start iwannaread again: the download resumes where it stopped. When Hugging Face asks you to
wait, iwannaread waits and says so in the overlay; if the wait is long, it stops and says to
start again in a few minutes.

### The AppImage will not start

It needs FUSE 3 (or run it with `APPIMAGE_EXTRACT_AND_RUN=1`), glibc 2.35 or newer, and
PipeWire's library (`libpipewire-0.3.so.0`).

### The phone cannot open the phone view

The phone must be on the same Wi-Fi, and your PC's firewall must allow TCP port 47615 (on
NixOS, `programs.iwannaread.phoneView.openFirewall = true`). A new link, with a new token, is
made every time iwannaread starts: scan the QR code again. [Phone view](phone-view.md).

### The overlay does not show over a game, or paints it black

Run `iwannaread probe` and read which overlay backend your desktop gets. Include its output
in an issue.
