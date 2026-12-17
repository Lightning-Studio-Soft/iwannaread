"""Pixel checks of in-place blocks over a blur (docs/phase2/followups.md "Frosted in-place fills on KWin").

    python3 probe.py <shot with blocks> <shot of the game before> <status.json>

For every block that is not solid, over the block (inset 2 px): the fill is
drawn at `fill_alpha` over what is behind it, so what is behind is recovered
per pixel, behind = (shot - alpha * fill) / (1 - alpha), and compared with
the game's own pixels there before any block (sharp; the original text the
block hides is in them). Pixels of the drawn translation are left out: near
its text colour, or whose recovered value is impossible (outside 0..255 by
more than 30: the outline), each grown by 3 px.
- `hf_behind` / `hf_game`: the mean absolute difference between horizontal
  neighbours, over pairs of kept pixels. A blur leaves far less of it than
  the sharp game (the hidden glyphs' strokes); a fill over an unblurred game
  keeps the game's own (ratio near 1).
Prints one JSON line per block, then a summary; exits 1 unless every block
whose game has detail there (hf_game >= 4) has a ratio under 0.5, and at
least one such block was measured.
"""
import json
import sys

from PIL import Image


def hexrgb(h):
    h = h.lstrip("#")
    return [int(h[i:i + 2], 16) for i in (0, 2, 4)]


def main():
    shot = Image.open(sys.argv[1]).convert("RGB")
    game = Image.open(sys.argv[2]).convert("RGB")
    status = json.load(open(sys.argv[3]))
    S, G = shot.load(), game.load()
    bad = measured = 0
    for i, b in enumerate(status["blocks"]):
        if b.get("backdrop") == "solid":
            print(json.dumps({"block": i, "backdrop": "solid", "skipped": True}))
            continue
        a, fill, ink = b["fill_alpha"], hexrgb(b["fill"]), hexrgb(b["color"])
        r = b["rect"]
        x0, y0 = int(r["x"]) + 3, int(r["y"]) + 3
        x1, y1 = int(r["x"] + r["width"]) - 3, int(r["y"] + r["height"]) - 3
        behind, drop = {}, set()
        for y in range(y0, y1):
            for x in range(x0, x1):
                s = S[x, y]
                v = [(s[c] - a * fill[c]) / (1 - a) for c in range(3)]
                behind[x, y] = v
                if sum(abs(s[c] - ink[c]) for c in range(3)) < 120 or any(c < -30 or c > 285 for c in v):
                    drop.add((x, y))
        grown = {(x + dx, y + dy) for x, y in drop for dx in range(-3, 4) for dy in range(-3, 4)}
        hb = hg = 0.0
        n = 0
        for y in range(y0, y1):
            for x in range(x0, x1 - 1):
                if (x, y) in grown or (x + 1, y) in grown:
                    continue
                p, q = behind[x, y], behind[x + 1, y]
                hb += sum(abs(p[c] - q[c]) for c in range(3)) / 3
                g, h = G[x, y], G[x + 1, y]
                hg += sum(abs(g[c] - h[c]) for c in range(3)) / 3
                n += 1
        hb, hg = hb / max(n, 1), hg / max(n, 1)
        ratio = hb / hg if hg > 0 else None
        detail = hg >= 4
        ok = not detail or (ratio is not None and ratio < 0.5)
        measured += detail
        bad += not ok
        print(json.dumps({"block": i, "backdrop": b["backdrop"], "text": b.get("text"), "fill": b["fill"],
                          "fill_alpha": a, "contrast": b["contrast"], "pairs": n,
                          "hf_behind": round(hb, 2), "hf_game": round(hg, 2),
                          "ratio": None if ratio is None else round(ratio, 3),
                          "game_has_detail": detail, "blurred": ok if detail else None}))
    print(json.dumps({"summary": True, "measured": measured, "failed": bad}))
    sys.exit(1 if bad or not measured else 0)


main()
