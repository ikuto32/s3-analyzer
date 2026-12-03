"""Register a stage model's top-down structure onto the stage drawing (chamfer matching).

The model's 3D points seen from above trace the walls and edges of the stage; the drawing shows the
same walls as dark lines. With the player's own spawn as anchor (battle starts) the rotation and
scale that put the model's points on the drawing's lines are searched exhaustively, then refined
with a small translation. Both drawing spawns are tried as the anchor (a point-symmetric stage fits
either; the score decides when it is not symmetric), and the mirrored drawing is scored as a check.

  python tools/stage3d/register.py --work DIR --stage KEY [--model 0] [--rule yagura]

Writes DIR/register_model<N>.json {"sim": [[sr, si], [or, oi]], "anchor_spawn": k, "score": ...}
and DIR/register_model<N>.png (model points over the drawing).
"""
import argparse
import json
import pathlib
import sys

import cv2
import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from localize import load_model, cam_center_axes, gravity, ground_basis, expected_scale, PX_PER_LINE  # noqa: E402
from sfm import battle_of, session_name  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parents[2]


def drawing_distance(path, k):
    """Distance (drawing px, at scale k) to the nearest wall line; legend / title regions are far."""
    im = cv2.imdecode(np.fromfile(str(path), np.uint8), cv2.IMREAD_GRAYSCALE)
    im = cv2.resize(im, None, fx=k, fy=k, interpolation=cv2.INTER_AREA)
    lines = (im < 150).astype(np.uint8)
    dist = cv2.distanceTransform(1 - lines, cv2.DIST_L2, 5)
    return dist, im


def score(dist, pts, cap):
    h, w = dist.shape
    x = np.round(pts[:, 0]).astype(int)
    y = np.round(pts[:, 1]).astype(int)
    ok = (x >= 0) & (x < w) & (y >= 0) & (y < h)
    d = np.full(len(pts), cap, np.float32)
    d[ok] = np.minimum(dist[y[ok], x[ok]], cap)
    return float(d.mean())


def transform(p, s, ang, anchor_m, anchor_d, mirror=False):
    q = p - anchor_m
    if mirror:
        q = q * np.array([1.0, -1.0])
    c, si = np.cos(ang), np.sin(ang)
    R = np.array([[c, -si], [si, c]])
    return (q @ R.T) * s + anchor_d


