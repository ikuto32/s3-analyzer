//! Pictures and video: the frame type, the containers and decoders, brightness correction, where
//! the game sits in a capture, whether the input shows the game at all.

pub mod frame;
pub mod demux;
pub mod levels;
pub mod gamearea;
pub mod look;
#[cfg(not(target_arch = "wasm32"))]
pub mod ffmpeg;
