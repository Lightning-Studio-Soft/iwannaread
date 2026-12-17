#!/usr/bin/env bash
# End-to-end tests of the packaged app (docs/phase2/packaging.md): the
# Flatpak and the Nix package run in nested sessions against the fake visual
# novel (tools/stimulus), and must show the overlay, answer `ctl status` and
# translate real lines with OPUS-MT.
#
#   scripts/e2e/packaging.sh <kind> <display> <out-dir>
#
# kinds:
#   flatpak-kde         the Flatpak on KWin (virtual backend, GL) with the KDE
#                       ScreenCast portal, PipeWire and WirePlumber on a private
#                       bus: layer-shell overlay, portal capture from inside the
#                       sandbox (the KDE picker is clicked), `ctl` from a second
#                       sandbox and from the host.
#   flatpak-sway        the Flatpak on sway, which hides layer-shell from
#                       sandboxed apps: `probe` must say so, and `run` must exit
#                       with status 3 and a message, not crash.
#   flatpak-cosmic-raw  the Flatpak on COSMIC with the documented raw-socket
#                       override (--nosocket=wayland, the compositor's socket):
#                       the whole pipeline, with ext-image-copy-capture.
#   nix-cosmic          the Nix package (nix build .#iwannaread) on COSMIC.
#   nix-cosmic-default-engine  the same with no --translator, as a menu launch:
#                       the saved engine (llama.cpp, not running) must fall
#                       back to OPUS-MT on every line.
#   appimage-cosmic     the nix-appimage bundle on COSMIC (scripts/packaging/appimage.sh).
#
# Environment:
#   IWR_PKG_MODELS  seed (default): copy the models from the main checkout's
#                   .cache/models into the app's models directory first, and
#                   check that nothing is downloaded; download: start with no
#                   models, so the app's first run downloads them (network).
#   IWR_PKG_LINES   lines to advance after the first (default 3).
#   IWR_PKG_LOCAL_AI=1  after the run, switch to Local AI > "Run by iwannaread" with a small GGUF (IWR_LA_GGUF,
#                   default Qwen3-0.6B Q4_K_M) and check the package's own llama-server runs it.
#   IWR_PKG_NO_VULKAN=1  (Flatpak) hide every Vulkan driver from the app: OCR
#                   must stay on the CPU and the app still quit cleanly.
#   IWR_PKG_NIX     the Nix package (default .cache/packaging/nix-result).
#   IWR_FP_TEST_USER  the scratch Flatpak installation with the app installed
#                   (default .cache/packaging/flatpak-test-user).
#
# Build first: scripts/packaging/test-tools.sh (the game, input, verifier),
# scripts/packaging/flatpak.sh build+bundle+install, nix build .#iwannaread.
# Every file in <out-dir> is prefixed packaging-<kind>-.
set -uo pipefail

kind=${1:?flatpak-kde|flatpak-sway|flatpak-cosmic-raw|nix-cosmic}; disp=${2:?display}; outdir=${3:?out dir}
# <package>-<desktop>[-raw|-default-engine]: package flatpak, nix or appimage;
# desktop kde (KWin with the KDE portals), cosmic, sway, niri or hyprland
# (the nested harness). The release QA matrix (scripts/qa/matrix.sh) runs
# every combination; the kinds above are the original ones.
pkg=${kind%%-*}
rest=${kind#*-}
comp=${rest%%-*}
raw=0; case $kind in *-raw) raw=1 ;; esac
case $pkg in flatpak | nix | appimage) ;; *) echo "packaging.sh: unknown kind $kind" >&2; exit 2 ;; esac
case $comp in kde | cosmic | sway | niri | hyprland) ;; *) echo "packaging.sh: unknown kind $kind" >&2; exit 2 ;; esac
# The Flatpak without the raw-socket override sees layer-shell only on KWin.
no_layer_shell=0
[ "$pkg" = flatpak ] && [ "$comp" != kde ] && [ "$raw" = 0 ] && no_layer_shell=1
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
out=$outdir
# An unpacked AppImage (the last run's) has read-only directories, and lib.sh
# deletes the old state dir: make it writable first.
old_state=$(cd "$(dirname "$0")/../.." && pwd)/.cache/sessions/e2e-packaging-$comp-$disp
[ -d "$old_state" ] && chmod -R u+w "$old_state" 2>/dev/null
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
p="packaging-$kind"            # file prefix
rel=$root/target/release
dbg=$root/target/debug
pp=$root/spikes/capture/portal-persist/scripts
appid=com.lightningstudiosoft.iwannaread
models_mode=${IWR_PKG_MODELS:-seed}
lines=${IWR_PKG_LINES:-3}
nixpkg=${IWR_PKG_NIX:-$root/.cache/packaging/nix-result}
fp_user=${IWR_FP_TEST_USER:-$root/.cache/packaging/flatpak-test-user}
# The main checkout's model cache (worktrees have none).
main=$(cd "$root" && git rev-parse --path-format=absolute --git-common-dir 2>/dev/null)
devcache=${IWR_DEV_MODELS:-$(dirname "${main:-$root/.git}")/.cache/models}
rm -f "$out/$p"-* 2>/dev/null
for b in "$rel/iwr-stimulus" "$rel/iwr-models" "$dbg/iwr-wl-input" "$nixpkg/bin/iwannaread"; do
  [ -x "$b" ] || { echo "missing $b (see the header for the build commands)" >&2; exit 1; }
