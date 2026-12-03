//! Camera pose from 2D-3D correspondences: P3P (Grunert) inside RANSAC, then robust Gauss-Newton
//! refinement of the reprojection error. Pinhole camera without distortion (the game renders one).
//!
//! Conventions follow COLMAP: `p_cam = R * p_world + t`, pixel = f * (x/z, y/z) + (cx, cy), with
//! pixel centres at +0.5.

pub type V3 = [f64; 3];
pub type M3 = [[f64; 3]; 3];

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub f: f64,
    pub cx: f64,
    pub cy: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub r: M3,
    pub t: V3,
}

impl Pose {
    pub fn transform(&self, p: &V3) -> V3 {
        add(&mat_vec(&self.r, p), &self.t)
    }

    /// Camera centre in world coordinates.
    pub fn center(&self) -> V3 {
        let rt = transpose(&self.r);
        let c = mat_vec(&rt, &self.t);
        [-c[0], -c[1], -c[2]]
    }

    /// Viewing direction (camera +z) in world coordinates.
    pub fn forward(&self) -> V3 {
        self.r[2]
    }

    fn reproj_err2(&self, cam: &Camera, x: &[f64; 2], p: &V3) -> f64 {
        let q = self.transform(p);
        if q[2] <= 1e-9 {
            return f64::INFINITY;
        }
        let u = cam.f * q[0] / q[2] + cam.cx - x[0];
        let v = cam.f * q[1] / q[2] + cam.cy - x[1];
        u * u + v * v
    }
}

