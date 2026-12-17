# Consoles: hardware notes

How to get a console's picture (a Nintendo Switch, for example) into iwannaread without adding lag on the TV. This matters most for rhythm games like the console game.

Status: written from vendor documentation and user reports, listed under Sources, and checked once with a real card (a cheap MS2109-type USB 2 stick and a docked Switch: its picture came through; see `capture-card.md`). The software is also tested with v4l2loopback. Anything below marked *(unverified)* still needs a real card of that kind.

## What works

- **Docked only.** HDMI leaves a Switch only through the dock. The Switch Lite has no video output, and handheld play cannot be captured.
- **Game output is not copy-protected.** Vendor guides (Elgato, AVerMedia) wire the Switch and Switch 2 as dock → card → TV with no HDCP step. Several guides say the dock applies no HDCP to games. Video apps (Netflix and the like) are the exception: the capture goes black while the TV still shows the picture. This is not an official Nintendo statement.
- **Linux needs no driver for UVC cards.** They appear as `/dev/videoN` through the kernel's `uvcvideo` driver. Webcams use the same driver, so iwannaread never opens a device the user did not pick (`--capture card:/dev/videoN`, or the device chosen in Settings).

## Two ways to wire it

**A. A capture card with HDMI passthrough (recommended).**
Dock HDMI → card *in*; card *out* → TV; card USB → PC (USB 3).
The TV gets the picture straight through, with no added lag, and the PC gets a copy over USB. Cards with 4K passthrough usually capture at 1080p at most, which is plenty for OCR. For a Switch 2 on a 4K TV, check that the card passes through the mode the TV uses (4K60, HDR) *(unverified per card)*.

**B. An HDMI splitter plus a cheap USB capture stick.**
Dock HDMI → splitter; splitter out 1 → TV; splitter out 2 → USB stick → PC.
MS2130-based sticks cost about $20, are UVC, and capture 1080p60 as uncompressed YUV 4:2:2 (YUYV) or MJPEG over USB 3. The splitter must pass the TV's mode (1080p60 at least) *(unverified per splitter)*.

Either way, the TV is untouched: translations show on the PC monitor (the mirror or the subtitle bar) or on a phone (the phone view), never in the TV's picture path.

## Picking and checking a card

- Prefer a card that offers uncompressed YUYV or NV12 at 1080p over USB 3. Over USB 2, many cards fall back to MJPEG. iwannaread decodes MJPEG too, but it costs CPU and blurs small text.
- YUYV halves the colour resolution, which can fringe the colour of small text. OCR reads brightness, so this should not matter *(unverified on real frames)*.
- Check what a card offers before relying on it:
  ```sh
  v4l2-ctl --list-devices
  v4l2-ctl -d /dev/videoN --list-formats-ext
  ```
  `iwr-capture-probe v4l2` prints the same, plus the format iwannaread would choose (see `capture-card.md`).
- Known quirks from user reports:
  - the Elgato Cam Link 4K had a firmware bug in format negotiation, fixed by a kernel quirk;
  - one HD60 X report describes a single frame and then nothing until a reboot.
  
  If a card stalls, `dmesg` shows UVC errors.
- Cheap sticks sometimes change chips without changing name or look, so the same listing can behave differently.
- The card's audio is a separate USB audio device. iwannaread does not use it; the TV plays the sound.

## Sources

- Elgato, [How to stream or record Mario Kart World on Nintendo Switch 2](https://www.elgato.com/us/en/explorer/products/capture/how-to-stream-or-record-mario-kart-world-on-nintendo-switch-2/): dock → card → TV wiring.
- [Best capture cards for Nintendo Switch 2: what actually passes 4K60 through](https://adellion.com/switch-2-capture-cards): no HDCP on game output, and video apps go black.
- [Best capture cards for Nintendo Switch and Switch 2](https://creatorconfig.com/blogs/best-capture-card-for-nintendo-switch).
- Streamlabs, [How to record Nintendo Switch gameplay](https://streamlabs.com/content-hub/post/how-to-record-nintendo-switch-gameplay): which models have video out (the Lite has none).
- CNX Software, [MS2130-based "4K" HDMI to USB 3.0 capture dongle](https://www.cnx-software.com/2022/11/07/ms2130-based-4k-hdmi-to-usb-3-0-video-capture-dongle-sells-for-19/): MS2130 formats and limits.
- Cinelerra list, [MS2130 capture card on Linux](https://lists.cinelerra-gg.org/pipermail/cin/2023-March/006458.html): uvcvideo and YUYV with `v4l2-ctl`.
- c3voc, [USB 3 UVC capture devices](https://c3voc.de/wiki/_export/raw/hardware:usb3-capture-devices): Linux notes on UVC cards.
- Arch Linux wiki, [User:Keg/Capture cards](https://wiki.archlinux.org/title/User:Keg/Capture_cards), and [the HD60 X forum report](https://bbs.archlinux.org/viewtopic.php?id=283338).
- LKML, [Broken pixel format for Elgato Cam Link 4K](https://lkml.iu.edu/2011.2/08358.html).
