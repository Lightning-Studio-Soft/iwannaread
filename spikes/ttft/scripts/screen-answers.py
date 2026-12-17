#!/usr/bin/env python3
"""Side-by-side answers of runs on the 20 screen texts: python3 -I screen-answers.py RUN.jsonl... > TSV."""
import json, sys
runs = {}
ja = {}
for p in sys.argv[1:]:
    name = p.rsplit("/", 1)[-1].removesuffix("-screentext.jsonl").removeprefix("lm-local-")
    runs[name] = {}
    for ln in open(p, encoding="utf-8"):
        r = json.loads(ln)
        if r.get("kind") == "line":
            runs[name][r["id"]] = (r.get("hyp") or "").replace("\t", " ").replace("\n", " ")
            if r.get("reference") is not None or r["id"] not in ja:
                ja[r["id"]] = None
src = {}
for ln in open("docs/verification/phase2/translators/translators-screen-text-lines.jsonl", encoding="utf-8"):
    r = json.loads(ln); src[r["id"]] = r["ja"]
names = list(runs)
print("id\tja\t" + "\t".join(names))
for i in sorted(src):
    print(i + "\t" + src[i] + "\t" + "\t".join(runs[n].get(i, "") for n in names))
