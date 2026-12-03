//! Survey walks: ground truth for the stage models from a walk in さんぽ (Recon). The player stops, opens
//! the map (X), turns the camera while the map is open, closes it and walks on. While the map is open
//! the own badge only turns, about the pixel that is the player's position: that turning centre,
//! fitted over every frame of the view, is the stop's ground truth (more exact than one frame's
//! badge, and free of which pixel of the icon is "the position").
//!
//! In さんぽ the badge turns with the camera heading and has two shapes: the humanoid head and the squid
//! (when swimming). Each shape is a three-channel template (white parts, dark parts, colourfulness:
//! independent of the ink colour) matched at every angle under a round mask, by normalised
//! cross-correlation (OpenCV's masked TM_CCOEFF_NORMED). A hit at angle a lies at c - M(a) d: c the
//! turning centre, d the template centre's offset from it (one per shape, shared by all stops), M the
//! rotation the template was turned by. `fit_centres` solves for every c and d.

use crate::frame::Frame;

/// Half size of a badge template (1280x720 pixels).
pub const RB: usize = 18;
const D: usize = 2 * RB;
/// channel weights: white parts, dark parts, colourfulness
const W3: [f32; 3] = [0.4, 0.3, 0.3];
pub const COARSE_DEG: i32 = 10;
pub const FINE_DEG: i32 = 2;
/// flat places (blurred game view, plain floor) correlate with noise: the icon has strong contrast
pub const MIN_STD: f32 = 30.0;
/// parts of the map screen that are never the map: plates, buttons, weapon list, close button, clock
/// (x0, y0, x1, y1 in 1280x720, as tools/stage3d/groundtruth.py)
pub const EXCLUDE: [(i32, i32, i32, i32); 8] = [
    (0, 0, 135, 115),
    (455, 10, 825, 105),
    (995, 15, 1265, 225),
    (5, 305, 375, 405),
    (905, 305, 1275, 405),
    (5, 610, 335, 705),
    (515, 615, 765, 705),
    (1145, 645, 1280, 720),
];

/// One channel image (row-major).
#[derive(Clone)]
pub struct Plane {
    pub w: usize,
    pub h: usize,
    pub v: Vec<f32>,
}

impl Plane {
    fn at(&self, x: usize, y: usize) -> f32 {
        self.v[y * self.w + x]
    }

    /// Bilinear sample with the border repeated.
    fn sample(&self, x: f64, y: f64) -> f32 {
        let x = x.clamp(0.0, (self.w - 1) as f64);
        let y = y.clamp(0.0, (self.h - 1) as f64);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (fx, fy) = ((x - x0 as f64) as f32, (y - y0 as f64) as f32);
        let a = self.at(x0, y0) * (1.0 - fx) + self.at(x1, y0) * fx;
        let b = self.at(x0, y1) * (1.0 - fx) + self.at(x1, y1) * fx;
        a * (1.0 - fy) + b * fy
    }

    /// Half size, 2x2 averages.
    fn half(&self) -> Plane {
        let (w, h) = (self.w / 2, self.h / 2);
        let mut v = vec![0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                v[y * w + x] = 0.25 * (self.at(2 * x, 2 * y) + self.at(2 * x + 1, 2 * y) + self.at(2 * x, 2 * y + 1) + self.at(2 * x + 1, 2 * y + 1));
            }
        }
        Plane { w, h, v }
    }
}

/// White parts (outline, eyes), dark parts (pupils, rim) and colourfulness of a BGR frame.
pub fn channels(f: &Frame) -> [Plane; 3] {
    let n = f.width * f.height;
    let (mut wh, mut dk, mut co) = (vec![0f32; n], vec![0f32; n], vec![0f32; n]);
    for (i, p) in f.data.chunks_exact(3).enumerate() {
        let mn = p[0].min(p[1]).min(p[2]) as f32;
        let mx = p[0].max(p[1]).max(p[2]) as f32;
        wh[i] = (mn - 0.6 * (mx - mn)).clamp(0.0, 255.0);
        dk[i] = 255.0 - mx;
        co[i] = mx - mn;
    }
    let mk = |v| Plane { w: f.width, h: f.height, v };
    [mk(wh), mk(dk), mk(co)]
}

