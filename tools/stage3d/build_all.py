"""Build position models for many stages: GPU steps (extract, features, match) one stage at a time,
CPU mapping for several stages in parallel, then register / calibrate / evaluate / export.

  python tools/stage3d/build_all.py --stages gonzui,takaashi,... [--max-frames 2500] [--map-workers 2]

Every step writes its output into data/position/work/<stage>/ and is skipped when that output is
there, so an interrupted run resumes. Progress: data/position/work/<stage>/build.log and the summary
printed at the end (also data/position/build_summary.json).
"""
import argparse
import concurrent.futures as cf
import glob
import json
import pathlib
import subprocess
import sys
import threading
import time
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from sfm import battle_of, session_name  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parents[2]
HERE = pathlib.Path(__file__).resolve().parent
PY = sys.executable
LOCK = threading.Lock()
# where the work files and the exported models go (--work-root / --models-root: build a new
# generation next to the models in use, compare, then switch)
WORK_ROOT = ROOT / "data" / "position" / "work"
MODELS_ROOT = ROOT / "data" / "position" / "models"
USE_POOL = False


def sessions():
    out = []
    for f in sorted(glob.glob(str(ROOT / "data" / "battles" / "*.json"))):
        name = pathlib.Path(f).name
        if not (name.startswith("full_2") or name.startswith("full_20") or name == "rs6_full_720p.json"):
            continue
        d = json.load(open(f, encoding="utf-8"))
        bs = d["battles"] if isinstance(d, dict) else d
        src = next((b.get("source") for b in bs if b.get("source")), None)
        if not src or not (ROOT / src).exists():
            continue
        date = session_name(src)
        scan = ROOT / "data" / "position" / f"mapscan_{date}.json"
        out.append({"video": str(ROOT / src), "battles_file": f, "scan": str(scan) if scan.exists() else "none", "battles": bs})
    return out


def log(stage, msg):
    line = f"{time.strftime('%H:%M:%S')} {stage}: {msg}"
    with LOCK:
        print(line, flush=True)


def run(stage, args):
    work = WORK_ROOT / stage
    work.mkdir(parents=True, exist_ok=True)
    with open(work / "build.log", "a", encoding="utf-8") as fh:
        fh.write(f"\n$ {' '.join(map(str, args))}\n")
        fh.flush()
        r = subprocess.run([PY, "-X", "utf8", *map(str, args)], stdout=fh, stderr=subprocess.STDOUT, cwd=ROOT,
                           env={**__import__("os").environ, "TORCH_HOME": "V:/packages/torch"})
    if r.returncode:
        raise RuntimeError(f"{args[1] if len(args) > 1 else args[0]} failed ({r.returncode}), see {work / 'build.log'}")


def stage_sessions(stage):
    return [s for s in sessions() if any(b.get("stage") == stage for b in s["battles"])]


def live_running():
    try:
        r = subprocess.run(["powershell", "-NoProfile", "-Command",
                            "Get-CimInstance Win32_Process | Where-Object { $_.Name -like 's3*.exe' -and $_.CommandLine -match ' live' } | Measure-Object | Select-Object -ExpandProperty Count"],
                           capture_output=True, text=True, timeout=60)
        return int((r.stdout or "0").strip() or 0) > 0
    except Exception:  # noqa: BLE001
        return False


def yield_to_live(stage):
    """GPU steps wait while the user runs `s3 live`."""
    if live_running():
        log(stage, "paused while s3 live is running")
        while live_running():
            time.sleep(60)
        log(stage, "resumed")


def prep(stage, max_frames):
    yield_to_live(stage)
    work = WORK_ROOT / stage
    ss = stage_sessions(stage)
    play = sum(max(0.0, b["t_end"] - b["t_start"] - 2) for s in ss for b in s["battles"] if b.get("stage") == stage and b.get("t_start") and b.get("t_end"))
    fps = min(1.0, max(0.4, 0.8 * max_frames / max(play, 1.0)))
    nb = sum(1 for s in ss for b in s["battles"] if b.get("stage") == stage)
    if not (work / "frames.json").exists():
        if USE_POOL:
            log(stage, f"{max_frames} frames from the pool ({nb} battles)")
            run(stage, [HERE / "sfm.py", "pool", "--stage", stage, "--work", work, "--max-frames", max_frames])
        else:
            log(stage, f"extract {nb} battles at {fps:.2f} fps")
            args = [HERE / "sfm.py", "extract", "--stage", stage, "--fps", f"{fps:.3f}", "--work", work]
            for s in ss:
                args += ["--session", s["video"], s["battles_file"], s["scan"]]
            run(stage, args)
    if not (work / "vlad.npz").exists():
        log(stage, "features")
        run(stage, [HERE / "sfm.py", "features", "--work", work])
    if not (work / "match_done").exists():
        log(stage, "match")
        run(stage, [HERE / "sfm.py", "match", "--work", work])
        (work / "match_done").write_text("ok")
    return nb


