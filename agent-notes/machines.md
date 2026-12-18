# Machines and VMs
Read before working in the KDE or Fedora VM, on a real KDE desktop, or on a Windows or Mac test machine. A person's own machines are theirs: AGENTS.md rule 8.

## KDE Plasma VM

`scripts/vm/kde/`; there is no KDE machine. `run.sh build|start|wait|ssh|fetch|stop`:
- The guest is NixOS with Plasma 6, built from the flake (`nixosConfigurations.kde-test-vm`). QEMU runs headless: a virtio GPU and no host window. SSH is on 127.0.0.1:2223, with a key in `.cache/vm/kde/`.
- The guest mounts the host's `/nix/store` and the repository (read-only, at `/repo`), so dev-shell binaries run unchanged. Source `.cache/vm/kde/devenv.sh` (the dev shell's `LD_LIBRARY_PATH` and fonts; make it with `nix develop -c` on the host), set `IWR_LIVE_STATE` to a guest path, and `fetch` the results out.
- The VM's `/repo` is the main checkout. To test from a worktree, point `sharedDirectories.repo.source` in `configuration.nix` at it, rebuild, and change it back before committing.
- Run: `IWR_LIVE=1 IWR_LIVE_DESK=kde IWR_LIVE_STATE=/tmp/s scripts/e2e/pipeline-live.sh /tmp/out/x vn`. KWin composites with OpenGL on llvmpipe, which the ScreenCast portal needs.
- KWin scripts print through `console.log` to the user journal. The guest turns on the `kwin_scripting` debug category for that.
- Capture-card and console runs in this VM: agent-notes/capture.md "Capture cards (V4L2)", "The whole console path".

## Fedora 44 KDE VM

`scripts/vm/fedora/`; Fedora KDE is the real-hardware reference; report `docs/phase2/fedora.md`. `run.sh image|create|start|provision|login|wait|ssh|shot|type|key|click|fetch|stop`:
- **Built from Fedora's images.** Fedora 44 Cloud Base, checked against the signed `CHECKSUM`. `provision.sh` makes it the KDE edition: the `@kde-desktop-environment` group, `fedora-release-kde` and `plasma-welcome-fedora`, then firewalld reinstalled so `VARIANT_ID=kde` gives it the FedoraWorkstation zone (1025–65535 open).
- **Ports:** SSH on 127.0.0.1:2224 (key in `.cache/vm/fedora/id`); 127.0.0.1:47616 reaches the phone view's 47615 through firewalld.
- **Login:** Fedora 44 KDE uses Plasma Login Manager, not SDDM, and its first-boot wizard (`plasma-setup`) runs until `/etc/plasma-setup-done` exists. Log in with `run.sh login`, which types the password. That unlocks `ksecretd`, the keyring; autologin would leave it locked. The session's socket is `wayland-0` or `wayland-1` (the login screen's KWin can still hold `wayland-0`): `wait` and `ssh` use whichever exists, so never hard-code it in a guest command.
- **Input and screenshots go through QMP** (`.cache/vm/fedora/qmp.sock`):
  - `shot` is the display as shown, and works before login;
  - `type` reads stdin, so a key never sits in argv;
  - `key alt+shift+a`, and `click X Y` on the 1280×800 tablet.
