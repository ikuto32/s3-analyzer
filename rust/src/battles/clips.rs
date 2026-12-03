//! Cut one clip per battle out of the source recording with ffmpeg (stream copy by default).

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, Result};

use crate::battle::Battle;
use crate::detectors::Outcome;
use crate::refdata;

const SCOREBOARD_TAIL: f64 = 8.0;

fn safe(s: &str) -> String {
    let out: String = s.chars().map(|c| if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_whitespace() { '_' } else { c }).collect();
    let out = out.trim_matches('_').to_string();
    if out.is_empty() { "x".into() } else { out }
}

pub fn clip_name(b: &Battle) -> String {
    let rule = b.rule.as_deref().map(|r| refdata::name_ja("rule", r)).unwrap_or_else(|| "rule".into());
    let stage = b.stage.as_deref().map(|s| refdata::name_ja("stage", s)).unwrap_or_else(|| "stage".into());
    let res = match b.result {
        Some(Outcome::Win) => "WIN",
        Some(Outcome::Lose) => "LOSE",
        None => "NA",
    };
    let (o, t) = b.final_scores();
    let score = if b.knockout == Some(true) { "KO".to_string() } else if let (Some(o), Some(t)) = (o, t) { format!("{o}-{t}") } else { String::new() };
    let when = match b.clock_start {
        Some(c) => c.format("%Y%m%d_%H%M").to_string(),
        None => format!("t{:05}", b.t_start.or(b.t_intro).unwrap_or(0.0) as i64),
    };
    let mut parts = vec![format!("{:03}", b.index), when, rule, stage, res.to_string()];
    if !score.is_empty() {
        parts.push(score);
    }
    format!("{}.mp4", safe(&parts.join("_")))
}

pub fn clip_range(b: &Battle, pad_before: f64, pad_after: f64) -> (f64, f64) {
    let start = b.t_intro.or_else(|| b.t_start.map(|s| s - 15.0)).unwrap_or(0.0);
    let start = (start - pad_before).max(0.0);
    let end = if let Some(s) = b.t_scoreboard {
        s + SCOREBOARD_TAIL
    } else if let Some(r) = b.t_result {
        r + 14.0
    } else if let Some(e) = b.t_end {
        e + 35.0
    } else {
        start + 420.0
    };
    (start, end + pad_after)
}

pub fn cut_clip(src: &Path, start: f64, end: f64, out: &Path, reencode: bool) -> Result<()> {
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-y", "-v", "error", "-ss", &format!("{start:.3}")]).arg("-i").arg(src).args(["-t", &format!("{:.3}", (end - start).max(1.0))]);
    if reencode {
        cmd.args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-c:a", "aac", "-b:a", "160k"]);
    } else {
        cmd.args(["-c", "copy", "-avoid_negative_ts", "make_zero"]);
    }
    cmd.args(["-movflags", "+faststart"]).arg(out);
    let st = cmd.status()?;
    if !st.success() {
        return Err(anyhow!("ffmpeg failed for {}", out.display()));
    }
    Ok(())
}

pub fn export_clips(src: &Path, battles: &[Battle], out_dir: &Path, pad_before: f64, pad_after: f64, reencode: bool, only: Option<&[usize]>, mut progress: impl FnMut(&str)) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for b in battles {
        if let Some(o) = only {
            if !o.contains(&b.index) {
                continue;
            }
        }
        let (s, e) = clip_range(b, pad_before, pad_after);
        let out = out_dir.join(clip_name(b));
        progress(&format!("clip {:03}: {:8.1}s - {:8.1}s -> {}", b.index, s, e, out.file_name().unwrap().to_string_lossy()));
        cut_clip(src, s, e, &out, reencode)?;
        paths.push(out);
    }
    Ok(paths)
}
