"""Per-stage 3D models from gameplay recordings (structure from motion), for camera-based positions.

Run with the reconstruction environment (.venv-sfm, Python 3.12 + torch CUDA + pycolmap + kornia):

  extract  --stage KEY --session VIDEO BATTLES.json MAPSCAN.json [--session ...] --work DIR [--fps 2]
  features --work DIR          ALIKED keypoints/descriptors (HUD, own character and ink masked) + VLAD
  match    --work DIR          sequential + retrieval pairs, LightGlue matches
  map      --work DIR          COLMAP database, geometric verification, incremental mapping

BATTLES.json is `s3 analyze` output for VIDEO (battle intervals, deaths/respawns, stage, rule);
MAPSCAN.json is tools/scan_map_open.py output (map screens are not gameplay views).
"""
import argparse
import json
import os
import pathlib
import subprocess
import sys
import time

import cv2
import numpy as np
import re

W, H = 1280, 720

# Screen regions that never show the stage (1280x720): HUD, own character, overlays.
MASK_BOXES = [
    (215, 0, 965, 188),     # team icons, timer, tower/zone progress, counts, penalties, lead label
    (1090, 0, 1270, 145),   # special gauge
    (20, 585, 115, 710),    # signal hints (カモン/ナイス)
    (1155, 655, 1280, 720),  # recording date/time overlay
    (455, 605, 825, 705),   # kill / splat messages
    (520, 290, 790, 610),   # own character, crosshair, ink tank
    (1120, 580, 1280, 655),  # さんぽ (survey walks): camera and pause button hints
]


def static_mask(w=W, h=H):
    m = np.full((h, w), 255, np.uint8)
    sx, sy = w / W, h / H
    for x0, y0, x1, y1 in MASK_BOXES:
        m[int(y0 * sy):int(y1 * sy), int(x0 * sx):int(x1 * sx)] = 0
    return m


# ----------------------------------------------------------------------------------------- extract
def dead_intervals(battle):
    ev = battle.get("events", [])
    deaths = [e["t"] for e in ev if e.get("kind") == "death"]
    resp = [e["t"] for e in ev if e.get("kind") == "respawn"]
    out = []
    for t in deaths:
        r = min([q for q in resp if q > t] or [t + 12.0])
        out.append((t - 1.0, r + 1.5))
    return out


def map_times(mapscan):
    if not mapscan or mapscan == "none" or not pathlib.Path(mapscan).exists():
        return np.zeros(0)
    d = json.load(open(mapscan, encoding="utf-8"))
    return np.array(sorted(h["t"] for h in d.get("hits", []) if h.get("close", 0) >= 0.8), float)


def session_name(video):
    """Session key of a recording: its date, plus the YouTube id for archive copies named
    '<title> [<id>].mp4' (several archives can share a date)."""
    stem = pathlib.Path(str(video)).stem
    base = stem.split(" ")[0].replace("-", "_")[:24]
    m = re.search(r"\[([A-Za-z0-9_-]{11})\]$", stem)
    return f"{base}_{m.group(1)}" if m else base


def battle_of(name):
    """(session, battle index) of an image or view name '<session>_b<NN>_<t>'."""
    sess, rest = name.rsplit("_b", 1)
    return sess, int(rest.split("_")[0])