done

# ---- the session
app_pid=
fphome=
if [ "$comp" = kde ]; then
  [ -x "$root/spikes/capture/portal-persist/target/release/iwr-kwin-shot" ] || { echo "run scripts/packaging/test-tools.sh first" >&2; exit 1; }
  persist=$state/persist
  mkdir -p "$state" "$persist/data/applications"
  "$pp/kwin-virtual.sh" start "$disp" "$state" >>"$out/$p-harness.log" 2>&1 || { echo "kwin failed"; tail "$out/$p-harness.log"; exit 1; }
  # shellcheck disable=SC1091
  source "$state/env"
  case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
  "$pp/portals.sh" start kde "$state" "$persist" >>"$out/$p-harness.log" 2>&1 || { echo "portal stack failed"; exit 1; }
  # shellcheck disable=SC1091
  source "$state/portal-env"
  use_wl_input=1; fifo=$state/input.fifo; rm -f "$fifo"; mkfifo "$fifo"
  "$dbg/iwr-wl-input" 1280 800 <"$fifo" >"$out/$p-wl-input.log" 2>&1 &
  wl_pid=$!
  exec 3>"$fifo"
  sleep 0.5
  shot() { "$pp/shot.sh" kde "$state" "$out/$1"; }
  cleanup() {
    stop_app
    exec 3>&- 2>/dev/null
    [ -n "${wl_pid:-}" ] && kill "$wl_pid" 2>/dev/null
    "$pp/portals.sh" stop "$state" >>"$out/$p-harness.log" 2>&1
    "$pp/kwin-virtual.sh" stop "$state" >>"$out/$p-harness.log" 2>&1
  }
else
  e2e_start
  cleanup() { stop_app; e2e_cleanup; }
fi
trap cleanup EXIT
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
export IWR_NO_HOTKEYS=1 IWR_NO_SETUP=1

# ---- how to run the packaged app
case $kind in
flatpak-*)
  fphome=$state/home; mkdir -p "$fphome"
  # `flatpak run` passes the host's environment through: lib.sh's
  # IWR_CONTROL_SOCKET would override the launcher's shared-directory socket.
  unset IWR_CONTROL_SOCKET
  # The sandbox's home (~/.var/app/<id>) and the installation are scratch.
  fp() { HOME=$fphome FLATPAK_USER_DIR=$fp_user flatpak "$@"; }
  fp_extra=()
  if [ "${IWR_PKG_NO_VULKAN:-}" = 1 ]; then
    fp_extra+=(--env=VK_DRIVER_FILES=/nonexistent/icd.json --env=VK_ICD_FILENAMES=/nonexistent/icd.json)
  fi
  if [ "$raw" = 1 ]; then
    # The documented opt-in: the compositor's own socket instead of Flatpak's
    # security-context one (docs/phase2/packaging.md, "COSMIC, sway, niri").
    # xdg-run/NAME appears at its host path. On a desktop that is
    # /run/user/UID/NAME, the sandbox's own runtime dir, so the bare name
    # works; the harness's runtime dir is elsewhere, so pass the full path.
    fp_extra+=(--nosocket=wayland "--filesystem=xdg-run/$WAYLAND_DISPLAY"
      "--env=IWR_WAYLAND_DISPLAY=$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY")
  fi
  # Test-only: the app may write its logs into the evidence directory.
  app_cmd=(env "HOME=$fphome" "FLATPAK_USER_DIR=$fp_user" flatpak run --user "${fp_extra[@]}"
    "--filesystem=$out" --env=IWR_NO_HOTKEYS=1 --env=IWR_NO_SETUP=1 "--env=IWR_DEBUG_EVENTS=file:$out/$p-events.jsonl" "$appid")
  ctl() { fp run --user "${fp_extra[@]}" --command=iwannaread "$appid" ctl "$@" 2>>"$out/$p-ctl.stderr"; }
  # The same socket from the host: $XDG_RUNTIME_DIR/app/<id> is shared.
  host_ctl() { IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/app/$appid/iwannaread.sock "$nixpkg/bin/iwannaread" ctl "$@"; }
  models_root=$fphome/.var/app/$appid/data/iwannaread/models
  {
    echo "== flatpak --user info"; fp --user info "$appid"
    echo "== permissions"; fp --user info --show-permissions "$appid"
    echo "== flatpak run extra (test only): ${fp_extra[*]} --filesystem=$out"
  } >"$out/$p-flatpak-info.txt" 2>&1
  ;;
