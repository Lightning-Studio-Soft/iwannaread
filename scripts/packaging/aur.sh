#!/usr/bin/env bash
# The AUR package (packaging/aur/PKGBUILD) in an Arch Linux VM from Arch's
# cloud image (scripts/vm/distro/run.sh arch): makepkg from source, namcap,
# install, translate the mini game on headless sway, uninstall. Also runs the
# AppImage there, on Wayland. Results in OUT (docs/phase2/packaging.md "AUR").
#
#   scripts/packaging/aur.sh up                # a fresh VM, updated, with base-devel, namcap and the test session's tools
#   scripts/packaging/aur.sh build OUT         # makepkg (as an AUR user would), .SRCINFO, namcap on PKGBUILD and package
#   scripts/packaging/aur.sh run OUT pkg|appimage   # install (pkg) and translate on headless sway; pkg is removed after
#   scripts/packaging/aur.sh local-ai OUT      # Local AI "Run by iwannaread" with Arch's llama-server (after run OUT pkg, which removes the package: install it again first)
#   scripts/packaging/aur.sh down
#
# The repository is private and has no v0.1.0 tag yet, so the test copies a
# clone of this checkout's HEAD into the VM, tags it v0.1.0 there, and points
# the PKGBUILD's git source at it (the only change, made to a copy).
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
vm() { "$root/scripts/vm/distro/run.sh" arch "$@"; }
native=$root/.cache/packaging/native
case ${1:?up|build|run|local-ai|down} in
up)
  vm create
  vm start
  vm wait
  vm ssh 'cloud-init status --wait >/dev/null 2>&1; sudo pacman -Syu --noconfirm --needed base-devel git namcap \
    sway grim jq mesa vulkan-swrast fuse3 >/dev/null && pacman -Q linux glibc sway mesa namcap pacman'
  ;;
build)
  out=$(realpath -m "${2:?out dir}"); mkdir -p "$out"
  src=$root/.cache/packaging/aur-src
  rm -rf "$src" && mkdir -p "$src"
  git clone -q --bare "$root" "$src/iwannaread.git"
  git -C "$src/iwannaread.git" tag v0.1.0 "$(git -C "$root" rev-parse HEAD)"
  git -C "$root" rev-parse HEAD >"$out/arch-aur-commit.txt"
  vm ssh 'rm -rf ~/iwannaread.git ~/pkg && mkdir -p ~/pkg'
  vm put "$src/iwannaread.git" /home/tester
  vm put "$root/packaging/aur/PKGBUILD" /home/tester/pkg
  vm ssh "sed -i 's|^source=(\"\$pkgname::git+\$url.git#tag=v\$pkgver\"|source=(\"\$pkgname::git+file:///home/tester/iwannaread.git#tag=v\$pkgver\"|' ~/pkg/PKGBUILD"
  vm put "$root/packaging/aur/PKGBUILD" /home/tester/orig
  vm ssh 'cd ~/pkg && diff ~/orig/PKGBUILD PKGBUILD' >"$out/arch-aur-pkgbuild-test-diff.txt" 2>&1 || true
  start=$(date +%s)
  vm ssh 'cd ~/pkg && MAKEFLAGS=-j6 CARGO_BUILD_JOBS=6 makepkg -s --noconfirm 2>&1 | tail -n 25' >"$out/arch-aur-makepkg.txt" 2>&1
  echo "makepkg seconds: $(($(date +%s) - start))" >>"$out/arch-aur-makepkg.txt"
  vm ssh 'cd ~/orig && makepkg --printsrcinfo' >"$out/arch-aur-SRCINFO.txt"
  vm ssh 'cd ~/orig && echo "== namcap PKGBUILD"; namcap PKGBUILD; cd ~/pkg && echo "== namcap package"; namcap -i *.pkg.tar.zst; echo "== package"; ls -l *.pkg.tar.zst; pacman -Qip *.pkg.tar.zst' >"$out/arch-aur-namcap.txt" 2>&1
  cat "$out/arch-aur-namcap.txt"
  ;;