/// The badge shapes (head, squid), three channels each, centred on the icon's turning centre as set
/// by eye on a zoomed crop of the seed frame.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct BadgeTemplates {
    /// [shape][channel] D x D values
    pub shapes: Vec<Vec<Vec<f32>>>,
}

pub const TEMPLATE_FILE: &str = "position/templates/own_badge_survey.json";

impl BadgeTemplates {
    /// A D x D cut of each channel centred on (x, y) (OpenCV's getRectSubPix: pixel i at x - RB + 0.5 + i).
    pub fn from_seeds(seeds: &[(Frame, f64, f64)]) -> BadgeTemplates {
        let shapes = seeds
            .iter()
            .map(|(f, x, y)| {
                channels(f)
                    .iter()
                    .map(|p| {
                        let mut out = Vec::with_capacity(D * D);
                        for j in 0..D {
                            for i in 0..D {
                                out.push(p.sample(x - RB as f64 + 0.5 + i as f64, y - RB as f64 + 0.5 + j as f64));
                            }
                        }
                        out
                    })
                    .collect()
            })
            .collect();
        BadgeTemplates { shapes }
    }

    pub fn load() -> anyhow::Result<BadgeTemplates> {
        crate::config::read_data_json(TEMPLATE_FILE).ok_or_else(|| anyhow::anyhow!("{TEMPLATE_FILE} missing: run `s3 survey scan --seed ...` once"))
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let p = crate::config::data_dir().join(TEMPLATE_FILE);
        std::fs::write(&p, serde_json::to_string(self)?)?;
        Ok(())
    }
}

/// Rows of the round mask: (row, first column, end column) for a template of size `d`.
fn disc(d: usize) -> Vec<(usize, usize, usize)> {
    let c = d as f64 / 2.0;
    let r2 = (c - 1.0) * (c - 1.0);
    let mut rows = Vec::new();
    for y in 0..d {
        let dy = y as f64 + 0.5 - c;
        let xs: Vec<usize> = (0..d).filter(|&x| (x as f64 + 0.5 - c).powi(2) + dy * dy <= r2).collect();
        if let (Some(&a), Some(&b)) = (xs.first(), xs.last()) {
            rows.push((y, a, b + 1));
        }
    }
    rows
}

/// A template turned by `deg` about its centre (OpenCV getRotationMatrix2D + warpAffine, bilinear,
/// border repeated): the content at offset v from the centre moves to M v, M = [[c, s], [-s, c]].
fn rotate(t: &[f32], d: usize, deg: f64) -> Vec<f32> {
    let p = Plane { w: d, h: d, v: t.to_vec() };
    let (s, c) = deg.to_radians().sin_cos();
    let ctr = d as f64 / 2.0 - 0.5;
    let mut out = vec![0f32; d * d];
    for y in 0..d {
        for x in 0..d {
            let (dx, dy) = (x as f64 - ctr, y as f64 - ctr);
            // source = centre + M^T (dst - centre)
            out[y * d + x] = p.sample(ctr + c * dx - s * dy, ctr + s * dx + c * dy);
        }
    }
    out
}

/// Zero-mean (under the mask) template rows and its norm.
struct Prepared {
    d: usize,
    rows: Vec<(usize, usize, usize)>,
    t: Vec<f32>,
    norm: f32,
}

fn prepare(t: &[f32], d: usize, rows: &[(usize, usize, usize)]) -> Prepared {
    let n: usize = rows.iter().map(|r| r.2 - r.1).sum();
    let mean = rows.iter().map(|&(y, a, b)| t[y * d + a..y * d + b].iter().sum::<f32>()).sum::<f32>() / n as f32;
    let mut z = vec![0f32; d * d];
    let mut ss = 0f32;
    for &(y, a, b) in rows {
        for x in a..b {
            let v = t[y * d + x] - mean;
            z[y * d + x] = v;
            ss += v * v;
        }
    }
    Prepared { d, rows: rows.to_vec(), t: z, norm: ss.sqrt() }
}

/// Per-position masked sums of an image channel (for the patch variance), from row prefix sums.
struct Stats {
    /// positions are (x, y) of the template's top-left, x < pw, y < ph
    pw: usize,
    ph: usize,
    n: f32,
    /// sqrt of the masked sum of squares about the mean, per position
    sd: Vec<f32>,
}

