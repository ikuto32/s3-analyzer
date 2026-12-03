//! Reading a frame: the HUD's layout, text (glyph templates, or the OCR model natively), counts,
//! the special gauge, the squid icons, the kill feed, effects, the scoreboard, weapon and gear
//! icons, and the scene a frame shows (detectors). Learning the gear reader.

pub mod hud;
pub mod text;
#[cfg(not(target_arch = "wasm32"))]
pub mod ocr;
pub mod glyphs;
pub mod vocab;
pub mod counts;
pub mod gauge;
pub mod lamps;
pub mod icon_state;
pub mod overtime_label;
pub mod effects;
pub mod feed;
pub mod death_cause;
pub mod detectors;
pub mod scoreboard;
pub mod icons;
pub mod sb_icons;
pub mod gear;
#[cfg(not(target_arch = "wasm32"))]
pub mod gear_train;
