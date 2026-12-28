# Uninstall

Removing a package leaves your settings, glossaries, translation memory and downloaded
models in place, so a reinstall starts where you left off.

| Package | Remove | Your data |
|---|---|---|
| Flatpak | `flatpak uninstall --user com.lightningstudiosoft.iwannaread` | `~/.var/app/com.lightningstudiosoft.iwannaread/`; `flatpak uninstall --delete-data …` removes it too |
| `.deb` | `sudo apt remove iwannaread` (`--purge` removes no user data) | `~/.config/iwannaread/` (settings, glossaries), `~/.local/share/iwannaread/` (translation memory, models) |
| AppImage | delete the file | the same two folders |
| AUR | `sudo pacman -R iwannaread` | the same two folders |
| Nix | `nix profile remove iwannaread`, or drop `programs.iwannaread` | the same two folders |
| Windows setup | Settings, Apps, Installed apps, iwannaread, Uninstall; it asks whether to remove your data too | `%APPDATA%\iwannaread` (settings, glossaries), `%LOCALAPPDATA%\iwannaread` (translation memory, models, the Local AI engine) |
| Windows .zip | delete the folder | the same two folders |

## The big files and the keys

- **Local AI models are the big files.** They sit in `~/.local/share/iwannaread/models`;
  **Remove the model** in Settings deletes one downloaded from Hugging Face.
- **API keys** and the Hugging Face token stay in your desktop's keyring, under the service
  name `iwannaread`. Remove them with the keyring's own tool (KWalletManager, Seahorse).
  On Windows they are in Credential Manager, under names ending in `.iwannaread`.
- **The capture-card fix**, if you pressed Fix in Settings, left a udev rule at
  `/etc/udev/rules.d/70-iwannaread-capture-card.rules`. Delete that file to undo it
  ([Consoles](consoles.md#the-card-stops-after-a-while)).

Where each file is and what is in it: [Privacy](privacy.md#what-is-kept-on-your-computer).