fn stats(p: &Plane, d: usize, rows: &[(usize, usize, usize)]) -> Stats {
    let (pw, ph) = (p.w + 1 - d, p.h + 1 - d);
    let w1 = p.w + 1;
    let mut s1 = vec![0f64; w1 * p.h];
    let mut s2 = vec![0f64; w1 * p.h];
    for y in 0..p.h {
        for x in 0..p.w {
            let v = p.v[y * p.w + x] as f64;
            s1[y * w1 + x + 1] = s1[y * w1 + x] + v;
            s2[y * w1 + x + 1] = s2[y * w1 + x] + v * v;
        }
    }
    let n: usize = rows.iter().map(|r| r.2 - r.1).sum();
    let mut sd = vec![0f32; pw * ph];
    for oy in 0..ph {
        for ox in 0..pw {
            let (mut a, mut b) = (0f64, 0f64);
            for &(y, x0, x1) in rows {
                let r = (oy + y) * w1 + ox;
                a += s1[r + x1] - s1[r + x0];
                b += s2[r + x1] - s2[r + x0];
            }
            sd[oy * pw + ox] = (b - a * a / n as f64).max(0.0).sqrt() as f32;
        }
    }
    Stats { pw, ph, n: n as f32, sd }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0f32; 8];
    let n8 = a.len() / 8 * 8;
    for i in (0..n8).step_by(8) {
        for k in 0..8 {
            acc[k] += a[i + k] * b[i + k];
        }
    }
    let mut s: f32 = acc.iter().sum();
    for i in n8..a.len() {
        s += a[i] * b[i];
    }
    s
}

/// Masked NCC of one prepared template at position (ox, oy) of a channel (`None` on a flat patch).
fn ncc_at(p: &Plane, st: &Stats, t: &Prepared, ox: usize, oy: usize) -> Option<f32> {
    let sd = st.sd[oy * st.pw + ox];
    if sd <= 1e-3 || t.norm <= 1e-6 {
        return None;
    }
    let mut cross = 0f32;
    for &(y, a, b) in &t.rows {
        let r = (oy + y) * p.w + ox;
        cross += dot(&p.v[r + a..r + b], &t.t[y * t.d + a..y * t.d + b]);
    }
    Some(cross / (sd * t.norm))
}

/// A badge hit: template centre (x, y) in 1280x720 pixels (+0.5: match corner + RB, as OpenCV's
/// convention in the Python tools), score, angle (degrees), shape.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Hit {
    pub x: f64,
    pub y: f64,
    pub score: f32,
    pub angle: i32,
    pub shape: usize,
}

/// The frame prepared for searching: channels at full and half size and their patch statistics.
pub struct Searcher<'a> {
    tpl: &'a BadgeTemplates,
    full: [Plane; 3],
    full_st: Vec<Stats>,
    rows: Vec<(usize, usize, usize)>,
    /// contrast of the gray image per full-size position
    gray_sd: Stats,
}