- **Test tools only:** the guest mounts the host's `/nix/store` and the repo (9p, read-only, SELinux `usr_t`). Give the dev shell's `LD_LIBRARY_PATH` only to tools from there (`tools` in `console.sh`): Fedora's own `flatpak` and `spectacle` break with it.
- **SSH:** background processes started over `ssh` must be fully detached (`setsid`, all three streams redirected), or the session never returns. Record their PIDs to kill them later.
- **A fresh first start:**
  - KDE asks only about shortcuts it has not seen. Forget them with `busctl --user call org.kde.kglobalaccel /kglobalaccel org.kde.KGlobalAccel unregister ss com.lightningstudiosoft.iwannaread <action>`.
  - The app's keyring items: `SearchItems 'a{ss}' 1 service iwannaread` on `org.freedesktop.secrets`.
  - **`secret-tool search` prints the secret.** The VM's keyring can hold a key an earlier run typed from `.env`: count with `secret-tool search --all service iwannaread | grep -c '^label'`, clear with `secret-tool clear service iwannaread` (needs the logged-in session; before login it says "The name is not activatable").
  - The rename (docs/decisions/0005): `unregister` leaves the component's group (`[<app id>]`, `_k_friendly_name`) in `kglobalshortcutsrc`, so only a never-started id counts 0 there. `scripts/vm/fedora/id-move.sh OUT` plays old id to new id (agent-notes/packaging.md).
