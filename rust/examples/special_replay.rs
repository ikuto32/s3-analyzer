//! The player's specials counted again from the readings kept in analysis files, against the
//! scoreboard's row of the player: a change of the counting rule (`pipeline::SpecialTracker`) is
//! scored in seconds, without reading a recording again.
//!
//!   cargo run --release --example special_replay -- [-v] FILE_OR_DIR...
//!
//! Files are analyses with their readings (`s3 analyze --readings`, the browser's exports). Per
//! folder (or file): the battles whose scoreboard shows the player's specials, how many of them
//! the count matches, how many are over and under, and (with -v) each battle that differs with
//! the times of the uses counted.

use std::path::{Path, PathBuf};

use s3::battle::BattleFile;
use s3::pipeline::Pipeline;

fn files_of(p: &Path) -> Vec<PathBuf> {
    if p.is_dir() {
        let mut v: Vec<PathBuf> = std::fs::read_dir(p).into_iter().flatten().filter_map(|e| e.ok()).map(|e| e.path()).filter(|f| f.extension().map_or(false, |x| x == "json")).collect();
        v.sort();
        v
    } else {
        vec![p.to_path_buf()]
    }
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let verbose = args.iter().any(|a| a == "-v");
    let (mut all, mut all_ok, mut all_over, mut all_under) = (0usize, 0usize, 0usize, 0usize);
    for a in args.iter().filter(|a| *a != "-v") {
        let (mut n, mut ok, mut over, mut under, mut changed) = (0usize, 0usize, 0usize, 0usize, 0usize);
        for f in files_of(Path::new(a)) {
            let Ok(bf) = BattleFile::load(&f) else { continue };
            let name = f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            for b in &bf.battles {
                let Some(shown) = b.scoreboard.as_ref().and_then(|s| s.me()).and_then(|r| r.special) else { continue };
                if b.readings.is_empty() {
                    continue;
                }
                let end = b.t_end.unwrap_or(f64::INFINITY);
                let uses = Pipeline::special_uses(&b.readings, &b.death_segments, end);
                let (counted, shown) = (uses.len() as i64, shown as i64);
                n += 1;
                ok += (counted == shown) as usize;
                over += (counted > shown) as usize;
                under += (counted < shown) as usize;
                changed += (uses.len() != b.specials_used) as usize;
                if verbose && (counted != shown || uses.len() != b.specials_used) {
                    let t0 = b.t_start.unwrap_or(0.0);
                    let at: Vec<String> = uses.iter().map(|u| format!("{:.1}", u.1 - t0)).collect();
                    println!("  {name} #{}: counted {counted} (the file has {}), scoreboard {shown}  uses at {}", b.index, b.specials_used, at.join(" "));
                }
            }
        }
        println!("{a}: {ok}/{n} match the scoreboard ({over} over, {under} under); {changed} counts differ from the file's");
        all += n;
        all_ok += ok;
        all_over += over;
        all_under += under;
    }
    println!("all: {all_ok}/{all} ({all_over} over, {all_under} under)");
    Ok(())
}
