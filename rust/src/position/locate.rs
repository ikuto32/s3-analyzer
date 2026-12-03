//! Localisation without the networks: which model images to match a frame against, the camera
//! pose from the matches, and the player's position and facing on the stage drawing. The native
//! `localizer::Localizer` and the browser build drive it with their own feature network and matcher.
//!
//! 1. the frame's features (ALIKED, masked) and their VLAD vector
//! 2. the `topk` model images with the most similar VLAD, plus the images that supported the last
//!    fix while tracking
//! 3. (the caller) LightGlue between the frame and each candidate image
//! 4. every frame keypoint keeps its most confident 3D point; P3P RANSAC + refinement gives the
//!    camera pose; the player stands `r` ahead of the camera centre along the horizontal view
//!    direction; the model -> drawing similarity places it

use std::collections::BTreeMap;

use super::bounds::StageBounds;
use super::feat::{vlad, Features};
use super::model::StageModel;
use super::pnp::{ransac_pnp, Pose};
pub use super::types::{Fix, PX_PER_LINE};

/// What the last `solve` saw (diagnostics).
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct SolveInfo {
    /// frame keypoints with a 3D point
    pub matches: usize,
    pub inliers: usize,
    /// a pose was found but it put the player off the stage
    pub off_stage: bool,
    pub fix: Option<Fix>,
    /// the camera pose of the fix (model coordinates: centre, and rotation world -> camera), for
    /// tools that calibrate a model (s3 survey probe)
    pub center: Option<[f64; 3]>,
    pub rot: Option<[[f64; 3]; 3]>,
}

pub struct LocalizerCore {
    pub model: StageModel,
    pub last: SolveInfo,
    pub topk: usize,
    pub min_inliers: usize,
    /// model images that supported the previous fix
    prior: Vec<usize>,
    /// where on the drawing the player can be; fixes elsewhere are rejected
    bounds: Option<StageBounds>,
    /// reject fixes off the stage (off while a model's calibration is being measured)
    pub check_bounds: bool,
}

impl LocalizerCore {
    pub fn new(model: StageModel) -> Self {
        let bounds = match StageBounds::load(&model.meta.stage) {
            Ok(b) => Some(b),
            Err(e) => {
                eprintln!("position: no stage outline for {} ({e:#}); fixes are not checked against it", model.meta.stage);
                None
            }
        };
        LocalizerCore { model, last: SolveInfo::default(), topk: 6, min_inliers: 40, prior: Vec::new(), bounds, check_bounds: true }
    }

    pub fn reset_tracking(&mut self) {
        self.prior.clear();
    }

    /// The model images to match the frame against; `None` when the frame has too few features.
    pub fn candidates(&mut self, feats: &Features) -> Option<Vec<usize>> {
        if feats.len() < 20 {
            self.prior.clear();
            return None;
        }
        let m = &self.model;
        let q = vlad(feats, &m.centroids, m.meta.k);
        let mut sims: Vec<(f32, usize)> = m
            .frames
            .iter()
            .enumerate()
            .map(|(i, f)| (f.vlad.iter().zip(&q).map(|(&a, &b)| a as f32 * b).sum::<f32>() * f.vlad_scale, i))
            .collect();
        sims.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut out: Vec<usize> = self.prior.clone();
        for (_, i) in sims {
            if out.len() >= self.topk + self.prior.len() {
                break;
            }
            if !out.contains(&i) {
                out.push(i);
            }
        }
        Some(out)
    }

