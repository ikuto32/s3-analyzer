//! A Gaussian-splat model of a stage (trained with Brush from a survey walk, `s3 survey splat`) and a
//! renderer for it on the CPU: colour, depth and coverage of the view from a camera pose, in the
//! convention Brush trains in (COLMAP cameras: x right, y down, z forward; 16-pixel tiles, splats
//! blended front to back, 0.3 px of blur on the projected covariance). Colour uses the spherical
//! harmonics up to degree 1 (the higher bands change little for matching).
//!
//! The renders are matched against a frame to refine a localised pose (`refine`): the splat is
//! dense, so every matched pixel of a render has a depth and with it a 3D point.

use anyhow::{bail, Context, Result};
use rayon::prelude::*;

use super::pnp::{Camera, M3, V3};
use crate::frame::Frame;

const TILE: usize = 16;
const COV_BLUR: f32 = 0.3;
const SH_C0: f32 = 0.282_094_8;
const SH_C1: f32 = 0.488_602_5;
/// splats nearer than this to the camera (model units) are not drawn
const NEAR: f32 = 0.02;
/// a splat covers at most this many pixels from its centre (very near, huge splats are clipped)
const MAX_RADIUS: f32 = 400.0;

pub struct Splats {
    pub mean: Vec<[f32; 3]>,
    /// 3D covariance (xx, xy, xz, yy, yz, zz)
    pub cov: Vec<[f32; 6]>,
    /// spherical-harmonic coefficients of degree 0 and 1, per colour channel (r, g, b): [dc, y, z, x]
    pub sh: Vec<[[f32; 4]; 3]>,
    pub opacity: Vec<f32>,
}

impl Splats {
    pub fn len(&self) -> usize {
        self.mean.len()
    }

    pub fn is_empty(&self) -> bool {
        self.mean.is_empty()
    }

    /// A binary little-endian PLY in the 3D Gaussian Splatting layout (as Brush exports it: log
    /// scales, logit opacity, rotation w x y z, SH in the INRIA order).
    pub fn load_ply(path: &std::path::Path) -> Result<Splats> {
        let bytes = std::fs::read(path).with_context(|| path.display().to_string())?;
        let end = bytes.windows(11).position(|w| w == b"end_header\n").context("PLY without end_header")? + 11;
        let header = std::str::from_utf8(&bytes[..end]).context("PLY header")?;
        if !header.contains("format binary_little_endian") {
            bail!("only binary little-endian PLY files are read");
        }
        let mut n = 0usize;
        let mut props: Vec<String> = Vec::new();
        for line in header.lines() {
            let w: Vec<&str> = line.split_whitespace().collect();
            match w.as_slice() {
                ["element", "vertex", c] => n = c.parse()?,
                ["property", "float", name] => props.push(name.to_string()),
                ["property", t, _] => bail!("PLY property type {t} not handled"),
                _ => {}
            }
        }
        let np = props.len();
        let at = |name: &str| props.iter().position(|p| p == name).with_context(|| format!("PLY without {name}"));
        let ix = [at("x")?, at("y")?, at("z")?];
        let is = [at("scale_0")?, at("scale_1")?, at("scale_2")?];
        let ir = [at("rot_0")?, at("rot_1")?, at("rot_2")?, at("rot_3")?];
        let io = at("opacity")?;
        let idc = [at("f_dc_0")?, at("f_dc_1")?, at("f_dc_2")?];
        // f_rest: 15 coefficients per channel at degree 3 (channel-major); degree 1 is the first three
        let n_rest = props.iter().filter(|p| p.starts_with("f_rest_")).count();
        let per = n_rest / 3;
        let rest = |k: usize| at(&format!("f_rest_{k}")).ok();
        let data = &bytes[end..];
        if data.len() < n * np * 4 {
            bail!("PLY data truncated");
        }
        let rows: Vec<&[u8]> = data[..n * np * 4].chunks_exact(np * 4).collect();
        let parsed: Vec<([f32; 3], [f32; 6], [[f32; 4]; 3], f32)> = rows
            .par_iter()
            .map(|row| {
                let v = |i: usize| f32::from_le_bytes(row[i * 4..i * 4 + 4].try_into().unwrap());
                let mean = [v(ix[0]), v(ix[1]), v(ix[2])];
                let s = [v(is[0]).exp(), v(is[1]).exp(), v(is[2]).exp()];
                let q = [v(ir[0]), v(ir[1]), v(ir[2]), v(ir[3])];
                let qn = (q.iter().map(|a| a * a).sum::<f32>()).sqrt().max(1e-12);
                let (w, x, y, z) = (q[0] / qn, q[1] / qn, q[2] / qn, q[3] / qn);
                let r = [
                    [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - w * z), 2.0 * (x * z + w * y)],
                    [2.0 * (x * y + w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - w * x)],
                    [2.0 * (x * z - w * y), 2.0 * (y * z + w * x), 1.0 - 2.0 * (x * x + y * y)],
                ];
                // covariance R S S R^T
                let m = |i: usize, j: usize| r[i][j] * s[j];
                let c = |i: usize, j: usize| (0..3).map(|k| m(i, k) * m(j, k)).sum::<f32>();
                let cov = [c(0, 0), c(0, 1), c(0, 2), c(1, 1), c(1, 2), c(2, 2)];
                let mut sh = [[0f32; 4]; 3];
                for ch in 0..3 {
                    sh[ch][0] = v(idc[ch]);
                    if per >= 3 {
                        for k in 0..3 {
                            if let Some(i) = rest(ch * per + k) {
                                sh[ch][k + 1] = v(i);
                            }
                        }
                    }
                }
                let op = 1.0 / (1.0 + (-v(io)).exp());
                (mean, cov, sh, op)
            })
            .collect();
        let mut out = Splats { mean: Vec::with_capacity(n), cov: Vec::with_capacity(n), sh: Vec::with_capacity(n), opacity: Vec::with_capacity(n) };
        for (m, c, s, o) in parsed {
            out.mean.push(m);
            out.cov.push(c);
            out.sh.push(s);
            out.opacity.push(o);
        }
        Ok(out)
    }
}

