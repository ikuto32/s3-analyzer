//! A smooth local correction of a stage model's model -> drawing mapping. The mapping is one
//! similarity for the whole stage; the reconstruction it maps is not exactly the stage's shape, so its
//! error varies over the stage. The correction is a residual field over the drawing, the posterior
//! mean of a Gaussian process fitted on ground truth (survey stops, battle map views):
//!
//!   p' = p + sum_i w_i exp(-|p - c_i|^2 / (2 l^2))
//!
//! Far from every ground-truth point it fades to no correction.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Warp {
    /// kernel length in drawing pixels
    pub length_px: f64,
    pub centres: Vec<[f64; 2]>,
    pub weights: Vec<[f64; 2]>,
}

fn kernel(a: [f64; 2], b: [f64; 2], l: f64) -> f64 {
    let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
    (-(dx * dx + dy * dy) / (2.0 * l * l)).exp()
}

/// Cholesky factor (lower, row-major) of a symmetric positive definite n x n matrix.
pub(crate) fn cholesky(a: &[f64], n: usize) -> Option<Vec<f64>> {
    let mut l = vec![0.0; n * n];
    for i in 0..n {
        for j in 0..=i {
            let mut s = a[i * n + j];
            for k in 0..j {
                s -= l[i * n + k] * l[j * n + k];
            }
            if i == j {
                if s <= 0.0 {
                    return None;
                }
                l[i * n + i] = s.sqrt();
            } else {
                l[i * n + j] = s / l[j * n + j];
            }
        }
    }
    Some(l)
}

pub(crate) fn solve_chol(l: &[f64], n: usize, b: &[f64]) -> Vec<f64> {
    let mut y = b.to_vec();
    for i in 0..n {
        for k in 0..i {
            y[i] -= l[i * n + k] * y[k];
        }
        y[i] /= l[i * n + i];
    }
    for i in (0..n).rev() {
        for k in i + 1..n {
            y[i] -= l[k * n + i] * y[k];
        }
        y[i] /= l[i * n + i];
    }
    y
}

/// The regularised kernel matrix K + diag(noise / weight) of points.
fn system(pts: &[[f64; 2]], wt: &[f64], l: f64, noise: f64) -> Vec<f64> {
    let n = pts.len();
    let mut a = vec![0.0; n * n];
    for i in 0..n {
        for j in 0..n {
            a[i * n + j] = kernel(pts[i], pts[j], l);
        }
        a[i * n + i] += noise / wt[i].max(1e-6);
    }
    a
}

impl Warp {
    /// No correction.
    pub fn is_empty(&self) -> bool {
        self.centres.is_empty()
    }

    /// The correction at a drawing point.
    pub fn offset(&self, p: [f64; 2]) -> [f64; 2] {
        let mut o = [0.0, 0.0];
        for (c, w) in self.centres.iter().zip(&self.weights) {
            let k = kernel(p, *c, self.length_px);
            o[0] += w[0] * k;
            o[1] += w[1] * k;
        }
        o
    }

    pub fn apply(&self, p: [f64; 2]) -> [f64; 2] {
        let o = self.offset(p);
        [p[0] + o[0], p[1] + o[1]]
    }

    /// The correction that moves each predicted point `pred[i]` towards its ground truth `gt[i]`, with
    /// kernel length `l` px and `noise` the residual variance relative to the field's (larger: smoother,
    /// smaller corrections). Residuals are weighted down past `huber_px` (a misplaced view pulls less).
    pub fn fit(pred: &[[f64; 2]], gt: &[[f64; 2]], l: f64, noise: f64, huber_px: f64) -> Option<Warp> {
        let n = pred.len();
        if n == 0 {
            return Some(Warp { length_px: l, ..Default::default() });
        }
        let res: Vec<[f64; 2]> = pred.iter().zip(gt).map(|(p, g)| [g[0] - p[0], g[1] - p[1]]).collect();
        let mut wt = vec![1.0; n];
        let mut out = None;
        for _ in 0..5 {
            let l_ = cholesky(&system(pred, &wt, l, noise), n)?;
            let wx = solve_chol(&l_, n, &res.iter().map(|r| r[0]).collect::<Vec<_>>());
            let wy = solve_chol(&l_, n, &res.iter().map(|r| r[1]).collect::<Vec<_>>());
            let w = Warp { length_px: l, centres: pred.to_vec(), weights: wx.iter().zip(&wy).map(|(&x, &y)| [x, y]).collect() };
            // Huber weights from the fitted field's misfit at each point
            for i in 0..n {
                let o = w.offset(pred[i]);
                let e = ((res[i][0] - o[0]).powi(2) + (res[i][1] - o[1]).powi(2)).sqrt();
                wt[i] = if e <= huber_px { 1.0 } else { huber_px / e };
            }
            out = Some(w);
        }
        out
    }

    /// Leave-one-out errors (px) of a fit's predictions at its own points: each point corrected by a
    /// field fitted without it (closed form of the Gaussian-process posterior, unweighted).
    pub fn loo_errors(pred: &[[f64; 2]], gt: &[[f64; 2]], l: f64, noise: f64) -> Option<Vec<f64>> {
        let n = pred.len();
        let a = system(pred, &vec![1.0; n], l, noise);
        let l_ = cholesky(&a, n)?;
        // the inverse, column by column
        let mut inv = vec![0.0; n * n];
        for j in 0..n {
            let mut e = vec![0.0; n];
            e[j] = 1.0;
            let c = solve_chol(&l_, n, &e);
            for i in 0..n {
                inv[i * n + j] = c[i];
            }
        }
        let mut out = Vec::with_capacity(n);
        let res: Vec<[f64; 2]> = pred.iter().zip(gt).map(|(p, g)| [g[0] - p[0], g[1] - p[1]]).collect();
        let ax: Vec<f64> = (0..n).map(|i| (0..n).map(|j| inv[i * n + j] * res[j][0]).sum()).collect();
        let ay: Vec<f64> = (0..n).map(|i| (0..n).map(|j| inv[i * n + j] * res[j][1]).sum()).collect();
        for i in 0..n {
            // y_i - mu_{-i}(x_i) = [A^-1 y]_i / [A^-1]_ii
            let d = inv[i * n + i];
            let (ex, ey) = (ax[i] / d, ay[i] / d);
            out.push((ex * ex + ey * ey).sqrt());
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shift_over_a_region_is_learnt_and_fades_far_away() {
        let mut pred = Vec::new();
        let mut gt = Vec::new();
        for i in 0..6 {
            for j in 0..6 {
                let p = [100.0 + 40.0 * i as f64, 100.0 + 40.0 * j as f64];
                pred.push(p);
                gt.push([p[0] + 20.0, p[1] - 10.0]);
            }
        }
        let w = Warp::fit(&pred, &gt, 80.0, 0.05, 1e9).unwrap();
        let o = w.offset([200.0, 200.0]);
        assert!((o[0] - 20.0).abs() < 2.0 && (o[1] + 10.0).abs() < 2.0, "{o:?}");
        let far = w.offset([2000.0, 2000.0]);
        assert!(far[0].abs() < 1e-6 && far[1].abs() < 1e-6, "{far:?}");
        let loo = Warp::loo_errors(&pred, &gt, 80.0, 0.05).unwrap();
        let mut s = loo.clone();
        s.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert!(s[s.len() / 2] < 3.0, "{s:?}");
    }
}
