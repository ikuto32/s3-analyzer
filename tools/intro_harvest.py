"""Labelled samples of the intro and scoreboard texts for the glyph reader (`s3 glyphs --fields
FIELD`), cut from the videos of the analysed archive battles (data/battles/full_*.json) and labelled
with that analysis (its OCR readings of the intro and the scoreboard agree far more often than one
crop's OCR does). Written in the format of `s3 analyze --harvest-text` (<run>.jsonl + <run>.bin
with BGR crops).

    python tools/intro_harvest.py data/glyphs/harvest_intro [--field intro_stage] [--per-label 60]
        [--test data/battles/full_X.json --test-crop 1440:810:0:0 --test-out DIR]
        [--test-sessions full_A.json,full_B.json --test-out DIR]
    s3 glyphs --fields intro_stage --harvest data/glyphs/harvest_intro

Fields:
- intro_stage: the intro's stage name, box (1000,650)-(1270,705), 1.5 and 4 s into the intro,
  labelled with the battle's stage.
- objective: the intro's objective line under the rule's title, box (440,445)-(840,490), 1.5 and
  4 s into the intro, labelled with the rule's name (what the reader outputs for it).
- sb_rule_stage: the scoreboard's header "<rule> <stage>", box (548,58)-(790,88), 1 and 3 s after
  the scoreboard came up, labelled "<rule name><stage name>".
Splatfest battles analysed as another rule than ナワバリ/トリカラ are left out of the rule fields.
--crop-of NAME=W:H:X:Y cuts the game's panel out of a recording of the stream layout (e.g.
full_SESSION.json=1440:810:0:0) before scaling it to 1280x720.

Up to --per-label battles of each label (stage, rule, or rule and stage), spread over the sessions,
two frames each, in 1280x720 coordinates after the brightness gain the analyzer gives dimmed
recordings (rust/src/media/levels.rs). --test keeps one analysis out of the samples and cuts its battles
into --test-out (--test-crop: the game's panel in a recording of the stream layout) to check the
font on a session it never saw; --test-sessions keeps several analyses out the same way.
"""
import argparse
import collections
import glob
import json
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

import numpy as np

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.stdout.reconfigure(encoding="utf-8")

stages = {s["key"]: s["name"]["ja_JP"] for s in json.load(open(os.path.join(ROOT, "rust", "refdata", "stage.json"), encoding="utf-8"))}
rules = {s["key"]: s["name"]["ja_JP"] for s in json.load(open(os.path.join(ROOT, "rust", "refdata", "rule.json"), encoding="utf-8"))}

# field -> (box, the battle's time key, offsets after it, the label of a battle or None)
FIELDS = {
    "intro_stage": ((1000, 650, 1270, 705), "t_intro", (1.5, 4.0), lambda b: stages.get(b.get("stage"))),
    "objective": ((440, 445, 840, 490), "t_intro", (1.5, 4.0), lambda b: rules.get(b.get("rule"))),
    "sb_rule_stage": ((548, 58, 790, 88), "t_scoreboard", (1.0, 3.0), lambda b: (rules[b["rule"]] + stages[b["stage"]]) if b.get("rule") in rules and b.get("stage") in stages else None),
}
FIELD = "intro_stage"
BOX, WHEN, OFFSETS, LABEL = FIELDS[FIELD]


def white_level(f):
    """levels.rs white_level: luma of the brightest 0.1 % on every 4th pixel and row."""
    g = f[::4, ::4].astype(np.uint32)
    luma = (g[..., 2] * 77 + g[..., 1] * 150 + g[..., 0] * 29) >> 8
    hist = np.bincount(luma.ravel(), minlength=256)
    k = max(1, int(np.ceil(luma.size * 0.001)))
    acc = 0
    for v in range(255, -1, -1):
        acc += hist[v]
        if acc >= k:
            return float(v)
    return 0.0


def gain_for(white):
    """levels.rs gain_for."""
    if white >= 238.0 or white < 60.0:
        return 1.0
    return min(250.0 / white, 2.2)


def frame(video, t, crop):
    vf = (f"crop={crop}," if crop else "") + "scale=1280:720"
    cmd = ["ffmpeg", "-hide_banner", "-loglevel", "error", "-ss", f"{t:.3f}", "-i", video, "-frames:v", "1", "-vf", vf, "-f", "rawvideo", "-pix_fmt", "bgr24", "-"]
    p = subprocess.run(cmd, capture_output=True, creationflags=getattr(subprocess, "BELOW_NORMAL_PRIORITY_CLASS", 0))
    if p.returncode != 0 or len(p.stdout) != 1280 * 720 * 3:
        return None
    f = np.frombuffer(p.stdout, dtype=np.uint8).reshape(720, 1280, 3)
    g = gain_for(white_level(f))
    c = f[BOX[1]:BOX[3], BOX[0]:BOX[2]]
    if g != 1.0:
        lut = np.minimum(255, np.round(np.arange(256) * g)).astype(np.uint8)
        c = lut[c]
    return np.ascontiguousarray(c), g


