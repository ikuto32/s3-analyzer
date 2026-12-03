//! A stage model as exported by tools/stage3d/export_model.py into data/position/models/<stage>/
//! (format version 2, little-endian):
//!
//! model.json     camera, VLAD size, ground-plane basis, camera-to-player distance, model -> drawing
//!                similarity, drawing spawns, accuracy measured against the in-game map, and an
//!                optional local correction of the similarity (warp.rs, `s3 survey warp`)
//! centroids.f32  k x 128 f32 VLAD centroids
//! points.bin     per 3D point: xyz (3 x f32), descriptor (128 x f16)
//! frames.bin     per model image: VLAD scale (f32), VLAD (k*128 x i8), n (u32), n x (point u32, x f32, y f32)

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use super::types::DIM;
use super::pnp::{Camera, V3};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CameraMeta {
    pub f: f64,
    pub cx: f64,
    pub cy: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Accuracy {
    /// ground-truth map views used
    pub n: usize,
    /// median / 90th percentile error in drawing pixels
    pub median_px: f64,
    pub p90_px: f64,
    /// the median in 試し打ちライン units (the drawings' range scale)
    #[serde(default)]
    pub median_lines: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelMeta {
    pub stage: String,
    pub version: u32,
    pub camera: CameraMeta,
    pub k: usize,
    pub n_points: usize,
    pub n_frames: usize,
    pub up: V3,
    pub e1: V3,
    pub e2: V3,
    /// horizontal distance from the camera centre to the player along the view direction
    pub r: f64,
    /// model ground plane -> drawing pixels: z' = s * z + o with complex s = [re, im], o = [re, im]
    pub to_drawing: [[f64; 2]; 2],
    #[serde(default)]
    pub spawns_drawing: Vec<[f64; 2]>,
    #[serde(default)]
    pub accuracy: Option<Accuracy>,
    #[serde(default)]
    pub battles: usize,
    /// local correction applied after `to_drawing` (fitted on survey stops)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warp: Option<super::warp::Warp>,
}

/// The keypoints of one model image that have a 3D point.
pub struct ModelFrame {
    pub vlad_scale: f32,
    pub vlad: Vec<i8>,
    pub points: Vec<u32>,
    pub kp: Vec<[f32; 2]>,
}

pub struct StageModel {
    pub meta: ModelMeta,
    pub dir: PathBuf,
    pub centroids: Vec<f32>,
    pub xyz: Vec<V3>,
    /// unit descriptors, `DIM` per point
    pub desc: Vec<f32>,
    pub frames: Vec<ModelFrame>,
}

fn f16_to_f32(h: u16) -> f32 {
    let s = ((h >> 15) & 1) as u32;
    let e = ((h >> 10) & 0x1f) as u32;
    let m = (h & 0x3ff) as u32;
    let bits = if e == 0 {
        if m == 0 {
            s << 31
        } else {
            let mut e2: i32 = 127 - 15 + 1;
            let mut m2 = m;
            while m2 & 0x400 == 0 {
                m2 <<= 1;
                e2 -= 1;
            }
            (s << 31) | ((e2 as u32) << 23) | ((m2 & 0x3ff) << 13)
        }
    } else if e == 31 {
        (s << 31) | (0xff << 23) | (m << 13)
    } else {
        (s << 31) | ((e + 127 - 15) << 23) | (m << 13)
    };
    f32::from_bits(bits)
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.at + n > self.b.len() {
            bail!("model file truncated");
        }
        let s = &self.b[self.at..self.at + n];
        self.at += n;
        Ok(s)
    }
    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
}

pub fn models_dir() -> PathBuf {
    crate::config::data_dir().join("position").join("models")
}

/// The model's description (size, measured accuracy) without loading its data.
pub fn read_meta(stage: &str) -> Option<ModelMeta> {
    let t = crate::config::read_data_string(&format!("position/models/{stage}/model.json")).ok()?;
    serde_json::from_str(&t).ok()
}

impl StageModel {
    /// A stage's model from the data folder (or, in the browser, the files handed over).
    pub fn load(stage: &str) -> Result<StageModel> {
        let rd = |f: &str| crate::config::read_data(&format!("position/models/{stage}/{f}")).with_context(|| format!("position/models/{stage}/{f}"));
        Self::from_bytes(&models_dir().join(stage), &rd("model.json")?, &rd("centroids.f32")?, &rd("points.bin")?, &rd("frames.bin")?)
    }

    /// A model from a folder of its four files (a model built elsewhere than data/position/models).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_dir(dir: &std::path::Path) -> Result<StageModel> {
        let rd = |f: &str| std::fs::read(dir.join(f)).with_context(|| format!("{}", dir.join(f).display()));
        Self::from_bytes(dir, &rd("model.json")?, &rd("centroids.f32")?, &rd("points.bin")?, &rd("frames.bin")?)
    }

    /// A model from its four files' bytes.
    pub fn from_bytes(dir: &Path, model_json: &[u8], cb: &[u8], pb: &[u8], fb: &[u8]) -> Result<StageModel> {
        let meta: ModelMeta = serde_json::from_slice(model_json).context("model.json")?;
        if meta.version != 2 {
            bail!("model format {} (expected 2): rebuild with tools/stage3d/export_model.py", meta.version);
        }
        if cb.len() != meta.k * DIM * 4 {
            bail!("centroids.f32 has {} bytes, expected {}", cb.len(), meta.k * DIM * 4);
        }
        let centroids: Vec<f32> = cb.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        let rec = 12 + DIM * 2;
        if pb.len() != meta.n_points * rec {
            bail!("points.bin has {} bytes, expected {}", pb.len(), meta.n_points * rec);
        }
        let mut xyz = Vec::with_capacity(meta.n_points);
        let mut desc = Vec::with_capacity(meta.n_points * DIM);
        let mut r = Reader { b: pb, at: 0 };
        for _ in 0..meta.n_points {
            xyz.push([r.f32()? as f64, r.f32()? as f64, r.f32()? as f64]);
            desc.extend(r.take(DIM * 2)?.chunks_exact(2).map(|c| f16_to_f32(u16::from_le_bytes([c[0], c[1]]))));
        }
        let mut r = Reader { b: fb, at: 0 };
        let kd = meta.k * DIM;
        let mut frames = Vec::with_capacity(meta.n_frames);
        for _ in 0..meta.n_frames {
            let vlad_scale = r.f32()?;
            let vlad: Vec<i8> = r.take(kd)?.iter().map(|&b| b as i8).collect();
            let n = r.u32()? as usize;
            let mut points = Vec::with_capacity(n);
            let mut kp = Vec::with_capacity(n);
            for _ in 0..n {
                let i = r.u32()?;
                if i as usize >= meta.n_points {
                    bail!("point index {i} out of range");
                }
                points.push(i);
                kp.push([r.f32()?, r.f32()?]);
            }
            frames.push(ModelFrame { vlad_scale, vlad, points, kp });
        }
        if r.at != fb.len() {
            bail!("frames.bin has trailing bytes");
        }
        Ok(StageModel { meta, dir: dir.to_path_buf(), centroids, xyz, desc, frames })
    }

    pub fn camera(&self) -> Camera {
        Camera { f: self.meta.camera.f, cx: self.meta.camera.cx, cy: self.meta.camera.cy }
    }

    /// Model ground-plane coordinates of a world point.
    pub fn ground(&self, p: &V3) -> [f64; 2] {
        let m = &self.meta;
        [p[0] * m.e1[0] + p[1] * m.e1[1] + p[2] * m.e1[2], p[0] * m.e2[0] + p[1] * m.e2[1] + p[2] * m.e2[2]]
    }

    /// Ground-plane point -> drawing pixels (the similarity, then the local correction if any).
    pub fn to_drawing(&self, g: [f64; 2]) -> [f64; 2] {
        let [[sr, si], [or, oi]] = self.meta.to_drawing;
        let d = [sr * g[0] - si * g[1] + or, si * g[0] + sr * g[1] + oi];
        match &self.meta.warp {
            Some(w) => w.apply(d),
            None => d,
        }
    }

    /// Direction on the ground plane -> drawing angle in degrees (0 = +x, clockwise with y down).
    pub fn drawing_angle(&self, dir: [f64; 2]) -> f64 {
        let [[sr, si], _] = self.meta.to_drawing;
        let x = sr * dir[0] - si * dir[1];
        let y = si * dir[0] + sr * dir[1];
        y.atan2(x).to_degrees()
    }

    /// Descriptors of a model image's keypoints (their points' descriptors), `DIM` each.
    pub fn frame_desc(&self, f: &ModelFrame) -> Vec<f32> {
        let mut out = Vec::with_capacity(f.points.len() * DIM);
        for &p in &f.points {
            let p = p as usize;
            out.extend_from_slice(&self.desc[p * DIM..(p + 1) * DIM]);
        }
        out
    }
}
