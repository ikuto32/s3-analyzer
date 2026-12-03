"""Accuracy of camera-based positions against the in-game map (ground truth), in drawing pixels and
試し打ちライン. Nothing is fitted to the ground truth except the camera-to-player distance r, which is
chosen leave-one-out (the error of each view uses r fitted on the other views).

  python tools/stage3d/evaluate.py --work DIR --stage KEY --loc LOC.json [--loc ...] [--battles B.json ...]

Model -> drawing: register.py (wall structure on the drawing). Map screen -> drawing: mapscreen.py
(own spawn and centre of symmetry of the map picture). Own spawn of a battle: the drawing spawn
nearest to the first positions of the battle.
"""
import argparse
import glob
import json
import pathlib
import sys

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from localize import load_model, cam_center_axes, gravity, ground_basis  # noqa: E402
from sfm import battle_of, session_name  # noqa: E402
from mapscreen import screen_to_drawing  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parents[2]
PX_PER_LINE = 77.7  # the drawings' range scale (試し打ち場のライン), measured on ゴンズイ地区


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--work", required=True)
    ap.add_argument("--stage", required=True)
    ap.add_argument("--model", default="0")
    ap.add_argument("--loc", action="append", default=[])
    ap.add_argument("--battles", action="append", default=[])
    ap.add_argument("--gap-max", type=float, default=2.0, help="latest pose at most this long before the map opened")
    ap.add_argument("--out")
    a = ap.parse_args()
    work = pathlib.Path(a.work)
    rec = load_model(work, a.model)
    up, _ = gravity(rec)
    e1, e2 = ground_basis(up)
    reg = json.load(open(work / f"register_model{a.model}.json"))
    S = complex(*reg["sim"][0])
    O = complex(*reg["sim"][1])
    cal = json.load(open(ROOT / "data" / "position" / "mapscreen" / f"{a.stage}.json"))
    st = next(s for s in json.load(open(ROOT / "data" / "stage" / "stages.json", encoding="utf-8"))["stages"] if s["key"] == a.stage)
    spawns = np.array(st["spawns"], float)

    # poses: model frames and localised frames -> (session, battle, t): (centre, forward)
    poses = {}
    frames = {f["name"]: f for f in json.load(open(work / "frames.json", encoding="utf-8"))}
    for img in rec.images.values():
        if img.has_pose and img.name in frames:
            c, _, _, z = cam_center_axes(img)
            f = frames[img.name]
            poses[(f["session"], f["battle"], f["t"])] = (c, z, "model")
    for lp in a.loc:
        d = json.load(open(lp, encoding="utf-8"))
        for f in d["frames"]:
            if "center" in f:
                poses[(d["session"], f["battle"], f["t"])] = (np.array(f["center"]), np.array(f["R"])[2], "loc")

    def drawing(c, z, r):
        g = np.array([c @ e1, c @ e2])
        fh = np.array([z @ e1, z @ e2])  # length cos(pitch): the camera orbits the player
        p = g + r * fh
        q = S * complex(p[0], p[1]) + O
        return np.array([q.real, q.imag])

    starts = {}
    for b in [x for bp in a.battles for x in (json.load(open(bp, encoding="utf-8"))["battles"])]:
        if b.get("stage") == a.stage and b.get("t_start"):
            sess = session_name(b.get("source") or "")
            starts[(sess, int(b["index"]))] = float(b["t_start"])

    def own_spawn(sess, battle):
        t0 = starts.get((sess, battle))
        if t0 is None:
            return None
        early = sorted((t, v) for (s, b, t), v in poses.items() if s == sess and b == battle and t0 <= t <= t0 + 12)
        if not early:
            return None
        c, z, _ = early[0][1]
        p = drawing(c, z, 0.0)
        return int(np.argmin(np.linalg.norm(spawns - p, axis=1)))

    rows = []
    for gp in sorted(glob.glob(str(ROOT / "data" / "position" / "gt" / "*" / "accepted.json"))):
        for g in json.load(open(gp, encoding="utf-8")):
            if g["stage"] != a.stage:
                continue
            sess = battle_of(g["name"])[0]
            cand = [(t, v) for (s, b, t), v in poses.items() if s == sess and b == g["battle"] and g["span"][0] - a.gap_max <= t <= g["span"][0] - 0.3]
            k = own_spawn(sess, g["battle"])
            if not cand or k is None:
                rows.append({"name": g["name"], "status": "no pose before the map" if not cand else "battle start not localised"})
                continue
            t, (c, z, src) = max(cand, key=lambda x: x[0])
            Ss, Os = screen_to_drawing(cal, spawns, k)
            q = Ss * complex(*g["badge"]) + Os
            rows.append({"name": g["name"], "gt": [q.real, q.imag], "c": c, "z": z, "gap": g["span"][0] - t, "src": src, "spawn": k})
    ok = [r for r in rows if "gt" in r]
    print(f"{a.stage}: {len(rows)} ground-truth views, {len(ok)} with a pose shortly before the map opened")
    for r in rows:
        if "gt" not in r:
            print(f"  {r['name']}: {r['status']}")
    if not ok:
        return
    grid = np.linspace(0, 3.0, 121)

    def errs(r, sel):
        return np.array([np.linalg.norm(drawing(x["c"], x["z"], r) - x["gt"]) for x in sel])

    # model units -> drawing px: |S|
    scale = abs(S)
    r_all = grid[int(np.argmin([np.median(errs(r, ok)) for r in grid]))]
    loo = []
    for i, x in enumerate(ok):
        others = ok[:i] + ok[i + 1:]
        ri = grid[int(np.argmin([np.median(errs(r, others)) for r in grid]))] if others else r_all
        loo.append(float(np.linalg.norm(drawing(x["c"], x["z"], ri) - x["gt"])))
    loo = np.array(loo)
    e0 = errs(0.0, ok)
    print(f"camera-to-player distance fitted on all views: {r_all:.2f} model units = {r_all * scale:.0f} drawing px = {r_all * scale / PX_PER_LINE:.1f} lines")
    print(f"error (leave-one-out r): median {np.median(loo):.0f} px = {np.median(loo) / PX_PER_LINE:.2f} lines, "
          f"90th pct {np.percentile(loo, 90):.0f} px = {np.percentile(loo, 90) / PX_PER_LINE:.2f} lines, max {loo.max():.0f} px")
    print(f"error with r = 0 (camera centre): median {np.median(e0):.0f} px = {np.median(e0) / PX_PER_LINE:.2f} lines")
    for x, e in zip(ok, loo):
        print(f"  {x['name']}: {x['src']} pose {x['gap']:.1f}s before, own spawn {x['spawn']}, error {e:.0f} px = {e / PX_PER_LINE:.2f} lines")
    if a.out:
        json.dump({"n": len(ok), "median_px": float(np.median(loo)), "p90_px": float(np.percentile(loo, 90)),
                   "median_lines": float(np.median(loo) / PX_PER_LINE), "r": float(r_all)}, open(a.out, "w"), indent=1)


if __name__ == "__main__":
    main()
