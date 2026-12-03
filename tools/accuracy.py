"""How often an analysis gets each number right, against the player's own stat.ink export.

The export (data/statink/mine.json + mine.bin, made by `s3 stats import`) has every battle's rule,
stage, result, counts and all eight players' numbers. Each analysed session is lined up with it as
tools/scoreboard_gt.py does (one clock offset per session, voted from battles of the same rule and
stage), then every matched battle is compared field by field:

  python tools/accuracy.py DIR_OR_FILE [DIR_OR_FILE ...] [--sessions KEY,KEY] [--json OUT]

Fields: rule, stage, result, knockout; the player's kills+assists, deaths, specials and turf from the
result scoreboard (sb_*) and the same counted on the HUD during the battle (hud_*: the kill feed, the
splat banner / icons, the special gauge); the final counts; the eight weapons on the scoreboard. A
battle stat.ink has but the analysis missed counts as a missed battle.

Every player's icon at the top of the screen (the "squid lamps"): with the icons' players known
(`--slots`, made by tools/slot_players.py from the weapons drawn in the icons), the splats and the
specials counted on each icon are compared with that player's numbers, apart for the player's own
icon, the three teammates and the four opponents: how many player-battles match exactly, the summed
absolute difference and the summed signed difference (read - true). Icons of two players with the
same weapon cannot be told apart: such a pair is compared in the order that differs least.
"""
import argparse
import datetime
import json
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import scoreboard_gt as sg  # noqa: E402

STATINK = ROOT / "data" / "statink"
RANKED = {"area", "yagura", "hoko", "asari"}


def load_mine():
    keys, rec = sg.read_table(STATINK / "mine.bin")
    weapons = keys["weapons"]
    mine = json.load(open(STATINK / "mine.json", encoding="utf-8"))
    for m in mine:
        m["nums"] = None
        if m.get("row_index") is None:
            continue
        r = rec[m["row_index"]]
        nums = []
        for i in range(8):
            p = r["players"][i]
            g = lambda k, bad: None if int(p[k]) == bad else int(p[k])  # noqa: E731
            w = int(p["weapon"])
            nums.append({"weapon": None if w == 65535 else weapons[w], "kill": g("kill", 255), "assist": g("assist", 255),
                         "death": g("death", 255), "special": g("special", 255), "inked": g("inked", 65535)})
        m["nums"] = nums
        # the player: the one marked in the export's player list (the first of the own team otherwise)
        me = next((i for i, p in enumerate(m.get("players") or []) if p.get("me")), 0)
        m["me"] = me if me < 4 else 0
    return mine


def session_key(path):
    """The session key of an analysis file name (full_<key>.json -> <key>)."""
    s = path.stem
    for p in ("full_", "rec_"):
        if s.startswith(p):
            return s[len(p):]
    return s


def session_date(key):
    for fmt in ("%Y_%m_%d", "%Y.%m.%d"):
        try:
            return datetime.datetime.strptime(key[:10], fmt)
        except ValueError:
            pass
    return None


def my_row(sb):
    for side in ("top", "bottom"):
        for r in sb.get(side) or []:
            if r.get("me"):
                return r, side
    return None, None


