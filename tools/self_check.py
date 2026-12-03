"""Analysis files checked against what the same recording shows elsewhere: no stat.ink record needed.

  python tools/self_check.py [-v] DIR [DIR...]

Each DIR holds analyses (`s3 analyze`, the browser's exports) of one player's recordings. What the
reader counted during a battle is compared with the scoreboard of that battle, which the game
itself fills in: the player's deaths and specials (the scoreboard's row of the player), the
player's kills (never more than the row's kills + assists), and every player's deaths counted
from the icons at the top against the rows' deaths, team by team. Also listed: how many battles
have their rule, stage and result, how many scoreboards were read with the player's row, how many
splats have the weapon that did it, how many scoreboard rows have their weapon.

A table per folder (a line per file and the total); with -v every battle that differs.
This is how recordings of other players were checked (README 「ほかのプレイヤーの配信での確認」):
their battles are in no stat.ink export of ours.
"""
import collections
import glob
import json
import os
import sys


def me_row(sb):
    for side in ("top", "bottom"):
        for r in (sb or {}).get(side) or []:
            if r.get("me"):
                return r
    return None


def check(folder):
    rows, odd, total = [], [], collections.Counter()
    for f in sorted(glob.glob(os.path.join(folder, "*.json"))):
        c = collections.Counter()
        name = os.path.splitext(os.path.basename(f))[0]
        for b in json.load(open(f, encoding="utf-8"))["battles"]:
            # (a scoreboard met before any battle of the recording is no battle read)
            if not b.get("t_start"):
                continue
            c["battles"] += 1
            tag = f"{name} #{b['index']} {b.get('rule')}/{b.get('stage')} {b.get('result')}"
            c["known"] += bool(b.get("rule") and b.get("stage"))
            c["result"] += bool(b.get("result"))
            if not b.get("result"):
                odd.append(f"no result: {tag}, {(b.get('t_end') or 0) - b['t_start']:.0f} s")
            sb = b.get("scoreboard") or {}
            me = me_row(sb)
            for x in b.get("deaths") or []:
                c["splats"] += 1
                c["causes"] += bool(x.get("cause"))
            for r in (sb.get("top") or []) + (sb.get("bottom") or []):
                c["rows"] += 1
                c["weapons"] += bool(r.get("weapon"))
            if not me:
                continue
            c["me"] += 1
            for key, counted, shown in (("deaths", b.get("my_deaths"), me.get("death")), ("specials", b.get("specials_used"), me.get("special"))):
                # (a number no battle has is a row misread, not a count to compare with)
                if shown is None or shown > 30:
                    continue
                c[key + "_n"] += 1
                c[key + "_ok"] += counted == shown
                c[key + "_over"] += (counted or 0) > shown
                if counted != shown:
                    odd.append(f"{key}: {tag}: counted {counted}, scoreboard {shown}")
            if me.get("kill_or_assist") is not None:
                c["kills_n"] += 1
                c["kills_ok"] += (b.get("my_kills") or 0) <= me["kill_or_assist"]
            if sb.get("top") and sb.get("bottom") and b.get("slot_deaths_l") and b.get("slot_deaths_r"):
                top_is_ours = any(r.get("me") for r in sb["top"])
                teams = (("ours", sb["top"] if top_is_ours else sb["bottom"], b["slot_deaths_l"]), ("theirs", sb["bottom"] if top_is_ours else sb["top"], b["slot_deaths_r"]))
                for side, shown_rows, slots in teams:
                    if len(shown_rows) == 4 and all(r.get("death") is not None and r["death"] <= 30 for r in shown_rows):
                        shown, counted = sum(r["death"] for r in shown_rows), sum(slots)
                        c[side + "_n"] += 1
                        c[side + "_ok"] += shown == counted
                        c[side + "_shown"] += shown
                        c[side + "_off"] += abs(shown - counted)
        rows.append((name, c))
        total.update(c)
    frac = lambda a, b: f"{a}/{b}" if b else "-"
    print(f"\n== {folder}")
    print("file | battles | rule+stage | result | scoreboards with the player | deaths | specials (over) | kills <= K+A | team deaths ours | theirs | splats with the weapon | rows with the weapon")
    for name, c in rows + [("total", total)]:
        team = lambda s: f"{frac(c[s + '_ok'], c[s + '_n'])} (off {c[s + '_off']} of {c[s + '_shown']})"
        print(" | ".join([name, str(c["battles"]), str(c["known"]), str(c["result"]), str(c["me"]), frac(c["deaths_ok"], c["deaths_n"]), f"{frac(c['specials_ok'], c['specials_n'])} ({c['specials_over']})",
                          frac(c["kills_ok"], c["kills_n"]), team("ours"), team("theirs"), frac(c["causes"], c["splats"]), frac(c["weapons"], c["rows"])]))
    return odd, total


if __name__ == "__main__":
    verbose = "-v" in sys.argv[1:]
    folders = [a for a in sys.argv[1:] if a != "-v"]
    if not folders:
        sys.exit(__doc__)
    everything = collections.Counter()
    for folder in folders:
        odd, total = check(folder)
        everything.update(total)
        if verbose:
            for line in odd:
                print("   ", line)
    if len(folders) > 1:
        c = everything
        print(f"\nall: {c['battles']} battles; rule+stage {c['known']}, result {c['result']}; scoreboards with the player {c['me']}; "
              f"deaths {c['deaths_ok']}/{c['deaths_n']}, specials {c['specials_ok']}/{c['specials_n']} ({c['specials_over']} over), kills <= K+A {c['kills_ok']}/{c['kills_n']}; "
              f"team deaths ours {c['ours_ok']}/{c['ours_n']} (off {c['ours_off']} of {c['ours_shown']}), theirs {c['theirs_ok']}/{c['theirs_n']} (off {c['theirs_off']} of {c['theirs_shown']}); "
              f"splats with the weapon {c['causes']}/{c['splats']}; rows with the weapon {c['weapons']}/{c['rows']}")
