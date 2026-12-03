"""Export ALIKED (the same weights and arithmetic as export_onnx.py's aliked_full.onnx) for
onnxruntime-web on WebGPU: its deformable convolutions as grid_sample + einsum, its SELU gates as
ReLU/Exp arithmetic.

onnxruntime-web's WebGPU provider has no SELU kernel: every gate copied a full-resolution feature
map to the CPU and back (about 1 s per frame).

kornia's pure-PyTorch deform_conv2d gathers through int64 indices; WebGPU has no 64-bit integers,
so onnxruntime-web ran those nodes on the CPU and copied the feature maps back and forth (1.2-1.5 s
per frame). grid_sample with zero padding and align_corners=True does the same bilinear sampling
(each out-of-range corner contributes zero, as in torchvision) on the GPU.

usage: python tools/stage3d/export_onnx_gpu.py --out data/models/position [--frame frame.png]
  -> aliked_full_gpu.onnx (inputs/outputs as aliked_full.onnx), checked against PyTorch
"""
import argparse
import pathlib
import sys

import numpy as np
import torch
import torch.nn.functional as F

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from export_onnx import Full  # noqa: E402


def deform_conv2d_gs(input, offset, weight, bias=None, stride=(1, 1), padding=(0, 0), dilation=(1, 1), mask=None):
    """torchvision.ops.deform_conv2d for one offset group, groups = 1, via grid_sample."""
    if isinstance(stride, int):
        stride = (stride, stride)
    if isinstance(padding, int):
        padding = (padding, padding)
    if isinstance(dilation, int):
        dilation = (dilation, dilation)
    assert tuple(stride) == (1, 1), "ALIKED's deformable convolutions have stride 1"
    b, c, h, w = input.shape
    cout, cin, kh, kw = weight.shape
    assert cin == c, "groups = 1"
    k = kh * kw
    assert offset.shape[1] == 2 * k, "one offset group"
    pad_h, pad_w = padding
    dil_h, dil_w = dilation
    off = offset.reshape(b, k, 2, h, w)
    off_y, off_x = off[:, :, 0], off[:, :, 1]
    ky = (torch.arange(kh, dtype=input.dtype) * dil_h).repeat_interleave(kw).reshape(1, k, 1, 1)
    kx = (torch.arange(kw, dtype=input.dtype) * dil_w).repeat(kh).reshape(1, k, 1, 1)
    ys = torch.arange(h, dtype=input.dtype).reshape(1, 1, h, 1) - pad_h + ky
    xs = torch.arange(w, dtype=input.dtype).reshape(1, 1, 1, w) - pad_w + kx
    sy = ys + off_y
    sx = xs + off_x
    grid = torch.stack([2.0 * sx / (w - 1) - 1.0, 2.0 * sy / (h - 1) - 1.0], dim=-1)  # b,k,h,w,2
    samp = F.grid_sample(input, grid.reshape(b, k * h, w, 2), mode="bilinear", padding_mode="zeros", align_corners=True)
    samp = samp.reshape(b, c, k, h, w)
    if mask is not None:
        samp = samp * mask.reshape(b, 1, k, h, w)
    out = torch.einsum("bckhw,ock->bohw", samp, weight.reshape(cout, cin, k))
    if bias is not None:
        out = out + bias.reshape(1, -1, 1, 1)
    return out


_SELU_ALPHA = 1.6732632423543772
_SELU_SCALE = 1.0507009873554805


def selu_ops(x, inplace=False):
    """SELU from ops WebGPU has: scale * (relu(x) + alpha * (exp(min(x, 0)) - 1))."""
    return _SELU_SCALE * (torch.relu(x) + _SELU_ALPHA * (torch.exp(torch.clamp(x, max=0.0)) - 1.0))


class SeluOps(torch.nn.Module):
    def forward(self, x):
        return selu_ops(x)


def replace_selu(module):
    for name, child in module.named_children():
        if isinstance(child, torch.nn.SELU):
            setattr(module, name, SeluOps())
        else:
            replace_selu(child)


def main():
    import kornia.feature as KF
    import kornia.feature.aliked.aliked as ka
    import onnxruntime as ort

    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--opset", type=int, default=18)
    ap.add_argument("--frame", help="a 1280x720 gameplay frame for the comparison")
    a = ap.parse_args()
    out = pathlib.Path(a.out)
    m = KF.ALIKED.from_pretrained("aliked-n16", max_num_keypoints=2048, detection_threshold=0.15, device=torch.device("cpu")).eval()
    if a.frame:
        import cv2
        im = cv2.imread(a.frame)[:, :, ::-1].astype(np.float32) / 255.0
        img = torch.from_numpy(np.ascontiguousarray(im.transpose(2, 0, 1)))[None]
    else:
        img = torch.rand(1, 3, 720, 1280)
    full = Full(m).eval()
    with torch.no_grad():
        kp0, s0, d0 = full(img)
    # the same network with the grid_sample deformable convolution and SELU from basic ops
    ka.deform_conv2d = deform_conv2d_gs
    replace_selu(m)
    torch.selu = selu_ops
    torch.nn.functional.selu = selu_ops
    with torch.no_grad():
        kp1, s1, d1 = full(img)
    print("pytorch: keypoints max diff %.2e, scores %.2e, descriptors %.2e" % ((kp0 - kp1).abs().max(), (s0 - s1).abs().max(), (d0 - d1).abs().max()))
    path = out / "aliked_full_gpu.onnx"
    torch.onnx.export(full, (img,), str(path), input_names=["image"], output_names=["keypoints", "scores", "descriptors"],
                      opset_version=a.opset, dynamo=False)
    s = ort.InferenceSession(str(path), providers=["CPUExecutionProvider"])
    kp2, s2, d2 = s.run(None, {"image": img.numpy()})
    keep = s0.numpy() > 0.15
    print("onnx vs pytorch (kept keypoints): keypoints %.2e, scores %.2e, descriptors %.2e" % (
        np.abs(kp2[keep] - kp0.numpy()[keep]).max(), np.abs(s2[keep] - s0.numpy()[keep]).max(), np.abs(d2[keep] - d0.numpy()[keep]).max()))
    print("wrote", path)


if __name__ == "__main__":
    main()
