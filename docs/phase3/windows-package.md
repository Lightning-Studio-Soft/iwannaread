# The Windows packages: a setup program and a portable .zip

Windows users get iwannaread the way Linux users get the Flatpak: download `iwannaread-<version>-x86_64-setup.exe`,
double-click it, start iwannaread from the Start menu, and remove it under Settings, Apps. The portable
`iwannaread-<version>-x86_64-portable.zip` holds the same files, to unpack anywhere. Why NSIS, and why
Microsoft's C++ runtime is not in either: [docs/decisions/0006](../decisions/0006-windows-packages-nsis-no-microsoft-runtime.md).

## What ships

| File | What it is |
|---|---|
| `iwannaread.exe` | the app (a GUI program), with its icon and version |
| `iwannaread.com` | the console launcher (crates/cli `main.rs`): typed `iwannaread` at a prompt, it waits for the app and gives its exit code; it also names the fonts below |
| `iwannaread-start.exe` | what the Start menu entry, the desktop shortcut and a double-click start (`start.rs`): names the fonts, starts `iwannaread.exe run`, and explains a missing Visual C++ runtime |
| `onnxruntime.dll` | ONNX Runtime 1.27.1 (Microsoft's NuGet package, sha256-checked by `scripts/ci/ort.sh`), next to the exe so an older copy in `System32` never wins |
| `fonts/NotoSansCJK-{Regular,Bold}.ttc` | the overlay's font, Noto Sans CJK 2.004 (OFL-1.1), the AppImage's files and digests |
| `LICENSE.txt`, `THIRD-PARTY-NOTICES.txt`, `README.txt`, `licenses/` | the GPL, every notice (now including the crates only Windows builds: `packaging/notices/about.toml` lists the Windows target), Noto's OFL, ONNX Runtime's LICENSE and ThirdPartyNotices |
| `uninstall.exe` | setup only |

Not in the packages: Microsoft's Visual C++ runtime (decision 0006; setup checks for it and offers Microsoft's
installer), `llama-server` (the app downloads llama.cpp's pinned Windows build the first time Local AI runs it,
docs/phase3/engines.md), and the models (the first run downloads them, as on Linux). The setup helper
(`iwannaread-setup-helper.exe`) travels inside the setup program and the uninstaller only.

Every program we build links the C runtime statically (`scripts/packaging/windows.sh build`), so only
`onnxruntime.dll` needs Microsoft's runtime, version 14.44 or newer. llama.cpp's build of b13007 was linked
with 14.52; Microsoft's runtime is backwards compatible within v14, but a PC with a runtime between 14.44 and
14.51 starting llama-server is untested.

### Sizes

The release build from GitHub's runner (`windows-package` run 50677117520): setup 36.4 MB, portable .zip
52.4 MB, installed 95.7 MB (Apps & features gets `EstimatedSize` 93,156 KiB). Of that, `iwannaread.exe` is
38.7 MB, the fonts 39.5 MB, `onnxruntime.dll` 15.4 MB, the notices 0.9 MB, and `iwannaread.com`,
`iwannaread-start.exe` and `uninstall.exe` about 0.4 MB each. NSIS's LZMA packs the setup tighter than the
zip's deflate. The Wine test's MinGW debug build is larger (an installed 165 MB with a 114 MB `iwannaread.exe`).

## What setup does

- **Per user, never elevated**: `%LOCALAPPDATA%\Programs\iwannaread` (another folder with `/D=` or the folder
  page), a Start menu entry, and Apps & features (`HKCU\…\Uninstall\com.lightningstudiosoft.iwannaread`: name,
  version, publisher "Lightning Studio LLC", icon, size, folder, uninstall and quiet uninstall commands).
  Nothing under `HKLM`, nothing for other users.
- **Options**, both off by default: a desktop shortcut, and `iwannaread` on the user's PATH (appended to
  `HKCU\Environment\Path`, keeping its type `REG_EXPAND_SZ` and every other entry; taken out again exactly).
  An upgrade keeps the choices of the installed version unless `/DESKTOP=0|1` or `/ADDPATH=0|1` says otherwise.
