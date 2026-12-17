# Consoles and capture cards

Play a Nintendo Switch (or another HDMI console) on your TV as usual, and read the
translation on your PC. The console's picture goes through a small USB box, a **capture
card**, to the PC. iwannaread reads the card, and shows the console's picture as a
translated **mirror** in a panel on your PC. Your TV keeps the live picture, and nothing on
the console changes.

This page is written for someone who has never used a capture card. It says what to buy,
how to plug it in, and what to do when the picture is black.

**On this page:** [What you need](#what-you-need) · [What to buy](#what-to-buy) ·
[Connect it](#connect-it) · [HDCP](#hdcp-when-the-picture-is-black-on-purpose) ·
[On Linux](#on-linux) · [In iwannaread](#in-iwannaread) · [Speed and picture quality](#speed-and-picture-quality) ·
[Troubleshooting](#troubleshooting) · [What was tested](#what-was-tested)

## What you need

- **A console that sends its picture over HDMI.** A Switch must be **docked**: only the dock
  has an HDMI port. A Switch Lite has no video output, and handheld play cannot be
  captured. Other HDMI consoles (PlayStation, Xbox and so on) work the same way
  ([HDCP](#hdcp-when-the-picture-is-black-on-purpose) is the one thing to check).
- **A USB capture card** that works on Linux without a driver.
- **A way to keep the TV's picture:** an HDMI splitter, or a capture card with an HDMI
  "pass-through" (out) port.
- **HDMI cables** (two or three) and a free USB port on the PC.
- **iwannaread** on a Linux PC ([Install](install.md)).

You do not need to open the console, change its software or sign in anywhere.

## What to buy

### The capture card

Look for a **UVC** ("USB Video Class") card. UVC cards show up on Linux as a video device
through the kernel's own `uvcvideo` driver, the same one webcams use, so there is nothing to
install. A card that needs the maker's driver is not UVC and iwannaread cannot use it.

| Kind | What to expect |
|---|---|
| **Cheap USB stick, "MS2109" type** | Works: it is the card we tried for real, behind a splitter. On a USB 2 port it sends compressed (MJPEG) 1080p at up to 60 frames a second, which is plenty for reading text. It can send uncompressed 1080p only at about 5 to 10 frames a second. No pass-through port, so you need a splitter. Cheap sticks sometimes change chips without changing name, so the same listing can behave differently. |
| **Cheap USB 3 stick, "MS2130" type** (about $20 when CNX Software reported on it in 2022) | Public specs and user reports say it sends uncompressed 1080p60 over USB 3, and works with `uvcvideo`. iwannaread has not been tried on a real one. No pass-through port. |
| **A pass-through card from a known maker** (Elgato, AVerMedia and others) | One box with HDMI in, HDMI out (to the TV) and USB. No splitter needed. Which models are UVC and work well on Linux varies: check the maker's page and user reports for your exact model. iwannaread has not been tried on one. Some user reports describe problems on Linux (a firmware quirk on one model, a single frame and then nothing on another). |

What we know from our own tests is in [What was tested](#what-was-tested). We do not
recommend a particular brand.

Two things matter more than the brand:

- **USB 3 is better than USB 2.** A USB 3 card can send the picture uncompressed, which is
  sharper for small text and costs your processor less than decoding MJPEG. Plug it into a
  USB 3 port (often blue).
- **1080p is enough.** iwannaread reads text, not art. A card that takes 4K in but captures
  1080p is fine.

### The splitter (if the card has no pass-through port)

An **HDMI splitter** has one input and two outputs. The console goes in; one output goes to
the TV, the other to the capture card. Both get the same picture at the same moment, so the
TV adds no delay.

- Pick one that passes **1080p at 60 frames a second** to both outputs. Some cheap splitters
  pick the lowest mode the two screens share; if you see no picture or the wrong size, set
  the console to 1080p ([below](#speed-and-picture-quality)).
- Many splitters need their own USB power cable. Plug it in.
- A splitter must not add copy protection towards the card ([HDCP](#hdcp-when-the-picture-is-black-on-purpose)).
- We tried this wiring for real: dock, splitter, TV and an MS2109-type stick, with the picture on the TV for playing and on the PC for reading. It worked with one Switch game.

### Cables

Two HDMI cables for a splitter (dock to splitter, splitter to TV) plus one from the splitter
to the card, or two for a pass-through card (console to card, card to TV). The card's USB
cable goes to the PC. Use the cables that came with the gear if you can.

## Connect it

Turn the console off first. A Switch goes in its dock as usual.

**With a splitter and a USB stick:**

```mermaid
flowchart LR
    S["Switch in its dock"] -- HDMI --> P["HDMI splitter"]
    P -- "HDMI (live picture)" --> T["TV"]
    P -- HDMI --> C["USB capture card"]
    C -- USB --> PC["PC running iwannaread"]
```

1. Dock's **HDMI OUT** (the port that went to the TV before) → the splitter's **input**.
2. One splitter **output** → the TV, as before.
3. The other splitter **output** → the capture card's **HDMI IN**.
4. The capture card's USB plug → a USB port on the PC (USB 3 if the card is USB 3).
5. Splitter power on, if it has a power cable. Then the console on.

**With a pass-through card:**

```mermaid
flowchart LR
    S["Switch in its dock"] -- HDMI --> C["Capture card: HDMI IN"]
    C -- "HDMI OUT (live picture)" --> T["TV"]
    C -- USB --> PC["PC running iwannaread"]
```

1. Dock's **HDMI OUT** → the card's **HDMI IN**.
2. The card's **HDMI OUT** → the TV.
3. The card's USB plug → the PC.

Cards label the two HDMI ports "IN" and "OUT". Swapping them gives a black TV or a black
capture.

**What you'll see:** the TV shows the game as before. On the PC, iwannaread will list the
card ([In iwannaread](#in-iwannaread)). Elgato's own Switch guide wires it the same way:
[how to stream or record on Nintendo Switch 2](https://www.elgato.com/us/en/explorer/products/capture/how-to-stream-or-record-mario-kart-world-on-nintendo-switch-2/).

## HDCP: when the picture is black on purpose

**HDCP** is a copy protection on HDMI. A console can switch it on, and then a capture card
shows black (or "no signal") while the TV still shows the picture. This is not a fault in the
card or in iwannaread, and iwannaread does not work around copy protection.

| Console | What we know |
|---|---|
| **Nintendo Switch and Switch 2** | There is no HDCP setting to change. Capture-card makers' own Switch guides, including Elgato's, give no HDCP step: dock, card, TV. In our one real test (a Switch, one game, a cheap MS2109-type stick behind an HDMI splitter) the game's picture came through. Video apps (Netflix and the like) are reported to go black, as the TV still shows the picture; that comes from user reports, not from Nintendo. We did not check other games or the HOME menu. |
| **PlayStation 5** | HDCP is on by default and must be turned off for capture: **Settings → System → HDMI → Enable HDCP** off. Do it **before** the card is in the chain: Elgato says the PS5 must be connected straight to a TV or monitor while you change it. Then connect the card. With HDCP off, some apps (Netflix and the like) will not play; turn it back on afterwards. Source: [Elgato's PS5 guide](https://www.elgato.com/us/en/explorer/products/capture/how-to-set-up-game-capture-4k-s-with-playstation-5-and-playstation-5-pro/). |
| **PlayStation 4** | The same switch, under **Settings → System → Enable HDCP**. Capture makers say the same: with a black capture and a good TV picture, turn it off ([Plugable's PS4 Pro answer](https://kb.plugable.com/en_US/with-the-playstation-4-pro-connected-an-image-appears-on-the-display-connected-to-the-out-port-but-not-inside-of-my-streaming-software-what-should-i-do)). Menus move between system updates: if you cannot find it, search your console's manual for "HDCP". |
| **Xbox, others** | We have no tested guidance. |

We did not test a PlayStation or an Xbox. The menu paths above are the makers' and the
guides', as of this page's date; check them on your console.

A splitter can cause the same black picture if it adds its own HDCP towards the card. If the
console is set up right and the capture is still black, try the card on the console's HDMI
directly (the TV off the chain for a moment) to see which part is to blame.

## On Linux

Plug the card in. It appears as a video device (`/dev/videoN`).

**Check that Linux sees it** (these read the system's device list and do not open the card):

```sh
cat /sys/class/video4linux/video*/name      # one line per video device
ls /dev/v4l/by-id/                          # stable names, such as usb-…-video-index0
```

A card shows up as two entries, one for the picture and one for metadata; iwannaread lists
only the picture one. A webcam is a video device too, and shows in the list; you pick the
card yourself, and iwannaread opens only the device you pick.

**Permissions.** `/dev/videoN` belongs to the `video` group. On a desktop distribution
(Fedora, Ubuntu, Arch with a normal desktop) the person logged in at the screen can use it
already. If iwannaread says permission was denied, add yourself to the group, then log out
and in:

```sh
sudo usermod -aG video "$USER"
```

**Flatpak.** The Flatpak is allowed to use video devices (`--device=all`; Flatpak has no
narrower permission for them), so there is nothing to set. The app opens only the device you
pick.

**USB power saving.** Linux can put a USB stick to sleep to save power, and some USB
controllers cannot wake it again, so the card stops after a while or never starts. iwannaread
notices this and offers a **Fix**: [The card stops after a while](#the-card-stops-after-a-while).

## In iwannaread

The first time, in the [setup](first-start.md#2-the-setup):

1. Under **What are you playing on?**, choose **A console**.
2. Pick your capture card from the list. Each entry is the card's name and its device, for
   example `USB Video (/dev/video2)`. You cannot go on until you pick one.
   If the list says **No capture card found. Connect it over USB, then look again.**,
   plug the card in and press **Look again**.
3. Choose a **preset** ([which one](#which-preset)), a translator, and press **Start**.

![The setup's console step: A console is chosen, and the capture card is listed](../media/guide/console-setup.png)

*The setup's console step. "iwr HDMI sim" is the simulated card used for testing; a real card is listed under its own name.*

Later, change it any time in **Settings → Game**: **A console**, and the card. Choosing
another card restarts the translating without restarting the app.

**What you'll see:** the console's picture appears in a panel on your PC monitor, as big as
fits (80% of the width and height, in the picture's own shape), and each block of text is
translated in place over the original. The TV is untouched.

![The translated mirror of a console's picture, on the PC](../media/guide/console-mirror.png)

*The mirror, with the project's own test game playing through a fake capture card (used for testing), translated by Local AI (Gemma 4 12B). The TV would show the original.*

- **Move, resize, close.** **Alt+Shift+A** is Arrange mode, as for any game
  ([Showing translations](showing-translations.md#reading-mode-and-arrange-mode)). The mirror
  has a close mark; double-click its grip to fill the screen. Alt+F4 does not close it: use
  the close mark, the tray icon's Quit, or Quit in Settings.
- **Pick an area on the mirror.** Press **Alt+Shift+S**. The mirror shows the whole picture
  with boxes around the text it found; click one (or drag your own) and press **Translate
  here**. Esc cancels. The area is kept, so only that part is read from then on.

### Which preset

A console always shows the mirror, whichever preset you pick. The preset decides what is
read.

| You are playing | Pick | Why |
|---|---|---|
| A visual novel or a game with dialogue boxes | **Visual novel** | Reads the text box at the bottom of the picture, and ignores the rest |
| A rhythm game, menus, a game with text all over the screen | **Game** | Reads the whole picture and translates every block |
| You want the Japanese too | **Learning** | Like Visual novel, with the Japanese line under each translation |

You can pick an area on the mirror to narrow any of them down.

### Read the translations on your phone

The [phone view](phone-view.md) shows the same translations on a phone beside the TV, so you
need not look at the PC at all. It is off unless you turn it on.

## Speed and picture quality

- **Set the console to 1080p.** A card and a splitter do best with 1080p at 60. On a Switch:
  **System Settings → TV Settings → TV Resolution**: choose 1080p. A 4K console on a 4K TV
  can be left alone if your card or splitter passes it; if the picture is black or the
  wrong size, lower it.
- **How fast is it?** On a test PC, with a simulated console (a program that plays a fake
  console's picture into a fake capture card on the PC), a new line of text was on screen in
  the mirror, translated, about 0.3 s after it appeared with the built-in translator, and
  about 0.65 to 0.75 s for the first line after the start, while the models warm up. Those
  runs leave out the real card's own delay, which we have not measured. Local AI and Online AI
  take longer per line; see [Local AI](local-ai.md) for line times.
- **Use USB 3 and an uncompressed format** if the card offers one. iwannaread chooses by
  itself: a raw format at 1080p if the card can send it at 25 frames a second or more,
  otherwise MJPEG. MJPEG works, but costs processor time and slightly blurs small text.
- **Keep the console's text large** if the game lets you. Small text on a 1080p capture is
  the hardest to read.
- **Take the load off the PC.** Close other programs that use the card (a streaming app, for
  one), and keep the PC's graphics free for iwannaread.
- **Sound.** The card's sound is a separate USB audio device and iwannaread does not use it.
  The TV plays the sound as before. (To hear the game on the PC, pick the card's audio
  device in your sound settings.)

## Troubleshooting

### No card is listed

1. Unplug the card and plug it in again, then press **Look again** in Settings.
2. Check Linux sees it: `cat /sys/class/video4linux/video*/name` ([On Linux](#on-linux)). If
   it is missing, try another USB port and the cable that came with the card, then
   `lsusb` to see whether the card is there at all.
3. A card that needs a maker's driver (it does not show as a video device on a plain Linux)
   is not supported.
4. In the Flatpak the card needs no extra permission, so a missing card is a problem with steps 1 to 3.

### The picture is black

A black mirror usually means the card has no signal or is blocked.

1. Is the console on, and docked (a Switch)? Is the card's **IN** port the one the console
   goes to?
2. **HDCP:** the TV shows the picture but the capture is black
   ([HDCP](#hdcp-when-the-picture-is-black-on-purpose)).
3. **Resolution:** set the console to 1080p and try again.
4. A plain black frame can be the card's own "no signal" picture. Plug the console in and turn
   it on.
5. Try the card in another program first, one at a time (OBS Studio, VLC). If it is black
   there too, the problem is in the chain, not in iwannaread.

### The picture is frozen, or "the card is busy"

Only one program can read a card at a time. iwannaread says: *Close any other app using the
card; if none is, unplug the card and plug it back in.* Close the other program (OBS and
similar), then unplug and re-plug. If it keeps happening, see the next one.

### The card stops after a while

This is usually USB power saving: Linux puts the card to sleep and a USB controller cannot
wake it. iwannaread shows **USB power saving has stopped the capture card…** and, in
Settings, a button **Fix (asks for your password)**.

- Press it and type your password. It keeps the card and its USB controller awake from then
  on and after every restart, and resets the controller if power saving has already broken
  it (the card reconnects).
- It writes one file, `/etc/udev/rules.d/70-iwannaread-capture-card.rules`. **Delete that
  file to undo it.** Nothing else is changed.
- In the Flatpak, the button asks the desktop to run the fix on your computer itself; your
  desktop asks for your password each time.
- It only appears where the problem looks like USB power: the helper is
  `packaging/iwannaread-usb-power-fix` in the source tree. If you prefer to do it by hand,
  the fix is `echo on` into `power/control` of the card and its controller, and a udev rule
  to repeat it.

### The colours are wrong (washed out or too dark)

Video and computer colour use different ranges. iwannaread assumes the usual one for HDMI
video ("limited range"). If blacks look crushed and the picture too contrasty, or the
reverse, set the console's **RGB Range** to Automatic or Limited (on a Switch: **System
Settings → TV Settings → RGB Range**) and try again. We have not tested this on a real card.
On a Switch 2, turning HDR off in its display settings fixes odd colours, according to
Elgato's guide.

### Text is read badly, or not at all

- Pick **Game** or **Visual novel** to suit the screen ([Which preset](#which-preset)), then
  pick an area on the mirror with **Alt+Shift+S**.
- Stylised title logos are not read: that is the text recogniser's limit.
- Raise the console's text size, and use an uncompressed format
  ([Speed and picture quality](#speed-and-picture-quality)).
- A speaker's name translated on its own can come out wrong with the built-in translator; a
  [glossary](glossaries.md) or an AI engine does better.

### There is no sound on the PC

That is expected: the TV plays the sound. See [Speed and picture quality](#speed-and-picture-quality).

Still stuck? [Open an issue](../../CONTRIBUTING.md#report-a-bug) with the output of
`iwannaread probe` and the make and model of your card and splitter.

## What was tested

| | Tested | Not tested |
|---|---|---|
| The whole path with a simulated card | Yes: a fake capture card (a program writing a console's 1080p60 picture into a virtual video device) played test games; iwannaread read each line exactly, translated it and drew the mirror, and the phone view showed it | |
| A real card | One cheap MS2109-type USB 2 stick, behind an HDMI splitter (the TV for playing, the PC for reading), with a real docked Switch and one game. MJPEG 1080p60 was chosen automatically, and the game's text was read and translated in the mirror. USB power saving stopped the card at first; the Fix is what came out of it | Any other card; USB 3 cards; pass-through cards; any other splitter |
| Consoles | A docked Switch | Switch 2, PlayStation, Xbox, other consoles |
| Latency of the real card | | Its own delay; unplugging while playing |
| HDCP | The one Switch game came through | Other Switch games, the HOME menu, video apps |

The reports behind this page are [capture cards](../phase2/capture-card.md) (formats, cost per
frame, how a change of picture is detected), [the whole console path](../phase2/console.md) and
[the mirror](../phase2/external-source.md). The hardware notes and their sources are in
[console-hardware.md](../phase2/console-hardware.md).
