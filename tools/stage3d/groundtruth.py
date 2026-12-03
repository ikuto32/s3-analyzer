"""Ground-truth positions from the in-game map screen (X button) opened while alive.

The map screen is drawn relative to the player's team (own spawn always at the same screen spot
for a stage) and shows the player's own position as a squid badge; teammates are triangles.

  frames   --session VIDEO BATTLES.json MAPSCAN.json --out DIR      best frame of every alive map view
  template3                                                          own-badge template from accepted views
  detect3  --dir DIR                                                 badge candidates + review sheets
  accept   --dir DIR --indices 3,7,12:1                              record reviewed views (i or i:candidate)
  autoaccept --dir DIR [--min-score 0.55 --min-margin 0.05]          accept confident detections, mark them "auto"

The first 238 views were each reviewed on the contact sheet. For the many archive sessions added
later, a view is accepted automatically when its best badge candidate scores at least 0.55 and 0.05
more than the second: on the 469 reviewed views that rule picked 146 views and was right on 145
(99.3 %, recall 61 %). Auto-accepted views carry "auto": true; a random sample of them is checked by eye
(`autoaccept --sheet`) before they are used.
"""
import argparse
import json
import pathlib
import subprocess
import sys

import cv2
import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from sfm import dead_intervals, session_name  # noqa: E402

TPL = pathlib.Path(__file__).resolve().parents[2] / "data" / "position" / "templates"
W, H = 1280, 720
# parts of the map screen that are never the map: plates, buttons, weapon list, close button, clock
EXCLUDE = [(0, 0, 135, 115), (455, 10, 825, 105), (995, 15, 1265, 225), (5, 305, 375, 405), (905, 305, 1275, 405),
           (5, 610, 335, 705), (515, 615, 765, 705), (1145, 645, 1280, 720)]


def close_score(gray, tpl):
    win = gray[4:28 + 56 + 24, 20:44 + 56 + 24]
    return float(cv2.matchTemplate(win, tpl, cv2.TM_CCOEFF_NORMED).max())


def cmd_frames(a):
    video, battles_path, mapscan = a.session
    out = pathlib.Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    tpl = cv2.imread(str(TPL / "map_close.png"), cv2.IMREAD_GRAYSCALE)
    battles = json.load(open(battles_path, encoding="utf-8"))
    battles = battles["battles"] if isinstance(battles, dict) else battles
    hits = [h for h in json.load(open(mapscan, encoding="utf-8"))["hits"] if h["close"] >= 0.8 and h.get("start", 1) >= 0.5]
    rows = []
    for b in battles:
        if not b.get("t_start") or not b.get("t_end"):
            continue
        dead = dead_intervals(b)
        ts = [h["t"] for h in hits if b["t_start"] <= h["t"] <= b["t_end"] and not any(s <= h["t"] <= e for s, e in dead)]
        spans = []
        for t in ts:
            if spans and t - spans[-1][1] <= 1.0:
                spans[-1][1] = t
            else:
                spans.append([t, t])
        for t0, t1 in spans:
            s0 = max(b["t_start"], t0 - 0.6)
            cmd = ["ffmpeg", "-v", "error", "-nostdin", "-ss", f"{s0:.3f}", "-i", video, "-t", f"{t1 - s0 + 1.2:.3f}",
                   "-vf", f"scale={W}:{H}", "-f", "rawvideo", "-pix_fmt", "bgr24", "-"]
            p = subprocess.Popen(cmd, stdout=subprocess.PIPE)
            best = None
            k = 0
            fps = a.fps
            while True:
                buf = p.stdout.read(W * H * 3)
                if len(buf) < W * H * 3:
                    break
                im = np.frombuffer(buf, np.uint8).reshape(H, W, 3)
                g = cv2.cvtColor(im, cv2.COLOR_BGR2GRAY)
                sc = close_score(g, tpl)
                # opaque map: the close button is crisp and the map outline has high contrast
                contrast = float(cv2.Laplacian(g[110:620, 140:1000], cv2.CV_32F).var()) if sc > 0.9 else 0.0
                if sc > 0.9 and (best is None or contrast > best[0]):
                    best = (contrast, s0 + k / fps, im.copy())
                k += 1
            p.wait()
            if best is None:
                continue
            # the last gameplay frame before the map opened (camera pose to compare with)
            name = f"{session_name(video)}_b{int(b['index']):02d}_{best[1]:08.2f}"
            cv2.imwrite(str(out / f"{name}_map.png"), best[2])
            rows.append({"name": name, "battle": int(b["index"]), "stage": b.get("stage"), "rule": b.get("rule"),
                         "t_map": round(best[1], 2), "span": [round(t0, 2), round(t1, 2)], "contrast": round(best[0], 1)})
            print(f"{name} {b.get('stage')} contrast {best[0]:.0f}", flush=True)
    json.dump(rows, open(out / "frames.json", "w", encoding="utf-8"), ensure_ascii=False, indent=0)
    print(f"{len(rows)} map views -> {out}")


