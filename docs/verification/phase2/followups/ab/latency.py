"""Time from a mini game's line being typed out (text_complete, mono_ns) to the
first `translation` of that whole line in the pipeline log (t_ns, same clock).
Usage: latency.py <part> <run-dir>...  -> one JSON line per run, then a summary."""
import json, sys, unicodedata, difflib, statistics
def norm(s):
    s = unicodedata.normalize('NFKC', s)
    return ''.join(c for c in s if not c.isspace() and c not in '[]')
def load(p):
    out = []
    try:
        for l in open(p, encoding='utf-8'):
            try: out.append(json.loads(l))
            except Exception: pass
    except FileNotFoundError: pass
    return out
part = sys.argv[1]
allv = []
for d in sys.argv[2:]:
    game = load(f"{d}/{part}-game.jsonl"); pipe = load(f"{d}/{part}-pipeline.jsonl")
    done = {}
    for e in game:
        if e.get('event') == 'text_complete' and e.get('kind') == 'dialogue' and e.get('id') not in done:
            done[e['id']] = (e['mono_ns'], norm(e['text']))
    tr = [(e['t_ns'], norm(e.get('text') or '')) for e in pipe if e.get('event') == 'translation']
    lat = []
    for lid, (t0, text) in sorted(done.items(), key=lambda kv: kv[1][0]):
        hit = next((t for t, s in tr if t >= t0 - 2_000_000_000 and (text in s or difflib.SequenceMatcher(None, text, s).ratio() >= 0.95)), None)
        if hit is not None:
            lat.append((hit - t0) / 1e6)
    allv += lat
    print(json.dumps({"run": d, "lines": len(done), "translated": len(lat),
        "median_ms": round(statistics.median(lat), 1) if lat else None,
        "first_line_ms": round(lat[0], 1) if lat else None,
        "max_ms": round(max(lat), 1) if lat else None}))
if allv:
    print(json.dumps({"part": part, "runs": len(sys.argv) - 2, "lines": len(allv),
        "median_ms": round(statistics.median(allv), 1), "p90_ms": round(sorted(allv)[int(0.9 * (len(allv) - 1))], 1)}))
