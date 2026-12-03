"""Choose the stage model to use: the rebuilt one (data/position/work2 -> models_new) or the one in use,
refitted the same way (data/position/work -> models_refit_old), compared on the same ground truth.

A model is only usable when its calibration is sound, whatever its ground-truth error:
  * camera height 0.18-0.75 試し打ちライン (the game camera follows the player at a fixed height,
    0.31-0.42 on sound stages; fits shrunk onto the spawn had 0.04-0.16 and still scored best on
    ground truth crowded at the spawn)
  * at least 85 % of the model images' player positions on the stage
  * not a model of one area that puts views from elsewhere into it: unusable when it covers less
    than 20 % of the stage (1-line cells holding a model image's player position) and more than 10 %
    of the ground truth away from the own spawn (> 4 lines) is over 5 lines off, or when more than
    30 % of that ground truth is over 5 lines off (マンタマリア号 2026-11: 12 % covered, 29 % off;
    the old 7-battle models cover 14-16 % but are 2-3 % off; sound rebuilt models 0-3 %)
  * at least 10 ground-truth views
The usable candidates are compared on the views both localised (median and 90th percentile of the
held-out error): the rebuilt model is taken unless its median is worse by more than 0.05 lines or its
90th percentile by more than 10 %.

  python tools/stage3d/compare_models.py --stages a,b,... [--promote] [--out data/position/rebuild_summary.json]
With --promote the chosen model goes to data/position/models/<stage> (the one in use to models_prev);
a stage without a usable model loses its model (moved to models_prev).
"""
import argparse
import json
import pathlib
import shutil
import sys
import time

import cv2
import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from localize import load_model, cam_center_axes, gravity, ground_basis, stage_mask, PX_PER_LINE  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parents[2]
POS = ROOT / "data" / "position"
GATES = {"camera_height_lines": (0.18, 0.75), "contained": 0.85, "n": 10,
         "small_coverage": 0.20, "small_far_off": 0.10, "far_off": 0.30, "off_lines": 5.0, "min_far": 10}


def coverage(work, stage):
    """Share of the stage (1-line cells inside the outline) holding a model image's player position."""
    rec = load_model(work, "0")
    up, _ = gravity(rec)
    e1, e2 = ground_basis(up)
    cal = json.load(open(work / "calibration.json"))
    S, O, r = complex(*cal["sim"][0]), complex(*cal["sim"][1]), cal["r"]
    st = next(s for s in json.load(open(ROOT / "data" / "stage" / "stages.json", encoding="utf-8"))["stages"] if s["key"] == stage)
    im = cv2.imdecode(np.fromfile(str(ROOT / st["file"]), np.uint8), cv2.IMREAD_GRAYSCALE)
    k = 0.25
    small = cv2.resize(im, None, fx=k, fy=k, interpolation=cv2.INTER_AREA)
    mask = stage_mask(small, [v * k for v in (st.get("content") or [0, 0, st["width"], st["height"]])])
    cell = PX_PER_LINE * k
    hh, ww = mask.shape
    gy, gx = int(np.ceil(hh / cell)), int(np.ceil(ww / cell))
    ys, xs = np.nonzero(mask)
    stage_cells = set(zip((ys / cell).astype(int), (xs / cell).astype(int)))
    hit = set()
    for img in rec.images.values():
        if not img.has_pose:
            continue
        c, _, _, z = cam_center_axes(img)
        q = S * complex(c @ e1 + r * (z @ e1), c @ e2 + r * (z @ e2)) + O
        x, y = q.real * k, q.imag * k
        if 0 <= x < ww and 0 <= y < hh and mask[int(y), int(x)]:
            hit.add((int(y / cell), int(x / cell)))
    return len(hit & stage_cells) / max(1, len(stage_cells))


