"""Localise gameplay frames against a stage model built by sfm.py, and inspect the model.

  inspect  --work DIR [--model 0]                  gravity, top-down point density + camera track image
  localize --work DIR --session VIDEO BATTLES.json MAPSCAN.json --battles 13,20 [--fps 1] --out OUT.json

The game camera never rolls, so the camera x-axes of all registered images span the horizontal
plane: "up" is the direction most orthogonal to all of them.
"""
import argparse
import json
import pathlib
import subprocess
import sys
import time

import cv2
import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from sfm import W, H, static_mask, ink_mask_at, dead_intervals, map_times, session_name  # noqa: E402


def load_model(work, model):
    import pycolmap
    return pycolmap.Reconstruction(str(pathlib.Path(work) / "colmap" / "sparse" / str(model)))


def cam_center_axes(img):
    """World-space camera centre, right (x), down (y) and forward (z) axes of a pycolmap image."""
    T = img.cam_from_world() if callable(img.cam_from_world) else img.cam_from_world
    R = np.asarray(T.rotation.matrix())
    t = np.asarray(T.translation)
    c = -R.T @ t
    return c, R[0], R[1], R[2]


def gravity(rec):
    rights, downs = [], []
    for img in rec.images.values():
        if not img.has_pose:
            continue
        _, x, y, _ = cam_center_axes(img)
        rights.append(x)
        downs.append(y)
    X = np.array(rights)
    w, v = np.linalg.eigh(X.T @ X)
    up = v[:, 0]
    if np.mean(np.array(downs) @ up) > 0:  # camera y points down
        up = -up
    return up, float(w[0] / w.sum())


def ground_basis(up):
    """Two horizontal axes oriented like image coordinates seen from above (x right, y down), so
    that the model's ground plane maps onto a top-down drawing by a similarity without a mirror."""
    a = np.array([1.0, 0, 0]) if abs(up[0]) < 0.9 else np.array([0, 1.0, 0])
    e1 = np.cross(up, a)
    e1 /= np.linalg.norm(e1)
    e2 = np.cross(e1, up)
    return e1, e2


# The game camera follows the player at a fixed height, so a model's camera height above the floor
# under it, times the model -> drawing scale, is about the same in every stage: 0.31-0.42 試し打ちライン
# (median 0.34) on the 17 of 23 stages whose calibration was sound in 2026-11. It sets each model's scale
# without the ground truth, which crowds near the own spawn: fits that shrank the whole model to within a
# line or two of the spawn scored best there (ナメロウ 0.04 lines of camera height, タラポート 0.05,
# マサバ 0.13, コンブ 0.16).
CAMERA_HEIGHT_LINES = 0.35
CAMERA_HEIGHT_SIGMA = 0.15  # on the log scale
PX_PER_LINE = 77.7


def camera_height(rec, up, e1, e2, step=3):
    """Median height of the cameras above the floor right under them, in model units (None without
    enough structure): the highest structure below the camera within a small radius."""
    from scipy.spatial import cKDTree
    P = np.array([p.xyz for p in rec.points3D.values() if p.track.length() >= 3])
    if len(P) < 100:
        return None
    ph = P @ up
    tree = cKDTree(np.stack([P @ e1, P @ e2], 1))
    cams = [cam_center_axes(img)[0] for img in rec.images.values() if img.has_pose]
    G = np.array([[c @ e1, c @ e2] for c in cams])
    hc = np.array([c @ up for c in cams])
    spread = float(np.percentile(np.linalg.norm(G - np.median(G, 0), axis=1), 90))
    hs = []
    for g, h in zip(G[::step], hc[::step]):
        idx = tree.query_ball_point(g, 0.05 * spread)
        if len(idx) < 5:
            continue
        below = ph[idx][ph[idx] < h]
        if len(below) >= 5:
            hs.append(h - np.percentile(below, 90))
    return float(np.median(hs)) if len(hs) >= 50 else None


def expected_scale(rec, up, e1, e2):
    """Drawing pixels per model unit implied by the camera height (None when it cannot be measured)."""
    h = camera_height(rec, up, e1, e2)
    return (CAMERA_HEIGHT_LINES * PX_PER_LINE / h, h) if h and h > 0 else (None, h)


