#!/usr/bin/env bash
# Release QA, i18n (docs/phase2/release-qa.md): the overlay draws the
# Japanese original and translations in every Settings target language
# (English, Español, Português, Français, Deutsch, Русский) with the bundled
# Noto Sans CJK, on nested sway, through `ctl line/delta/done`.
#
#   nix develop -c scripts/qa/i18n.sh <display> <out-dir> [iwannaread]
set -uo pipefail
comp=sway
disp=${1:?display}; out=${2:?out dir}
# shellcheck source=../e2e/lib.sh
source "$(dirname "$0")/../e2e/lib.sh"
app=${3:-$root/.cache/packaging/nix-result/bin/iwannaread}
p=i18n
rm -f "$out/$p"-*
e2e_start
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
export IWR_NO_HOTKEYS=1 IWR_NO_SETUP=1 IWR_NO_TRAY=1 XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data
ctl() { "$app" ctl "$@"; }
env -u IWR_FONT_REGULAR -u IWR_FONT_BOLD -u LD_LIBRARY_PATH "$app" overlay --panel 80,420,1120,330 --log "$out/$p-overlay.jsonl" \
  >"$out/$p-overlay.stderr" 2>&1 &
ov=$!
trap 'ctl quit >/dev/null 2>&1; sleep 1; kill $ov 2>/dev/null; e2e_cleanup' EXIT
for _ in $(seq 100); do ctl status >/dev/null 2>&1 && break; sleep 0.1; done
check overlay_up ctl status
ctl setting show-original below >/dev/null
check original_shown_below grep -q 'show_original = "below"' "$XDG_CONFIG_HOME/iwannaread/config.toml"
src="雨がやっと止んだね。川沿いを歩いて帰ろうか？"
i=0
while IFS='|' read -r tag text; do
  i=$((i + 1))
  ctl line "$i" "$src" "葵" >/dev/null; ctl delta "$i" "$text" >/dev/null; ctl done "$i" >/dev/null
  sleep 1; move 1275 6
  ctl status >"$out/$p-$tag-status.json"
  check "${tag}_text_drawn" jq -e --arg t "$text" '.text == $t or (.text | contains($t))' "$out/$p-$tag-status.json"
  shot "$(printf '%s-%02d-%s.png' "$p" "$i" "$tag")"
done <<'LINES'
en|It's finally stopped raining. Shall we walk home along the river?
es|Por fin dejó de llover. ¿Volvemos a casa caminando junto al río?
pt|Finalmente parou de chover. Vamos voltar para casa pela margem do rio?
fr|Il a enfin cessé de pleuvoir. On rentre à pied le long de la rivière ?
de|Endlich hat es aufgehört zu regnen. Gehen wir am Fluss entlang nach Hause?
ru|Наконец-то дождь кончился. Пойдём домой вдоль реки?
LINES
{ echo "{\"kind\":\"i18n\",\"pass\":$([ "$fail" = 0 ] && echo true || echo false),\"checks\":["; (IFS=,; echo "${results[*]}"); echo "]}"; } | jq . >"$out/$p-results.json"
command -v oxipng >/dev/null && oxipng -o 3 --strip safe -q "$out/$p"-*.png 2>/dev/null
mv -f "$out/wl-input.log" "$out/$p-wl-input.log" 2>/dev/null
echo "results: $out/$p-results.json (fail=$fail)"
exit "$fail"
