#!/usr/bin/env bash
# The console guide's pictures (docs/media/guide): the first-run setup's console
# step with a capture card listed, and the translated mirror of a console's
# picture. Real runs of the release `iwannaread` on headless sway at 1280x800,
# the card played by the project's fake HDMI source (iwr-hdmi-sim's scenes, the
# test game's own pictures): no real card, no commercial game.
#
#   cargo build --release -p iwannaread -p iwr-hdmi-sim && cargo build -p iwr-wl-input
#   nix develop -c bash scripts/packaging/media-console.sh <display> <out-dir>
#
# Out: <out>/console-setup.png and <out>/console-mirror.png, with the logs. Local AI needs IWR_LLAMA_SERVER.
#
# The card list reads /sys/class/video4linux, which on a real machine holds the
# host's webcam. The app therefore runs in a private mount namespace where that
# directory is a tmpfs holding one fake node ("iwr HDMI sim"). Nothing on the
# host changes and no /dev/video node is opened (the frames come from a folder:
# `--capture card:frames:DIR`).
set -uo pipefail

disp=${1:?display}; out=${2:?out dir}
comp=sway
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
# shellcheck source=../e2e/lib.sh
source "$(dirname "$0")/../e2e/lib.sh"
rel=$root/target/release
dbgbin=$root/target/debug
ctl() { "$rel/iwannaread" ctl "$@"; }
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_MODEL_DOWNLOAD=1
export IWR_MODELS_DIR=${IWR_MODELS_DIR:-$root/.cache/models}
for b in "$rel/iwannaread" "$rel/iwr-hdmi-sim" "$dbgbin/iwr-wl-input"; do
  [ -x "$b" ] || { echo "missing $b (see the header)" >&2; exit 1; }
done
mkdir -p "$out"
cat /proc/loadavg >"$out/console-loadavg-start.txt"
bin=$dbgbin  # lib.sh's input tool is the debug build
e2e_start
bin=$rel
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
mkdir -p "$state/config/iwannaread" "$state/data" "$state/cache"
export XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data XDG_CACHE_HOME=$state/cache
app_pid=
finish() {
  if [ -n "$app_pid" ]; then
    ctl quit >/dev/null 2>&1
    for _ in $(seq 100); do kill -0 "$app_pid" 2>/dev/null || break; sleep 0.1; done
    kill "$app_pid" 2>/dev/null
  fi
  e2e_cleanup
}
trap finish EXIT
trap 'exit 1' TERM INT
wait_until() { local n=$1 i; shift; for i in $(seq "$n"); do "$@" && return 0; sleep 0.1; done; return 1; }
la() { ctl status 2>/dev/null | jq -r "$1" 2>/dev/null; }
phase_is() { [ "$(la ".local_ai.phase")" = "$1" ]; }

# The app, inside a mount namespace with one fake video node in sysfs.
fake=$state/fake-node.sh
cat >"$fake" <<'EOF'
#!/bin/sh
# $1 = the app, then its arguments
set -e
mount -t tmpfs tmpfs /sys/class/video4linux
d=/sys/class/video4linux/video20
mkdir "$d"
echo "iwr HDMI sim" >"$d/name"
echo 0 >"$d/index"
echo 81:20 >"$d/dev"
echo 10 >"$d/max_openers"
echo 4 >"$d/buffers"
exec "$@"
EOF
chmod +x "$fake"
start_app() { # extra `run` flags in "$@"
  unshare --user --map-root-user --mount "$fake" "$rel/iwannaread" run --tm off \
    --log "$out/console-pipeline.jsonl" --overlay-log "$out/console-overlay.jsonl" "$@" \
    >"$out/console-app.stderr" 2>&1 &
  app_pid=$!
  wait_until 300 ctl status >/dev/null 2>&1 || { echo "the overlay did not start"; exit 1; }
}

# 1. The setup, on its console step, with the card listed and picked.
start_app
wait_until 300 test "$(la '.setup_step // "none"')" = welcome || { echo "no setup"; exit 1; }
sleep 1
for s in preset source; do
  ctl setting setup next >/dev/null
  wait_until 50 test "$(la '.setup_step // "none"')" = "$s"
