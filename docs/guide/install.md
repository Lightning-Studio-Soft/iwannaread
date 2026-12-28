# Install

**Version 0.2.0 is out**: the Windows setup program and portable .zip, the Flatpak bundle, the
`.deb` and the AppImage are on the
[release page](https://github.com/Lightning-Studio-Soft/iwannaread/releases/latest), with a
`SHA256SUMS` file to check them (`sha256sum -c --ignore-missing SHA256SUMS`). It is not on
Flathub or the AUR yet. To build a package yourself, every build command is in the
[packaging notes](../phase2/packaging.md#install-and-run). The commands below are the ones
the project tests, and they assume the package file (or the repository) is already on your PC.

## Which package?

| Your system | Pick |
|---|---|
| Windows 11 | The setup program, or the portable .zip |
| KDE Plasma | The Flatpak works as it is |
| COSMIC, sway, Hyprland, niri | The `.deb`, AppImage, AUR or Nix package; or the Flatpak with [one extra setting](troubleshooting.md#the-flatpak-shows-nothing-on-cosmic-sway-hyprland-or-niri) |
| GNOME, or an X11 desktop | The `.deb`, AppImage, AUR or Nix package (the Flatpak cannot draw the overlay there) |

All packages are for 64-bit PCs (x86_64). Every Linux package includes what Local AI needs; on
Windows the app downloads it (39 MB) the first time you use Local AI.

## The commands

### Windows 11

Run `iwannaread-0.2.0-x86_64-setup.exe`, then start iwannaread from the Start menu. It installs
for you only and never asks for an administrator. Or unpack
`iwannaread-0.2.0-x86_64-portable.zip` anywhere and start `iwannaread-start.exe`.

- **"Windows protected your PC"** can show on the first start, until enough people have run this
  version. Check that the publisher is **Lightning Studio LLC**, then choose More info, Run anyway.
- **Setup asks for Microsoft's Visual C++ runtime** when your PC has none or an old one: Yes opens
  Microsoft's download. Install it, go back to setup and click Retry.
- To type `iwannaread` in a terminal, tick that option in setup.

Tested on Windows 11. Windows 10 and ARM PCs are not checked.

### Flatpak

```sh
flatpak install --user iwannaread.flatpak      # a bundle, until it is on Flathub
flatpak run com.lightningstudiosoft.iwannaread
```

### Debian and Ubuntu (.deb)

For Ubuntu 22.04 and newer, Debian 12 and newer:

```sh
sudo apt install ./iwannaread_0.2.0_amd64.deb
```

Then start iwannaread from your applications menu.

### AppImage

Runs on x86_64 distributions with **glibc 2.35 or newer** (Ubuntu 22.04, Debian 12,
Fedora 36 and later) and PipeWire (`libpipewire-0.3.so.0`). It uses your system's GPU
drivers. It needs FUSE 3, or set `APPIMAGE_EXTRACT_AND_RUN=1`.

```sh
chmod +x iwannaread-0.2.0-x86_64.AppImage
./iwannaread-0.2.0-x86_64.AppImage
```

### Arch Linux (AUR)

`packaging/aur/PKGBUILD` builds the tagged release from source:

```sh
makepkg -si      # in a directory holding the PKGBUILD
```

### Nix and NixOS

```sh
nix run github:Lightning-Studio-Soft/iwannaread#iwannaread -- run
```

or, on NixOS, through the flake's module:

```nix
{
  inputs.iwannaread.url = "github:Lightning-Studio-Soft/iwannaread";
  outputs = { nixpkgs, iwannaread, ... }: {
    nixosConfigurations.myhost = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        iwannaread.nixosModules.default
        { programs.iwannaread.enable = true; }
        # programs.iwannaread.phoneView.openFirewall = true;   # TCP 47615 for the phone view
      ];
    };
  };
}
```

Outside NixOS, run the Nix package through nixGL for the GPU drivers.

### From source

You need Nix with flakes; the dev shell has the Rust toolchain, ONNX Runtime 1.27 and the
fonts.

```sh
git clone https://github.com/Lightning-Studio-Soft/iwannaread
cd iwannaread
nix develop -c cargo build --release -p iwannaread
nix develop -c ./target/release/iwannaread run
```

Tests and the other checks: [CONTRIBUTING.md](../../CONTRIBUTING.md).

## What you'll see

Start iwannaread from the applications menu (or run `iwannaread run`). On the first start
it downloads its models, then opens a short setup: [First start](first-start.md).

## If it goes wrong

- The AppImage will not start, the Flatpak shows nothing, or the shortcuts do nothing:
  [Troubleshooting](troubleshooting.md).
- To remove it again: [Uninstall](uninstall.md).
