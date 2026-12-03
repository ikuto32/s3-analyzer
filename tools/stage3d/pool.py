"""Frame pool for the stage models: gameplay frames taken from 1080p60 copies of the archives and
scaled to 1280x720. The stream's 1080p60 is ~4.3 Mbps against ~1.8 Mbps for the 720p30 copies, so the
frames carry far less compression noise for the keypoints (the live input is a clean capture). For
stages with many battles only the keyframes are decoded (one every 5 s in these streams; also the
best-quality frames); for stages with few battles (`--dense-stages`) one frame per second is taken
from the reference frames, so their models still get enough views. Alive time only (deaths and
respawns out), map screens and blurred frames out.

  python tools/stage3d/pool.py extract --video V1080.mp4 --video720 V720.mp4 --battles BATTLES.json --mapscan MAPSCAN.json
  python tools/stage3d/pool.py stats

Frames go to data/position/pool/<stage>/<session>_b<NN>_<t>.jpg with one JSON line per frame in
data/position/pool/<stage>/pool.jsonl; `sfm.py extract --pool` builds a model from a selection.
"""
import argparse
import collections
import glob
import itertools
import json
import math
import pathlib
import subprocess
import sys

import cv2
import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from sfm import W, H, dead_intervals, map_times, session_name, static_mask  # noqa: E402

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
from scan_map_open import is_map_screen  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parents[2]
POOL = ROOT / "data" / "position" / "pool"


def white_level(video, n=16):
    """White level of a recording (luma of the brightest 0.1 % of frames spread over it; the 80th
    percentile of those), as the analyzer measures it (rust/src/media/levels.rs). Some streams came out
    dimmed (white 140-200 instead of ~250); their frames are brightened back."""
    try:
        dur = float(subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", str(video)],
                                   capture_output=True, text=True).stdout.strip())
    except ValueError:
        return None
    ws = []
    for i in range(n):
        t = dur * (0.05 + 0.9 * i / (n - 1))
        buf = subprocess.run(["ffmpeg", "-v", "error", "-nostdin", "-ss", f"{t:.1f}", "-i", str(video), "-frames:v", "1",
                              "-vf", f"scale={W}:{H}:flags=area", "-f", "rawvideo", "-pix_fmt", "bgr24", "-"], capture_output=True).stdout
        if len(buf) != W * H * 3:
            continue
        p = np.frombuffer(buf, np.uint8).reshape(H, W, 3)[::4, ::4].astype(np.uint32)
        lum = np.sort(((p[..., 2] * 77 + p[..., 1] * 150 + p[..., 0] * 29) >> 8).ravel())
        w = float(lum[len(lum) - int(np.ceil(len(lum) * 0.001))])
        if w >= 60:
            ws.append(w)
    if len(ws) < 3:
        return None
    ws.sort()
    return ws[round((len(ws) - 1) * 0.8)]


def gain_lut(white):
    """Brightness correction for a white level (identity for normal video)."""
    g = 1.0 if (white is None or white >= 238 or white < 60) else min(250.0 / white, 2.2)
    return g, np.clip(np.round(np.arange(256) * g), 0, 255).astype(np.uint8)


def source_fps(video):
    """Frame rate of a recording (0 when ffprobe cannot tell)."""
    r = subprocess.run(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries", "stream=r_frame_rate",
                        "-of", "csv=p=0", str(video)], capture_output=True, text=True).stdout.strip()
    try:
        a, b = (r.split("/") + ["1"])[:2]
        return float(a) / float(b) if float(b) else 0.0
    except ValueError:
        return 0.0


def slot_time(start, n, fps, src_fps):
    """Time of the source frame ffmpeg's fps filter hands over for slot n after seeking to `start`:
    the last frame before start + (n + 0.5) / fps (rust/src/media/ffmpeg.rs slot_time; +0.467 s at 1 fps
    on 30 fps video). Frames were taken as start + n / fps before 2026-11-09."""
    nominal = start + n / fps
    if not src_fps or not fps:
        return nominal
    k = math.ceil((start + (n + 0.5) / fps) * src_fps - 1e-6) - 1
    return max(k / src_fps, nominal - 0.5 / src_fps)


def stream_frames(cmd):
    """Decoded frames one at a time: a whole battle at one frame a second is ~1 GB of raw video,
    which must never be held at once (a MemoryError stopped the job on 2026-11-09)."""
    n = W * H * 3
    p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    try:
        while True:
            buf = p.stdout.read(n)
            if len(buf) < n:
                break
            yield np.frombuffer(buf, np.uint8).reshape(H, W, 3)
    finally:
        if p.poll() is None:
            p.kill()
        p.stdout.close()
        p.wait()


def keyframe_times(video):
    r = subprocess.run(["ffprobe", "-v", "error", "-skip_frame", "nokey", "-select_streams", "v:0", "-show_entries", "frame=pts_time",
                        "-of", "csv=p=0", str(video)], capture_output=True, text=True)
    out = []
    for line in r.stdout.splitlines():
        try:
            out.append(float(line.strip().split(",")[0]))
        except ValueError:
            pass
    return out


