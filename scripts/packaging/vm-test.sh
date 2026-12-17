#!/usr/bin/env bash
# The native packages on a clean desktop in a VM (docs/phase2/packaging.md):
# Ubuntu 24.04 with Xfce on X11 (lightdm logs `tester` in), built from Ubuntu's
# cloud image by scripts/vm/distro/run.sh. Run from the host; screenshots are
# the VM's screen as shown (QMP).
#
#   scripts/packaging/vm-test.sh provision              # Xfce, Mesa, PipeWire; reboots into the desktop
#   scripts/packaging/vm-test.sh appimage <out>         # the AppImage: start, first-run download, translate
#   scripts/packaging/vm-test.sh deb <out>              # apt install the .deb, run it the same way, apt remove it
#   scripts/packaging/vm-test.sh local-ai deb|appimage <out>   # Local AI "Run by iwannaread" with the installed package's llama-server (after deb or appimage)
#
# Inputs from scripts/packaging/native.sh: .cache/packaging/native/{*.deb,*.AppImage,tools/}.
# The app is started as from a terminal in the session, with the mini game
# iwr-novel (autoplay) as the game, and the offline translator.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
distro=${IWR_VM_DISTRO:-noble}
vm() { "$root/scripts/vm/distro/run.sh" "$distro" "$@"; }
native=$root/.cache/packaging/native
sess='export DISPLAY=:0 XAUTHORITY=$HOME/.Xauthority XDG_RUNTIME_DIR=/run/user/$(id -u) DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u)/bus;'
wait_for() { # wait_for SECONDS GUEST-CONDITION
  local n=$1 i; shift
  for i in $(seq "$n"); do vm ssh "$*" >/dev/null 2>&1 && return 0; sleep 1; done
  return 1
}
case ${1:?provision|appimage|deb|local-ai} in
provision)
  vm ssh 'sudo DEBIAN_FRONTEND=noninteractive apt-get update -q && sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends \
    xfce4 xfce4-terminal lightdm lightdm-gtk-greeter xserver-xorg-core xserver-xorg-input-libinput \
    dbus-x11 dbus-user-session mesa-vulkan-drivers libgl1-mesa-dri libegl-mesa0 pipewire wireplumber \
    fuse3 xdotool x11-utils jq libxkbcommon-x11-0 && \
    printf "[Seat:*]\nautologin-user=tester\nautologin-session=xfce\n" | sudo tee /etc/lightdm/lightdm.conf.d/50-autologin.conf >/dev/null && \
    sudo systemctl set-default graphical.target' 2>&1 | tail -n 3
  vm ssh 'dpkg-query -W -f "\${Package} \${Version}\n" xfce4 xfwm4 lightdm xserver-xorg-core mesa-vulkan-drivers libgl1-mesa-dri pipewire fuse3 libc6' >"$root/.cache/vm/$distro/desktop-packages.txt"
  vm ssh 'sudo systemctl reboot' || true
  sleep 15
  vm wait
  wait_for 120 'test -S /tmp/.X11-unix/X0 && pgrep -x xfwm4' && echo "Xfce is up"
  ;;
