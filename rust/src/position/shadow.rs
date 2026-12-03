//! The player's own shadow as a cue to which half of a symmetric stage the player is on. The stage's
//! sun is fixed, so the shadow falls in one direction on the drawing; on screen it falls at the angle
//! between that direction and the camera heading. A model that puts a far-half frame onto its twin on
//! the near half turns the heading by 180 degrees, and the shadow it then predicts points the other
//! way (yunohana survey walk 2026-11-28: on the near half the shadow fell left, on the folded far-half
//! frame at the same pose right and back).
//!
//! Features: darkness against the ground around the player (the area below the screen centre where
//! the third-person camera keeps the player), averaged over a grid. A linear map turns them into the
//! shadow's screen direction (right, away from the camera); the sun direction on the drawing is fitted
//! with it from frames whose side is known.

use serde::{Deserialize, Serialize};

use crate::frame::Frame;

/// Area around the player (1280x720 reference): x, y, width, height.
const AREA: (usize, usize, usize, usize) = (340, 400, 600, 280);
/// Pixels this much darker than the area's median count as shadow.
const DARK: f32 = 20.0;
pub const COLS: usize = 15;
pub const ROWS: usize = 7;

/// The darkness grid of a frame (`COLS` x `ROWS`, summing to 1; all zero when nothing is dark).
pub fn features(f: &Frame) -> Vec<f32> {
    let (sx, sy) = (f.width as f64 / 1280.0, f.height as f64 / 720.0);
    let (x0, y0, w, h) = AREA;
    // half resolution of the reference area: 300 x 140 grey values (mean of the channels)
    let (gw, gh) = (w / 2, h / 2);
    let mut g = vec![0f32; gw * gh];
    for gy in 0..gh {
        for gx in 0..gw {
            let mut s = 0u32;
            let mut n = 0u32;
            for dy in 0..2 {
                for dx in 0..2 {
                    let x = (((x0 + 2 * gx + dx) as f64 * sx) as usize).min(f.width.saturating_sub(1));
                    let y = (((y0 + 2 * gy + dy) as f64 * sy) as usize).min(f.height.saturating_sub(1));
                    let p = f.px(x, y);
                    s += p[0] as u32 + p[1] as u32 + p[2] as u32;
                    n += 3;
                }
            }
            g[gy * gw + gx] = s as f32 / n as f32;
        }
    }
    let mut sorted = g.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let med = sorted[sorted.len() / 2];
    let (cw, ch) = (gw / COLS, gh / ROWS);
    let mut out = vec![0f32; COLS * ROWS];
    for r in 0..ROWS {
        for c in 0..COLS {
            let mut s = 0f32;
            for y in r * ch..(r + 1) * ch {
                for x in c * cw..(c + 1) * cw {
                    s += (med - g[y * gw + x] - DARK).max(0.0);
                }
            }
            out[r * COLS + c] = s / (cw * ch) as f32;
        }
    }
    let total: f32 = out.iter().sum();
    out.iter_mut().for_each(|v| *v /= total + 1e-3);
    out
}

/// The fitted map from darkness to the shadow's screen direction, and the stage's sun.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ShadowModel {
    /// the direction shadows fall on the drawing (degrees, 0 = +x, clockwise with y down)
    pub sun_deg: f64,
    /// per feature (and a constant last): weights of the shadow's screen direction (right, away)
    pub w: Vec<[f64; 2]>,
}

impl ShadowModel {
    /// The shadow's screen direction (right, away from the camera) a frame shows.
    pub fn direction(&self, feat: &[f32]) -> [f64; 2] {
        let mut p = self.w[feat.len()];
        for (v, w) in feat.iter().zip(&self.w) {
            p[0] += *v as f64 * w[0];
            p[1] += *v as f64 * w[1];
        }
        p
    }

    /// How well a frame's shadow agrees with the camera heading as localised (> 0) or with its twin
    /// turned by 180 degrees (< 0), in [-1, 1].
    pub fn score(&self, feat: &[f32], heading_deg: f64) -> f64 {
        if feat.iter().all(|v| *v == 0.0) {
            return 0.0;
        }
        let p = self.direction(feat);
        let rho = (self.sun_deg - heading_deg).to_radians();
        (p[0] * rho.sin() + p[1] * rho.cos()).clamp(-1.0, 1.0)
    }