impl<'a> Searcher<'a> {
    pub fn new(tpl: &'a BadgeTemplates, frame: &Frame) -> Searcher<'a> {
        let f = if frame.width != 1280 || frame.height != 720 { frame.resize(1280, 720) } else { frame.clone() };
        let full = channels(&f);
        let rows = disc(D);
        let full_st = full.iter().map(|p| stats(p, D, &rows)).collect();
        let g = Plane { w: f.width, h: f.height, v: f.gray().into_iter().map(f32::from).collect() };
        // the contrast gate uses the whole square (as the Python tool's box filter)
        let square: Vec<(usize, usize, usize)> = (0..D).map(|y| (y, 0, D)).collect();
        let gray_sd = stats(&g, D, &square);
        Searcher { tpl, full, full_st, rows, gray_sd }
    }

    /// Position (template top-left) may hold the badge: not on a panel, enough contrast.
    fn allowed(&self, ox: usize, oy: usize) -> bool {
        let (cx, cy) = ((ox + RB) as i32, (oy + RB) as i32);
        if EXCLUDE.iter().any(|&(x0, y0, x1, y1)| cx >= x0 && cx < x1 && cy >= y0 && cy < y1) {
            return false;
        }
        self.gray_sd.sd[oy * self.gray_sd.pw + ox] / (self.gray_sd.n).sqrt() >= MIN_STD
    }

    fn score_full(&self, ts: &[Prepared], ox: usize, oy: usize) -> f32 {
        let mut s = 0f32;
        for c in 0..3 {
            match ncc_at(&self.full[c], &self.full_st[c], &ts[c], ox, oy) {
                Some(v) => s += W3[c] * v,
                None => return -1.0,
            }
        }
        s
    }

    fn prepared(&self, shape: usize, deg: i32, d: usize, rows: &[(usize, usize, usize)], half: bool) -> Vec<Prepared> {
        self.tpl.shapes[shape]
            .iter()
            .map(|t| {
                let r = rotate(t, D, deg as f64);
                if half {
                    let p = Plane { w: D, h: D, v: r }.half();
                    prepare(&p.v, d, rows)
                } else {
                    prepare(&r, d, rows)
                }
            })
            .collect()
    }

    /// Best hit with the template's top-left in [x0, x1) x [y0, y1) (full size), every shape and angle
    /// in `angles` (coarse), refined at FINE_DEG and +-1 px... within the box.
    fn search_box(&self, x0: usize, y0: usize, x1: usize, y1: usize, angles: &[i32], shapes: &[usize]) -> Option<Hit> {
        use rayon::prelude::*;
        let pw = self.full_st[0].pw;
        let ph = self.full_st[0].ph;
        let (x1, y1) = (x1.min(pw), y1.min(ph));
        if x0 >= x1 || y0 >= y1 {
            return None;
        }
        let jobs: Vec<(usize, i32)> = shapes.iter().flat_map(|&s| angles.iter().map(move |&a| (s, a))).collect();
        let best = jobs
            .par_iter()
            .map(|&(s, a)| {
                let ts = self.prepared(s, a, D, &self.rows, false);
                let mut b: Option<Hit> = None;
                for oy in y0..y1 {
                    for ox in x0..x1 {
                        if !self.allowed(ox, oy) {
                            continue;
                        }
                        let v = self.score_full(&ts, ox, oy);
                        if b.map_or(true, |h| v > h.score) {
                            b = Some(Hit { x: (ox + RB) as f64, y: (oy + RB) as f64, score: v, angle: a, shape: s });
                        }
                    }
                }
                b
            })
            .flatten()
            .max_by(|a, b| a.score.partial_cmp(&b.score).unwrap_or(std::cmp::Ordering::Equal))?;
        Some(self.refine(best))
    }

    /// Finer angle (FINE_DEG steps within a coarse step) and position (+-4 px) around a hit.
    fn refine(&self, h: Hit) -> Hit {
        let pw = self.full_st[0].pw;
        let ph = self.full_st[0].ph;
        let (cx, cy) = (h.x as usize - RB, h.y as usize - RB);
        let mut best = h;
        let mut da = -COARSE_DEG + FINE_DEG;
        while da < COARSE_DEG {
            if da != 0 {
                let ts = self.prepared(h.shape, h.angle + da, D, &self.rows, false);
                for oy in cy.saturating_sub(4)..(cy + 5).min(ph) {
                    for ox in cx.saturating_sub(4)..(cx + 5).min(pw) {
                        if !self.allowed(ox, oy) {
                            continue;
                        }
                        let v = self.score_full(&ts, ox, oy);
                        if v > best.score {
                            best = Hit { x: (ox + RB) as f64, y: (oy + RB) as f64, score: v, angle: (h.angle + da).rem_euclid(360), shape: h.shape };
                        }
                    }
                }
            }
            da += FINE_DEG;
        }
        best.angle = best.angle.rem_euclid(360);
        best
    }

    /// The badge anywhere on the screen: every shape and COARSE_DEG angle at half size, the best
    /// few places refined at full size.
    pub fn find(&self) -> Option<Hit> {
        use rayon::prelude::*;
        let half: Vec<Plane> = self.full.iter().map(|p| p.half()).collect();
        let d2 = D / 2;
        let rows2 = disc(d2);
        let st2: Vec<Stats> = half.iter().map(|p| stats(p, d2, &rows2)).collect();
        let (pw, ph) = (st2[0].pw, st2[0].ph);
        let angles: Vec<i32> = (0..360).step_by(COARSE_DEG as usize).collect();
        let jobs: Vec<(usize, i32)> = (0..self.tpl.shapes.len()).flat_map(|s| angles.iter().map(move |&a| (s, a))).collect();
        // the best score of each half-size position over all shapes and angles
        let maps: Vec<(Vec<f32>, usize, i32)> = jobs
            .par_iter()
            .map(|&(s, a)| {
                let ts = self.prepared(s, a, d2, &rows2, true);
                let mut m = vec![-1f32; pw * ph];
                for oy in 0..ph {
                    for ox in 0..pw {
                        // the full-size gates at the matching place
                        if !self.allowed((2 * ox).min(self.gray_sd.pw - 1), (2 * oy).min(self.gray_sd.ph - 1)) {
                            continue;
                        }
                        let mut v = 0f32;
                        let mut ok = true;
                        for c in 0..3 {
                            match ncc_at(&half[c], &st2[c], &ts[c], ox, oy) {
                                Some(x) => v += W3[c] * x,
                                None => {
                                    ok = false;
                                    break;
                                }
                            }
                        }
                        if ok {
                            m[oy * pw + ox] = v;
                        }
                    }
                }
                (m, s, a)
            })
            .collect();
        let mut best = vec![-1f32; pw * ph];
        let mut arg = vec![(0usize, 0i32); pw * ph];
        for (m, s, a) in &maps {
            for i in 0..m.len() {
                if m[i] > best[i] {
                    best[i] = m[i];
                    arg[i] = (*s, *a);
                }
            }
        }
        // the best few separate places, each refined at full size (its shape, nearby angles)
        let mut out: Option<Hit> = None;
        for _ in 0..4 {
            let (i, &v) = best.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))?;
            if v <= -1.0 {
                break;
            }
            let (ox, oy) = (i % pw, i / pw);
            let (s, a) = arg[i];
            let (fx, fy) = (2 * ox, 2 * oy);
            let angs: Vec<i32> = vec![a - COARSE_DEG, a, a + COARSE_DEG];
            if let Some(h) = self.search_box(fx.saturating_sub(3), fy.saturating_sub(3), fx + 4, fy + 4, &angs, &[s]) {
                if out.map_or(true, |o| h.score > o.score) {
                    out = Some(h);
                }
            }
            for yy in oy.saturating_sub(8)..(oy + 9).min(ph) {
                for xx in ox.saturating_sub(8)..(ox + 9).min(pw) {
                    best[yy * pw + xx] = -1.0;
                }
            }
        }
        out
    }

    /// The badge near a previous hit (tracking): every shape, angles within `turn` degrees of the
    /// previous one, positions within `win` px.
    pub fn follow(&self, prev: &Hit, win: usize, turn: i32) -> Option<Hit> {
        let (cx, cy) = (prev.x as usize - RB, prev.y as usize - RB);
        let mut angles = Vec::new();
        let mut a = -turn;
        while a <= turn {
            angles.push((prev.angle + a).rem_euclid(360));
            a += COARSE_DEG;
        }
        let shapes: Vec<usize> = (0..self.tpl.shapes.len()).collect();
        self.search_box(cx.saturating_sub(win), cy.saturating_sub(win), cx + win + 1, cy + win + 1, &angles, &shapes)
    }

    /// Like `follow` with every angle (after a frame where the badge was not found).
    pub fn near(&self, x: f64, y: f64, win: usize) -> Option<Hit> {
        let (cx, cy) = ((x as usize).saturating_sub(RB), (y as usize).saturating_sub(RB));
        let angles: Vec<i32> = (0..360).step_by(COARSE_DEG as usize).collect();
        let shapes: Vec<usize> = (0..self.tpl.shapes.len()).collect();
        self.search_box(cx.saturating_sub(win), cy.saturating_sub(win), cx + win + 1, cy + win + 1, &angles, &shapes)
    }
}

