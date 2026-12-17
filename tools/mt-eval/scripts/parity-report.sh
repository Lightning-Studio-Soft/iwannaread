#!/usr/bin/env bash
# CLI-level parity check: the sacreBLEU command-line tool versus `mt-eval txt`
# on the 40 sentence pairs in tests/fixtures/parity-pairs.json, for chrF and
# chrF++, sentence-level and corpus-level. Writes the comparison table to
# docs/verification/phase0/ttft/. (The bit-exact library-level check is the
# cargo test `sacrebleu_parity`.)
# Usage, from the repo root: tools/mt-eval/scripts/parity-report.sh
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
out=docs/verification/phase0/ttft
rev=$(sed -n '/"nixpkgs": {/,/"rev"/s/.*"rev": "\([0-9a-f]*\)".*/\1/p' flake.lock | head -1)
sb() { nix shell "github:NixOS/nixpkgs/$rev#python3Packages.sacrebleu" -c sacrebleu "$@"; }

nix develop -c bash -c "
  set -euo pipefail
  jq -r '.[].hyp' tools/mt-eval/tests/fixtures/parity-pairs.json > $out/chrf-parity-hyp.txt
  jq -r '.[].ref' tools/mt-eval/tests/fixtures/parity-pairs.json > $out/chrf-parity-ref.txt
  cargo build --quiet --release --manifest-path tools/mt-eval/Cargo.toml
"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for wo in 0 2; do
  sb $out/chrf-parity-ref.txt -i $out/chrf-parity-hyp.txt -m chrf --chrf-word-order $wo -w 16 > "$tmp/sb-corpus-$wo.json"
  sb $out/chrf-parity-ref.txt -i $out/chrf-parity-hyp.txt -m chrf --chrf-word-order $wo -w 16 -sl \
    | sed 's/.* = //' > "$tmp/sb-sent-$wo.txt"
  tools/mt-eval/target/release/mt-eval txt --hyp $out/chrf-parity-hyp.txt --ref $out/chrf-parity-ref.txt \
    --word-order $wo --sentence-level > "$tmp/ours-$wo.json"
done
nix develop -c bash -c "
  set -euo pipefail
  jq -n -r --slurpfile pairs tools/mt-eval/tests/fixtures/parity-pairs.json \
    --rawfile s0 $tmp/sb-sent-0.txt --rawfile s2 $tmp/sb-sent-2.txt \
    --slurpfile o0 $tmp/ours-0.json --slurpfile o2 $tmp/ours-2.json '
    def nums(s): s | split(\"\n\") | map(select(length > 0) | tonumber);
    (nums(\$s0)) as \$a0 | (nums(\$s2)) as \$a2 |
    [\"pair\",\"note\",\"sacrebleu_chrf\",\"mteval_chrf\",\"abs_diff_chrf\",\"sacrebleu_chrfpp\",\"mteval_chrfpp\",\"abs_diff_chrfpp\"],
    (range(0; \$pairs[0] | length) as \$i |
      [\$i, \$pairs[0][\$i].note, \$a0[\$i], \$o0[0].sentences[\$i], ((\$a0[\$i] - \$o0[0].sentences[\$i]) | fabs),
       \$a2[\$i], \$o2[0].sentences[\$i], ((\$a2[\$i] - \$o2[0].sentences[\$i]) | fabs)])
    | @csv' > $out/chrf-sacrebleu-parity.csv
  jq -n --slurpfile c0 $tmp/sb-corpus-0.json --slurpfile c2 $tmp/sb-corpus-2.json \
    --slurpfile o0 $tmp/ours-0.json --slurpfile o2 $tmp/ours-2.json \
    --slurpfile pairs tools/mt-eval/tests/fixtures/parity-pairs.json \
    --rawfile csv $out/chrf-sacrebleu-parity.csv '
    (\$csv | split(\"\n\") | .[1:] | map(select(length>0) | split(\",\")) ) as \$rows |
    {n_pairs: (\$pairs[0] | length),
     sacrebleu: {chrf: \$c0[0], chrfpp: \$c2[0]},
     mteval: {chrf: {name: \$o0[0].name, score: \$o0[0].corpus, signature: \$o0[0].signature},
              chrfpp: {name: \$o2[0].name, score: \$o2[0].corpus, signature: \$o2[0].signature}},
     corpus_abs_diff: {chrf: ((\$c0[0].score - \$o0[0].corpus) | fabs), chrfpp: ((\$c2[0].score - \$o2[0].corpus) | fabs)},
     max_sentence_abs_diff_chrf: ([\$rows[] | .[-4] | tonumber] | max),
     max_sentence_abs_diff_chrfpp: ([\$rows[] | .[-1] | tonumber] | max),
     note: \"sacreBLEU CLI sentence scores are printed with -w 16 (16 decimals), so diffs below 1e-13 are print rounding. The cargo test sacrebleu_parity compares the Python API at full precision and requires bit-identical results.\"}' \
    > $out/chrf-sacrebleu-parity.json
  cat $out/chrf-sacrebleu-parity.json
"
