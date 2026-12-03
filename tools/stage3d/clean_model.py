"""Take the model images that are no gameplay views out of a stage model: map screens (the X map and
the respawn map). Their overlay looks the same in every battle, so they form a cluster of their own
far from the play area, and later map frames localise there with many inliers (カジキ空港 2026-11-10:
6 map images took 17 of 98 ground-truth views). The images are deregistered and their observations
removed (points left with fewer than two observations go with them). The model before cleaning is
kept as colmap/sparse/<model>_unclean.

  python tools/stage3d/clean_model.py --work DIR [--model 0] [--images DIR]
Writes DIR/cleaned.json {"removed": [[name, close, start], ...]}.
"""
import argparse
import json
import pathlib
import shutil
import sys

import cv2

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
from scan_map_open import map_scores, MAP_MIN  # noqa: E402


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--work", required=True)
    ap.add_argument("--model", default="0")
    ap.add_argument("--images", help="model images (default DIR/images)")
    a = ap.parse_args()
    import pycolmap

    work = pathlib.Path(a.work)
    sp = work / "colmap" / "sparse" / a.model
    images = pathlib.Path(a.images) if a.images else work / "images"
    rec = pycolmap.Reconstruction(str(sp))
    removed = []
    for img in list(rec.images.values()):
        if not img.has_pose:
            continue
        im = cv2.imread(str(images / img.name), cv2.IMREAD_GRAYSCALE)
        if im is None:
            continue
        c, s = map_scores(im)
        if c >= MAP_MIN or s >= MAP_MIN:
            removed.append((img.image_id, img.frame_id, img.name, round(float(c), 3), round(float(s), 3)))
    if removed:
        backup = sp.parent / f"{a.model}_unclean"
        if not backup.exists():
            shutil.copytree(sp, backup)
        n_pts = rec.num_points3D()
        for image_id, frame_id, name, c, s in removed:
            img = rec.images[image_id]
            for idx, p2 in enumerate(img.points2D):
                if p2.has_point3D():
                    rec.delete_observation(image_id, idx)
            rec.deregister_frame(frame_id)
        rec.write(str(sp))
        print(f"removed {len(removed)} map-screen images and {n_pts - rec.num_points3D()} points they alone held; "
              f"{rec.num_reg_images()} images, {rec.num_points3D()} points left")
    else:
        print("no map-screen images")
    json.dump({"removed": [[n, c, s] for _, _, n, c, s in removed]}, open(work / "cleaned.json", "w", encoding="utf-8"), indent=0)


if __name__ == "__main__":
    main()