/// The rotation a template was turned by (content at v moves to M v).
fn rot2(deg: f64) -> [[f64; 2]; 2] {
    let (s, c) = deg.to_radians().sin_cos();
    [[c, s], [-s, c]]
}

/// The fit of `fit_centres`.
pub struct CentreFit {
    /// per stop: turning centre (None: no hits)
    pub centres: Vec<Option<[f64; 2]>>,
    /// per shape: offset d of the template centre (x = c - M d)
    pub offsets: Vec<[f64; 2]>,
    /// per stop, per hit: distance from the fit (px) and whether it was used
    pub resid: Vec<Vec<f64>>,
    pub used: Vec<Vec<bool>>,
}

/// Least squares for every stop's centre and every shape's offset; hits farther than `tol` px from
/// the fit are dropped and the fit repeated. The centres are eliminated: with the offsets fixed each
/// centre is the mean of x + M d over its hits, which leaves a small system for the offsets.
pub fn fit_centres(tracks: &[Vec<Hit>], shapes: usize, iters: usize, tol: f64) -> CentreFit {
    let mut used: Vec<Vec<bool>> = tracks.iter().map(|h| vec![true; h.len()]).collect();
    let nd = 2 * shapes;
    let mut d = vec![0f64; nd];
    for it in 0..iters {
        // normal equations for d: sum over hits of (A_i d + b_i)^2 with the centre eliminated
        let mut ata = vec![0f64; nd * nd];
        let mut atb = vec![0f64; nd];
        for (h, u) in tracks.iter().zip(&used) {
            let idx: Vec<usize> = (0..h.len()).filter(|&i| u[i]).collect();
            if idx.is_empty() {
                continue;
            }
            let n = idx.len() as f64;
            // mean of x and of the per-shape M blocks over the stop's used hits
            let mut xm = [0f64; 2];
            // am[q][col]: mean over the hits of row q of their M block, in their shape's columns
            let mut am = vec![vec![0f64; nd]; 2];
            for &i in &idx {
                let m = rot2(h[i].angle as f64);
                xm[0] += h[i].x / n;
                xm[1] += h[i].y / n;
                for q in 0..2 {
                    for k in 0..2 {
                        am[q][2 * h[i].shape + k] += m[q][k] / n;
                    }
                }
            }
            for &i in &idx {
                let m = rot2(h[i].angle as f64);
                let x = [h[i].x, h[i].y];
                for q in 0..2 {
                    // residual = (x - xm) + (M_i - Mbar) d   (x = c - M d  =>  c = x + M d)
                    let mut row = vec![0f64; nd];
                    for k in 0..2 {
                        row[2 * h[i].shape + k] += m[q][k];
                    }
                    for c in 0..nd {
                        row[c] -= am[q][c];
                    }
                    let b = x[q] - xm[q];
                    for r in 0..nd {
                        atb[r] -= row[r] * b;
                        for c in 0..nd {
                            ata[r * nd + c] += row[r] * row[c];
                        }
                    }
                }
            }
        }
        d = solve(&ata, &atb, nd);
        if it + 1 == iters {
            break;
        }
        let (_, res) = centres_for(tracks, &used, &d);
        for (s, r) in res.iter().enumerate() {
            used[s] = r.iter().map(|&e| e <= tol).collect();
            if used[s].iter().filter(|&&u| u).count() < 2 && !r.is_empty() {
                // keep the two best hits so the stop still has a centre
                let mut o: Vec<usize> = (0..r.len()).collect();
                o.sort_by(|a, b| r[*a].partial_cmp(&r[*b]).unwrap());
                used[s] = vec![false; r.len()];
                for &i in o.iter().take(2) {
                    used[s][i] = true;
                }
            }
        }
    }
    let (centres, resid) = centres_for(tracks, &used, &d);
    CentreFit { centres, offsets: (0..shapes).map(|s| [d[2 * s], d[2 * s + 1]]).collect(), resid, used }
}

