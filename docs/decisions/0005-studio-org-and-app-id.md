# 0005: The repository moves to the studio's GitHub org; the app id becomes com.lightningstudiosoft.iwannaread

2026-12-05 · Accepted

## Context

The repository is `Lightning-Studio-Soft/iwannaread` (private), and the app id `<old-app-id>` names a personal GitHub account. The app id is in the Flatpak, the Flathub manifest, the metainfo, the desktop file, the icon, the data directory of the Flatpak, KDE's shortcut component, the control socket and about 40 files in all. The studio's GitHub migration plan recommended moving the repository to `Lightning-Studio-Soft` and changing the app id while the app is unreleased.

The repository belongs under the studio's organisation, so the new README links to `Lightning-Studio-Soft/iwannaread`. 1.0 ships with the app id `com.lightningstudiosoft.iwannaread`, and the public links point at the organisation now rather than from the transfer on.

## Decision

- **The public home is `github.com/Lightning-Studio-Soft/iwannaread`.** Every public link (README, the guide, CONTRIBUTING, the metainfo's homepage and bug tracker, the Nix `github:` references, the AUR source, the Flathub manifest, the Hugging Face sign-in app's homepage) names it now. They work once the repository is transferred and public.
- **The app id is `com.lightningstudiosoft.iwannaread`**, on the studio's own domain, so it never changes again wherever the repository lives. The metainfo's developer is Lightning Studio LLC.
- **Existing data moves once.** A user of the old id (the real-card PC's Flatpak) keeps the user's settings, glossaries, translation memory, models and keys: the first start under the new id moves them, and the Flatpak declares the rename the way Flatpak and AppStream expect.
  - **How it was built (2026-12-05):** Flatpak moves `~/.var/app/<old id>` itself only on an update that follows the old app's end-of-life rebase (Flathub), which that bundle never gets; so the new app also moves `config/iwannaread` and `data/iwannaread` of the old id on its first start, through `flatpak-spawn --host` (`crates/app/src/id_move.rs`), and the metainfo and desktop file carry the rename (`<provides>`, `<replaces>`, `X-Flatpak-RenamedFrom`). The keyring needs no move: its items are named by the service `iwannaread`, not by the app id. KDE's shortcuts and screen-sharing permission are per app id and are asked again once. Evidence and steps: `docs/phase2/packaging.md` "The app id", `docs/verification/phase2/app-id/`.
- The transfer and making the repository public stay separate steps, each with the maintainer's yes (studio rule 2).

## What it rules out

- Shipping 1.0, or submitting to Flathub, under `<old-app-id>`.
- A public link that names a personal account.
