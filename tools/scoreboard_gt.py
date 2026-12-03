"""Labelled scoreboard icons from the player's own stat.ink export.

The player's stat.ink battles (data/statink/mine.json + mine.bin, made by `s3 stats import`) list all
eight players with their weapon and numbers. The recorded sessions' analyses (data/battles/full_*.json)
hold the result scoreboard of most battles (row numbers: kills with assists, splats, specials, turf).
This tool lines up each session's battles with the stat.ink battles (one clock offset per session,
voted from battles of the same rule and stage), pairs the scoreboard rows with the stat.ink players
by their numbers, and cuts each row's weapon icon and special icon out of the recording at the
moment the scoreboard was read:

  data/icons/sb_gt/index.jsonl     one line per row: session, battle, team, rank, weapon, special, files
  data/icons/sb_gt/w/<weapon>/*.png   weapon icon crops (1280x720 frame coordinates, see CROP_W)
  data/icons/sb_gt/s/<special>/*.png  special icon crops

  python tools/scoreboard_gt.py [--sessions KEY,KEY] [--check]     (--check: matching only, no crops)

The crops train the scoreboard icon reader (`s3 icons train`).
"""
import argparse
import concurrent.futures as cf
import datetime
import json
import pathlib
import struct
import subprocess
import sys

import numpy as np

ROOT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import archives  # noqa: E402

OUT = ROOT / "data" / "icons" / "sb_gt"
STATINK = ROOT / "data" / "statink"
# row centre y of the 8 scoreboard rows (rust/src/readers/hud.rs Layout::sb_rows) at 1280x720
ROWS_Y = None
# weapon icon: right of the player's face icon (which ends at x ~700), left of the name
CROP_W = (700, -18, 752, 18)
# special icon: above "x02" in the special column
CROP_S = (1060, -22, 1100, 4)


def rows_y():
    """Row centres from the Rust layout (kept in one place: rust/src/readers/hud.rs rows_top / rows_bottom)."""
    import re
    src = (ROOT / "rust" / "src" / "readers" / "hud.rs").read_text(encoding="utf-8")
    ys = []
    for name in ("rows_top", "rows_bottom"):
        m = re.search(name + r":\s*\[(ScoreRow::at[^\]]+)\]", src)
        ys += [int(v) for v in re.findall(r"ScoreRow::at\((\d+)\)", m.group(1))] if m else []
    if len(ys) != 8:
        raise SystemExit("could not read the scoreboard rows from rust/src/readers/hud.rs")
    return ys


def read_table(path):
    """data/statink/*.bin (statink3::write_table): keys and the battle records as a numpy array."""
    dt = np.dtype(eval(open(STATINK / "dtype.txt", encoding="utf-8").read().strip().splitlines()[0]))
    with open(path, "rb") as f:
        if f.read(8) != b"S3STINK1":
            raise SystemExit(f"{path} is not a battle table")
        kl = struct.unpack("<Q", f.read(8))[0]
        keys = json.loads(f.read(kl))
        n = struct.unpack("<Q", f.read(8))[0]
        rec = np.frombuffer(f.read(n * dt.itemsize), dtype=dt, count=n)
    return keys, rec


def session_offset(battles, mine):
    """Seconds to add to a session's video time to get the UTC time stat.ink has: the offset most
    battles of the same rule and stage agree on (stat.ink's start is the intro)."""
    votes = {}
    for b in battles:
        if b.get("t_intro") is None or not b.get("rule") or not b.get("stage"):
            continue
        for m in mine:
            if m["rule"] == b["rule"] and m["stage"] == b["stage"]:
                o = round((m["start"] - b["t_intro"]) / 10.0)
                votes[o] = votes.get(o, 0) + 1
    if not votes:
        return None, 0
    best = max(votes, key=lambda k: votes[k] + votes.get(k - 1, 0) + votes.get(k + 1, 0))
    n = votes[best] + votes.get(best - 1, 0) + votes.get(best + 1, 0)
    return best * 10.0, n