nix-* | appimage-*)
  # Without the dev shell's variables (fonts, LD_LIBRARY_PATH, ONNX Runtime):
  # the package must bring its own.
  app_cmd=(env -u IWR_FONT_REGULAR -u IWR_FONT_BOLD -u LD_LIBRARY_PATH -u ORT_LIB_LOCATION
    -u ORT_PREFER_DYNAMIC_LINK "IWR_DEBUG_EVENTS=file:$out/$p-events.jsonl"
    "RUST_LOG=${IWR_PKG_RUST_LOG:-warn,iwannaread=info}" "$nixpkg/bin/iwannaread")
  # IWR_PKG_NIX_RUN=1: start the app exactly as documented, `nix run .#iwannaread -- run …`.
  [ "${IWR_PKG_NIX_RUN:-0}" = 1 ] && app_cmd=("${app_cmd[@]:0:${#app_cmd[@]}-1}" nix run "$root#iwannaread" --)
  # The AppImage (scripts/packaging/appimage.sh build): the same closure, run
  # as a user would. Without FUSE its runtime unpacks into
  # $XDG_CACHE_HOME/appimage-run (the harness's scratch cache). Its
  # --appimage-extract-and-run flag drops the app's arguments, so it is not
  # used. ctl stays the Nix package's binary.
  if [ "$pkg" = appimage ]; then
    app_cmd=("${app_cmd[@]:0:${#app_cmd[@]}-1}" "TMPDIR=$root/.cache/tmp" "$root/.cache/packaging/iwannaread.AppImage")
  fi
  ctl() { "$nixpkg/bin/iwannaread" ctl "$@"; }
  host_ctl() { ctl "$@"; }
  export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwannaread.sock
  models_root=$XDG_DATA_HOME/iwannaread/models
  {
    echo "== package"; readlink -f "$nixpkg"
    echo "== RUNPATH and NEEDED"; readelf -d "$nixpkg/bin/.iwannaread-wrapped" 2>/dev/null | grep -E "NEEDED|RUNPATH"
    echo "== ldd (onnxruntime, pipewire)"; ldd "$nixpkg/bin/.iwannaread-wrapped" | grep -E "onnxruntime|pipewire|not found"
    echo "== wrapper environment"; grep -E "IWR_FONT|LD_LIBRARY_PATH=.*vulkan" "$nixpkg/bin/iwannaread" | head -5
  } >"$out/$p-package-info.txt" 2>&1
  ;;
esac

