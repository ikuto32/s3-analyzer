"""Index the stage drawings under data/stage for the dashboard's map panel.

For every stage drawing (top-down plans by Sunfish(まんぼう)@図面: the Turf War set the user placed
under data/stage/画像（ナワバリ）-ブキ射程表あり/, and the ranked sets from tools/fetch_stage_drawings.py
under 画像（エリア|ヤグラ|ホコ|アサリ）-ブキ射程表あり/) this finds the two spawn symbols (the
concentric circle with two arrows) by template matching, maps the file name to the stat.ink stage key
through the Japanese stage names in rust/refdata/stage.json, and writes data/stage/stages.json:

  {"stages": [{"key": "gonzui", "name": "ゴンズイ地区", "file": "...jpg", "width": W, "height": H,
               "spawns": [[x, y], [x, y]], "score": [s1, s2],
               "rules": {"nawabari": "...jpg", "area": "...jpg", ...}}, ...]}

Every rule's drawing of a stage has the same framing as the Turf War one (only the rule's objects
are added), so the spawn pixels and any alignment found on one apply to all of them.

The Rust side only reads this JSON (and serves the image). Detection is only trustworthy for
drawings that use the same symbol at the same scale (score >= 0.5); hand-measured spawn pixel
coordinates go into data/stage/spawn_overrides.json as {"<stage key>": [[x, y], [x, y]]} and win.

Some stages put the spawns elsewhere in ranked modes (マンタマリア号: 2.7 lines from the Turf War
spot in every ranked rule). For stages with checked spawns, each spawn symbol is cut from the Turf
War drawing and looked up in every rule's drawing; a confident match elsewhere (>= 0.75 while the
same spot scores < 0.5) moves that rule's spawn. The result is "rule_spawns": {rule: [[x, y], [x, y]]}
(same order as "spawns"); data/stage/rule_spawn_overrides.json {"<stage>": {"<rule>": [[x, y], [x, y]]}}
wins over the detection.

Usage: python tools/stage_maps.py [--dir data/stage/画像（ナワバリ）-ブキ射程表あり]
"""
from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

import cv2
import numpy as np

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_DIR = ROOT / "data" / "stage" / "画像（ナワバリ）-ブキ射程表あり"
RULE_DIRS = {"nawabari": "ナワバリ", "area": "エリア", "yagura": "ヤグラ", "hoko": "ホコ", "asari": "アサリ"}
TEMPLATE_SRC = "（ナワバリ）ゴンズイ地区.jpg"
TEMPLATE_CENTER = (315, 1291)   # left spawn symbol in that drawing
TEMPLATE_HALF = 52


def imread(p: Path):
    return cv2.imdecode(np.fromfile(str(p), np.uint8), cv2.IMREAD_COLOR)


def stage_names() -> dict[str, str]:
    doc = json.loads((ROOT / "rust" / "refdata" / "stage.json").read_text(encoding="utf-8"))
    rows = doc if isinstance(doc, list) else doc.get("stages", doc)
    out = {}
    for r in rows:
        name = (r.get("name") or {}).get("ja_JP")
        if name:
            out[r["key"]] = name
    return out


def base_name(file: Path) -> tuple[str, str]:
    """('ゴンズイ地区', 'suffix') from '（ナワバリ）ゴンズイ地区　水表記なし.jpg'."""
    s = file.stem
    s = re.sub(r"^（[^）]*）", "", s).strip()
    parts = re.split(r"[　 ]+", s, maxsplit=1)
    return parts[0], (parts[1] if len(parts) > 1 else "")


def variant_rank(suffix: str) -> tuple:
    """Prefer the plain drawing, then combined views ("その1,2", "満潮時,干潮時", "上下層"), and
    never the ones without water marks or with extra annotations unless nothing else exists."""
    s = suffix.replace("　", "").replace(" ", "")
    return (
        any(w in s for w in ("水表記なし", "A3", "秒数表記", "自・敵")),
        s != "" and not ("," in s or "上下層" in s),
        s != "",
        len(s),
    )


def stage_key(names: dict[str, str], base: str) -> str | None:
    key = next((k for k, n in names.items() if n == base), None)
    if key is None:
        norm = lambda s: s.replace("＆", "&").replace("　", "").replace(" ", "")
        key = next((k for k, n in names.items() if norm(n) == norm(base)), None)
    return key


def image_size(f: Path) -> tuple[int, int]:
    from PIL import Image
    with Image.open(f) as im:
        return im.size


