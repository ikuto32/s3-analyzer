//! Local features for localisation: ALIKED-n16 (exported with keypoint selection as one ONNX graph,
//! tools/stage3d/export_onnx.py) on a 1280x720 frame, minus the screen parts that never show the
//! stage (HUD, own character, overlays) and keypoints on vivid ink, plus the VLAD vector used to
//! retrieve similar model images. Mirrors tools/stage3d/sfm.py exactly.

use std::path::Path;
use std::sync::Mutex;

use anyhow::{anyhow, Result};
use ort::session::Session;
use ort::value::Tensor;

use crate::frame::Frame;
use crate::onnx::{oe, prepare_cuda_path, Device};

pub use super::feat::*;

pub struct Extractor {
    session: Mutex<Session>,
    pub device: Device,
}

impl Extractor {
    pub fn load(model: &Path, device: Device) -> Result<Self> {
        if device == Device::Cuda {
            prepare_cuda_path();
        }
        let session = crate::onnx::session(model, device, 4, "feature model")?;
        Ok(Extractor { session: Mutex::new(session), device })
    }

    /// Features of a gameplay frame (scaled to 1280x720 first if needed).
    pub fn extract(&self, frame: &Frame) -> Result<Features> {
        let owned;
        let f = if frame.width == W && frame.height == H {
            frame
        } else {
            owned = frame.resize(W, H);
            &owned
        };
        let mut data = vec![0f32; 3 * W * H];
        let plane = W * H;
        for (i, px) in f.data.chunks_exact(3).enumerate() {
            // BGR -> RGB planes in [0, 1]
            data[i] = px[2] as f32 / 255.0;
            data[plane + i] = px[1] as f32 / 255.0;
            data[2 * plane + i] = px[0] as f32 / 255.0;
        }
        let tensor = oe(Tensor::from_array(([1i64, 3, H as i64, W as i64], data)))?;
        let mut session = self.session.lock().map_err(|_| anyhow!("feature session poisoned"))?;
        let out = oe(session.run(ort::inputs!["image" => tensor]))?;
        let (_, kp) = oe(out["keypoints"].try_extract_tensor::<f32>())?;
        let (_, sc) = oe(out["scores"].try_extract_tensor::<f32>())?;
        let (_, de) = oe(out["descriptors"].try_extract_tensor::<f32>())?;
        Ok(select(f, kp, sc, de))
    }
}