# Run from the runtime dir: no `.cache/models` above it, so the pipeline can
# only use the models in the app's own directory.
app() { (cd "$XDG_RUNTIME_DIR" && exec "${app_cmd[@]}" "$@"); }
app_timeout() { (cd "$XDG_RUNTIME_DIR" && exec timeout "$1" "${app_cmd[@]}" "${@:2}"); }
refute_download() { ! grep -q "downloading" "$out/$p-app.stderr"; }
app_env() { # the running app's environment: what the package (and first_run) set
  local d
  for d in /proc/[0-9]*; do
    case "$(cat "$d/comm" 2>/dev/null)" in iwannaread | .iwannaread-wra) ;; *) continue ;; esac
    tr '\0' '\n' <"$d/environ" 2>/dev/null | grep -qx "IWR_DEBUG_EVENTS=file:$out/$p-events.jsonl" || continue
    tr '\0' ' ' <"$d/cmdline" 2>/dev/null | grep -q " run " || continue
    echo "pid ${d#/proc/} exe $(readlink "$d/exe") cmdline: $(tr '\0' ' ' <"$d/cmdline")"
    tr '\0' '\n' <"$d/environ" | grep -E '^(IWR_FONT_REGULAR|IWR_FONT_BOLD|IWR_OPUS_MT_DIR|IWR_CONTROL_SOCKET|LD_LIBRARY_PATH|XDG_DATA_HOME|XDG_CONFIG_HOME|FLATPAK_ID|WAYLAND_DISPLAY)=' | sort
  done
}
finish() {
  stop_app
  # lib.sh's input driver log has no prefix.
  [ -f "$out/wl-input.log" ] && mv -f "$out/wl-input.log" "$out/$p-wl-input.log"
  {
    echo "{\"kind\":\"$kind\",\"models\":\"$models_mode\",\"pass\":$([ "$fail" = 0 ] && echo true || echo false),\"checks\":["
    (IFS=,; echo "${results[*]}")
    echo "]}"
  } | jq . >"$out/$p-results.json"
  if command -v oxipng >/dev/null; then oxipng -o 3 --strip safe -q "$out/$p"-*.png 2>/dev/null; fi
  echo "results: $out/$p-results.json (fail=$fail)"
  exit "$fail"
}
stop_app() {
  [ -n "$app_pid" ] || return 0
  ctl quit >/dev/null 2>&1
  for _ in $(seq 100); do kill -0 "$app_pid" 2>/dev/null || break; sleep 0.1; done
  kill "$app_pid" 2>/dev/null
  wait "$app_pid" 2>/dev/null; app_status=$?
  app_pid=
}

# ---- models: seeded from the developer cache, or none (first-run download)
seed_models() { # copy the run's models into the installed layout, then verify the hashes
  local det=2ba1506c0380b8f0b03dd142459aac66d4421f6c rec=b8f84f0b80c529de40b4fbb3544b84fa7233a513
  local opus=1a906cfaaf7c8f4193f67f5885c082aa6dbd9d16 f
  mkdir -p "$1/ppocrv6-tiny-det/$det" "$1/ppocrv6-small-rec/$rec" "$1/opus-mt-ja-en/$opus/onnx"
  cp "$devcache/PaddlePaddle__PP-OCRv6_tiny_det_onnx/$det/"inference.{onnx,yml} "$1/ppocrv6-tiny-det/$det/"
  cp "$devcache/PaddlePaddle__PP-OCRv6_small_rec_onnx/$rec/"inference.{onnx,yml} "$1/ppocrv6-small-rec/$rec/"
  # OPUS-MT from the developer layout, or from the installed layout that
  # `iwannaread download-models` writes (the dev cache may hold either).
  local opus_src=$devcache/Xenova__opus-mt-ja-en
  [ -d "$opus_src" ] || opus_src=$devcache/opus-mt-ja-en/$opus
  for f in config.json vocab.json source.spm onnx/encoder_model_quantized.onnx onnx/decoder_model_merged_quantized.onnx; do
    cp "$opus_src/$f" "$1/opus-mt-ja-en/$opus/$f"
  done
  "$rel/iwr-models" verify ppocrv6-tiny-det ppocrv6-small-rec opus-mt-ja-en --dir "$1"
}
rm -rf "$models_root"
if [ "$models_mode" = seed ]; then
  seed_models "$models_root" >"$out/$p-models-seeded.txt" 2>&1
  check models_seeded_and_verified test $? -eq 0
fi

wait_until() { local n=$1 i; shift; for i in $(seq "$n"); do "$@" && return 0; sleep 0.1; done; return 1; }
plog=$out/$p-pipeline.jsonl
countp() { grep -c "\"event\":\"$1\"" "$plog" 2>/dev/null || true; }
gt() { [ "$("$1" "$2")" -gt "$3" ]; }
park() { move 1275 6; }
loadavg_start=$(cat /proc/loadavg)

# ---- the sandbox without layer-shell (sway): a clear error, no crash
if [ "$no_layer_shell" = 1 ]; then
  app probe >"$out/$p-probe.json" 2>"$out/$p-probe.stderr"; probe_rc=$?
  check probe_reports_no_backend test "$probe_rc" -ne 0
  check probe_sees_no_layer_shell jq -e '.backend == null' "$out/$p-probe.json"
  app_timeout 600 run --translator opus-mt >"$out/$p-run.stdout" 2>"$out/$p-run.stderr"; run_rc=$?
  echo "run exit status: $run_rc" >>"$out/$p-run.stderr"
  check run_exits_3_not_a_crash test "$run_rc" -eq 3
  check run_says_why grep -q "no implemented overlay backend" "$out/$p-run.stderr"
  park
  shot "$p-01-no-overlay.png"
  jq -n --arg kind "$kind" --argjson disp "$disp" --arg la "$loadavg_start" \
    '{kind: $kind, display: $disp, loadavg: $la}' >"$out/$p-meta.json"
  finish
