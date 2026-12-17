"""MetricX-24 (hybrid, reference-based) on CPU for the iwannaread MT eval set.

Model: google/metricx-24-hybrid-large-v2p6 (Apache-2.0), tokenizer google/mt5-large.
Scores are 0 (perfect) to 25 (worst); lower is better.

This follows google-research/metricx (Apache-2.0):
  * metricx24/predict.py: input "source: {src} candidate: {hyp} reference: {ref}",
    mT5 tokenizer, max length 1536, the trailing EOS removed, right padding;
  * metricx24/models.py MT5ForRegression: encoder, then one decoder step from
    token 0; the prediction is the logit of token 250089 (<extra_id_10>),
    clamped to [0, 25]. The checkpoint's weights have the same names as
    transformers' MT5ForConditionalGeneration, whose forward pass with
    decoder_input_ids=[[0]] computes exactly that logit. The checkpoint config
    has tie_word_embeddings=false, so neither MetricX nor transformers scales
    the decoder output by d_model**-0.5 (checked against transformers 5.17).
  * Tokenisation uses spiece.model through SentencePiece directly, the model
    the reference T5 tokenizer wraps; the HF fast tokenizer is only compared.

Usage:
  python3 -I metricx24.py --model DIR --tokenizer DIR --refs vn-lines-v1.jsonl \
      --hyps run.jsonl --out metricx.json [--batch-size 8] [--threads 16] [--limit N]
"""
import argparse
import json
import os
import platform
import statistics
import sys
import time

import sentencepiece as spm
import torch
import transformers
from transformers import AutoTokenizer, MT5ForConditionalGeneration

TOKEN_ID = 250089  # <extra_id_10>
MAX_LEN = 1536


def read_jsonl(path):
    with open(path, encoding="utf-8") as f:
        return [json.loads(l) for l in f if l.strip()]


def make_input(src, hyp, ref):
    return "source: " + src + " candidate: " + hyp + " reference: " + ref


def encode(sp, text):
    """predict.py: tokenizer(max_length=1536, truncation=True) appends EOS,
    then the EOS is removed, leaving at most 1535 SentencePiece ids."""
    return sp.encode(text)[:MAX_LEN - 1]


def score(model, sp, triples, batch_size):
    preds = []
    for i in range(0, len(triples), batch_size):
        batch = triples[i:i + batch_size]
        ids = [encode(sp, make_input(*t)) for t in batch]
        width = max(len(x) for x in ids)
        input_ids = torch.full((len(ids), width), 0, dtype=torch.long)  # <pad> = 0
        mask = torch.zeros((len(ids), width), dtype=torch.long)
        for j, x in enumerate(ids):
            input_ids[j, :len(x)] = torch.tensor(x)
            mask[j, :len(x)] = 1
        dec = torch.zeros((len(ids), 1), dtype=torch.long)
        with torch.inference_mode():
            logits = model(input_ids=input_ids, attention_mask=mask, decoder_input_ids=dec).logits
        preds.extend(torch.clamp(logits[:, 0, TOKEN_ID], 0, 25).tolist())
    return preds


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", required=True)
    ap.add_argument("--tokenizer", required=True)
    ap.add_argument("--refs", required=True)
    ap.add_argument("--hyps", required=True)
    ap.add_argument("--hyp-field", default="hyp")
    ap.add_argument("--out", required=True)
    ap.add_argument("--batch-size", type=int, default=8)
    ap.add_argument("--threads", type=int, default=0)
    ap.add_argument("--limit", type=int, default=0)
    a = ap.parse_args()
    if a.threads:
        torch.set_num_threads(a.threads)

    t0 = time.time()
    # Canonical mT5 tokenisation: the SentencePiece model itself. The HF fast
    # tokenizer is loaded only to report how often it would disagree.
    sp = spm.SentencePieceProcessor(model_file=os.path.join(a.tokenizer, "spiece.model"))
    hf_tok = AutoTokenizer.from_pretrained(a.tokenizer)
    model, info = MT5ForConditionalGeneration.from_pretrained(
        a.model, dtype=torch.float32, output_loading_info=True)
    model.eval()
    load_s = time.time() - t0
    missing = [k for k in info.get("missing_keys", []) if k]
    if missing:
        sys.exit(f"weights missing from the checkpoint, scores would be meaningless: {missing[:10]}")
    print(f"loaded in {load_s:.1f} s; unexpected keys: {info.get('unexpected_keys')}", file=sys.stderr)

    lines = read_jsonl(a.refs)
    hyps = {r["id"]: r.get(a.hyp_field) for r in read_jsonl(a.hyps) if r.get("id")}
    rows = [l for l in lines if isinstance(hyps.get(l["id"]), str)]
    if a.limit:
        rows = rows[:a.limit]

    # Self-check: a reference scored against itself must be near 0, an
    # unrelated or empty candidate must score much worse.
    probe = lines[1]
    check = score(model, sp, [
        (probe["ja"], probe["en"], probe["en"]),
        (probe["ja"], "", probe["en"]),
        (probe["ja"], "The quarterly tax report is due on Friday.", probe["en"]),
    ], 3)
    print(f"self-check (identical, empty, unrelated): {check}", file=sys.stderr)
    if not (check[0] < 3 and check[1] > check[0] + 5 and check[2] > check[0] + 5):
        sys.exit(f"self-check failed: {check}")

    t1 = time.time()
    triples = [(l["ja"], hyps[l["id"]], l["en"]) for l in rows]
    mismatches = sum(
        1 for t in triples
        if hf_tok(make_input(*t), max_length=MAX_LEN, truncation=True)["input_ids"][:-1] != encode(sp, make_input(*t)))
    print(f"HF fast tokenizer disagrees with SentencePiece on {mismatches}/{len(triples)} inputs", file=sys.stderr)
    preds = score(model, sp, triples, a.batch_size)
    score_s = time.time() - t1

    by_reg = {}
    for l, p in zip(rows, preds):
        by_reg.setdefault(l["register"], []).append(p)
    out = {
        "metric": "MetricX-24 hybrid (reference-based), lower is better, range 0-25",
        "model": "google/metricx-24-hybrid-large-v2p6",
        "tokenizer": "google/mt5-large",
        "hyps": a.hyps,
        "n": len(rows),
        "mean": statistics.fmean(preds) if preds else None,
        "by_register": {k: {"n": len(v), "mean": statistics.fmean(v)} for k, v in sorted(by_reg.items())},
        "tokenization": {"used": "sentencepiece spiece.model", "hf_fast_mismatches": mismatches},
        "self_check": {"identical": check[0], "empty": check[1], "unrelated": check[2]},
        "timing": {"load_s": load_s, "score_s": score_s,
                   "s_per_line": score_s / len(rows) if rows else None,
                   "threads": torch.get_num_threads(), "batch_size": a.batch_size},
        "versions": {"python": platform.python_version(), "torch": torch.__version__,
                     "transformers": transformers.__version__},
        "lines": [{"id": l["id"], "metricx": p} for l, p in zip(rows, preds)],
    }
    with open(a.out, "w", encoding="utf-8") as f:
        json.dump(out, f, ensure_ascii=False, indent=1)
        f.write("\n")
    print(f"MetricX-24 mean {out['mean']:.3f} over {len(rows)} lines in {score_s:.1f} s "
          f"({out['timing']['s_per_line']:.3f} s/line, {torch.get_num_threads()} threads)", file=sys.stderr)


main()