def whiteness(im):
    """White-ish pixels (the badge outline and eyes) independent of the team colour fill."""
    f = im.astype(np.float32)
    mn, mx = f.min(2), f.max(2)
    return np.clip(mn - 0.6 * (mx - mn), 0, 255).astype(np.uint8)


def badge_template():
    t = cv2.imread(str(TPL / "own_badge_white.png"), cv2.IMREAD_GRAYSCALE)
    if t is None:
        sys.exit("no badge template: run `template` first")
    return t


TPL3 = TPL / "own_badge3.npz"
R3 = 16  # half size of the three-channel template
WEIGHTS3 = (0.5, 0.3, 0.2)


def channels(im):
    """White parts (outline, eyes), dark parts (pupils, rim) and team colour of a BGR image."""
    f = im.astype(np.float32)
    mn, mx = f.min(2), f.max(2)
    return [np.clip(mn - 0.6 * (mx - mn), 0, 255), 255 - mx, mx - mn]


def build_template3(items, refine=2):
    """Average of z-normalised crops (channels, (x, y)) around reviewed badges, re-aligned to the
    average twice within +-3 px (mean shift kept at zero, so positions stay comparable)."""
    pos = [np.array(p, int) for _, p in items]
    T = None
    for it in range(refine + 1):
        acc = np.zeros((3, 2 * R3, 2 * R3), np.float32)
        n = 0
        for (ch, _), (x, y) in zip(items, pos):
            cs = [c[y - R3:y + R3, x - R3:x + R3] for c in ch]
            if cs[0].shape != (2 * R3, 2 * R3):
                continue
            for i in range(3):
                acc[i] += (cs[i] - cs[i].mean()) / (cs[i].std() + 1e-6)
            n += 1
        T = acc / n
        if it == refine:
            break
        shifts = []
        for (ch, _), (x, y) in zip(items, pos):
            best = (-1e9, 0, 0)
            for dy in range(-3, 4):
                for dx in range(-3, 4):
                    cs = [c[y + dy - R3:y + dy + R3, x + dx - R3:x + dx + R3] for c in ch]
                    if cs[0].shape != (2 * R3, 2 * R3):
                        continue
                    sc = sum(float(((cs[i] - cs[i].mean()) / (cs[i].std() + 1e-6) * T[i]).mean()) for i in range(3))
                    if sc > best[0]:
                        best = (sc, dx, dy)
            shifts.append(best[1:])
        sh = np.array(shifts)
        sh -= np.round(sh.mean(0)).astype(int)
        pos = [p + s_ for p, s_ in zip(pos, sh)]
    return T.astype(np.float32)


