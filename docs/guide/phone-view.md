# Phone view

The phone view shows the translations live on a phone or tablet on your home network. It
is handy beside the TV when you play a console. It is **off** unless you turn it on.

## Turn it on

1. Turn it on in the setup's last questions, or in Settings → Phone.
2. Scan the QR code with the phone, or open the link in its browser. The phone and the PC
   must be on the same Wi-Fi.

**What you'll see:** a page on the phone with "Live", each block of text where it sits in
the picture, its original and its translation.

## If it does not open

- Your PC's firewall may be blocking TCP port **47615**. On NixOS,
  `programs.iwannaread.phoneView.openFirewall = true;` opens it.
- The link holds a random token, new every time iwannaread starts. Scan the QR code again
  after a restart.

## What it shares

The page shows text only (no pictures). The traffic is not encrypted: anyone who can
watch your Wi-Fi could read it. [Privacy](privacy.md#phone-view-off-by-default) has the
details.
