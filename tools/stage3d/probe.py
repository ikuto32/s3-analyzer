"""Localise the exact moments that calibrate a stage model: the countdown before GO of every battle
(the player stands on the own spawn) and the last gameplay frame before each ground-truth map view
(0.3 or 0.6 s before the map is opened). The model's own frames are too sparse for this at low frame rates.

  python tools/stage3d/probe.py --work DIR --stage KEY
Writes DIR/probes.json {"starts": [...], "gt": [...]} with camera centre and rotation per probe.
"""
import argparse
import glob
import json
import pathlib
import subprocess
import sys

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from localize import Localizer  # noqa: E402
from sfm import H, W, battle_of, session_name  # noqa: E402
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
from scan_map_open import is_map_screen  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parents[2]
POOL_DONE = ROOT / "data" / "position" / "pool" / "done"
_luts = {}


def lut_for(sess):
    """Brightness correction of a dimmed stream, as measured when the session was pooled (pool.py
    writes the gain into its done marker; the analyzer applies the same, rust/src/media/levels.rs)."""
    if sess not in _luts:
        g = 1.0
        f = POOL_DONE / f"{sess}.json"
        if f.exists():
            g = float(json.load(open(f, encoding="utf-8")).get("gain", 1.0))
        _luts[sess] = None if g == 1.0 else np.clip(np.round(np.arange(256) * g), 0, 255).astype(np.uint8)
    return _luts[sess]


def frame_at(video, t, lut=None):
    out = subprocess.run(["ffmpeg", "-v", "error", "-nostdin", "-ss", f"{t:.3f}", "-i", video, "-frames:v", "1",
                          "-vf", f"scale={W}:{H}", "-f", "rawvideo", "-pix_fmt", "bgr24", "-"], capture_output=True).stdout
    if len(out) < W * H * 3:
        return None
    im = np.frombuffer(out, np.uint8).reshape(H, W, 3)
    return lut[im] if lut is not None else im


def battles_of(stage):
    out = []
    for f in sorted(glob.glob(str(ROOT / "data" / "battles" / "*.json"))):
        name = pathlib.Path(f).name
        if not (name.startswith("full_2") or name == "rs6_full_720p.json"):
            continue
        d = json.load(open(f, encoding="utf-8"))
        for b in d["battles"] if isinstance(d, dict) else d:
            if b.get("stage") == stage and b.get("t_start") and b.get("source"):
                out.append(b)
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--work", required=True)
    ap.add_argument("--stage", required=True)
    ap.add_argument("--model", default="0")
    a = ap.parse_args()
    loc = Localizer(a.work, a.model, matcher="lg", db_subset=True, point_desc=True)
    out = {"starts": [], "gt": []}
    bs = battles_of(a.stage)
    for b in bs:
        video = str(ROOT / b["source"])
        sess = session_name(b["source"])
        # countdown: frozen on the spawn until GO (t_start); probe a few moments before it
        for dt in (-1.2, -0.7, -0.2, 0.3):
            im = frame_at(video, b["t_start"] + dt, lut_for(sess))
            r = loc.localize(im) if im is not None and not is_map_screen(im) else None
            if r and r["inliers"] >= 40:
                out["starts"].append({"session": sess, "battle": int(b["index"]), "t": b["t_start"] + dt, **{k: r[k] for k in ("center", "R", "inliers")}})
                break
        # (respawns are no anchor: when the respawn is detected the player has usually left the pad,
        # measured 3.2 lines from the spawn on ゴンズイ, against 1.0 for the countdown)
    # the video of each session (by session, not battle number: a re-analysis may renumber battles)
    src_of = {}
    for b in bs:
        src_of.setdefault(session_name(b["source"]), b["source"])
    for gp in sorted(glob.glob(str(ROOT / "data" / "position" / "gt" / "*" / "accepted.json"))):
        for g in json.load(open(gp, encoding="utf-8")):
            if g["stage"] != a.stage:
                continue
            sess = battle_of(g["name"])[0]
            src = src_of.get(sess)
            if not src:
                continue
            video = str(ROOT / src)
            # calibrate.py uses a view only when it was localised at most GAP_MAX = 0.6 s before the map
            # opened (the player moves: 0.66 lines median error at 0.3 s, 1.8 at 1.3 s); earlier frames
            # were a third of the frame extractions and went unused
            for dt in (0.3, 0.6):
                t = g["span"][0] - dt
                im = frame_at(video, t, lut_for(sess))
                # the map may have been open already (a quick look before the scanned opening):
                # such a frame shows no stage view, step further back
                r = loc.localize(im) if im is not None and not is_map_screen(im) else None
                if r and r["inliers"] >= 40:
                    out["gt"].append({"name": g["name"], "t": t, "gap": dt, **{k: r[k] for k in ("center", "R", "inliers")}})
                    break
    json.dump(out, open(pathlib.Path(a.work) / "probes.json", "w"), indent=0)
    print(f"{a.stage}: battle starts localised {len(out['starts'])}/{len(bs)}, ground-truth views {len(out['gt'])}")


if __name__ == "__main__":
    main()