    /// The pose from the matches of the frame against each candidate image (index in the frame's
    /// features, keypoint index in the image, probability); `None` without enough support or off
    /// the stage.
    pub fn solve(&mut self, feats: &Features, cand: &[usize], per_cand: &[Vec<(usize, usize, f32)>]) -> Option<Fix> {
        self.last = SolveInfo::default();
        let m = &self.model;
        // frame keypoint -> (3D point, probability, candidate image). In the keypoints' order: the
        // RANSAC below draws its samples by position in this list, and a list in a hash map's order
        // (another one in every run) gave another pose, and now and then another fix, each time
        // the same frames were located.
        let mut best: BTreeMap<usize, (u32, f32, usize)> = BTreeMap::new();
        for (&ci, ms) in cand.iter().zip(per_cand) {
            let f = &m.frames[ci];
            for &(i, j, p) in ms {
                if i >= feats.len() || j >= f.points.len() {
                    continue;
                }
                let pid = f.points[j];
                let e = best.entry(i).or_insert((pid, p, ci));
                if p > e.1 {
                    *e = (pid, p, ci);
                }
            }
        }
        self.last.matches = best.len();
        if best.len() < 12 {
            self.prior.clear();
            return None;
        }
        let matches: Vec<(usize, u32, usize)> = best.iter().map(|(&i, &(p, _, c))| (i, p, c)).collect();
        let x2: Vec<[f64; 2]> = matches.iter().map(|&(i, _, _)| [feats.kp[i][0] as f64 + 0.5, feats.kp[i][1] as f64 + 0.5]).collect();
        let x3: Vec<[f64; 3]> = matches.iter().map(|&(_, p, _)| m.xyz[p as usize]).collect();
        let Some(res) = ransac_pnp(&x2, &x3, &m.camera(), 8.0, 1000) else {
            self.prior.clear();
            return None;
        };
        self.last.inliers = res.num_inliers;
        self.last.center = Some(res.pose.center());
        self.last.rot = Some(res.pose.r);
        if res.num_inliers < self.min_inliers {
            self.prior.clear();
            return None;
        }
        // images contributing most inliers support the next frame's search (of images with as many,
        // the earlier in the model: the same three in every run)
        let mut support: BTreeMap<usize, usize> = BTreeMap::new();
        for (k, &(_, _, c)) in matches.iter().enumerate() {
            if res.inliers[k] {
                *support.entry(c).or_insert(0) += 1;
            }
        }
        let mut sv: Vec<(usize, usize)> = support.into_iter().map(|(c, n)| (n, c)).collect();
        sv.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let fix = self.fix(&res.pose, res.num_inliers, matches.len());
        // the player cannot be off the stage: a spurious model image or a mismatch
        if self.check_bounds && self.bounds.as_ref().map_or(false, |b| !b.contains(fix.x, fix.y)) {
            self.last.off_stage = true;
            self.last.fix = Some(fix);
            self.prior.clear();
            return None;
        }
        self.prior = sv.iter().take(3).map(|s| s.1).collect();
        self.last.fix = Some(fix.clone());
        Some(fix)
    }

    fn fix(&self, pose: &Pose, inliers: usize, matches: usize) -> Fix {
        let m = &self.model;
        let c = pose.center();
        let f = pose.forward();
        let g = m.ground(&c);
        // horizontal part of the unit view direction (length cos(pitch)): the camera orbits the
        // player at the fixed distance r, so the horizontal offset shrinks when it looks down
        let fh = m.ground(&f);
        let n = (fh[0] * fh[0] + fh[1] * fh[1]).sqrt().max(1e-9);
        let dir = [fh[0] / n, fh[1] / n];
        let p = [g[0] + m.meta.r * fh[0], g[1] + m.meta.r * fh[1]];
        let d = m.to_drawing(p);
        let up = m.meta.up;
        Fix { x: d[0], y: d[1], heading: m.drawing_angle(dir), inliers, matches, height: c[0] * up[0] + c[1] * up[1] + c[2] * up[2] }
    }
}

/// Rejects isolated wrong fixes: a fix farther from the last accepted one than the player can move
/// (swimming is about 2.3 試し打ちライン/s; 3 lines/s plus a margin is allowed) is held back and
/// only accepted when the next fix lands near it. Reset after deaths, respawns and super jumps.
#[derive(Default)]
pub struct Track {
    last: Option<(f64, f64, f64)>,
    pending: Option<(f64, Fix)>,
}

impl Track {
    pub fn reset(&mut self) {
        self.last = None;
        self.pending = None;
    }

    pub fn accept(&mut self, t: f64, fix: Fix) -> Vec<(f64, Fix)> {
        let reach = |dt: f64| (3.0 * dt.abs() + 1.5) * PX_PER_LINE;
        let near = |a: (f64, f64), b: (f64, f64), dt: f64| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt() <= reach(dt);
        let ok = match self.last {
            None => true,
            Some((lt, lx, ly)) => near((lx, ly), (fix.x, fix.y), t - lt),
        };
        if ok {
            self.pending = None;
            self.last = Some((t, fix.x, fix.y));
            return vec![(t, fix)];
        }
        if let Some((pt, pf)) = self.pending.take() {
            if near((pf.x, pf.y), (fix.x, fix.y), t - pt) {
                // two consistent fixes: the player really is over there
                self.last = Some((t, fix.x, fix.y));
                return vec![(pt, pf), (t, fix)];
            }
        }
        self.pending = Some((t, fix));
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fix(x: f64, y: f64) -> Fix {
        Fix { x, y, heading: 0.0, inliers: 50, matches: 80, height: 0.0 }
    }

    #[test]
    fn track_holds_back_a_lone_jump_and_accepts_a_confirmed_one() {
        let mut tr = Track::default();
        assert_eq!(tr.accept(0.0, fix(100.0, 100.0)).len(), 1);
        assert_eq!(tr.accept(0.5, fix(150.0, 100.0)).len(), 1); // 50 px in 0.5 s: fine
        assert!(tr.accept(1.0, fix(2000.0, 900.0)).is_empty()); // far jump: held back
        assert_eq!(tr.accept(1.5, fix(180.0, 110.0)).len(), 1); // back near the track: the jump was wrong
        assert!(tr.accept(2.0, fix(2500.0, 300.0)).is_empty());
        assert_eq!(tr.accept(2.5, fix(2520.0, 320.0)).len(), 2); // confirmed: both are released
    }
}
