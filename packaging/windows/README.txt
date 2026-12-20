iwannaread @VERSION@ for Windows (64-bit Windows 10 and 11)

To start it: "iwannaread" in the Start menu, or, from the portable .zip,
unpack the whole folder anywhere and double-click iwannaread-start.exe.
In a terminal, `iwannaread run`, `iwannaread ctl status` and the other
commands work from this folder (iwannaread.com), or from anywhere when setup
put it on PATH.

It needs Microsoft's Visual C++ runtime (x64), which most PCs already have:
    https://aka.ms/vc14/vc_redist.x64.exe

The first start downloads the text recognition and translation models.
Settings are in %APPDATA%\iwannaread; models, history and the Local AI engine
in %LOCALAPPDATA%\iwannaread, also with the portable folder.

iwannaread is free software under the GNU General Public License, version 3 or
later, without any warranty: LICENSE.txt. THIRD-PARTY-NOTICES.txt and the
licenses folder have the notices of what it is built from.
Source code of this version:
    https://github.com/Lightning-Studio-Soft/iwannaread/tree/v@VERSION@
