//! Refining a localised camera pose against a Gaussian-splat model of the stage: render the view at
//! the pose, match the frame's features to the render's (LightGlue), give each matched render pixel
//! its 3D point through the rendered depth, and solve the pose again (P3P RANSAC). The sparse model
//! only has 3D points where reconstruction triangulated them; the render has one under every pixel
//! and is drawn from the pose being corrected, so the matches are between two nearly equal views.

use anyhow::Result;

use super::feat::Features;
use super::features::Extractor;
use super::matcher::LightGlue;
use super::pnp::{ransac_pnp, Camera, Pose, M3, V3};
use super::splat::{Render, Splats};

/// What a refinement did.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct RefineInfo {
    /// frame keypoints matched to the render
    pub matches: usize,
    /// of those, with a usable depth
    pub with_depth: usize,
    pub inliers: usize,
}

pub struct Refiner {
    pub splats: Splats,
    pub cam: Camera,
    pub width: usize,
    pub height: usize,
    /// a matched render pixel needs at least this coverage to be lifted to 3D
    pub min_alpha: f32,
    /// and at most this relative depth change to its neighbours 2 px away (no edges)
    pub max_depth_step: f32,
    /// LightGlue match probability
    pub min_prob: f32,
    pub ransac_px: f64,
    pub min_inliers: usize,
}

impl Refiner {
    pub fn new(splats: Splats, cam: Camera) -> Refiner {
        Refiner { splats, cam, width: 1280, height: 720, min_alpha: 0.97, max_depth_step: 0.03, min_prob: 0.2, ransac_px: 4.0, min_inliers: 40 }
    }

    pub fn render(&self, pose: &Pose) -> Render {
        self.splats.render(&self.cam, self.width, self.height, &pose.r, &pose.t)
    }

    /// Depth of a render pixel when it is usable for a 3D point.
    fn depth_at(&self, r: &Render, x: f32, y: f32) -> Option<f32> {
        let (xi, yi) = (x.round() as isize, y.round() as isize);
        let (w, h) = (r.width as isize, r.height as isize);
        if xi < 2 || yi < 2 || xi >= w - 2 || yi >= h - 2 {
            return None;
        }
        let at = |x: isize, y: isize| (y * w + x) as usize;
        let k = at(xi, yi);
        if r.alpha[k] < self.min_alpha {
            return None;
        }
        let d = r.depth[k];
        for (dx, dy) in [(-2, 0), (2, 0), (0, -2), (0, 2)] {
            let n = r.depth[at(xi + dx, yi + dy)];
            if r.alpha[at(xi + dx, yi + dy)] < self.min_alpha || ((n - d) / d).abs() > self.max_depth_step {
                return None;
            }
        }
        Some(d)
    }

    /// One refinement step from `pose`: the new pose and what supported it (`None` when too few
    /// matches agree).
    pub fn step(&self, ext: &Extractor, lg: &LightGlue, frame_feats: &Features, pose: &Pose) -> Result<(Option<Pose>, RefineInfo)> {
        let r = self.render(pose);
        let rf = ext.extract(&r.frame)?;
        let m = lg.match_pair(&frame_feats.kp, &frame_feats.desc, &rf.kp, &rf.desc)?;
        let mut info = RefineInfo { matches: m.len(), ..Default::default() };
        let rt: M3 = [[pose.r[0][0], pose.r[1][0], pose.r[2][0]], [pose.r[0][1], pose.r[1][1], pose.r[2][1]], [pose.r[0][2], pose.r[1][2], pose.r[2][2]]];
        let (mut x2, mut x3): (Vec<[f64; 2]>, Vec<V3>) = (Vec::new(), Vec::new());
        for &(i, j, p) in &m {
            if p < self.min_prob {
                continue;
            }
            let k = rf.kp[j];
            let Some(d) = self.depth_at(&r, k[0], k[1]) else { continue };
            // the render pixel's ray at its depth, camera -> world (X = R^T (Xc - t))
            let (u, v) = (k[0] as f64 + 0.5, k[1] as f64 + 0.5);
            let d = d as f64;
            let xc = [(u - self.cam.cx) / self.cam.f * d, (v - self.cam.cy) / self.cam.f * d, d];
            let q = [xc[0] - pose.t[0], xc[1] - pose.t[1], xc[2] - pose.t[2]];
            x3.push([0, 1, 2].map(|a| rt[a][0] * q[0] + rt[a][1] * q[1] + rt[a][2] * q[2]));
            let fk = frame_feats.kp[i];
            x2.push([fk[0] as f64 + 0.5, fk[1] as f64 + 0.5]);
        }
        info.with_depth = x2.len();
        let Some(res) = ransac_pnp(&x2, &x3, &self.cam, self.ransac_px, 1000) else { return Ok((None, info)) };
        info.inliers = res.num_inliers;
        if res.num_inliers < self.min_inliers {
            return Ok((None, info));
        }
        Ok((Some(res.pose), info))
    }

    /// `iters` steps, each from the last accepted pose; returns the final pose (the input when no step
    /// was accepted) and the last step's info.
    pub fn refine(&self, ext: &Extractor, lg: &LightGlue, frame_feats: &Features, pose: &Pose, iters: usize) -> Result<(Pose, Vec<RefineInfo>)> {
        let mut p = *pose;
        let mut infos = Vec::new();
        for _ in 0..iters {
            let (np, info) = self.step(ext, lg, frame_feats, &p)?;
            infos.push(info);
            match np {
                Some(np) => p = np,
                None => break,
            }
        }
        Ok((p, infos))
    }
}