// ------------------------------------------------------------------------------------------ vectors
pub fn dot(a: &V3, b: &V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn sub(a: &V3, b: &V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn add(a: &V3, b: &V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn scale(a: &V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub fn cross(a: &V3, b: &V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn norm(a: &V3) -> f64 {
    dot(a, a).sqrt()
}
pub fn normalize(a: &V3) -> V3 {
    let n = norm(a);
    if n > 0.0 { scale(a, 1.0 / n) } else { *a }
}
pub fn mat_vec(m: &M3, v: &V3) -> V3 {
    [dot(&m[0], v), dot(&m[1], v), dot(&m[2], v)]
}
pub fn transpose(m: &M3) -> M3 {
    [[m[0][0], m[1][0], m[2][0]], [m[0][1], m[1][1], m[2][1]], [m[0][2], m[1][2], m[2][2]]]
}
fn mat_mul(a: &M3, b: &M3) -> M3 {
    let bt = transpose(b);
    [[dot(&a[0], &bt[0]), dot(&a[0], &bt[1]), dot(&a[0], &bt[2])], [dot(&a[1], &bt[0]), dot(&a[1], &bt[1]), dot(&a[1], &bt[2])], [dot(&a[2], &bt[0]), dot(&a[2], &bt[1]), dot(&a[2], &bt[2])]]
}

/// Rotation matrix of an axis-angle vector (Rodrigues).
pub fn rodrigues(w: &V3) -> M3 {
    let th = norm(w);
    if th < 1e-12 {
        return [[1.0, -w[2], w[1]], [w[2], 1.0, -w[0]], [-w[1], w[0], 1.0]];
    }
    let k = scale(w, 1.0 / th);
    let (s, c) = th.sin_cos();
    let v = 1.0 - c;
    [
        [c + k[0] * k[0] * v, k[0] * k[1] * v - k[2] * s, k[0] * k[2] * v + k[1] * s],
        [k[1] * k[0] * v + k[2] * s, c + k[1] * k[1] * v, k[1] * k[2] * v - k[0] * s],
        [k[2] * k[0] * v - k[1] * s, k[2] * k[1] * v + k[0] * s, c + k[2] * k[2] * v],
    ]
}

// ------------------------------------------------------------------------------------ polynomials
#[derive(Clone, Copy)]
struct C64(f64, f64);
impl C64 {
    fn add(self, o: C64) -> C64 {
        C64(self.0 + o.0, self.1 + o.1)
    }
    fn sub(self, o: C64) -> C64 {
        C64(self.0 - o.0, self.1 - o.1)
    }
    fn mul(self, o: C64) -> C64 {
        C64(self.0 * o.0 - self.1 * o.1, self.0 * o.1 + self.1 * o.0)
    }
    fn div(self, o: C64) -> C64 {
        let d = o.0 * o.0 + o.1 * o.1;
        C64((self.0 * o.0 + self.1 * o.1) / d, (self.1 * o.0 - self.0 * o.1) / d)
    }
    fn abs(self) -> f64 {
        (self.0 * self.0 + self.1 * self.1).sqrt()
    }
}

/// Real roots of c[0] x^n + ... + c[n] (Durand-Kerner, polished by Newton steps on the real line).
fn real_roots(c: &[f64]) -> Vec<f64> {
    let n = c.len() - 1;
    if n == 0 || c[0].abs() < 1e-300 {
        return if n > 0 { real_roots(&c[1..]) } else { Vec::new() };
    }
    let a: Vec<f64> = c.iter().map(|v| v / c[0]).collect();
    let eval = |z: C64| -> C64 {
        let mut r = C64(1.0, 0.0);
        for k in 1..=n {
            r = r.mul(z).add(C64(a[k], 0.0));
        }
        r
    };
    let mut z: Vec<C64> = (0..n).map(|k| {
        let ang = 2.0 * std::f64::consts::PI * k as f64 / n as f64 + 0.4;
        C64(0.9 * ang.cos(), 0.9 * ang.sin())
    }).collect();
    let bound = 1.0 + a[1..].iter().fold(0.0f64, |m, v| m.max(v.abs()));
    for zi in z.iter_mut() {
        *zi = C64(zi.0 * bound, zi.1 * bound);
    }
    for _ in 0..200 {
        let mut moved = 0.0f64;
        for i in 0..n {
            let mut den = C64(1.0, 0.0);
            for j in 0..n {
                if i != j {
                    den = den.mul(z[i].sub(z[j]));
                }
            }
            if den.abs() < 1e-300 {
                continue;
            }
            let step = eval(z[i]).div(den);
            z[i] = z[i].sub(step);
            moved = moved.max(step.abs());
        }
        if moved < 1e-14 {
            break;
        }
    }
    let mut out = Vec::new();
    for zi in z {
        if zi.1.abs() <= 1e-6 * (1.0 + zi.0.abs()) {
            // Newton polish on the real line
            let mut x = zi.0;
            for _ in 0..4 {
                let (mut p, mut dp) = (1.0, 0.0);
                for k in 1..=n {
                    dp = dp * x + p;
                    p = p * x + a[k];
                }
                if dp.abs() < 1e-300 {
                    break;
                }
                x -= p / dp;
            }
            out.push(x);
        }
    }
    out
}

// ------------------------------------------------------------------------------- absolute orientation
/// Rigid transform (R, t) with `b_i ~ R a_i + t` (Horn's quaternion method).
fn horn(a: &[V3], b: &[V3]) -> Option<Pose> {
    let n = a.len() as f64;
    let ca = a.iter().fold([0.0; 3], |s, p| add(&s, p));
    let cb = b.iter().fold([0.0; 3], |s, p| add(&s, p));
    let ca = scale(&ca, 1.0 / n);
    let cb = scale(&cb, 1.0 / n);
    let mut s = [[0.0f64; 3]; 3];
    for (p, q) in a.iter().zip(b) {
        let p = sub(p, &ca);
        let q = sub(q, &cb);
        for i in 0..3 {
            for j in 0..3 {
                s[i][j] += p[i] * q[j];
            }
        }
    }
    let (sxx, sxy, sxz, syx, syy, syz, szx, szy, szz) = (s[0][0], s[0][1], s[0][2], s[1][0], s[1][1], s[1][2], s[2][0], s[2][1], s[2][2]);
    let nm = [
        [sxx + syy + szz, syz - szy, szx - sxz, sxy - syx],
        [syz - szy, sxx - syy - szz, sxy + syx, szx + sxz],
        [szx - sxz, sxy + syx, -sxx + syy - szz, syz + szy],
        [sxy - syx, szx + sxz, syz + szy, -sxx - syy + szz],
    ];
    let q = largest_eigvec4(nm)?;
    let (w, x, y, z) = (q[0], q[1], q[2], q[3]);
    let r = [
        [w * w + x * x - y * y - z * z, 2.0 * (x * y - w * z), 2.0 * (x * z + w * y)],
        [2.0 * (x * y + w * z), w * w - x * x + y * y - z * z, 2.0 * (y * z - w * x)],
        [2.0 * (x * z - w * y), 2.0 * (y * z + w * x), w * w - x * x - y * y + z * z],
    ];
    let t = sub(&cb, &mat_vec(&r, &ca));
    Some(Pose { r, t })
}

/// Eigenvector of the largest eigenvalue of a symmetric 4x4 matrix (cyclic Jacobi).
fn largest_eigvec4(mut a: [[f64; 4]; 4]) -> Option<[f64; 4]> {
    let mut v = [[0.0f64; 4]; 4];
    for i in 0..4 {
        v[i][i] = 1.0;
    }
    for _ in 0..50 {
        let mut off = 0.0;
        for p in 0..4 {
            for q in p + 1..4 {
                off += a[p][q] * a[p][q];
            }
        }
        if off < 1e-24 {
            break;
        }
        for p in 0..4 {
            for q in p + 1..4 {
                if a[p][q].abs() < 1e-300 {
                    continue;
                }
                let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
                let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                let t = if theta == 0.0 { 1.0 } else { t };
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for k in 0..4 {
                    let akp = a[k][p];
                    let akq = a[k][q];
                    a[k][p] = c * akp - s * akq;
                    a[k][q] = s * akp + c * akq;
                }
                for k in 0..4 {
                    let apk = a[p][k];
                    let aqk = a[q][k];
                    a[p][k] = c * apk - s * aqk;
                    a[q][k] = s * apk + c * aqk;
                }
                for k in 0..4 {
                    let vkp = v[k][p];
                    let vkq = v[k][q];
                    v[k][p] = c * vkp - s * vkq;
                    v[k][q] = s * vkp + c * vkq;
                }
            }
        }
    }
    let mut best = 0;
    for i in 1..4 {
        if a[i][i] > a[best][best] {
            best = i;
        }
    }
    let q = [v[0][best], v[1][best], v[2][best], v[3][best]];
    let n = (q.iter().map(|x| x * x).sum::<f64>()).sqrt();
    if !n.is_finite() || n < 1e-12 {
        return None;
    }
    Some([q[0] / n, q[1] / n, q[2] / n, q[3] / n])
}

// ---------------------------------------------------------------------------------------------- P3P
/// Grunert's P3P: up to four poses from three bearing vectors (unit, camera frame) and world points.
pub fn p3p(y: &[V3; 3], x: &[V3; 3]) -> Vec<Pose> {
    let a = norm(&sub(&x[1], &x[2]));
    let b = norm(&sub(&x[0], &x[2]));
    let c = norm(&sub(&x[0], &x[1]));
    if a < 1e-9 || b < 1e-9 || c < 1e-9 {
        return Vec::new();
    }
    let ca = dot(&y[1], &y[2]);
    let cb = dot(&y[0], &y[2]);
    let cg = dot(&y[0], &y[1]);
    let (a2, b2, c2) = (a * a, b * b, c * c);
    let amc = (a2 - c2) / b2;
    let apc = (a2 + c2) / b2;
    let bmc = (b2 - c2) / b2;
    let bma = (b2 - a2) / b2;
    let a4 = (amc - 1.0).powi(2) - 4.0 * c2 / b2 * ca * ca;
    let a3 = 4.0 * (amc * (1.0 - amc) * cb - (1.0 - apc) * ca * cg + 2.0 * c2 / b2 * ca * ca * cb);
    let a2c = 2.0 * (amc * amc - 1.0 + 2.0 * amc * amc * cb * cb + 2.0 * bmc * ca * ca - 4.0 * apc * ca * cb * cg + 2.0 * bma * cg * cg);
    let a1 = 4.0 * (-amc * (1.0 + amc) * cb + 2.0 * a2 / b2 * cg * cg * cb - (1.0 - apc) * ca * cg);
    let a0 = (1.0 + amc).powi(2) - 4.0 * a2 / b2 * cg * cg;
    let mut out = Vec::new();
    for v in real_roots(&[a4, a3, a2c, a1, a0]) {
        if v <= 0.0 {
            continue;
        }
        let den = 2.0 * (cg - v * ca);
        if den.abs() < 1e-12 {
            continue;
        }
        let u = ((-1.0 + amc) * v * v - 2.0 * amc * cb * v + 1.0 + amc) / den;
        if u <= 0.0 {
            continue;
        }
        let d = 1.0 + v * v - 2.0 * v * cb;
        if d <= 1e-12 {
            continue;
        }
        let s1 = (b2 / d).sqrt();
        let s2 = u * s1;
        let s3 = v * s1;
        let pc = [scale(&y[0], s1), scale(&y[1], s2), scale(&y[2], s3)];
        if let Some(p) = horn(x, &pc) {
            out.push(p);
        }
    }
    out
}

// ------------------------------------------------------------------------------------------ RANSAC
pub struct PnpResult {
    pub pose: Pose,
    pub inliers: Vec<bool>,
    pub num_inliers: usize,
}

/// Small deterministic PRNG (xorshift) so results are reproducible.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// RANSAC over P3P with an adaptive iteration count, then refinement on the inliers.
/// `x2` are pixel coordinates (COLMAP convention), `x3` world points.
pub fn ransac_pnp(x2: &[[f64; 2]], x3: &[V3], cam: &Camera, max_err_px: f64, max_iter: usize) -> Option<PnpResult> {
    let n = x2.len();
    if n < 4 || x3.len() != n {
        return None;
    }
    let bear: Vec<V3> = x2.iter().map(|p| normalize(&[(p[0] - cam.cx) / cam.f, (p[1] - cam.cy) / cam.f, 1.0])).collect();
    let thr2 = max_err_px * max_err_px;
    let mut rng = Rng(0x9E3779B97F4A7C15 ^ n as u64);
    let mut best: Option<(Pose, usize)> = None;
    let mut iters = max_iter;
    let mut it = 0;
    while it < iters {
        it += 1;
        let i = rng.below(n);
        let mut j = rng.below(n);
        while j == i {
            j = rng.below(n);
        }
        let mut k = rng.below(n);
        while k == i || k == j {
            k = rng.below(n);
        }
        for pose in p3p(&[bear[i], bear[j], bear[k]], &[x3[i], x3[j], x3[k]]) {
            let cnt = (0..n).filter(|&m| pose.reproj_err2(cam, &x2[m], &x3[m]) < thr2).count();
            if best.as_ref().map_or(true, |b| cnt > b.1) {
                best = Some((pose, cnt));
                let w = cnt as f64 / n as f64;
                let need = ((1.0 - 0.999f64).ln() / (1.0 - w.powi(3)).max(1e-12).ln()).ceil();
                if need.is_finite() {
                    iters = iters.min((need as usize).max(30));
                }
            }
        }
    }
    let (mut pose, _) = best?;
    let mut inl: Vec<bool> = (0..n).map(|m| pose.reproj_err2(cam, &x2[m], &x3[m]) < thr2).collect();
    for _ in 0..3 {
        let idx: Vec<usize> = (0..n).filter(|&m| inl[m]).collect();
        if idx.len() < 4 {
            break;
        }
        pose = refine(&pose, cam, &idx.iter().map(|&m| x2[m]).collect::<Vec<_>>(), &idx.iter().map(|&m| x3[m]).collect::<Vec<_>>(), max_err_px);
        inl = (0..n).map(|m| pose.reproj_err2(cam, &x2[m], &x3[m]) < thr2).collect();
    }
    let num = inl.iter().filter(|b| **b).count();
    Some(PnpResult { pose, inliers: inl, num_inliers: num })
}

/// Gauss-Newton on the reprojection error with Huber weights (left-multiplied rotation update).
pub fn refine(pose: &Pose, cam: &Camera, x2: &[[f64; 2]], x3: &[V3], huber_px: f64) -> Pose {
    let mut p = *pose;
    for _ in 0..12 {
        let mut jtj = [[0.0f64; 6]; 6];
        let mut jtr = [0.0f64; 6];
        for (x, w) in x2.iter().zip(x3) {
            let rx = mat_vec(&p.r, w);
            let q = add(&rx, &p.t);
            if q[2] <= 1e-9 {
                continue;
            }
            let iz = 1.0 / q[2];
            let ru = cam.f * q[0] * iz + cam.cx - x[0];
            let rv = cam.f * q[1] * iz + cam.cy - x[1];
            let e = (ru * ru + rv * rv).sqrt();
            let wt = if e <= huber_px { 1.0 } else { huber_px / e };
            // d(u,v)/dq
            let du = [cam.f * iz, 0.0, -cam.f * q[0] * iz * iz];
            let dv = [0.0, cam.f * iz, -cam.f * q[1] * iz * iz];
            // dq/domega = -[rx]x ; dq/dt = I
            let ju = jac_row(&du, &rx);
            let jv = jac_row(&dv, &rx);
            for a in 0..6 {
                jtr[a] += wt * (ju[a] * ru + jv[a] * rv);
                for b in 0..6 {
                    jtj[a][b] += wt * (ju[a] * ju[b] + jv[a] * jv[b]);
                }
            }
        }
        for (a, row) in jtj.iter_mut().enumerate() {
            row[a] *= 1.0 + 1e-6;
        }
        let Some(d) = solve6(jtj, jtr.map(|v| -v)) else { break };
        let rot = rodrigues(&[d[0], d[1], d[2]]);
        p = Pose { r: mat_mul(&rot, &p.r), t: add(&mat_vec(&rot, &p.t), &[d[3], d[4], d[5]]) };
        if d.iter().map(|v| v * v).sum::<f64>() < 1e-18 {
            break;
        }
    }
    p
}

fn jac_row(dq: &V3, rx: &V3) -> [f64; 6] {
    // dq/domega = -[rx]x  =>  row . (-[rx]x) = rx x row  (as a row vector)
    let c = cross(rx, dq);
    [c[0], c[1], c[2], dq[0], dq[1], dq[2]]
}

fn solve6(mut a: [[f64; 6]; 6], mut b: [f64; 6]) -> Option<[f64; 6]> {
    for col in 0..6 {
        let piv = (col..6).max_by(|&i, &j| a[i][col].abs().partial_cmp(&a[j][col].abs()).unwrap())?;
        if a[piv][col].abs() < 1e-15 {
            return None;
        }
        a.swap(col, piv);
        b.swap(col, piv);
        for r in col + 1..6 {
            let f = a[r][col] / a[col][col];
            for c in col..6 {
                a[r][c] -= f * a[col][c];
            }
            b[r] -= f * b[col];
        }
    }
    let mut x = [0.0f64; 6];
    for r in (0..6).rev() {
        let mut s = b[r];
        for c in r + 1..6 {
            s -= a[r][c] * x[c];
        }
        x[r] = s / a[r][r];
    }
    Some(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth(seed: u64, n: usize, outliers: usize) -> (Pose, Camera, Vec<[f64; 2]>, Vec<V3>) {
        let mut rng = Rng(seed);
        let mut uni = move || (rng.next() % 1_000_000) as f64 / 1_000_000.0;
        let cam = Camera { f: 980.0, cx: 640.0, cy: 360.0 };
        let r = rodrigues(&[0.3 * uni() - 0.15, 2.0 * uni() - 1.0, 0.2 * uni() - 0.1]);
        let t = [uni() * 2.0 - 1.0, uni() - 0.5, uni() * 3.0];
        let pose = Pose { r, t };
        let rt = transpose(&r);
        let mut x2 = Vec::new();
        let mut x3 = Vec::new();
        while x2.len() < n {
            let u = uni() * 1280.0;
            let v = uni() * 720.0;
            let z = 2.0 + uni() * 20.0;
            let pc = [(u - cam.cx) / cam.f * z, (v - cam.cy) / cam.f * z, z];
            let pw = mat_vec(&rt, &sub(&pc, &t));
            x3.push(pw);
            let noise = if x2.len() < outliers { [uni() * 400.0 - 200.0, uni() * 400.0 - 200.0] } else { [uni() - 0.5, uni() - 0.5] };
            x2.push([u + noise[0], v + noise[1]]);
        }
        (pose, cam, x2, x3)
    }

    #[test]
    fn p3p_recovers_exact_pose() {
        let (pose, cam, x2, x3) = synth(7, 3, 0);
        let y: Vec<V3> = x2.iter().map(|p| normalize(&[(p[0] - cam.cx) / cam.f, (p[1] - cam.cy) / cam.f, 1.0])).collect();
        let sols = p3p(&[y[0], y[1], y[2]], &[x3[0], x3[1], x3[2]]);
        assert!(!sols.is_empty());
        let c = pose.center();
        let best = sols.iter().map(|s| norm(&sub(&s.center(), &c))).fold(f64::INFINITY, f64::min);
        assert!(best < 0.05, "closest centre off by {best}");
    }

    #[test]
    fn ransac_handles_outliers() {
        for seed in 1..6u64 {
            let (pose, cam, x2, x3) = synth(seed * 31, 200, 80);
            let r = ransac_pnp(&x2, &x3, &cam, 4.0, 2000).expect("pose");
            let dc = norm(&sub(&r.pose.center(), &pose.center()));
            let df = norm(&sub(&r.pose.forward(), &pose.forward()));
            assert!(r.num_inliers >= 110, "seed {seed}: inliers {}", r.num_inliers);
            assert!(dc < 0.05 && df < 0.01, "seed {seed}: centre {dc} forward {df}");
        }
    }
}