- **Upgrades over a running app**: setup finds the programs running from the install folder, asks the app to
  quit (`iwannaread.exe ctl quit`, as its own Quit does), waits 15 s, then ends what is left. Interactive setup
  asks first; if the app cannot be ended, nothing has been changed (exit 4). The installed version's
  uninstaller then removes its files (with `/UPGRADE`, which keeps the shortcuts and the user's pins), so no
  file a newer version dropped stays behind.
- **Uninstall** removes exactly the files setup wrote (a folder the user chose may hold other files; they
  stay, and so does the folder then), the shortcuts, the PATH entry and the registry key. It asks whether to
  remove the settings, glossaries, history, saved keys and models (default: keep). `/S` keeps them;
  `/S /REMOVEDATA` removes `%APPDATA%\iwannaread`, `%LOCALAPPDATA%\iwannaread` (models, history, the downloaded
  llama-server) and the API keys in Credential Manager (generic entries `<provider>.iwannaread`; other
  programs' entries stay). Links inside those folders are removed, never followed.
- **Silent mode**: `setup.exe /S [/D=FOLDER] [/DESKTOP=1] [/ADDPATH=1] [/NORUNTIMECHECK]`. Exit codes: 0
  done, 1 cancelled, 2 failed, 3 the Visual C++ runtime is missing (nothing changed), 4 the app could not be
  closed (nothing changed), 5 not 64-bit Windows 10 or 11. Uninstall: `uninstall.exe /S [/REMOVEDATA]`.
- The portable folder runs as it is (`iwannaread-start.exe`, or `iwannaread.com` in a terminal); its settings
  and models are in the same user folders as an installed copy's.

## Signing

A release's programs are signed as **Lightning Studio LLC** with Microsoft's Artifact Signing: the four
programs we build, the uninstaller and the setup program. `onnxruntime.dll` keeps Microsoft's own signature.
There is no key or password: Microsoft keeps the key and signs for whoever is signed in with `az login` on a
Windows PC and has the role "Artifact Signing Certificate Profile Signer". The packages of the
`windows-package` workflow are **not** signed: GitHub has no access to the signing account.

```sh
export IWR_WIN_HOST=user@host IWR_WIN_SIGNING=<the metadata file>
scripts/windows/sign.sh --check                     # signs a scratch file: tools, sign-in, account
w=scripts/packaging/windows.sh
$w sign bin                                         # bin: the workflow's `windows-programs` artifact
$w tools bash $w stage bin stage
IWR_SIGN=1 $w tools bash $w setup stage out         # signs the uninstaller, then the setup program
$w tools bash $w zip stage out
```

- **The metadata file** is what SignTool's library reads: `Endpoint`, `CodeSigningAccountName`,
  `CertificateProfileName`, and `ExcludeCredentials` with every sign-in but the Azure CLI's. It holds no
  secret; it stays out of the repository because it names one maintainer's account.
- **The PC needs** SignTool of Windows SDK 22621 or newer, the x64 .NET 8 runtime, the Azure CLI, and
  Microsoft's client library (`winget install -e --id Microsoft.Azure.ArtifactSigningClientTools`).
- **`sign.sh`** copies the files to a folder of their own on the PC; `sign.ps1` signs them there and checks
  each one: valid for Windows, our name, a timestamp (a certificate lasts three days, the timestamp keeps the
  signature good). They come back only if nothing but the signature changed: at most 12 bytes of the program
  itself, the header's checksum and the place of the signature.
- **Azure's token lasts about an hour**, and Windows renews it only in the desktop session, not over SSH.
  When it has run out, `sign.sh` renews it there with a hidden one-shot task, so someone has to be signed in
  on the PC.

## What Windows shows

A signature says who made the file; it does not remove every warning:

- **Microsoft Edge and Chrome** may say the download "isn't commonly downloaded" and ask to keep it.
- **SmartScreen** may show "Windows protected your PC" on the first start of the setup program (and of
  `iwannaread-start.exe` from the zip, since Windows marks unpacked files from a download), until enough people
  have run files with this signature; "More info", then "Run anyway" goes on. For a signed release it names
  Lightning Studio LLC, for an unsigned build "Unknown publisher".
- **Apps & features** shows the publisher from the registry, "Lightning Studio LLC", but UAC never shows a
  publisher because setup never asks to elevate. Microsoft's own Visual C++ installer, when needed, is signed
  by Microsoft.
- Antivirus programs sometimes flag unsigned NSIS installers by heuristics. On the runner nothing blocked the
  setup program or the programs it installed; whether the runner's Defender scans in real time was not checked.

## Tests

- **Under Wine here** (`scripts/packaging/windows-wine-test.sh`, 51 of 51,
  [wine-test.txt](../verification/phase3/windows-package/wine-test.txt)): built from the MinGW cross-build
  (`x86_64-pc-windows-gnu`, the same sources; icon and version resources checked with `wrestool`), an "older"
  0.0.9 setup of the same files plus `old-only.txt`, and the 0.1.0 setup: silent install, both options on,
  a PATH of 2,298 characters with `%USERPROFILE%` kept whole and restored exactly, the upgrade over a busy app
  that does not answer (its first-run download stuck on a proxy that never connects: setup ended it), the old
  version's extra file removed and the user's own file kept, every installed file, the registry values,
  taking both options back, uninstall keeping settings and models, a folder with a space, and
  `/REMOVEDATA`. Wine lacks PowerShell and Credential Manager checks, and the overlay does not start under Wine
  (its shader fails to compile with every backend), so "asked to quit, the app quits" is the runner's.
  Commands: [build-and-wine-log.txt](../verification/phase3/windows-package/build-and-wine-log.txt).
- **The pages**, under Wine on a private Xvfb display (never the desktop), interactive, with a Wine prefix
  that lacks Microsoft's runtime ([wine-pages-log.txt](../verification/phase3/windows-package/wine-pages-log.txt)):
  - [01](../verification/phase3/windows-package/01-runtime-missing.png): the runtime is missing (Wine's own
    `msvcp140.dll` has no version 14.44): Yes opens Microsoft's download, No goes on, Cancel stops. Silent
    setup exits 3 and installs nothing.
  - [02](../verification/phase3/windows-package/02-folder.png): the folder (here `C:\Programs\iwannaread`;
    the default is `%LOCALAPPDATA%\Programs\iwannaread`).
  - [03](../verification/phase3/windows-package/03-options.png): the two options, off.
  - [04](../verification/phase3/windows-package/04-finish.png): done; "Start iwannaread" started
    `iwannaread.exe run`, which began its first-run model download (the process list in the log).
  - [05](../verification/phase3/windows-package/05-uninstall.png) and
    [06](../verification/phase3/windows-package/06-keep-data.png): the uninstaller, and its question about the
    user's data, No by default. The folder was gone afterwards.
- **On GitHub's windows-2025 runner**, `.github/workflows/windows-package.yml` (build on Windows with MSVC,
  pack on Linux with the flake's NSIS, test on a fresh Windows runner with
  `scripts/packaging/windows-test.ps1`): the same steps as under Wine plus the running overlay asked to quit
  by the upgrade, `iwannaread --version`, `probe` and `--credits` through the new PATH (`iwannaread.com`
  found by PATHEXT), file version resources and the icon, no Visual C++ runtime import in our programs, the
  EstimatedSize, nothing under HKLM, a saved key removed by `/REMOVEDATA` and another program's kept, the
  user's uninstall entries and PATH exactly as before, and the portable zip. It publishes nothing; the
  packages are the run's artifacts for 7 days. Run 50678914167 passed 44 of 44 checks (the evidence artifact:
  the file lists, the registry values, `probe`'s JSON and the overlay's log). The run before it, 50677117520,
  failed 2 checks through a bug in the test script itself: its `Check` helper named a parameter `$text`,
  which hid the program output the checks compare.