def cmd_extract(a):
    work = pathlib.Path(a.work)
    img_dir = work / "images"
    img_dir.mkdir(parents=True, exist_ok=True)
    frames_path = work / "frames.json"
    frames = json.load(open(frames_path, encoding="utf-8")) if frames_path.exists() else []
    have = {f["name"] for f in frames}
    mask = static_mask()
    for video, battles_path, mapscan in a.session:
        sess = session_name(video)
        battles = json.load(open(battles_path, encoding="utf-8"))
        battles = battles["battles"] if isinstance(battles, dict) else battles
        maps = map_times(mapscan)
        for b in battles:
            if b.get("stage") != a.stage or not b.get("t_start") or not b.get("t_end"):
                continue
            if a.rule and b.get("rule") != a.rule:
                continue
            if a.battles and int(b["index"]) not in a.battles:
                continue
            t0, t1 = float(b["t_start"]) + 2.0, float(b["t_end"])
            dead = dead_intervals(b)
            cmd = ["ffmpeg", "-v", "error", "-nostdin", "-ss", f"{t0:.3f}", "-i", video, "-t", f"{t1 - t0:.3f}",
                   "-vf", f"fps={a.fps},scale={W}:{H}", "-f", "rawvideo", "-pix_fmt", "bgr24", "-"]
            p = subprocess.Popen(cmd, stdout=subprocess.PIPE)
            n = W * H * 3
            i = kept = 0
            while True:
                buf = p.stdout.read(n)
                if len(buf) < n:
                    break
                t = t0 + i / a.fps
                i += 1
                if any(s <= t <= e for s, e in dead):
                    continue
                if maps.size and np.min(np.abs(maps - t)) < 0.8:
                    continue
                im = np.frombuffer(buf, np.uint8).reshape(H, W, 3)
                g = cv2.cvtColor(im, cv2.COLOR_BGR2GRAY)
                sharp = float(cv2.Laplacian(cv2.resize(g, (640, 360)), cv2.CV_32F)[mask[::2, ::2] > 0].var())
                if sharp < a.min_sharpness:
                    continue
                name = f"{sess}_b{int(b['index']):02d}_{t:08.1f}.jpg"
                if name not in have:
                    cv2.imwrite(str(img_dir / name), im, [cv2.IMWRITE_JPEG_QUALITY, 93])
                    frames.append({"name": name, "session": sess, "battle": int(b["index"]), "t": round(t, 2),
                                   "rule": b.get("rule"), "sharpness": round(sharp, 1)})
                    have.add(name)
                kept += 1
            p.wait()
            print(f"{sess} battle {b['index']} ({b.get('rule')}): {kept} of {i} frames kept", flush=True)
    frames.sort(key=lambda f: (f["session"], f["battle"], f["t"]))
    json.dump(frames, open(frames_path, "w", encoding="utf-8"), ensure_ascii=False, indent=0)
    print(f"{len(frames)} frames in {work}")


def map_screen_names(pool, rows):
    """Pooled frames that show a map screen (scan_map_open.is_map_screen), cached in
    <pool>/mapscreen.json {name: [close, start]}."""
    sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
    from scan_map_open import map_scores, MAP_MIN
    cache_path = pool / "mapscreen.json"
    cache = json.load(open(cache_path, encoding="utf-8")) if cache_path.exists() else {}
    todo = [r["name"] for r in rows if r["name"] not in cache]
    for n in todo:
        im = cv2.imread(str(pool / n), cv2.IMREAD_GRAYSCALE)
        cache[n] = [round(float(v), 3) for v in map_scores(im)] if im is not None else [0.0, 0.0]
    if todo:
        json.dump(cache, open(cache_path, "w", encoding="utf-8"))
        print(f"map screens checked: {len(todo)} pooled frames", flush=True)
    return {n for n, (c, s) in cache.items() if c >= MAP_MIN or s >= MAP_MIN}


