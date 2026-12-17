#!/usr/bin/env bash
# Format check for a ttft run (docs/phase2/translators.md): counts the defects
# the S3 report describes, which chrF barely sees. Prints one JSON object with
# counts and up to 8 example ids per check.
#
#   errors               request failed (no answer)
#   speaker_echo_raw     the raw answer starts with the speaker's name plus ':' ',' '「' or a quote
#                        (dialogue lines only; "Kaede, "…"" in S3)
#   speaker_echo_left    the same, still there after the harness's clean-up (what scoring saw)
#   wrapping_quotes_raw  the raw answer is wrapped in one pair of quotes or brackets
#   multi_line           the raw answer has more than one non-empty line
#   meta_commentary      the cleaned answer talks about the task (markers from the product's
#                        clean.rs `is_meta`, plus "translat", "japanese", "note:", "romaji")
#   japanese_left        the cleaned answer still holds kana or kanji
#   empty                the cleaned answer is empty
#   too_long             the cleaned answer is over 3x the reference's length plus 20 characters
#
# Usage (repo root, inside `nix develop` for jq): spikes/ttft/scripts/format-check.sh RUN.jsonl [LINES.jsonl]
# LINES defaults to eval/mt/vn-lines-v1.jsonl (speakers and references come from it).
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
run=$1
src=${2:-$root/eval/mt/vn-lines-v1.jsonl}
jq -n --slurpfile recs "$run" --slurpfile src "$src" '
  ($src | map({key: .id, value: .}) | from_entries) as $by_id
  | [$recs[] | select(.kind == "line")] as $lines
  | def esc: gsub("(?<c>[.*+?^${}()|\\[\\]\\\\])"; "\\\(.c)");
    def echo($t; $l):
      ($l.register != "narration" and $l.speaker != "ナレーション")
      and ([$l.speaker_en, $l.speaker] | any(. as $n | ($t | ltrimstr(" ")) | test("^" + ($n | esc) + "\\s*([:：,、「『\"“]|\\s-)"; "i")));
    def wrapped($t; $l):
      ($t | gsub("^\\s+|\\s+$"; "")) as $s
      | ($l.ja | test("^[「『\"“]") | not)
        and ([["\"","\""], ["“","”"], ["「","」"], ["『","』"]]
             | any(. as [$o, $c] | ($s | startswith($o)) and ($s | endswith($c)) and ($s | length) >= 2));
    def nonempty_lines($t): [$t | split("\n")[] | select(test("\\S"))] | length;
    def meta($t):
      ($t | ascii_downcase) as $d
      | ["output contract", "speaker name", "translate only", "translation of the line",
         "the translation", "correct output", "correct reply", "correct translation", "as an ai",
         "i need to output", "can\u0027t translate", "cannot translate", "unable to translate",
         "ocr garble", "ocr error", "the correct text", "translat", "japanese", "note:", "romaji"]
        | any(. as $m | $d | contains($m));
    def jp($t): $t | test("[\\p{Hiragana}\\p{Katakana}\\p{Han}]");
  [ $lines[] | select(.ok == true) | . as $r | $by_id[$r.id] as $l
    | ($r.raw_text // "") as $raw | ($r.hyp // "") as $hyp
    | {id: $r.id, f: {
        speaker_echo_raw: echo($raw; $l),
        speaker_echo_left: echo($hyp; $l),
        wrapping_quotes_raw: wrapped($raw; $l),
        multi_line: (nonempty_lines($raw) > 1),
        meta_commentary: meta($hyp),
        japanese_left: jp($hyp),
        empty: ($hyp | test("\\S") | not),
        too_long: (($hyp | length) > 3 * ($l.en | length) + 20)
      }} ] as $flags
  | ($flags[0].f // {} | keys_unsorted) as $checks
  | {
      run: ($lines[0].run_id // null),
      model: ($lines[0].model // null),
      lines: ($lines | length),
      errors: ([$lines[] | select(.ok != true)] | length),
      error_examples: [$lines[] | select(.ok != true) | {id, error: (.error // "" | .[:200])}][:4]
    }
    + ([$checks[] as $c | {key: $c, value: ([$flags[] | select(.f[$c])] | length)}] | from_entries)
    + {examples: ([$checks[] as $c | {key: $c, value: ([$flags[] | select(.f[$c]) | .id][:8])}] | from_entries)}
'
