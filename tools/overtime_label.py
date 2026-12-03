"""The shape of the overtime label 延長中! in the timer box, learnt from analysed recordings
(`data/models/hud/overtime_label.json`, read by rust/src/readers/overtime_label.rs).

    python tools/overtime_label.py RESULTS [--out data/models/hud/overtime_label.json]
                                           [--video-dir video] [--sheet check.png]

RESULTS is a folder of analyses with their HUD readings (`full_*.json` of `s3 analyze` or of
rust/web/app/test/analyze.mjs). For every battle whose readings hold overtime, the timer box
(590,32)-(690,72) of the 1280x720 picture is cut twice a second, from 6 s before the first
overtime reading to 14 s after the battle's last reading.

In overtime the box holds 延長中! in orange letters with a dark outline and fills from the bottom
with the colour of the team keeping overtime alive. A full box of a bright colour is neither dark
nor does the text stand out by colour, so the box test and the text readers lose it. What does
not change with the fill is the brightness of the letters against their outline. The pattern is
therefore taken on the letters and the two pixels around them only:

1. the letters: orange pixels that nearly all frames the reader took for overtime share (frames
   whose box has no warm fill),
2. the support: the letters and 2 px around them,
3. the pattern: the mean of the frames' brightness on the support, each frame scaled to zero mean
   and unit deviation; taken first from the reader's overtime frames, then twice more from every
   frame that matches the pattern (which adds the full boxes the reader did not see).

A frame's score is the normalised correlation of its brightness on the support with the pattern.
The tool prints how the scores of all cut frames fall: the label's frames and the other frames
(clock, death camera, the screens after the battle) must lie far apart.
"""
import argparse
import glob
import json
import os
import subprocess
import sys

import numpy as np

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.stdout.reconfigure(encoding="utf-8")
W, H = 100, 40
BOX_X, BOX_Y = 590, 32
MIN_SCORE = 0.5