def thumbs(video, t0, seconds, fps=10, size=(160, 90)):
    """Grey thumbnails of a short clip (for the 720p/1080p time alignment)."""
    cmd = ["ffmpeg", "-v", "error", "-nostdin", "-ss", f"{t0:.3f}", "-i", str(video), "-t", f"{seconds:.3f}",
           "-vf", f"fps={fps},scale={size[0]}:{size[1]}:flags=area,format=gray", "-f", "rawvideo", "-"]
    buf = subprocess.run(cmd, capture_output=True).stdout
    n = len(buf) // (size[0] * size[1])
    return np.frombuffer(buf[:n * size[0] * size[1]], np.uint8).reshape(n, size[1], size[0]).astype(np.float32)


def time_offset(v1080, v720, t, span=8.0, fps=10):
    """Seconds to add to a 720p time to get the same moment in the 1080p copy (searched +-2 s)."""
    a = thumbs(v720, t, span, fps)
    b = thumbs(v1080, t - 2.0, span + 4.0, fps)
    if len(a) < span * fps * 0.8 or len(b) < len(a) + 4 * fps * 0.8:
        return None, 0.0
    a = (a - a.mean()) / (a.std() + 1e-6)
    best, best_k = -1.0, 0
    for k in range(0, len(b) - len(a) + 1):
        c = b[k:k + len(a)]
        c = (c - c.mean()) / (c.std() + 1e-6)
        s = float((a * c).mean())
        if s > best:
            best, best_k = s, k
    return best_k / fps - 2.0, best


def cmd_extract(a):
    battles = json.load(open(a.battles, encoding="utf-8"))
    battles = battles["battles"] if isinstance(battles, dict) else battles
    sess = session_name(a.video720)
    maps = map_times(a.mapscan)
    mask = static_mask()
    # align the copies on the middle of the first long battle
    offset = 0.0
    long = [b for b in battles if b.get("t_start") and b.get("t_end") and b["t_end"] - b["t_start"] > 120]
    if long and a.video720 and pathlib.Path(a.video720).resolve() != pathlib.Path(a.video).resolve():
        tm = (long[0]["t_start"] + long[0]["t_end"]) / 2
        off, score = time_offset(a.video, a.video720, tm)
        print(f"{sess}: 1080p offset {off if off is not None else '?'} s (match {score:.2f})", flush=True)
        if off is None or score < 0.6:
            sys.exit(f"{sess}: cannot align the 1080p copy with the 720p one (score {score:.2f})")
        offset = off if abs(off) > 0.05 else 0.0
    if a.every:
        # a 720p copy (keyframes only every ~5 s): sample frames every `every` seconds instead
        dur = float(subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", str(a.video)],
                                   capture_output=True, text=True).stdout.strip() or 0)
        keys = np.arange(0.0, dur, a.every)
        print(f"{sess}: every {a.every:.1f} s (720p copy)", flush=True)
    else:
        keys = np.array(keyframe_times(a.video))
        print(f"{sess}: {len(keys)} keyframes, median gap {np.median(np.diff(keys)) if len(keys) > 2 else 0:.2f} s", flush=True)
    gain, lut = gain_lut(white_level(a.video))
    fps_src = source_fps(a.video)
    if gain != 1.0:
        print(f"{sess}: dimmed video, brightness x{gain:.2f}", flush=True)
    stats = collections.Counter()
    usable = decoded = 0
    for b in battles:
        stage = b.get("stage")
        if not stage or not b.get("t_start") or not b.get("t_end"):
            continue
        t0, t1 = float(b["t_start"]) + 2.0, float(b["t_end"])
        dead = dead_intervals(b)
        # keyframes (1080p time) inside this battle's alive time (720p time = 1080p time - offset)
        ks = [k for k in keys if t0 <= k - offset <= t1]
        ks = [k for k in ks if not any(s <= k - offset <= e for s, e in dead)]
        if maps.size:
            ks = [k for k in ks if np.min(np.abs(maps - (k - offset))) >= 0.8]
        if not ks:
            continue
        usable += 1
        out_dir = POOL / stage
        out_dir.mkdir(parents=True, exist_ok=True)
        have = set()
        jl = out_dir / "pool.jsonl"
        if jl.exists():
            have = {json.loads(l)["name"] for l in jl.read_text(encoding="utf-8").splitlines() if l.strip()}
        dense = (stage in a.dense_stages) and not a.every
        if dense:
            # one frame per `dense_every` seconds of the battle, from the reference frames (I and P)
            step = a.dense_every
            ks = [t0 + offset + i * step for i in range(int((t1 - t0) / step) + 1)]
            ks = [k for k in ks if not any(s_ <= k - offset <= e_ for s_, e_ in dead)]
            if maps.size:
                ks = [k for k in ks if np.min(np.abs(maps - (k - offset))) >= 0.8]
            if not ks:
                continue
        # decode the battle's keyframes in one pass
        lo, hi = ks[0] - 0.5, ks[-1] + 0.5
        if a.every or dense:
            lo = ks[0]
            every = a.every or a.dense_every
            cmd = ["ffmpeg", "-v", "error", "-nostdin"] + (["-skip_frame", "noref"] if dense else []) + ["-ss", f"{lo:.3f}", "-i", str(a.video), "-t", f"{hi - lo:.3f}",
                   "-vf", f"fps={1.0 / every},scale={W}:{H}:flags=area", "-f", "rawvideo", "-pix_fmt", "bgr24", "-"]
        else:
            cmd = ["ffmpeg", "-v", "error", "-nostdin", "-skip_frame", "nokey", "-ss", f"{lo:.3f}", "-i", str(a.video), "-t", f"{hi - lo:.3f}",
                   "-fps_mode", "passthrough", "-vf", f"scale={W}:{H}:flags=area", "-f", "rawvideo", "-pix_fmt", "bgr24", "-"]
        # keyframes decoded in [lo, hi): the same ones the probe listed (or the sampled times), in order;
        # sampled frames as (nominal slot time, time of the frame the fps filter actually kept)
        step = a.every or a.dense_every
        if a.every or dense:
            inside = ((lo + i * step, slot_time(lo, i, 1.0 / step, fps_src)) for i in itertools.count())
        else:
            inside = iter([(k, k) for k in keys if lo <= k < hi])
        want = None if (a.every or dense) else set(round(k, 3) for k in ks)
        lines = []
        frames = stream_frames(cmd)
        for (k, ka), im in zip(inside, frames):
            decoded += 1
            if gain != 1.0:
                im = lut[im]
            if want is not None and round(k, 3) not in want:
                continue
            if want is None and (any(s_ <= ka - offset <= e_ for s_, e_ in dead) or (maps.size and np.min(np.abs(maps - (ka - offset))) < 0.8)):
                continue
            # the name keeps the nominal time (frames pooled before 2026-11-09 are found again by it)
            t, t_frame = k - offset, ka - offset
            g = cv2.cvtColor(im, cv2.COLOR_BGR2GRAY)
            sharp = float(cv2.Laplacian(cv2.resize(g, (640, 360)), cv2.CV_32F)[mask[::2, ::2] > 0].var())
            if sharp < a.min_sharpness:
                stats["blurred"] += 1
                continue
            name = f"{sess}_b{int(b['index']):02d}_{t:08.1f}.jpg"
            if name in have:
                continue
            # a map opened for a moment between two scans of the session (scan_map_open.py runs at
            # 2 fps) or the respawn map of a missed death: the frame itself shows it
            if is_map_screen(im):
                stats["map screen"] += 1
                continue
            cv2.imwrite(str(out_dir / name), im, [cv2.IMWRITE_JPEG_QUALITY, 92])
            lines.append(json.dumps({"name": name, "session": sess, "battle": int(b["index"]), "t": round(t_frame, 2), "rule": b.get("rule"),
                                     "sharpness": round(sharp, 1), "src": "720p" if a.every else ("1080p-1fps" if dense else "1080p-key")}, ensure_ascii=False))
            stats[stage] += 1
        frames.close()
        if lines:
            with open(jl, "a", encoding="utf-8") as fh:
                fh.write("\n".join(lines) + "\n")
    if usable and not decoded:
        sys.exit(f"{sess}: {usable} battles to sample but ffmpeg decoded no frame")
    if not usable:
        print(f"{sess}: no battle with alive time to sample", flush=True)
    print(f"{sess}: pooled {sum(v for k, v in stats.items() if k != 'blurred')} frames "
          f"({', '.join(f'{k} {v}' for k, v in stats.most_common())})", flush=True)
    json.dump({"session": sess, "offset": offset, "gain": round(gain, 3), "battles": usable, "frames": dict(stats)}, open(POOL / "done" / f"{sess}.json", "w"), indent=1)