- **Runs:** `nix develop -c scripts/vm/fedora/first-start.sh OUT` plays a first start (38 checks; it types the key from `.env`). The download lasts 6–10 s, so it keeps a download shot only when a pixel probe finds the bar in it (`download_bar_is_drawn`). The guest sees the checkout at `/repo` over 9p, so `.cache/vm/kde/{bin/iwannaread,bin/iwr-hdmi-sim,devenv.sh}` and `.cache/screens/real-game/*.jpg` must be real files in the worktree it runs from (a worktree has none of them; symlinks to the host do not resolve in the guest): the script checks first. Mirror shots with the game's art go to `.cache/vm/fedora/out/art/`, never the repo. `IWR_APP=flatpak console.sh` runs the console test against the installed Flatpak.
- **Its USB keyboard (`1-1`)** can be fixed for real by the card-trouble Fix, through the KDE prompt (the VM user's test password; agent-notes/app.md "Card trouble in the overlay").
- **`grep -c … | grep -qx 0` fails under `pipefail`** when the count is 0, because `grep -c` exits 1. Use `grep -q`.

## Real KDE desktops

A real Plasma session is someone's desktop: use it only when the person you work for says so for that task, read only the app's files, and keep screenshots of it under `.cache/`, never committed. Hardware and games show up in logs, so scrub them (AGENTS.md rule 4).
- **Never call a desktop's internal D-Bus API on a live session before the same call has worked in a VM.** One malformed `setForeignShortcutKeys` crashed KWin.
- **KGlobalAccel's key sequences are four ints.** `setForeignShortcutKeys 'asa(ai)' 4 <component> <action> <component name> <action name> 1 4 <key> 0 0 0`, where Alt+Shift+A is 167772225 (`Qt::AltModifier | Qt::ShiftModifier | Qt::Key_A`). KF6 reads exactly four ints from each `(ai)`; a shorter array makes libdbus abort, which takes KWin down.
- **KDE keeps a shortcut it has seen with no key** (`kglobalshortcutsrc`: `toggle-arrange=none,Alt+Shift+A,…`) when its first dialog was not accepted, and never asks again. The app names such shortcuts in Settings.
- **An AMD USB controller (1022:15b7) can break in runtime power saving** ("Controller Save State failed -110", runtime status `error`) and a capture card on it answers EBUSY. `packaging/iwannaread-usb-power-fix <port>` (root) keeps card and controller awake in udev rules; the app offers it as Settings' Fix. A rebind leaves the PCI runtime status reading `error`, so never judge the fix by that alone.
- **Start the app with the Plasma session's environment,** as the launcher does: `scripts/remote/restart-in-session.sh` (copy it over, run it with `bash`).
- **The grip once stopped taking clicks**, probably after the screen locked itself (no press counted, input region set, no output change). `scripts/vm/fedora/lock-test.sh` (lock, screens off and on, unlock, real clicks) and `seat-test.sh` (USB keyboard and pointer out and back, VM started with `IWR_VM_HOTPLUG=1`) did not reproduce it. `restart-in-session.sh --wayland-trace` keeps the seat and pointer messages for the next time.
- **Record a card for replays** with `scripts/replay/v4l2-record.py DEVICE OUTDIR SECONDS` (MJPEG frames as JPEG files; stop the app first, the card has one reader). Keep recordings under `.cache/`: they are the game's art. Replaying them: agent-notes/pipeline.md "Debugging reads".
- A local translation model there: agent-notes/pipeline.md "OpenRouter and local models".

## Windows test machine

Native Windows runs (MSVC cargo, the Win32 overlay spikes) need a Windows PC reachable over SSH. Scripts read it from `IWR_WIN_HOST` (`user@host`); never write an address into the repo. It is somebody's desktop: ask first, and leave nothing running.
- **Monitors change** (cabling, GPU assignment), so never assume an index: read the list each run (`iwr-w32-probe monitors`, logged in `checks.txt`).
- **Caps for a daily machine:** at most 8 build jobs and 4 test threads (`scripts/windows/cargo.ps1` sets `CARGO_BUILD_JOBS=8`, `RUST_TEST_THREADS=4`), one cargo or test process at a time, never a loop that starts processes (a PowerShell loop once started thousands; PowerShell variables are case-insensitive, so `$k` and `$K` are one variable). Check free memory first (`systeminfo | find "Available"`). `scripts/windows/sync.sh` refuses with less than 8 GB free (`IWR_WIN_MIN_FREE_MB`, exit 75): try later rather than lowering it.
- **Workspace:** `scripts/windows/sync.sh` copies the tree to `~/iwannaread-test`, replacing everything there but `target` and `.cache` (a file another branch had added once broke a build there); the spikes use `~/iwannaread-s6` and `~/iwannaread-test/.cache/s7-run` (`spikes/win32-overlay/scripts/windows.sh`, `spikes/s7-win32-iced/scripts/windows.sh`: they stage programs there so a rebuild never overwrites a running `.exe`). Touch nothing else on the machine.
- **PresentMon** 2.6.0 (the console exe only, pinned by sha256, no install; `spikes/s7-win32-iced/scripts/presentmon.sh` fetches and checks it) runs unelevated from the desktop task (Performance Log Users). Its CSV starts with a UTF-8 BOM, so strip it before matching the header. Pass `--process_name` for each of the test's processes, and start it with `CreateNoWindow`: a console window over the game would itself force composition.
- A test game on a monitor other than the primary needs a position: winit opens windows on the primary and scales a logical position by the primary's DPI (`iwr-novel --position X,Y --fullscreen`; `presentmon.ps1` computes it).
- **Rust:** use the machine's rustup with the dev shell's version added (`rustup toolchain install 1.99 --profile minimal`); never change the default toolchain and never run `rustup self update` (it fails on the locked `rustup.exe`). Visual Studio supplies the MSVC linker.
- **The rustup proxies in `.cargo\bin` are symlinks that an SSH session cannot traverse** ("untrusted mount point", os error 448). Call the toolchain's own `cargo.exe`, with `RUSTC`/`RUSTDOC` pointing into it, as `scripts/windows/cargo.ps1` does.
- **Programs started over SSH run in session 0, which has no desktop:** windows there are invisible and screen captures read a 1024×768 dummy. Anything that needs the desktop goes through `spikes/win32-overlay/scripts/windows-session.ps1`: a one-shot scheduled task (`/IT`, the logged-in user) that starts the script through `wscript` with no console window, and waits for a done file.
- **Another program may use the desktop** (an editor, another agent): its input resets the idle clock, so `windows-desktop.ps1` can refuse for hours, and its window may cover a monitor. Pass `-Force` only with the person's yes for that run; never move or close their windows, and check the game logs for input the test didn't send.
- **Desktop runs** check first that nobody used the machine for 60 s (`iwr-w32-probe idle`), cover the monitors only for the test (about two minutes), and inject input only through `iwr-w32-probe input`, which refuses to click anything but the test's own windows or to type unless one of them is in the foreground. A program started from the scheduled task may not take the foreground itself (Windows' foreground lock): the test game raises itself with `SetWindowPos(HWND_TOP, SWP_NOACTIVATE)`, and a guarded click gives it the foreground. The driver clicks and captures nothing until `iwr-w32-probe covered` says the test's windows are all that shows on the monitor's work area.
- **Logs and evidence never name other windows.** `windows.sh` replaces every window that is not the test's with a placeholder and refuses to finish if a foreign title survives; guard refusals say only "not one of the spike's programs". Keep raw runs under `.cache/`; look at each capture before committing it.
- PowerShell 5.1 gotchas: `,` binds tighter than `-` (`@($a - 1, $b)` is an array subtraction: wrap each element in parentheses); `*>` writes UTF-16 (redirect through `cmd /c` for UTF-8 logs); a GUI-subsystem `.exe` called with `&` does not wait (use `Process.Start` and `WaitForExit`); `Start-Process` asks for `SW_SHOWNORMAL`, which applies to a program's first `ShowWindow`.
- Reports: `docs/spikes/S6-win32-windows.md`, `docs/spikes/S7-win32-iced.md`.

