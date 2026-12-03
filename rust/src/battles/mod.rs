//! From the readings to battles: the pipeline (a frame stream's state machine), the battle record,
//! the players, why each death happened and what to do about it, the position pass, a recording
//! in parallel ranges, clips.

pub mod battle;
pub mod pipeline;
pub mod players;
pub mod ranges;
pub mod deaths;
pub mod why;
pub mod advice;
pub mod position_pass;
#[cfg(not(target_arch = "wasm32"))]
pub mod parallel;
#[cfg(not(target_arch = "wasm32"))]
pub mod clips;
