//! Logistic regression for the win/loss models: L2-penalised, fitted by Newton's method, with
//! optional sample weights and an optional (unpenalised) intercept; plus the measures the models
//! are checked with (log loss, Brier score, AUC).

pub fn sigmoid(z: f64) -> f64 {
    1.0 / (1.0 + (-z).exp())
}

/// Fit `y ~ sigmoid(b + x w)`. `x` is row-major n x p. With `intercept` the result is
/// [b, w1..wp] (b unpenalised), otherwise [w1..wp]. `weights` (one per row) scale each row's share of
/// the likelihood; `lam` is the L2 penalty on w.
pub fn fit(x: &[f64], p: usize, y: &[f64], weights: Option<&[f64]>, lam: f64, intercept: bool) -> Vec<f64> {
    let n = y.len();
    let off = intercept as usize;
    let q = p + off;
    let mut w = vec![0.0; q];
    let mut xa = vec![0.0; q];
    for _ in 0..100 {
        let mut g = vec![0.0; q];
        let mut h = vec![0.0; q * q];
        for i in 0..n {
            if intercept {
                xa[0] = 1.0;
            }
            xa[off..].copy_from_slice(&x[i * p..(i + 1) * p]);
            let z: f64 = xa.iter().zip(&w).map(|(a, b)| a * b).sum();
            let pr = sigmoid(z);
            let wi = weights.map_or(1.0, |v| v[i]);
            let r = wi * (pr - y[i]);
            let s = wi * (pr * (1.0 - pr)).max(1e-9);
            for j in 0..q {
                g[j] += r * xa[j];
                let sj = s * xa[j];
                for k in 0..=j {
                    h[j * q + k] += sj * xa[k];
                }
            }
        }
        for j in 0..q {
            for k in 0..j {
                h[k * q + j] = h[j * q + k];
            }
        }
        for j in off..q {
            g[j] += lam * w[j];
            h[j * q + j] += lam;
        }
        let Some(step) = solve(&mut h, &mut g, q) else { break };
        let mut biggest = 0f64;
        for j in 0..q {
            w[j] -= step[j];
            biggest = biggest.max(step[j].abs());
        }
        if biggest < 1e-9 {
            break;
        }
    }
    w
}

/// `fit` without an intercept, with every weight marked in `nonneg` kept at 0 or above and every
/// weight marked in `fixed` held at 0. An active-set method: a weight that would turn negative is
/// held at 0, and freed again once the gradient says the likelihood gains from it; the problem is
/// convex, so the result is the best fit under these bounds.
pub fn fit_nonneg(x: &[f64], p: usize, y: &[f64], weights: Option<&[f64]>, lam: f64, nonneg: &[bool], fixed: &[bool]) -> Vec<f64> {
    let n = y.len();
    let mut held = fixed.to_vec();
    let mut w = vec![0.0; p];
    for _ in 0..4 * p + 20 {
        let free: Vec<usize> = (0..p).filter(|&j| !held[j]).collect();
        let mut sub = Vec::with_capacity(n * free.len());
        for i in 0..n {
            sub.extend(free.iter().map(|&j| x[i * p + j]));
        }
        let best = fit(&sub, free.len(), y, weights, lam, false);
        let mut target = vec![0.0; p];
        for (k, &j) in free.iter().enumerate() {
            target[j] = best[k];
        }
        // towards the best fit of the free weights, stopping where a kept weight reaches 0
        let mut alpha = 1.0f64;
        for &j in &free {
            if nonneg[j] && target[j] < 0.0 {
                alpha = alpha.min(w[j] / (w[j] - target[j]));
            }
        }
        for j in 0..p {
            w[j] += alpha * (target[j] - w[j]);
        }
        if alpha < 1.0 {
            for &j in &free {
                if nonneg[j] && target[j] < 0.0 && w[j] <= 1e-12 {
                    held[j] = true;
                    w[j] = 0.0;
                }
            }
            continue;
        }
        // best with these weights held: free the held one the likelihood pulls up the most
        let g = gradient(x, p, y, weights, lam, &w);
        let tol = 1e-7 * n.max(1) as f64;
        match (0..p).filter(|&j| held[j] && !fixed[j] && g[j] < -tol).min_by(|&a, &b| g[a].total_cmp(&g[b])) {
            Some(j) => held[j] = false,
            None => return w,
        }
    }
    w
}

