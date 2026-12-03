"""Labelled gear crops from the player's own stat.ink export.

Three battle screens show gear (rust/src/readers/gear.rs reads them):

  map    the in-battle map (X button): every player's weapon, sub, special and the three main
         abilities; the player's own name tag at the bottom left, the allies' tags at the d-pad
         places (up, left, right), the opponents in the panel at the top right
  death  the screen after being splatted: the splatter's whole gear (main and sub abilities of the
         three pieces) at the bottom left, until the map is opened or the player respawns
  post   the panel after the battle (money, catalog level, rank, gear): the player's own gear

The player's stat.ink battles (data/statink/mine.json, made by `s3 stats import`) list all eight
players with their weapon and gear piece by piece. Each session's analysed battles
(data/battles/full_*.json) are lined up with them (one clock offset per session, voted from battles
of the same rule and stage, as in tools/scoreboard_gt.py), then frames are cut out of the recording:

  map    the map-open moments found by tools/scan_map_open.py (data/position/mapscan_<session>.json),
         in the middle of an open map, a few seconds apart, up to --per-battle per battle
  death  3, 4 and 5 s after each splat of the player, while the map is not open
  post   the gear panel searched for at 4 frames/s from the result to a minute later

  data/icons/gear_gt/index.jsonl          one line per image: kind, session, battle, time, file,
                                          the players (me / allies / enemies: weapon, sub, special,
                                          gear [[main, sub, sub, sub] x 3])
  data/icons/gear_gt/map/<session>/*.png  8 strips of STRIP_W x STRIP_H (own, up, left, right,
                                          enemies 1-4), each centred on the row's first ability
  data/icons/gear_gt/death/<session>/*.png   frame region DEATH_BOX
  data/icons/gear_gt/post/<session>/*.png    frame region POST_BOX

The map's allies and enemies are not in stat.ink's order: which row is which player is decided by
`s3 gear train` from the icons (each team's rows against its four players, over all of a battle's
frames). Coordinates are 1280x720.

  python tools/gear_gt.py [--sessions KEY,KEY] [--per-battle 6] [--jobs 6] [--check]
"""
import argparse
import concurrent.futures as cf
import datetime
import json
import os
import pathlib
import subprocess
import sys

import numpy as np

ROOT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import archives  # noqa: E402
from scoreboard_gt import session_offset  # noqa: E402

OUT = ROOT / "data" / "icons" / "gear_gt"
STATINK = ROOT / "data" / "statink"
W, H = 1280, 720

# the first ability disc's centre of each map row (rust/src/readers/gear.rs MAP_ROWS)
MAP_ROWS = [(212, 676), (710, 75), (260, 375), (1158, 375), (1152, 55), (1152, 99), (1152, 142), (1152, 186)]
# a strip around each row: from the weapon icon to past the third ability
STRIP_L, STRIP_R, STRIP_H = 132, 84, 40
DEATH_BOX = (300, 430, 480, 620)
POST_BOX = (655, 480, 1215, 545)


# non-reference frames are not decoded (the screens read here stay up for a second or more, so the
# frame shown may be one frame later): about half the decoding work after each seek
SKIP = ["-skip_frame", "noref"]


def ffmpeg_frame(video, t):
    cmd = ["ffmpeg", "-v", "error", "-nostdin", *SKIP, "-ss", f"{max(0.0, t):.3f}", "-i", str(video), "-frames:v", "1",
           "-vf", f"scale={W}:{H}", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]
    raw = subprocess.run(cmd, capture_output=True).stdout
    if len(raw) != W * H * 3:
        return None
    return np.frombuffer(raw, dtype=np.uint8).reshape(H, W, 3)


def ffmpeg_frames(video, t0, t1, fps):
    """Frames of [t0, t1) at `fps` (the frame for slot n is the last one before t0 + (n + 0.5) / fps)."""
    cmd = ["ffmpeg", "-v", "error", "-nostdin", *SKIP, "-ss", f"{max(0.0, t0):.3f}", "-i", str(video), "-t", f"{t1 - t0:.3f}",
           "-vf", f"fps={fps},scale={W}:{H}", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]
    p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    n = 0
    while True:
        buf = p.stdout.read(W * H * 3)
        if len(buf) < W * H * 3:
            break
        yield t0 + (n + 0.5) / fps, np.frombuffer(buf, dtype=np.uint8).reshape(H, W, 3)
        n += 1
    p.wait()