def battle_start_anchor(work, rec, e1, e2, battle_files, stage):
    """The player's own spawn on the model ground plane: every battle starts on it (the game shows
    each player the stage turned so that their team's spawn is always the same place), so the
    camera of the first gameplay frame of each battle is there; the median rejects late frames."""
    frames = {f["name"]: f for f in json.load(open(work / "frames.json", encoding="utf-8"))}
    pos = {}
    for img in rec.images.values():
        if img.has_pose and img.name in frames:
            f = frames[img.name]
            c = cam_center_axes(img)[0]
            pos[(f["session"], f["battle"], f["t"])] = np.array([c @ e1, c @ e2])
    pts = []
    for bf in battle_files:
        d = json.load(open(bf, encoding="utf-8"))
        for b in d["battles"] if isinstance(d, dict) else d:
            if b.get("stage") != stage or not b.get("t_start"):
                continue
            sess = session_name(b.get("source") or "")
            early = sorted((t, v) for (s_, i, t), v in pos.items() if s_ == sess and i == int(b["index"]) and b["t_start"] + 1.5 <= t <= b["t_start"] + 6)
            if early:
                pts.append(early[0][1])
    if not pts:
        sys.exit("no registered frames at battle starts")
    pts = np.array(pts)
    # a model in stage coordinates (not folded onto one team's frame: ナメロウ 2026-11) has the starts
    # of the two teams on two spawns: anchor on the larger group
    if len(pts) >= 6:
        a_, b_ = pts[np.argmax(np.linalg.norm(pts - pts.mean(0), axis=1))], None
        b_ = pts[np.argmax(np.linalg.norm(pts - a_, axis=1))]
        for _ in range(10):
            lab = np.linalg.norm(pts - a_, axis=1) > np.linalg.norm(pts - b_, axis=1)
            if lab.all() or not lab.any():
                break
            a_, b_ = np.median(pts[~lab], 0), np.median(pts[lab], 0)
        cams = np.array([[c @ e1, c @ e2] for c in (cam_center_axes(i)[0] for i in rec.images.values() if i.has_pose)])
        spread = float(np.percentile(np.linalg.norm(cams - np.median(cams, 0), axis=1), 90))
        n_b = int(lab.sum())
        if 0 < n_b < len(pts) and min(n_b, len(pts) - n_b) >= 0.15 * len(pts) and np.linalg.norm(a_ - b_) > 0.8 * spread:
            keep = lab if n_b > len(pts) - n_b else ~lab
            print(f"battle starts on two spawns ({len(pts) - n_b} / {n_b}, {np.linalg.norm(a_ - b_):.2f} units apart): "
                  f"the model is in stage coordinates; anchored on the larger group")
            pts = pts[keep]
    med = np.median(pts, 0)
    close = pts[np.linalg.norm(pts - med, axis=1) <= np.percentile(np.linalg.norm(pts - med, axis=1), 75) + 1e-9]
    print(f"battle starts: {len(pts)}, spread {np.median(np.linalg.norm(pts - med, axis=1)):.3f} model units")
    return np.median(close, 0)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--work", required=True)
    ap.add_argument("--stage", required=True)
    ap.add_argument("--model", default="0")
    ap.add_argument("--rule", default=None)
    ap.add_argument("--anchor", nargs=2, type=float, metavar=("X", "Y"),
                    help="own spawn on the model ground plane (default: median of the battle starts)")
    ap.add_argument("--battles", action="append", default=[], help="battle files, for the automatic anchor")
    a = ap.parse_args()
    work = pathlib.Path(a.work)
    rec = load_model(work, a.model)
    up, _ = gravity(rec)
    e1, e2 = ground_basis(up)
    if a.anchor is None:
        a.anchor = battle_start_anchor(work, rec, e1, e2, a.battles, a.stage)
        print(f"anchor from battle starts: {np.round(a.anchor, 3)}")
    pts3 = np.array([p.xyz for p in rec.points3D.values() if p.track.length() >= 4])
    P = np.stack([pts3 @ e1, pts3 @ e2], 1)
    cams = np.array([[c @ e1, c @ e2] for c, *_ in (cam_center_axes(i) for i in rec.images.values() if i.has_pose)])
    # a few percent of registrations can be failures far away: size the play area from the 90th
    # percentile of the camera distances to their median
    centre = np.median(cams, 0)
    extent = 2.0 * float(np.percentile(np.linalg.norm(cams - centre, axis=1), 90))
    near = np.linalg.norm(P - centre, axis=1) < 0.75 * extent
    P = P[near]
    rng = np.random.default_rng(0)
    if len(P) > 30000:
        P = P[rng.choice(len(P), 30000, replace=False)]
    st = next(s for s in json.load(open(ROOT / "data" / "stage" / "stages.json", encoding="utf-8"))["stages"] if s["key"] == a.stage)
    path = ROOT / (st["rules"].get(a.rule, st["file"]) if a.rule else st["file"])
    k = 0.25
    dist, small = drawing_distance(path, k)
    spawns = np.array((st.get("rule_spawns") or {}).get(a.rule) or st["spawns"], float) * k
    span_d = float(np.linalg.norm(spawns[0] - spawns[1]))
    anchor_m = np.array(a.anchor)
    cap = 12.0
    best = []
    # scale: from the camera height (localize.expected_scale) within a factor 1.5; without it the
    # spawn-to-spawn distance is most of the play area in every stage. A free scale let the walls of a
    # shrunken model sit on the dense lines around the spawn (ナメロウ, タラポート, 2026-11).
    s_exp, h_cam = expected_scale(rec, up, e1, e2)
    if s_exp:
        scales = np.exp(np.linspace(np.log(s_exp * k / 1.5), np.log(s_exp * k * 1.5), 32))
        print(f"camera height {h_cam:.3f} units: expected scale {s_exp:.1f} drawing px per unit")
    else:
        scales = np.exp(np.linspace(np.log(0.5 * span_d / extent), np.log(2.5 * span_d / extent), 48))
        print("camera height not measurable: scale searched from the spawn distance")
    # a stage whose own spawn is known from its map screen (data/position/mapscreen_overrides.json)
    ov = ROOT / "data" / "position" / "mapscreen_overrides.json"
    forced = (json.load(open(ov, encoding="utf-8")).get(a.stage) or {}).get("anchor_spawn") if ov.exists() else None
    anchors = [int(forced)] if forced is not None else list(range(len(spawns)))
    if forced is not None:
        print(f"own spawn fixed on drawing spawn {forced} (mapscreen_overrides.json)")
    for mirror in (False, True):
        for ai in anchors:
            for s in scales:
                for ang in np.radians(np.arange(0, 360, 2.0)):
                    sc = score(dist, transform(P, s, ang, anchor_m, spawns[ai], mirror), cap)
                    best.append((sc, s, ang, ai, mirror))
    best.sort(key=lambda r: r[0])
    # refine the best few with scale, angle and a small translation
    results = []
    for sc0, s0, ang0, ai, mirror in best[:8]:
        cur = (sc0, s0, ang0, np.zeros(2))
        step = (0.03, np.radians(1.0), 4.0)
        for _ in range(60):
            improved = False
            for ds, da, dx, dy in [(1, 0, 0, 0), (-1, 0, 0, 0), (0, 1, 0, 0), (0, -1, 0, 0), (0, 0, 1, 0), (0, 0, -1, 0), (0, 0, 0, 1), (0, 0, 0, -1)]:
                s = cur[1] * (1 + ds * step[0])
                ang = cur[2] + da * step[1]
                t = cur[3] + np.array([dx, dy]) * step[2]
                sc = score(dist, transform(P, s, ang, anchor_m, spawns[ai] + t, mirror), cap)
                if sc < cur[0] - 1e-4:
                    cur = (sc, s, ang, t)
                    improved = True
            if not improved:
                step = (step[0] / 2, step[1] / 2, step[2] / 2)
                if step[2] < 0.5:
                    break
        results.append((cur[0], cur[1], cur[2], cur[3], ai, mirror))
    results.sort(key=lambda r: r[0])
    # the game shows each player the stage turned so their own spawn is always the same place; on a
    # point-symmetric stage either drawing spawn fits, so keep the player's base on drawing spawn 0
    # (like the in-game map keeps it bottom-left) unless spawn 1 fits clearly better
    best0 = next((r for r in results if r[4] == anchors[0] and not r[5]), None)
    if best0 is not None and best0[0] <= results[0][0] / 0.9:
        results.remove(best0)
        results.insert(0, best0)
    sc, s, ang, t, ai, mirror = results[0]
    alt = next((r for r in results if r[5] != mirror), None)
    print(f"best: score {sc:.2f} (cap {cap}), scale {s / k:.1f} drawing px per model unit, angle {np.degrees(ang):.1f} deg, "
          f"anchor spawn {ai}, shift {np.round(t / k, 1)} px, mirrored {mirror}")
    for r in results[:5]:
        print(f"  candidate score {r[0]:.2f} scale {r[1] / k:.1f} angle {np.degrees(r[2]):.1f} anchor {r[4]} mirrored {r[5]}")
    if mirror:
        print("WARNING: the mirrored drawing fits best; check the drawing orientation")
    # as a complex similarity on full-resolution drawing pixels: z' = S z + O
    S = (s / k) * np.exp(1j * ang)
    anchor_full = (spawns[ai] + t) / k
    O = complex(*anchor_full) - S * complex(*anchor_m)
    out = {"sim": [[S.real, S.imag], [O.real, O.imag]], "anchor_spawn": int(ai), "score": sc, "mirrored": bool(mirror),
           "runner_up_score": results[1][0] if len(results) > 1 else None}
    json.dump(out, open(work / f"register_model{a.model}.json", "w"), indent=1)
    vis = cv2.cvtColor(small, cv2.COLOR_GRAY2BGR)
    for q in transform(P, s, ang, anchor_m, spawns[ai] + t, mirror)[::3]:
        x, y = int(q[0]), int(q[1])
        if 0 <= x < vis.shape[1] and 0 <= y < vis.shape[0]:
            vis[y, x] = (0, 0, 230)
    for sp in spawns:
        cv2.circle(vis, (int(sp[0]), int(sp[1])), 8, (0, 170, 0), 2)
    cv2.imwrite(str(work / f"register_model{a.model}.png"), vis)
    print(f"saved {work / f'register_model{a.model}.png'}")


if __name__ == "__main__":
    main()