CROP_OF = {}


def battles(files):
    out = []
    for f in files:
        d = json.load(open(f, encoding="utf-8"))
        video = d.get("source") or ""
        if not os.path.isabs(video):
            video = os.path.join(ROOT, video)
        if not os.path.exists(video):
            print("no video:", f, video)
            continue
        crop = CROP_OF.get(os.path.basename(f))
        for b in d["battles"]:
            # a Splatfest battle is ナワバリ (トリカラ): another rule there is the analysis' misreading
            if FIELD != "intro_stage" and (b.get("lobby") or "").startswith("splatfest") and b.get("rule") not in ("nawabari", "tricolor"):
                continue
            label = LABEL(b)
            if b.get(WHEN) is not None and label:
                out.append((os.path.basename(f)[5:-5], video, b["index"], b[WHEN], label, crop))
    return out


def write(dir_, run, items):
    os.makedirs(dir_, exist_ok=True)
    with open(os.path.join(dir_, run + ".bin"), "wb") as bin_, open(os.path.join(dir_, run + ".jsonl"), "w", encoding="utf-8") as idx:
        off = 0
        for label, crop in items:
            h, w = crop.shape[:2]
            idx.write(json.dumps({"field": FIELD, "text": label, "score": 1.0, "width": w, "height": h, "offset": off}, ensure_ascii=False) + "\n")
            bin_.write(crop.tobytes())
            off += crop.nbytes


def harvest(sel, crop, out_dir, run_of):
    jobs = [(s, v, i, t + o, st, c) for (s, v, i, t, st, c) in sel for o in OFFSETS]
    with ThreadPoolExecutor(4) as ex:
        res = list(ex.map(lambda j: frame(j[1], j[3], j[5] or crop), jobs))
    runs = collections.defaultdict(list)
    gains = collections.Counter()
    for j, r in zip(jobs, res):
        if r is None:
            continue
        c, g = r
        gains[round(g, 2)] += 1
        runs[run_of(j)].append((j[4], c))
    for run, items in runs.items():
        write(out_dir, run, items)
    print(f"{sum(len(v) for v in runs.values())} crops of {len(jobs)} in {len(runs)} runs -> {out_dir}; gains {dict(gains)}")


def main():
    global FIELD, BOX, WHEN, OFFSETS, LABEL
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--field", default="intro_stage", choices=sorted(FIELDS))
    ap.add_argument("--per-label", "--per-stage", dest="per_label", type=int, default=60)
    ap.add_argument("--test", help="an analysis whose battles are kept out of the samples and cut into --test-out")
    ap.add_argument("--test-crop", help="ffmpeg crop of the game panel in that video, e.g. 1440:810:0:0")
    ap.add_argument("--test-sessions", help="comma-separated analysis file names (full_X.json) kept out of the samples and cut into --test-out")
    ap.add_argument("--test-out")
    ap.add_argument("--crop-of", action="append", default=[], help="NAME=W:H:X:Y: the game's panel in the recording of analysis NAME (full_X.json), e.g. a recorded stream layout")
    a = ap.parse_args()
    for c in a.crop_of:
        k, v = c.split("=", 1)
        CROP_OF[k] = v
    FIELD = a.field
    BOX, WHEN, OFFSETS, LABEL = FIELDS[FIELD]
    prefix = {"intro_stage": "intro", "objective": "objective", "sb_rule_stage": "sbrule"}[FIELD]
    skip = {"full_1080p_part.json", "full_720p.json"}
    if a.test:
        skip.add(os.path.basename(a.test))
    held = [h.strip() for h in (a.test_sessions or "").split(",") if h.strip()]
    skip.update(held)
    files = [f for f in sorted(glob.glob(os.path.join(ROOT, "data", "battles", "full_*.json"))) if os.path.basename(f) not in skip]
    # an even share of each label's battles over the sessions (round robin)
    by_label = collections.defaultdict(lambda: collections.defaultdict(list))
    for b in battles(files):
        by_label[b[4]][b[0]].append(b)
    sel = []
    for lab, sess in sorted(by_label.items()):
        queues = [list(v) for _, v in sorted(sess.items())]
        picked = []
        while len(picked) < a.per_label and any(queues):
            for q in queues:
                if q and len(picked) < a.per_label:
                    picked.append(q.pop(0))
        sel += picked
        print(f"{lab}: {len(picked)} of {sum(len(v) for v in sess.values())} battles from {len(sess)} sessions")
    harvest(sel, None, a.out, lambda j: prefix + "_" + j[0])
    if a.test:
        harvest(battles([a.test]), a.test_crop, a.test_out, lambda j: prefix + "test_" + j[0])
    if held:
        harvest(battles([os.path.join(ROOT, "data", "battles", h) for h in held]), None, a.test_out, lambda j: prefix + "test_" + j[0])

main()