def candidate(work, models, stage):
    acc_p, views_p = work / "accuracy.json", work / "accuracy_views.json"
    if not acc_p.exists() or not views_p.exists() or not (models / stage / "model.json").exists():
        return None
    acc = json.load(open(acc_p))
    # battle map views only (calibrate.py --survey adds the survey points to the same file)
    views = {v["name"]: v for v in json.load(open(views_p, encoding="utf-8"))["views"] if not v.get("survey")}
    c = {"work": str(work), "models": str(models / stage), "n": acc.get("n", 0), "median": acc.get("median_lines"),
         "p90": acc.get("p90_px", 0) / PX_PER_LINE, "median_far": acc.get("median_far_lines"), "p90_far": acc.get("p90_far_lines"),
         "n_far": acc.get("n_far", 0), "camera_height_lines": acc.get("camera_height_lines"), "contained": acc.get("contained"),
         "coverage": coverage(work, stage)}
    far = np.array([v["err_lines"] for v in views.values() if v.get("from_own_spawn_lines", 0) > 4.0])
    c["far_off"] = float(np.mean(far > GATES["off_lines"])) if len(far) else None
    lo, hi = GATES["camera_height_lines"]
    why = []
    if not c["camera_height_lines"] or not lo <= c["camera_height_lines"] <= hi:
        why.append(f"camera height {c['camera_height_lines']}")
    if (c["contained"] or 0) < GATES["contained"]:
        why.append(f"on the stage {c['contained']:.0%}")
    fo = c["far_off"]
    if fo is not None and c["n_far"] >= GATES["min_far"]:
        if (c["coverage"] < GATES["small_coverage"] and fo > GATES["small_far_off"]) or fo > GATES["far_off"]:
            why.append(f"covers {c['coverage']:.0%} of the stage and {fo:.0%} of the views away from the spawn are over "
                       f"{GATES['off_lines']:.0f} lines off")
    if c["n"] < GATES["n"]:
        why.append(f"{c['n']} ground-truth views")
    c["usable"] = not why
    c["why_not"] = why
    return c, views


def on_common(a_views, b_views):
    common = sorted(set(a_views) & set(b_views))
    if len(common) < 5:
        return None
    ea = np.array([a_views[n]["err_lines"] for n in common])
    eb = np.array([b_views[n]["err_lines"] for n in common])
    return {"n": len(common), "a_median": float(np.median(ea)), "a_p90": float(np.percentile(ea, 90)),
            "b_median": float(np.median(eb)), "b_p90": float(np.percentile(eb, 90))}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--stages", required=True)
    ap.add_argument("--new-work", default=str(POS / "work2"))
    ap.add_argument("--new-models", default=str(POS / "models_new"))
    ap.add_argument("--old-work", default=str(POS / "work"))
    ap.add_argument("--old-models", default=str(POS / "models_refit_old"))
    ap.add_argument("--promote", action="store_true")
    ap.add_argument("--out", default=str(POS / "rebuild_summary.json"))
    a = ap.parse_args()
    summary = json.load(open(a.out, encoding="utf-8")) if pathlib.Path(a.out).exists() else {}
    for st in a.stages.split(","):
        new = candidate(pathlib.Path(a.new_work) / st, pathlib.Path(a.new_models), st)
        old = candidate(pathlib.Path(a.old_work) / st, pathlib.Path(a.old_models), st) if (POS / "models" / st).exists() else None
        rec = {"time": time.strftime("%Y-%m-%d %H:%M"), "new": new[0] if new else None, "old": old[0] if old else None}
        nu, ou = bool(new and new[0]["usable"]), bool(old and old[0]["usable"])
        if nu and ou:
            cm = on_common(new[1], old[1])
            rec["common"] = cm
            if cm is None:
                pick = "new" if new[0]["median"] <= old[0]["median"] + 0.05 else "old"
            else:
                pick = "new" if (cm["a_median"] <= cm["b_median"] + 0.05 and cm["a_p90"] <= cm["b_p90"] * 1.1) else "old"
        else:
            pick = "new" if nu else ("old" if ou else None)
        rec["chosen"] = pick
        summary[st] = rec

        def desc(c):
            if not c:
                return "none"
            s = f"{c[0]['median']:.2f}/{c[0]['p90']:.2f} lines (n={c[0]['n']}), far {c[0]['median_far'] or 0:.2f}/{c[0]['p90_far'] or 0:.2f}, " \
                f"camera {c[0]['camera_height_lines'] or 0:.2f}, on stage {c[0]['contained'] or 0:.0%}, covers {c[0]['coverage']:.0%}, "                 f"far >5 lines {c[0]['far_off'] if c[0]['far_off'] is not None else 0:.0%}"
            return s + ("" if c[0]["usable"] else f" [not usable: {'; '.join(c[0]['why_not'])}]")
        print(f"{st}: new {desc(new)} | in use (refitted) {desc(old)} -> {pick or 'no model'}"
              + (f" (common views n={rec['common']['n']}: new {rec['common']['a_median']:.2f}/{rec['common']['a_p90']:.2f}, "
                 f"in use {rec['common']['b_median']:.2f}/{rec['common']['b_p90']:.2f})" if rec.get("common") else ""), flush=True)
        if a.promote:
            dst = POS / "models" / st
            prev = POS / "models_prev" / st
            if dst.exists():
                prev.parent.mkdir(parents=True, exist_ok=True)
                if prev.exists():
                    shutil.rmtree(prev)
                shutil.move(str(dst), str(prev))
            if pick:
                shutil.copytree((new if pick == "new" else old)[0]["models"], dst)
        json.dump(summary, open(a.out, "w", encoding="utf-8"), ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
