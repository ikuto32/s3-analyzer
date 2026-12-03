"""Two analyses of the same recordings compared value by value.

    python tools/compare_runs.py RESULTS_A RESULTS_B

RESULTS_A and RESULTS_B are folders of result files with the same names (`full_*.json` of
`s3 analyze` or of rust/web/app/test/analyze.mjs, and the review data `review_*.json` that
analyze.mjs writes with --review). Every value of every battle has to be the same; only the time a
file was written may differ, and in the review data the icons' paths (a site built without the
icons names none). Prints, per file, how many values were compared and the first forty that
differ, and exits 1 when there is a difference.

Used to check that the readers do not depend on the icon files:

    node rust/web/app/test/analyze.mjs <recording> --out on/full_x.json --review on/review_x.json
    S3_NO_ICONS=1 node rust/web/app/test/analyze.mjs <recording> --out off/full_x.json --review off/review_x.json
    python tools/compare_runs.py on off
"""
import glob
import json
import os
import sys

# written when the file is made
VOLATILE = {"created"}


def walk(a, b, path, out, counts, icons_may_differ):
    if isinstance(a, dict) and isinstance(b, dict):
        for k in sorted(set(a) | set(b)):
            if k in VOLATILE and not path:
                continue
            if k == "icon" and icons_may_differ:
                counts["icons"] += a.get(k) != b.get(k)
                continue
            if k not in a or k not in b:
                out.append(("/".join(path + [k]), "only in " + ("A" if k in a else "B")))
                continue
            walk(a[k], b[k], path + [k], out, counts, icons_may_differ)
    elif isinstance(a, list) and isinstance(b, list):
        if len(a) != len(b):
            out.append(("/".join(path), f"{len(a)} and {len(b)} entries"))
            return
        for i, (x, y) in enumerate(zip(a, b)):
            walk(x, y, path + [str(i)], out, counts, icons_may_differ)
    else:
        counts["values"] += 1
        if a != b:
            out.append(("/".join(path), f"{a!r} and {b!r}"))


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    sys.stdout.reconfigure(encoding="utf-8")
    a_dir, b_dir = sys.argv[1], sys.argv[2]
    files = sorted(glob.glob(os.path.join(a_dir, "*.json")))
    if not files:
        sys.exit(f"no result files in {a_dir}")
    total = differences = 0
    for fa in files:
        name = os.path.basename(fa)
        fb = os.path.join(b_dir, name)
        if not os.path.exists(fb):
            print(f"{name}: not in {b_dir}")
            differences += 1
            continue
        with open(fa, encoding="utf-8") as f:
            a = json.load(f)
        with open(fb, encoding="utf-8") as f:
            b = json.load(f)
        review = name.startswith("review_")
        out, counts = [], {"values": 0, "icons": 0}
        walk(a, b, [], out, counts, review)
        note = f" ({counts['icons']} icon paths differ, as they may)" if review else ""
        print(f"{name}: {len(a.get('battles') or [])} battles, {counts['values']} values, {len(out)} differ{note}")
        for path, why in out[:40]:
            print("   ", path, why)
        total += counts["values"]
        differences += len(out)
    print(f"{total} values compared, {differences} differences")
    sys.exit(1 if differences else 0)


if __name__ == "__main__":
    main()