def compare_battle(b, m, out):
    me = m["nums"][m["me"]]

    def check(field, got, want):
        if want is None:
            return
        f = out.setdefault(field, [0, 0, 0])  # right, wrong, not read
        if got is None:
            f[2] += 1
        elif got == want:
            f[0] += 1
        else:
            f[1] += 1

    check("rule", b.get("rule"), m.get("rule"))
    check("stage", b.get("stage"), m.get("stage"))
    res = b.get("result")
    check("result", res.lower() if isinstance(res, str) else None, m.get("result") if m.get("result") in ("win", "lose") else None)
    if m.get("rule") in RANKED:
        check("knockout", bool(b.get("knockout")) if b.get("knockout") is not None else None, bool(m.get("knockout")))
    sb = b.get("scoreboard") or {}
    row, side = my_row(sb)
    ka = me["kill"] + me["assist"] if me["kill"] is not None and me["assist"] is not None else None
    check("sb_kill_or_assist", row.get("kill_or_assist") if row else None, ka)
    check("sb_death", row.get("death") if row else None, me["death"])
    check("sb_special", row.get("special") if row else None, me["special"])
    check("sb_inked", row.get("inked") if row else None, me["inked"])
    # counted on the HUD during the battle
    check("hud_kill", b.get("my_kills"), me["kill"])
    check("hud_death", b.get("my_deaths"), me["death"])
    check("hud_special", b.get("specials_used"), me["special"])
    # the final counts as the app shows them: the result screen's (judge) when read, else what the
    # HUD showed last (left -> reached). stat.ink keeps 100-0 for a knockout: compared without those
    if m.get("rule") in RANKED and m.get("our_count") is not None and not m.get("knockout"):
        def reached(judge, left):
            if judge is not None:
                return judge
            return 100 - left if left is not None else None
        check("count_ours", reached(b.get("judge_our"), b.get("our_count")), m["our_count"])
        check("count_theirs", reached(b.get("judge_their"), b.get("their_count")), m["their_count"])
        check("count_hud_ours", (100 - b["our_count"]) if b.get("our_count") is not None else None, m["our_count"])
    # every player's icon: splats and specials counted on it
    lamps = SLOTS.get(m["uuid"])
    if lamps and all(p is not None for p in lamps["slots"]):
        compare_lamps(b, m, lamps, out)
        # which own-team icon is the player's
        check("my_slot", b.get("my_slot"), lamps["slots"].index(0) if 0 in lamps["slots"][:4] else None)
    # the app's own pairing of icons and scoreboard rows: in-battle splats against the result's
    if b.get("scoreboard") and b.get("players"):
        f = out.setdefault("players_vs_result", {})
        for p in b["players"]:
            g = "me" if p.get("me") else ("ally" if p["slot"] < 4 else "enemy")
            x = f.setdefault(g, [0, 0, 0, 0])  # icons, paired with a row, deaths equal, specials equal
            x[0] += 1
            r = p.get("result")
            if r is None:
                continue
            x[1] += 1
            x[2] += r.get("death") == p.get("deaths")
            x[3] += r.get("special") == p.get("specials")
    # the eight weapons on the scoreboard
    if row is not None:
        ours = sb.get(side) or []
        theirs = sb.get("bottom" if side == "top" else "top") or []
        mine_w = sorted(w for w in (p["weapon"] for p in m["nums"][0:4]) if w)
        their_w = sorted(w for w in (p["weapon"] for p in m["nums"][4:8]) if w)
        for rows, want in ((ours, mine_w), (theirs, their_w)):
            got = [r.get("weapon") for r in rows]
            f = out.setdefault("sb_weapons", [0, 0, 0])
            pool = list(want)
            for w in got:
                if w is None:
                    f[2] += 1
                elif w in pool:
                    f[0] += 1
                    pool.remove(w)
                else:
                    f[1] += 1


SLOTS = {}
GROUPS = ("me", "ally", "enemy")


def lamp_counts(b):
    """Splats and specials counted on each of the eight icons (own team's 4, then the other team's)."""
    deaths = (b.get("slot_deaths_l") or [None] * 4) + (b.get("slot_deaths_r") or [None] * 4)
    specials = (b.get("sp_used_l") or [None] * 4) + (b.get("sp_used_r") or [None] * 4)
    return deaths, specials


def compare_lamps(b, m, lamps, out):
    deaths, specials = lamp_counts(b)
    slots = lamps["slots"]
    for what, got_all in (("death", deaths), ("special", specials)):
        if all(v is None for v in got_all):
            continue
        got = list(got_all)
        want = [m["nums"][slots[k]][what] for k in range(8)]
        # two players with the same weapon: their icons are compared in the order that differs least
        for i, j in lamps.get("same") or []:
            if None in (got[i], got[j], want[i], want[j]):
                continue
            if abs(got[i] - want[j]) + abs(got[j] - want[i]) < abs(got[i] - want[i]) + abs(got[j] - want[j]):
                want[i], want[j] = want[j], want[i]
        for k in range(8):
            if want[k] is None or got[k] is None:
                continue
            g = "me" if slots[k] == 0 else ("ally" if slots[k] < 4 else "enemy")
            f = out.setdefault("lamp", {}).setdefault(g, {}).setdefault(what, [0, 0, 0, 0, 0, 0])  # n, exact, |d|, d, read, true
            d = got[k] - want[k]
            f[0] += 1
            f[1] += d == 0
            f[2] += abs(d)
            f[3] += d
            f[4] += got[k]
            f[5] += want[k]


def print_lamps(lamp):
    print(f"\n{'icons':10} {'':8} {'players':>8} {'exact':>7} {'exact %':>8} {'sum |d|':>8} {'sum d':>7} {'read':>6} {'true':>6}")
    for g in GROUPS:
        for what in ("death", "special"):
            f = (lamp.get(g) or {}).get(what)
            if not f:
                continue
            n, ex, ad, d, rd, tr = f
            label = {"me": "own icon", "ally": "teammates", "enemy": "opponents"}[g]
            print(f"{label:10} {what:8} {n:8} {ex:7} {ex / max(1, n) * 100:7.1f} % {ad:8} {d:+7} {rd:6} {tr:6}")