def calibrate_export(stage, nb, rule):
    work = WORK_ROOT / stage
    acc = work / "accuracy.json"
    args = [HERE / "calibrate.py", "--work", work, "--stage", stage, "--rule", rule]
    for s in stage_sessions(stage):
        args += ["--battles", s["battles_file"]]
    run(stage, args)
    args = [HERE / "export_model.py", "--work", work, "--stage", stage, "--battles", str(nb), "--out", MODELS_ROOT]
    if acc.exists():
        args += ["--accuracy", acc]
    run(stage, args)
    log(stage, "exported")


def main_rule(stage):
    rules = {}
    for s in stage_sessions(stage):
        for b in s["battles"]:
            if b.get("stage") == stage and b.get("rule"):
                rules[b["rule"]] = rules.get(b["rule"], 0) + 1
    return max(rules, key=rules.get) if rules else "nawabari"


def finish(stage, nb):
    work = WORK_ROOT / stage
    if not (work / "colmap" / "sparse" / "0" / "images.bin").exists():
        log(stage, "map (incremental)")
        run(stage, [HERE / "sfm.py", "map", "--work", work, "--mapper", "incremental", "--threads", "12"])
    # map screens are no gameplay views: out of the model before it is registered (clean_model.py)
    if not (work / "cleaned.json").exists():
        log(stage, "remove map-screen images")
        run(stage, [HERE / "clean_model.py", "--work", work])
    ss = stage_sessions(stage)
    rule = main_rule(stage)
    log(stage, f"register on the {rule} drawing")
    args = [HERE / "register.py", "--work", work, "--stage", stage, "--rule", rule]
    for s in ss:
        args += ["--battles", s["battles_file"]]
    run(stage, args)
    try:
        run(stage, [HERE / "mapscreen.py", "--stage", stage])
    except RuntimeError as e:
        log(stage, f"map screen calibration skipped: {e}")
    # localise the countdown of every battle (own spawn) and the moment before every ground-truth
    # map view, then refine scale / angle / offset / camera distance from structure + spawn + ground truth
    run(stage, [HERE / "probe.py", "--work", work, "--stage", stage])
    calibrate_export(stage, nb, rule)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--stages", required=True)
    ap.add_argument("--max-frames", type=int, default=2500)
    ap.add_argument("--map-workers", type=int, default=2)
    ap.add_argument("--refinish", action="store_true", help="only register / calibrate / export (models already mapped)")
    ap.add_argument("--recalibrate", action="store_true", help="only calibrate / export (probes already taken)")
    ap.add_argument("--work-root", help="work folder (default data/position/work)")
    ap.add_argument("--models-root", help="export folder (default data/position/models)")
    ap.add_argument("--pool", action="store_true", help="model images from the 1080p frame pool (tools/stage3d/pool.py)")
    a = ap.parse_args()
    global WORK_ROOT, MODELS_ROOT, USE_POOL
    if a.work_root:
        WORK_ROOT = pathlib.Path(a.work_root).resolve()
    if a.models_root:
        MODELS_ROOT = pathlib.Path(a.models_root).resolve()
    USE_POOL = a.pool
    stages = [s for s in a.stages.split(",") if s]
    if a.recalibrate:
        for st in stages:
            nb = sum(1 for s in stage_sessions(st) for b in s["battles"] if b.get("stage") == st)
            calibrate_export(st, nb, main_rule(st))
        return
    if a.refinish:
        summary = {}
        for st in stages:
            nb = sum(1 for s in stage_sessions(st) for b in s["battles"] if b.get("stage") == st)
            try:
                finish(st, nb)
                summary[st] = "ok"
            except Exception as e:  # noqa: BLE001
                log(st, f"FAILED: {e}")
                summary[st] = f"failed: {e}"
        print(json.dumps(summary, indent=1))
        return
    summary = {}
    with cf.ThreadPoolExecutor(max_workers=a.map_workers) as pool:
        futs = {}
        for st in stages:
            try:
                nb = prep(st, a.max_frames)
            except Exception as e:  # noqa: BLE001
                log(st, f"FAILED in preparation: {e}")
                summary[st] = f"failed: {e}"
                continue
            futs[pool.submit(finish, st, nb)] = st
        for f in cf.as_completed(futs):
            st = futs[f]
            try:
                f.result()
                summary[st] = "ok"
            except Exception as e:  # noqa: BLE001
                log(st, f"FAILED: {e}")
                summary[st] = f"failed: {e}"
    json.dump(summary, open(ROOT / "data" / "position" / "build_summary.json", "w"), indent=1)
    print(json.dumps(summary, indent=1))


if __name__ == "__main__":
    main()
