"""Export the feature networks used for camera localisation to ONNX for the Rust runtime.

  aliked_dense.onnx  image (1,3,720,1280) float [0,1] -> feature_map (1,128,720,1280), score_map (1,1,720,1280)
  aliked_desc.onnx   feature_map (1,128,720,1280), keypoints (N,2) in [-1,1] -> descriptors (N,128)

Keypoint selection between the two (3x3... NMS on the score map, border removal, top-k, soft-argmax
refinement) is done in Rust, mirroring kornia's DKD. Each export is checked against PyTorch.

usage: python tools/stage3d/export_onnx.py --out data/models/position
"""
import argparse
import pathlib

import numpy as np
import torch


class Dense(torch.nn.Module):
    def __init__(self, m):
        super().__init__()
        self.m = m

    def forward(self, img):
        return self.m.extract_dense_map(img)


class Desc(torch.nn.Module):
    """kornia's SDDH.forward for one image, written without len()/iteration over tensors so that
    the keypoint count stays dynamic in the trace (same arithmetic, checked against kornia)."""

    def __init__(self, m):
        super().__init__()
        self.h = m.desc_head

    def forward(self, x, kpts):
        sd = self.h
        _, c, h, w = x.shape
        xi = x[0]
        wh = torch.tensor([[w - 1, h - 1]], dtype=torch.float32)
        max_offset = max(h, w) / 4.0
        kwh = (kpts / 2 + 0.5) * wh
        ps = sd.kernel_size
        # get_patches(xi, kwh.long(), ps)
        corner = (kwh.long() - ps / 2 + 1).long()
        cx = corner[:, 0].clamp(min=0, max=w - 1 - ps)
        cy = corner[:, 1].clamp(min=0, max=h - 1 - ps)
        corner = torch.stack([cx, cy], 1)
        off = torch.arange(0, ps)
        gx, gy = torch.meshgrid(off, off, indexing="ij")
        patches = torch.stack((gx, gy)).permute(2, 1, 0).unsqueeze(2)
        patches = patches.to(corner) + corner[None, None]
        pts = patches.reshape(-1, 2)
        sampled = xi.permute(1, 2, 0)[pts[:, 1], pts[:, 0]]
        patch = sampled.reshape(ps, ps, -1, c).permute(2, 3, 0, 1)
        offset = sd.offset_conv(patch).clamp(-max_offset, max_offset)
        if sd.mask:
            offset = offset[:, :, 0, 0].reshape(-1, 3, sd.n_pos).permute(0, 2, 1)
            mask_w = torch.sigmoid(offset[:, :, -1])
            offset = offset[:, :, :-1]
        else:
            offset = offset[:, :, 0, 0].reshape(-1, 2, sd.n_pos).permute(0, 2, 1)
            mask_w = None
        pos = kwh.unsqueeze(1) + offset
        pos = 2.0 * pos / wh[None] - 1
        pos = pos.reshape(1, -1, 1, 2)
        feats = torch.nn.functional.grid_sample(xi.unsqueeze(0), pos, mode="bilinear", align_corners=True)
        feats = feats.reshape(c, -1, sd.n_pos, 1).permute(1, 0, 2, 3)
        if mask_w is not None:
            feats = feats * mask_w[:, None, :, None]
        feats = torch.selu(sd.sf_conv(feats)).squeeze(-1)
        if not sd.conv2d:
            d = torch.einsum("ncp,pcd->nd", feats, sd.agg_weights)
        else:
            d = sd.convM(feats.reshape(feats.shape[0], -1)[:, :, None, None]).squeeze(-1).squeeze(-1)
        return torch.nn.functional.normalize(d, p=2.0, dim=1)


class Full(torch.nn.Module):
    """Image -> (keypoints px (K,2), scores (K), descriptors (K,128)), kornia's DKD in threshold mode
    written with fixed K so the whole extractor is one graph and the dense maps stay on the device.
    Rows whose score is <= the threshold (or -1 for non-maxima) are padding: drop them in Rust."""

    def __init__(self, m, k=2048, radius=2):
        super().__init__()
        self.m = m
        self.desc = Desc(m)
        self.k = k
        self.r = radius
        g = torch.linspace(-radius, radius, 2 * radius + 1)
        # kornia's hw_grid: (x, y) offsets of the unfold patch in row-major (dy, dx) order
        gy, gx = torch.meshgrid(g, g, indexing="ij")
        self.register_buffer("grid", torch.stack([gx.reshape(-1), gy.reshape(-1)], 1))

    def forward(self, img):
        fmap, smap = self.m.extract_dense_map(img)
        _, _, h, w = smap.shape
        r = self.r
        ks = 2 * r + 1
        mx = torch.nn.functional.max_pool2d(smap, ks, stride=1, padding=r)
        is_max = smap == mx
        border = torch.zeros_like(smap, dtype=torch.bool)
        border[:, :, r:h - r, r:w - r] = True
        cand = torch.where(is_max & border, smap, torch.full_like(smap, -1.0)).reshape(-1)
        vals, idx = torch.topk(cand, self.k)
        x = idx % w
        y = torch.div(idx, w, rounding_mode="trunc")
        pad = torch.nn.functional.pad(smap, (r, r, r, r))[0, 0]
        dy = torch.arange(-r, r + 1).reshape(-1, 1).expand(ks, ks).reshape(-1)
        dx = torch.arange(-r, r + 1).reshape(1, -1).expand(ks, ks).reshape(-1)
        patch = pad[(y[:, None] + r + dy[None]), (x[:, None] + r + dx[None])]
        mv = patch.max(dim=1, keepdim=True).values
        e = ((patch - mv) / 0.1).exp()
        res = (e @ self.grid) / e.sum(1, keepdim=True)
        kp = torch.stack([x, y], 1).float() + res
        wh = torch.tensor([w - 1, h - 1], dtype=torch.float32)
        kpn = kp / wh * 2 - 1
        # the selection score is the raw maximum (kornia thresholds that, not the refined score)
        d = self.desc(fmap, kpn)
        return kp, vals, d


