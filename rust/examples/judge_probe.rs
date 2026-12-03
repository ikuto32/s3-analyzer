//! The result screen's final counts frame by frame, as the glyph reader (the browser build's
//! reader) sees them: every frame of a stretch of a recording, both boxes' text, score and the
//! parsed count; optionally the crops as PNGs.
//!
//!   cargo run --release --example judge_probe -- VIDEO START END [FPS] [PNG_DIR]
//! (`S3_GLYPH_FONTS=file` reads with another font file)

use std::path::Path;
use std::sync::Arc;

use s3::detectors::Detectors;
use s3::ffmpeg::{DecodeOptions, VideoSource};
use s3::glyphs::{GlyphFonts, GlyphReader};
use s3::text::{Field, TextReader};

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 4 {
        anyhow::bail!("usage: judge_probe VIDEO START END [FPS] [PNG_DIR]");
    }
    let (start, end): (f64, f64) = (a[2].parse()?, a[3].parse()?);
    let fps: f64 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(10.0);
    let png = a.get(5).map(|s| Path::new(s).to_path_buf());
    let fonts = GlyphFonts::load_default()?;
    let set = fonts.get(Field::Judge).expect("no judge font").clone();
    let reader: Arc<dyn TextReader> = Arc::new(GlyphReader { fonts, fallback: None });
    let det = Detectors::new(reader, false);
    let dec = DecodeOptions { fps, start, end: Some(end), width: Some(1280), ..Default::default() };
    if let Some(d) = &png {
        std::fs::create_dir_all(d)?;
    }
    for (t, frame) in VideoSource::open_with(Path::new(&a[1]), &dec)? {
        let scene = det.scene_non_battle(&frame, true);
        if !det.judge_visible(&frame) {
            println!("{t:8.2}  {scene:?} (no judge band)");
            continue;
        }
        let our = det.crop(&frame, det.layout.judge_our);
        let their = det.crop(&frame, det.layout.judge_their);
        let (lo, lt) = (set.read(&our), set.read(&their));
        let (vo, vt, ko) = det.read_judge(&frame);
        println!("{t:8.2}  {scene:?} ours {:?} ({:.2}) -> {vo:?}   theirs {:?} ({:.2}) -> {vt:?}   ko {ko:?}", lo.text, lo.score, lt.text, lt.score);
        if let Some(d) = &png {
            s3::frame::save_png(&our, &d.join(format!("{:08.2}_our.png", t)))?;
            s3::frame::save_png(&their, &d.join(format!("{:08.2}_their.png", t)))?;
        }
    }
    Ok(())
}