def map_strips(img):
    rows = []
    for (ax, ay) in MAP_ROWS:
        rows.append(img[ay - STRIP_H // 2:ay + STRIP_H // 2, ax - STRIP_L:ax + STRIP_R])
    return np.concatenate(rows, axis=0)


# the post-battle panel: 3 cards (drawn slightly tilted), each a main ability disc (radius 18) and
# three sub ability discs (radius 15) on a light bar (rust/src/readers/gear.rs POST_DISCS)
POST_DISCS = [(700, 522, 18), (739, 521, 15), (771, 522, 15), (802, 522, 15),
              (886, 520, 18), (925, 518, 15), (956, 518, 15), (988, 517, 15),
              (1070, 517, 18), (1108, 517, 15), (1140, 517, 15), (1172, 517, 15)]


def post_score(img):
    """Share of the 12 ability discs seen as dark rings (1.0: the gear panel)."""
    v = img.max(axis=2).astype(np.float32)
    ok = 0
    for (cx, cy, r) in POST_DISCS:
        yy, xx = np.mgrid[cy - r:cy + r + 1, cx - r:cx + r + 1]
        d = np.hypot(yy - cy, xx - cx)
        patch = v[cy - r:cy + r + 1, cx - r:cx + r + 1]
        ring = patch[(d >= r - 4) & (d <= r - 1)]
        # the bar above and below the disc is light: a dark ring alone is any dark screen
        up = v[cy - r - 6:cy - r - 2, cx - 2:cx + 3].mean()
        dn = v[cy + r + 2:cy + r + 6, cx - 2:cx + 3].mean()
        if ring.size and ring.mean() < 80 and max(up, dn) > 100:
            ok += 1
    return ok / len(POST_DISCS)


def kit(p, special_of, sub_of):
    w = p.get("weapon") or ""
    return {"weapon": w, "sub": sub_of.get(w), "special": special_of.get(w), "gear": p.get("gear") or []}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--sessions", help="only these session keys (comma separated)")
    ap.add_argument("--per-battle", type=int, default=6, help="map frames per battle")
    ap.add_argument("--jobs", type=int, default=6)
    ap.add_argument("--check", action="store_true", help="pairing only, no frames")
    ap.add_argument("--kinds", default="map,death,post")
    a = ap.parse_args()
    kinds = set(a.kinds.split(","))
    mine_all = [m for m in json.load(open(STATINK / "mine.json", encoding="utf-8")) if len(m.get("players") or []) == 8]
    if not mine_all:
        sys.exit("data/statink/mine.json has no players: run `s3 stats import --mine <export>` with the current build")
    weapons = json.load(open(ROOT / "rust" / "refdata" / "weapon.json", encoding="utf-8"))
    special_of = {w["key"]: w["special"]["key"] for w in weapons if w.get("special")}
    sub_of = {w["key"]: w["sub"]["key"] for w in weapons if w.get("sub")}
    jobs = archives.reanalysis_jobs()
    if a.sessions:
        want = set(a.sessions.split(","))
        jobs = [j for j in jobs if j[0] in want]
    OUT.mkdir(parents=True, exist_ok=True)

    def plan_session(job):
        key, video, bf = job
        bs = json.load(open(bf, encoding="utf-8"))["battles"]
        date = datetime.datetime.strptime(key[:10].replace(".", "_"), "%Y_%m_%d")
        lo = (date - datetime.timedelta(days=1)).replace(tzinfo=datetime.timezone.utc).timestamp()
        hi = (date + datetime.timedelta(days=2)).replace(tzinfo=datetime.timezone.utc).timestamp()
        mine = [m for m in mine_all if lo <= m["start"] <= hi]
        off, votes = session_offset(bs, mine)
        out = {"key": key, "video": str(video), "offset": off, "votes": votes, "battles": 0, "paired": 0, "items": []}
        if off is None or votes < 3:
            return out
        scan_f = ROOT / "data" / "position" / f"mapscan_{key}.json"
        hits = json.load(open(scan_f, encoding="utf-8"))["hits"] if scan_f.exists() else []
        open_t = sorted(h["t"] for h in hits if max(h["close"], h["start"]) >= 0.85)
        x_map = {round(h["t"] * 2) for h in hits if h["close"] >= 0.9}
        starts = sorted(b["t_intro"] for b in bs if b.get("t_intro") is not None)
        for b in bs:
            if b.get("t_intro") is None or not b.get("t_start") or not b.get("t_end"):
                continue
            out["battles"] += 1
            t = off + b["t_intro"]
            cand = [m for m in mine if abs(m["start"] - t) <= 40 and m["rule"] == b.get("rule")]
            if len(cand) != 1:
                continue
            m = cand[0]
            out["paired"] += 1
            ps = m["players"]
            me = next((p for p in ps if p.get("me")), ps[0])
            base = {"session": key, "battle": b["index"], "uuid": m["uuid"], "rule": m["rule"], "stage": m["stage"], "lobby": m["lobby"],
                    "me": kit(me, special_of, sub_of),
                    "allies": [kit(p, special_of, sub_of) for p in ps if p["team"] == 0 and not p.get("me")],
                    "enemies": [kit(p, special_of, sub_of) for p in ps if p["team"] == 1]}
            # map frames: hits in the middle of an open X map, spread over the battle
            if "map" in kinds:
                mid = [h["t"] for h in hits if b["t_start"] + 2 <= h["t"] <= b["t_end"] and round(h["t"] * 2) in x_map
                       and round(h["t"] * 2) - 1 in x_map and round(h["t"] * 2) + 1 in x_map]
                picked = []
                for tt in mid:
                    if not picked or tt - picked[-1] >= 4.0:
                        picked.append(tt)
                if len(picked) > a.per_battle:
                    idx = np.linspace(0, len(picked) - 1, a.per_battle).round().astype(int)
                    picked = [picked[i] for i in sorted(set(idx))]
                for tt in picked:
                    # (the scan labels its 2 fps frames 0.25 s early: the frame shown is at t + 0.25)
                    out["items"].append(dict(base, kind="map", t=round(tt + 0.25, 3)))
            if "death" in kinds:
                # (older analyses have no death records: their death segments give the times)
                deaths = b.get("deaths") or [{"t": s, "t_respawn": e} for s, e in b.get("death_segments") or []]
                for d in deaths:
                    end = (d.get("t_respawn") or d["t"] + 7.5) - 0.3
                    ts = [round(d["t"] + dt, 3) for dt in (3.0, 4.0, 5.0)]
                    ts = [tt for tt in ts if tt < end and not any(abs(o + 0.25 - tt) < 0.75 for o in open_t if abs(o - tt) < 2)]
                    if ts:
                        # one decode for the death's frames (cut at 1 frame/s from the first)
                        out["items"].append(dict(base, kind="death", ts=ts, death_t=d["t"], cause=d.get("cause")))
            if "post" in kinds:
                t0 = b.get("t_result") or b["t_end"]
                nxt = [s for s in starts if s > b["t_end"]]
                t1 = min(t0 + 60.0, (nxt[0] - 2.0) if nxt else t0 + 60.0)
                if t1 > t0 + 2:
                    out["items"].append(dict(base, kind="post", t0=round(t0, 3), t1=round(t1, 3)))
        return out

    with cf.ThreadPoolExecutor(max_workers=4) as ex:
        plans = list(ex.map(plan_session, jobs))
    total = {"sessions": len(plans), "aligned": 0, "battles": 0, "paired": 0}
    for p in plans:
        total["aligned"] += p["offset"] is not None and p["votes"] >= 3
        total["battles"] += p["battles"]
        total["paired"] += p["paired"]
        n = {k: sum(1 for x in p["items"] if x["kind"] == k) for k in ("map", "death", "post")}
        print(f"{p['key']}: offset {p['offset']} ({p['votes']} votes), battles {p['battles']}, paired {p['paired']}, {n}", flush=True)
    print(f"total: {total}", flush=True)
    if a.check:
        return

    def cut(job):
        video, x = job
        sess = x["session"]
        out = []
        if x["kind"] == "post":
            best = []
            for tt, img in ffmpeg_frames(video, x["t0"], x["t1"], 4):
                s = post_score(img)
                if s >= 0.75:
                    best.append((s, tt, img))
            # the two best frames at least 0.4 s apart (the panel is on screen 1-3 s)
            best.sort(key=lambda z: -z[0])
            keep = []
            for s, tt, img in best:
                if all(abs(tt - k[1]) >= 0.4 for k in keep):
                    keep.append((s, tt, img))
                if len(keep) == 2:
                    break
            for s, tt, img in keep:
                y0, x0, y1, x1 = POST_BOX[1], POST_BOX[0], POST_BOX[3], POST_BOX[2]
                out.append((dict({k: v for k, v in x.items() if k not in ("t0", "t1")}, t=round(tt, 3), score=round(s, 3)), img[y0:y1, x0:x1]))
            return out
        if x["kind"] == "death":
            ts = x["ts"]
            want = {round(tt, 3) for tt in ts}
            x0, y0, x1, y1 = DEATH_BOX
            for tt, img in ffmpeg_frames(video, ts[0] - 0.5, ts[-1] + 0.5, 1):
                # (slot n of fps=1 from ts[0] - 0.5 is the frame at ts[0] + n)
                t_req = min(ts, key=lambda z: abs(z - tt))
                if abs(t_req - tt) < 0.3 and round(t_req, 3) in want:
                    want.discard(round(t_req, 3))
                    out.append((dict({k: v for k, v in x.items() if k != "ts"}, t=t_req), img[y0:y1, x0:x1]))
            return out
        img = ffmpeg_frame(video, x["t"])
        if img is None:
            return out
        out.append((x, map_strips(img)))
        return out

    from PIL import Image
    work = [(p["video"], x) for p in plans for x in p["items"]]
    # mixed over sessions, so that a part of the output already covers many sessions
    import random
    random.Random(7).shuffle(work)
    print(f"{len(work)} jobs", flush=True)
    done = 0
    with open(OUT / "index.jsonl", "w", encoding="utf-8") as fh, cf.ThreadPoolExecutor(max_workers=a.jobs) as ex:
        for res in ex.map(cut, work):
            for x, crop in res:
                d = OUT / x["kind"] / x["session"]
                d.mkdir(parents=True, exist_ok=True)
                name = f"b{x['battle']:02d}_{x['t']:08.2f}.png"
                Image.fromarray(np.ascontiguousarray(crop)).save(d / name)
                x["file"] = f"{x['kind']}/{x['session']}/{name}"
                fh.write(json.dumps(x, ensure_ascii=False) + "\n")
            done += 1
            if done % 500 == 0:
                fh.flush()
                print(f"  {done}/{len(work)}", flush=True)
    print(f"-> {OUT}", flush=True)


if __name__ == "__main__":
    main()