def cmd_pool(a):
    """Model images from the frame pool (tools/stage3d/pool.py): an even share per battle, evenly
    spread in time inside each battle, so many battles (more of the stage, more paths) count more
    than many frames of a few battles."""
    import collections
    import os

    work = pathlib.Path(a.work)
    img_dir = work / "images"
    img_dir.mkdir(parents=True, exist_ok=True)
    pool = pathlib.Path(a.pool) / a.stage
    rows = [json.loads(l) for l in open(pool / "pool.jsonl", encoding="utf-8") if l.strip()]
    if a.rule:
        rows = [r for r in rows if r.get("rule") == a.rule]
    # map screens pooled before pool.py checked every frame (2026-11-10): scored once, cached
    rows = [r for r in rows if r["name"] not in map_screen_names(pool, rows)]
    by_battle = collections.defaultdict(list)
    for r in rows:
        by_battle[(r["session"], r["battle"])].append(r)
    for v in by_battle.values():
        v.sort(key=lambda r: r["t"])
    # water-filling: every battle gets the same quota unless it has fewer frames
    quota = {k: 0 for k in by_battle}
    left = a.max_frames
    open_ = set(by_battle)
    while left > 0 and open_:
        share = max(1, left // len(open_))
        for k in sorted(open_):
            take = min(share, len(by_battle[k]) - quota[k], left)
            quota[k] += take
            left -= take
            if quota[k] >= len(by_battle[k]):
                open_.discard(k)
            if left <= 0:
                break
    frames = []
    for k, v in sorted(by_battle.items()):
        q = quota[k]
        if q <= 0:
            continue
        idx = np.unique(np.round(np.linspace(0, len(v) - 1, q)).astype(int))
        for i in idx:
            r = v[i]
            dst = img_dir / r["name"]
            if not dst.exists():
                try:
                    os.link(pool / r["name"], dst)
                except OSError:
                    import shutil
                    shutil.copyfile(pool / r["name"], dst)
            frames.append({k2: r[k2] for k2 in ("name", "session", "battle", "t", "rule", "sharpness")})
    frames.sort(key=lambda f: (f["session"], f["battle"], f["t"]))
    json.dump(frames, open(work / "frames.json", "w", encoding="utf-8"), ensure_ascii=False, indent=0)
    print(f"{len(frames)} frames from {len(by_battle)} battles ({len(rows)} in the pool) -> {work}")


# ---------------------------------------------------------------------------------------- features
def ink_mask_at(img_bgr, kp):
    """True where a keypoint sits on vivid ink (team colours are saturated and bright)."""
    hsv = cv2.cvtColor(cv2.blur(img_bgr, (5, 5)), cv2.COLOR_BGR2HSV)
    x = np.clip(kp[:, 0].round().astype(int), 0, img_bgr.shape[1] - 1)
    y = np.clip(kp[:, 1].round().astype(int), 0, img_bgr.shape[0] - 1)
    s, v = hsv[y, x, 1], hsv[y, x, 2]
    return (s > 150) & (v > 110)


def cmd_features(a):
    import h5py
    import torch
    import kornia.feature as KF

    work = pathlib.Path(a.work)
    frames = json.load(open(work / "frames.json", encoding="utf-8"))
    dev = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    ext = KF.ALIKED.from_pretrained("aliked-n16", max_num_keypoints=a.max_kp, detection_threshold=0.15, device=dev).eval()
    mask = static_mask()
    out = h5py.File(work / "feats.h5", "a")
    t_start = time.time()
    todo = [f for f in frames if f["name"] not in out]
    for k, f in enumerate(todo):
        im = cv2.imread(str(work / "images" / f["name"]))
        x = torch.from_numpy(cv2.cvtColor(im, cv2.COLOR_BGR2RGB)).permute(2, 0, 1).float().div(255)[None].to(dev)
        with torch.inference_mode():
            r = ext(x)[0]
        kp = r.keypoints.float().cpu().numpy()
        desc = r.descriptors.float().cpu().numpy()
        sc = r.keypoint_scores.float().cpu().numpy() if r.keypoint_scores is not None else np.ones(len(kp), np.float32)
        xi = np.clip(kp[:, 0].astype(int), 0, W - 1)
        yi = np.clip(kp[:, 1].astype(int), 0, H - 1)
        keep = mask[yi, xi] > 0
        if not a.keep_ink:
            keep &= ~ink_mask_at(im, kp)
        g = out.create_group(f["name"])
        g["kp"] = kp[keep].astype(np.float32)
        g["desc"] = desc[keep].astype(np.float16)
        g["score"] = sc[keep].astype(np.float16)
        if k % 200 == 0:
            print(f"features {k}/{len(todo)} kp={int(keep.sum())} {time.time() - t_start:.0f}s", flush=True)
    out.close()
    build_vlad(work, frames, dev)


def build_vlad(work, frames, dev, k=64):
    import h5py
    import torch

    f = h5py.File(work / "feats.h5", "r")
    rng = np.random.default_rng(0)
    sample = []
    for fr in frames[:: max(1, len(frames) // 600)]:
        d = f[fr["name"]]["desc"][()]
        if len(d):
            sample.append(d[rng.choice(len(d), min(300, len(d)), replace=False)])
    xs = torch.from_numpy(np.concatenate(sample).astype(np.float32)).to(dev)
    xs = torch.nn.functional.normalize(xs, dim=1)
    cent = xs[torch.randperm(len(xs), device=dev)[:k]].clone()
    for _ in range(25):
        assign = (xs @ cent.T).argmax(1)
        for j in range(k):
            sel = xs[assign == j]
            if len(sel):
                cent[j] = torch.nn.functional.normalize(sel.mean(0), dim=0)
    names, vecs = [], []
    for fr in frames:
        d = torch.from_numpy(f[fr["name"]]["desc"][()].astype(np.float32)).to(dev)
        v = torch.zeros(k, d.shape[1] if len(d) else 128, device=dev)
        if len(d):
            d = torch.nn.functional.normalize(d, dim=1)
            assign = (d @ cent.T).argmax(1)
            v.index_add_(0, assign, d - cent[assign])
        v = torch.nn.functional.normalize(v, dim=1).flatten()
        v = torch.sign(v) * v.abs().sqrt()
        vecs.append(torch.nn.functional.normalize(v, dim=0).cpu().numpy().astype(np.float16))
        names.append(fr["name"])
    f.close()
    np.savez(work / "vlad.npz", names=np.array(names), vlad=np.stack(vecs), centroids=cent.cpu().numpy())
    print(f"vlad: {len(names)} images, {k} clusters")


# ------------------------------------------------------------------------------------------- match
def make_pairs(frames, vlad_names, vlad, seq=(1, 2, 3, 4, 6, 9, 13), topk=20):
    idx = {n: i for i, n in enumerate(vlad_names)}
    pairs = set()
    by_battle = {}
    for f in frames:
        by_battle.setdefault((f["session"], f["battle"]), []).append(f["name"])
    for names in by_battle.values():
        for i, n in enumerate(names):
            for s in seq:
                if i + s < len(names):
                    pairs.add(tuple(sorted((n, names[i + s]))))
    v = vlad.astype(np.float32)
    sim = v @ v.T
    battle_of = {f["name"]: (f["session"], f["battle"], f["t"]) for f in frames}
    for i, n in enumerate(vlad_names):
        order = np.argsort(-sim[i])
        got = 0
        for j in order:
            if j == i:
                continue
            m = vlad_names[j]
            bi, bj = battle_of[n], battle_of[m]
            if bi[:2] == bj[:2] and abs(bi[2] - bj[2]) < 8:
                continue
            pairs.add(tuple(sorted((n, m))))
            got += 1
            if got >= topk:
                break
    return sorted(pairs)


def cmd_match(a):
    import h5py
    import torch
    import kornia.feature as KF

    work = pathlib.Path(a.work)
    frames = json.load(open(work / "frames.json", encoding="utf-8"))
    z = np.load(work / "vlad.npz")
    pairs = make_pairs(frames, list(z["names"]), z["vlad"], topk=a.topk)
    (work / "pairs.txt").write_text("\n".join(f"{p} {q}" for p, q in pairs), encoding="utf-8")
    print(f"{len(pairs)} pairs")
    dev = torch.device("cuda")
    lg = KF.LightGlue("aliked", filter_threshold=0.1).eval().to(dev)
    feats = h5py.File(work / "feats.h5", "r")
    mpath = work / "matches.h5"
    try:
        out = h5py.File(mpath, "a")
    except OSError:
        # a run killed while writing can leave the file unreadable: start it again
        mpath.rename(mpath.with_suffix(".broken.h5"))
        out = h5py.File(mpath, "a")
    done = set()
    out.visititems(lambda name, obj: done.add(name) if isinstance(obj, h5py.Dataset) else None)
    todo = [(p, q) for p, q in pairs if f"{p}/{q}" not in done]
    print(f"{len(done)} pairs already matched, {len(todo)} to go", flush=True)
    cache = {}

    def get(n):
        if n not in cache:
            if len(cache) > 800:
                cache.clear()
            g = feats[n]
            cache[n] = (torch.from_numpy(g["kp"][()]).to(dev), torch.from_numpy(g["desc"][()].astype(np.float32)).to(dev))
        return cache[n]

    size = torch.tensor([[W, H]], device=dev)
    t0 = time.time()
    buf = []

    def flush():
        for key, m in buf:
            out.create_dataset(key, data=m)
        out.flush()
        buf.clear()

    for k, (p, q) in enumerate(todo):
        kp0, d0 = get(p)
        kp1, d1 = get(q)
        if len(kp0) < 8 or len(kp1) < 8:
            m = np.zeros((0, 2), np.uint32)
        else:
            with torch.inference_mode(), torch.autocast("cuda", dtype=torch.float16):
                r = lg({"image0": {"keypoints": kp0[None], "descriptors": d0[None], "image_size": size},
                        "image1": {"keypoints": kp1[None], "descriptors": d1[None], "image_size": size}})
            m = r["matches"][0].cpu().numpy().astype(np.uint32)
        buf.append((f"{p}/{q}", m))
        if len(buf) >= 1000:
            flush()
        if k % 2000 == 0:
            print(f"match {k}/{len(todo)} {time.time() - t0:.0f}s", flush=True)
    flush()
    out.close()
    feats.close()


# --------------------------------------------------------------------------------------------- map
def _pid_alive(pid):
    """True while process pid runs (Windows: OpenProcess + exit code)."""
    if os.name == "nt":
        import ctypes
        k = ctypes.windll.kernel32
        h = k.OpenProcess(0x1000, False, int(pid))  # PROCESS_QUERY_LIMITED_INFORMATION
        if not h:
            return False
        code = ctypes.c_ulong()
        ok = k.GetExitCodeProcess(h, ctypes.byref(code))
        k.CloseHandle(h)
        return bool(ok) and code.value == 259  # STILL_ACTIVE
    try:
        os.kill(int(pid), 0)
        return True
    except OSError:
        return False


def _lock(path):
    """Exclusive lock file holding our PID: waits while a live process holds it, takes over a stale
    one. Returns True when it had to wait for another process."""
    path = pathlib.Path(path)
    waited = False
    while True:
        try:
            fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
            os.write(fd, str(os.getpid()).encode())
            os.close(fd)
            return waited
        except FileExistsError:
            try:
                txt = path.read_text().strip()
                age = time.time() - path.stat().st_mtime
            except OSError:
                continue
            if not txt and age < 10:  # just created, PID not written yet
                time.sleep(1)
                continue
            if txt.isdigit() and _pid_alive(int(txt)):
                if not waited:
                    print(f"process {txt} is mapping {path.parent.parent.name}; waiting for it", flush=True)
                waited = True
                time.sleep(20)
                continue
            path.unlink(missing_ok=True)


def cmd_map(a):
    # one mapper per work directory: a second one (another build run) waits and then uses its model
    cdir = pathlib.Path(a.work) / "colmap"
    cdir.mkdir(parents=True, exist_ok=True)
    lock = cdir / "map.lock"
    waited = _lock(lock)
    try:
        if waited and (cdir / "sparse" / "0" / "images.bin").exists():
            print("mapped meanwhile by the process that held the lock: nothing to do", flush=True)
            return
        _map(a)
    finally:
        lock.unlink(missing_ok=True)


def _map(a):
    import h5py
    import pycolmap

    work = pathlib.Path(a.work)
    frames = json.load(open(work / "frames.json", encoding="utf-8"))
    names = [f["name"] for f in frames]
    cdir = work / "colmap"
    cdir.mkdir(exist_ok=True)
    db_path = cdir / "database.db"
    if db_path.exists():
        db_path.unlink()
    opts = pycolmap.ImageReaderOptions()
    opts.camera_model = "SIMPLE_PINHOLE"
    opts.camera_params = f"{a.focal},{W / 2},{H / 2}"
    pycolmap.Database.open(db_path).close()  # creates the empty database
    pycolmap.import_images(db_path, work / "images", pycolmap.CameraMode.SINGLE, image_names=names, options=opts)
    db = pycolmap.Database.open(db_path)
    ids = {im.name: im.image_id for im in db.read_all_images()}
    feats = h5py.File(work / "feats.h5", "r")
    for n in names:
        db.write_keypoints(ids[n], feats[n]["kp"][()].astype(np.float32) + 0.5)
    feats.close()
    matches = h5py.File(work / "matches.h5", "r")
    pairs = [l.split() for l in (work / "pairs.txt").read_text(encoding="utf-8").splitlines() if l.strip()]
    for p, q in pairs:
        m = matches[f"{p}/{q}"][()]
        if len(m):
            db.write_matches(ids[p], ids[q], m)
    matches.close()
    db.close()
    tvo = pycolmap.TwoViewGeometryOptions()
    tvo.min_num_inliers = 20
    tvo.filter_stationary_matches = True
    tvo.ransac.max_error = 3.0
    t0 = time.time()
    pycolmap.verify_matches(db_path, work / "pairs.txt", tvo)
    print(f"verified in {time.time() - t0:.0f}s", flush=True)
    out = cdir / "sparse"
    if out.exists() and any(out.iterdir()):
        k = 1
        while (cdir / f"sparse_old{k}").exists():
            k += 1
        out.rename(cdir / f"sparse_old{k}")
    out.mkdir(exist_ok=True)
    t0 = time.time()
    if a.mapper == "global":
        go = pycolmap.GlobalPipelineOptions()
        go.min_model_size = 30
        go.num_threads = a.threads
        recs = pycolmap.global_mapping(db_path, work / "images", out, go)
    else:
        mo = pycolmap.IncrementalPipelineOptions()
        mo.ba_refine_focal_length = True
        mo.ba_refine_principal_point = False
        mo.ba_refine_extra_params = False
        mo.min_model_size = 30
        mo.num_threads = a.threads
        # fewer, shorter global bundle adjustments: the model is refined at the end anyway
        mo.ba_global_frames_ratio = a.ba_ratio
        mo.ba_global_points_ratio = a.ba_ratio
        mo.ba_global_max_num_iterations = 30
        recs = pycolmap.incremental_mapping(db_path, work / "images", out, mo)
    print(f"mapping {time.time() - t0:.0f}s")
    recs = largest_first(out, recs)
    for i, r in recs.items():
        print(f"model {i}: {r.num_reg_images()} images, {r.num_points3D()} points, cam {r.cameras[1].params if 1 in r.cameras else ''}")
        print(r.summary())


def largest_first(out, recs):
    """Renumber the reconstructions in `out` (and `recs`) so that model 0 is the largest. COLMAP keeps
    its first reconstruction whatever its size: when the first initial pair does not grow, a fragment
    of a few images becomes model 0 and the real model model 1 (ohyo, 2026-11-10: 10 images and 4357).
    Every later step (register, probe, calibrate, export, localisation) reads model 0."""
    order = sorted(recs, key=lambda i: recs[i].num_reg_images(), reverse=True)
    if order == sorted(recs) or not all((out / str(i)).exists() for i in recs):
        return recs
    for i in recs:
        (out / str(i)).rename(out / f"_renumber{i}")
    for rank, i in enumerate(order):
        (out / f"_renumber{i}").rename(out / str(rank))
    print("models renumbered largest first: " + ", ".join(f"{i} -> {rank}" for rank, i in enumerate(order)))
    return {rank: recs[i] for rank, i in enumerate(order)}


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    e = sub.add_parser("extract")
    e.add_argument("--stage", required=True)
    e.add_argument("--rule")
    e.add_argument("--session", nargs=3, action="append", required=True, metavar=("VIDEO", "BATTLES", "MAPSCAN"))
    e.add_argument("--work", required=True)
    e.add_argument("--fps", type=float, default=2.0)
    e.add_argument("--min-sharpness", type=float, default=15.0)
    e.add_argument("--battles", type=lambda s: [int(x) for x in s.split(",")], help="only these battle indices")
    q = sub.add_parser("pool")
    q.add_argument("--stage", required=True)
    q.add_argument("--rule")
    q.add_argument("--work", required=True)
    q.add_argument("--pool", default=str(pathlib.Path(__file__).resolve().parents[2] / "data" / "position" / "pool"))
    q.add_argument("--max-frames", type=int, default=6000)
    q.set_defaults(fn=cmd_pool)
    f = sub.add_parser("features")
    f.add_argument("--work", required=True)
    f.add_argument("--max-kp", type=int, default=2048)
    f.add_argument("--keep-ink", action="store_true")
    m = sub.add_parser("match")
    m.add_argument("--work", required=True)
    m.add_argument("--topk", type=int, default=20)
    p = sub.add_parser("map")
    p.add_argument("--work", required=True)
    p.add_argument("--focal", type=float, default=984.0)
    p.add_argument("--threads", type=int, default=16)
    p.add_argument("--mapper", choices=["incremental", "global"], default="incremental")
    p.add_argument("--ba-ratio", type=float, default=1.3, help="model growth between global bundle adjustments")
    a = ap.parse_args()
    {"extract": cmd_extract, "pool": cmd_pool, "features": cmd_features, "match": cmd_match, "map": cmd_map}[a.cmd](a)


if __name__ == "__main__":
    main()
