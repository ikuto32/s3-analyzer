"""The lobby's panels after a battle, read by the analysis, against the player's own stat.ink export:
the awards ("バトル No.1": compared as a set, the order on screen is not stat.ink's) and the X Match /
Anarchy (Series) challenge after the battle (wins and losses so far).

  python tools/post_battle_check.py DIR_OR_FILE [DIR_OR_FILE ...] [--list]

Each analysed session is lined up with the export as tools/accuracy.py does (one clock offset per
session). Needs data/statink/mine.json from `s3 stats import --mine` (2026-11-28 or later: the
challenge counts).

Counted per battle matched with stat.ink:
  awards   all of the battle's awards read and nothing else / read but differ / not read
  award    every award stat.ink has: read / missed; every award read that stat.ink does not have
  challenge  stat.ink has one: read the same / read differently / not read; stat.ink has none but
             one was read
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

AWARDS = {a["key"]: a["name"]["ja_JP"] for a in json.load(open(ROOT / "rust" / "refdata" / "award.json", encoding="utf-8"))}


def files(args):
    out = []
    for a in args:
        p = pathlib.Path(a)
        out += sorted(p.glob("*.json")) if p.is_dir() else [p]
    return [p for p in out if not p.name.endswith(".meta.json")]


def pairs(path, mine_all):
    import datetime
    d = json.load(open(path, encoding="utf-8"))
    bs = d.get("battles") or []
    key = acc.session_key(path)
    date = acc.session_date(key)
    if date is None:
        return key, None
    lo = (date - datetime.timedelta(days=1)).replace(tzinfo=datetime.timezone.utc).timestamp()
    hi = (date + datetime.timedelta(days=2)).replace(tzinfo=datetime.timezone.utc).timestamp()
    mine = [m for m in mine_all if lo <= m["start"] <= hi]
    off, votes = sg.session_offset(bs, mine)
    if off is None or votes < 3:
        return key, None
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
    return key, out


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    ap = argparse.ArgumentParser()
    ap.add_argument("paths", nargs="+")
    ap.add_argument("--list", action="store_true", help="print every battle that differs")
    a = ap.parse_args()
    mine_all = json.load(open(acc.STATINK / "mine.json", encoding="utf-8"))
    c = collections.Counter(dict.fromkeys(["battles", "aw_same", "aw_diff", "aw_none", "aw_true", "aw_hit", "aw_extra",
                       "ch_true", "ch_same", "ch_diff", "ch_none", "ch_spurious", "ch_done_same"], 0))
    for p in files(a.paths):
        key, ps = pairs(p, mine_all)
        if ps is None:
            print(f"{key}: not lined up with stat.ink")
            continue
        for b, m in ps:
            c["battles"] += 1
            want = set(m.get("medals") or [])
            got = [AWARDS.get(k, k) for k in b.get("awards") or []]
            gs = set(got)
            c["aw_true"] += len(want)
            c["aw_hit"] += len(want & gs)
            c["aw_extra"] += len(gs - want)
            if not got and want:
                c["aw_none"] += 1
            elif gs == want:
                c["aw_same"] += 1
            else:
                c["aw_diff"] += 1
            if a.list and gs != want:
                print(f"  {key} #{b['index']} t={b.get('t_result')}: awards read {got} stat.ink {sorted(want)}")
            ch = b.get("challenge")
            tw, tl = m.get("challenge_win"), m.get("challenge_lose")
            if tw is not None:
                c["ch_true"] += 1
                lob = m["lobby"]
                c[f"ch_{lob}"] += 1
                if ch is not None and (ch["wins"], ch["losses"]) == (tw, tl):
                    c[f"ch_{lob}_same"] += 1
                if ch is None:
                    c["ch_none"] += 1
                elif (ch["wins"], ch["losses"]) == (tw, tl):
                    c["ch_same"] += 1
                    c["ch_done_same"] += bool(ch.get("done"))
                else:
                    c["ch_diff"] += 1
                if a.list and (ch is None or (ch["wins"], ch["losses"]) != (tw, tl)):
                    print(f"  {key} #{b['index']} t={b.get('t_result')} {m['lobby']} {m['result']}: challenge read {ch} stat.ink {tw}-{tl}")
            elif ch is not None:
                c["ch_spurious"] += 1
                if a.list:
                    print(f"  {key} #{b['index']} t={b.get('t_result')} {m['lobby']}: challenge read {ch}, stat.ink has none")
    n = c["battles"]
    print(f"battles matched with stat.ink: {n}")
    if n:
        print(f"awards: same set {c['aw_same']}/{n}, differ {c['aw_diff']}, not read {c['aw_none']}")
        print(f"  each award: read {c['aw_hit']}/{c['aw_true']}, read but not stat.ink's {c['aw_extra']}")
    if c["ch_true"]:
        print(f"challenge: same {c['ch_same']}/{c['ch_true']} (of them the panel that ends one {c['ch_done_same']}), "
              f"differ {c['ch_diff']}, not read {c['ch_none']}; read where stat.ink has none {c['ch_spurious']}")
        for lob in ("xmatch", "bankara_challenge"):
            if c.get(f"ch_{lob}"):
                print(f"  {lob}: same {c.get(f'ch_{lob}_same', 0)}/{c[f'ch_{lob}']}")


if __name__ == "__main__":
    main()