run)
  out=$(realpath -m "${2:?out dir}"); kind=${3:?pkg|appimage}; mkdir -p "$out"
  p=$out/arch-$kind
  g=/home/tester/test-$kind
  vm ssh "rm -rf $g ~/.local/share/iwannaread ~/.config/iwannaread; mkdir -p $g"
  vm put "$native/tools" /home/tester
  if [ "$kind" = pkg ]; then
    vm ssh 'sudo pacman -U --noconfirm ~/pkg/iwannaread-*.pkg.tar.zst' >"$p-install.txt" 2>&1
    vm ssh 'pacman -Qi iwannaread; pacman -Ql iwannaread' >"$p-installed.txt"
    app=iwannaread
  else
    img=$(ls "$native"/iwannaread-*-x86_64.AppImage)
    vm put "$img" /home/tester
    app="/home/tester/$(basename "$img")"
    vm ssh "chmod +x $app; pacman -Q iwannaread noto-fonts-cjk 2>&1 || true" >"$p-clean.txt"
  fi
  # Headless sway (pixman renderer: the VM's GPU has no 3D), its own runtime dir.
  vm ssh "pkill -x sway; sleep 1; rm -rf /tmp/rt; mkdir -p -m 700 /tmp/rt; printf 'output HEADLESS-1 resolution 1280x800\ndefault_border none\n' >$g/sway.conf; \
    cd $g; XDG_RUNTIME_DIR=/tmp/rt WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 \
    setsid sway -c $g/sway.conf </dev/null >$g/sway.log 2>&1 &"
  sleep 4
  env_='export XDG_RUNTIME_DIR=/tmp/rt WAYLAND_DISPLAY=wayland-1 SWAYSOCK=$(ls /tmp/rt/sway-ipc.*.sock | head -1);'
  vm ssh "$env_ cd $g; setsid ~/tools/iwr-novel --autoplay --hold 15000 --auto-delay 6000 --font ~/tools/NotoSansCJK-Regular.ttc \
    --title iwr-novel-test --log $g/game.jsonl </dev/null >$g/game.stderr 2>&1 &"
  for _ in $(seq 30); do vm ssh "grep -q '\"event\":\"screen\"' $g/game.jsonl" 2>/dev/null && break; sleep 1; done
  vm ssh "$env_ swaymsg '[title=\"^iwr-novel-test\$\"] fullscreen enable'" >/dev/null || true
  vm ssh "$env_ cd $g; IWR_NO_SETUP=1 IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 setsid $app run --window iwr-novel-test --translator opus-mt --tm off \
    --log $g/pipeline.jsonl --overlay-log $g/overlay.jsonl </dev/null >$g/app.stderr 2>&1 &"
  sleep 3
  vm ssh "$env_ grim $g/01-first-start.png" || true
  for _ in $(seq 300); do vm ssh "grep -q '\"event\":\"translation\"' $g/pipeline.jsonl" 2>/dev/null && break; sleep 1; done
  sleep 2
  vm ssh "$env_ grim $g/02-first-line.png"
  for _ in $(seq 120); do vm ssh "[ \$(grep -c '\"event\":\"translation\"' $g/pipeline.jsonl) -ge 3 ]" 2>/dev/null && break; sleep 1; done
  vm ssh "$env_ grim $g/03-line-3.png"
  vm ssh "pid=\$(pgrep -x iwannaread | head -1); echo pid=\$pid; tr '\0' '\n' </proc/\$pid/environ | grep -E '^(IWR_FONT|APPDIR|APPIMAGE)'; \
    awk '{print \$6}' /proc/\$pid/maps | grep '\.so' | sort -u" >"$p-loaded.txt" 2>&1 || true
  vm ssh "$env_ $app ctl status" >"$p-status.json" 2>&1 || true
  vm ssh "$env_ $app ctl quit; sleep 2; pkill -x iwr-novel; pkill -x sway; true"
  vm ssh 'ls -la ~/.local/share/iwannaread/models; du -sh ~/.local/share/iwannaread/models' >"$p-models.txt" 2>&1 || true
  vm fetch "$g" "$out/arch-$kind-guest"
  if [ "$kind" = pkg ]; then
    vm ssh 'sudo pacman -Rns --noconfirm iwannaread' >"$p-remove.txt" 2>&1
    vm ssh 'pacman -Q iwannaread 2>&1; ls /usr/lib/iwannaread /usr/bin/iwannaread /usr/share/applications/com.lightningstudiosoft.iwannaread.desktop 2>&1' >"$p-after-remove.txt" || true
  fi
  echo "translations: $(grep -c '"event":"translation"' "$out/arch-$kind-guest/pipeline.jsonl" || true)"
  ;;