done
ctl setting source console >/dev/null
sleep 1
ctl setting card /dev/video20 >/dev/null
sleep 1.5
move 1279 799
echo "step: $(la '.setup_step')"
"$root/scripts/nested/shot.sh" "$state" "$out/console-setup.png"
# The sheet fills the right 520 px; the rest is the empty desktop. Crop to the sheet's content.
magick "$out/console-setup.png" -crop 520x480+760+0 +repage "$out/console-setup.png"
ctl status >"$out/console-setup-status.json"
ctl quit >/dev/null 2>&1
for _ in $(seq 100); do kill -0 "$app_pid" 2>/dev/null || break; sleep 0.1; done
app_pid=

# 2. The mirror: the fake card's visual-novel scene, read and translated. The
# engine is Local AI (Gemma 4 12B) unless IWR_MEDIA_ENGINE=built-in.
engine=${IWR_MEDIA_ENGINE:-local-ai}
if [ "$engine" = local-ai ]; then
  src=${IWR_MEDIA_SRC:-$root/.cache/models}
  models=$state/media-models
  rm -rf "$models"; mkdir -p "$models"
  for d in ppocrv6-tiny-det ppocrv6-small-rec opus-mt-ja-en; do ln -s "$src/$d" "$models/$d"; done
  ln -s "$src/google__gemma-4-12B-it-qat-q4_0-gguf/gemma-4-12b-it-qat-q4_0.gguf" "$models/gemma-4-12b-it-qat-q4_0.gguf"
  export IWR_MODELS_DIR=$models
  # llama-server: IWR_LLAMA_SERVER, e.g. from `nix develop .#llm -c sh -c 'command -v llama-server'`
  : "${IWR_LLAMA_SERVER:?set IWR_LLAMA_SERVER to a llama-server binary}"
  export IWR_LLAMA_SERVER
  # A first run only to save the choice: Local AI, run by iwannaread, this model.
  printf 'version = 2\n[engine]\nkind = "online"\n' >"$XDG_CONFIG_HOME/iwannaread/config.toml"
  IWR_NO_SETUP=1 start_app
  ctl setting engine local-ai >/dev/null; ctl setting local-way managed >/dev/null
  ctl setting local-model "$models/gemma-4-12b-it-qat-q4_0.gguf" >/dev/null
  wait_until 3000 phase_is ready || { echo "Local AI not ready: $(la .local_ai)"; exit 1; }
  la '.local_ai | {phase, model, speed}'
  ctl quit >/dev/null 2>&1
  for _ in $(seq 100); do kill -0 "$app_pid" 2>/dev/null || break; sleep 0.1; done
  app_pid=
fi
rows=$out/rows; frames=$out/frames
rm -rf "$rows" "$frames"; mkdir -p "$rows" "$frames/pics"
"$rel/iwr-hdmi-sim" --png-out "$rows/vn" --scene vn >/dev/null || exit 1
n=0
for v in 0 1 2 3 4 5; do
  magick "$rows/vn/row-02.png" -attenuate 0.15 +noise Gaussian -quality 85 "$frames/pics/vn-$v.jpg"
done
for i in $(seq 0 299); do
  ln -s "pics/vn-$((i % 6)).jpg" "$(printf '%s/%05d.jpg' "$frames" "$n")"; n=$((n + 1))
done
[ "$engine" = local-ai ] || printf 'version = 2\n[engine]\nkind = "online"\n' >"$XDG_CONFIG_HOME/iwannaread/config.toml"
IWR_NO_SETUP=1 start_app --capture "card:frames:$frames"
wait_until 1500 test "$(grep -c "\"event\":\"translation\"" "$out/console-pipeline.jsonl" 2>/dev/null || true)" -ge 1
sleep 2
move 1279 799
"$root/scripts/nested/shot.sh" "$state" "$out/console-mirror.png"
ctl status >"$out/console-mirror-status.json"
jq -c 'select(.event == "translation") | {text, translator}' "$out/console-pipeline.jsonl" >"$out/console-translations.jsonl"
cat /proc/loadavg >"$out/console-loadavg-end.txt"
echo "done: $out"
