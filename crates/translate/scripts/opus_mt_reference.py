"""Reference tokenization and greedy decoding for OPUS-MT ja->en with Hugging
Face transformers (PyTorch, the original Helsinki-NLP weights), to check the
Rust + ONNX Runtime implementation in iwr-translate (src/opus_mt).

Run through crates/translate/scripts/opus-mt-parity.sh, which pins nixpkgs to
flake.lock and compares the output with the Rust example's.
"""

import argparse
import json

import torch
from transformers import MarianMTModel, MarianTokenizer


def reference(args):
    torch.set_num_threads(args.threads)
    tok = MarianTokenizer.from_pretrained(args.tokenizer)
    model = MarianMTModel.from_pretrained(args.model).eval() if args.model else None
    with open(args.lines, encoding="utf-8") as f, open(args.out, "w", encoding="utf-8") as out:
        for line in f:
            if not line.strip():
                continue
            r = json.loads(line)
            enc = tok(r["ja"], return_tensors="pt")
            rec = {"id": r["id"], "pieces": tok.tokenize(r["ja"]), "ids": enc["input_ids"][0].tolist()}
            if model is not None:
                with torch.no_grad():
                    gen = model.generate(**enc, num_beams=1, do_sample=False, max_new_tokens=256)
                ids = gen[0].tolist()
                # generate() starts with decoder_start_token_id (pad) and ends with </s>.
                rec["out_ids"] = [i for i in ids[1:] if i != tok.eos_token_id]
                rec["hyp"] = tok.decode(gen[0], skip_special_tokens=True)
            out.write(json.dumps(rec, ensure_ascii=False) + "\n")


def compare(args):
    def load(path):
        with open(path, encoding="utf-8") as f:
            return {r["id"]: r for r in (json.loads(l) for l in f if l.strip())}

    ref, rust_tok = load(args.reference), load(args.rust_tokens)
    rust_out = load(args.rust_out) if args.rust_out else {}
    ids = sorted(ref)
    piece_eq = sum(ref[i]["pieces"] == rust_tok[i]["pieces"] for i in ids if i in rust_tok)
    id_eq = sum(ref[i]["ids"] == rust_tok[i]["ids"] for i in ids if i in rust_tok)
    lines = [
        f"lines: {len(ids)}",
        f"tokenizer: pieces identical {piece_eq}/{len(ids)}, input ids identical {id_eq}/{len(ids)}",
    ]
    for i in ids:
        if i in rust_tok and ref[i]["ids"] != rust_tok[i]["ids"]:
            lines.append(f"  ids differ {i}: ref {ref[i]['pieces']} rust {rust_tok[i]['pieces']}")
    if rust_out and "out_ids" in ref[ids[0]]:
        out_eq = sum(ref[i]["out_ids"] == rust_out[i].get("output_ids") for i in ids if i in rust_out)
        hyp_eq = sum(ref[i]["hyp"].strip() == rust_out[i]["raw_text"].strip() for i in ids if i in rust_out)
        lines.append(f"greedy decode: output ids identical {out_eq}/{len(ids)}, text identical {hyp_eq}/{len(ids)}")
        for i in ids:
            if i in rust_out and ref[i]["out_ids"] != rust_out[i].get("output_ids"):
                lines.append(f"  differs {i}:\n    pytorch: {ref[i]['hyp']}\n    onnx:    {rust_out[i]['raw_text']}")
    print("\n".join(lines))


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("reference")
    r.add_argument("--tokenizer", required=True)
    r.add_argument("--model")
    r.add_argument("--lines", required=True)
    r.add_argument("--out", required=True)
    r.add_argument("--threads", type=int, default=4)
    c = sub.add_parser("compare")
    c.add_argument("--reference", required=True)
    c.add_argument("--rust-tokens", required=True)
    c.add_argument("--rust-out")
    args = ap.parse_args()
    reference(args) if args.cmd == "reference" else compare(args)


if __name__ == "__main__":
    main()