def main():
    import kornia.feature as KF
    import onnxruntime as ort

    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--opset", type=int, default=18)
    ap.add_argument("--frame", help="a 1280x720 gameplay frame for the comparison")
    a = ap.parse_args()
    out = pathlib.Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    m = KF.ALIKED.from_pretrained("aliked-n16", max_num_keypoints=2048, detection_threshold=0.15, device=torch.device("cpu")).eval()
    img = torch.rand(1, 3, 720, 1280)
    with torch.no_grad():
        fmap, smap = Dense(m)(img)
    torch.onnx.export(Dense(m), (img,), str(out / "aliked_dense.onnx"), input_names=["image"],
                      output_names=["feature_map", "score_map"], opset_version=a.opset, dynamo=False)
    kps = torch.rand(500, 2) * 2 - 1
    with torch.no_grad():
        desc = Desc(m)(fmap, kps)
    torch.onnx.export(Desc(m), (fmap, kps), str(out / "aliked_desc.onnx"), input_names=["feature_map", "keypoints"],
                      output_names=["descriptors"], dynamic_axes={"keypoints": {0: "n"}, "descriptors": {0: "n"}},
                      opset_version=a.opset, dynamo=False)
    s1 = ort.InferenceSession(str(out / "aliked_dense.onnx"), providers=["CPUExecutionProvider"])
    f2, s2 = s1.run(None, {"image": img.numpy()})
    print("dense max abs diff: feature", float(np.abs(f2 - fmap.numpy()).max()), "score", float(np.abs(s2 - smap.numpy()).max()))
    s3 = ort.InferenceSession(str(out / "aliked_desc.onnx"), providers=["CPUExecutionProvider"])
    kps2 = torch.rand(777, 2) * 2 - 1
    with torch.no_grad():
        d_ref = m.desc_head(fmap, [kps2])[0][0].numpy()
        d_mine = Desc(m)(fmap, kps2).numpy()
    print("rewritten head vs kornia max abs diff", float(np.abs(d_mine - d_ref).max()))
    (d2,) = s3.run(None, {"feature_map": fmap.numpy(), "keypoints": kps2.numpy()})
    print("desc max abs diff", float(np.abs(d2 - d_ref).max()), d2.shape)

    # combined extractor, checked against kornia's own forward on a real frame
    full = Full(m).eval()
    if a.frame:
        import cv2
        im = cv2.cvtColor(cv2.imread(a.frame), cv2.COLOR_BGR2RGB)
        img = torch.from_numpy(im).permute(2, 0, 1).float().div(255)[None]
    torch.onnx.export(full, (img,), str(out / "aliked_full.onnx"), input_names=["image"],
                      output_names=["keypoints", "scores", "descriptors"], opset_version=a.opset, dynamo=False)
    with torch.no_grad():
        ref = m(img)[0]
    s4 = ort.InferenceSession(str(out / "aliked_full.onnx"), providers=["CPUExecutionProvider"])
    kp, sc, de = s4.run(None, {"image": img.numpy()})
    keep = sc > 0.15
    kp, de = kp[keep], de[keep]
    rk = ref.keypoints.numpy()
    rd = ref.descriptors.numpy()
    # nearest reference keypoint for every exported one
    dist = np.sqrt(((kp[:, None, :] - rk[None, :, :]) ** 2).sum(-1))
    j = dist.argmin(1)
    near = dist[np.arange(len(kp)), j]
    same = near < 0.05
    print(f"full extractor: {len(kp)} kept vs kornia {len(rk)}; matched {int(same.sum())} within 0.05 px; "
          f"descriptor cos min {float((de[same] * rd[j[same]]).sum(1).min()):.5f}")


if __name__ == "__main__":
    main()
