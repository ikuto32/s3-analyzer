//! How a font reads labelled crops of one field (a recorder directory, e.g. `tools/intro_harvest.py`
//! output kept out of learning): same meaning to the pipeline, not read, read as something else.
//!     cargo run --release --example glyph_eval -- FONTS.json DIR FIELD [--show N] [--dump PNG_DIR] [--rule]
use std::collections::HashMap;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let fonts = s3::glyphs::GlyphFonts::from_json(&std::fs::read_to_string(&args[1])?)?;
    let dir = std::path::Path::new(&args[2]);
    let field = s3::text::Field::from_name(&args[3]).expect("field");
    let show: usize = args.iter().position(|a| a == "--show").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()).unwrap_or(10);
    // crops read wrong, as PNG
    let dump = args.iter().position(|a| a == "--dump").and_then(|i| args.get(i + 1)).map(std::path::PathBuf::from);
    if let Some(d) = &dump {
        std::fs::create_dir_all(d)?;
    }
    // --rule: only the rule each reading names (the scoreboard header's rule overrides the intro's)
    let rule_only = args.iter().any(|a| a == "--rule");
    let reader = s3::glyphs::GlyphReader { fonts, fallback: None };
    let mut runs: Vec<String> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().and_then(|s| s.strip_suffix(".jsonl")).filter(|s| !s.ends_with(".meta")).map(|s| s.to_string()))
        .collect();
    runs.sort();
    let (mut n, mut same, mut empty) = (0usize, 0usize, 0usize);
    let mut per_label: HashMap<String, (usize, usize)> = HashMap::new();
    let mut wrong: Vec<String> = Vec::new();
    // reading scores of the right readings and of the readings that name something else
    let (mut right_scores, mut wrong_scores): (Vec<f32>, Vec<f32>) = (Vec::new(), Vec::new());
    for run in &runs {
        for (s, crop) in s3::text::load_samples(dir, run)? {
            if s.field != field {
                continue;
            }
            let Some(label) = s3::vocab::canonical_label(field, &s.text, s.score) else { continue };
            let got = s3::text::TextReader::read_one(&reader, field, &crop, 2.0);
            n += 1;
            let e = per_label.entry(label.clone()).or_insert((0, 0));
            e.0 += 1;
            let agrees = if rule_only {
                s3::detectors::rule_from_text(&got.text) == s3::detectors::rule_from_text(&label)
            } else {
                s3::vocab::same_meaning(field, &got.text, &label)
            };
            if agrees {
                same += 1;
                e.1 += 1;
                right_scores.push(got.score);
            } else {
                if !got.text.trim().is_empty() {
                    wrong_scores.push(got.score);
                }
                if got.text.trim().is_empty() || (rule_only && s3::detectors::rule_from_text(&got.text).is_none()) {
                    empty += 1;
                }
                if wrong.len() < show {
                    wrong.push(format!("  {run}@{}: {label:?} -> {:?} ({:.3})", s.offset, got.text, got.score));
                }
                if let Some(d) = &dump {
                    s3::frame::save_png(&crop, &d.join(format!("{run}_{}.png", s.offset)))?;
                }
            }
        }
    }
    let mut pl: Vec<_> = per_label.into_iter().collect();
    pl.sort();
    println!("{}: {same} of {n} read as their label ({:.1}%), {empty} not read, {} read as something else", field.name(), same as f64 * 100.0 / n.max(1) as f64, n - same - empty);
    for (l, (k, ok)) in pl {
        println!("   {l}: {ok}/{k}");
    }
    for w in wrong {
        println!("{w}");
    }
    for (name, v) in [("right", &mut right_scores), ("wrong", &mut wrong_scores)] {
        v.sort_by(|a, b| a.total_cmp(b));
        if !v.is_empty() {
            let q = |f: f64| v[((v.len() - 1) as f64 * f) as usize];
            println!("scores {name}: n {} min {:.3} p1 {:.3} p5 {:.3} median {:.3} max {:.3}", v.len(), v[0], q(0.01), q(0.05), q(0.5), v[v.len() - 1]);
        }
    }
    Ok(())
}
