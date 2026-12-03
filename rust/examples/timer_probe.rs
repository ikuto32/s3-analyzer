//! What the timer box holds, frame by frame: the numbers behind `timer_visible`, the orange-text
//! test and the overtime label's score (calibration aid for the box filled with a team's colour).
//!
//!   cargo run --release --example timer_probe -- VIDEO START END [FPS]

use std::path::Path;
use std::sync::Arc;

use s3::detectors::{overtime_text, Detectors};
use s3::ffmpeg::{DecodeOptions, VideoSource};
use s3::frame::{bright_frac, dark_frac, hsv_frac};
use s3::glyphs::{GlyphFonts, GlyphReader};
use s3::text::TextReader;

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 4 {
        anyhow::bail!("usage: timer_probe VIDEO START END [FPS]");
    }
    let (start, end): (f64, f64) = (a[2].parse()?, a[3].parse()?);
    let fps: f64 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(2.0);
    let reader: Arc<dyn TextReader> = Arc::new(GlyphReader { fonts: GlyphFonts::load_default()?, fallback: None });
    let det = Detectors::new(reader, false);
    let dec = DecodeOptions { fps, start, end: Some(end), width: Some(1280), ..Default::default() };
    for (t, frame) in VideoSource::open_with(Path::new(&a[1]), &dec)? {
        let c = det.crop(&frame, det.layout.timer);
        let dark = dark_frac(&c, 60);
        let bright = bright_frac(&c, 190);
        let yellow = hsv_frac(&c, |h, s, v| (12..=40).contains(&h) && s > 120 && v > 170);
        let orange = hsv_frac(&c, |h, s, v| (4..=20).contains(&h) && s >= 140 && v >= 140);
        // the label by its shape (models/hud/overtime_label.json)
        let shape = det.overtime_label.as_ref().map_or(-1.0, |m| m.score(&c));
        println!(
            "{t:9.2}  visible {:5}  dark {dark:.3}  bright {bright:.3}  yellow {yellow:.3}  orange {orange:.3}  orange text {:5}  label {shape:.2}",
            det.timer_visible(&frame),
            overtime_text(&c)
        );
    }
    Ok(())
}