/// Gradient of the penalised negative log likelihood `fit` minimises (no intercept) at `w`.
fn gradient(x: &[f64], p: usize, y: &[f64], weights: Option<&[f64]>, lam: f64, w: &[f64]) -> Vec<f64> {
    let mut g: Vec<f64> = w.iter().map(|v| lam * v).collect();
    for i in 0..y.len() {
        let row = &x[i * p..(i + 1) * p];
        let r = weights.map_or(1.0, |v| v[i]) * (sigmoid(linear(w, row, false)) - y[i]);
        for j in 0..p {
            g[j] += r * row[j];
        }
    }
    g
}

/// Solve A x = b (A q x q, row-major) by Gaussian elimination with partial pivoting.
pub fn solve(a: &mut [f64], b: &mut [f64], q: usize) -> Option<Vec<f64>> {
    for c in 0..q {
        let piv = (c..q).max_by(|&i, &j| a[i * q + c].abs().partial_cmp(&a[j * q + c].abs()).unwrap_or(std::cmp::Ordering::Equal))?;
        if a[piv * q + c].abs() < 1e-12 {
            return None;
        }
        if piv != c {
            for k in 0..q {
                a.swap(c * q + k, piv * q + k);
            }
            b.swap(c, piv);
        }
        for r in c + 1..q {
            let f = a[r * q + c] / a[c * q + c];
            if f != 0.0 {
                for k in c..q {
                    a[r * q + k] -= f * a[c * q + k];
                }
                b[r] -= f * b[c];
            }
        }
    }
    let mut x = vec![0.0; q];
    for r in (0..q).rev() {
        let mut s = b[r];
        for k in r + 1..q {
            s -= a[r * q + k] * x[k];
        }
        x[r] = s / a[r * q + r];
    }
    Some(x)
}

/// The linear part `b + x w` of a model from `fit` (`intercept` as it was fitted).
pub fn linear(w: &[f64], row: &[f64], intercept: bool) -> f64 {
    if intercept {
        w[0] + row.iter().zip(&w[1..]).map(|(a, b)| a * b).sum::<f64>()
    } else {
        row.iter().zip(w).map(|(a, b)| a * b).sum()
    }
}

/// Area under the ROC curve (ties share their rank).
pub fn auc(score: &[f64], y: &[f64]) -> f64 {
    let mut ix: Vec<usize> = (0..score.len()).collect();
    ix.sort_by(|&a, &b| score[a].partial_cmp(&score[b]).unwrap_or(std::cmp::Ordering::Equal));
    let mut rank = vec![0.0; score.len()];
    let mut i = 0;
    while i < ix.len() {
        let mut j = i;
        while j + 1 < ix.len() && score[ix[j + 1]] == score[ix[i]] {
            j += 1;
        }
        let r = (i + j) as f64 / 2.0 + 1.0;
        for k in i..=j {
            rank[ix[k]] = r;
        }
        i = j + 1;
    }
    let n1 = y.iter().filter(|&&v| v > 0.5).count() as f64;
    let n0 = y.len() as f64 - n1;
    if n1 == 0.0 || n0 == 0.0 {
        return 0.5;
    }
    let s: f64 = rank.iter().zip(y).filter(|(_, &v)| v > 0.5).map(|(r, _)| r).sum();
    (s - n1 * (n1 + 1.0) / 2.0) / (n1 * n0)
}

