//! LightGlue (ALIKED weights) through ONNX Runtime: tools/stage3d/export_lightglue.py exports the
//! network up to its log assignment matrix with adaptive depth and pruning switched off; matches are
//! the mutual row/column maxima whose probability exceeds 0.1 (kornia's `filter_matches`).

use std::path::Path;
use std::sync::Mutex;

use anyhow::{anyhow, Result};
use ort::session::Session;
use ort::value::Tensor;

use super::features::DIM;
use crate::onnx::{oe, prepare_cuda_path, Device};

pub use super::feat::MATCH_TH;

/// A few sessions of the same network: the candidate images of a frame are matched concurrently
/// (the GPU overlaps the calls), each call taking a free session.
pub struct LightGlue {
    sessions: Vec<Mutex<Session>>,
}

const POOL: usize = 3;

impl LightGlue {
    pub fn load(model: &Path, device: Device) -> Result<Self> {
        if device == Device::Cuda {
            prepare_cuda_path();
        }
        let mut sessions = Vec::with_capacity(POOL);
        for _ in 0..POOL {
            sessions.push(Mutex::new(crate::onnx::session(model, device, 2, "matcher")?));
        }
        Ok(LightGlue { sessions })
    }

    fn session(&self) -> Result<std::sync::MutexGuard<'_, Session>> {
        loop {
            for s in &self.sessions {
                if let Ok(g) = s.try_lock() {
                    return Ok(g);
                }
            }
            match self.sessions[0].lock() {
                Ok(g) => return Ok(g),
                Err(_) => return Err(anyhow!("matcher session poisoned")),
            }
        }
    }

    /// Matches (index in set 0, index in set 1, probability) between two keypoint sets (pixel
    /// coordinates of 1280x720 frames, `DIM` descriptors each).
    pub fn match_pair(&self, kp0: &[[f32; 2]], d0: &[f32], kp1: &[[f32; 2]], d1: &[f32]) -> Result<Vec<(usize, usize, f32)>> {
        let (n, m) = (kp0.len(), kp1.len());
        if n < 2 || m < 2 {
            return Ok(Vec::new());
        }
        let k0 = oe(Tensor::from_array(([1i64, n as i64, 2], kp0.iter().flat_map(|p| [p[0], p[1]]).collect::<Vec<f32>>())))?;
        let k1 = oe(Tensor::from_array(([1i64, m as i64, 2], kp1.iter().flat_map(|p| [p[0], p[1]]).collect::<Vec<f32>>())))?;
        let e0 = oe(Tensor::from_array(([1i64, n as i64, DIM as i64], d0.to_vec())))?;
        let e1 = oe(Tensor::from_array(([1i64, m as i64, DIM as i64], d1.to_vec())))?;
        let mut session = self.session()?;
        let out = oe(session.run(ort::inputs!["kpts0" => k0, "desc0" => e0, "kpts1" => k1, "desc1" => e1]))?;
        let (shape, s) = oe(out["log_assignment"].try_extract_tensor::<f32>())?;
        let cols = shape[2] as usize; // m + 1
        Ok(super::feat::mutual_matches(s, n, m, cols))
    }
}