def score_file(path, mine_all):
    d = json.load(open(path, encoding="utf-8"))
    bs = d.get("battles") or []
    key = session_key(path)
    date = session_date(key)
    if date is None and bs:
        return None
    lo = (date - datetime.timedelta(days=1)).replace(tzinfo=datetime.timezone.utc).timestamp()
    hi = (date + datetime.timedelta(days=2)).replace(tzinfo=datetime.timezone.utc).timestamp()
    mine = [m for m in mine_all if lo <= m["start"] <= hi and m["nums"]]
    off, votes = sg.session_offset(bs, mine)
    res = {"key": key, "battles": len(bs), "matched": 0, "missed": 0, "fields": {}}
    if off is None or votes < 3:
        res["aligned"] = False
        return res
    res["aligned"] = True
    used = set()
    span = [min((b["t_intro"] for b in bs if b.get("t_intro") is not None), default=0), max((b.get("t_end") or 0 for b in bs), default=0)]
    for b in bs:
        if b.get("t_intro") is None:
            continue
        t = off + b["t_intro"]
        cand = [m for m in mine if abs(m["start"] - t) <= 40 and m["uuid"] not in used]
        if not cand:
            continue
        m = min(cand, key=lambda m: abs(m["start"] - t))
        used.add(m["uuid"])
        res["matched"] += 1
        compare_battle(b, m, res["fields"])
    # stat.ink battles inside the recorded span the analysis did not find
    res["missed"] = sum(1 for m in mine if off + span[0] - 30 <= m["start"] <= off + span[1] and m["uuid"] not in used and m.get("lobby") != "private")
    return res


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("paths", nargs="+")
    ap.add_argument("--sessions")
    ap.add_argument("--json")
    ap.add_argument("--quiet", action="store_true")
    ap.add_argument("--slots", default=str(ROOT / "data" / "accuracy" / "slot_players.json"),
                    help="which player each HUD icon is (tools/slot_players.py)")
    a = ap.parse_args()
    if a.slots and pathlib.Path(a.slots).exists():
        SLOTS.update(json.load(open(a.slots, encoding="utf-8")))
    files = []
    for p in map(pathlib.Path, a.paths):
        files += sorted(p.glob("*.json")) if p.is_dir() else [p]
    if a.sessions:
        want = set(a.sessions.split(","))
        files = [f for f in files if session_key(f) in want]
    mine_all = load_mine()
    total = {"files": 0, "aligned": 0, "battles": 0, "matched": 0, "missed": 0, "fields": {}}
    per = []
    for f in files:
        r = score_file(f, mine_all)
        if r is None:
            continue
        per.append(r)
        total["files"] += 1
        total["aligned"] += r["aligned"]
        total["battles"] += r["battles"]
        total["matched"] += r["matched"]
        total["missed"] += r["missed"]
        for k, v in r["fields"].items():
            if k == "players_vs_result":
                for g, x in v.items():
                    t = total["fields"].setdefault(k, {}).setdefault(g, [0] * len(x))
                    for i in range(len(x)):
                        t[i] += x[i]
                continue
            if k == "lamp":
                for g, whats in v.items():
                    for what, f in whats.items():
                        t = total["fields"].setdefault("lamp", {}).setdefault(g, {}).setdefault(what, [0] * len(f))
                        for i in range(len(f)):
                            t[i] += f[i]
                continue
            t = total["fields"].setdefault(k, [0, 0, 0])
            for i in range(3):
                t[i] += v[i]
        if not a.quiet:
            print(f"{r['key']}: {r['matched']}/{r['battles']} battles matched, {r['missed']} missed" + ("" if r["aligned"] else " (not aligned)"))
    print(f"\n{total['files']} files ({total['aligned']} aligned), {total['battles']} battles, {total['matched']} matched with stat.ink, {total['missed']} stat.ink battles not found")
    print(f"{'field':20} {'right':>7} {'wrong':>7} {'unread':>7}   right of read   right of all")
    for k in ["rule", "stage", "result", "knockout", "count_ours", "count_theirs", "count_hud_ours", "sb_kill_or_assist", "sb_death", "sb_special", "sb_inked", "sb_weapons", "hud_kill", "hud_death", "hud_special", "my_slot"]:
        if k not in total["fields"]:
            continue
        r, w, u = total["fields"][k]
        n = r + w + u
        print(f"{k:20} {r:7} {w:7} {u:7}   {r / max(1, r + w) * 100:12.1f} %   {r / max(1, n) * 100:10.1f} %")
    if "lamp" in total["fields"]:
        print_lamps(total["fields"]["lamp"])
    if "players_vs_result" in total["fields"]:
        print("\nin-battle numbers against the result scoreboard (battles with a scoreboard, the app's pairing by weapon)")
        print(f"{'':10} {'players':>8} {'paired':>8} {'deaths =':>9} {'specials =':>11}")
        for g in GROUPS:
            x = total["fields"]["players_vs_result"].get(g)
            if not x:
                continue
            label = {"me": "player", "ally": "teammates", "enemy": "opponents"}[g]
            print(f"{label:10} {x[0]:8} {x[1]:8} {x[2]:5} {x[2] / max(1, x[1]) * 100:3.0f}% {x[3]:6} {x[3] / max(1, x[1]) * 100:3.0f}%")
    if a.json:
        json.dump({"total": total, "sessions": per}, open(a.json, "w", encoding="utf-8"), ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
