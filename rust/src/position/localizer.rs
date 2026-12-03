//! Localise a gameplay frame against a stage model (natively: LightGlue in ONNX Runtime, the
//! candidates matched in parallel); the rest is `locate::LocalizerCore`.

use std::sync::Arc;

use rayon::prelude::*;

use super::features::Features;
use super::locate::LocalizerCore;
use super::matcher::LightGlue;
use super::model::StageModel;

pub use super::locate::Track;
pub use super::types::{Fix, PX_PER_LINE};

pub struct Localizer {
    pub core: LocalizerCore,
    lg: Arc<LightGlue>,
}

impl Localizer {
    pub fn new(model: StageModel, lg: Arc<LightGlue>) -> Self {
        Localizer { core: LocalizerCore::new(model), lg }
    }

    pub fn reset_tracking(&mut self) {
        self.core.reset_tracking();
    }

    /// Localise one frame's features; `None` when the pose is not supported by enough inliers.
    pub fn localize(&mut self, feats: &Features) -> anyhow::Result<Option<Fix>> {
        let Some(cand) = self.core.candidates(feats) else { return Ok(None) };
        let m = &self.core.model;
        let lg = &self.lg;
        let per_cand: Vec<anyhow::Result<Vec<(usize, usize, f32)>>> = cand
            .par_iter()
            .map(|&ci| {
                let f = &m.frames[ci];
                // an image without keypoints would be an empty tensor (onnxruntime refuses it)
                if f.kp.len() < 8 {
                    return Ok(Vec::new());
                }
                lg.match_pair(&feats.kp, &feats.desc, &f.kp, &m.frame_desc(f))
            })
            .collect();
        let per_cand: Vec<Vec<(usize, usize, f32)>> = per_cand.into_iter().collect::<anyhow::Result<_>>()?;
        Ok(self.core.solve(feats, &cand, &per_cand))
    }
}
