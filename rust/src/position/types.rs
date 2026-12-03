//! Position types shared by the native localiser and the browser build: a fix, the sample stored
//! with a battle, and the source the pipeline takes fixes from.

use serde::{Deserialize, Serialize};

use crate::frame::Frame;

/// Descriptor size of the feature network (ALIKED).
pub const DIM: usize = 128;

/// Drawing pixels per 試し打ちライン (the drawings' range scale).
pub const PX_PER_LINE: f64 = 77.7;

/// A localised frame: where the player stands and faces on the stage drawing.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Fix {
    /// player position on the drawing (pixels of the stage drawing)
    pub x: f64,
    pub y: f64,
    /// facing on the drawing, degrees (0 = right, 90 = down)
    pub heading: f64,
    pub inliers: usize,
    pub matches: usize,
    /// height of the camera along the model's up axis (model units), for multi-level stages
    pub height: f64,
}

/// One position sample stored with a battle: drawing pixels, facing (degrees), inlier count.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct PosSample {
    pub t: f64,
    pub x: f32,
    pub y: f32,
    pub heading: f32,
    pub inliers: u16,
}

impl PosSample {
    pub fn from_fix(t: f64, f: &Fix) -> Self {
        PosSample { t, x: f.x as f32, y: f.y as f32, heading: f.heading as f32, inliers: f.inliers.min(u16::MAX as usize) as u16 }
    }
}

/// Where the pipeline gets positions from. Frames are offered without waiting (a busy source drops
/// them); fixes come back later, in order, tagged with the frame time and stage.
pub trait PositionSource {
    /// Stages this source has a model of.
    fn stages(&self) -> Vec<String>;
    /// Offer a gameplay frame; false when it was not taken (busy, or no model of the stage).
    fn submit(&self, t: f64, stage: &str, frame: &Frame) -> bool;
    /// The player respawned or jumped: the previous fix says nothing about the next one.
    fn reset(&self);
    /// Fixes (or failures) finished since the last call.
    fn poll(&self) -> Vec<(f64, String, Option<Fix>)>;
}