local-ai)
  # "Run by iwannaread" with Arch's own llama-server (llama-cpp + ggml-vulkan, dependencies of the package),
  # the installed package, on headless sway (docs/phase2/local-ai.md "Part 3"): 1. as it is (the VM has no
  # graphics card: a model that is not Hy-MT3 1.8B is refused with the reason from llama-server's own --list-devices); 2. with a faked device
  # list, the real server runs the model on Mesa's software Vulkan and translates the mini novel.
  out=$(realpath -m "${2:?out dir}"); mkdir -p "$out"
  p=$out/arch-local-ai
  g=/home/tester/test-la
  gguf=${IWR_LA_GGUF:-$root/.cache/models/unsloth__Qwen3-0.6B-GGUF/Qwen3-0.6B-Q4_K_M.gguf}
  app=iwannaread
  vm ssh 'pacman -Q iwannaread >/dev/null 2>&1 || sudo pacman -U --noconfirm ~/pkg/iwannaread-*.pkg.tar.zst' >"$p-install.txt" 2>&1
  vm ssh "rm -rf $g ~/.local/share/iwannaread/local ~/.config/iwannaread; mkdir -p $g ~/.local/share/iwannaread/local"
  vm put "$native/tools" /home/tester
  vm put "$gguf" /home/tester/.local/share/iwannaread/local
  model=/home/tester/.local/share/iwannaread/local/$(basename "$gguf")
  mname=$(basename "$gguf" .gguf) # the translator field of a translation is the model name
  vm ssh 'pacman -Q iwannaread llama-cpp ggml ggml-vulkan; command -v llama-server; llama-server --version 2>&1 | head -2; llama-server --list-devices 2>&1 | head -5' >"$p-installed.txt" 2>&1 || true
  vm ssh "pkill -x sway; sleep 1; rm -rf /tmp/rt; mkdir -p -m 700 /tmp/rt; printf 'output HEADLESS-1 resolution 1280x800\ndefault_border none\n' >$g/sway.conf; \
    cd $g; XDG_RUNTIME_DIR=/tmp/rt WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 \
    setsid sway -c $g/sway.conf </dev/null >$g/sway.log 2>&1 &"
  sleep 4
  env_='export XDG_RUNTIME_DIR=/tmp/rt WAYLAND_DISPLAY=wayland-1 SWAYSOCK=$(ls /tmp/rt/sway-ipc.*.sock | head -1);'
  vm ssh "$env_ cd $g; setsid ~/tools/iwr-novel --autoplay --hold 15000 --auto-delay 6000 --font ~/tools/NotoSansCJK-Regular.ttc \
    --title iwr-novel-test --log $g/game.jsonl </dev/null >$g/game.stderr 2>&1 &"
  for _ in $(seq 30); do vm ssh "grep -q '\"event\":\"screen\"' $g/game.jsonl" 2>/dev/null && break; sleep 1; done
  vm ssh "$env_ swaymsg '[title=\"^iwr-novel-test\$\"] fullscreen enable'" >/dev/null || true
  la() { vm ssh "$env_ $app ctl status" | jq -r "$1"; }
  start_app() { # start_app TAG [ENV...]
    local tag=$1; shift
    vm ssh "$env_ cd $g; $* IWR_NO_SETUP=1 IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 setsid $app run --window iwr-novel-test --tm off \
      --log $g/pipeline-$tag.jsonl --overlay-log $g/overlay-$tag.jsonl </dev/null >$g/app-$tag.stderr 2>&1 &"
    for _ in $(seq 120); do vm ssh "$env_ $app ctl status" >/dev/null 2>&1 && break; sleep 1; done
  }
  stop_app() { vm ssh "$env_ $app ctl quit; sleep 2; pgrep -x llama-server && echo 'llama-server still running' || echo 'no llama-server left'"; }
  start_app real
  vm ssh "$env_ $app ctl setting engine local-ai; $app ctl setting local-way managed; $app ctl setting local-model $model" >/dev/null
  for _ in $(seq 60); do [ "$(la '.local_ai.phase')" = failed ] && break; sleep 1; done
  la '.local_ai' >"$p-1-real-status.json"
  vm ssh "$env_ grim $g/1-unavailable.png" || true
  stop_app >"$p-1-quit.txt" 2>&1
  vm ssh "printf 'Available devices:\n  Vulkan0: Test Card (RADV FAKE) (16000 MiB, 15000 MiB free)\n' >$g/devices.txt"
  start_app fake "IWR_LOCAL_AI_DEVICES=$g/devices.txt"
  for _ in $(seq 120); do [ "$(la '.local_ai.phase')" = ready ] && break; sleep 2; done
  la '.local_ai' >"$p-2-fake-status.json"
  vm ssh "pid=\$(pgrep -x llama-server | head -1); echo pid=\$pid; readlink /proc/\$pid/exe; tr '\0' ' ' </proc/\$pid/cmdline; echo; \
    awk '{print \$6}' /proc/\$pid/maps | grep -E 'libggml|libllama|libvulkan|libmtmd|vulkan_lvp' | sort -u" >"$p-2-server.txt" 2>&1 || true
  for _ in $(seq 300); do vm ssh "grep '\"event\":\"translation\"' $g/pipeline-fake.jsonl | grep -q '\"translator\":\"$mname\"'" 2>/dev/null && break; sleep 2; done
  for _ in $(seq 150); do vm ssh "[ \$(grep '\"event\":\"translation\"' $g/pipeline-fake.jsonl | grep -c '\"translator\":\"$mname\"') -ge 3 ]" 2>/dev/null && break; sleep 2; done
  vm ssh "$env_ grim $g/2-translated.png" || true
  la '.local_ai' >"$p-2-fake-status-after.json"
  stop_app >"$p-2-quit.txt" 2>&1
  vm ssh "pkill -x iwr-novel; pkill -x sway; true"
  vm fetch "$g" "$out/arch-local-ai-guest"
  echo "translations by the model: $(grep '"event":"translation"' "$out/arch-local-ai-guest/pipeline-fake.jsonl" | grep -c "\"translator\":\"$mname\"" || true)"
  ;;
down) vm stop ;;
*) echo "usage: $0 up|build OUT|run OUT pkg|appimage|local-ai OUT|down" >&2; exit 2 ;;
esac