appimage | deb)
  kind=$1
  out=$(realpath -m "${2:?out dir}")
  mkdir -p "$out"
  p=$out/$distro-$kind
  g=/home/tester/test-$kind
  vm ssh "rm -rf $g ~/.local/share/iwannaread ~/.config/iwannaread ~/.cache/iwannaread; mkdir -p $g ~/tools"
  vm put "$native/tools" /home/tester
  vm ssh 'free -m | sed -n 2p; cat /proc/loadavg' >"$p-vm-load.txt"
  if [ "$kind" = appimage ]; then
    img=$(ls "$native"/iwannaread-*-x86_64.AppImage)
    vm put "$img" /home/tester
    app="/home/tester/$(basename "$img")"
    vm ssh "chmod +x $app"
    # Clean: no Noto CJK and no ONNX Runtime on the system.
    vm ssh 'dpkg -l | grep -E "fonts-noto-cjk|onnxruntime|iwannaread" || echo "none of fonts-noto-cjk, onnxruntime, iwannaread installed"' >"$p-clean.txt"
  else
    deb=$(ls "$native"/iwannaread_*_amd64.deb)
    vm put "$deb" /home/tester
    vm ssh "sudo DEBIAN_FRONTEND=noninteractive apt-get install -y /home/tester/$(basename "$deb")" >"$p-install.txt" 2>&1
    vm ssh 'dpkg -s iwannaread; dpkg -L iwannaread' >"$p-installed.txt"
    app=iwannaread
  fi
  vm ssh 'ls /usr/share/applications/com.lightningstudiosoft.iwannaread.desktop 2>&1' >"$p-desktop-entry.txt" || true
  vm shot "$p-00-desktop.png"
  # The game, then the app, both detached from the SSH session.
  vm ssh "$sess cd $g; setsid ~/tools/iwr-novel --autoplay --hold 15000 --auto-delay 6000 --size 1280x800 \
    --font ~/tools/NotoSansCJK-Regular.ttc --title iwr-novel-test --log $g/game.jsonl </dev/null >$g/game.stderr 2>&1 &"
  wait_for 30 "grep -q '\"event\":\"screen\"' $g/game.jsonl"  || { echo "the game did not start: $(vm ssh tail -n 3 $g/game.stderr)"; exit 1; }
  vm ssh "$sess xdotool search --name '^iwr-novel-test\$' windowmove 0 0 windowsize 1280 800" || true
  sleep 2
  vm ssh "$sess cd $g; IWR_NO_SETUP=1 IWR_NO_HOTKEYS=1 setsid $app run --window iwr-novel-test --translator opus-mt --tm off \
    --log $g/pipeline.jsonl --overlay-log $g/overlay.jsonl </dev/null >$g/app.stderr 2>&1 & echo \$! >$g/app.pid"
  # The first start downloads the models (the overlay shows the progress).
  sleep 3
  vm shot "$p-01-first-start.png"
  wait_for 300 "grep -q '\"event\":\"translation\"' $g/pipeline.jsonl" || echo "no translation yet"
  sleep 2
  vm shot "$p-02-first-line.png"
  wait_for 120 "[ \$(grep -c '\"event\":\"translation\"' $g/pipeline.jsonl) -ge 3 ]" || true
  sleep 1
  vm shot "$p-03-line-3.png"
  # What the running app loaded, and from where (host Mesa/Vulkan, bundled ONNX Runtime).
  vm ssh "pid=\$(pgrep -x iwannaread | head -1); echo pid=\$pid; tr '\0' '\n' </proc/\$pid/environ | grep -E '^(IWR_FONT|APPDIR|APPIMAGE)'; \
    awk '{print \$6}' /proc/\$pid/maps | grep '\.so' | sort -u" >"$p-loaded.txt" 2>&1 || true
  vm ssh "$sess $([ "$kind" = appimage ] && echo "$app" || echo iwannaread) ctl status" >"$p-status.json" 2>&1 || true
  vm ssh "$sess $([ "$kind" = appimage ] && echo "$app" || echo iwannaread) ctl quit; sleep 2; pkill -x iwr-novel; true"
  vm fetch "$g" "$out/$distro-$kind-guest"
  vm ssh 'ls -la ~/.local/share/iwannaread/models; du -sh ~/.local/share/iwannaread/models' >"$p-models.txt" 2>&1 || true
  if [ "$kind" = deb ]; then
    vm ssh 'sudo DEBIAN_FRONTEND=noninteractive apt-get remove -y --purge iwannaread && sudo apt-get autoremove -y --purge' >"$p-remove.txt" 2>&1
    vm ssh 'dpkg -s iwannaread 2>&1 | head -2; ls /usr/lib/iwannaread /usr/bin/iwannaread /usr/share/applications/com.lightningstudiosoft.iwannaread.desktop 2>&1' >"$p-after-remove.txt" || true
  fi
  echo "translations: $(grep -c '"event":"translation"' "$out/$distro-$kind-guest/pipeline.jsonl" || true)"
  ;;