- `crates/cli`: unit tests for the PATH edits (a 15,000-character PATH, quotes, case, trailing `\`), the
  runtime version compare and the fonts (Linux and under Wine).

**The signed files:** the 0.2.0 candidate, whose signatures, sums and unchanged program bytes are in
[signed-0.2.0.txt](../verification/phase3/windows-package/signed-0.2.0.txt), and whose signed setup passes the Wine test
([wine-test-0.2.0.txt](../verification/phase3/windows-package/wine-test-0.2.0.txt), 51 of 51). Its programs were built with
MSVC on a PC, not by the workflow. The machine's paths are kept out of such a build with `--remap-path-prefix`
(the source tree, `.cargo`, `.rustup`) and `/PDBALTPATH:%_PDB%`.

## Release steps

Each publishing step needs the maintainer's yes (docs/phase2/packaging.md "Release steps").

1. Run `windows-package` on the release commit (Actions, "Run workflow", or `gh workflow run
   windows-package.yml --ref <tag>`), and read its evidence artifact.
2. Download its `windows-programs` artifact, sign and pack it ("Signing" above), check the signatures, write
   `SHA256SUMS`, and add the setup, the zip and the sums to the GitHub release next to the Linux files. The
   workflow's own `windows-packages` are the same programs unsigned: never publish those.
3. Not done, each the maintainer's: **signing in the workflow** (an Azure app registration that lets in this
   repository's release environment, with the signer role on the one certificate profile; then no PC is needed and
   the runner tests the signed files); **winget** (a manifest pull request to
   `microsoft/winget-pkgs` naming the setup's URL and sha256, `InstallerType: nullsoft`, `Scope: user`, a
   dependency on `Microsoft.VCRedist.2015+.x64`; SmartScreen still applies); the
   **Microsoft Store** (a Partner Center developer account in the company's name, whose fee is on Microsoft's page,
   and an MSIX or a signed setup); and the **runtime question** of decision 0006.

## Not checked

- SmartScreen, Defender and the Apps & features window on a desktop someone uses: the runner's files carry no
  download mark, so SmartScreen never looked at them.
- Windows on ARM (x64 emulation), Windows 10 before 1903, a non-English Windows, a user folder with
  non-ASCII letters, roaming profiles.
- A machine with a runtime between 14.44 and 14.51 starting llama-server.
- Installing over a 0.1.0 installed by hand into a folder setup did not make.
