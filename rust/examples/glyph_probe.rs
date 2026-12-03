//! Per-piece glyph scores for harvested samples (checks rust/src/readers/glyphs/):
//! cargo run --release --example glyph_probe -- FONTS.json HARVEST_DIR FIELD TEXT [N]
use std::collections::HashMap;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let fonts = s3::glyphs::GlyphFonts::from_json(&std::fs::read_to_string(&args[1])?)?;
    let dir = std::path::Path::new(&args[2]);
    let field = s3::text::Field::from_name(&args[3]).expect("field");
    let want = &args[4];
    let n: usize = args.get(5).and_then(|s| s.parse().ok()).unwrap_or(2);
    let set = fonts.get(field).expect("no set for the field");
    let mut runs: Vec<String> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().and_then(|s| s.strip_suffix(".jsonl")).map(|s| s.to_string()))
        .collect();
    runs.sort();
    let mut shown = 0;
    'outer: for run in runs {
        for (s, crop) in s3::text::load_samples(dir, &run)? {
            if s.field != field || s.text.trim() != want || s.score < 0.9 {
                continue;
            }
            // feed rows recorded before 2026-11-10 began with the splat icons (as glyphs::build_fonts)
            let crop = if field == s3::text::Field::Feed && crop.width == 343 { crop.crop(s3::frame::Rect::new(42, 0, 343, crop.height as i32)) } else { crop };
            let Some(band) = set.band(&crop) else { continue };
            let crop = s3::glyphs::text_part(field, &crop).into_owned();
            let line = set.read_band(&band);
            let only_wrong = std::env::var_os("S3_PROBE_WRONG").is_some();
            if only_wrong && line.text.replace(' ', "") == want.replace(' ', "") {
                continue;
            }
            println!("sample {:?} -> {:?} ({:.3}); band width {}; {run} @{}", s.text, line.text, line.score, band.w, s.offset);
            if let Ok(dir) = std::env::var("S3_GLYPH_BAND_PNG") {
                // the crop (3x) above its band (2x)
                let (cw, ch) = (crop.width * 3, crop.height * 3);
                let (bw, bh) = (band.w * 2, s3::glyphs::H * 2);
                let mut img = s3::frame::Frame::zeros(cw.max(bw), ch + bh + 2);
                for y in 0..ch {
                    for x in 0..cw {
                        img.set_px(x, y, crop.px(x / 3, y / 3));
                    }
                }
                for y in 0..bh {
                    for x in 0..bw {
                        let v = (band.at(x / 2, y / 2) * 255.0).clamp(0.0, 255.0) as u8;
                        img.set_px(x, ch + 2 + y, [v, v, v]);
                    }
                }
                let _ = std::fs::create_dir_all(&dir);
                s3::frame::save_png(&img, &std::path::Path::new(&dir).join(format!("{}_{shown}.png", args[3])))?;
            }
            for (a, b, ink, soft) in s3::glyphs::debug_pieces(&band, set) {
                let mut sc: HashMap<String, f32> = HashMap::new();
                for g in &set.glyphs {
                    let r = s3::glyphs::group_score(g, &band, a, b);
                    let e = sc.entry(g.ch.clone()).or_insert(f32::MIN);
                    *e = e.max(r);
                }
                let mut v: Vec<(String, f32)> = sc.into_iter().collect();
                v.sort_by(|x, y| y.1.partial_cmp(&x.1).unwrap());
                println!("  piece {a}..{b} ink {ink:.1} soft {soft}: {}", v.iter().take(4).map(|(c, r)| format!("{c} {r:.2}")).collect::<Vec<_>>().join(", "));
            }
            shown += 1;
            if shown >= n {
                break 'outer;
            }
        }
    }
    Ok(())
}
