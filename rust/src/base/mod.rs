//! Building blocks with no knowledge of the game: the clock, the data files, sums side by
//! side (lanes), the small learners (logistic regression, a perceptron), ONNX Runtime.

pub mod clock;
pub mod config;
pub mod lanes;
pub mod logit;
pub mod mlp;
#[cfg(not(target_arch = "wasm32"))]
pub mod onnx;