fn centres_for(tracks: &[Vec<Hit>], used: &[Vec<bool>], d: &[f64]) -> (Vec<Option<[f64; 2]>>, Vec<Vec<f64>>) {
    let pred = |h: &Hit| {
        let m = rot2(h.angle as f64);
        let ds = [d[2 * h.shape], d[2 * h.shape + 1]];
        [h.x + m[0][0] * ds[0] + m[0][1] * ds[1], h.y + m[1][0] * ds[0] + m[1][1] * ds[1]]
    };
    let mut cs = Vec::new();
    let mut rs = Vec::new();
    for (h, u) in tracks.iter().zip(used) {
        let pts: Vec<[f64; 2]> = h.iter().zip(u).filter(|(_, &u)| u).map(|(h, _)| pred(h)).collect();
        if pts.is_empty() {
            cs.push(None);
            rs.push(Vec::new());
            continue;
        }
        let n = pts.len() as f64;
        let c = [pts.iter().map(|p| p[0]).sum::<f64>() / n, pts.iter().map(|p| p[1]).sum::<f64>() / n];
        rs.push(h.iter().map(|h| {
            let p = pred(h);
            ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)).sqrt()
        }).collect());
        cs.push(Some(c));
    }
    (cs, rs)
}

/// Solves a small symmetric system (Gaussian elimination with partial pivoting; 0 for a singular one).
fn solve(a: &[f64], b: &[f64], n: usize) -> Vec<f64> {
    let mut m: Vec<Vec<f64>> = (0..n).map(|r| {
        let mut row = a[r * n..(r + 1) * n].to_vec();
        row.push(b[r]);
        row
    }).collect();
    for c in 0..n {
        let p = (c..n).max_by(|&i, &j| m[i][c].abs().partial_cmp(&m[j][c].abs()).unwrap()).unwrap();
        m.swap(c, p);
        if m[c][c].abs() < 1e-12 {
            continue;
        }
        for r in 0..n {
            if r != c {
                let f = m[r][c] / m[c][c];
                for k in c..=n {
                    m[r][k] -= f * m[c][k];
                }
            }
        }
    }
    (0..n).map(|r| if m[r][r].abs() < 1e-12 { 0.0 } else { m[r][n] / m[r][r] }).collect()
}

