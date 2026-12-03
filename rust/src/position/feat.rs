//! Local features for localisation, the parts without the network: the screen regions that never
//! show the stage, keypoints on vivid ink, the selection of a network's keypoints, and the VLAD
//! vector used to retrieve similar model images. Mirrors tools/stage3d/sfm.py exactly; shared by
//! the native extractor (features.rs, ONNX Runtime) and the browser build (onnxruntime-web).

use crate::frame::Frame;

pub const W: usize = 1280;
pub const H: usize = 720;
pub use super::types::DIM;
/// keypoints whose detection score is not above this are padding (kornia's ALIKED threshold mode)
pub const SCORE_TH: f32 = 0.15;

/// Screen regions that never show the stage (1280x720), as in sfm.py MASK_BOXES.
pub const MASK_BOXES: [(usize, usize, usize, usize); 6] = [
    (215, 0, 965, 188),
    (1090, 0, 1270, 145),
    (20, 585, 115, 710),
    (1155, 655, 1280, 720),
    (455, 605, 825, 705),
    (520, 290, 790, 610),
];

pub fn masked(x: f32, y: f32) -> bool {
    let (xi, yi) = (x.max(0.0) as usize, y.max(0.0) as usize);
    MASK_BOXES.iter().any(|&(x0, y0, x1, y1)| xi >= x0 && xi < x1 && yi >= y0 && yi < y1)
}

/// Vivid ink at a keypoint: the 5x5 mean colour is saturated and bright (OpenCV HSV, S > 150, V > 110).
pub fn on_ink(frame: &Frame, x: f32, y: f32) -> bool {
    let (cx, cy) = (x.round() as i64, y.round() as i64);
    let (w, h) = (frame.width as i64, frame.height as i64);
    let mut acc = [0u32; 3];
    let mut n = 0u32;
    for dy in -2..=2 {
        for dx in -2..=2 {
            // OpenCV's default border is reflect-101
            let mut px = cx + dx;
            let mut py = cy + dy;
            if px < 0 { px = -px; }
            if py < 0 { py = -py; }
            if px >= w { px = 2 * w - 2 - px; }
            if py >= h { py = 2 * h - 2 - py; }
            let p = frame.px(px.clamp(0, w - 1) as usize, py.clamp(0, h - 1) as usize);
            acc[0] += p[0] as u32;
            acc[1] += p[1] as u32;
            acc[2] += p[2] as u32;
            n += 1;
        }
    }
    let b = (acc[0] as f32 / n as f32).round();
    let g = (acc[1] as f32 / n as f32).round();
    let r = (acc[2] as f32 / n as f32).round();
    let v = b.max(g).max(r);
    let mn = b.min(g).min(r);
    let s = if v > 0.0 { (255.0 * (v - mn) / v).round() } else { 0.0 };
    s > 150.0 && v > 110.0
}

#[derive(Clone, Debug, Default)]
pub struct Features {
    /// pixel coordinates (x, y), 1280x720 frame
    pub kp: Vec<[f32; 2]>,
    /// L2-normalised descriptors, `DIM` per keypoint
    pub desc: Vec<f32>,
}

impl Features {
    pub fn len(&self) -> usize {
        self.kp.len()
    }
    pub fn is_empty(&self) -> bool {
        self.kp.is_empty()
    }
    pub fn d(&self, i: usize) -> &[f32] {
        &self.desc[i * DIM..(i + 1) * DIM]
    }
}

/// The keypoints a feature network returned (pixel coordinates of the 1280x720 `frame`, scores,
/// `DIM` descriptors each), minus padding, masked screen parts and vivid ink.
pub fn select(frame: &Frame, kp: &[f32], scores: &[f32], desc: &[f32]) -> Features {
    let mut feats = Features::default();
    for i in 0..scores.len() {
        if scores[i] <= SCORE_TH || 2 * i + 1 >= kp.len() || (i + 1) * DIM > desc.len() {
            continue;
        }
        let (x, y) = (kp[2 * i], kp[2 * i + 1]);
        if masked(x, y) || on_ink(frame, x, y) {
            continue;
        }
        feats.kp.push([x, y]);
        feats.desc.extend_from_slice(&desc[i * DIM..(i + 1) * DIM]);
    }
    feats
}

/// A LightGlue match counts when its probability is above this.
pub const MATCH_TH: f32 = 0.1;

/// Matches from LightGlue's log-assignment matrix (`n` x `cols` row-major, `cols` = m + 1 with the
/// dustbin last): pairs that are each other's best, above `MATCH_TH` probability.
pub fn mutual_matches(s: &[f32], n: usize, m: usize, cols: usize) -> Vec<(usize, usize, f32)> {
    let mut row_best = vec![(f32::MIN, 0usize); n];
    let mut col_best = vec![(f32::MIN, 0usize); m];
    for i in 0..n {
        if i * cols + m > s.len() {
            break;
        }
        let row = &s[i * cols..i * cols + m];
        for (j, &v) in row.iter().enumerate() {
            if v > row_best[i].0 {
                row_best[i] = (v, j);
            }
            if v > col_best[j].0 {
                col_best[j] = (v, i);
            }
        }
    }
    let mut out = Vec::new();
    for (i, &(v, j)) in row_best.iter().enumerate() {
        if m > 0 && col_best[j].1 == i {
            let p = v.exp();
            if p > MATCH_TH {
                out.push((i, j, p));
            }
        }
    }
    out
}

/// VLAD over `k` centroids (row-major k x DIM, unit length), as in sfm.py build_vlad: residuals of
/// the normalised descriptors summed per nearest centroid, each block L2-normalised, flattened,
/// signed square root, L2-normalised.
pub fn vlad(feats: &Features, centroids: &[f32], k: usize) -> Vec<f32> {
    let mut v = vec![0f32; k * DIM];
    for i in 0..feats.len() {
        let d = feats.d(i);
        let n = d.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
        let mut best = (f32::MIN, 0usize);
        for c in 0..k {
            let cen = &centroids[c * DIM..(c + 1) * DIM];
            let s: f32 = d.iter().zip(cen).map(|(a, b)| a * b).sum::<f32>() / n;
            if s > best.0 {
                best = (s, c);
            }
        }
        let c = best.1;
        let cen = &centroids[c * DIM..(c + 1) * DIM];
        for j in 0..DIM {
            v[c * DIM + j] += d[j] / n - cen[j];
        }
    }
    for c in 0..k {
        let blk = &mut v[c * DIM..(c + 1) * DIM];
        let n = blk.iter().map(|x| x * x).sum::<f32>().sqrt();
        if n > 1e-12 {
            blk.iter_mut().for_each(|x| *x /= n);
        }
    }
    v.iter_mut().for_each(|x| *x = x.signum() * x.abs().sqrt());
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    v.iter_mut().for_each(|x| *x /= n);
    v
}
