//! Splatoon 3 capture analyzer (Rust core), in layers. A group uses the groups listed above it
//! and its own modules, never a group below it:
//!
//!   base      building blocks that know nothing of the game: the clock, the data files, sums taken
//!             side by side (lanes), logistic regression, a small perceptron, ONNX Runtime
//!   media     pictures and video: frames, containers, decoding, brightness, where the game sits
//!   gamedata  what the game is: stat.ink's lists, the texts in every language, stage drawings
//!   readers   reading a frame: the HUD's layout and text, counts, icons, the kill feed, the
//!             scoreboard, gear, and which screen a frame shows (detectors)
//!   position  the player's place on the stage from the camera (stage models, networks)
//!   battles   from the readings to battles: the pipeline, the battle record, the players, why
//!             each death happened and what to do about it, positions, ranges, clips
//!   coaching  how a battle went: evaluation, review, lives
//!   stats     battles in numbers: stat.ink's records, the win/loss models, the reports
//!   app       what the pages get: the live state, a recorded session's review
//!   host      the native side of the browser app: the site's build, the local server, the library
//!
//! Every module also keeps its short path (`crate::glyphs`, `s3::pipeline`): re-exported below
//! (all but `readers::death_cause`, whose names `crate::deaths` hands on).

pub mod base;
pub mod media;
pub mod gamedata;
pub mod readers;
pub mod position;
pub mod battles;
pub mod coaching;
pub mod stats;
pub mod app;
#[cfg(not(target_arch = "wasm32"))]
pub mod host;

pub use base::{clock, config, lanes, logit, mlp};
#[cfg(not(target_arch = "wasm32"))]
pub use base::onnx;
pub use media::{frame, demux, levels, gamearea, look};
#[cfg(not(target_arch = "wasm32"))]
pub use media::ffmpeg;
pub use gamedata::{refdata, lang, stagemap, hud_templates};
pub use readers::{hud, text, glyphs, vocab, counts, gauge, lamps, icon_state, overtime_label, effects, feed, detectors, scoreboard, icons, sb_icons, gear};
#[cfg(not(target_arch = "wasm32"))]
pub use readers::{ocr, gear_train};
pub use battles::{battle, pipeline, players, ranges, deaths, why, advice, position_pass};
#[cfg(not(target_arch = "wasm32"))]
pub use battles::{parallel, clips};
pub use coaching::{evaluate, review, lives};
pub use stats::{statink3, insights, statink};
#[cfg(not(target_arch = "wasm32"))]
pub use stats::{analysis, report, compare};
pub use app::{web, session_review};
#[cfg(not(target_arch = "wasm32"))]
pub use host::{site, app_server, library, assets, inputs};