/// A rendered view.
pub struct Render {
    pub width: usize,
    pub height: usize,
    /// BGR, like decoded frames
    pub frame: Frame,
    /// expected camera-space depth (z) per pixel (meaningful where `alpha` is high)
    pub depth: Vec<f32>,
    /// coverage (1 - transmittance) per pixel
    pub alpha: Vec<f32>,
}

/// One projected splat.
#[derive(Clone, Copy)]
struct Proj {
    u: f32,
    v: f32,
    z: f32,
    /// inverse 2D covariance (a, b, c): power = -0.5 (a dx^2 + 2 b dx dy + c dy^2)
    conic: [f32; 3],
    color: [f32; 3],
    opacity: f32,
    /// reach in x and y (pixels): where opacity * exp(-r^2 / 2 sigma^2) falls below 1/255
    ex: f32,
    ey: f32,
}

fn mat_mul(a: &M3, v: &[f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| a[i][0] * v[0] + a[i][1] * v[1] + a[i][2] * v[2])
}

impl Splats {
    /// The view of camera `cam` (image `width` x `height`) at the pose world -> camera `r`, `t`.
    pub fn render(&self, cam: &Camera, width: usize, height: usize, r: &M3, t: &V3) -> Render {
        let rf: [[f32; 3]; 3] = r.map(|row| row.map(|v| v as f32));
        let tf = t.map(|v| v as f32);
        // camera centre in world coordinates (for the view direction of the SH): -R^T t
        let c = {
            let rt = [[r[0][0], r[1][0], r[2][0]], [r[0][1], r[1][1], r[2][1]], [r[0][2], r[1][2], r[2][2]]];
            let x = mat_mul(&rt, t);
            [-x[0] as f32, -x[1] as f32, -x[2] as f32]
        };
        let (f, cx, cy) = (cam.f as f32, cam.cx as f32, cam.cy as f32);
        let (wf, hf) = (width as f32, height as f32);
        let tiles_x = width.div_ceil(TILE);
        let tiles_y = height.div_ceil(TILE);
        let t_all = std::time::Instant::now();
        // 1. project every splat
        let projs: Vec<Option<Proj>> = (0..self.len())
            .into_par_iter()
            .map(|i| {
                let m = self.mean[i];
                let p = [0, 1, 2].map(|k| rf[k][0] * m[0] + rf[k][1] * m[1] + rf[k][2] * m[2] + tf[k]);
                if p[2] < NEAR {
                    return None;
                }
                let (iz, iz2) = (1.0 / p[2], 1.0 / (p[2] * p[2]));
                let u = f * p[0] * iz + cx;
                let v = f * p[1] * iz + cy;
                // a generous frustum test before the covariance
                if u < -wf || u > 2.0 * wf || v < -hf || v > 2.0 * hf {
                    return None;
                }
                let cw = self.cov[i];
                let s = [[cw[0], cw[1], cw[2]], [cw[1], cw[3], cw[4]], [cw[2], cw[4], cw[5]]];
                // camera covariance R S R^T
                let rs: [[f32; 3]; 3] = [0, 1, 2].map(|a| [0, 1, 2].map(|b| (0..3).map(|k| rf[a][k] * s[k][b]).sum::<f32>()));
                let sc: [[f32; 3]; 3] = [0, 1, 2].map(|a| [0, 1, 2].map(|b| (0..3).map(|k| rs[a][k] * rf[b][k]).sum::<f32>()));
                let j = [[f * iz, 0.0, -f * p[0] * iz2], [0.0, f * iz, -f * p[1] * iz2]];
                let js: [[f32; 3]; 2] = [0, 1].map(|a| [0, 1, 2].map(|b| (0..3).map(|k| j[a][k] * sc[k][b]).sum::<f32>()));
                let a = (0..3).map(|k| js[0][k] * j[0][k]).sum::<f32>() + COV_BLUR;
                let b = (0..3).map(|k| js[0][k] * j[1][k]).sum::<f32>();
                let cc = (0..3).map(|k| js[1][k] * j[1][k]).sum::<f32>() + COV_BLUR;
                let det = a * cc - b * b;
                if det <= 1e-12 {
                    return None;
                }
                // how far the splat stays visible (alpha >= 1/255), per axis of the image
                let op = self.opacity[i];
                if op < 1.0 / 255.0 {
                    return None;
                }
                let k = (2.0 * (255.0 * op).ln()).max(0.0).sqrt();
                let ex = (k * a.sqrt()).min(MAX_RADIUS);
                let ey = (k * cc.sqrt()).min(MAX_RADIUS);
                if u + ex < 0.0 || u - ex > wf || v + ey < 0.0 || v - ey > hf {
                    return None;
                }
                // colour: SH degree 0 and 1 along the view direction
                let d = [m[0] - c[0], m[1] - c[1], m[2] - c[2]];
                let dn = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-9);
                let (x, y, z) = (d[0] / dn, d[1] / dn, d[2] / dn);
                let sh = &self.sh[i];
                let color = [0, 1, 2].map(|ch| (SH_C0 * sh[ch][0] - SH_C1 * y * sh[ch][1] + SH_C1 * z * sh[ch][2] - SH_C1 * x * sh[ch][3] + 0.5).max(0.0));
                Some(Proj { u, v, z: p[2], conic: [cc / det, -b / det, a / det], color, opacity: op, ex, ey })
            })
            .collect();
        let t_proj = std::time::Instant::now();
        let projs: Vec<Proj> = projs.into_iter().flatten().collect();
        // 2. (tile, depth) keys of every tile a splat touches, sorted
        let mut keys: Vec<(u64, u32)> = projs
            .par_iter()
            .enumerate()
            .map(|(i, p)| (i, *p))
            .flat_map_iter(|(i, p)| {
                let tx0 = ((p.u - p.ex) / TILE as f32).floor().max(0.0) as usize;
                let tx1 = (((p.u + p.ex) / TILE as f32).floor() as isize).clamp(-1, tiles_x as isize - 1);
                let ty0 = ((p.v - p.ey) / TILE as f32).floor().max(0.0) as usize;
                let ty1 = (((p.v + p.ey) / TILE as f32).floor() as isize).clamp(-1, tiles_y as isize - 1);
                let zb = p.z.to_bits() as u64; // positive floats sort like their bits
                let mut out = Vec::new();
                if tx1 >= 0 && ty1 >= 0 {
                    for ty in ty0..=ty1 as usize {
                        for tx in tx0..=tx1 as usize {
                            out.push((((ty * tiles_x + tx) as u64) << 32 | zb, i as u32));
                        }
                    }
                }
                out
            })
            .collect();
        keys.par_sort_unstable_by_key(|k| k.0);
        let t_sort = std::time::Instant::now();
        // where each tile's run starts
        let n_tiles = tiles_x * tiles_y;
        let mut start = vec![0usize; n_tiles + 1];
        for (k, _) in &keys {
            start[(*k >> 32) as usize + 1] += 1;
        }
        for i in 0..n_tiles {
            start[i + 1] += start[i];
        }
        // 3. blend each tile front to back
        let tiles: Vec<(Vec<[f32; 3]>, Vec<f32>, Vec<f32>)> = (0..n_tiles)
            .into_par_iter()
            .map(|ti| {
                let (tx, ty) = (ti % tiles_x, ti / tiles_x);
                // the tile's splats in depth order, side by side in memory
                let run: Vec<Proj> = keys[start[ti]..start[ti + 1]].iter().map(|&(_, i)| projs[i as usize]).collect();
                let mut col = vec![[0f32; 3]; TILE * TILE];
                let mut dep = vec![0f32; TILE * TILE];
                // transmittance per pixel; 0 once a pixel is opaque (no later splat counts)
                let mut tr = [1f32; TILE * TILE];
                let (x_end, y_end) = ((width - tx * TILE).min(TILE), (height - ty * TILE).min(TILE));
                let mut open = x_end * y_end;
                // splat by splat (front to back), each only over the pixels of its box in the tile
                for p in &run {
                    let (ox, oy) = ((tx * TILE) as f32, (ty * TILE) as f32);
                    let px0 = ((p.u - p.ex - ox - 0.5).floor().max(0.0)) as usize;
                    let px1 = (((p.u + p.ex - ox - 0.5).ceil() + 1.0).max(0.0) as usize).min(x_end);
                    let py0 = ((p.v - p.ey - oy - 0.5).floor().max(0.0)) as usize;
                    let py1 = (((p.v + p.ey - oy - 0.5).ceil() + 1.0).max(0.0) as usize).min(y_end);
                    for py in py0..py1 {
                        let dy = oy + py as f32 + 0.5 - p.v;
                        for px in px0..px1 {
                            let k = py * TILE + px;
                            let t0 = tr[k];
                            if t0 <= 0.0 {
                                continue;
                            }
                            let dx = ox + px as f32 + 0.5 - p.u;
                            let power = -0.5 * (p.conic[0] * dx * dx + p.conic[2] * dy * dy) - p.conic[1] * dx * dy;
                            if power > 0.0 || power < -12.0 {
                                continue;
                            }
                            let a = (p.opacity * power.exp()).min(0.99);
                            if a < 1.0 / 255.0 {
                                continue;
                            }
                            let next = t0 * (1.0 - a);
                            if next < 1e-4 {
                                // opaque: this splat no longer counts (as the GPU kernel stops there)
                                tr[k] = -t0;
                                open -= 1;
                                continue;
                            }
                            let w = a * t0;
                            col[k][0] += w * p.color[0];
                            col[k][1] += w * p.color[1];
                            col[k][2] += w * p.color[2];
                            dep[k] += w * p.z;
                            tr[k] = next;
                        }
                    }
                    if open == 0 {
                        break;
                    }
                }
                let mut alp = vec![0f32; TILE * TILE];
                for k in 0..TILE * TILE {
                    // a stopped pixel keeps its transmittance as a negative number
                    let cover = 1.0 - tr[k].abs();
                    alp[k] = cover;
                    dep[k] = if cover > 1e-6 { dep[k] / cover } else { 0.0 };
                }
                (col, dep, alp)
            })
            .collect();
        if std::env::var_os("S3_SPLAT_TIMING").is_some() {
            eprintln!("splat render: project {:.0} ms, bin+sort {:.0} ms ({} entries), blend {:.0} ms", t_proj.duration_since(t_all).as_secs_f64() * 1e3,
                t_sort.duration_since(t_proj).as_secs_f64() * 1e3, keys.len(), t_sort.elapsed().as_secs_f64() * 1e3);
        }
        let mut frame = Frame::zeros(width, height);
        let mut depth = vec![0f32; width * height];
        let mut alpha = vec![0f32; width * height];
        for (ti, (col, dep, alp)) in tiles.into_iter().enumerate() {
            let (tx, ty) = (ti % tiles_x, ti / tiles_x);
            for py in 0..TILE {
                for px in 0..TILE {
                    let (x, y) = (tx * TILE + px, ty * TILE + py);
                    if x >= width || y >= height {
                        continue;
                    }
                    let k = py * TILE + px;
                    let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                    // BGR
                    frame.set_px(x, y, [to8(col[k][2]), to8(col[k][1]), to8(col[k][0])]);
                    depth[y * width + x] = dep[k];
                    alpha[y * width + x] = alp[k];
                }
            }
        }
        Render { width, height, frame, depth, alpha }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_splat_in_front_of_the_camera_is_drawn_where_it_projects() {
        // one round red splat at (0.5, -0.2, 4) seen by an identity camera
        let s = Splats {
            mean: vec![[0.5, -0.2, 4.0]],
            cov: vec![[0.01, 0.0, 0.0, 0.01, 0.0, 0.01]],
            sh: vec![[[(1.0 - 0.5) / SH_C0, 0.0, 0.0, 0.0], [(0.0 - 0.5) / SH_C0, 0.0, 0.0, 0.0], [(0.0 - 0.5) / SH_C0, 0.0, 0.0, 0.0]]],
            opacity: vec![0.99],
        };
        let cam = Camera { f: 100.0, cx: 64.0, cy: 48.0 };
        let id = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let r = s.render(&cam, 128, 96, &id, &[0.0, 0.0, 0.0]);
        // projects to (64 + 100 * 0.5 / 4, 48 - 100 * 0.2 / 4) = (76.5, 43)
        let (x, y) = (76usize, 42usize);
        let p = r.frame.px(x, y);
        assert!(p[2] > 200 && p[1] < 40 && p[0] < 40, "{p:?}");
        assert!((r.depth[y * 128 + x] - 4.0).abs() < 1e-3);
        assert!(r.alpha[y * 128 + x] > 0.9);
        assert!(r.alpha[10 * 128 + 10] < 1e-3);
    }
}
