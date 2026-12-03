"""Calibrate the in-game map screen of a stage against the stage drawing.

The map screen (X button) shows the stage from above, turned so that the player's own spawn is at
the bottom left; it is the same picture for a stage every time. From the median of all collected map
views of the stage this finds the own spawn marker (template) and the centre of point symmetry
(phase correlation of the picture with itself turned by 180 degrees). The similarity taking the own
spawn to the drawing's spawn k and the centre to the midpoint of the drawing's spawns maps any
point of the map screen onto the drawing (for a battle whose own spawn is drawing spawn k).

  python tools/stage3d/mapscreen.py --stage decaline

Writes data/position/mapscreen/<stage>.json and a check image.
"""
import argparse
import glob
import json
import pathlib
import sys

import cv2
import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from groundtruth import EXCLUDE, whiteness  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parents[2]
TPL = ROOT / "data" / "position" / "templates"


def views(stage):
    out = []
    for f in sorted(glob.glob(str(ROOT / "data" / "position" / "gt" / "*" / "frames.json"))):
        d = pathlib.Path(f).parent
        for r in json.load(open(f, encoding="utf-8")):
            if r.get("stage") == stage:
                p = d / f"{r['name']}_map.png"
                if p.exists():
                    out.append((p, r.get("rule")))
    return out


def calibrate(stage, max_views=60):
    vs = views(stage)
    if len(vs) < 3:
        return None
    # every view takes part in the spawn search (a rule's spawns can differ: own spawn per rule below)
    rules_of = [r for _, r in vs]
    ims = [cv2.imread(str(p)) for p, _ in vs[:max_views]]
    all_ims = [cv2.imread(str(p)) for p, _ in vs]
    med = np.median(np.stack(ims), 0).astype(np.uint8)
    w = whiteness(med).astype(np.float32)
    for x0, y0, x1, y1 in EXCLUDE:
        w[y0:y1, x0:x1] = 0
    # centre of point symmetry: the picture turned by 180 degrees about c equals itself
    flipped = cv2.flip(w, -1)
    win = cv2.createHanningWindow(w.shape[::-1], cv2.CV_32F)
    (dx, dy), resp = cv2.phaseCorrelate(w, flipped, win)
    hgt, wid = w.shape
    # flip(-1) turns about ((W-1)/2, (H-1)/2); a shift d of the flipped copy moves the centre by -d/2
    cx = (wid - 1) / 2 - dx / 2
    cy = (hgt - 1) / 2 - dy / 2
    # own spawn marker: the icon is crisp in single views (the median blurs it), so match it in each
    # view on the lower-left side of the centre and take the median of the confident hits
    tpl = cv2.imread(str(TPL / "map_spawn_white.png"), cv2.IMREAD_GRAYSCALE)
    th, tw = tpl.shape
    hits = []
    for im, rule in zip(all_ims, rules_of):
        r = cv2.matchTemplate(whiteness(im), tpl, cv2.TM_CCOEFF_NORMED)
        yy, xx = np.mgrid[0:r.shape[0], 0:r.shape[1]]
        r[(xx + tw / 2 > cx) | (yy + th / 2 < cy)] = -1
        for x0, y0, x1, y1 in EXCLUDE:
            r[max(0, y0 - th // 2):max(0, y1 - th // 2), max(0, x0 - tw // 2):max(0, x1 - tw // 2)] = -1
        _, mx, _, loc = cv2.minMaxLoc(r)
        hits.append((mx, loc[0] + tw / 2, loc[1] + th / 2, rule))

    def spawn_of(hs):
        hs = sorted(hs, key=lambda h: -h[0])
        good = [h for h in hs if h[0] >= 0.6] or hs[: max(3, len(hs) // 4)]
        return float(np.median([h[1] for h in good])), float(np.median([h[2] for h in good])), float(np.median([h[0] for h in good])), len(good)

    sx, sy, mx, _ = spawn_of(hits)
    by_rule = {}
    for rule in sorted({h[3] for h in hits if h[3]}):
        hs = [h for h in hits if h[3] == rule]
        if sum(1 for h in hs if h[0] >= 0.6) >= 3:
            rx, ry, _, n = spawn_of(hs)
            by_rule[rule] = [rx, ry]
    out = {"stage": stage, "views": len(all_ims), "own_spawn": [float(sx), float(sy)], "center": [float(cx), float(cy)],
           "spawn_score": float(mx), "symmetry_response": float(resp), "own_spawn_by_rule": by_rule}
    vis = med.copy()
    cv2.circle(vis, (int(sx), int(sy)), 14, (0, 255, 0), 2)
    cv2.drawMarker(vis, (int(cx), int(cy)), (0, 0, 255), cv2.MARKER_CROSS, 24, 2)
    cv2.circle(vis, (int(2 * cx - sx), int(2 * cy - sy)), 14, (255, 0, 0), 2)
    odir = ROOT / "data" / "position" / "mapscreen"
    odir.mkdir(parents=True, exist_ok=True)
    cv2.imwrite(str(odir / f"{stage}.png"), vis)
    json.dump(out, open(odir / f"{stage}.json", "w"), indent=1)
    return out


def screen_to_drawing(cal, spawns, k):
    """Complex similarity (S, O) taking map-screen pixels to drawing pixels when the player's own
    spawn is drawing spawn k."""
    a0 = complex(*cal["own_spawn"])
    a1 = complex(*cal["center"])
    b0 = complex(*spawns[k])
    b1 = complex(*((np.array(spawns[0]) + np.array(spawns[1])) / 2))
    S = (b1 - b0) / (a1 - a0)
    return S, b0 - S * a0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--stage", required=True)
    a = ap.parse_args()
    out = calibrate(a.stage)
    print(json.dumps(out, indent=1) if out else "not enough map views")


if __name__ == "__main__":
    main()
