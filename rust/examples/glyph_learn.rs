//! Learn the glyphs of some fields from a harvest directory into a fonts file, as `s3 glyphs`
//! does, without the `s3` binary (it can stay in use by a running analysis):
//!     cargo run --release --example glyph_learn -- HARVEST_DIR FONTS.json FIELD[,FIELD...] [MAX_SAMPLES]
//! Sets of other fields already in FONTS.json are kept; FONTS.report.json gets the learnt fields' reports.

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let harvest = std::path::Path::new(&args[1]);
    let out = std::path::Path::new(&args[2]);
    let fields: Vec<s3::text::Field> = args[3].split(',').map(|s| s3::text::Field::from_name(s.trim()).expect("field")).collect();
    // (the 4th argument: the most samples a field learns from, 6000 by default as `s3 glyphs`)
    let max: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(6000);
    let (mut fonts, reports) = s3::glyphs::build_fonts(harvest, &fields, max)?;
    if let Ok(old) = std::fs::read_to_string(out).map_err(anyhow::Error::from).and_then(|s| s3::glyphs::GlyphFonts::from_json(&s)) {
        for s in old.sets {
            if !fields.contains(&s.field) {
                fonts.sets.push(s);
            }
        }
        fonts.prepare();
    }
    std::fs::write(out, serde_json::to_string(&fonts)?)?;
    // the report beside it (`s3 glyphs` writes one): the learnt fields' reports in place of theirs
    let report = out.with_extension("report.json");
    let mut all: Vec<serde_json::Value> = std::fs::read_to_string(&report).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let names: Vec<&str> = fields.iter().map(|f| f.name()).collect();
    all.retain(|r| !r["field"].as_str().is_some_and(|f| names.contains(&f)));
    all.extend(reports.iter().map(|r| serde_json::to_value(r).unwrap_or_default()));
    std::fs::write(&report, serde_json::to_string_pretty(&all)?)?;
    for r in &reports {
        eprintln!("{}: train {} test {} glyphs {} exact {:.1}% meaning {:.1}%", r.field.name(), r.train, r.test, r.glyphs, r.exact * 100.0, r.meaning * 100.0);
        for (want, got) in r.wrong.iter().take(10) {
            eprintln!("  OCR {want:?} glyphs {got:?}");
        }
    }
    Ok(())
}
