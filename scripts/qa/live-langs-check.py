"""Checks for scripts/qa/live-langs.sh: joins each run's OCR'd originals with their translations and tests them.
usage: python3 -I live-langs-check.py <dir>   -> <lang>-lines.jsonl and results.json"""
import json, re, sys, os, glob
d = sys.argv[1]
WORDS = {
 "en": "the a an and to of is you your it that was in i this for with not be have are we".split(),
 "es": "el la los las un una de que y en es por con para se no lo del al su mi tu como pero está".split(),
 "pt": "o a os as um uma de que e em é por com para se não do da dos das no na ao seu meu como mas está você".split(),
 "fr": "le la les un une de des que et en est pour avec pas du au se ne je tu il elle vous nous c'est dans".split(),
 "de": "der die das ein eine und ist nicht ich du er sie es mit für auf den dem zu von war wir ihr".split(),
}
ACC = {"es": "áéíóúñ¿¡", "pt": "ãõçáéíóú", "fr": "éèêàçùôî", "de": "äöüß"}
JA = re.compile(r"[぀-ヿ㐀-䶿一-鿿ｦ-ﾟ]")
CYR = re.compile(r"[Ѐ-ӿ]")
LAT = re.compile(r"[A-Za-z]")
def words(t): return re.findall(r"[\w']+", t.lower())
def lang_hits(t, l):
    ws = words(t); return sum(1 for w in ws if w in WORDS[l])
runs = []
for pf in sorted(glob.glob(d + "/*-pipeline.jsonl")):
    tag = os.path.basename(pf)[:-len("-pipeline.jsonl")]
    lang = tag.split("-")[0]; model = tag[len(lang)+1:] or "anthropic/claude-haiku-5.5"
    ev = [json.loads(l) for l in open(pf) if l.startswith("{")]
    found = {e["generation"]: e for e in ev if e.get("event") == "line_found"}
    out, cost = [], 0.0
    for e in ev:
        if e.get("event") != "translation": continue
        g = e["generation"]; src = found.get(g, {})
        t = e["text"]; c = e.get("cost_usd") or 0.0; cost += c
        chk = {
          "not_empty": bool(t.strip()),
          "no_japanese": not JA.search(t),
          "no_speaker_or_commentary": not re.match(r"^\s*([\wЀ-ӿ]+\s*[:：]|[\[(（【]|[^\s「」]{1,30}\s*「)", t) and not re.search(r"(?i)\b(translation|note|translator)\b\s*:", t) and (src.get("speaker") or "\0") not in t,
          "no_wrapping_quotes": not re.match(r"^\s*[«»„“\"「『]", t) or bool(re.match(r"^\s*[«»„“\"「『]", src.get("text") or "")),
        }
        if lang == "ru":
            chk["in_requested_language"] = len(CYR.findall(t)) >= 0.6 * max(1, len(CYR.findall(t)) + len(LAT.findall(t)))
        else:
            best = max(WORDS, key=lambda l: lang_hits(t, l))
            own = lang_hits(t, lang); en = lang_hits(t, "en") if lang != "en" else own
            hasacc = lang == "en" or any(ch in t.lower() for ch in ACC[lang])
            chk["in_requested_language"] = (own >= 1 and own >= en and (lang == "en" or own > en or hasacc)) if lang != "en" else own >= 1
        out.append({"lang": lang, "model": model, "generation": g, "speaker": src.get("speaker"), "original": src.get("text"), "translation": t, "cost_usd": c, "checks": chk})
    with open(f"{d}/{tag}-lines.jsonl", "w") as f:
        for o in out: f.write(json.dumps(o, ensure_ascii=False) + "\n")
    names = ["not_empty", "no_japanese", "no_speaker_or_commentary", "no_wrapping_quotes", "in_requested_language"]
    per = {n: sum(1 for o in out if o["checks"][n]) for n in names}
    rj = json.load(open(f"{d}/{tag}-run.json"))
    runs.append({"harness_checks": {c["check"]: c["pass"] for c in rj["checks"]}, "loadavg": rj["loadavg"], "tag": tag, "lang": lang, "model": model, "lines": len(out), "passed_by_check": per,
                 "pass": len(out) >= 5 and all(v == len(out) for v in per.values()), "cost_usd": round(cost, 6)})
res = {"runs": runs, "total_cost_usd": round(sum(r["cost_usd"] for r in runs), 6), "pass": all(r["pass"] for r in runs)}
json.dump(res, open(d + "/results.json", "w"), indent=1, ensure_ascii=False)
for r in runs: print(r["tag"], r["lines"], r["passed_by_check"], r["pass"], r["cost_usd"])
print("total", res["total_cost_usd"])