def cmd_stats(a):
    rows = []
    for jl in sorted(glob.glob(str(POOL / "*" / "pool.jsonl"))):
        fs = [json.loads(l) for l in open(jl, encoding="utf-8") if l.strip()]
        rows.append((pathlib.Path(jl).parent.name, len(fs), len({(f["session"], f["battle"]) for f in fs})))
    for st, n, nb in sorted(rows, key=lambda r: -r[1]):
        print(f"{st:12s} {n:6d} frames  {nb:4d} battles")


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    e = sub.add_parser("extract")
    e.add_argument("--video", required=True, help="1080p60 copy")
    e.add_argument("--video720", required=True, help="the copy the battles were analysed on (session name, time alignment)")
    e.add_argument("--battles", required=True)
    e.add_argument("--mapscan", default="none")
    e.add_argument("--min-sharpness", type=float, default=15.0)
    e.add_argument("--every", type=float, default=0.0, help="sample every N seconds instead of the keyframes (720p copies)")
    e.add_argument("--dense-stages", default="", type=lambda x: set(v for v in x.split(",") if v), help="stages sampled every --dense-every s")
    e.add_argument("--dense-every", type=float, default=1.0)
    e.set_defaults(fn=cmd_extract)
    s = sub.add_parser("stats")
    s.set_defaults(fn=cmd_stats)
    a = ap.parse_args()
    (POOL / "done").mkdir(parents=True, exist_ok=True)
    a.fn(a)


if __name__ == "__main__":
    main()
