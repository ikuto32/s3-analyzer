"""The message catalogs of the browser app (rust/web/app/locales/<lang>.json: every text a player
sees, by id; the Rust core reads the same files).

  python tools/locales.py check             ids used by the pages and the core that a catalog lacks,
                                            ids only one language has, ids nothing uses (the texts
                                            of rust/refdata/advice.json are kept there, in both
                                            languages: an id of theirs is not missing from a catalog)
  python tools/locales.py merge FILE.json   add or replace texts: {"<id>": {"ja": "...", "en": "..."}}
  python tools/locales.py remove ID [ID...] drop ids from every catalog

The catalogs are kept sorted by id, one text per line.
"""
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
APP = ROOT / "rust" / "web" / "app"
LOCALES = APP / "locales"


def load():
    return {p.stem: json.loads(p.read_text(encoding="utf-8")) for p in sorted(LOCALES.glob("*.json")) if p.stem != "index"}


def save(cats):
    for lang, c in cats.items():
        (LOCALES / f"{lang}.json").write_text(json.dumps(c, ensure_ascii=False, indent=1, sort_keys=True) + "\n", encoding="utf-8", newline="\n")


def used_ids(cats):
    """(ids named in full, prefixes of ids built at run time) in the pages' scripts and the core:
    every quoted text that reads like an id of one of the catalogs' groups (`ui.`, `rv.`, ...)."""
    groups = {i.split(".")[0] for c in cats.values() for i in c if "." in i}
    ids, prefixes = set(), set()
    files = list(APP.glob("*.js")) + list(APP.glob("*.html")) + list((ROOT / "rust" / "src").rglob("*.rs")) + list((ROOT / "rust" / "wasm" / "src").rglob("*.rs"))
    for p in files:
        s = p.read_text(encoding="utf-8")
        # (an id named in a comment line is not a use of it)
        s = re.sub(r"^[ \t]*//.*$", "", s, flags=re.M)
        for m in re.finditer(r'["`]([a-z_]+(?:\.[A-Za-z0-9_]+)+)(\.?)(["`$]|\{)', s):
            name, dot, end = m.group(1), m.group(2), m.group(3)
            if name.split(".")[0] not in groups:
                continue
            if dot or end in "${":
                prefixes.add(name + ".")
            else:
                ids.add(name)
        # "prefix." + key
        for m in re.finditer(r'"([a-z_]+(?:\.[A-Za-z0-9_]+)*\.)"\s*\+', s):
            if m.group(1).split(".")[0] in groups:
                prefixes.add(m.group(1))
        # "group.{key}" (format!) and `group.${key}`: every id of the group is built at run time
        for m in re.finditer(r'["`]([a-z_]+)\.\$?\{', s):
            if m.group(1) in groups:
                prefixes.add(m.group(1) + ".")
    return ids, prefixes


def advice_texts():
    """The ids of the texts kept with the advice data (rust/refdata/advice.json: why a death
    happened, what to do about it), each in Japanese and English
    there, not in the catalogs; and the ids among them that lack one of the two."""
    data = json.loads((ROOT / "rust" / "refdata" / "advice.json").read_text(encoding="utf-8"))
    texts = dict(data.get("texts", {}))
    texts.update({a["id"]: a for a in data.get("advice", [])})
    return set(texts), sorted(i for i, t in texts.items() if not (t.get("ja") or "").strip() or not (t.get("en") or "").strip())


def check():
    cats = load()
    ids, prefixes = used_ids(cats)
    bad = 0
    every = set().union(*[set(c) for c in cats.values()])
    elsewhere, halves = advice_texts()
    if halves:
        bad += len(halves)
        print(f"rust/refdata/advice.json: {len(halves)} texts without Japanese or without English:")
        for i in halves:
            print("   ", i)
    for lang, c in cats.items():
        missing = sorted(i for i in ids if i not in c and i not in elsewhere)
        only = sorted(i for i in every if i not in c)
        if missing:
            bad += len(missing)
            print(f"{lang}: {len(missing)} ids used but not in the catalog:")
            for i in missing:
                print("   ", i)
        if only:
            bad += len(only)
            print(f"{lang}: {len(only)} ids other languages have:")
            for i in only:
                print("   ", i)
    ref = cats.get("ja") or next(iter(cats.values()))
    unused = sorted(i for i in ref if not i.startswith("_") and i not in ids and not any(i.startswith(p) for p in prefixes))
    if unused:
        print(f"{len(unused)} ids nothing seems to use (check before removing):")
        for i in unused:
            print("   ", i)
    # placeholders must agree between languages
    for i in sorted(ref):
        want = set(re.findall(r"\{(\w+)\}", ref[i]))
        for lang, c in cats.items():
            if i in c and set(re.findall(r"\{(\w+)\}", c[i])) != want:
                bad += 1
                print(f"{lang}: {i} has other placeholders than ja ({sorted(want)})")
    print(f"{len(ref)} ids, {len(cats)} languages" + ("" if bad else ": every id used is in every catalog"))
    return 1 if bad else 0


def merge(path):
    cats = load()
    new = json.loads(pathlib.Path(path).read_text(encoding="utf-8"))
    n = 0
    for i, texts in new.items():
        for lang, c in cats.items():
            if lang not in texts:
                raise SystemExit(f"{i}: no text for {lang}")
            if c.get(i) != texts[lang]:
                c[i] = texts[lang]
                n += 1
    save(cats)
    print(f"{len(new)} ids merged ({n} texts changed)")


def remove(ids):
    cats = load()
    for c in cats.values():
        for i in ids:
            c.pop(i, None)
    save(cats)


if __name__ == "__main__":
    cmd = sys.argv[1] if len(sys.argv) > 1 else "check"
    if cmd == "check":
        sys.exit(check())
    elif cmd == "merge":
        merge(sys.argv[2])
    elif cmd == "remove":
        remove(sys.argv[2:])
    else:
        raise SystemExit(__doc__)
