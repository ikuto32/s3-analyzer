//! The evaluation in use (data/models/eval/live.json) scored on battles it was not fitted on:
//! analysis files with their readings (`s3 analyze --readings`) of other players' recordings.
//!
//!   cargo run --release --example eval_check -- DIR [DIR...]
//!
//! Each DIR holds analysis files (one group: a player, a level). Every battle with a result is
//! replayed through the tracker as the pages do it, one moment every 2 s of battle time, and the
//! win chance at each moment is compared with how the battle ended: how often the side above
//! 50 % won (by minute of the battle and by rule), and the share of battles won among the moments
//! given each tenth of a chance (calibration), per group and over all of them.

use std::collections::BTreeMap;
use std::path::Path;

use s3::evaluate::train::{load_samples, Sample};
use s3::evaluate::EvalModel;

#[derive(Default)]
struct Tally {
    n: usize,
    right: usize,
    sum_p: f64,
    sum_y: f64,
}

impl Tally {
    fn add(&mut self, p: f64, y: f64) {
        self.n += 1;
        self.right += ((p > 0.5) == (y > 0.5)) as usize;
        self.sum_p += p;
        self.sum_y += y;
    }
    fn accuracy(&self) -> f64 {
        self.right as f64 / self.n.max(1) as f64
    }
}

fn minute(s: &Sample) -> &'static str {
    if s.snap.overtime {
        return "overtime";
    }
    match s.snap.model_clock() {
        e if e < 60.0 => "0-1",
        e if e < 120.0 => "1-2",
        e if e < 180.0 => "2-3",
        e if e < 240.0 => "3-4",
        _ => "4-5",
    }
}

fn show(name: &str, samples: &[(Sample, f64)], battles: usize) {
    if samples.is_empty() {
        println!("\n== {name}: no battle with a result and readings");
        return;
    }
    let mut all = Tally::default();
    let mut by_minute: BTreeMap<&str, Tally> = BTreeMap::new();
    let mut by_rule: BTreeMap<String, Tally> = BTreeMap::new();
    let mut cal: BTreeMap<usize, Tally> = BTreeMap::new();
    let mut won: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for (s, p) in samples {
        all.add(*p, s.y);
        by_minute.entry(minute(s)).or_default().add(*p, s.y);
        by_rule.entry(s.rule.clone()).or_default().add(*p, s.y);
        cal.entry(((p * 10.0) as usize).min(9)).or_default().add(*p, s.y);
        won.insert((s.session, s.battle), s.y);
    }
    let wins = won.values().filter(|y| **y > 0.5).count();
    println!("\n== {name}: {battles} battles ({wins} won of {} with samples), {} moments", won.len(), all.n);
    println!("  right side above 50 %: {:.1} %", all.accuracy() * 100.0);
    let line = |m: &BTreeMap<&str, Tally>| m.iter().map(|(k, t)| format!("{k} {:.1} % ({})", t.accuracy() * 100.0, t.n)).collect::<Vec<_>>().join("  ");
    println!("  by minute: {}", line(&by_minute));
    println!("  by rule: {}", by_rule.iter().map(|(k, t)| format!("{k} {:.1} % ({})", t.accuracy() * 100.0, t.n)).collect::<Vec<_>>().join("  "));
    println!("  chance given -> battles won (moments):");
    for (d, t) in &cal {
        let (p, y) = (t.sum_p / t.n as f64, t.sum_y / t.n as f64);
        println!("    {:>3}-{:<3} %: given {:>5.1} %, won {:>5.1} %  ({:+5.1})  {}", d * 10, d * 10 + 10, p * 100.0, y * 100.0, (y - p) * 100.0, t.n);
    }
}

fn main() -> anyhow::Result<()> {
    let dirs: Vec<String> = std::env::args().skip(1).collect();
    if dirs.is_empty() {
        anyhow::bail!("usage: eval_check DIR [DIR...]");
    }
    let model = EvalModel::load().ok_or_else(|| anyhow::anyhow!("data/models/eval/live.json is missing"))?;
    let mut every: Vec<(Sample, f64)> = Vec::new();
    let mut total = 0usize;
    for (g, dir) in dirs.iter().enumerate() {
        let (samples, battles) = load_samples(Path::new(dir), 2.0, &mut |_| {})?;
        let scored: Vec<(Sample, f64)> = samples
            .into_iter()
            .filter_map(|mut s| {
                let p = model.evaluate(Some(&s.rule), &s.snap)?.win as f64;
                // (sessions are numbered per folder: kept apart over all of them)
                s.session += g * 10_000;
                Some((s, p))
            })
            .collect();
        show(dir, &scored, battles);
        total += battles;
        every.extend(scored);
    }
    if dirs.len() > 1 {
        show("all", &every, total);
    }
    Ok(())
}
