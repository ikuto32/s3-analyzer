"""Download Sunfish(まんぼう)'s ranked-mode stage drawings (image sets, ブキ射程表あり) into data/stage.

Source: https://note.com/sunfish3/n/nc029f8edb031 (スプラトゥーン3 ステージ図面 25ステージまとめ, 2025-07-02 version).
The author: "使い方は自由" / "図面自体正確ではないので参考程度にお使いください".
Each archive is extracted into its own new folder; entries that would land outside it are refused.

usage: python tools/fetch_stage_drawings.py [--dest data/stage] [--tmp DIR]
"""
import argparse
import pathlib
import shutil
import sys
import urllib.request
import zipfile

SETS = {
    "エリア": "https://note.com/api/v2/attachments/download/d6e3b8dbbbfc9f00e7fcf4e00fa1de40",
    "ヤグラ": "https://note.com/api/v2/attachments/download/f9fa23e9d00d16c30a85813e7db3b0c1",
    "ホコ": "https://note.com/api/v2/attachments/download/8620b27b1e5ca4aa8e3c4e5c0da22fb5",
    "アサリ": "https://note.com/api/v2/attachments/download/4d955de6e3eeec2b6909be518a9e10f3",
}


def safe_extract(zf: zipfile.ZipFile, dest: pathlib.Path) -> int:
    root = dest.resolve()
    n = 0
    for info in zf.infolist():
        name = info.filename
        # archives made on Japanese Windows may store names in cp932 without the UTF-8 flag
        if not info.flag_bits & 0x800:
            try:
                name = name.encode("cp437").decode("cp932")
            except (UnicodeEncodeError, UnicodeDecodeError):
                pass
        if info.is_dir():
            continue
        leaf = pathlib.PurePosixPath(name.replace("\\", "/")).name
        if not leaf.lower().endswith((".jpg", ".jpeg", ".png")):
            continue
        target = (root / leaf).resolve()
        if target.parent != root:
            raise RuntimeError(f"refusing entry outside the folder: {name}")
        with zf.open(info) as src, open(target, "wb") as dst:
            shutil.copyfileobj(src, dst)
        n += 1
    return n


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dest", default="data/stage")
    ap.add_argument("--tmp", required=True, help="empty folder for the downloaded archives")
    a = ap.parse_args()
    tmp = pathlib.Path(a.tmp)
    tmp.mkdir(parents=True, exist_ok=True)
    for mode, url in SETS.items():
        folder = pathlib.Path(a.dest) / f"画像（{mode}）-ブキ射程表あり"
        if folder.exists() and any(folder.iterdir()):
            print(f"{mode}: already present ({folder})")
            continue
        zpath = tmp / f"{mode}.zip"
        req = urllib.request.Request(url, headers={"User-Agent": "stage-drawing fetch"})
        with urllib.request.urlopen(req, timeout=120) as r, open(zpath, "wb") as f:
            shutil.copyfileobj(r, f)
        size = zpath.stat().st_size
        if not zipfile.is_zipfile(zpath):
            print(f"{mode}: download is not a zip ({size} bytes)", file=sys.stderr)
            sys.exit(1)
        folder.mkdir(parents=True, exist_ok=False)
        with zipfile.ZipFile(zpath) as zf:
            n = safe_extract(zf, folder)
        print(f"{mode}: {size / 1e6:.1f} MB -> {n} images in {folder}")


if __name__ == "__main__":
    main()
