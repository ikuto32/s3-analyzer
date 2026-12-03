"""Joint calibration of a stage model against its drawing: the model -> drawing similarity (scale,
angle, offset) and the camera-to-player distance r, refined from register.py's structure fit with

  * the structure: the model's points seen from above on the drawing's wall lines (chamfer),
  * the spawn: the player (camera + r ahead) at every battle start is on the own spawn,
  * the in-game map: the player positions just before the map was opened (ground truth).

Accuracy is leave-one-out: the error of every ground-truth view is measured with a calibration
fitted without that view. Writes DIR/calibration.json (sim, r) and DIR/accuracy.json.

  python tools/stage3d/calibrate.py --work DIR --stage KEY --battles B.json [...] [--rule R]
"""
import argparse
import glob
import json
import pathlib
import sys

import cv2
import numpy as np
from scipy.optimize import minimize

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from localize import (load_model, cam_center_axes, gravity, ground_basis, expected_scale, stage_mask,  # noqa: E402
                      CAMERA_HEIGHT_SIGMA)
from sfm import battle_of, session_name  # noqa: E402
from mapscreen import screen_to_drawing  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parents[2]
PX_PER_LINE = 77.7
R_PRIOR_LINES = 2.2
# measured with leave-one-out on 6 stages (238 reviewed map views): a 2.5-line tolerance for the battle
# starts and the screen centre as the map's centre of symmetry gave the lowest errors on all of them
START_TOL_LINES = 2.5
CENTER = "screen"
# error grows with the time between the localised frame and the map opening (the player moves):
# median 0.66 lines at 0.3 s (111 views), 1.1 at 0.6 s, 1.5 at 0.9 s, 1.8 at 1.3 s, 4.7 at 1.8 s
GAP_MAX = 0.6
# the player can only be on the stage: the share of model images whose player position falls outside the
# stage outline (in lines, capped) is a cost, weighted like this many ground-truth views
CONTAIN_WEIGHT = 50.0
CONTAIN_CAP_LINES = 3.0
# ground truth farther than this from the own spawn is reported on its own: most map views are opened
# on or near the own spawn after a respawn, where even a collapsed model scores well
FAR_LINES = 4.0
LAUNCH_PX = 20.0
# survey stops (survey.py): frames within this of the position at the map opening are the still part
STILL_LINES = 1.0
# a survey point counts like this many battle map views in the fit (all its still frames together)
SURVEY_WEIGHT = 1.0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--work", required=True)
    ap.add_argument("--stage", required=True)
    ap.add_argument("--model", default="0")
    ap.add_argument("--rule", default=None)
    ap.add_argument("--battles", action="append", default=[])
    ap.add_argument("--gap-max", type=float, default=GAP_MAX,
                    help="use a ground-truth view only with a localised frame at most this long before the map opened")
    ap.add_argument("--start-tol", type=float, default=START_TOL_LINES,
                    help="battle starts this close to the own spawn (lines) cost nothing: in the countdown the team "
                         "waits on the launch platform behind the spawn marker")
    ap.add_argument("--center", choices=["phase", "screen"], default=CENTER,
                    help="map-screen centre of symmetry: phase correlation (mapscreen.py) or the screen centre")
    ap.add_argument("--dry-run", action="store_true", help="print the fit and its accuracy, write nothing")
    ap.add_argument("--pad-seconds", type=float, default=0.0,
                    help="leave out ground-truth views whose map was opened this soon after GO or a respawn "
                         "(the player is usually still on the launch pad)")
    ap.add_argument("--dump", help="write every view's ground truth, prediction and held-out error to this JSON file")
    ap.add_argument("--survey", action="store_true",
                    help="use the survey stops (`s3 survey scan` and `s3 survey probe`: the still frames around every map view of a survey walk)")
    ap.add_argument("--fit-on", choices=["battle", "survey", "both"], default="both",
                    help="ground truth the fit uses (with --survey); the other set is then all held out")
    ap.add_argument("--survey-probes", help="the survey probes to use (default <work>/survey_probes.json)")
    ap.add_argument("--survey-test", choices=["none", "odd"], default="none",
                    help="odd: the odd-numbered survey stops are a test set (never fitted; their still frames were left "
                         "out of the model images), the even ones are fitted")
    a = ap.parse_args()
    work = pathlib.Path(a.work)
    rec = load_model(work, a.model)
    up, _ = gravity(rec)
    e1, e2 = ground_basis(up)
    reg = json.load(open(work / f"register_model{a.model}.json"))
    S0 = complex(*reg["sim"][0])
    O0 = complex(*reg["sim"][1])
    st = next(s for s in json.load(open(ROOT / "data" / "stage" / "stages.json", encoding="utf-8"))["stages"] if s["key"] == a.stage)
    own_k = int(reg.get("anchor_spawn", 0))

    def rule_spawns(rule):
        # some stages put the spawns elsewhere in ranked modes (stage_maps.py "rule_spawns")
        return np.array((st.get("rule_spawns") or {}).get(rule) or st["spawns"], float)

    spawns = rule_spawns(a.rule)
    battle_rule = {}
    # GO and every respawn of each battle (when the player stands on the launch pad)
    pad_marks = {}
    for bf in a.battles:
        d = json.load(open(bf, encoding="utf-8"))
        for b in d["battles"] if isinstance(d, dict) else d:
            if b.get("stage") == a.stage:
                key = (session_name(b.get("source") or ""), int(b["index"]))
                battle_rule[key] = b.get("rule") or a.rule
                pad_marks[key] = [b.get("t_start")] * bool(b.get("t_start")) + [e["t"] for e in b.get("events", []) if e.get("kind") == "respawn"]

    def since_pad(name, t_map):
        sess, bi = battle_of(name)[:2]
        ms = [t_map - m for m in pad_marks.get((sess, int(bi)), []) if m <= t_map + 0.5]
        return min(ms) if ms else 1e9

    frames = {f["name"]: f for f in json.load(open(work / "frames.json", encoding="utf-8"))}
    poses = {}
    cams = []
    for img in rec.images.values():
        if img.has_pose and img.name in frames:
            c, _, _, z = cam_center_axes(img)
            f = frames[img.name]
            g = np.array([c @ e1, c @ e2])
            # horizontal part of the unit view direction (length cos(pitch)): the camera orbits the
            # player at a fixed distance, so the horizontal offset shrinks when it looks down
            fh = np.array([z @ e1, z @ e2])
            poses[(f["session"], f["battle"], f["t"])] = (g, fh)
            cams.append(g)
    cams = np.array(cams)
    centre = np.median(cams, 0)
    s_exp, h_cam = expected_scale(rec, up, e1, e2)
    if s_exp:
        print(f"camera height {h_cam:.3f} units: expected scale {s_exp:.1f} px/unit")
    # player positions of the model images (camera + r ahead), for the containment term
    PG = np.array([v[0] for v in poses.values()])
    PF = np.array([v[1] for v in poses.values()])
    extent = 2.0 * float(np.percentile(np.linalg.norm(cams - centre, axis=1), 90))

    # structure points (top-down), inside the play area
    P = np.array([p.xyz for p in rec.points3D.values() if p.track.length() >= 4])
    P = np.stack([P @ e1, P @ e2], 1)
    P = P[np.linalg.norm(P - centre, axis=1) < 0.75 * extent]
    if len(P) > 20000:
        P = P[np.random.default_rng(0).choice(len(P), 20000, replace=False)]
    path = ROOT / (st["rules"].get(a.rule, st["file"]) if a.rule else st["file"])
    im = cv2.imdecode(np.fromfile(str(path), np.uint8), cv2.IMREAD_GRAYSCALE)
    k = 0.5
    small = cv2.resize(im, None, fx=k, fy=k, interpolation=cv2.INTER_AREA)
    dist = cv2.distanceTransform(1 - (small < 150).astype(np.uint8), cv2.DIST_L2, 5)
    box_c = st.get("content") or [0, 0, st["width"], st["height"]]
    inside_mask = stage_mask(small, [v * k for v in box_c])
    # distance (drawing px at scale k) from outside pixels to the stage
    out_dist = cv2.distanceTransform((~inside_mask).astype(np.uint8), cv2.DIST_L2, 5)

    def outside_lines(S, O, r):
        z = S * ((PG[:, 0] + r * PF[:, 0]) + 1j * (PG[:, 1] + r * PF[:, 1])) + O
        x = np.round(z.real * k).astype(int)
        y = np.round(z.imag * k).astype(int)
        ok = (x >= 0) & (x < out_dist.shape[1]) & (y >= 0) & (y < out_dist.shape[0])
        d = np.full(len(z), CONTAIN_CAP_LINES)
        d[ok] = np.minimum(out_dist[y[ok], x[ok]] / k / PX_PER_LINE, CONTAIN_CAP_LINES)
        return d

    def chamfer(S, O):
        z = S * (P[:, 0] + 1j * P[:, 1]) + O
        x = np.round(z.real * k).astype(int)
        y = np.round(z.imag * k).astype(int)
        ok = (x >= 0) & (x < dist.shape[1]) & (y >= 0) & (y < dist.shape[0])
        d = np.full(len(P), 20.0)
        d[ok] = np.minimum(dist[y[ok], x[ok]], 20.0)
        return float(d.mean()) / k  # drawing px

    # battle starts: the player is on the own spawn
    starts = []
    for bf in a.battles:
        d = json.load(open(bf, encoding="utf-8"))
        for b in d["battles"] if isinstance(d, dict) else d:
            if b.get("stage") != a.stage or not b.get("t_start"):
                continue
            sess = session_name(b.get("source") or "")
            early = sorted((t, v) for (s_, i, t), v in poses.items() if s_ == sess and i == int(b["index"]) and b["t_start"] + 1.5 <= t <= b["t_start"] + 6)
            if early:
                starts.append((*early[0][1], (sess, int(b["index"])), b.get("rule") or a.rule))

    # ground truth: player position just before the map opened <-> the badge on the drawing
    cal = json.load(open(ROOT / "data" / "position" / "mapscreen" / f"{a.stage}.json"))
    if a.center == "screen":
        cal = {**cal, "center": [639.5, 359.5]}

    def ground_pose(c, R):
        c = np.asarray(c)
        z = np.asarray(R)[2]
        return np.array([c @ e1, c @ e2]), np.array([z @ e1, z @ e2])

    # stages that are not point-symmetric (data/position/mapscreen_overrides.json): the screen centre is
    # a measured drawing point, and the map is mirrored for the other own spawn
    mo = json.load(open(ROOT / "data" / "position" / "mapscreen_overrides.json", encoding="utf-8")).get(a.stage) \
        if (ROOT / "data" / "position" / "mapscreen_overrides.json").exists() else None

    def badge_to_drawing(name, badge, k_):
        sess, bi = battle_of(name)[:2]
        return rule_badge_to_drawing(battle_rule.get((sess, int(bi)), a.rule), badge, k_)

    def rule_badge_to_drawing(rule, badge, k_):
        c = {**cal, "own_spawn": (cal.get("own_spawn_by_rule") or {}).get(rule, cal["own_spawn"])}
        if not mo:
            Ss, Os = screen_to_drawing(c, rule_spawns(rule), k_)
            q = Ss * complex(*badge) + Os
            return np.array([q.real, q.imag])
        sp = rule_spawns(rule)
        a0_, a1_ = complex(*c["own_spawn"]), complex(*c["center"])
        b0_, b1_ = complex(*sp[0]), complex(*mo["center_drawing_own0"])
        Ss = (b1_ - b0_) / (a1_ - a0_)
        q = Ss * (complex(*badge) - a0_) + b0_
        q = np.array([q.real, q.imag])
        if k_ == 1 and mo.get("mirror"):
            # mirrored about the axis between the two spawns
            d = sp[1] - sp[0]
            u = d / np.linalg.norm(d)
            m = (sp[0] + sp[1]) / 2
            q = q - 2 * ((q - m) @ u) * u
        return q

    def gt_entry(name, badge, g_, f_, t_map_):
        # the map turns the stage so the own spawn is bottom left: the badge on the drawing for either
        # own spawn (which one is the battle's own is decided from its start, below)
        sess, bi = battle_of(name)[:2]
        gk = [badge_to_drawing(name, badge, k_) for k_ in (0, 1)]
        return {"name": name, "g": g_, "f": f_, "gt_k": gk, "key": (sess, int(bi)), "t_map": t_map_}
    gts = []
    badge_of = {}
    for gp in sorted(glob.glob(str(ROOT / "data" / "position" / "gt" / "*" / "accepted.json"))):
        for g in json.load(open(gp, encoding="utf-8")):
            if g["stage"] != a.stage:
                continue
            badge_of[g["name"]] = g["badge"]
            sess = battle_of(g["name"])[0]
            cand = [(t, v) for (s_, i, t), v in poses.items() if s_ == sess and i == g["battle"] and g["span"][0] - a.gap_max <= t <= g["span"][0] - 0.3]
            if cand:
                t, v = max(cand, key=lambda x: x[0])
                gts.append(gt_entry(g["name"], g["badge"], v[0], v[1], g["t_map"]))

    # probes (probe.py): exact moments localised on purpose, better than the sparse model frames
    probes_path = work / "probes.json"
    if probes_path.exists():
        pr = json.load(open(probes_path))
        if pr.get("starts"):
            starts = [(*ground_pose(q["center"], q["R"]), (q["session"], int(q["battle"])), battle_rule.get((q["session"], int(q["battle"])), a.rule))
                      for q in pr["starts"]]
        badge, t_map = {}, {}
        for gp in sorted(glob.glob(str(ROOT / "data" / "position" / "gt" / "*" / "accepted.json"))):
            for g in json.load(open(gp, encoding="utf-8")):
                if g["stage"] == a.stage:
                    badge[g["name"]] = g["badge"]
                    t_map[g["name"]] = g["t_map"]
        probed = {}
        for q in pr.get("gt", []):
            if q["name"] in badge and q["gap"] <= a.gap_max + 1e-6:
                g_, f_ = ground_pose(q["center"], q["R"])
                probed[q["name"]] = gt_entry(q["name"], badge[q["name"]], g_, f_, t_map[q["name"]])
                probed[q["name"]]["gap"] = float(q["gap"])
        # probed views replace the model-frame ones; views only the model saw stay
        tried = {q["name"] for q in pr.get("gt", [])}
        gts = list(probed.values()) + [x for x in gts if x["name"] not in tried]
        print(f"probes: {len(pr.get('starts', []))} battle starts, {len(probed)} ground-truth views")
    # the game draws the marker beside the map when the player is on the spawn launch area: such a
    # point lands outside the drawn stage and is no ground truth
    # on the launch platform behind the spawn the game draws the badge on a marker beside the map, not
    # where the player is (ザトウ: 25 views 3.6-6.3 lines off, コンブ: 10 views 3.8-4.1 lines off): a badge
    # more than LAUNCH_PX behind the own spawn icon, away from the screen centre, is no ground truth
    def behind_spawn(name):
        sess, bi = battle_of(name)[:2]
        rule = battle_rule.get((sess, int(bi)), a.rule)
        sp_ = np.array((cal.get("own_spawn_by_rule") or {}).get(rule, cal["own_spawn"]), float)
        u = sp_ - np.array([639.5, 359.5])
        u /= np.linalg.norm(u)
        return float((np.array(badge_of[name], float) - sp_) @ u)
    n_before = len(gts)
    gts = [x for x in gts if behind_spawn(x["name"]) <= LAUNCH_PX]
    if len(gts) < n_before:
        print(f"ground truth on the launch platform (badge behind the own spawn icon): {n_before - len(gts)} dropped")
    box = st.get("content") or [0, 0, st["width"], st["height"]]
    for x in gts:
        x["ok_k"] = [bool(box[0] - 40 <= q[0] <= box[2] + 40 and box[1] - 40 <= q[1] <= box[3] + 40) for q in x["gt_k"]]
    inside = [x for x in gts if any(x["ok_k"])]
    if len(inside) < len(gts):
        print(f"ground truth outside the drawn stage (marker beside the map): {len(gts) - len(inside)} dropped")
    gts = inside
    for x in gts:
        x["since_pad"] = since_pad(x["name"], x["t_map"])
    if a.pad_seconds > 0:
        kept = [x for x in gts if x["since_pad"] >= a.pad_seconds]
        print(f"ground truth within {a.pad_seconds:.1f} s of GO or a respawn (launch pad): {len(gts) - len(kept)} left out")
        gts = kept

    def unpack(x):
        S = np.exp(x[0]) * np.exp(1j * x[1])
        return S, complex(x[2], x[3]), x[4]

    def pos(S, O, r, g, f):
        z = S * complex(*(g + r * f)) + O
        return np.array([z.real, z.imag])

    def pos_many(S, O, r, G, F):
        z = S * ((G[:, 0] + r * F[:, 0]) + 1j * (G[:, 1] + r * F[:, 1])) + O
        return np.stack([z.real, z.imag], 1)

    # survey points (survey.py): the player stood still while the camera turned round them, then opened
    # the map; every localised frame of that stop is one observation of the badge's drawing point
    svs = []
    if a.survey:
        # data/position/survey/<session>/points.json and <work>/survey_probes.json: `s3 survey scan` / `s3 survey probe`
        surveys = lambda st_: [d_ for d_ in (json.load(open(f_, encoding="utf-8")) for f_ in sorted(glob.glob(str(ROOT / "data" / "position" / "survey" / "*" / "points.json")))) if d_["stage"] == st_]
        sp_path = pathlib.Path(a.survey_probes) if a.survey_probes else work / "survey_probes.json"
        meta = {r_["name"]: (d_, r_, i_) for d_ in surveys(a.stage) for i_, r_ in enumerate(d_["points"])}
        for p_ in (json.load(open(sp_path))["points"] if sp_path.exists() else []):
            d_, r_, i_ = meta.get(p_["name"], (None, None, None))
            # the icon's turning centre while the map was open (survey.py centres) is where the player stood
            if r_ is None or r_.get("rejected") or not r_.get("centre") or len(p_["frames"]) < 3:
                continue
            gf = [ground_pose(q["center"], q["R"]) for q in p_["frames"]]
            svs.append({"name": p_["name"], "G": np.array([g_ for g_, _ in gf]), "F": np.array([f_ for _, f_ in gf]),
                        "dt": np.array([abs(q.get("dt", q["t"] - p_["t_open"])) for q in p_["frames"]]),
                        "gt_k": [rule_badge_to_drawing(d_["rule"], r_["centre"], k_) for k_ in (0, 1)],
                        "sel": np.ones(len(gf), bool), "idx": i_})
        print(f"survey: {len(svs)} points with localised frames")

    def select_still(x):
        """The frames of each stop where the player stands where they stood with the map open: within
        STILL_LINES of the median position of the five frames nearest the map view (walking up to the
        stop comes before, walking on after)."""
        S, O, r = unpack(x)
        for v in svs:
            P = pos_many(S, O, r, v["G"], v["F"])
            last = np.median(P[np.argsort(v["dt"])[:5]], 0)
            v["sel"] = np.linalg.norm(P - last, axis=1) <= STILL_LINES * PX_PER_LINE
            if v["sel"].sum() < 3:
                v["sel"] = np.zeros(len(P), bool)
        # the still frames of all points in one array (the cost is evaluated many thousand times)
        if svs:
            SV["G"] = np.concatenate([v["G"][v["sel"]] for v in svs] + [np.zeros((0, 2))])
            SV["F"] = np.concatenate([v["F"][v["sel"]] for v in svs] + [np.zeros((0, 2))])
            SV["pt"] = np.concatenate([np.full(int(v["sel"].sum()), i) for i, v in enumerate(svs)] + [np.zeros(0, int)]).astype(int)
            SV["w"] = np.concatenate([np.full(int(v["sel"].sum()), 1.0 / max(1, int(v["sel"].sum()))) for v in svs] + [np.zeros(0)])
            SV["T"] = [np.array([v["gt_k"][k_] for v in svs])[SV["pt"]] for k_ in (0, 1)]
    SV = {}

    # the own spawn of every battle: the drawing spawn its start lands nearest to. A model folded onto
    # one team's frame has every start on one spawn; a model in stage coordinates on both (then the
    # map, turned for the player's team, is turned back for the other team's battles)
    side = {"of": {}, "default": own_k, "survey": None}

    def assign_sides(x):
        S, O, r = unpack(x)
        of = {}
        for g, f, key, rule in starts:
            sp = rule_spawns(rule)
            of[key] = int(np.argmin(np.linalg.norm(sp - pos(S, O, r, g, f), axis=1)))
        n1 = sum(of.values())
        n0 = len(of) - n1
        # teams are drawn at random, so a model in stage coordinates has about half the starts on each
        # spawn (ナメロウ 19/15, リュウグウ 42/33); a folded model has nearly all on one, the rest
        # localised on the symmetric twin of the spawn (スメーシー 32/7): those battles keep the majority
        if min(n0, n1) < 0.3 * max(1, len(of)):
            k_ = 1 if n1 > n0 else 0
            return {key: k_ for key in of}, k_
        return of, None

    def side_of(key):
        return side["of"].get(key, side["default"])

    def gt_of(v):
        k_ = side_of(v["key"])
        return v["gt_k"][k_] if k_ is not None and v["ok_k"][k_] else None

    def survey_cost(S, O, r, use_s, k_):
        if not len(use_s) or not len(SV.get("pt", [])):
            return 0.0
        inuse = np.zeros(len(svs), bool)
        inuse[list(use_s)] = True
        m = inuse[SV["pt"]]
        e = np.linalg.norm(pos_many(S, O, r, SV["G"][m], SV["F"][m]) - SV["T"][k_][m], axis=1) / (0.75 * PX_PER_LINE)
        return SURVEY_WEIGHT * float(np.sum(SV["w"][m] * np.minimum(e * e, 9.0)))

    def cost(x, use, use_s=()):
        S, O, r = unpack(x)
        c = chamfer(S, O) / 4.0  # ~1 per 4 px of mean wall distance
        if len(use_s):
            # the survey's own spawn (which team the walk was on) is the one that fits best until fixed
            ks = (side["survey"],) if side["survey"] is not None else (0, 1)
            c += min(survey_cost(S, O, r, use_s, k_) for k_ in ks)
        if starts:
            d = [np.linalg.norm(pos(S, O, r, g, f) - rule_spawns(rule)[side_of(key)]) for g, f, key, rule in starts]
            c += (max(0.0, np.median(d) - a.start_tol * PX_PER_LINE) / (0.75 * PX_PER_LINE)) ** 2
        for i in use:
            tgt = gt_of(gts[i])
            if tgt is None:
                continue
            e = np.linalg.norm(pos(S, O, r, gts[i]["g"], gts[i]["f"]) - tgt) / (0.75 * PX_PER_LINE)
            c += min(e * e, 9.0)  # robust: a wrong view cannot pull the fit far
        if x[4] < 0:
            c += 100 * x[4] ** 2
        # the player is on the stage
        c += CONTAIN_WEIGHT * float(np.mean(outside_lines(S, O, x[4]) ** 2))
        # the camera height sets the scale
        if s_exp:
            c += ((x[0] - np.log(s_exp)) / CAMERA_HEIGHT_SIGMA) ** 2
        # the camera distance is a game constant: about 2.2 lines in the stages with most ground truth
        r_lines = x[4] * np.exp(x[0]) / PX_PER_LINE
        c += ((r_lines - R_PRIOR_LINES) / 0.6) ** 2
        return c

    r0 = R_PRIOR_LINES * PX_PER_LINE / abs(S0)
    x0 = np.array([np.log(abs(S0)), np.angle(S0), O0.real, O0.imag, r0])
    side["of"], side["default"] = assign_sides(x0)
    all_idx = list(range(len(gts)))
    all_s = list(range(len(svs)))
    # which ground truth the fit sees; the rest is all held out
    fit_b = all_idx if (a.fit_on in ("battle", "both") or not svs) else []
    fit_s = all_s if a.fit_on in ("survey", "both") else []
    test_s = [i for i in all_s if a.survey_test == "odd" and svs[i]["idx"] % 2 == 1]
    fit_s = [i for i in fit_s if i not in set(test_s)]
    select_still(x0)

    def fit(use, start, use_s=None):
        use_s = fit_s if use_s is None else use_s
        best = None
        for _ in range(3):
            res = minimize(cost, start, args=(use, use_s), method="Powell", options={"xtol": 1e-4, "ftol": 1e-6, "maxfev": 6000})
            if best is None or res.fun < best.fun:
                best = res
            start = res.x
        return best.x

    # the structure-only registration is often 20-40 % off in scale and up to ~20 degrees in angle, and the
    # cost has several local minima: start from a grid around it, each start keeping the image of the
    # battle starts (or of the camera centre) where the registration put it
    if starts:
        # the starts on the registration's own spawn (a model in stage coordinates has starts on both)
        anchor = np.mean([g + r0 * f for g, f, key, _ in starts if side_of(key) == own_k] or [g + r0 * f for g, f, _, _ in starts], 0)
    else:
        anchor = centre
    a0 = complex(*anchor)
    q0 = S0 * a0 + O0
    starts_x = []
    for ds in (-0.4, -0.2, 0.0, 0.2, 0.4):
        for da in np.radians([-20.0, -10.0, 0.0, 10.0, 20.0]):
            starts_x.append((S0 * np.exp(ds) * np.exp(1j * da), q0))
    # a registration made with a wrong scale can be far off in angle too: try the camera-height scale at
    # every angle, keeping the battle starts on the own spawn
    if s_exp:
        q_sp = complex(*rule_spawns(a.rule)[own_k])
        for ds in (-0.15, 0.0, 0.15):
            for ang in np.radians(np.arange(0.0, 360.0, 15.0)):
                starts_x.append((s_exp * np.exp(ds) * np.exp(1j * ang), q_sp if starts else q0))
    cand = []
    for Sg, qg in starts_x:
        Og = qg - Sg * a0
        xg = np.array([np.log(abs(Sg)), np.angle(Sg), Og.real, Og.imag, R_PRIOR_LINES * PX_PER_LINE / abs(Sg)])
        cand.append((cost(xg, fit_b, fit_s), xg))
    cand.sort(key=lambda c_: c_[0])
    best = None
    for _, xg in cand[:10]:
        res = minimize(cost, xg, args=(fit_b, fit_s), method="Powell", options={"xtol": 1e-3, "ftol": 1e-5, "maxfev": 3000})
        if best is None or res.fun < best.fun:
            best = res
    x_all = fit(fit_b, best.x)
    for _ in range(3):
        of, default = assign_sides(x_all)
        sv_prev = [v["sel"].copy() for v in svs]
        select_still(x_all)
        same_sel = all((p_ == v["sel"]).all() for p_, v in zip(sv_prev, svs))
        if of == side["of"] and default == side["default"] and same_sel:
            break
        side["of"], side["default"] = of, default
        x_all = fit(fit_b, x_all)
    if svs:
        S_, O_, r_ = unpack(x_all)
        # the walk starts on the own spawn like a battle, and the map is turned the same way: the battles'
        # own spawn (a model in stage coordinates has none: then the one that fits best)
        side["survey"] = side["default"] if side["default"] is not None else             int(np.argmin([survey_cost(S_, O_, r_, fit_s or all_s, k_) for k_ in (0, 1)]))
        if fit_s:
            x_all = fit(fit_b, x_all)
        print(f"survey: own spawn {side['survey']}, still frames {sum(int(v['sel'].sum()) for v in svs)} "
              f"of {sum(len(v['sel']) for v in svs)}, points with still frames {sum(1 for v in svs if v['sel'].any())}")
    n1 = sum(side["of"].values())
    print(f"own spawn of the battles (from their starts): spawn 0 in {len(side['of']) - n1}, spawn 1 in {n1}"
          + ("" if side["default"] is not None else "; the model is in stage coordinates, views of battles without a start left out"))
    print(f"fit on: {a.fit_on if svs else 'battle'} ({len(fit_b)} battle views, {len(fit_s)} survey points)")
    print(f"multi-start: best of {len(starts_x)} starts (10 refined) at cost {cost(x_all, fit_b, fit_s):.2f} (registration start {cost(fit(fit_b, x0), fit_b, fit_s):.2f})")
    S, O, r = unpack(x_all)
    print(f"{a.stage}: {len(starts)} battle starts, {len(gts)} ground-truth views; structure fit {chamfer(S0, O0):.1f} -> {chamfer(S, O):.1f} px")
    print(f"scale {abs(S0):.1f} -> {abs(S):.1f} px/unit, angle {np.degrees(np.angle(S0)):.1f} -> {np.degrees(np.angle(S)):.1f} deg, "
          f"r = {r:.3f} units = {r * abs(S) / PX_PER_LINE:.2f} lines")
    d_sp = [np.linalg.norm(pos(S, O, r, g, f) - rule_spawns(rule)[side_of(key)]) / PX_PER_LINE for g, f, key, rule in starts]
    if d_sp:
        print(f"battle starts from the own spawn: median {np.median(d_sp):.2f} lines")
    contained = float(np.mean(outside_lines(S, O, r) <= 0.5))
    h_lines = h_cam * abs(S) / PX_PER_LINE if h_cam else None
    print(f"model positions on the stage: {contained:.1%}; camera height " + (f"{h_lines:.2f} lines" if h_lines else "unknown"))
    # held-out error of every view: leave-one-out, or 10-fold when there are many views (each view is
    # still predicted by a fit that did not see it)
    loo = []
    dump = []
    if fit_b:
        folds = [[i] for i in all_idx] if len(all_idx) <= 60 else [all_idx[k::10] for k in range(10)]
    else:
        folds = [all_idx]  # the fit saw no battle view: every one is held out already
    for held in folds:
        xi = fit([j for j in fit_b if j not in set(held)], x_all) if fit_b else x_all
        Si, Oi, ri = unpack(xi)
        for i in held:
            tgt = gt_of(gts[i])
            if tgt is None:
                continue
            pred = pos(Si, Oi, ri, gts[i]["g"], gts[i]["f"])
            e = np.linalg.norm(pred - tgt)
            loo.append(e)
            k_ = side_of(gts[i]["key"])
            rule_ = battle_rule.get(gts[i]["key"], a.rule)
            dump.append({"name": gts[i]["name"], "gt": tgt.tolist(), "pred": pred.tolist(), "own_spawn": int(k_),
                         "pred_fit": pos(S, O, r, gts[i]["g"], gts[i]["f"]).tolist(),
                         "heading_deg": float(np.degrees(np.angle(Si * complex(*gts[i]["f"])))), "gap": float(gts[i].get("gap", -1)),
                         "from_own_spawn_lines": float(np.linalg.norm(tgt - rule_spawns(rule_)[k_]) / PX_PER_LINE),
                         "err_lines": float(e / PX_PER_LINE), "since_pad": float(gts[i]["since_pad"])})
            print(f"  {gts[i]['name']}: held-out error {e / PX_PER_LINE:.2f} lines")
    # held-out error of the survey points: 10-fold over the points when the fit uses them
    sv_err = []
    if svs:
        ok_s = [i for i in all_s if svs[i]["sel"].any()]
        if test_s:
            sfolds = [[i for i in ok_s if i in set(test_s)]]  # the fit never saw them
        else:
            sfolds = [ok_s[k::10] for k in range(10)] if fit_s else [ok_s]
        how = "test stops" if test_s else "10-fold" if fit_s else "fit without them"
        mid = (rule_spawns(a.rule)[0] + rule_spawns(a.rule)[1]) / 2
        mirr = []
        for held in sfolds:
            if not held:
                continue
            xi = fit(fit_b, x_all, [j for j in fit_s if j not in set(held)]) if (fit_s and not test_s) else x_all
            Si, Oi, ri = unpack(xi)
            for i in held:
                v = svs[i]
                P = pos_many(Si, Oi, ri, v["G"][v["sel"]], v["F"][v["sel"]])
                pred = np.median(P, 0)
                tgt = v["gt_k"][side["survey"]]
                e = float(np.linalg.norm(pred - tgt))
                sv_err.append(e)
                # on a point-symmetric stage a model can put the far half onto the near one: the error the
                # prediction would have turned through the stage centre
                mirr.append(float(np.linalg.norm(2 * mid - pred - tgt)))
                dump.append({"name": v["name"], "survey": True, "gt": tgt.tolist(), "pred": pred.tolist(),
                             "own_spawn": side["survey"], "frames": int(v["sel"].sum()),
                             "frame_err_lines": float(np.median(np.linalg.norm(P - tgt, axis=1)) / PX_PER_LINE),
                             "from_own_spawn_lines": float(np.linalg.norm(tgt - rule_spawns(a.rule)[side["survey"]]) / PX_PER_LINE),
                             "err_lines": e / PX_PER_LINE, "mirrored_err_lines": mirr[-1] / PX_PER_LINE})
        if test_s:
            # the fitted stops too, predicted by the fit that saw them (`s3 survey warp` fits a local
            # correction of the mapping on them and tests it on the test stops)
            for i in ok_s:
                if i in set(test_s):
                    continue
                v = svs[i]
                P = pos_many(S, O, r, v["G"][v["sel"]], v["F"][v["sel"]])
                pred = np.median(P, 0)
                tgt = v["gt_k"][side["survey"]]
                dump.append({"name": v["name"], "survey": True, "fit": True, "gt": tgt.tolist(), "pred": pred.tolist(),
                             "own_spawn": side["survey"], "frames": int(v["sel"].sum()),
                             "from_own_spawn_lines": float(np.linalg.norm(tgt - rule_spawns(a.rule)[side["survey"]]) / PX_PER_LINE),
                             "err_lines": float(np.linalg.norm(pred - tgt)) / PX_PER_LINE,
                             "mirrored_err_lines": float(np.linalg.norm(2 * mid - pred - tgt)) / PX_PER_LINE})
        if sv_err:
            se = np.array(sv_err) / PX_PER_LINE
            me = np.array(mirr) / PX_PER_LINE
            print(f"survey points held out ({how}): median {np.median(se):.2f} lines, "
                  f"90th pct {np.percentile(se, 90):.2f} lines (n={len(se)}); nearer when turned through the stage centre: "
                  f"{int(np.sum(me + 2 < se))} (their median {np.median(se[me + 2 < se]) if np.any(me + 2 < se) else 0:.1f} lines)")
    if not a.dump and not a.dry_run:
        a.dump = str(work / "accuracy_views.json")
    if a.dump:
        json.dump({"stage": a.stage, "scale": abs(S), "angle": float(np.degrees(np.angle(S))), "r_lines": float(r * abs(S) / PX_PER_LINE),
                   "centre": ((rule_spawns(a.rule)[0] + rule_spawns(a.rule)[1]) / 2).tolist(),
                   "sim": [[S.real, S.imag], [O.real, O.imag]], "r": float(r), "views": dump}, open(a.dump, "w", encoding="utf-8"), indent=0)
    out = {"sim": [[S.real, S.imag], [O.real, O.imag]], "r": float(r), "anchor_spawn": own_k,
           "start_tol": a.start_tol, "center": a.center}
    if not a.dry_run:
        json.dump(out, open(work / "calibration.json", "w"), indent=1)
    if len(loo):
        loo = np.array(loo)
        acc = {"n": len(loo), "median_px": float(np.median(loo)), "p90_px": float(np.percentile(loo, 90)),
               "median_lines": float(np.median(loo) / PX_PER_LINE), "r": float(r), "folds": "leave-one-out" if len(loo) <= 60 else "10-fold",
               "contained": contained, "camera_height_lines": h_lines}
        if sv_err:
            se = np.array(sv_err) / PX_PER_LINE
            acc["survey"] = {"n": int(len(se)), "median_lines": float(np.median(se)), "p90_lines": float(np.percentile(se, 90)),
                             "fit_on": a.fit_on, "folds": how, "mirrored": int(np.sum(me + 2 < se))}
        if not fit_b:
            acc["folds"] = "held out (fit on the survey)"
        far = np.array([d["err_lines"] for d in dump if d["from_own_spawn_lines"] > FAR_LINES and not d.get("survey")])
        if len(far):
            acc.update({"n_far": int(len(far)), "median_far_lines": float(np.median(far)), "p90_far_lines": float(np.percentile(far, 90))})
            print(f"ground truth farther than {FAR_LINES:.0f} lines from the own spawn: median {np.median(far):.2f} lines, "
                  f"90th pct {np.percentile(far, 90):.2f} lines (n={len(far)})")
        if not a.dry_run:
            json.dump(acc, open(work / "accuracy.json", "w"), indent=1)
        print(f"leave-one-out error: median {acc['median_lines']:.2f} lines, 90th pct {acc['p90_px'] / PX_PER_LINE:.2f} lines (n={len(loo)})")
    else:
        if not a.dry_run:
            (work / "accuracy.json").unlink(missing_ok=True)
        print("no ground truth with a pose: accuracy not measured")


if __name__ == "__main__":
    main()