/// Mean log loss (natural log) of probabilities `p` for outcomes `y`.
pub fn log_loss(p: &[f64], y: &[f64]) -> f64 {
    let n = p.len().max(1) as f64;
    p.iter().zip(y).map(|(p, y)| {
        let p = p.clamp(1e-6, 1.0 - 1e-6);
        -(y * p.ln() + (1.0 - y) * (1.0 - p).ln())
    }).sum::<f64>() / n
}

/// Mean squared error of probabilities `p` for outcomes `y`.
pub fn brier(p: &[f64], y: &[f64]) -> f64 {
    let n = p.len().max(1) as f64;
    p.iter().zip(y).map(|(p, y)| (p - y).powi(2)).sum::<f64>() / n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rnd(s: &mut u64) -> f64 {
        *s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((*s >> 11) as f64) / ((1u64 << 53) as f64)
    }

    #[test]
    fn recovers_weights_without_intercept_and_with_weights() {
        let (mut x, mut y, mut wt) = (Vec::new(), Vec::new(), Vec::new());
        let mut s = 99u64;
        for i in 0..20000 {
            let (a, b) = (rnd(&mut s) * 2.0 - 1.0, rnd(&mut s) * 2.0 - 1.0);
            let p = sigmoid(1.5 * a - 0.7 * b);
            x.extend([a, b]);
            y.push(if rnd(&mut s) < p { 1.0 } else { 0.0 });
            // doubling every other row's weight must not move the estimate
            wt.push(if i % 2 == 0 { 2.0 } else { 1.0 });
        }
        let w = fit(&x, 2, &y, Some(&wt), 0.0, false);
        assert!((w[0] - 1.5).abs() < 0.12 && (w[1] + 0.7).abs() < 0.12, "{w:?}");
        let p: Vec<f64> = (0..y.len()).map(|i| sigmoid(linear(&w, &x[i * 2..i * 2 + 2], false))).collect();
        assert!(log_loss(&p, &y) < 0.62 && brier(&p, &y) < 0.22);
    }

    #[test]
    fn keeps_weights_at_zero_or_above() {
        // y ~ 1.5 a - 0.7 b + 0.4 c, with b and c correlated with a
        let (mut x, mut y) = (Vec::new(), Vec::new());
        let mut s = 7u64;
        for _ in 0..20000 {
            let a = rnd(&mut s) * 2.0 - 1.0;
            let b = 0.5 * a + rnd(&mut s) - 0.5;
            let c = rnd(&mut s) * 2.0 - 1.0 - 0.3 * a;
            let p = sigmoid(1.5 * a - 0.7 * b + 0.4 * c);
            x.extend([a, b, c]);
            y.push(if rnd(&mut s) < p { 1.0 } else { 0.0 });
        }
        let lam = 1.0;
        // all weights free to be negative: the same as `fit`
        let free = fit_nonneg(&x, 3, &y, None, lam, &[false; 3], &[false; 3]);
        let plain = fit(&x, 3, &y, None, lam, false);
        assert!(free.iter().zip(&plain).all(|(a, b)| (a - b).abs() < 1e-6), "{free:?} {plain:?}");
        // b kept at 0 or above: held at 0, the others refitted, and the likelihood would lose
        // from raising b (the gradient points down)
        let w = fit_nonneg(&x, 3, &y, None, lam, &[true; 3], &[false; 3]);
        assert_eq!(w[1], 0.0);
        assert!(w[0] > 1.0 && w[2] > 0.2, "{w:?}");
        let g = gradient(&x, 3, &y, None, lam, &w);
        assert!(g[1] > 0.0 && g[0].abs() < 1e-3 && g[2].abs() < 1e-3, "{g:?}");
        // a fixed weight stays 0
        let f = fit_nonneg(&x, 3, &y, None, lam, &[true; 3], &[false, false, true]);
        assert_eq!(f[2], 0.0);
    }
}