def cut(video, t0, t1):
    raw = subprocess.run(
        ["ffmpeg", "-v", "error", "-ss", f"{t0:.3f}", "-i", video, "-t", f"{t1 - t0:.3f}", "-vf", f"fps=2,scale=1280:720,crop={W}:{H}:{BOX_X}:{BOX_Y}", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"],
        check=True, capture_output=True,
    ).stdout
    n = len(raw) // (W * H * 3)
    return np.frombuffer(raw[: n * W * H * 3], dtype=np.uint8).reshape(n, H, W, 3)


def dilate(m, r):
    out = np.zeros_like(m)
    for dy in range(-r, r + 1):
        for dx in range(-r, r + 1):
            if dx * dx + dy * dy > r * r + 1:
                continue
            sh = np.zeros_like(m)
            sh[max(0, dy): H + min(0, dy), max(0, dx): W + min(0, dx)] = m[max(0, -dy): H + min(0, -dy), max(0, -dx): W + min(0, -dx)]
            out |= sh
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("results")
    ap.add_argument("--out", default=os.path.join(ROOT, "data", "models", "hud", "overtime_label.json"))
    ap.add_argument("--video-dir", default=os.path.join(ROOT, "video"))
    ap.add_argument("--sheet", help="a picture of the frames nearest to the decision, to look at")
    a = ap.parse_args()

    crops, kinds, names = [], [], []
    for f in sorted(glob.glob(os.path.join(a.results, "full_*.json"))):
        d = json.load(open(f, encoding="utf-8"))
        video = d.get("source") or ""
        if not os.path.isabs(video):
            video = os.path.join(ROOT, video)
        if not os.path.exists(video):
            video = os.path.join(a.video_dir, os.path.basename(d.get("source") or ""))
        if not os.path.exists(video):
            print(f"{os.path.basename(f)}: 録画が見つかりません ({d.get('source')})")
            continue
        n_battles = 0
        for b in d["battles"]:
            rs = b.get("readings") or []
            ot = [r["t"] for r in rs if r.get("overtime")]
            if not ot or b.get("t_end") is None:
                continue
            t0, t1 = ot[0] - 6.0, b["t_end"] + 14.0
            c = cut(video, t0, t1)
            ts = np.array([r["t"] for r in rs])
            for k in range(len(c)):
                t = t0 + (k + 0.5) / 2
                i = int(np.argmin(np.abs(ts - t)))
                # 1: the reader took the frame for overtime, 2: for a clock, 0: it read nothing
                kinds.append((1 if rs[i].get("overtime") else 2) if abs(ts[i] - t) <= 0.15 else 0)
                crops.append(c[k])
                names.append(f"{os.path.basename(f)[5:-5]} #{b['index']} {t:.1f}")
            n_battles += 1
        print(f"{os.path.basename(f)}: 延長戦のある {n_battles} 試合")
    if not crops:
        sys.exit("延長戦の読み取りのある解析がありません")
    crops = np.array(crops).astype(np.float64)
    kinds = np.array(kinds)
    R, G, B = crops[..., 0], crops[..., 1], crops[..., 2]
    luma = 0.299 * R + 0.587 * G + 0.114 * B

    # 1. the letters
    orange = (R >= 160) & (R - B >= 80) & (R - G >= 20)
    area = orange.reshape(len(crops), -1).mean(axis=1)
    clean = (kinds == 1) & (area > 0.10) & (area < 0.26)
    freq = orange[clean].mean(axis=0)
    core, soft = freq >= 0.9, freq >= 0.5
    # 2. the support
    support = dilate(soft, 2)
    # 3. the pattern
    S = luma[:, support]
    Sz = (S - S.mean(axis=1, keepdims=True)) / (S.std(axis=1, keepdims=True) + 1e-6)

    def unit(v):
        v = v - v.mean()
        return v / (np.linalg.norm(v) + 1e-9)

    T = unit(Sz[kinds == 1].mean(axis=0))
    for _ in range(2):
        score = Sz @ T / np.sqrt(S.shape[1])
        T = unit(Sz[score >= 0.6].mean(axis=0))
    score = Sz @ T / np.sqrt(S.shape[1])
    label = score >= MIN_SCORE
    cm = crops[:, core].mean(axis=1)
    print(f"切り出し {len(crops)} 枚 (読み取りが延長戦とした {int((kinds == 1).sum())} 枚、文字だけの {int(clean.sum())} 枚から文字の位置)")
    print(f"文字 {int(core.sum())} 画素、文字とまわり 2 画素 {int(support.sum())} 画素")
    print(f"表示のある枚数 {int(label.sum())} (うち読み取りが見落としていた {int((label & (kinds != 1)).sum())} 枚)")
    print(f"  表示のあるコマの点: 最小 {score[label].min():.2f}、1% 点 {np.quantile(score[label], 0.01):.2f}")
    print(f"  ほかのコマの点    : 最大 {score[~label].max():.2f}、99% 点 {np.quantile(score[~label], 0.99):.2f}")
    print(f"  文字の色 (表示のあるコマ): 赤の最小 {cm[label, 0].min():.0f}、赤-青の最小 {(cm[label, 0] - cm[label, 2]).min():.0f}")

    pattern = np.full((H, W), np.nan)
    pattern[support] = T
    rows = [[None if np.isnan(v) else round(float(v), 5) for v in row] for row in pattern]
    os.makedirs(os.path.dirname(a.out), exist_ok=True)
    with open(a.out, "w", encoding="utf-8") as f:
        json.dump({"width": W, "height": H, "pattern": rows, "core": core.astype(int).tolist(), "frames": int((score >= 0.6).sum())}, f, separators=(",", ":"))
    print(f"書き出し: {a.out} ({os.path.getsize(a.out)} バイト)")

    if a.sheet:
        from PIL import Image, ImageDraw

        order = np.argsort(score)
        sel = [i for i in order if label[i]][:40] + [i for i in order[::-1] if not label[i]][:40]
        cols = 10
        im = Image.new("RGB", (cols * (W * 2 + 4), ((len(sel) + cols - 1) // cols) * (H * 2 + 14)), (40, 40, 40))
        dr = ImageDraw.Draw(im)
        for k, i in enumerate(sel):
            x, y = (k % cols) * (W * 2 + 4), (k // cols) * (H * 2 + 14)
            dr.text((x + 1, y), f"{names[i][-14:]} {score[i]:.2f}", fill=(255, 255, 0))
            im.paste(Image.fromarray(crops[i].astype(np.uint8)).resize((W * 2, H * 2), Image.NEAREST), (x, y + 12))
        im.save(a.sheet)
        print(f"確認用の画像: {a.sheet}")


if __name__ == "__main__":
    main()
