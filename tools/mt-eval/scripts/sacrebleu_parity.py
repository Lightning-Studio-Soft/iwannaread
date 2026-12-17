"""Compute reference chrF/chrF++ scores with sacreBLEU for the parity fixture.

Usage: python3 -I sacrebleu_parity.py PAIRS_JSON OUT_JSON

Reads [{"hyp": ..., "ref": ...}, ...] and writes, for several CHRF
configurations, sacreBLEU's sentence-level and corpus-level scores plus its
signature. tests/sacrebleu_parity.rs checks mt-eval against this file.
"""
import json
import sys

import sacrebleu
from sacrebleu.metrics import CHRF

CONFIGS = [
    dict(char_order=6, word_order=0, beta=2),  # chrF (sacreBLEU default)
    dict(char_order=6, word_order=2, beta=2),  # chrF++
    dict(char_order=6, word_order=0, beta=2, lowercase=True),
    dict(char_order=6, word_order=2, beta=2, eps_smoothing=True),
    dict(char_order=6, word_order=0, beta=2, whitespace=True),
    dict(char_order=4, word_order=1, beta=1),
]

def main():
    pairs = json.load(open(sys.argv[1], encoding="utf-8"))
    hyps = [p["hyp"] for p in pairs]
    refs = [p["ref"] for p in pairs]
    out = {"sacrebleu_version": sacrebleu.__version__, "n_pairs": len(pairs), "configs": []}
    for cfg in CONFIGS:
        full = dict(lowercase=False, whitespace=False, eps_smoothing=False)
        full.update(cfg)
        metric = CHRF(**full)
        corpus = metric.corpus_score(hyps, [refs])
        sentences = [metric.sentence_score(h, [r]).score for h, r in zip(hyps, refs)]
        out["configs"].append({
            **full,
            "name": corpus.name,
            "signature": str(metric.get_signature()),
            "corpus": corpus.score,
            "sentences": sentences,
        })
    with open(sys.argv[2], "w", encoding="utf-8") as f:
        json.dump(out, f, ensure_ascii=False, indent=1)
        f.write("\n")

main()
