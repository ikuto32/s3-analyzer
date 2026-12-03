"""Export kornia's LightGlue (ALIKED weights) to ONNX for the Rust runtime.

  lightglue_aliked.onnx  kpts0 (1,N,2), desc0 (1,N,128), kpts1 (1,M,2), desc1 (1,M,128), pixel
                         coordinates of 1280x720 frames -> log_assignment (1,N+1,M+1)

Adaptive depth and point pruning are switched off so the graph is static; matches are the mutual
row/column maxima of the assignment with exp(score) > 0.1 (kornia's filter_matches), done in Rust.

usage: python tools/stage3d/export_lightglue.py --out data/models/position
"""
import argparse
import pathlib

import numpy as np
import torch


class LG(torch.nn.Module):
    def __init__(self, lg):
        super().__init__()
        self.lg = lg

    def forward(self, kpts0, desc0, kpts1, desc1):
        size = torch.tensor([[1280.0, 720.0]])
        out = self.lg({"image0": {"keypoints": kpts0, "descriptors": desc0, "image_size": size},
                       "image1": {"keypoints": kpts1, "descriptors": desc1, "image_size": size}})
        return out["log_assignment"]


def main():
    import kornia.feature as KF
    import onnxruntime as ort

    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--opset", type=int, default=18)
    a = ap.parse_args()
    out = pathlib.Path(a.out)
    lg = KF.LightGlue("aliked", depth_confidence=-1, width_confidence=-1, flash=False).eval()
    m = LG(lg).eval()

    def sample(n, seed):
        g = torch.Generator().manual_seed(seed)
        k = torch.rand(1, n, 2, generator=g) * torch.tensor([1279.0, 719.0])
        d = torch.nn.functional.normalize(torch.randn(1, n, 128, generator=g), dim=-1)
        return k, d

    k0, d0 = sample(600, 1)
    k1, d1 = sample(500, 2)
    n = torch.export.Dim("n", min=2, max=4096)
    mm = torch.export.Dim("m", min=2, max=4096)
    with torch.no_grad():
        prog = torch.onnx.export(m, (k0, d0, k1, d1), input_names=["kpts0", "desc0", "kpts1", "desc1"],
                                 output_names=["log_assignment"],
                                 dynamic_shapes=({1: n}, {1: n}, {1: mm}, {1: mm}),
                                 opset_version=a.opset, dynamo=True)
        prog.save(str(out / "lightglue_aliked.onnx"))
    sess = ort.InferenceSession(str(out / "lightglue_aliked.onnx"), providers=["CPUExecutionProvider"])
    for n, mm, s in [(700, 900, 3), (1500, 1200, 4), (40, 30, 5)]:
        a0, b0 = sample(n, s)
        a1, b1 = sample(mm, s + 10)
        with torch.no_grad():
            ref = m(a0, b0, a1, b1).numpy()
        (got,) = sess.run(None, {"kpts0": a0.numpy(), "desc0": b0.numpy(), "kpts1": a1.numpy(), "desc1": b1.numpy()})
        print(f"N={n} M={mm}: shape {got.shape} max abs diff {float(np.abs(got - ref).max()):.2e}")


if __name__ == "__main__":
    main()
