"""The stat.ink payloads the analyses would send, against the player's own stat.ink export: field by
field, for every battle the two have in common.

  cargo run --release --example payload_check -- --out payloads.jsonl ANALYSES...
  python tools/payload_check.py payloads.jsonl [--list FIELD]

Each analysed session is lined up with the export as tools/accuracy.py does (one clock offset per
session, voted from battles of the same rule and stage). Per field: battles where both have it and
they agree / disagree, where only the payload has it, where only stat.ink has it. Players are
paired within a team by weapon (a weapon two players of a team carry is left out); their gear is
compared slot by slot where the payload has the slot.

Needs data/statink/mine.json and mine.bin from `s3 stats import --mine` (2026-11-28 or later for
the challenge counts).
"""
import argparse
import collections
import json
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import accuracy as acc  # noqa: E402
import scoreboard_gt as sg  # noqa: E402

SCALARS = ["lobby", "rule", "stage", "result", "knockout", "weapon", "rank_in_team", "kill", "assist", "kill_or_assist",
           "death", "special", "inked", "our_team_count", "their_team_count", "x_power_before", "x_power_after",
           "challenge_win", "challenge_lose", "our_team_percent", "their_team_percent"]


def truth(m):
    """The export's battle in the payload's terms."""
    me = m["nums"][m["me"]] if m.get("nums") else {}
    t = {"lobby": m["lobby"], "rule": m["rule"], "stage": m["stage"], "result": m["result"],
         "knockout": None if m["rule"] == "nawabari" else ("yes" if m["knockout"] else "no"),
         "rank_in_team": m.get("rank_in_team"), "our_team_count": m.get("our_count"), "their_team_count": m.get("their_count"),
         "x_power_before": m.get("x_power_before"), "x_power_after": m.get("x_power_after"),
         "challenge_win": m.get("challenge_win"), "challenge_lose": m.get("challenge_lose"),
         "our_team_percent": m.get("our_team_percent"), "their_team_percent": m.get("their_team_percent"),
         "medals": sorted(m.get("medals") or [])}
    if me:
        t.update({"weapon": me["weapon"], "kill": me["kill"], "assist": me["assist"], "death": me["death"], "special": me["special"],
                  "inked": me["inked"]})
        if me["kill"] is not None and me["assist"] is not None:
            t["kill_or_assist"] = me["kill"] + me["assist"]
    return t


def teams(m):
    """The export's players by team: [(weapon, numbers, gear)], the player's team first."""
    out = [[], []]
    ps = m.get("players") or []
    for i, p in enumerate(ps):
        nums = m["nums"][i] if m.get("nums") and i < 8 else {}
        out[0 if p.get("team", 0) == 0 else 1].append((p.get("weapon"), nums, p.get("gear")))
    return out


