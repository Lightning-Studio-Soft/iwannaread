#!/usr/bin/env bash
# Vertical (tategaki) text in place: the Manga preset's synthetic page
# (scripts/e2e/preset-pages.sh on lane setup-presets, the same drawing)
# played as a capture card (`iwannaread run --capture card:frames:DIR`), so
# the display is the mirror. OPUS-MT translates. docs/phase2/overlay-polish.md
# "Vertical text".
#
#   nix develop -c scripts/e2e/manga-vertical.sh <display> <out-dir>
#
# Checks, from the pipeline log and the overlay's status:
#   - the columns of one bubble are one block, read right to left;
#   - every block got its own translation (no column taken for a caption's
#     speaker, which left "おじいさんだよ" untranslated);
#   - every drawn block fits, at 14 px or more, and covers its original.
# Build first: cargo build -p iwannaread -p iwr-wl-input (IWR_E2E_PROFILE=
# release for a release build). Displays 305-309 (this lane's).
set -uo pipefail
disp=${1:?display}; out=${2:?out dir}
comp=sway
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
rel=$root/target/${IWR_E2E_PROFILE:-debug}
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_SETUP=1 IWR_NO_MODEL_DOWNLOAD=1
export IWR_MODELS_DIR=${IWR_MODELS_DIR:-$root/.cache/models}
font=${IWR_FONT_REGULAR:?run inside nix develop}
p=$out/manga
rm -f "$p"-* 2>/dev/null
frames=$state/frames; mkdir -p "$frames"

printf '%s\n' "待って！" "この手紙、だれが書いたの？" "灯台守のおじいさんだよ" "その夜、港は静かだった。" >"$p-truth.txt"
args=(-size 1200x1700 xc:white -fill none -stroke black -strokewidth 4)
args+=(-draw "ellipse 980,330 110,260 0,360" -draw "ellipse 640,420 120,360 0,360" -draw "ellipse 300,1080 120,340 0,360")
args+=(-draw "rectangle 160,1500 1040,1600")
args+=(-stroke none -fill black -font "$font" -pointsize 52)
col() { # col X Y TEXT: one character per row, top to bottom
  local x=$1 y=$2 t=$3 i
  for ((i = 0; i < ${#t}; i++)); do args+=(-annotate "+$x+$((y + i * 60))" "${t:i:1}"); done
}
col 954 180 "待って！"
# Two columns, right to left, as a vertical bubble reads.
col 664 150 "この手紙、"
col 594 150 "だれが書いたの？"
col 304 830 "灯台守の"
col 234 830 "おじいさんだよ"
args+=(-pointsize 48 -annotate +250+1568 "その夜、港は静かだった。")
magick "${args[@]}" "$frames/page.png" || exit 2
cp "$frames/page.png" "$p-page.png"

e2e_start
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
app_pid=
finish() {
  if [ -n "$app_pid" ]; then ctl quit >/dev/null 2>&1; sleep 0.5; kill "$app_pid" 2>/dev/null; fi
  e2e_cleanup
}
trap finish EXIT
bin=$rel
wait_until() { local n=$1 i; shift; for i in $(seq "$n"); do "$@" && return 0; sleep 0.1; done; return 1; }
cat /proc/loadavg >"$p-loadavg.txt"

"$bin/iwannaread" run --capture "card:frames:$frames" --translator opus-mt --tm off \
  --log "$p-pipeline.jsonl" --overlay-log "$p-overlay.jsonl" >"$p-app.stderr" 2>&1 &
app_pid=$!
wait_until 300 ctl status >/dev/null 2>&1 || { echo "no overlay"; exit 1; }
# Every block translated (blocks_done), then drawn.
wait_until 900 jq -se 'any(.[]; .event == "blocks_done")' "$p-pipeline.jsonl" >/dev/null 2>&1
sleep 3
move 5 5; sleep 0.5
shot manga-01-mirror.png
s=$(status)
echo "$s" >"$p-status.json"
found=$(jq -sc '[.[] | select(.event == "blocks_found")] | last | .blocks' "$p-pipeline.jsonl")
done_=$(jq -sc '[.[] | select(.event == "blocks_done")] | last' "$p-pipeline.jsonl")
sent=$(jq -sc '[.[] | select(.event == "blocks_sent")] | last' "$p-pipeline.jsonl")
jq -c '[.[] | {source, vertical: (.rect.height > 1.5 * .rect.width), rect: (.rect | map_values(round))}]' <<<"$found" | tee "$p-blocks.json"
jq -c '.texts' <<<"$done_" | tee "$p-translations.json"
# The two-column bubble is one block, read right to left.
# OCR drops the "、" at the first column's foot (docs/phase2/presets.md).
check bubble_columns_are_one_block jq -e 'any(.[]; (.source | gsub("[\\s、。,.?？!！]"; "")) == "この手紙だれが書いたの")' <<<"$found"
check read_as_columns test "$(jq '[.[] | select(.rect.height > 1.5 * .rect.width)] | length' <<<"$found")" -ge 3
check no_column_is_a_speaker jq -e '.speakers | all(. == null)' <<<"$sent"
check every_block_translated test "$(jq '.to_translate' <<<"$sent")" = "$(jq length <<<"$found")"
# No Japanese left in any translation.
check no_text_left_untranslated jq -e '.texts | length > 0 and all(test("[\\p{Hiragana}\\p{Katakana}\\p{Han}]") | not)' <<<"$done_"
jq -c '[.blocks[] | {text, size: .text_size, fits, rect: (.rect | map_values(round)), original: (.original | map_values(round))}]' <<<"$s" | tee "$p-drawn.json"
check every_block_drawn test "$(jq '.blocks | length' <<<"$s")" = "$(jq length <<<"$found")"
check every_block_fits jq -e '.blocks | length > 0 and all(.fits)' <<<"$s"
check text_at_least_14px jq -e '.blocks | all(.text_size >= 14)' <<<"$s"
check blocks_cover_their_originals jq -e '.blocks | all(.rect as $r | .original as $o
  | $r.x <= $o.x + 1 and $r.y <= $o.y + 1 and $r.x + $r.width >= $o.x + $o.width - 1
  and $r.y + $r.height >= $o.y + $o.height - 1)' <<<"$s"
{
  echo "{\"part\":\"manga-vertical\",\"loadavg\":\"$(cat "$p-loadavg.txt")\",\"checks\":["
  (IFS=,; echo "${results[*]}")
  echo "]}"
} | jq . >"$p-results.json"
echo "results: $p-results.json (fail=$fail)"
exit $fail