def stage_mask(im, box, close=5):
    """Pixels of a stage drawing inside the stage outline: what the background outside the outline (from
    the border of the content box) cannot reach without crossing a line."""
    h, w = im.shape
    lines = cv2.dilate((im < 160).astype(np.uint8), np.ones((close, close), np.uint8))
    x0, y0, x1, y1 = [int(round(v)) for v in box]
    x0, y0, x1, y1 = max(0, x0 - 30), max(0, y0 - 30), min(w, x1 + 30), min(h, y1 + 30)
    free = (lines[y0:y1, x0:x1] == 0).astype(np.uint8)
    pad = np.pad(free, 1, constant_values=1) * 255
    ff = np.zeros((pad.shape[0] + 2, pad.shape[1] + 2), np.uint8)
    cv2.floodFill(pad, ff, (0, 0), 128)
    mask = np.zeros((h, w), bool)
    mask[y0:y1, x0:x1] = pad[1:-1, 1:-1] != 128
    return mask


def cmd_inspect(a):
    rec = load_model(a.work, a.model)
    up, resid = gravity(rec)
    e1, e2 = ground_basis(up)
    pts = np.array([p.xyz for p in rec.points3D.values() if p.track.length() >= 3])
    cams = []
    for img in rec.images.values():
        if img.has_pose:
            c, x, y, z = cam_center_axes(img)
            cams.append((img.name, c, z))
    cams.sort()
    P = np.stack([pts @ e1, pts @ e2], 1)
    C = np.array([[c @ e1, c @ e2] for _, c, _ in cams])
    hts = pts @ up
    lo, hi = np.percentile(P, 1, 0), np.percentile(P, 99, 0)
    span = (hi - lo).max()
    size = 1400
    s = (size - 80) / span

    def px(q):
        return ((q - lo) * s + 40).astype(int)

    img = np.zeros((size, size, 3), np.uint8)
    q = px(P)
    ok = (q[:, 0] >= 0) & (q[:, 0] < size) & (q[:, 1] >= 0) & (q[:, 1] < size)
    dens = np.zeros((size, size), np.float32)
    np.add.at(dens, (q[ok, 1], q[ok, 0]), 1.0)
    dens = np.log1p(cv2.GaussianBlur(dens, (0, 0), 1.2) * 4)
    img[..., 1] = np.clip(dens / dens.max() * 255, 0, 255).astype(np.uint8)
    img[..., 0] = img[..., 1]
    img[..., 2] = img[..., 1]
    qc = px(C)
    for k, (name, c, z) in enumerate(cams):
        col = (0, 180, 255) if "_b08_" in name else (255, 120, 0) if "_b09_" in name else (80, 255, 80) if "_b10_" in name else (200, 80, 255)
        if 0 <= qc[k][0] < size and 0 <= qc[k][1] < size:
            cv2.circle(img, (int(qc[k][0]), int(qc[k][1])), 2, col, -1)
    out = pathlib.Path(a.work) / f"topdown_model{a.model}.png"
    cv2.imwrite(str(out), img)
    print(f"images {rec.num_reg_images()} points {len(pts)} up {np.round(up, 3)} roll residual {resid:.4f}")
    print(f"height spread of points (5-95%): {np.percentile(hts, 5):.2f} .. {np.percentile(hts, 95):.2f}; ground span {span:.2f}")
    print(f"saved {out}")


