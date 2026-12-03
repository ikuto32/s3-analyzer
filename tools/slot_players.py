"""Which stat.ink player each of the eight HUD icons is: ground truth for checking the icon readers.

The icons at the top of the battle screen are drawn in a fixed order that is not the order of the
result scoreboard (stat.ink keeps that one: players sorted by their rank in the team). Each icon
shows its player's weapon as the weapon's flat icon (data/assets/weapon_flat, the same picture as on
the scoreboard and the map, with its variant badge), drawn 60 px wide in a 1280x720 frame. So the
icons of a team are told apart by fitting the team's four stat.ink weapons to them: the median
picture of the battle's first seconds (everyone alive, nobody's special ready) is compared with each
weapon's flat icon (normalised correlation over the icon's own pixels, at the best place and size
near the icon), and the four icons get the four players in the order that fits best.

  python tools/slot_players.py ANALYSIS.json|DIR [...] [--out data/accuracy/slot_players.json]
         [--sheet DIR]   (also write a picture per battle: the icons and the weapons given to them)

Writes {uuid: {"slots": [player index for icon 0..7], "fit": [score per icon], "margin": [own team,
enemy team], "same": [[icon, icon], ...]}}; player indices are those of data/statink/mine.json (0 is
the player, 1-3 the player's team, 4-7 the other team). Icons whose players carry the same weapon
are listed in "same" (their order cannot be told from the weapon). Battles already in the output are
kept (delete the file to redo them).
"""
import argparse
import itertools
import json
import pathlib
import subprocess
import sys

import cv2
import numpy as np

ROOT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import accuracy  # noqa: E402
import scoreboard_gt as sg  # noqa: E402

# icon centres (x) at 1280x720 as rust/src/readers/hud.rs has them; the icons' real places are searched near them
CENTERS = [375, 435, 497, 557, 717, 780, 843, 903]
X0, Y0, CW, CH = 330, 16, 620, 84
SIZES = (56, 58, 60, 62, 64)


def flat_icons():
    ref = json.load(open(ROOT / "rust" / "refdata" / "weapon.json", encoding="utf-8"))
    alias = {}
    for w in ref:
        for a in w.get("aliases") or []:
            alias[str(a)] = w["key"]
    infos = json.load(open(ROOT / "data" / "assets" / "WeaponInfoMain.json", encoding="utf-8"))
    out = {}
    for w in infos:
        if w.get("Type") != "Versus" or not w.get("__RowId"):
            continue
        k = alias.get(str(w.get("Id")))
        if k:
            out.setdefault(k, ROOT / "data" / "assets" / "weapon_flat" / f"Path_Wst_{w['__RowId']}.png")
    return out


_tmpl = {}


def template(path, size):
    key = (str(path), size)
    if key not in _tmpl:
        im = cv2.imread(str(path), cv2.IMREAD_UNCHANGED)
        im = cv2.resize(im, (size, size), interpolation=cv2.INTER_AREA)
        rgb = cv2.cvtColor(im[..., :3], cv2.COLOR_BGR2RGB).astype(np.float32)
        a = (im[..., 3] > 128).astype(np.float32)
        _tmpl[key] = (rgb, np.repeat(a[..., None], 3, axis=2))
    return _tmpl[key]


def opening(video, t0, t1, fps=2):
    """Median picture of the top bar between t0 and t1 (x X0.., y Y0.. of 1280x720)."""
    cmd = ["ffmpeg", "-v", "error", "-ss", f"{t0:.2f}", "-t", f"{t1 - t0:.2f}", "-i", str(video), "-an",
           "-vf", f"fps={fps},scale=1280:720,crop={CW}:{CH}:{X0}:{Y0}", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]
    raw = subprocess.run(cmd, capture_output=True).stdout
    n = len(raw) // (CW * CH * 3)
    if n < 3:
        return None
    fr = np.frombuffer(raw[: n * CW * CH * 3], dtype=np.uint8).reshape(n, CH, CW, 3)
    return np.median(fr, axis=0).astype(np.float32)


