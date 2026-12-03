//! Read the result scoreboard of a saved 1280x720 frame with the glyph templates and print every
//! row (checks the browser build's scoreboard reading):
//! cargo run --release --example scoreboard_probe -- FRAME.png
use std::sync::Arc;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let (frame, _) = s3::frame::load_image(std::path::Path::new(&args[1]))?;
    let fonts = s3::glyphs::GlyphFonts::load_default()?;
    let reader: Arc<dyn s3::text::TextReader> = Arc::new(s3::glyphs::GlyphReader { fonts, fallback: None });
    let det = s3::detectors::Detectors::new(reader, false);
    let icons = s3::icons::WeaponIconMatcher::load();
    let sb = s3::scoreboard::ScoreboardParser::new(&det, &icons).parse(&frame, 0.0);
    println!("lobby {:?} rule {:?} stage {:?} top_result {:?} count_text {:?}", sb.lobby, sb.rule, sb.stage, sb.top_result, sb.count_text);
    for r in sb.top.iter().chain(sb.bottom.iter()) {
        println!(
            "{:6} {} {:20} weapon {:24} K/A {:?} A {:?} D {:?} SP {:?} inked {:?}{}",
            r.team,
            r.rank_in_team,
            r.name,
            r.weapon.clone().unwrap_or_default(),
            r.kill_or_assist,
            r.assist,
            r.death,
            r.special,
            r.inked,
            if r.me { "  <- me" } else { "" }
        );
    }
    Ok(())
}
