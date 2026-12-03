//! Glyph reading of one HUD field in a saved 1280x720 frame, with the score of every glyph for
//! every ink piece (checks rust/src/readers/glyphs/ on frames where it disagrees with OCR):
//! cargo run --release --example glyph_image -- FONTS.json FRAME.png FIELD [x0,y0,x1,y1]
use std::collections::HashMap;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let fonts = s3::glyphs::GlyphFonts::from_json(&std::fs::read_to_string(&args[1])?)?;
    let (frame, _) = s3::frame::load_image(std::path::Path::new(&args[2]))?;
    let field = s3::text::Field::from_name(&args[3]).expect("field");
    let hud = s3::hud::Layout::default();
    let rect = match args.get(4) {
        Some(r) => {
            let v: Vec<i32> = r.split(',').map(|x| x.trim().parse().expect("rect")).collect();
            s3::frame::Rect::new(v[0], v[1], v[2], v[3])
        }
        None => hud
            .named_boxes()
            .into_iter()
            .find(|(n, _)| *n == args[3])
            .map(|(_, r)| r)
            .expect("no HUD rect of that name; give x0,y0,x1,y1"),
    };
    let set = fonts.get(field).expect("no set for the field");
    let crop = frame.crop(rect);
    let band = set.band(&crop).expect("band");
    let line = set.read(&crop);
    println!("{} -> {:?} ({:.3}); band width {}", args[2], line.text, line.score, band.w);
    if let Some(sp) = set.spot {
        // a spotted field (the intro's stage name): each word's correlation where the text ends
        let mut v: Vec<(f32, &str)> = set.glyphs.iter().map(|g| (s3::glyphs::spot_score(g, &band, sp, 0.03).0, g.ch.as_str())).collect();
        v.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
        println!("  words: {}", v.iter().take(5).map(|(r, c)| format!("{c} {r:.3}")).collect::<Vec<_>>().join(", "));
        return Ok(());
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
        println!("  piece {a}..{b} ink {ink:.1} soft {soft}: {}", v.iter().take(5).map(|(c, r)| format!("{c} {r:.2}")).collect::<Vec<_>>().join(", "));
    }
    if let Ok(dir) = std::env::var("S3_GLYPH_BAND_PNG") {
        // the band as an image, 4x
        let mut img = s3::frame::Frame::zeros(band.w * 4, s3::glyphs::H * 4);
        for y in 0..s3::glyphs::H * 4 {
            for x in 0..band.w * 4 {
                let v = (band.at(x / 4, y / 4) * 255.0).clamp(0.0, 255.0) as u8;
                img.set_px(x, y, [v, v, v]);
            }
        }
        s3::frame::save_png(&img, &std::path::Path::new(&dir).join("band.png"))?;
    }
    Ok(())
}