def rule_drawings(names: dict[str, str], base_sizes: dict[str, tuple[int, int]]) -> dict[str, dict[str, str]]:
    """{stage key: {rule key: drawing path relative to the project}} for every rule set present.
    Only drawings with the base drawing's size share its framing (a combined A3 sheet such as
    カジキ空港 その1,2 does not), so the others are skipped."""
    out: dict[str, dict[str, list[tuple[str, Path]]]] = {}
    for rule, folder in RULE_DIRS.items():
        d = ROOT / "data" / "stage" / f"画像（{folder}）-ブキ射程表あり"
        for f in sorted(list(d.glob("*.jpg")) + list(d.glob("*.png"))):
            base, suffix = base_name(f)
            key = stage_key(names, base)
            if key and key in base_sizes:
                w, h = image_size(f)
                bw, bh = base_sizes[key]
                if abs(w - bw) <= 8 and abs(h - bh) <= 8:
                    out.setdefault(key, {}).setdefault(rule, []).append((suffix, f))
    return {
        key: {rule: str(sorted(vs, key=lambda v: variant_rank(v[0]))[0][1].relative_to(ROOT)).replace("\\", "/") for rule, vs in rules.items()}
        for key, rules in out.items()
    }


def content_box(gray: np.ndarray) -> list[int]:
    """Bounding box of the stage itself: the largest connected structure of dark lines (the title,
    the range table and the signature are separate, smaller blobs), with a margin."""
    small = cv2.resize(gray, None, fx=0.25, fy=0.25, interpolation=cv2.INTER_AREA)
    ink = (small < 200).astype(np.uint8)
    ink = cv2.dilate(ink, np.ones((9, 9), np.uint8))
    n, lab, stats, _ = cv2.connectedComponentsWithStats(ink)
    if n <= 1:
        return [0, 0, gray.shape[1], gray.shape[0]]
    big = 1 + int(np.argmax(stats[1:, cv2.CC_STAT_AREA]))
    x, y, w, h = stats[big, :4]
    m = 15
    x0, y0 = max(0, x - m) * 4, max(0, y - m) * 4
    x1, y1 = min(small.shape[1], x + w + m) * 4, min(small.shape[0], y + h + m) * 4
    return [int(x0), int(y0), int(x1), int(y1)]