def pair_rows(rows, players):
    """Pair a team's 4 scoreboard rows with its 4 stat.ink players by their numbers (turf inked
    first: it is nearly unique). Returns [(row, player index)] or None when they do not agree."""
    def cost(r, p):
        c = 0.0
        if r.get("inked") is not None and p["inked"] != 65535:
            c += abs(r["inked"] - p["inked"]) / 5.0
        else:
            c += 3.0
        ka = (p["kill"] + p["assist"]) if p["kill"] != 255 and p["assist"] != 255 else None
        for a, b in ((r.get("kill_or_assist"), ka), (r.get("death"), p["death"] if p["death"] != 255 else None), (r.get("special"), p["special"] if p["special"] != 255 else None)):
            c += abs(a - b) if a is not None and b is not None else 1.0
        return c
    import itertools
    best = None
    for perm in itertools.permutations(range(4)):
        c = sum(cost(rows[i], players[perm[i]]) for i in range(4))
        if best is None or c < best[0]:
            best = (c, perm)
    if best is None or best[0] > 12.0:
        return None
    return [(i, best[1][i]) for i in range(4)]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--sessions", help="only these session keys (comma separated)")
    ap.add_argument("--check", action="store_true", help="matching only, no crops")
    a = ap.parse_args()
    ys = rows_y()
    keys, rec = read_table(STATINK / "mine.bin")
    weapons = keys["weapons"]
    mine_all = json.load(open(STATINK / "mine.json", encoding="utf-8"))
    for m in mine_all:
        m["players"] = None
        if m.get("row_index") is not None:
            r = rec[m["row_index"]]
            m["players"] = [{k: int(r["players"][i][k]) for k in ("weapon", "kill", "assist", "death", "special", "inked")} for i in range(8)]
    jobs = archives.reanalysis_jobs()
    if a.sessions:
        want = set(a.sessions.split(","))
        jobs = [j for j in jobs if j[0] in want]
    special_of = {w["key"]: w["special"]["key"] for w in json.load(open(ROOT / "rust" / "refdata" / "weapon.json", encoding="utf-8")) if w.get("special")}
    OUT.mkdir(parents=True, exist_ok=True)
    index = []
    summary = {"sessions": 0, "aligned": 0, "battles": 0, "matched": 0, "rows": 0}

    def do_session(job):
        key, video, bf = job
        bs = json.load(open(bf, encoding="utf-8"))["battles"]
        date = datetime.datetime.strptime(key[:10].replace(".", "_"), "%Y_%m_%d")
        lo = (date - datetime.timedelta(days=1)).replace(tzinfo=datetime.timezone.utc).timestamp()
        hi = (date + datetime.timedelta(days=2)).replace(tzinfo=datetime.timezone.utc).timestamp()
        mine = [m for m in mine_all if lo <= m["start"] <= hi and m["players"]]
        off, votes = session_offset(bs, mine)
        out = {"key": key, "offset": off, "votes": votes, "battles": 0, "matched": 0, "rows": []}
        if off is None or votes < 3:
            return out
        for b in bs:
            sb = b.get("scoreboard")
            if not sb or b.get("t_intro") is None or b.get("t_scoreboard") is None:
                continue
            out["battles"] += 1
            t = off + b["t_intro"]
            cand = [m for m in mine if abs(m["start"] - t) <= 40 and m["rule"] == b.get("rule")]
            if len(cand) != 1:
                continue
            m = cand[0]
            me_top = any(r.get("me") for r in sb["top"])
            ours, theirs = (sb["top"], sb["bottom"]) if me_top else (sb["bottom"], sb["top"])
            if len(ours) != 4 or len(theirs) != 4:
                continue
            pa = pair_rows(ours, m["players"][0:4])
            pb = pair_rows(theirs, m["players"][4:8])
            if not pa or not pb:
                continue
            out["matched"] += 1
            top_is_ours = me_top
            for team, pairs, rows, base in ((0, pa, ours, 0), (1, pb, theirs, 4)):
                for ri, pi in pairs:
                    w = m["players"][base + pi]["weapon"]
                    if w == 65535:
                        continue
                    wkey = weapons[w]
                    row = rows[ri]
                    on_top = (team == 0) == top_is_ours
                    slot = (row["rank_in_team"] - 1) + (0 if on_top else 4)
                    out["rows"].append({"session": key, "battle": b["index"], "uuid": m["uuid"], "video": str(video), "t": sb.get("t", b["t_scoreboard"]),
                                        "slot": slot, "y": ys[slot], "team": team, "weapon": wkey, "special": special_of.get(wkey),
                                        "read": row.get("weapon"), "read_score": row.get("weapon_score")})
        return out

    with cf.ThreadPoolExecutor(max_workers=4) as ex:
        results = list(ex.map(do_session, jobs))
    for r in results:
        summary["sessions"] += 1
        summary["aligned"] += r["offset"] is not None and r["votes"] >= 3
        summary["battles"] += r["battles"]
        summary["matched"] += r["matched"]
        summary["rows"] += len(r["rows"])
        index.extend(r["rows"])
        print(f"{r['key']}: offset {r['offset']} ({r['votes']} votes), scoreboards {r['battles']}, matched {r['matched']}, rows {len(r['rows'])}")
    old_ok = sum(1 for x in index if x["read"] == x["weapon"])
    old_read = sum(1 for x in index if x["read"])
    print(f"summary: {summary}; the current reader: {old_ok}/{len(index)} right ({old_read} read at all)")
    if a.check:
        return
    # crops: one frame per scoreboard (the moment it was read)
    frames = {}
    for x in index:
        frames.setdefault((x["video"], round(x["t"], 3)), []).append(x)
    def cut(item):
        (video, t), rows = item
        cmd = ["ffmpeg", "-v", "error", "-ss", f"{t:.3f}", "-i", video, "-frames:v", "1", "-vf", "scale=1280:720", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]
        raw = subprocess.run(cmd, capture_output=True).stdout
        if len(raw) != 1280 * 720 * 3:
            return 0
        img = np.frombuffer(raw, dtype=np.uint8).reshape(720, 1280, 3)
        from PIL import Image
        n = 0
        for x in rows:
            name = f"{x['session']}_b{x['battle']}_s{x['slot']}.png"
            x0, y0, x1, y1 = CROP_W
            d = OUT / "w" / x["weapon"]
            d.mkdir(parents=True, exist_ok=True)
            Image.fromarray(img[x["y"] + y0:x["y"] + y1, x0:x1]).save(d / name)
            x["w_file"] = f"w/{x['weapon']}/{name}"
            if x.get("special"):
                x0, y0, x1, y1 = CROP_S
                d = OUT / "s" / x["special"]
                d.mkdir(parents=True, exist_ok=True)
                Image.fromarray(img[x["y"] + y0:x["y"] + y1, x0:x1]).save(d / name)
                x["s_file"] = f"s/{x['special']}/{name}"
            n += 1
        return n
    with cf.ThreadPoolExecutor(max_workers=6) as ex:
        done = sum(ex.map(cut, frames.items()))
    with open(OUT / "index.jsonl", "w", encoding="utf-8") as fh:
        for x in index:
            if x.get("w_file"):
                fh.write(json.dumps(x, ensure_ascii=False) + "\n")
    print(f"{done} rows cut from {len(frames)} scoreboards -> {OUT}")


if __name__ == "__main__":
    main()