# ------------------------------------------------------------------------------------------ localise
class Localizer:
    def __init__(self, work, model, topk=8, matcher="lg", db_subset=False, db_every=1, point_desc=False):
        import h5py
        import torch
        import kornia.feature as KF
        import pycolmap

        self.work = pathlib.Path(work)
        self.rec = load_model(work, model)
        self.cam = self.rec.cameras[next(iter(self.rec.cameras))]
        self.dev = torch.device("cuda")
        self.torch = torch
        self.pycolmap = pycolmap
        self.ext = KF.ALIKED.from_pretrained("aliked-n16", max_num_keypoints=2048, detection_threshold=0.15, device=self.dev).eval()
        self.lg = KF.LightGlue("aliked", filter_threshold=0.1).eval().to(self.dev)
        z = np.load(self.work / "vlad.npz")
        self.cent = torch.from_numpy(z["centroids"]).to(self.dev)
        vnames = list(z["names"])
        reg = {img.name: img for img in self.rec.images.values() if img.has_pose}
        keep = [i for i, n in enumerate(vnames) if n in reg][::db_every]
        self.db_names = [vnames[i] for i in keep]
        self.db_vlad = torch.from_numpy(z["vlad"][keep].astype(np.float32)).to(self.dev)
        feats = h5py.File(self.work / "feats.h5", "r")
        self.db = {}
        for n in self.db_names:
            img = reg[n]
            ids = np.array([p.point3D_id if p.has_point3D() else -1 for p in img.points2D], np.int64)
            kp = feats[n]["kp"][()]
            desc = feats[n]["desc"][()].astype(np.float32)
            if db_subset:
                # only keypoints with a 3D point (what a compact model stores)
                sel = ids >= 0
                kp, desc, ids = kp[sel], desc[sel], ids[sel]
            self.db[n] = (torch.from_numpy(kp).to(self.dev), torch.from_numpy(desc).to(self.dev), ids)
        feats.close()
        self.xyz = {pid: p.xyz for pid, p in self.rec.points3D.items()}
        if point_desc:
            # every model keypoint gets the shared descriptor of its 3D point (normalised mean of all
            # observations): the compact model stores one descriptor per point
            acc = {}
            for n in self.db_names:
                _, d1, ids = self.db[n]
                dn = torch.nn.functional.normalize(d1, dim=1).cpu().numpy()
                for i, pid in enumerate(ids):
                    if pid >= 0:
                        acc[pid] = acc.get(pid, 0) + dn[i]
            for n in self.db_names:
                kp1, d1, ids = self.db[n]
                dd = d1.cpu().numpy().copy()
                for i, pid in enumerate(ids):
                    if pid >= 0:
                        v = acc[pid]
                        dd[i] = v / (np.linalg.norm(v) + 1e-12)
                self.db[n] = (kp1, torch.from_numpy(dd).to(self.dev), ids)
        if matcher == "points":
            # one descriptor per 3D point: the normalised mean of its observations (what the Rust
            # runtime stores), and the points each model image sees
            acc = {}
            for n in self.db_names:
                _, d1, ids = self.db[n]
                dn = torch.nn.functional.normalize(d1, dim=1).cpu().numpy()
                for i, pid in enumerate(ids):
                    if pid >= 0:
                        a = acc.get(pid)
                        acc[pid] = dn[i].copy() if a is None else a + dn[i]
            self.pid_list = np.array(sorted(acc), np.int64)
            self.pid_index = {pid: k for k, pid in enumerate(self.pid_list)}
            P = np.stack([acc[pid] for pid in self.pid_list]).astype(np.float32)
            P /= np.linalg.norm(P, axis=1, keepdims=True) + 1e-12
            self.pdesc = torch.from_numpy(P).to(self.dev)
            self.pxyz = np.stack([self.xyz[pid] for pid in self.pid_list])
            self.visible = {n: np.unique([self.pid_index[pid] for pid in self.db[n][2] if pid >= 0]) for n in self.db_names}
            print(f"points mode: {len(self.pid_list)} points with descriptors", flush=True)
        self.mask = static_mask()
        self.topk = topk
        self.matcher = matcher
        self.size = torch.tensor([[W, H]], device=self.dev)

    def match(self, kp, d, kp1, d1):
        """(query index, db index, score) pairs: LightGlue, or mutual nearest neighbours with a
        ratio test on the descriptors (what the Rust runtime can do without a second network)."""
        torch = self.torch
        if self.matcher == "lg":
            with torch.inference_mode(), torch.autocast("cuda", dtype=torch.float16):
                r = self.lg({"image0": {"keypoints": kp[None], "descriptors": d[None], "image_size": self.size},
                             "image1": {"keypoints": kp1[None], "descriptors": d1[None], "image_size": self.size}})
            return r["matches"][0].cpu().numpy(), r["scores"][0].float().cpu().numpy()
        with torch.inference_mode():
            sim = d @ d1.T
            top2 = sim.topk(2, dim=1)
            j = top2.indices[:, 0]
            back = sim.argmax(0)
            i = torch.arange(len(d), device=self.dev)
            dist1 = (2 - 2 * top2.values[:, 0]).clamp(min=0).sqrt()
            dist2 = (2 - 2 * top2.values[:, 1]).clamp(min=0).sqrt()
            ok = (back[j] == i) & (dist1 < 0.9 * dist2) & (top2.values[:, 0] > 0.75)
            m = torch.stack([i[ok], j[ok]], 1).cpu().numpy()
            return m, top2.values[ok, 0].float().cpu().numpy()

    def features(self, im):
        torch = self.torch
        x = torch.from_numpy(cv2.cvtColor(im, cv2.COLOR_BGR2RGB)).permute(2, 0, 1).float().div(255)[None].to(self.dev)
        with torch.inference_mode():
            r = self.ext(x)[0]
        kp = r.keypoints.float().cpu().numpy()
        xi = np.clip(kp[:, 0].astype(int), 0, W - 1)
        yi = np.clip(kp[:, 1].astype(int), 0, H - 1)
        keep = (self.mask[yi, xi] > 0) & ~ink_mask_at(im, kp)
        kp_t = torch.from_numpy(kp[keep]).to(self.dev)
        d_t = r.descriptors.float()[torch.from_numpy(keep).to(self.dev)]
        return kp_t, d_t

    def vlad(self, d):
        torch = self.torch
        k = self.cent.shape[0]
        v = torch.zeros(k, d.shape[1], device=self.dev)
        dn = torch.nn.functional.normalize(d, dim=1)
        assign = (dn @ self.cent.T).argmax(1)
        v.index_add_(0, assign, dn - self.cent[assign])
        v = torch.nn.functional.normalize(v, dim=1).flatten()
        v = torch.sign(v) * v.abs().sqrt()
        return torch.nn.functional.normalize(v, dim=0)

    def localize(self, im, prior=None):
        torch = self.torch
        kp, d = self.features(im)
        if len(kp) < 20:
            return None
        sims = self.db_vlad @ self.vlad(d)
        cand = [self.db_names[i] for i in torch.topk(sims, self.topk).indices.tolist()]
        if prior:
            cand = list(dict.fromkeys(prior + cand))[: self.topk + len(prior)]
        if self.matcher == "points":
            vis = np.unique(np.concatenate([self.visible[n] for n in cand]))
            with torch.inference_mode():
                sim = d @ self.pdesc[torch.from_numpy(vis).to(self.dev)].T
                top2 = sim.topk(2, dim=1)
            v1 = top2.values[:, 0].cpu().numpy()
            v2 = top2.values[:, 1].cpu().numpy()
            j = vis[top2.indices[:, 0].cpu().numpy()]
            d1 = np.sqrt(np.clip(2 - 2 * v1, 0, None))
            d2 = np.sqrt(np.clip(2 - 2 * v2, 0, None))
            ok = (d1 < 0.9 * d2) & (v1 > 0.7)
            qi = np.nonzero(ok)[0]
            if len(qi) < 12:
                return None
            p2 = kp.cpu().numpy()[qi].astype(np.float64) + 0.5
            p3 = self.pxyz[j[qi]].astype(np.float64)
            opts = self.pycolmap.AbsolutePoseEstimationOptions()
            opts.ransac.max_error = 8.0
            res = self.pycolmap.estimate_and_refine_absolute_pose(p2, p3, self.cam, opts)
            if res is None:
                return None
            T = res["cam_from_world"]
            R = np.asarray(T.rotation.matrix())
            t = np.asarray(T.translation)
            return {"center": (-R.T @ t).tolist(), "R": R.tolist(), "inliers": int(np.sum(res["inlier_mask"])),
                    "matches": int(len(qi)), "support": cand[:3]}
        best = {}
        for n in cand:
            kp1, d1, ids = self.db[n]
            m, sc = self.match(kp, d, kp1, d1)
            for (i, j), s in zip(m, sc):
                pid = ids[j]
                if pid < 0:
                    continue
                if i not in best or best[i][1] < s:
                    best[i] = (pid, s, n)
        if len(best) < 12:
            return None
        qi = np.array(list(best.keys()))
        p2 = kp.cpu().numpy()[qi].astype(np.float64) + 0.5
        p3 = np.array([self.xyz[best[i][0]] for i in qi], np.float64)
        opts = self.pycolmap.AbsolutePoseEstimationOptions()
        opts.ransac.max_error = 8.0
        res = self.pycolmap.estimate_and_refine_absolute_pose(p2, p3, self.cam, opts)
        if res is None:
            return None
        T = res["cam_from_world"]
        R = np.asarray(T.rotation.matrix())
        t = np.asarray(T.translation)
        support = {}
        for i, inl in zip(qi, res["inlier_mask"]):
            if inl:
                support[best[i][2]] = support.get(best[i][2], 0) + 1
        return {"center": (-R.T @ t).tolist(), "R": R.tolist(), "inliers": int(np.sum(res["inlier_mask"])),
                "matches": int(len(qi)), "support": sorted(support, key=support.get, reverse=True)[:3]}