def search3(im, T, top=3):
    """Own-badge candidates (x, y, score) of a map view, best first. The badge can be beside the
    drawn map (spawn launch area), so the whole screen is searched except the fixed panels."""
    r = sum(w * cv2.matchTemplate(c, t, cv2.TM_CCOEFF_NORMED) for w, c, t in zip(WEIGHTS3, channels(im), T))
    for x0, y0, x1, y1 in EXCLUDE:
        r[max(0, y0 - R3):max(0, y1 - R3), max(0, x0 - R3):max(0, x1 - R3)] = -1
    out = []
    for _ in range(top):
        _, mx, _, loc = cv2.minMaxLoc(r)
        out.append((loc[0] + R3, loc[1] + R3, float(mx)))
        r[max(0, loc[1] - 12):loc[1] + 12, max(0, loc[0] - 12):loc[0] + 12] = -1
    return out


def gt_dirs():
    import glob
    return sorted(pathlib.Path(p).parent for p in glob.glob(str(TPL.parent / "gt" / "*" / "frames.json")))


def cmd_template3(a):
    """Three-channel own-badge template from every reviewed view of every session."""
    items = []
    for d in gt_dirs():
        if not (d / "accepted.json").exists():
            continue
        for g in json.load(open(d / "accepted.json", encoding="utf-8")):
            im = cv2.imread(str(d / f"{g['name']}_map.png"))
            if im is not None:
                items.append((channels(im), g["badge"]))
    T = build_template3(items)
    np.savez(TPL3, T=T)
    vis = np.hstack([cv2.normalize(t, None, 0, 255, cv2.NORM_MINMAX).astype(np.uint8) for t in T])
    cv2.imwrite(str(TPL / "own_badge3_x8.png"), cv2.resize(vis, None, fx=8, fy=8, interpolation=cv2.INTER_NEAREST))
    print(f"template from {len(items)} reviewed badges -> {TPL3}")


def cmd_detect3(a):
    """Candidates for every view; review sheets (numbered tiles around the best candidate) of the
    views not accepted yet, 60 per sheet."""
    d = pathlib.Path(a.dir)
    rows = json.load(open(d / "frames.json", encoding="utf-8"))
    T = np.load(TPL3)["T"]
    acc = {g["name"] for g in json.load(open(d / "accepted.json", encoding="utf-8"))} if (d / "accepted.json").exists() else set()
    tiles = []
    for i, r in enumerate(rows):
        im = cv2.imread(str(d / f"{r['name']}_map.png"))
        cands = search3(im, T)
        r["cands3"] = [[int(x), int(y), round(s_, 3)] for x, y, s_ in cands]
        if r["name"] in acc and not a.all:
            continue
        x, y, sc = cands[0]
        crop = cv2.copyMakeBorder(im, 32, 32, 32, 32, cv2.BORDER_CONSTANT)[y:y + 64, x:x + 64]
        crop = cv2.resize(crop, (128, 128), interpolation=cv2.INTER_CUBIC)
        cv2.drawMarker(crop, (64, 64), (0, 255, 0), cv2.MARKER_CROSS, 7, 1)
        cv2.putText(crop, f"{i}", (3, 14), cv2.FONT_HERSHEY_SIMPLEX, 0.45, (0, 0, 0), 3)
        cv2.putText(crop, f"{i}", (3, 14), cv2.FONT_HERSHEY_SIMPLEX, 0.45, (0, 255, 255), 1)
        tiles.append(crop)
    json.dump(rows, open(d / "frames.json", "w", encoding="utf-8"), ensure_ascii=False, indent=0)
    for k in range(0, len(tiles), 60):
        part = tiles[k:k + 60]
        while len(part) % 10:
            part.append(np.zeros((128, 128, 3), np.uint8))
        sheet = np.vstack([np.hstack(part[j:j + 10]) for j in range(0, len(part), 10)])
        cv2.imwrite(str(d / f"review3_{k // 60}.png"), sheet)
    print(f"{len(rows)} views, {len(tiles)} to review in {(len(tiles) + 59) // 60} sheets -> {d}")