fi

# ---- the game
title="Stimulus VN"
"$rel/iwr-stimulus" --cjk-font --fullscreen --title "$title" --script "$root/scripts/e2e/pipeline-vn.txt" \
  --log "$out/$p-game.jsonl" >"$out/$p-game.stderr" 2>&1 &
wait_for_event "$out/$p-game.jsonl" line_shown 100 || { echo "the game did not start"; exit 1; }
sleep 1.5
park
shot "$p-00-game-only.png"

# ---- the packaged app
t_start=$(date +%s.%N)
# The *-default-engine kind starts as a menu launch would: the saved engine
# (a local llama.cpp server, which is not running), so each line must fall
# back to OPUS-MT.
translator=(--translator opus-mt)
case $kind in *-default-engine) translator=() ;; esac
app run --window "$title" "${translator[@]}" --tm off --max-fps 60 \
  --log "$plog" --overlay-log "$out/$p-overlay.jsonl" >"$out/$p-app.stdout" 2>"$out/$p-app.stderr" &
app_pid=$!
if [ "$models_mode" = download ]; then
  # A first run downloads about 134 MB first, shown in the overlay alone
  # (first_run.rs), which quits before the real overlay starts.
  notice_shown() { ctl status 2>/dev/null | jq -e '.text | startswith("Downloading")' >/dev/null; }
  notice_gone() { ctl status 2>/dev/null | jq -e '.text | startswith("Downloading") | not' >/dev/null; }
  wait_until 600 notice_shown || echo "no download notice"
  check download_notice_shown notice_shown
  sleep 2; park
  shot "$p-00b-first-run-download.png"
  ctl status >"$out/$p-status-download.json"
  dl_done_or_gone() { grep -q "model(s) installed" "$out/$p-app.stderr" || ! kill -0 "$app_pid" 2>/dev/null; }
  wait_until 6000 dl_done_or_gone
  grep -q "model(s) installed" "$out/$p-app.stderr" || echo "the download did not finish"
  wait_until 300 notice_gone || echo "the real overlay did not replace the notice"
fi
# Stop waiting as soon as the app has exited (a failed download ends it).
up_or_gone() { ctl status >/dev/null 2>&1 || ! kill -0 "$app_pid" 2>/dev/null; }
wait_until 3000 up_or_gone
ctl status >/dev/null 2>&1 || { echo "the overlay did not start"; tail "$out/$p-app.stderr"; exit 1; }
t_overlay=$(date +%s.%N)
check ctl_status_answers ctl status
app_env >"$out/$p-app-env.txt"
check app_has_a_cjk_font grep -qE '^IWR_FONT_REGULAR=.*NotoSansCJK-Regular\.ttc$' "$out/$p-app-env.txt"
check app_font_is_the_packages_own grep -qE '^IWR_FONT_REGULAR=(/app/share/fonts/|/nix/store/[^/]*noto-fonts-cjk-sans)' "$out/$p-app-env.txt"
if [ "$comp" = kde ]; then
  picker_rect() { jq -r '.[] | select(.resourceClass == "org.freedesktop.impl.portal.desktop.kde") | .geometry | map(tostring) | join(" ")' <<<"$1" | head -n1; }
  r=
  for _ in $(seq 100); do
    r=$(picker_rect "$("$pp/windows.sh" kde "$state" 2>/dev/null | jq -c . 2>/dev/null)")
    [ -n "$r" ] && break
    sleep 0.2
  done
  check portal_picker_shown test -n "$r"
  sleep 1.5
  shot "$p-01-portal-picker.png"
  read -r px py pw _ <<<"$r"
  click $((px + pw / 2)) $((py + 504))
  park
fi
wait_until 300 gt countp capture_started 0 || echo "capture did not start"
check capture_started gt countp capture_started 0
# KWin offers no capture protocol to clients: the ScreenCast portal. COSMIC:
# ext-image-copy-capture of the game's toplevel (natively, or in the Flatpak
# only with the compositor's own socket).
# sway, niri and Hyprland: whatever the compositor offers (recorded), as long
# as it is a window capture that leaves our overlay out.
case $comp in
kde) expect_capture=portal ;;
cosmic) expect_capture=ext-image-copy-capture ;;
*) expect_capture=any ;;
esac
jq -c -s 'map(select(.event == "capture_started"))[0]' "$plog" >"$out/$p-capture.json" 2>/dev/null
check "window_capture_through_$expect_capture" jq -e -s --arg b "$expect_capture" \
  'map(select(.event == "capture_started"))[0] | (.backend == $b or $b == "any") and .source == "window" and .excludes_overlays' "$plog"
