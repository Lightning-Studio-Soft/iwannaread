# 0006: Windows ships as an NSIS setup program and a portable .zip, without Microsoft's C++ runtime inside

2026-12-20 · Proposed (the runtime part waits for the maintainer: "Open question" below)

## Context

Linux users get a Flatpak, a .deb or an AppImage. Windows users need the same: one file to download, a
double-click, a Start menu entry, and an uninstall that leaves nothing behind. The app is GPL-3.0-or-later
(0003). ONNX Runtime's `onnxruntime.dll` (Microsoft's NuGet build) and llama.cpp's Windows `llama-server`
are built with Microsoft's compiler and import its C++ runtime (`VCRUNTIME140.dll`, `VCRUNTIME140_1.dll`,
`MSVCP140.dll`, `MSVCP140_1.dll`); `onnxruntime.dll` needs version 14.44 or newer (its PE header).

## Decision

- **The setup program is NSIS 3.12** (`packaging/windows/iwannaread.nsi`). It is in nixpkgs, so the flake
  pins it and it builds the same file on Linux here and in CI with no Windows and no Wine; per-user
  installs without elevation are a single line (`RequestExecutionLevel user`); silent mode, `/D=`, and an
  uninstaller come with it; its stub adds about 0.1 MB; its licence (zlib) puts nothing on what it packs.
  Not chosen: **Inno Setup** (as capable, but its compiler is a Windows program: Wine here, a Windows step
  in CI), **WiX/MSI** (needs .NET and Windows to build; per-user MSIs, and upgrading over a running app, are
  awkward; an MSI matters for company deployment, which nobody has asked for), **MSIX** (needs a signing
  certificate even to install for testing, and a packaged app's file system virtualisation hides
  `%LOCALAPPDATA%` writes from the rest of the system), a **self-written installer** (all of the above
  again, untested).
- **The parts NSIS does badly are a small Rust program**, `iwannaread-setup-helper.exe` (crates/cli),
  carried inside the setup program and the uninstaller and never installed: ending the app that runs from
  the install folder, the user's PATH (an NSIS string ends at 1,024 characters, so a long PATH read and
  written back by NSIS is cut), the runtime check, and removing the user's data and saved keys.
- **No Microsoft runtime DLL is in any iwannaread package.** The FSF reads the GPL as allowing a program to
  link Microsoft's runtime as a System Library, but not to be distributed with its DLLs: "You may not
  distribute these libraries in compiled DLL form with the program"
  (https://www.gnu.org/licenses/gpl-faq.html#WindowsRuntimeAndGPL). Microsoft allows the DLLs to be
  redistributed by licensed Visual Studio users, recommends the central Redistributable over app-local
  copies (https://learn.microsoft.com/en-us/cpp/windows/redistributing-visual-cpp-files), and the free
  Build Tools licence used in CI is not a clear grant. So:
  - our own programs link the C runtime statically (`+crt-static`: the compiler's library inside the exe,
    which GPLv3's System Library definition names, "a compiler used to produce the work"), and need
    nothing;
  - setup checks `System32` for the four DLLs at 14.44 or newer. Most PCs have them (games and most
    software install them). When they are missing, setup offers Microsoft's own installer from its
    permanent address (`https://aka.ms/vc14/vc_redist.x64.exe`), which asks Windows for permission once;
    silent setup refuses with exit code 3 before changing anything (`/NORUNTIMECHECK` installs anyway);
    `iwannaread-start.exe` says the same instead of Windows' "VCRUNTIME140.dll was not found".
- **The fonts and the default command** come from `iwannaread-start.exe` and `iwannaread.com`, as
  `packaging/linux/iwannaread` does on Linux: the app takes its font from `IWR_FONT_*` and does nothing
  without arguments.

## Open question for the maintainer

Lightning Studio LLC owns all of the code today (0003). It could add a GPLv3 section 7 permission ("you may
convey the program with Microsoft's Visual C++ runtime libraries"); with it the four DLLs could sit next to
the app, and no PC would ever need an administrator prompt. Once outside contributions or ported GPL code
arrive, that permission needs their authors too. Until the maintainer decides, nothing of Microsoft's ships.

## What it rules out

- A setup that needs an administrator, or installs for all users.
- Shipping Microsoft's runtime DLLs while the question above is open.