def footprints(d, rows):
    """Per stage: where the map is drawn. The map screen is laid out the same way for a stage every
    time (own spawn at the bottom left), so the median of the white wall outlines over all views of
    that stage, closed and filled, marks the map; the blurred game view around it varies."""
    out = {}
    by_stage = {}
    for r in rows:
        by_stage.setdefault(r.get("stage"), []).append(r)
    for st, rs in by_stage.items():
        ws = [whiteness(cv2.imread(str(d / f"{r['name']}_map.png"))) for r in rs[:40]]
        med = np.median(np.stack(ws), 0).astype(np.uint8)
        edge = (med > 110).astype(np.uint8)
        for x0, y0, x1, y1 in EXCLUDE:
            edge[y0:y1, x0:x1] = 0
        edge = cv2.morphologyEx(edge, cv2.MORPH_CLOSE, np.ones((25, 25), np.uint8))
        n, lab, stats, _ = cv2.connectedComponentsWithStats(edge)
        mask = np.zeros_like(edge)
        if n > 1:
            big = 1 + int(np.argmax(stats[1:, cv2.CC_STAT_AREA]))
            pts = np.column_stack(np.nonzero(lab == big))[:, ::-1].astype(np.int32)
            cv2.fillPoly(mask, [cv2.convexHull(pts)], 1)
        out[st] = cv2.dilate(mask, np.ones((15, 15), np.uint8)) if len(rs) >= 3 else np.ones_like(mask)
        cv2.imwrite(str(d / f"footprint_{st}.png"), out[st] * 255)
    return out


def search(gray, tpl, top=3, mask=None):
    r = cv2.matchTemplate(gray, tpl, cv2.TM_CCOEFF_NORMED)
    h2, w2 = tpl.shape[0] // 2, tpl.shape[1] // 2
    if mask is not None:
        r[mask[h2:h2 + r.shape[0], w2:w2 + r.shape[1]] == 0] = -1
    for x0, y0, x1, y1 in EXCLUDE:
        r[max(0, y0 - h2):max(0, y1 - h2), max(0, x0 - w2):max(0, x1 - w2)] = -1
    out = []
    for _ in range(top):
        _, mx, _, loc = cv2.minMaxLoc(r)
        out.append((loc[0] + w2, loc[1] + h2, float(mx)))
        r[max(0, loc[1] - 12):loc[1] + 12, max(0, loc[0] - 12):loc[0] + 12] = -1
    return out


def cmd_detect(a):
    d = pathlib.Path(a.dir)
    rows = json.load(open(d / "frames.json", encoding="utf-8"))
    tpl = cv2.imread(a.template, cv2.IMREAD_GRAYSCALE) if a.template else badge_template()
    fps_ = footprints(d, rows) if a.footprint else {}
    tiles = []
    for i, r in enumerate(rows):
        im = cv2.imread(str(d / f"{r['name']}_map.png"))
        cands = search(whiteness(im), tpl, mask=fps_.get(r.get("stage")))
        r["cands"] = [[int(x), int(y), round(s, 3)] for x, y, s in cands]
        x, y, s = cands[0]
        crop = im[max(0, y - 36):y + 36, max(0, x - 36):x + 36]
        crop = cv2.copyMakeBorder(crop, 0, 72 - crop.shape[0], 0, 72 - crop.shape[1], cv2.BORDER_CONSTANT)
        crop = cv2.resize(crop, (144, 144), interpolation=cv2.INTER_NEAREST)
        cv2.drawMarker(crop, (72, 72), (0, 255, 0), cv2.MARKER_CROSS, 10, 1)
        cv2.putText(crop, f"{i} {s:.2f}", (3, 140), cv2.FONT_HERSHEY_SIMPLEX, 0.42, (0, 255, 255), 1)
        tiles.append(crop)
    while len(tiles) % 10:
        tiles.append(np.zeros((144, 144, 3), np.uint8))
    sheet = np.vstack([np.hstack(tiles[i:i + 10]) for i in range(0, len(tiles), 10)])
    cv2.imwrite(str(d / "badge_sheet.png"), sheet)
    json.dump(rows, open(d / "frames.json", "w", encoding="utf-8"), ensure_ascii=False, indent=0)
    print(f"{len(rows)} views; top scores", np.round(sorted([r["cands"][0][2] for r in rows])[::-1][:15], 2))