/// Sharpness of a map frame: variance of the Laplacian over the map area (the crispest frame of a view
/// is kept as its picture).
pub fn map_contrast(f: &Frame) -> f64 {
    let g = f.gray();
    let w = f.width;
    let (x0, x1, y0, y1) = (140usize, 1000usize.min(w - 1), 110usize, 620usize.min(f.height - 1));
    let (mut s, mut s2, mut n) = (0f64, 0f64, 0f64);
    for y in y0..y1 {
        for x in x0..x1 {
            let c = g[y * w + x] as f64;
            let l = g[(y - 1) * w + x] as f64 + g[(y + 1) * w + x] as f64 + g[y * w + x - 1] as f64 + g[y * w + x + 1] as f64 - 4.0 * c;
            s += l;
            s2 += l * l;
            n += 1.0;
        }
    }
    s2 / n - (s / n).powi(2)
}

/// The map-screen -> drawing similarity of a stage for a battle whose own spawn is drawing spawn
/// `k` (tools/stage3d/mapscreen.py `screen_to_drawing`, centre = screen centre as calibrate.py uses).
pub fn screen_to_drawing(stage: &str, rule: Option<&str>, k: usize) -> anyhow::Result<impl Fn([f64; 2]) -> [f64; 2]> {
    #[derive(serde::Deserialize)]
    struct Cal {
        own_spawn: [f64; 2],
        #[serde(default)]
        own_spawn_by_rule: std::collections::BTreeMap<String, [f64; 2]>,
    }
    let over: Option<serde_json::Value> = crate::config::read_data_json("position/mapscreen_overrides.json");
    if over.as_ref().and_then(|o| o.get(stage)).is_some() {
        anyhow::bail!("{stage}: the map screen of this stage has a measured override (mapscreen_overrides.json), not handled here yet");
    }
    let cal: Cal = crate::config::read_data_json(&format!("position/mapscreen/{stage}.json")).ok_or_else(|| anyhow::anyhow!("position/mapscreen/{stage}.json missing"))?;
    let own = rule.and_then(|r| cal.own_spawn_by_rule.get(r).copied()).unwrap_or(cal.own_spawn);
    let maps = crate::stagemap::StageMaps::load();
    let sp = maps.get(stage).ok_or_else(|| anyhow::anyhow!("{stage}: no stage drawing"))?.spawns_for(rule).to_vec();
    anyhow::ensure!(sp.len() >= 2, "{stage}: two spawns needed");
    let (a0, a1) = (own, [639.5, 359.5]);
    let b0 = sp[k];
    let b1 = [(sp[0][0] + sp[1][0]) / 2.0, (sp[0][1] + sp[1][1]) / 2.0];
    // complex S = (b1 - b0) / (a1 - a0)
    let (nr, ni) = (b1[0] - b0[0], b1[1] - b0[1]);
    let (dr, di) = (a1[0] - a0[0], a1[1] - a0[1]);
    let den = dr * dr + di * di;
    let (sr, si) = ((nr * dr + ni * di) / den, (ni * dr - nr * di) / den);
    Ok(move |p: [f64; 2]| {
        let (x, y) = (p[0] - a0[0], p[1] - a0[1]);
        [sr * x - si * y + b0[0], si * x + sr * y + b0[1]]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(x: f64, y: f64, a: i32, s: usize) -> Hit {
        Hit { x, y, score: 0.8, angle: a, shape: s }
    }

    #[test]
    fn turning_centres_and_shape_offsets_are_recovered() {
        // two stops, each turning about its centre; the template centre sits d away from it
        let d = [[2.0, -1.0], [-0.5, 1.5]];
        let cs = [[400.0, 300.0], [700.0, 450.0]];
        let mut tracks = Vec::new();
        for (j, c) in cs.iter().enumerate() {
            let mut h = Vec::new();
            for k in 0..12 {
                let a = k * 30 + 5 * j as i32;
                let s = k as usize % 2;
                let m = rot2(a as f64);
                h.push(hit(c[0] - (m[0][0] * d[s][0] + m[0][1] * d[s][1]), c[1] - (m[1][0] * d[s][0] + m[1][1] * d[s][1]), a, s));
            }
            tracks.push(h);
        }
        // one wild hit is dropped
        tracks[0].push(hit(450.0, 300.0, 40, 0));
        let f = fit_centres(&tracks, 2, 4, 3.0);
        for (c, e) in f.centres.iter().zip(cs.iter()) {
            let c = c.unwrap();
            assert!((c[0] - e[0]).abs() < 1e-6 && (c[1] - e[1]).abs() < 1e-6, "{c:?} vs {e:?}");
        }
        for (o, e) in f.offsets.iter().zip(d.iter()) {
            assert!((o[0] - e[0]).abs() < 1e-6 && (o[1] - e[1]).abs() < 1e-6, "{o:?} vs {e:?}");
        }
        assert!(!f.used[0][12]);
    }

    #[test]
    fn a_turned_template_is_found_at_its_angle() {
        // a synthetic asymmetric icon pasted turned by 40 degrees into a textured frame
        let mut f = Frame::zeros(1280, 720);
        for y in 0..720 {
            for x in 0..1280 {
                let v = ((x * 7 + y * 13) % 50 + 90) as u8;
                f.set_px(x, y, [v, v, v]);
            }
        }
        let mut icon = Frame::zeros(64, 64);
        for y in 0..64 {
            for x in 0..64 {
                let (dx, dy) = (x as f64 - 31.5, y as f64 - 31.5);
                let r = (dx * dx + dy * dy).sqrt();
                let p = if r < 9.0 && dx > -2.0 { [0, 230, 240] } else if r < 9.0 { [255, 255, 255] } else if r < 11.0 { [10, 10, 10] } else if (dx - 12.0).abs() < 2.0 && dy.abs() < 6.0 { [0, 200, 220] } else { [120, 120, 120] };
                icon.set_px(x, y, p);
            }
        }
        let tpl = BadgeTemplates::from_seeds(&[(icon.clone(), 32.0, 32.0)]);
        // turn the icon by 40 degrees (content at v moves to M v) and paste it centred at (600.5, 400.5)
        let (s, c) = 40f64.to_radians().sin_cos();
        for y in 0..64 {
            for x in 0..64 {
                let (dx, dy) = (x as f64 - 31.5, y as f64 - 31.5);
                let (sx, sy) = (31.5 + c * dx - s * dy, 31.5 + s * dx + c * dy);
                if sx >= 0.0 && sy >= 0.0 && sx < 63.0 && sy < 63.0 {
                    f.set_px(568 + x, 368 + y, icon.px(sx.round() as usize, sy.round() as usize));
                }
            }
        }
        let se = Searcher::new(&tpl, &f);
        let h = se.find().unwrap();
        assert!((h.x - 600.5).abs() <= 1.5 && (h.y - 400.5).abs() <= 1.5, "{h:?}");
        assert!((h.angle - 40).rem_euclid(360) <= 4 || (h.angle - 40).rem_euclid(360) >= 356, "{h:?}");
    }
}
