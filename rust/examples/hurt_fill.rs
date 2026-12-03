//! Fill the damage overlay and the low-ink warning (`HudReading::hurt` / `low_ink`, `s3::effects`)
//! into the readings of a saved analysis around the player's deaths, decoding only those seconds of
//! the recording: a quick way to try the death analysis on analyses made before the readers existed
//! (a full new analysis gives the same values on every reading). With `--ouch`, the 「やられた!」
//! signal (`HudReading::ouch`, `s3::effects::ouch_signal`) instead, in the readings of the 10 s
//! after each splat, and nothing else.
//!
//!   cargo run --release --example hurt_fill -- ANALYSIS.json VIDEO OUT.json [SECONDS_BEFORE] [--ouch]

use std::path::Path;

use s3::battle::BattleFile;
use s3::ffmpeg::{HwAccel, VideoSource};

fn main() -> anyhow::Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let ouch = args.iter().any(|a| a == "--ouch");
    args.retain(|a| a != "--ouch");
    anyhow::ensure!(args.len() >= 3, "usage: hurt_fill ANALYSIS.json VIDEO OUT.json [SECONDS_BEFORE] [--ouch]");
    let before: f64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(5.0);
    let mut bf = BattleFile::load(Path::new(&args[0]))?;
    let video = Path::new(&args[1]);
    let mut filled = 0usize;
    for b in bf.battles.iter_mut() {
        // the opponents' colour as the analysis read it (stored RGB; the reader takes BGR)
        let enemy = b.team_colors.map(|t| [t[1][2], t[1][1], t[1][0]]);
        let deaths: Vec<f64> = b.deaths.iter().map(|d| d.t).collect();
        for t in deaths {
            let (from, to) = if ouch { (t + 0.05, t + 10.0) } else { (t - before, t + 0.3) };
            let idx: Vec<usize> = (0..b.readings.len()).filter(|&i| b.readings[i].t >= from && b.readings[i].t <= to && b.readings[i].timer.is_some()).collect();
            if idx.is_empty() {
                continue;
            }
            // 30 fps: every source frame; each reading takes the one nearest its time
            let mut best: Vec<(f64, Option<u8>, u8)> = vec![(f64::INFINITY, None, 0); idx.len()];
            for (ft, f) in VideoSource::open(video, 30.0, from - 0.1, Some(to + 0.1), HwAccel::None, None)? {
                let near: Vec<usize> = (0..idx.len()).filter(|&k| (b.readings[idx[k]].t - ft).abs() < best[k].0.min(0.05)).collect();
                if near.is_empty() {
                    continue;
                }
                let (h, v) = if ouch { (None, s3::effects::ouch_signal(&f)) } else { (s3::effects::hurt(&f, enemy), s3::effects::low_ink(&f)) };
                for k in near {
                    best[k] = ((b.readings[idx[k]].t - ft).abs(), h, v);
                }
            }
            for (k, &i) in idx.iter().enumerate() {
                if best[k].0.is_finite() {
                    if ouch {
                        b.readings[i].ouch = Some(best[k].2).filter(|v| *v >= 40);
                    } else {
                        b.readings[i].hurt = best[k].1;
                        b.readings[i].low_ink = Some(best[k].2).filter(|v| *v >= 40);
                    }
                    filled += 1;
                }
            }
        }
    }
    eprintln!("filled {filled} readings");
    bf.save(Path::new(&args[2]), true)?;
    Ok(())
}