def cmd_template(a):
    """Average the accepted badge crops into a better template."""
    d = pathlib.Path(a.dir)
    rows = json.load(open(d / "frames.json", encoding="utf-8"))
    crops = []
    for i in a.indices:
        r = rows[i]
        x, y, _ = r["cands"][a.cand]
        g = whiteness(cv2.imread(str(d / f"{r['name']}_map.png"))).astype(np.float32)
        c = g[y - 13:y + 13, x - 13:x + 13]
        if c.shape == (26, 26):
            crops.append((c - c.mean()) / (c.std() + 1e-6))
    t = np.mean(crops, 0)
    t = cv2.normalize(t, None, 0, 255, cv2.NORM_MINMAX).astype(np.uint8)
    cv2.imwrite(str(TPL / "own_badge_white.png"), t)
    cv2.imwrite(str(TPL / "own_badge_white_x8.png"), cv2.resize(t, None, fx=8, fy=8, interpolation=cv2.INTER_NEAREST))
    print(f"template from {len(crops)} crops -> {TPL / 'own_badge_white.png'}")


def cmd_accept(a):
    """Record the views whose top badge candidate was confirmed on the contact sheet."""
    d = pathlib.Path(a.dir)
    rows = json.load(open(d / "frames.json", encoding="utf-8"))
    # merge with what was accepted before (one stage at a time is reviewed)
    prev = json.load(open(d / "accepted.json", encoding="utf-8")) if (d / "accepted.json").exists() else []
    acc = [r for r in prev if r["name"] not in {rows[i]["name"] for i, _ in a.indices}]
    for i, k in a.indices:
        r = rows[i]
        x, y, sc = (r.get("cands3") or r["cands"])[k]
        acc.append({"name": r["name"], "battle": r["battle"], "stage": r["stage"], "rule": r["rule"],
                    "t_map": r["t_map"], "span": r["span"], "badge": [x, y], "score": sc})
    json.dump(acc, open(d / "accepted.json", "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    print(f"{len(acc)} accepted ground-truth views -> {d / 'accepted.json'}")


def cmd_autoaccept(a):
    d = pathlib.Path(a.dir)
    rows = json.load(open(d / "frames.json", encoding="utf-8"))
    prev = json.load(open(d / "accepted.json", encoding="utf-8")) if (d / "accepted.json").exists() else []
    manual = [g for g in prev if not g.get("auto")]
    done = {g["name"] for g in manual}
    acc = list(manual)
    for r in rows:
        c = r.get("cands3")
        if not c or r["name"] in done or len(c) < 2:
            continue
        if c[0][2] >= a.min_score and c[0][2] - c[1][2] >= a.min_margin:
            acc.append({"name": r["name"], "battle": r["battle"], "stage": r["stage"], "rule": r["rule"], "t_map": r["t_map"],
                        "span": r["span"], "badge": [c[0][0], c[0][1]], "score": c[0][2], "auto": True})
    json.dump(acc, open(d / "accepted.json", "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    n_auto = sum(1 for g in acc if g.get("auto"))
    print(f"{d.name}: {len(rows)} views, {len(manual)} reviewed, {n_auto} auto-accepted")


def cmd_sample_sheet(a):
    """A contact sheet of randomly drawn auto-accepted views over all sessions (eye check of the rule)."""
    import glob
    import random
    views = []
    for gp in sorted(glob.glob(str(TPL.parent / "gt" / "*" / "accepted.json"))):
        dd = pathlib.Path(gp).parent
        views += [(dd, g) for g in json.load(open(gp, encoding="utf-8")) if g.get("auto")]
    random.Random(a.seed).shuffle(views)
    tiles, keys = [], []
    for i, (dd, g) in enumerate(views[:a.n]):
        im = cv2.imread(str(dd / f"{g['name']}_map.png"))
        x, y = g["badge"]
        crop = cv2.copyMakeBorder(im, 32, 32, 32, 32, cv2.BORDER_CONSTANT)[y:y + 64, x:x + 64]
        crop = cv2.resize(crop, (128, 128), interpolation=cv2.INTER_CUBIC)
        cv2.drawMarker(crop, (64, 64), (0, 255, 0), cv2.MARKER_CROSS, 7, 1)
        cv2.putText(crop, f"{i}", (3, 14), cv2.FONT_HERSHEY_SIMPLEX, 0.45, (0, 0, 0), 3)
        cv2.putText(crop, f"{i}", (3, 14), cv2.FONT_HERSHEY_SIMPLEX, 0.45, (0, 255, 255), 1)
        tiles.append(crop)
        keys.append({"i": i, "dir": dd.name, "name": g["name"]})
    while len(tiles) % 10:
        tiles.append(np.zeros((128, 128, 3), np.uint8))
    sheet = np.vstack([np.hstack(tiles[j:j + 10]) for j in range(0, len(tiles), 10)])
    out = TPL.parent / "gt" / f"auto_sample_{a.seed}.png"
    cv2.imwrite(str(out), sheet)
    json.dump(keys, open(out.with_suffix(".json"), "w", encoding="utf-8"), ensure_ascii=False, indent=0)
    print(f"{len(keys)} of {len(views)} auto-accepted views -> {out}")


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    f = sub.add_parser("frames")
    f.add_argument("--session", nargs=3, required=True, metavar=("VIDEO", "BATTLES", "MAPSCAN"))
    f.add_argument("--out", required=True)
    f.add_argument("--fps", type=float, default=30.0, help="frame rate of the video")
    d = sub.add_parser("detect")
    d.add_argument("--dir", required=True)
    d.add_argument("--template")
    d.add_argument("--footprint", action="store_true", help="search only inside each stage's map footprint")
    c = sub.add_parser("accept")
    c.add_argument("--dir", required=True)
    c.add_argument("--indices", required=True, help="reviewed views: i (best candidate) or i:k (candidate k)",
                   type=lambda s: [(int(x.split(":")[0]), int(x.split(":")[1]) if ":" in x else 0) for x in s.split(",") if x])
    t = sub.add_parser("template")
    t.add_argument("--dir", required=True)
    t.add_argument("--indices", type=lambda s: [int(x) for x in s.split(",")], required=True)
    t.add_argument("--cand", type=int, default=0)
    aa = sub.add_parser("autoaccept")
    aa.add_argument("--dir", required=True)
    aa.add_argument("--min-score", type=float, default=0.55)
    aa.add_argument("--min-margin", type=float, default=0.05)
    ss = sub.add_parser("sample")
    ss.add_argument("--n", type=int, default=60)
    ss.add_argument("--seed", type=int, default=1)
    sub.add_parser("template3")
    d3 = sub.add_parser("detect3")
    d3.add_argument("--dir", required=True)
    d3.add_argument("--all", action="store_true", help="review sheets of accepted views too")
    a = ap.parse_args()
    {"frames": cmd_frames, "detect": cmd_detect, "template": cmd_template, "accept": cmd_accept,
     "template3": cmd_template3, "detect3": cmd_detect3, "autoaccept": cmd_autoaccept, "sample": cmd_sample_sheet}[a.cmd](a)


if __name__ == "__main__":
    main()