wait_until 1200 gt countp translation 0 || echo "no first translation"
check first_line_translated gt countp translation 0
# Focus events so far: on KWin the portal's dialog took the focus and gave it
# back; from here on the game must keep it.
focus0=$(count "$out/$p-game.jsonl" focus)
sleep 1.5; park
shot "$p-02-first-line.png"
ctl status >"$out/$p-status.json"
host_ctl status >"$out/$p-status-from-host.json" 2>&1
check overlay_is_layer_shell jq -e '.backend == "wayland-layer-shell"' "$out/$p-status.json"
check overlay_shows_english jq -e '.text | test("[A-Za-z]{3,}")' "$out/$p-status.json"
check host_ctl_reaches_the_same_overlay jq -e '.reply == "status"' "$out/$p-status-from-host.json"

advance() { # one real click through the overlay, then the next translation
  local s cx cy n0 t0
  s=$(ctl status)
  read -r cx cy < <(jq -r '.panel as $p | [($p.x + 30), ($p.y + $p.height / 2)] | map(floor) | @tsv' <<<"$s")
  n0=$(count "$out/$p-game.jsonl" line_shown); t0=$(countp translation)
  click "$cx" "$cy"
  wait_until 30 test "$(count "$out/$p-game.jsonl" line_shown)" -gt "$n0" || echo "line did not advance"
  wait_until 150 gt countp translation "$t0" || echo "no translation after a click"
  sleep 0.8; park
}
# The game must stay visible around the bar: an overlay presented without
# alpha (a software renderer, when no GPU driver loads) paints it black.
game_visible() { # game_visible <png>: two points far from the bar keep the game's colours
  local a b
  a=$(luma "$1" 1200 100); b=$(luma "$1" 60 300)
  echo "$(basename "$1"): luma(1200,100)=$a luma(60,300)=$b" >>"$out/$p-pixel-probes.txt"
  [ "$a" -gt 40 ] && [ "$b" -gt 40 ]
}
: >"$out/$p-pixel-probes.txt"
game_visible "$out/$p-00-game-only.png"
check game_visible_beside_the_first_line game_visible "$out/$p-02-first-line.png"
for i in $(seq 1 "$lines"); do
  advance
  f=$(printf '%s-%02d-line-%02d.png' "$p" $((i + 2)) "$i")
  shot "$f"
  check "game_visible_beside_line_$i" game_visible "$out/$f"
  ctl status >>"$out/$p-status-lines.jsonl"
done
check every_line_translated test "$(countp translation)" -ge $((lines + 1))
# Release QA (docs/phase2/release-qa.md). Focus: the game holds the keyboard
# focus now, and lost it to nothing since the first translation.
grep '"event":"focus"' "$out/$p-game.jsonl" >"$out/$p-focus-at-check.jsonl"
check game_kept_focus jq -e -s --argjson n0 "$focus0" '[.[] | .focused] | length > 0 and .[-1] == true and (.[$n0:] | index(false) == null)' \
  "$out/$p-focus-at-check.jsonl"
# Exclusion: OCR read only the game's Japanese, never the overlay's English.
jq -r -s 'map(select(.event == "line_found") | .text)[]' "$plog" >"$out/$p-ocr-lines.txt" 2>/dev/null
check ocr_never_read_the_overlay jq -e -s \
  '[.[] | select(.event == "line_found") | .text] | length > 0 and all(test("[぀-ヿ一-鿿]"))' "$plog"