## Mac test machine

Native macOS runs need a Mac reachable over SSH (`IWR_MAC_HOST=user@host`; never write an address into the repo), with rustup and Xcode, and no Nix or Homebrew needed. Work only in `~/iwannaread-phase0`.
- Copy code with `git archive HEAD | ssh … tar -x`, or use `scripts/mac/sync.sh build` or `… test --workspace` (the committed tree, replacing everything in `~/iwannaread-phase0/current` but `target` and `.cache`, detached on the Mac, 6 jobs at low priority under `caffeinate -i`). A 10-job build once took the load to 190 and SSH then timed out for hours while the Mac still answered ARP: most likely asleep. If SSH times out, ask the person to wake it; never retry in a loop. Other sessions may run their own builds there: leave them alone.
- The login shell is zsh, which has no `PIPESTATUS`, so run scripts with `bash script.sh`. Fonts for the snapshot test are in `~/iwannaread-phase0/.fonts`.
- **Test windows and captures need the person's yes for that run.** Open only the test's windows, close them after, and keep only them in committed captures (grey out the rest, as `collect.sh` does).
- **Privacy grants (TCC).** Injecting input and taking screenshots need Accessibility and Screen Recording, which belong to the *responsible* process. Anything started over SSH answers to sshd, which has neither. Start an app bundle with `open` (the S6 harness's `IWR S6 Runner.app`, `spikes/appkit-overlay/scripts/mac.sh`); the user grants it once, and rebuilding it (`build.sh --force-runner`) drops the grants. Window properties (level, collection behaviour, `ignoresMouseEvents`, `canBecomeKey`) need no grant, even over SSH.
- **macOS 26 asks a second time before the first capture** ("requesting to bypass the system private window picker"); until the user clicks Allow, its full-screen shield blocks every click. Trigger one capture while the user is at the Mac, before an unattended run.
- **The Dock keeps a full-screen, click-through window at layer 20.** `CGWindowList` lists it above every app window, but the window server routes clicks through it (`NSWindow.windowNumber(at:)`). A click guard built on the window list must skip the Dock (S6's `run.sh` does).
- **Captures of a window include what is behind its rounded corners.** `spikes/appkit-overlay/scripts/collect.sh` greys out everything outside the test window; do the same for any new Mac capture.
- **Never test on a locked session.** The lock screen covers everything, and `CGWindowList` reports every window scaled by 0.9 about the screen centre. `run.sh` refuses to run then.
- The Mac's address can change; the router answers ARP for stale addresses, so a refused connection may mean the address is wrong.
- Crates that compile C (bundled rusqlite, `ring`) can't be `cargo check`ed for darwin from Linux; use the Mac (agent-notes/wine.md "Tests that fail only elsewhere").
