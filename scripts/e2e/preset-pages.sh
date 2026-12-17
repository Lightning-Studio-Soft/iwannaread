#!/usr/bin/env bash
# The Manga and Books & web presets on a still page (docs/phase2/presets.md):
# `iwannaread run --capture card:frames:DIR` plays one synthetic page as the
# card, the preset is picked through Settings' control (`ctl setting preset`,
# what the Preset list sends), and the pipeline must read every line of the
# page with that preset's timing. OPUS-MT translates (the preset's note goes
# only to the AI engines; OPUS-MT takes none, and the log says which).
#
#   scripts/e2e/preset-pages.sh manga|books <display> <out-dir>
#
#   manga  a page with three speech bubbles in vertical text and one
#          horizontal caption
#   books  a page of four horizontal paragraphs of prose
#
# The pages are drawn here with ImageMagick and Noto Sans CJK from original
# lines (licence-clean); `<out>/<preset>-page.png` and `-truth.txt` keep them.
# Through a card the display is the mirror, as for any console; what the
# preset sets for a PC window's display is unit-tested (iwr_store::preset).
# Build first: cargo build --release -p iwannaread; cargo build -p iwr-wl-input
# Displays 300-304.
set -uo pipefail
preset=${1:?manga or books}; disp=${2:?display}; out=${3:?out dir}
case $preset in manga | books) ;; *) echo "manga or books" >&2; exit 2 ;; esac
comp=sway
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
rel=$root/target/${IWR_E2E_PROFILE:-release}
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_SETUP=1 IWR_NO_MODEL_DOWNLOAD=1
export IWR_MODELS_DIR=${IWR_MODELS_DIR:-$root/.cache/models}
font=${IWR_FONT_REGULAR:?run inside nix develop}
p=$out/$preset
rm -f "$p"-* 2>/dev/null
frames=$state/frames; mkdir -p "$frames"

# The page.
case $preset in
  manga)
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
    ;;
  books)
    printf '%s\n' "港町の朝は、いつも汽笛の音で始まる。" "少女は窓を開けて、遠くの灯台を見つめた。" \
      "昨日届いた手紙には、古い地図が一枚だけ入っていた。" "彼女はそれを鞄にしまい、静かに家を出た。" >"$p-truth.txt"
    args=(-size 1200x1600 xc:'#f6f1e4' -fill '#222' -font "$font" -pointsize 40)
    y=260
    while IFS= read -r line; do args+=(-annotate "+120+$y" "$line"); y=$((y + 150)); done <"$p-truth.txt"
    ;;
esac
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
countlog() { local n; n=$(grep -c "\"event\":\"$2\"" "$1" 2>/dev/null); echo "${n:-0}"; }
# logged <log> <event> [n]: at least n such events (a function, so a wait re-reads the log).
logged() { [ "$(countlog "$1" "$2")" -ge "${3:-1}" ]; }
cat /proc/loadavg >"$p-loadavg.txt"

"$bin/iwannaread" run --capture "card:frames:$frames" --translator opus-mt --tm off \
  --log "$p-pipeline.jsonl" --overlay-log "$p-overlay.jsonl" >"$p-app.stderr" 2>&1 &
app_pid=$!
wait_until 300 ctl status >/dev/null 2>&1 || { echo "no overlay"; exit 1; }
wait_until 300 logged "$p-pipeline.jsonl" capture_started
# The preset, as Settings' Preset list picks it: saved, and translating restarts.
ctl setting preset "$preset" >/dev/null
wait_until 300 logged "$p-pipeline.jsonl" capture_started 2
check preset_saved grep -q "preset = \"$preset\"" "$XDG_CONFIG_HOME/iwannaread/config.toml"
want_settle=$([ "$preset" = manga ] && echo 300 || echo 400)
check preset_timing_saved grep -q "settle_ms = $want_settle" "$XDG_CONFIG_HOME/iwannaread/config.toml"
cp "$XDG_CONFIG_HOME/iwannaread/config.toml" "$p-saved-config.toml"
check preset_logged jq -se --arg p "$preset" 'any(.[]; .event == "preset" and .preset == $p)' "$p-overlay.jsonl"
# Every line read, then translated.
lines=$(wc -l <"$p-truth.txt")
wait_until 600 logged "$p-pipeline.jsonl" translation "$lines"
sleep 3
move 5 5; sleep 0.5
shot "$preset-01-mirror.png"
# What OCR read after the restart (the last OCR of the page), against the truth.
jq -sc '[.[] | select(.event == "ocr")] | last | [.lines[].text]' "$p-pipeline.jsonl" >"$p-read.json"
jq -sc '[.[] | select(.event == "translation") | .text]' "$p-pipeline.jsonl" >"$p-translations.json"
score() {
  nix shell nixpkgs#python3 -c python3 -I - "$p-truth.txt" "$p-read.json" <<'PY'
import json, sys, unicodedata
# NFKC on both sides: the reader returns ASCII "?" for "？" (same character
# for the translator); the raw CER is kept next to it.
nfkc = lambda t: unicodedata.normalize("NFKC", t)
truth = [l.strip() for l in open(sys.argv[1], encoding="utf-8") if l.strip()]
read = json.load(open(sys.argv[2], encoding="utf-8"))
joined = "".join("".join(r.split()) for r in read)
def cer(t, j):
    # Edits from `t` to its best-matching substring of the joined read
    # (bubbles may split a line): free start and end in `j`.
    prev = [0] * (len(j) + 1)
    for i, ct in enumerate(t, 1):
        cur = [i]
        for k, cj in enumerate(j, 1):
            cur.append(min(prev[k] + 1, cur[k - 1] + 1, prev[k - 1] + (ct != cj)))
        prev = cur
    return round(min(prev) / len(t), 3)
out = [{"line": t, "cer": cer(nfkc(t), nfkc(joined)), "cer_raw": cer(t, joined)} for t in truth]
print(json.dumps({"lines": out, "mean_cer": round(sum(o["cer"] for o in out) / len(out), 3)}, ensure_ascii=False))
PY
}
score >"$p-score.json"
cat "$p-score.json"
check every_line_read_cer_at_most_0.1 jq -e '[.lines[].cer] | max <= 0.1' "$p-score.json"
check translated_with_opus_mt \
  jq -se '[.[] | select(.event == "translation")] | length > 0 and all(.translator == "opus-mt")' "$p-pipeline.jsonl"
if [ "$preset" = manga ]; then
  # Read as columns: a line box much taller than wide, holding several characters.
  check vertical_lines_read jq -se '[.[] | select(.event == "ocr")] | last
    | [.lines[] | select(.bbox.height > 2 * .bbox.width and (.text | length) >= 3)] | length >= 3' "$p-pipeline.jsonl"
fi
{
  echo "{\"preset\":\"$preset\",\"checks\":["
  (IFS=,; echo "${results[*]}")
  echo "]}"
} | jq . >"$p-results.json"
echo "results: $p-results.json (fail=$fail)"
exit $fail