# ctl verbs (the hotkeys' fallback on desktops without the GlobalShortcuts
# portal): pause and resume reach the overlay.
paused_is() { [ "$(ctl status 2>/dev/null | jq -r .paused)" = "$1" ]; }
ctl pause >/dev/null 2>&1
check ctl_pause wait_until 50 paused_is true
ctl resume >/dev/null 2>&1
check ctl_resume wait_until 50 paused_is false
# Idle cost: CPU over 20 s with the game still and the line translated, and
# the resident memory of the app (the Flatpak's is the sandboxed process).
app_proc() {
  local d
  for d in /proc/[0-9]*; do
    case "$(cat "$d/comm" 2>/dev/null)" in iwannaread | .iwannaread-wra) ;; *) continue ;; esac
    tr '\0' '\n' <"$d/environ" 2>/dev/null | grep -qx "IWR_DEBUG_EVENTS=file:$out/$p-events.jsonl" || continue
    tr '\0' ' ' <"$d/cmdline" 2>/dev/null | grep -q " run " || continue
    echo "${d#/proc/}"; return 0
  done
  return 1
}
cpu_ticks() { awk '{print $14 + $15}' "/proc/$1/stat"; }
if apid=$(app_proc); then
  park; sleep 3
  t0=$(cpu_ticks "$apid"); la_idle=$(cat /proc/loadavg); sleep 20; t1=$(cpu_ticks "$apid")
  hz=$(getconf CLK_TCK)
  idle_cpu=$(awk "BEGIN{printf \"%.1f\", 100 * ($t1 - $t0) / $hz / 20}")
  rss_mb=$(awk '/^VmRSS/ {printf "%.0f", $2 / 1024}' "/proc/$apid/status")
  hwm_mb=$(awk '/^VmHWM/ {printf "%.0f", $2 / 1024}' "/proc/$apid/status")
  jq -n --argjson cpu "$idle_cpu" --argjson rss "$rss_mb" --argjson hwm "$hwm_mb" --arg la "$la_idle" \
    '{idle_cpu_percent_of_one_core: $cpu, rss_mb: $rss, peak_rss_mb: $hwm, seconds: 20, loadavg: $la}' >"$out/$p-idle.json"
  # Budgets: under a quarter of one core idle, under 1.5 GB resident.
  check idle_cpu_under_25_percent awk "BEGIN{exit !($idle_cpu < 25)}"
  check rss_under_1500_mb test "$rss_mb" -lt 1500
else
  check idle_measured false
fi
case $kind in *-default-engine)
  check every_line_fell_back_to_opus_mt jq -e -s \
    'map(select(.event == "translation")) | length > 0 and all(.translator == "opus-mt" and (.fallback // "" | test("primary failed")))' "$plog" ;;
esac
s=$(ctl status)
check overlay_never_got_a_click test "$(jq .pointer_presses <<<"$s")" -eq 0
check models_from_the_apps_own_directory \
  jq -e -s --arg root "$models_root" 'map(select(.event == "models"))[0] | .ocr_root == $root and (.opus_mt | startswith($root + "/opus-mt-ja-en/"))' "$plog"
check opus_mt_loaded jq -e -s 'map(select(.event == "tier0_loaded")) | length > 0' "$plog"
# OCR on the GPU (gpu.rs): the Flatpak ships ONNX Runtime's WebGPU build;
# nixpkgs' ONNX Runtime has no WebGPU, so the Nix package reads on the CPU.
case $kind-${IWR_PKG_NO_VULKAN:-} in
  flatpak-*-1) check ocr_on_the_cpu_without_vulkan jq -e -s 'map(select(.event == "ocr_ready"))[0].gpu == false' "$plog" ;;
  flatpak-*) check ocr_on_the_gpu jq -e -s 'map(select(.event == "ocr_ready"))[0].gpu == true' "$plog" ;;
  *) check ocr_on_the_cpu jq -e -s 'map(select(.event == "ocr_ready"))[0].gpu == false' "$plog" ;;
esac
grep "OCR device" "$out/$p-app.stderr" >"$out/$p-ocr-device.txt"
if [ "$models_mode" = download ]; then
  check first_run_downloaded_the_models grep -q "model(s) installed" "$out/$p-app.stderr"
  "$rel/iwr-models" verify ppocrv6-tiny-det ppocrv6-small-rec opus-mt-ja-en --dir "$models_root" >"$out/$p-models-downloaded-verify.txt" 2>&1
  check downloaded_models_verify test $? -eq 0
else
  check nothing_downloaded refute_download