def cmd_localize(a):
    loc = Localizer(a.work, a.model, matcher=a.matcher, db_subset=a.db_subset, db_every=a.db_every, point_desc=a.point_desc)
    video, battles_path, mapscan = a.session
    battles = json.load(open(battles_path, encoding="utf-8"))
    battles = battles["battles"] if isinstance(battles, dict) else battles
    maps = map_times(mapscan)
    out = []
    t_all = time.time()
    for b in battles:
        if int(b["index"]) not in a.battles:
            continue
        t0, t1 = float(b["t_start"]) + 2.0, float(b["t_end"])
        dead = dead_intervals(b)
        cmd = ["ffmpeg", "-v", "error", "-nostdin", "-ss", f"{t0:.3f}", "-i", video, "-t", f"{t1 - t0:.3f}",
               "-vf", f"fps={a.fps},scale={W}:{H}", "-f", "rawvideo", "-pix_fmt", "bgr24", "-"]
        p = subprocess.Popen(cmd, stdout=subprocess.PIPE)
        i = 0
        prior = None
        ok = 0
        times = []
        while True:
            buf = p.stdout.read(W * H * 3)
            if len(buf) < W * H * 3:
                break
            t = t0 + i / a.fps
            i += 1
            state = "dead" if any(s <= t <= e for s, e in dead) else "map" if maps.size and np.min(np.abs(maps - t)) < 0.8 else "play"
            if state != "play":
                out.append({"battle": int(b["index"]), "t": round(t, 2), "state": state})
                prior = None
                continue
            im = np.frombuffer(buf, np.uint8).reshape(H, W, 3)
            s = time.time()
            r = loc.localize(im, prior)
            times.append(time.time() - s)
            rec = {"battle": int(b["index"]), "t": round(t, 2), "state": "play"}
            if r and r["inliers"] >= a.min_inliers:
                rec.update(r)
                prior = r["support"]
                ok += 1
            else:
                prior = None
                if r:
                    rec["inliers"] = r["inliers"]
            out.append(rec)
        p.wait()
        n_play = sum(1 for o in out if o["battle"] == int(b["index"]) and o["state"] == "play")
        print(f"battle {b['index']}: localised {ok}/{n_play} play frames, {np.mean(times) * 1000:.0f} ms/frame", flush=True)
    json.dump({"session": session_name(video), "frames": out}, open(a.out, "w", encoding="utf-8"), indent=0)
    print(f"done in {time.time() - t_all:.0f}s -> {a.out}")


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    i = sub.add_parser("inspect")
    i.add_argument("--work", required=True)
    i.add_argument("--model", default="0")
    l = sub.add_parser("localize")
    l.add_argument("--work", required=True)
    l.add_argument("--model", default="0")
    l.add_argument("--session", nargs=3, required=True, metavar=("VIDEO", "BATTLES", "MAPSCAN"))
    l.add_argument("--battles", type=lambda s: [int(x) for x in s.split(",")], required=True)
    l.add_argument("--fps", type=float, default=1.0)
    l.add_argument("--min-inliers", type=int, default=40)
    l.add_argument("--matcher", choices=["lg", "nn", "points"], default="lg")
    l.add_argument("--db-subset", action="store_true", help="match only model keypoints that have a 3D point")
    l.add_argument("--db-every", type=int, default=1, help="use every n-th model image")
    l.add_argument("--point-desc", action="store_true", help="model keypoints carry their 3D point's mean descriptor")
    l.add_argument("--out", required=True)
    a = ap.parse_args()
    {"inspect": cmd_inspect, "localize": cmd_localize}[a.cmd](a)


if __name__ == "__main__":
    main()
