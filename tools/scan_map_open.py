"""Find moments where the in-game map screen (X button, or the map shown while waiting to respawn)
is on screen in a recording.

Two fixed parts of that screen are template-matched (normalised cross-correlation in a small
search window): the close button at the top left and the "スタート地点" button at the bottom.
The battle HUD's top-left pin icon passes a brightness test but not the close-button template.

usage: python tools/scan_map_open.py VIDEO OUT.json [--fps 2] [--start S] [--end E]
"""
import argparse
import json
import pathlib
import subprocess
import sys

import cv2
import numpy as np

W, H = 1280, 720
TPL = pathlib.Path(__file__).resolve().parent.parent / "data" / "position" / "templates"
# (template file, top-left where it was cut, search margin) in 1280x720 coordinates
PARTS = {
    "close": ("map_close.png", (44, 28), 24),
    "start": ("map_start_button.png", (560, 640), 24),
}


def load_templates():
    out = {}
    for key, (name, (x, y), m) in PARTS.items():
        t = cv2.imread(str(TPL / name), cv2.IMREAD_GRAYSCALE)
        if t is None:
            sys.exit(f"missing template {TPL / name}")
        out[key] = (t, x, y, m)
    return out


# a frame shows a map screen when either part scores this much: on 98,000 model images of 23 stages map
# screens scored 0.95-0.98 on one of the parts, gameplay at most 0.76 (rust/src/position/mapscreen.rs)
MAP_MIN = 0.85
_TPLS = None


def map_scores(img):
    """(close button, スタート地点 button) scores of a frame (BGR or gray, any size; 1280x720 reference)."""
    global _TPLS
    if _TPLS is None:
        _TPLS = load_templates()
    g = cv2.cvtColor(img, cv2.COLOR_BGR2GRAY) if img.ndim == 3 else img
    if g.shape != (H, W):
        g = cv2.resize(g, (W, H), interpolation=cv2.INTER_AREA)
    return score(g, _TPLS["close"]), score(g, _TPLS["start"])


def is_map_screen(img):
    """The X map or the respawn map is on screen (the respawn map has no close button)."""
    c, s = map_scores(img)
    return c >= MAP_MIN or s >= MAP_MIN


def score(gray, tpl):
    t, x, y, m = tpl
    h, w = t.shape
    x0, y0 = max(0, x - m), max(0, y - m)
    win = gray[y0:y + h + m, x0:x + w + m]
    r = cv2.matchTemplate(win, t, cv2.TM_CCOEFF_NORMED)
    return float(r.max())


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("video")
    ap.add_argument("out")
    ap.add_argument("--fps", type=float, default=2.0)
    ap.add_argument("--start", type=float, default=0.0)
    ap.add_argument("--end", type=float, default=None)
    ap.add_argument("--min", type=float, default=0.55, help="keep frames whose close-button score reaches this")
    a = ap.parse_args()
    tpls = load_templates()
    cmd = ["ffmpeg", "-v", "error", "-nostdin", "-skip_frame", "noref"]
    if a.start > 0:
        cmd += ["-ss", f"{a.start:.3f}"]
    cmd += ["-i", a.video]
    if a.end is not None:
        cmd += ["-t", f"{a.end - a.start:.3f}"]
    cmd += ["-vf", f"fps={a.fps},scale={W}:{H}", "-f", "rawvideo", "-pix_fmt", "gray", "-"]
    p = subprocess.Popen(cmd, stdout=subprocess.PIPE)
    n = W * H
    i = 0
    rows = []
    while True:
        buf = p.stdout.read(n)
        if len(buf) < n:
            break
        g = np.frombuffer(buf, np.uint8).reshape(H, W)
        t = a.start + i / a.fps
        i += 1
        sc = score(g, tpls["close"])
        if sc < a.min:
            continue
        rows.append({"t": round(t, 2), "close": round(sc, 3), "start": round(score(g, tpls["start"]), 3)})
    p.wait()
    json.dump({"video": a.video, "fps": a.fps, "frames": i, "hits": rows}, open(a.out, "w", encoding="utf-8"), ensure_ascii=False, indent=0)
    print(f"frames={i} hits={len(rows)}")


if __name__ == "__main__":
    main()
