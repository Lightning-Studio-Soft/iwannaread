#!/usr/bin/env python3
"""Output-language check for runs with no reference (docs/phase2/local-models-2026-12.md).

Usage: python3 -I lang-check.py LANG RUN.jsonl... > table (TSV)
LANG is es or de. For each `line` record of a run, the cleaned answer (`hyp`) is judged by
stop-word counts: it stays in the language when it has more target-language than English
stop words, or none of either and is at most three words (a name, an interjection). It keeps
Japanese when it holds kana or kanji. Prints one row per run and the failing line ids.
"""
import json, re, sys

STOP = {
    "en": "the a an and of to in is are was were it that this you i he she we they my your his her with for on at not be have has do does no yes what so but if just".split(),
    "es": "el la los las un una unos unas y de del que en es son era estoy está están no sí te me se lo le por con para pero si como más muy ya mi tu su al qué eso esto aquí yo nos".split(),
    "de": "der die das den dem ein eine einen einem und ist sind war ich du er sie es wir ihr nicht kein mit für auf zu von im in an aus nur noch auch wie was dass aber doch mir dir mich dich ja nein".split(),
}
JA = re.compile(r"[぀-ヿ㐀-䶿一-鿿]")
WORD = re.compile(r"[a-zA-ZäöüßÄÖÜáéíóúñÁÉÍÓÚÑ¿¡']+")

def judge(lang, text):
    words = [w.lower() for w in WORD.findall(text)]
    tgt = sum(w in STOP[lang] for w in words)
    en = sum(w in STOP["en"] and w not in STOP[lang] for w in words)
    if tgt > en:
        return True
    if tgt == 0 and en == 0 and len(words) <= 3:
        return True
    return False

lang = sys.argv[1]
print("run\tlines\tin_language\tjapanese_left\tempty\tfailing_ids")
for path in sys.argv[2:]:
    n = ok = ja = empty = 0
    bad = []
    for ln in open(path, encoding="utf-8"):
        r = json.loads(ln)
        if r.get("kind") != "line":
            continue
        n += 1
        t = (r.get("hyp") or "").strip()
        if not t:
            empty += 1
            bad.append(str(r.get("id")) + ":empty")
            continue
        if JA.search(t):
            ja += 1
            bad.append(str(r.get("id")) + ":ja")
        if judge(lang, t):
            ok += 1
        else:
            bad.append(str(r.get("id")) + ":lang")
    run = path.rsplit("/", 1)[-1].removesuffix(".jsonl").removeprefix("lm-local-")
    print(f"{run}\t{n}\t{ok}\t{ja}\t{empty}\t{' '.join(bad)}")
