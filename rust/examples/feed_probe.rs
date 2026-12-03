//! The kill feed frame by frame, as the glyph reader (the browser build's reader) sees it, and the
//! kills the pipeline counts from it:
//!
//!   cargo run --release --example feed_probe -- VIDEO START END [FPS] [PNG_DIR]
//! (`S3_GLYPH_FONTS=file` reads with another font file)

use std::path::Path;
use std::sync::Arc;

use s3::detectors::{Detectors, FrameContext};
use s3::ffmpeg::{DecodeOptions, VideoSource};
use s3::glyphs::{GlyphFonts, GlyphReader};
use s3::icons::WeaponIconMatcher;
use s3::pipeline::Pipeline;
use s3::text::TextReader;

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 4 {
        anyhow::bail!("usage: feed_probe VIDEO START END [FPS] [PNG_DIR]");
    }
    let (start, end): (f64, f64) = (a[2].parse()?, a[3].parse()?);
    let fps: f64 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(10.0);
    let png = a.get(5).map(|s| Path::new(s).to_path_buf());
    let reader: Arc<dyn TextReader> = Arc::new(GlyphReader { fonts: GlyphFonts::load_default()?, fallback: None });
    let det = Detectors::new(reader, false);
    let icons = WeaponIconMatcher::load();
    let mut pipe = Pipeline::new(&det, &icons, "probe", None);
    let dec = DecodeOptions { fps, start, end: Some(end), width: Some(1280), ..Default::default() };
    if let Some(d) = &png {
        std::fs::create_dir_all(d)?;
    }
    let mut kills = 0usize;
    let mut prev: Vec<Option<s3::feed::FeedSig>> = vec![None, None];
    let mut seen: Vec<(f64, String, s3::feed::FeedSig)> = Vec::new();
    let quiet = std::env::var_os("S3_FEED_QUIET").is_some();
    for (t, frame) in VideoSource::open_with(Path::new(&a[1]), &dec)? {
        pipe.feed_frame(t, &frame);
        pipe.feed(t, &frame);
        let n = pipe.current().map_or(0, |b| b.my_kills);
        let mut line = String::new();
        if det.timer_visible(&frame) {
            let bf = det.read_battle_frame(&frame, t, false, FrameContext { rule: None, dead: false, teams: None });
            for e in &bf.feed {
                line.push_str(&format!("  row{} {:?} {:?} ({:.2})", e.row, e.kind, e.text, e.score));
            }
        } else {
            line.push_str("  (no timer)");
        }
        // what the two bars' names look like, against the frame before
        let sigs: Vec<Option<s3::feed::FeedSig>> = det.layout.feed_rows.iter().map(|r| s3::feed::feed_sig(&det.crop(&frame, *r))).collect();
        let sim = |a: &Option<s3::feed::FeedSig>, b: &Option<s3::feed::FeedSig>| match (a, b) {
            (Some(a), Some(b)) => format!("{:.2}", a.sim(b)),
            _ => "-".to_string(),
        };
        if sigs.iter().any(|s| s.is_some()) || prev.iter().any(|s| s.is_some()) {
            line.push_str(&format!("   | w {:?} {:?}  r1~r1 {} r0~r0 {} r0~r1 {} r1~r0now {}", sigs[0].as_ref().map(|s| s.w.round()), sigs[1].as_ref().map(|s| s.w.round()), sim(&sigs[1], &prev[1]), sim(&sigs[0], &prev[0]), sim(&sigs[0], &prev[1]), sim(&sigs[1], &sigs[0])));
        }
        for (i, r) in det.layout.feed_rows.iter().enumerate() {
            if let Some((a, b)) = s3::feed::feed_extent(&det.crop(&frame, *r)) {
                line.push_str(&format!(" x{i} {a:.0}-{b:.0} mid {:.1}", (a + b) / 2.0));
            }
        }
        prev = sigs;
        if n != kills {
            line.push_str(&format!("   <== kill #{n}"));
            kills = n;
        }
        // every lower-row picture with the name read for it, for the statistics at the end
        if let (Some(sg), true) = (prev[1].clone(), det.timer_visible(&frame)) {
            let bf = det.read_battle_frame(&frame, t, false, FrameContext { rule: None, dead: false, teams: None });
            if let Some(e) = bf.feed.iter().find(|e| e.row == 1 && e.kind == s3::detectors::FeedKind::Kill) {
                seen.push((t, s3::pipeline::feed_name(&e.text), sg));
            }
        }
        if !line.is_empty() && !quiet {
            println!("{t:8.2}{line}");
        }
        if let Some(d) = &png {
            for (i, r) in det.layout.feed_rows.iter().enumerate() {
                let c = det.crop(&frame, s3::frame::Rect::new(r.x1 - 42, r.y1, r.x2, r.y2));
                s3::frame::save_png(&c, &d.join(format!("{:08.2}_row{i}.png", t)))?;
            }
        }
    }
    // how alike the pictures of one bar are (frames less than 3 s apart with the same width), and
    // those of different bars of the same width (more than 6 s apart)
    let (mut same, mut other): (Vec<f32>, Vec<(f32, String, String)>) = (Vec::new(), Vec::new());
    for i in 0..seen.len() {
        for j in i + 1..seen.len() {
            let (a, b) = (&seen[i], &seen[j]);
            if (a.2.w - b.2.w).abs() > 4.0 {
                continue;
            }
            let r = a.2.sim(&b.2);
            if b.0 - a.0 < 3.0 {
                same.push(r);
            } else if b.0 - a.0 > 6.0 {
                other.push((r, a.1.clone(), b.1.clone()));
            }
        }
    }
    same.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let q = |v: &[f32], p: f64| v.get(((v.len() as f64 - 1.0) * p) as usize).copied().unwrap_or(f32::NAN);
    println!("kills {kills}; same bar: {} pairs, min {:.2} 1% {:.2} 5% {:.2} median {:.2}", same.len(), q(&same, 0.0), q(&same, 0.01), q(&same, 0.05), q(&same, 0.5));
    other.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    let hi = other.iter().filter(|x| x.0 >= 0.7).count();
    println!("bars of the same width more than 6 s apart: {} pairs, {} at 0.7 or more; the highest:", other.len(), hi);
    // (names read alike are the same name read twice: left out)
    let mut shown = std::collections::HashSet::new();
    let differ: Vec<&(f32, String, String)> = other.iter().filter(|x| strsim::normalized_levenshtein(&x.1, &x.2) < 0.34).collect();
    println!("of them with clearly different names: {} pairs, {} at 0.5 or more, {} at 0.7 or more", differ.len(), differ.iter().filter(|x| x.0 >= 0.5).count(), differ.iter().filter(|x| x.0 >= 0.7).count());
    for (r, a, b) in differ {
        if shown.insert((a.clone(), b.clone())) && shown.len() <= 25 {
            println!("   {r:.2}  {a} / {b}");
        }
    }
    Ok(())
}