def fit(med, slot, path):
    """Best correlation of a weapon's flat icon with icon `slot` (centre within 10 px, any of SIZES)."""
    c = CENTERS[slot] - X0
    best = (-1.0, None)
    for s in SIZES:
        rgb, mask = template(path, s)
        x1, x2 = max(0, c - 10 - s // 2), min(CW, c + 11 + s - s // 2)
        region = np.ascontiguousarray(med[:, x1:x2])
        if region.shape[1] < s:
            continue
        r = cv2.matchTemplate(region, rgb, cv2.TM_CCOEFF_NORMED, mask=mask)
        r = np.nan_to_num(r, nan=-1.0, posinf=-1.0, neginf=-1.0)
        # the icon's middle lies at y 38-54
        ys = slice(max(0, 38 - Y0 - s // 2), max(1, 55 - Y0 - s // 2))
        sub = r[ys]
        if sub.size == 0:
            continue
        i = np.unravel_index(np.argmax(sub), sub.shape)
        v = float(sub[i])
        if v > best[0]:
            best = (v, (int(x1 + i[1] + s // 2 + X0), int(ys.start + i[0] + s // 2 + Y0), s))
    return best


def assign(scores):
    """The order of 4 players for 4 icons with the largest summed score: (perm, margin to the next)."""
    sums = sorted(((sum(scores[i][p[i]] for i in range(4)), p) for p in itertools.permutations(range(4))), reverse=True)
    return sums[0][1], sums[0][0] - sums[1][0]


def video_of(doc, path):
    src = pathlib.Path(doc.get("source") or "")
    for p in (src, ROOT / src):
        if p.is_file():
            return p
    key = accuracy.session_key(path)
    vid = key[11:] if len(key) > 11 else key
    for p in (ROOT / "video").glob("*.mp4"):
        if f"[{vid}]" in p.name:
            return p
    return None


def battles_of(path, mine_all):
    """(battle, export record) pairs of one analysis file, lined up as tools/accuracy.py does."""
    import datetime
    d = json.load(open(path, encoding="utf-8"))
    bs = d.get("battles") or []
    key = accuracy.session_key(path)
    date = accuracy.session_date(key)
    if date is None or not bs:
        return d, []
    lo = (date - datetime.timedelta(days=1)).replace(tzinfo=datetime.timezone.utc).timestamp()
    hi = (date + datetime.timedelta(days=2)).replace(tzinfo=datetime.timezone.utc).timestamp()
    mine = [m for m in mine_all if lo <= m["start"] <= hi and m["nums"]]
    off, votes = sg.session_offset(bs, mine)
    if off is None or votes < 3:
        return d, []
    used, out = set(), []
    for b in bs:
        if b.get("t_intro") is None:
            continue
        t = off + b["t_intro"]
        cand = [m for m in mine if abs(m["start"] - t) <= 40 and m["uuid"] not in used]
        if not cand:
            continue
        m = min(cand, key=lambda m: abs(m["start"] - t))
        used.add(m["uuid"])
        out.append((b, m))
    return d, out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("paths", nargs="+")
    ap.add_argument("--out", default=str(ROOT / "data" / "accuracy" / "slot_players.json"))
    ap.add_argument("--sheet")
    a = ap.parse_args()
    out_path = pathlib.Path(a.out)
    done = json.load(open(out_path, encoding="utf-8")) if out_path.exists() else {}
    icons = flat_icons()
    mine_all = accuracy.load_mine()
    files = []
    for p in map(pathlib.Path, a.paths):
        files += sorted(p.glob("*.json")) if p.is_dir() else [p]
    for f in files:
        doc, pairs = battles_of(f, mine_all)
        video = video_of(doc, f)
        if video is None:
            print(f"{f.name}: no video", file=sys.stderr)
            continue
        n_new = 0
        for b, m in pairs:
            if m["uuid"] in done or b.get("t_start") is None:
                continue
            weapons = [p["weapon"] for p in m["players"]]
            med = opening(video, b["t_start"] + 1.0, b["t_start"] + 20.0)
            if med is None:
                continue
            rec = {"slots": [None] * 8, "fit": [None] * 8, "place": [None] * 8, "margin": [None, None], "same": [], "t_start": b["t_start"], "session": accuracy.session_key(f)}
            for team in (0, 1):
                players = list(range(4 * team, 4 * team + 4))
                if any(weapons[p] not in icons for p in players):
                    continue
                scores = [[0.0] * 4 for _ in range(4)]
                places = [[None] * 4 for _ in range(4)]
                for i in range(4):
                    for j, p in enumerate(players):
                        v, pl = fit(med, 4 * team + i, icons[weapons[p]])
                        scores[i][j], places[i][j] = v, pl
                perm, margin = assign(scores)
                for i in range(4):
                    rec["slots"][4 * team + i] = players[perm[i]]
                    rec["fit"][4 * team + i] = round(scores[i][perm[i]], 3)
                    rec["place"][4 * team + i] = places[i][perm[i]]
                rec["margin"][team] = round(margin, 3)
                for i, j in itertools.combinations(range(4), 2):
                    if weapons[rec["slots"][4 * team + i]] == weapons[rec["slots"][4 * team + j]]:
                        rec["same"].append([4 * team + i, 4 * team + j])
            done[m["uuid"]] = rec
            n_new += 1
            if a.sheet:
                sheet(a.sheet, m["uuid"], med, rec, weapons, icons)
        print(f"{f.name}: {len(pairs)} battles, {n_new} new")
        out_path.parent.mkdir(parents=True, exist_ok=True)
        json.dump(done, open(out_path, "w", encoding="utf-8"), indent=0)
    fits = [v for r in done.values() for v in r["fit"] if v is not None]
    margins = [v for r in done.values() for v in r["margin"] if v is not None]
    if fits:
        print(f"{len(done)} battles; icon fit: median {np.median(fits):.3f}, lowest {min(fits):.3f}; team margin: median {np.median(margins):.3f}, lowest {min(margins):.3f}")


def sheet(folder, uuid, med, rec, weapons, icons):
    """The opening picture of the icons above the weapons given to them."""
    pathlib.Path(folder).mkdir(parents=True, exist_ok=True)
    s = 2
    im = np.zeros((CH * s + 64 + 20, CW * s, 3), np.uint8)
    im[: CH * s] = cv2.resize(med.astype(np.uint8), (CW * s, CH * s), interpolation=cv2.INTER_NEAREST)
    for k in range(8):
        p = rec["slots"][k]
        if p is None:
            continue
        rgb, mask = template(icons[weapons[p]], 60)
        t = (rgb * mask + 40 * (1 - mask)).astype(np.uint8)
        x = (CENTERS[k] - X0) * s - 30
        im[CH * s + 2: CH * s + 62, x: x + 60] = t
        cv2.putText(im, f"{rec['fit'][k]:.2f}", (x + 6, CH * s + 78), cv2.FONT_HERSHEY_SIMPLEX, 0.4, (255, 255, 255), 1)
    cv2.imwrite(str(pathlib.Path(folder) / f"{uuid}.png"), cv2.cvtColor(im, cv2.COLOR_RGB2BGR))


if __name__ == "__main__":
    main()
