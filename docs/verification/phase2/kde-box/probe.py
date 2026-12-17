"""Pixel probes on a first-run's screenshots (docs/phase2/kde-box.md).

python3 probe.py <run dir> <tag>   (tag: kde-game-maximized, ...)

- box: the picker's blue frame is drawn where the suggested selection is,
  and the selection lies on the game's frame (KWin's, from
  <tag>-windows-before.json).
- blocks: inside each translated block, the picture differs from the game
  before (the translation is drawn there), and the block lies on the game's
  frame.
- unplaced (twins): nothing differs from the game before in the game's
  dialogue box except the game itself (no box or block drawn there).

Writes <tag>-probe.json and prints it.
"""

import json
import sys
from pathlib import Path

from PIL import Image

run, tag = Path(sys.argv[1]), sys.argv[2]
title = "iwr-first-run"


def load(name):
    p = run / f"{tag}-{name}"
    return json.loads(p.read_text()) if p.exists() else None


def blue(px):
    """The picker's frame colour, (92, 168, 255) in these screenshots."""
    r, g, b = px[:3]
    return abs(r - 92) <= 12 and abs(g - 168) <= 12 and b >= 240


windows = load("windows-before.json")
game = next(w for w in windows if w["caption"] == title)
fx, fy, fw, fh = game["geometry"]
cx, cy, cw, ch = game["client"]


def on_frame(r):
    return (
        r["x"] >= fx - 1
        and r["y"] >= fy - 1
        and r["x"] + r["width"] <= fx + fw + 1
        and r["y"] + r["height"] <= fy + fh + 1
    )


out = {"tag": tag, "frame": [fx, fy, fw, fh], "client": [cx, cy, cw, ch]}
before = Image.open(run / f"{tag}-00-game-before.png").convert("RGB")
W, H = before.size

sug = load("suggested.json")
if sug:
    s = sug["selection"]
    shot = Image.open(run / f"{tag}-07-suggested-box.png").convert("RGB")
    left = int(round(s["x"]))
    top = int(round(s["y"]))
    mid_y = int(s["y"] + s["height"] / 2)
    mid_x = int(s["x"] + s["width"] / 2)
    # The frame's left edge and top edge, one pixel either side.
    edge_left = any(blue(shot.getpixel((x, mid_y))) for x in range(max(left - 1, 0), left + 2))
    edge_top = any(blue(shot.getpixel((mid_x, y))) for y in range(max(top - 1, 0), top + 2))
    # Where the old code put it: the screen's left edge, in the same rows.
    old_left = blue(shot.getpixel((0, mid_y))) or blue(shot.getpixel((1, mid_y)))
    out["box"] = {
        "selection": s,
        "on_game_frame": on_frame(s),
        "blue_frame_at_left_edge": edge_left,
        "blue_frame_at_top_edge": edge_top,
        "blue_frame_at_screen_left": old_left,
        "pass": on_frame(s) and edge_left and edge_top and (fx == 0 or not old_left),
    }

blocks = load("blocks.json")
if blocks:
    shot = Image.open(run / f"{tag}-08-first-translation.png").convert("RGB")
    rows = []
    for b in blocks["blocks"]:
        r = b["rect"]
        box = tuple(int(v) for v in (r["x"], r["y"], r["x"] + r["width"], r["y"] + r["height"]))
        box = (max(box[0], 0), max(box[1], 0), min(box[2], W), min(box[3], H))
        a, c = before.crop(box), shot.crop(box)
        diff = sum(
            abs(p - q) for pa, pb in zip(a.get_flattened_data(), c.get_flattened_data()) for p, q in zip(pa, pb)
        ) / (3 * max(1, a.width * a.height))
        rows.append({"rect": r, "on_game_frame": on_frame(r), "mean_abs_diff": round(diff, 1)})
    out["blocks"] = {
        "blocks": rows,
        "pass": bool(rows) and all(x["on_game_frame"] and x["mean_abs_diff"] > 8 for x in rows),
    }

st = load("unplaced-status.json")
if st:
    shot = Image.open(run / f"{tag}-07-cannot-place.png").convert("RGB")
    # No blue picker frame anywhere on the game's frame or the screen's left
    # strip, above Plasma's panel (from y 754 in the VM; its icons are blue).
    found = [
        (x, y)
        for y in range(0, min(H, 754), 4)
        for x in list(range(0, 4)) + list(range(max(fx, 0), min(fx + fw, W), 4))
        if blue(shot.getpixel((x, y)))
    ]
    out["unplaced"] = {
        "status": st,
        "blue_frame_pixels": len(found),
        "pass": st.get("area") is None and len(found) == 0,
    }

(run / f"{tag}-probe.json").write_text(json.dumps(out, indent=1) + "\n")
print(json.dumps(out))
