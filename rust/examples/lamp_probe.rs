//! The eight HUD icons frame by frame, as `s3::lamps` reads them, for checking and tuning the
//! splat and special readers against the players' numbers (tools/slot_players.py, accuracy.py):
//!
//!   cargo run --release --example lamp_probe -- ANALYSIS.json OUT.jsonl [--fps 10] [--battles 3,7]
//!
//! One line per battle frame: {"b": battle index, "t", "hud", "map", "s": [size own, other],
//! "f": [[fit, art, badge, pale, x_grey, x_even] x 8]}, on the map screen {"b", "t", "mapx":
//! [crossed out x 8 rows (the gear reader's masks)], "mapw": [weapon x 8 rows]}, and one
//! {"battle": ...} line per battle with its times.

use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use s3::battle::BattleFile;
use s3::detectors::Detectors;
use s3::ffmpeg::{DecodeOptions, VideoSource};
use s3::glyphs::{GlyphFonts, GlyphReader};
use s3::lamps::Lamps;
use s3::text::TextReader;

fn main() -> anyhow::Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut take = |name: &str| -> Option<String> {
        let i = args.iter().position(|a| a == name)?;
        let v = args.get(i + 1).cloned();
        args.drain(i..(i + 2).min(args.len()));
        v
    };
    let fps: f64 = take("--fps").map(|v| v.parse().unwrap()).unwrap_or(10.0);
    let only: Option<Vec<usize>> = take("--battles").map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect());
    if args.len() < 2 {
        anyhow::bail!("usage: lamp_probe ANALYSIS.json OUT.jsonl [--fps 10] [--battles 3,7]");
    }
    let doc = BattleFile::load(Path::new(&args[0]))?;
    let mut video = std::path::PathBuf::from(&doc.source);
    if !video.is_file() {
        video = s3::config::project_root().join(&doc.source);
    }
    let reader: Arc<dyn TextReader> = Arc::new(GlyphReader { fonts: GlyphFonts::load_default()?, fallback: None });
    let det = Detectors::new(reader, false);
    let gear = s3::gear::GearIcons::load();
    let mut out = std::io::BufWriter::new(std::fs::File::create(&args[1])?);
    for b in &doc.battles {
        if only.as_ref().is_some_and(|o| !o.contains(&b.index)) {
            continue;
        }
        let (Some(t0), Some(t1)) = (b.t_start, b.t_end) else { continue };
        writeln!(out, "{}", serde_json::json!({"battle": b.index, "t_start": t0, "t_end": t1, "my_slot": b.my_slot, "deaths": b.death_segments}))?;
        let started = std::time::Instant::now();
        // the references from the seconds after GO
        let mut lamps = Lamps::default();
        let o = DecodeOptions { fps, start: t0 + 5.0, end: Some(t0 + 12.0), width: Some(1280), skip_noref: true, ..Default::default() };
        for (_, f) in VideoSource::open_with(&video, &o)? {
            if det.timer_visible(&f) && !det.dead_overlay(&f) && !det.map_open(&f) {
                lamps.add_opening(&f);
            }
        }
        lamps.build();
        if !lamps.ready() {
            eprintln!("battle {}: no reference", b.index);
            continue;
        }
        let tc = lamps.team_colors().unwrap();
        eprintln!("battle {}: team colours (BGR) {:?} {:?}", b.index, tc[0].map(|v| v.round()), tc[1].map(|v| v.round()));
        let o = DecodeOptions { fps, start: t0 - 1.0, end: Some(t1 + 1.5), width: Some(1280), skip_noref: true, ..Default::default() };
        let mut n = 0usize;
        for (t, f) in VideoSource::open_with(&video, &o)? {
            let hud = det.timer_visible(&f);
            let map = det.dead_overlay(&f) || det.map_open(&f);
            // the map screen: which rows are crossed out (splatted), and the weapon of each row drawn
            if let Some(g) = gear.as_ref().filter(|g| g.map_shown(&f)) {
                let crossed: Vec<bool> = (0..8).map(|row| g.row_crossed(&f, row)).collect();
                let rows = g.read_map(&f);
                let weapons: Vec<Option<String>> = rows.iter().map(|r| r.as_ref().and_then(|r| r.weapon.as_ref().map(|p| p.key.clone()))).collect();
                writeln!(out, "{}", serde_json::json!({"b": b.index, "t": (t * 1000.0).round() / 1000.0, "mapx": crossed, "mapw": weapons}))?;
                continue;
            }
            let Some(r) = lamps.read(t, &f) else { continue };
            let feats: Vec<Vec<f32>> = r.iter().map(|x| [x.fit, x.art, x.badge, x.pale, x.x_grey, x.x_even].iter().map(|v| (v * 1000.0).round() / 1000.0).collect()).collect();
            writeln!(out, "{}", serde_json::json!({"b": b.index, "t": (t * 1000.0).round() / 1000.0, "hud": hud, "map": map, "s": lamps.scales(), "f": feats}))?;
            n += 1;
        }
        eprintln!("battle {}: {} frames in {:.1}s", b.index, n, started.elapsed().as_secs_f64());
    }
    out.flush()?;
    Ok(())
}