local-ai)
  # "Run by iwannaread" in the installed package (docs/phase2/local-ai.md "Part 3" and "Part 4"), on the VM's desktop:
  #   1. as it is: the VM has no graphics card (Mesa's software Vulkan), so a model that is not Hy-MT3 1.8B is refused in
  #      plain words that name it, and that sentence comes from the packaged llama-server's own `--list-devices`;
  #   1b. as it is, with the real Hy-MT3 1.8B and NO faked card: it runs on the processor (`--device none -ngl 0 -t N`)
  #      and translates the mini novel (ADR 0004 amended 2026-12-05);
  #   2. with a faked device list (IWR_LOCAL_AI_DEVICES, the same test hook as the nogpu e2e), the packaged
  #      server starts for real on the software Vulkan device and translates the mini novel.
  # Run `deb` or `appimage` first (the package is installed or copied in by it).
  kind=${2:?deb|appimage}
  out=$(realpath -m "${3:?out dir}")
  mkdir -p "$out"
  p=$out/$distro-$kind-local-ai
  g=/home/tester/test-la-$kind
  gguf=${IWR_LA_GGUF:-$root/.cache/models/unsloth__Qwen3-0.6B-GGUF/Qwen3-0.6B-Q4_K_M.gguf}
  if [ "$kind" = deb ]; then
    # Always this checkout's package (a VM left from an earlier run may hold an older build of the same version).
    deb=$(ls "$native"/iwannaread_*_amd64.deb); vm put "$deb" /home/tester
    vm ssh "sudo DEBIAN_FRONTEND=noninteractive apt-get install -y --reinstall /home/tester/$(basename "$deb")" >"$p-install.txt" 2>&1
    vm ssh 'dpkg -s iwannaread; ls -l /usr/lib/iwannaread/bin/llama-server' >"$p-installed.txt" 2>&1
  else
    vm ssh "ls /home/tester/iwannaread-*-x86_64.AppImage" >/dev/null 2>&1 || { img=$(ls "$native"/iwannaread-*-x86_64.AppImage); vm put "$img" /home/tester; vm ssh "chmod +x /home/tester/$(basename "$img")"; }
  fi
  vm put "$native/tools" /home/tester
  if [ "$kind" = appimage ]; then app=$(vm ssh 'ls /home/tester/iwannaread-*-x86_64.AppImage' | head -1); else app=iwannaread; fi
  vm ssh "rm -rf $g ~/.local/share/iwannaread/local ~/.config/iwannaread; mkdir -p $g ~/.local/share/iwannaread/local"
  vm put "$gguf" /home/tester/.local/share/iwannaread/local
  model=/home/tester/.local/share/iwannaread/local/$(basename "$gguf")
  mname=$(basename "$gguf" .gguf) # the translator field of a translation is the model name
  vm ssh 'free -m | sed -n 2p; cat /proc/loadavg' >"$p-vm-load.txt"
  start_game() {
    vm ssh "$sess xset s off s noblank -dpms" >/dev/null 2>&1 || true # a long wait must not blank the shots
    vm ssh "$sess cd $g; setsid ~/tools/iwr-novel --autoplay --hold 15000 --auto-delay 6000 --size 1280x800 \
      --font ~/tools/NotoSansCJK-Regular.ttc --title iwr-novel-test --log $g/game.jsonl </dev/null >$g/game.stderr 2>&1 &"
    wait_for 30 "grep -q '\"event\":\"screen\"' $g/game.jsonl" || { echo "the game did not start"; exit 1; }
    vm ssh "$sess xdotool search --name '^iwr-novel-test\$' windowmove 0 0 windowsize 1280 800" || true
    sleep 2
  }
  start_app() { # start_app LOGNAME [ENV...]
    local tag=$1; shift
    vm ssh "$sess cd $g; $* IWR_NO_SETUP=1 IWR_NO_HOTKEYS=1 setsid $app run --window iwr-novel-test --tm off \
      --log $g/pipeline-$tag.jsonl --overlay-log $g/overlay-$tag.jsonl </dev/null >$g/app-$tag.stderr 2>&1 &"
    wait_for 120 "$sess $app ctl status" || { echo "the overlay did not start"; exit 1; }
  }
  stop_app() { vm ssh "$sess $app ctl quit; sleep 2; pgrep -x llama-server && echo 'llama-server still running' || echo 'no llama-server left'" ; }
  la() { vm ssh "$sess $app ctl status" | jq -r "$1"; }
  start_game
  # 1. as it is
  start_app real
  vm ssh "$sess $app ctl setting engine local-ai; $app ctl setting local-way managed; $app ctl setting local-model $model" >/dev/null
  for _ in $(seq 60); do [ "$(la '.local_ai.phase')" = failed ] && break; sleep 1; done
  la '.local_ai' >"$p-1-real-status.json"
  sleep 1; vm shot "$p-1-unavailable.png"
  vm ssh "$sess $app ctl settings" >/dev/null || true
  stop_app >"$p-1-quit.txt" 2>&1
  vm ssh "tail -n 5 ~/.local/share/iwannaread/*.log 2>/dev/null; ls ~/.local/share/iwannaread" >"$p-1-logs.txt" 2>&1 || true
  # 1b. the real Hy-MT3 1.8B, no faked card: it runs on the processor
  hygguf=${IWR_LA_HY_GGUF:-$root/.cache/models/tencent__Hy-MT3-1.8B-GGUF/Hy-MT3-1.8B-Q4_K_M.gguf}
  vm put "$hygguf" /home/tester/.local/share/iwannaread/local
  hymodel=/home/tester/.local/share/iwannaread/local/$(basename "$hygguf")
  hyname=$(basename "$hygguf" .gguf)
  vm ssh 'nproc; cat /proc/loadavg; free -m | sed -n 2p' >"$p-1b-vm-cores.txt" 2>&1 || true
  start_app cpu
  vm ssh "$sess $app ctl setting engine local-ai; $app ctl setting local-way managed; $app ctl setting local-model $hymodel" >/dev/null
  for _ in $(seq 300); do [ "$(la '.local_ai.phase')" = ready ] && break; sleep 2; done
  la '.local_ai' >"$p-1b-cpu-status.json"
  vm ssh "pid=\$(pgrep -x llama-server | head -1); echo pid=\$pid; readlink /proc/\$pid/exe; tr '\0' ' ' </proc/\$pid/cmdline; echo; \
    awk '{print \$6}' /proc/\$pid/maps | grep -E 'libggml|libllama|libvulkan|libmtmd' | sort -u" >"$p-1b-server.txt" 2>&1 || true
  wait_for 900 "grep '\"event\":\"translation\"' $g/pipeline-cpu.jsonl | grep -q '\"translator\":\"$hyname\"'" || echo "no translation by Hy-MT3 yet"
  wait_for 600 "[ \$(grep '\"event\":\"translation\"' $g/pipeline-cpu.jsonl | grep -c '\"translator\":\"$hyname\"') -ge 3 ]" || true
  vm ssh "$sess $app ctl settings" >/dev/null || true; sleep 3
  vm shot "$p-1b-hy-mt3-on-the-processor.png"
  la '.local_ai' >"$p-1b-cpu-status-after.json"
  vm ssh "cat /proc/loadavg" >"$p-1b-loadavg.txt" 2>&1 || true
  stop_app >"$p-1b-quit.txt" 2>&1
  # 2. a faked device list
  vm ssh "printf 'Available devices:\n  Vulkan0: Test Card (RADV FAKE) (16000 MiB, 15000 MiB free)\n' >$g/devices.txt"
  start_app fake "IWR_LOCAL_AI_DEVICES=$g/devices.txt"
  # Part 1b left Hy-MT3 as the saved model: this part is Qwen on the faked card, as before.
  vm ssh "$sess $app ctl setting engine local-ai; $app ctl setting local-way managed; $app ctl setting local-model $model" >/dev/null
  for _ in $(seq 120); do [ "$(la '.local_ai.phase')" = ready ] && break; sleep 2; done
  la '.local_ai' >"$p-2-fake-status.json"
  vm ssh "pid=\$(pgrep -x llama-server | head -1); echo pid=\$pid; readlink /proc/\$pid/exe; tr '\0' ' ' </proc/\$pid/cmdline; echo; \
    awk '{print \$6}' /proc/\$pid/maps | grep -E 'libggml|libllama|libvulkan|libmtmd|vulkan_lvp' | sort -u" >"$p-2-server.txt" 2>&1 || true
  wait_for 600 "grep '\"event\":\"translation\"' $g/pipeline-fake.jsonl | grep -q '\"translator\":\"$mname\"'" || echo "no translation by the model yet"
  wait_for 300 "[ \$(grep '\"event\":\"translation\"' $g/pipeline-fake.jsonl | grep -c '\"translator\":\"$mname\"') -ge 3 ]" || true
  sleep 1; vm shot "$p-2-translated.png"
  la '.local_ai' >"$p-2-fake-status-after.json"
  stop_app >"$p-2-quit.txt" 2>&1
  vm ssh "pkill -x iwr-novel; true"
  vm fetch "$g" "$out/$distro-$kind-local-ai-guest"
  echo "translations by the model: $(grep '"event":"translation"' "$out/$distro-$kind-local-ai-guest/pipeline-fake.jsonl" | grep -c "\"translator\":\"$mname\"" || true)"
  ;;
*) echo "usage: $0 provision|appimage|deb|local-ai <out>" >&2; exit 2 ;;
esac
