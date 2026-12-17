#!/usr/bin/env bash
# Every pipeline e2e configuration (scripts/e2e/pipeline.sh), one after the
# other: each pins the app to CPUs 0-3, so overlapping runs would measure each
# other. Writes <out>/<run>/ per run, plus summary.md and overview.png.
#
#   scripts/e2e/pipeline-all.sh [out-dir]      default docs/verification/phase1/pipeline
#
# Environment:
#   IWR_LLAMA_URL   a running llama.cpp server with Sugoi-14B (the *-llama runs
#                   are skipped when it does not answer), e.g. http://127.0.0.1:18474/v1
#   IWR_ENV_FILE    a file with OPENROUTER_API_KEY (the openrouter run is skipped without)
#   IWR_PIPELINE_ONLY="name ..."  run only these
#
# Displays 201-209. Build first (see pipeline.sh).
set -uo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
out=${1:-$root/docs/verification/phase1/pipeline}
mkdir -p "$out"; out=$(cd "$out" && pwd)

# name           desktop display test  environment
runs=(
  "cosmic-vn            cosmic 201 vn"
  "kde-vn               kde    202 vn"
  "cosmic-area          cosmic 203 area"
  "kde-area             kde    204 area"
  "cosmic-vn-llama      cosmic 205 vn    IWR_TRANSLATOR=llama"
  "kde-vn-llama         kde    206 vn    IWR_TRANSLATOR=llama"
  "cosmic-vn-openrouter cosmic 207 vn    IWR_TRANSLATOR=openrouter"
  "cosmic-guard         cosmic 208 guard"
  "cosmic-area-pixel-font cosmic 209 area IWR_PIXEL_FONT=1"
)
# A run expected to fail, and the check that must be the reason. With the
# pixel font, OCR reads the same lyric slightly differently each time it shows,
# so the translation memory misses it. Glyph coverage used to fail here too,
# until blocks on a flat background started covering their whole flat region,
# glyphs the detector missed included.
declare -A expected_fail=([cosmic-area-pixel-font]=known_lyrics_shown_at_once_from_memory)

llama_ok=0
if [ -n "${IWR_LLAMA_URL:-}" ] && curl -s -m 3 "${IWR_LLAMA_URL%/v1}/health" | grep -q ok; then llama_ok=1; fi
for r in "${runs[@]}"; do
  read -r name comp disp test envs <<<"$r"
  if [ -n "${IWR_PIPELINE_ONLY:-}" ] && ! grep -qw -- "$name" <<<"$IWR_PIPELINE_ONLY"; then continue; fi
  case $envs in
  *llama*) [ $llama_ok = 1 ] || { echo "$name: skipped (no llama.cpp server at ${IWR_LLAMA_URL:-unset})"; continue; } ;;
  *openrouter*) [ -n "${IWR_ENV_FILE:-}" ] || { echo "$name: skipped (no IWR_ENV_FILE)"; continue; } ;;
  esac
  rm -rf "${out:?}/$name"
  # shellcheck disable=SC2086
  env $envs "$root/scripts/e2e/pipeline.sh" "$comp" "$disp" "$out/$name" "$test" >"$out/$name.log" 2>&1
  echo "$name: exit $?"
done

# The summary: checks, and the latency the budget is about, per run.
{
  echo "| Run | Desktop | Test | Engine | Checks passed | Failed | (a) shown→OCR p95 ms | (b) shown→first words p50 / p95 ms | gate settled→first words p95 ms | Load average (start → end) |"
  echo "|---|---|---|---|---:|---:|---:|---:|---:|---|"
  for r in "${runs[@]}"; do
    read -r name _ <<<"$r"
    f=$out/$name/results.json
    [ -f "$f" ] || continue
    jq -r --arg name "$name" --arg xf "${expected_fail[$name]:-}" --slurpfile meta "$out/$name/meta.json" '
      def ms: if . == null then "–" else (. * 10 | round / 10 | tostring) end;
      [.checks[], (.report.checks // [])[]] as $c
      | ($c | map(select(.pass | not)) | map(.check)) as $failed
      | "| \($name) | \(.compositor) | \(.test) | \(.report.engine // .translator) | \($c | map(select(.pass)) | length) | \($failed | length)\(if $xf != "" then " (expected: \($xf))" else "" end) | \(.report.budget.a_line_shown_to_ocr_done_ms.p95 | ms) | \(.report.budget.b_line_shown_to_first_words_presented_ms.p50 | ms) / \(.report.budget.b_line_shown_to_first_words_presented_ms.p95 | ms) | \(.report.budget.gate_settled_to_first_words_presented_ms.p95 | ms) | \($meta[0].loadavg_start | split(" ")[0:3] | join(" ")) → \($meta[0].loadavg_end | split(" ")[0:3] | join(" ")) |"' "$f"
  done
} >"$out/summary.md"
cat "$out/summary.md"

# One overview: a row per run, a few frames each.
font=$(fc-match -f '%{file}' "DejaVu Sans")
rows=()
for r in "${runs[@]}"; do
  read -r name _ _ test _ <<<"$r"
  case $test in
  vn) frames=(01-first-line 03-line-02 08-line-07 14-paused) ;;
  area) frames=(02-picker-with-candidates 04-in-place 06-lyric-02 07-lyric-03) ;;
  guard) frames=(01-first-line 02-cover-on-output-capture 03-in-place-refused-shown-as-copy) ;;
  esac
  files=()
  for f in "${frames[@]}"; do [ -f "$out/$name/$f.png" ] && files+=("$out/$name/$f.png"); done
  [ ${#files[@]} -gt 0 ] || continue
  montage "${files[@]}" -background "#20232a" -resize 400x250 -gravity center -extent 400x250 \
    -tile 4x1 -geometry +3+3 "$out/.row.png"
  magick "$out/.row.png" -gravity west -background "#20232a" -splice 230x0 -font "$font" -fill white \
    -pointsize 18 -annotate +10+0 "$name" "$out/.row-$name.png"
  rows+=("$out/.row-$name.png")
done
if [ ${#rows[@]} -gt 0 ]; then
  magick "${rows[@]}" -background "#20232a" -append -depth 8 "$out/overview.png"
  rm -f "$out"/.row*.png
fi
if command -v oxipng >/dev/null; then oxipng -o 3 --strip safe -q "$out"/overview.png; fi
# Exit status: every run passed, except expected failures failing exactly as expected.
fail=0
for r in "${runs[@]}"; do
  read -r name _ <<<"$r"
  f=$out/$name/results.json
  [ -f "$f" ] || continue
  failed=$(jq -r '[.checks[], (.report.checks // [])[]] | map(select(.pass | not) | .check) | join(" ")' "$f")
  if [ -n "${expected_fail[$name]:-}" ]; then
    grep -qw "${expected_fail[$name]}" <<<"$failed" || { echo "$name: expected $name to fail ${expected_fail[$name]}"; fail=1; }
  elif [ -n "$failed" ]; then
    echo "$name: failed $failed"; fail=1
  fi
done
exit $fail