fi
# ---- Local AI (IWR_PKG_LOCAL_AI=1): "Run by iwannaread" starts the llama-server this package ships
# (docs/phase2/local-ai.md "Part 3"). The app is the package's own, with no IWR_LLAMA_SERVER; the model
# is a small GGUF copied into the app's data directory (the sandbox sees that, nothing else).
packaged_server() { # the llama-server process this run's app started, found by the run's debug-events variable
  local d
  for d in /proc/[0-9]*; do
    [ "$(cat "$d/comm" 2>/dev/null)" = llama-server ] || continue
    tr '\0' '\n' <"$d/environ" 2>/dev/null | grep -qx "IWR_DEBUG_EVENTS=file:$out/$p-events.jsonl" || continue
    echo "${d#/proc/}"; return 0
  done
  return 1
}
if [ "${IWR_PKG_LOCAL_AI:-0}" = 1 ]; then
  la_gguf=${IWR_LA_GGUF:-$devcache/unsloth__Qwen3-0.6B-GGUF/Qwen3-0.6B-Q4_K_M.gguf}
  la_dir=$(dirname "$models_root")/local
  mkdir -p "$la_dir" && cp --reflink=auto "$la_gguf" "$la_dir/model.gguf"
  la_status() { ctl status 2>/dev/null | jq -r "$1" 2>/dev/null; }
  la_phase_is() { [ "$(la_status '.local_ai.phase')" = "$1" ]; }
  la_translator_is() { jq -e -s --arg m model 'map(select(.event == "translation"))[-1].translator == $m' "$plog" >/dev/null 2>&1; }
  ctl setting engine local-ai >/dev/null 2>&1; ctl setting local-way managed >/dev/null 2>&1
  ctl setting local-model "$la_dir/model.gguf" >/dev/null 2>&1
  wait_until 3000 la_phase_is ready || echo "Local AI not ready: $(la_status .local_ai)"
  check local_ai_ready la_phase_is ready
  ctl status >"$out/$p-status-local-ai.json" 2>&1
  srv=$(packaged_server) || srv=
  check llama_server_is_running test -n "$srv"
  if [ -n "$srv" ]; then
    {
      echo "pid $srv exe $(readlink "/proc/$srv/exe")"
      echo "== command line"; tr '\0' ' ' <"/proc/$srv/cmdline"; echo
      echo "== environment has no override"; tr '\0' '\n' <"/proc/$srv/environ" | grep -c '^IWR_LLAMA_SERVER=' || true
      echo "== libraries mapped"; grep -E 'libggml|libllama|libvulkan|libmtmd' "/proc/$srv/maps" | awk '{print $6}' | sort -u
    } >"$out/$p-llama-server.txt" 2>&1
    check llama_server_is_the_packages_own grep -qE "^pid [0-9]+ exe (${IWR_PKG_SERVER_RE:-.*/libexec/llama/llama-server|/nix/store/[^/]*llama-cpp[^/]*/bin/llama-server|.*/lib/iwannaread/llama/llama-server})\$" "$out/$p-llama-server.txt"
    check llama_server_runs_vulkan grep -q 'libggml-vulkan' "$out/$p-llama-server.txt"
    check llama_server_had_no_override grep -qx 0 <(sed -n '/environment has no override/{n;p}' "$out/$p-llama-server.txt")
  fi
  advance; advance
  wait_until 3000 la_translator_is || echo "no translation by the model"
  check translated_by_the_local_model la_translator_is
  jq -c -s 'map(select(.event == "translation"))[-3:][] | {generation, text, translator}' "$plog" >"$out/$p-local-ai-translations.jsonl"
  sleep 1; park; shot "$p-20-local-ai-translated.png"
  ctl status >"$out/$p-status-local-ai-after.json" 2>&1
  stop_app
  sleep 1
  check quit_leaves_no_llama_server test -z "$(packaged_server || true)"
  check app_quits_cleanly_with_local_ai test "$app_status" -eq 0
fi
stop_app
# A clean exit: ONNX Runtime's WebGPU provider once crashed at exit (gpu.rs).
check app_quits_cleanly test "$app_status" -eq 0
loadavg_end=$(cat /proc/loadavg)
# What was read and what came back, per line.
jq -s '(map(select(.event == "line_found")) | map({key: (.generation | tostring), value: .text}) | from_entries) as $src
  | map(select(.event == "translation")) | map({generation, source: $src[.generation | tostring], translation: .text, translator})' \
  "$plog" >"$out/$p-translations.json" 2>/dev/null
jq -n --arg kind "$kind" --argjson disp "$disp" --arg models "$models_mode" --arg la0 "$loadavg_start" --arg la1 "$loadavg_end" \
  --arg overlay_after "$(awk "BEGIN{print $t_overlay - $t_start}")" \
  --argjson ocr "$(jq -c -s 'map(select(.event == "summary"))[-1].ocr_total_ms // null' "$plog" 2>/dev/null || echo null)" \
  '{kind: $kind, display: $disp, models: $models, loadavg_start: $la0, loadavg_end: $la1, seconds_to_overlay: ($overlay_after | tonumber), ocr_total_ms: $ocr}' \
  >"$out/$p-meta.json"
finish
