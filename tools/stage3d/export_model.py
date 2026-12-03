"""Write a stage model for the Rust runtime (rust/src/position/model.rs) into data/position/models/<stage>/.

  python tools/stage3d/export_model.py --work DIR --stage KEY --anchor X Y [--model 0] [--r R] [--accuracy ACC.json]

Format version 2 (little-endian):
  model.json     camera, VLAD size, ground-plane basis, camera-to-player distance r, model -> drawing
                 similarity (register.py), spawns, accuracy against the in-game map (evaluate.py)
  centroids.f32  k x 128 f32 VLAD centroids
  points.bin     per 3D point: xyz (3 x f32), descriptor (128 x f16: normalised mean of its observations)
  frames.bin     per model image: VLAD scale (f32), VLAD (k*128 x i8), n (u32), then n x (point index u32,
                 x f32, y f32) for the keypoints of the image that have a 3D point

LightGlue matches a frame against a model image's keypoints carrying their points' descriptors
(as good as the images' own descriptors in tests, and far smaller).
"""
import argparse
import json
import pathlib
import sys

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from localize import load_model, cam_center_axes, gravity, ground_basis  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parents[2]


def main():
    import h5py

    ap = argparse.ArgumentParser()
    ap.add_argument("--work", required=True)
    ap.add_argument("--model", default="0")
    ap.add_argument("--stage", required=True)
    ap.add_argument("--min-track", type=int, default=3)
    ap.add_argument("--r", type=float, help="camera-to-player distance in model units (default: evaluate.py's fit)")
    ap.add_argument("--accuracy", help="evaluate.py --out JSON")
    ap.add_argument("--battles", type=int, default=0, help="battles the model was built from")
    ap.add_argument("--out", default=str(ROOT / "data" / "position" / "models"))
    a = ap.parse_args()
    work = pathlib.Path(a.work)
    rec = load_model(work, a.model)
    up, _ = gravity(rec)
    e1, e2 = ground_basis(up)
    reg = json.load(open(work / f"register_model{a.model}.json"))
    calp = work / "calibration.json"
    if calp.exists():
        # calibrate.py: structure + spawn + ground truth refined together
        cal = json.load(open(calp))
        reg["sim"] = cal["sim"]
    acc = json.load(open(a.accuracy)) if a.accuracy else None
    r = a.r if a.r is not None else (json.load(open(calp))["r"] if calp.exists() else (acc["r"] if acc else None))
    if r is None:
        # no ground truth for this stage: the camera sits about 2.4 lines (~183 drawing px) behind
        # the player in the stages measured so far
        S = abs(complex(*reg["sim"][0]))
        r = 183.0 / S
    z = np.load(work / "vlad.npz")
    vidx = {n: i for i, n in enumerate(z["names"])}
    feats = h5py.File(work / "feats.h5", "r")
    cam = rec.cameras[next(iter(rec.cameras))]
    f, cx, cy = [float(v) for v in cam.params[:3]]

    # registered images whose camera lies in the play area (a few far-away registrations are failures)
    imgs = [img for img in rec.images.values() if img.has_pose]
    cents = np.array([cam_center_axes(i)[0] for i in imgs])
    med = np.median(cents, 0)
    spread = np.percentile(np.linalg.norm(cents - med, axis=1), 90)
    imgs = [i for i, c in zip(imgs, cents) if np.linalg.norm(c - med) < 3.0 * spread]

    keep = {pid: p for pid, p in rec.points3D.items() if p.track.length() >= a.min_track}
    order = sorted(keep)
    index = {pid: i for i, pid in enumerate(order)}
    acc_d = np.zeros((len(order), 128), np.float64)
    frames = []
    for img in imgs:
        if img.name not in vidx:
            continue
        g = feats[img.name]
        kp = g["kp"][()]
        desc = g["desc"][()].astype(np.float32)
        desc /= np.linalg.norm(desc, axis=1, keepdims=True) + 1e-12
        obs = []
        for k, p2 in enumerate(img.points2D):
            if p2.has_point3D() and p2.point3D_id in index:
                j = index[p2.point3D_id]
                acc_d[j] += desc[k]
                obs.append((j, float(kp[k, 0]), float(kp[k, 1])))
        if len(obs) >= 20:
            frames.append((img.name, obs))
    acc_d /= np.linalg.norm(acc_d, axis=1, keepdims=True) + 1e-12
    xyz = np.array([keep[pid].xyz for pid in order], np.float32)

    out = pathlib.Path(a.out) / a.stage
    out.mkdir(parents=True, exist_ok=True)
    rec_dt = np.dtype([("xyz", "<f4", 3), ("desc", "<f2", 128)])
    pts = np.zeros(len(order), rec_dt)
    pts["xyz"] = xyz
    pts["desc"] = acc_d.astype(np.float16)
    pts.tofile(out / "points.bin")
    with open(out / "frames.bin", "wb") as fh:
        for name, obs in frames:
            v = z["vlad"][vidx[name]].astype(np.float32)
            sc = float(np.abs(v).max()) / 127.0 or 1.0
            fh.write(np.float32(sc).astype("<f4").tobytes())
            fh.write(np.clip(np.round(v / sc), -127, 127).astype(np.int8).tobytes())
            fh.write(np.uint32(len(obs)).astype("<u4").tobytes())
            o = np.zeros(len(obs), np.dtype([("i", "<u4"), ("x", "<f4"), ("y", "<f4")]))
            o["i"] = [t[0] for t in obs]
            o["x"] = [t[1] for t in obs]
            o["y"] = [t[2] for t in obs]
            fh.write(o.tobytes())
    z["centroids"].astype("<f4").tofile(out / "centroids.f32")
    st = json.load(open(ROOT / "data" / "stage" / "stages.json", encoding="utf-8"))
    entry = next(s for s in st["stages"] if s["key"] == a.stage)
    meta = {
        "stage": a.stage, "version": 2,
        "camera": {"f": f, "cx": cx, "cy": cy},
        "k": int(z["centroids"].shape[0]), "n_points": len(order), "n_frames": len(frames),
        "up": up.tolist(), "e1": e1.tolist(), "e2": e2.tolist(), "r": float(r),
        "to_drawing": reg["sim"],
        "spawns_drawing": entry["spawns"],
        "battles": a.battles,
    }
    if acc:
        meta["accuracy"] = {k: acc[k] for k in ("n", "median_px", "p90_px", "median_lines")}
    json.dump(meta, open(out / "model.json", "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    json.dump([n for n, _ in frames], open(out / "frames.json", "w"), indent=0)
    size = sum(p.stat().st_size for p in out.iterdir())
    print(f"{a.stage}: {len(order)} points, {len(frames)} images, r={r:.3f}, {size / 1e6:.1f} MB -> {out}")


if __name__ == "__main__":
    main()