    /// Fits the map and the sun from frames with their real heading on the drawing (degrees), by
    /// ridge regression with weight `lam`, alternating with the sun.
    pub fn fit(feats: &[Vec<f32>], heading_deg: &[f64], lam: f64) -> Option<ShadowModel> {
        let n = feats.len();
        let d = feats.first()?.len() + 1;
        let row = |i: usize| feats[i].iter().map(|v| *v as f64).chain(std::iter::once(1.0)).collect::<Vec<f64>>();
        // the sun from the dark mass left or right of the centre (its lateral part alone)
        let half = COLS / 2;
        let (mut a, mut b) = (0.0, 0.0);
        for i in 0..n {
            let f = &feats[i];
            let lat: f64 = (0..f.len()).map(|k| {
                let c = k % COLS;
                f[k] as f64 * if c < half { -1.0 } else if c > half { 1.0 } else { 0.0 }
            }).sum();
            let h = heading_deg[i].to_radians();
            a += lat * h.cos();
            b -= lat * h.sin();
        }
        let mut sun = a.atan2(b);
        let mut xtx = vec![0.0; d * d];
        let rows: Vec<Vec<f64>> = (0..n).map(row).collect();
        for r in &rows {
            for p in 0..d {
                for q in 0..d {
                    xtx[p * d + q] += r[p] * r[q];
                }
            }
        }
        for p in 0..d {
            xtx[p * d + p] += lam;
        }
        let l = super::warp::cholesky(&xtx, d)?;
        let mut w = vec![[0.0; 2]; d];
        for _ in 0..5 {
            let (mut y0, mut y1) = (vec![0.0; d], vec![0.0; d]);
            for (i, r) in rows.iter().enumerate() {
                let rho = sun - heading_deg[i].to_radians();
                for p in 0..d {
                    y0[p] += r[p] * rho.sin();
                    y1[p] += r[p] * rho.cos();
                }
            }
            let (w0, w1) = (super::warp::solve_chol(&l, d, &y0), super::warp::solve_chol(&l, d, &y1));
            w = w0.iter().zip(&w1).map(|(a, b)| [*a, *b]).collect();
            // the sun that best explains the predicted screen directions
            let m = ShadowModel { sun_deg: sun.to_degrees(), w: w.clone() };
            let (mut c, mut s) = (0.0, 0.0);
            for i in 0..n {
                let p = m.direction(&feats[i]);
                let ang = p[0].atan2(p[1]) + heading_deg[i].to_radians();
                c += ang.cos();
                s += ang.sin();
            }
            sun = s.atan2(c);
        }
        Some(ShadowModel { sun_deg: sun.to_degrees(), w })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames with a dark blob beside the player in the direction the sun and heading give.
    fn frame(sun: f64, heading: f64) -> Frame {
        let mut f = Frame::new(1280, 720, vec![150u8; 1280 * 720 * 3]);
        let rho = (sun - heading).to_radians();
        let (cx, cy) = (640.0 + 160.0 * rho.sin(), 560.0 - 60.0 * rho.cos());
        for y in 400..680 {
            for x in 340..940 {
                if ((x as f64 - cx) / 70.0).powi(2) + ((y as f64 - cy) / 30.0).powi(2) < 1.0 {
                    f.set_px(x, y, [60, 60, 60]);
                }
            }
        }
        f
    }

    #[test]
    fn the_sun_and_the_side_come_back() {
        let sun = -60.0;
        let hs: Vec<f64> = (0..36).map(|k| k as f64 * 10.0).collect();
        let feats: Vec<Vec<f32>> = hs.iter().map(|&h| features(&frame(sun, h))).collect();
        let m = ShadowModel::fit(&feats, &hs, 0.01).unwrap();
        let d = ((m.sun_deg - sun + 540.0) % 360.0 - 180.0).abs();
        assert!(d < 10.0, "sun {}", m.sun_deg);
        // a frame localised at its twin (heading + 180) scores negative
        let f = features(&frame(sun, 30.0));
        assert!(m.score(&f, 30.0) > 0.3 && m.score(&f, 210.0) < -0.3, "{} {}", m.score(&f, 30.0), m.score(&f, 210.0));
    }
}