def find_spawns(gray: np.ndarray, tpl: np.ndarray) -> list[tuple[int, int, float]]:
    """Two best, well separated matches of the symbol over a few scales (the drawings are not all
    at the same scale). Scores below ~0.5 are unreliable; see spawn_overrides.json."""
    cands = []
    for sc in (0.75, 0.85, 1.0, 1.15, 1.3):
        t = cv2.resize(tpl, None, fx=sc, fy=sc, interpolation=cv2.INTER_AREA)
        res = cv2.matchTemplate(gray, t, cv2.TM_CCOEFF_NORMED)
        r = res.copy()
        for _ in range(4):
            _, mx, _, loc = cv2.minMaxLoc(r)
            cands.append((float(mx), loc[0] + t.shape[1] // 2, loc[1] + t.shape[0] // 2))
            x0, y0 = max(0, loc[0] - t.shape[1]), max(0, loc[1] - t.shape[0])
            r[y0:loc[1] + t.shape[0], x0:loc[0] + t.shape[1]] = -1
    cands.sort(reverse=True)
    picked: list[tuple[float, int, int]] = []
    for c in cands:
        if all(abs(c[1] - q[1]) > 150 or abs(c[2] - q[2]) > 150 for q in picked):
            picked.append(c)
        if len(picked) == 2:
            break
    peaks = [(x, y, score) for score, x, y in picked]
    peaks.sort(key=lambda p: p[0])
    return peaks


def rule_spawns(gray_tw: np.ndarray, rules: dict, spawns: list, checked: bool) -> tuple[dict, list]:
    """Spawns per rule drawing (see the module docstring); also returns the moves found."""
    out = {"nawabari": [list(map(int, sp)) for sp in spawns]}
    moves = []
    for rule, f in sorted(rules.items()):
        if rule == "nawabari":
            continue
        pts = [list(map(int, sp)) for sp in spawns]
        im = imread(ROOT / f) if checked else None
        if im is not None and im.shape[:2] == gray_tw.shape[:2]:
            g = cv2.cvtColor(im, cv2.COLOR_BGR2GRAY)
            for i, (sx, sy) in enumerate(pts):
                tpl = gray_tw[sy - 55:sy + 55, sx - 55:sx + 55]
                same = g[sy - 55:sy + 55, sx - 55:sx + 55]
                if tpl.shape != (110, 110) or same.shape != (110, 110) or tpl.std() < 5:
                    continue
                s_same = float(cv2.matchTemplate(same, tpl, cv2.TM_CCOEFF_NORMED).max())
                x0, y0 = max(0, sx - 700), max(0, sy - 700)
                r = cv2.matchTemplate(g[y0:sy + 700, x0:sx + 700], tpl, cv2.TM_CCOEFF_NORMED)
                _, mx, _, loc = cv2.minMaxLoc(r)
                bx, by = x0 + loc[0] + 55, y0 + loc[1] + 55
                if mx >= 0.75 and s_same < 0.5 and np.hypot(bx - sx, by - sy) > 12:
                    pts[i] = [int(bx), int(by)]
                    moves.append((rule, i, (sx, sy), (int(bx), int(by)), round(float(mx), 2), round(s_same, 2)))
        out[rule] = pts
    return out, moves


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--dir", default=str(DEFAULT_DIR))
    ap.add_argument("--out", default=str(ROOT / "data" / "stage" / "stages.json"))
    args = ap.parse_args()
    d = Path(args.dir)
    src = imread(d / TEMPLATE_SRC)
    if src is None:
        print(f"template source {TEMPLATE_SRC} not found in {d}", file=sys.stderr)
        return 2
    cx, cy = TEMPLATE_CENTER
    tpl = cv2.cvtColor(src[cy - TEMPLATE_HALF:cy + TEMPLATE_HALF, cx - TEMPLATE_HALF:cx + TEMPLATE_HALF], cv2.COLOR_BGR2GRAY)
    names = stage_names()
    overrides_path = Path(args.dir).parent / "spawn_overrides.json"
    overrides = json.loads(overrides_path.read_text(encoding="utf-8")) if overrides_path.exists() else {}
    rule_over_path = Path(args.dir).parent / "rule_spawn_overrides.json"
    rule_over = json.loads(rule_over_path.read_text(encoding="utf-8")) if rule_over_path.exists() else {}
    by_stage: dict[str, list[tuple[str, Path]]] = {}
    for f in sorted(d.glob("*.jpg")):
        base, suffix = base_name(f)
        key = stage_key(names, base)
        if key is None:
            print(f"  ? no stat.ink stage for {f.name}")
            continue
        by_stage.setdefault(key, []).append((suffix, f))
    stages = []
    for key, variants in sorted(by_stage.items()):
        # the base is an A4 landscape sheet (3508 x ~2480 px); larger sheets combine two drawings
        # (カジキ空港 その1,2, マヒマヒ 満潮時,干潮時, バイガイ亭 上下層) with their own framing
        def a4(f: Path) -> bool:
            w, h = image_size(f)
            return abs(w - 3508) <= 8 and abs(h - 2481) <= 8
        variants.sort(key=lambda v: (not a4(v[1]), variant_rank(v[0])))
        suffix, f = variants[0]
        im = imread(f)
        gray = cv2.cvtColor(im, cv2.COLOR_BGR2GRAY)
        peaks = find_spawns(gray, tpl)
        if key in overrides:
            peaks = [(int(x), int(y), 1.0) for x, y in overrides[key]]
        entry = {
            "key": key,
            "name": names[key],
            "file": str(f.relative_to(ROOT)).replace("\\", "/"),
            "width": int(im.shape[1]),
            "height": int(im.shape[0]),
            "spawns": [[int(p[0]), int(p[1])] for p in peaks],
            "score": [round(p[2], 3) for p in peaks],
            "variants": [str(v[1].relative_to(ROOT)).replace("\\", "/") for v in variants],
            "rules": rule_drawings(names, {key: (int(im.shape[1]), int(im.shape[0]))}).get(key, {}),
            "content": content_box(gray),
        }
        rs, moves = rule_spawns(gray, entry["rules"], entry["spawns"], key in overrides)
        for rule, pts in rule_over.get(key, {}).items():
            rs[rule] = [[int(x), int(y)] for x, y in pts]
        entry["rule_spawns"] = rs
        for rule, i, a, b, sc, s_same in moves:
            src = "override" if rule in rule_over.get(key, {}) else "detected"
            print(f"    {key} {rule}: spawn {i} {a} -> {tuple(rs[rule][i])} ({src}; match {sc}, same spot {s_same})")
        stages.append(entry)
        flag = "" if min(p[2] for p in peaks) >= 0.5 else "  <-- unverified (add to data/stage/spawn_overrides.json)"
        print(f"{key:14s} {names[key]:16s} spawns {entry['spawns']} score {entry['score']}{flag}  ({f.name})")
    Path(args.out).write_text(json.dumps({"stages": stages}, ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"{len(stages)} stages -> {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