def same(a, b):
    if isinstance(a, float) or isinstance(b, float):
        return a is not None and b is not None and abs(float(a) - float(b)) < 0.05
    return a == b


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    ap = argparse.ArgumentParser()
    ap.add_argument("payloads")
    ap.add_argument("--list", action="append", default=[], help="print the battles that differ in FIELD")
    a = ap.parse_args()
    mine_all = acc.load_mine()
    by_file = collections.defaultdict(list)
    for line in open(a.payloads, encoding="utf-8"):
        r = json.loads(line)
        by_file[r["file"]].append(r)
    res = collections.defaultdict(lambda: [0, 0, 0, 0])  # agree, differ, payload only, stat.ink only
    gear = collections.defaultdict(lambda: [0, 0])
    pl = collections.defaultdict(lambda: [0, 0])
    matched = unpaired = 0
    # money and rank have no record on stat.ink: each battle's money after it is the next battle's
    # money before it (where the two are next to each other in the recording)
    chain = collections.Counter()
    for name, rows in sorted(by_file.items()):
        rows_sorted = sorted(rows, key=lambda r: r["index"])
        for r0, r1 in zip(rows_sorted, rows_sorted[1:]):
            for f in ("cash", "level"):
                x, y = r0["payload"].get(f + "_after"), r1["payload"].get(f + "_before")
                if x is not None and y is not None and r1["index"] == r0["index"] + 1:
                    chain[f + (" agree" if x == y else " differ")] += 1
        key = acc.session_key(pathlib.Path(name))
        date = acc.session_date(key)
        if date is None:
            continue
        import datetime
        lo = (date - datetime.timedelta(days=1)).replace(tzinfo=datetime.timezone.utc).timestamp()
        hi = (date + datetime.timedelta(days=2)).replace(tzinfo=datetime.timezone.utc).timestamp()
        mine = [m for m in mine_all if lo <= m["start"] <= hi]
        bs = [{"t_intro": r["t_intro"], "rule": r["payload"].get("rule"), "stage": r["payload"].get("stage")} for r in rows]
        off, votes = sg.session_offset(bs, mine)
        if off is None or votes < 3:
            unpaired += len(rows)
            continue
        used = set()
        for r in rows:
            if r["t_intro"] is None:
                unpaired += 1
                continue
            t = off + r["t_intro"]
            cand = [m for m in mine if abs(m["start"] - t) <= 40 and m["uuid"] not in used]
            if not cand:
                unpaired += 1
                continue
            m = min(cand, key=lambda m: abs(m["start"] - t))
            used.add(m["uuid"])
            matched += 1
            p, want = r["payload"], truth(m)
            for f in SCALARS + ["medals"]:
                got = sorted(p["medals"]) if f == "medals" and "medals" in p else p.get(f)
                w = want.get(f)
                if f == "medals" and not w:
                    w = None
                if got is None and w is None:
                    continue
                if got is None:
                    res[f][3] += 1
                elif w is None:
                    res[f][2] += 1
                elif same(got, w):
                    res[f][0] += 1
                else:
                    res[f][1] += 1
                    if f in a.list:
                        print(f"  {key} #{r['index']} {f}: payload {got} stat.ink {w}")
            # players, paired by weapon within the team
            for ti, tk in enumerate(["our_team_players", "their_team_players"]):
                ours = p.get(tk) or []
                theirs = teams(m)[ti]
                for q in ours:
                    w = q.get("weapon")
                    if not w or sum(1 for x in ours if x.get("weapon") == w) != 1:
                        continue
                    hits = [x for x in theirs if x[0] == w]
                    if len(hits) != 1:
                        pl["weapon not in stat.ink's team"][1] += 1
                        continue
                    pl["weapon"][0] += 1
                    _, nums, g = hits[0]
                    for f in ["kill", "assist", "death", "special", "inked"]:
                        if q.get(f) is not None and nums.get(f) is not None:
                            pl[f][0 if q[f] == nums[f] else 1] += 1
                    if q.get("gears") and g:
                        for pi, piece in enumerate(["headgear", "clothing", "shoes"]):
                            x = q["gears"].get(piece)
                            if not x:
                                continue
                            slots = [x.get("primary_ability")] + list(x.get("secondary_abilities") or [])
                            for si, v in enumerate(slots):
                                if v is None or si >= len(g[pi]) or g[pi][si] is None:
                                    continue
                                kind = ("me " if q.get("me") == "yes" else "others ") + ("main" if si == 0 else "sub")
                                gear[kind][0 if v == g[pi][si] else 1] += 1
                                if v != g[pi][si] and "gears" in a.list:
                                    print(f"  {key} #{r['index']} {tk} {w} {piece}[{si}]: payload {v} stat.ink {g[pi][si]}")
    print(f"battles paired with stat.ink: {matched} (not paired: {unpaired})")
    print(f"{'field':16} {'agree':>6} {'differ':>6} {'only sent':>9} {'only stat.ink':>13}")
    for f in SCALARS + ["medals"]:
        x = res[f]
        print(f"{f:16} {x[0]:6} {x[1]:6} {x[2]:9} {x[3]:13}")
    print("money / rank, one battle's after against the next one's before:", dict(sorted(chain.items())))
    print("players paired by weapon:")
    for f, (ok, bad) in pl.items():
        print(f"  {f:28} agree {ok:5}  differ {bad:5}")
    print("gear slots (where the payload has one):")
    for f, (ok, bad) in sorted(gear.items()):
        print(f"  {f:28} agree {ok:5}  differ {bad:5}")


if __name__ == "__main__":
    main()
