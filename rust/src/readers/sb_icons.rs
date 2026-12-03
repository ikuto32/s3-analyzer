//! The scoreboard's weapon and special icons, read with what real scoreboards look like: the mean
//! features of every weapon's and special's icon, learnt from crops labelled by the player's
//! stat.ink battles (`tools/scoreboard_gt.py` cuts them, `s3 icons train` learns them into
//! `data/models/hud/sb_icons.json`).
//!
//! The icons are small (about 30 x 15 px of a 1280 x 720 frame) and drawn partly in the team's ink
//! colour, which changes from battle to battle; variant kits of one weapon share the icon's shape
//! and differ in a small badge and in the special. So a crop is described without colour (the
//! brightest channel for the whole icon, the darkest channel for its white and grey parts), and a
//! weapon's score adds its special's: the special icon of the same row.

use serde::{Deserialize, Serialize};

use crate::frame::{Frame, Rect};
use crate::icons::IconMatch;

/// The weapon icon of a scoreboard row: right of the player's face icon, left of the name
/// (reference coordinates relative to the row's centre y).
pub const SB_WEAPON: (i32, i32, i32, i32) = (700, -18, 752, 18);
/// The special icon above "x02" in the special column.
pub const SB_SPECIAL: (i32, i32, i32, i32) = (1060, -22, 1100, 4);

fn rect_at(r: (i32, i32, i32, i32), y: i32, dx: i32, dy: i32) -> Rect {
    Rect::new(r.0 + dx, y + r.1 + dy, r.2 + dx, y + r.3 + dy)
}

fn size(r: (i32, i32, i32, i32)) -> (usize, usize) {
    ((r.2 - r.0) as usize, (r.3 - r.1) as usize)
}

/// Colour-free description of an icon crop (resized to `w` x `h` reference pixels first): the
/// brightest and the darkest channel at half resolution, each centred and scaled to unit length.
pub fn icon_features(c: &Frame, w: usize, h: usize) -> Vec<f32> {
    let c = if c.width == w && c.height == h { c.clone() } else { c.resize(w, h) };
    let (hw, hh) = (w / 2, h / 2);
    let mut hi = vec![0f32; hw * hh];
    let mut lo = vec![0f32; hw * hh];
    for y in 0..hh * 2 {
        for x in 0..hw * 2 {
            let p = c.px(x, y);
            let i = (y / 2) * hw + x / 2;
            hi[i] += p[0].max(p[1]).max(p[2]) as f32;
            lo[i] += p[0].min(p[1]).min(p[2]) as f32;
        }
    }
    unit(&mut hi);
    unit(&mut lo);
    hi.extend(lo);
    hi
}

fn unit(v: &mut [f32]) {
    let m = v.iter().sum::<f32>() / v.len().max(1) as f32;
    for x in v.iter_mut() {
        *x -= m;
    }
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
    for x in v.iter_mut() {
        *x /= n;
    }
}

/// The crop shows a settled row (its black background), not the panel sliding in or the ink splat
/// of the screen change.
pub fn row_settled(c: &Frame) -> bool {
    let mut dark = 0usize;
    for y in 0..c.height {
        for x in 0..c.width {
            let p = c.px(x, y);
            dark += (p[0].max(p[1]).max(p[2]) < 60) as usize;
        }
    }
    dark as f64 >= 0.40 * (c.width * c.height).max(1) as f64
}

/// Similarity of two feature vectors (-1..1: both halves are unit vectors).
fn sim(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>() / 2.0
}

/// One class: its key, the mean features of its crops and how many there were.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IconClass {
    pub key: String,
    pub n: usize,
    pub f: Vec<f32>,
}

/// `data/models/hud/sb_icons.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SbIcons {
    pub version: u32,
    pub weapons: Vec<IconClass>,
    pub specials: Vec<IconClass>,
    /// weight of the special's similarity in a weapon's score
    pub special_weight: f32,
    /// a reading counts when its score is at least `min_score` and `min_margin` above the runner-up
    pub min_score: f32,
    pub min_margin: f32,
    #[serde(default)]
    pub report: serde_json::Value,
}

fn special_of(weapon: &str) -> Option<String> {
    crate::refdata::get("weapon", weapon).and_then(|w| w.special.as_ref()).map(|k| k.key.clone())
}

impl SbIcons {
    pub const PATH: &'static str = "models/hud/sb_icons.json";

    pub fn load() -> Option<Self> {
        crate::config::read_data_json(Self::PATH)
    }

    /// Best similarity of the row's crop to every class over shifts of up to a pixel (the panel may
    /// stop a pixel off).
    fn sims(frame: &Frame, sx: f64, sy: f64, y: i32, r: (i32, i32, i32, i32), classes: &[IconClass]) -> Vec<f32> {
        let (w, h) = size(r);
        let mut best = vec![f32::MIN; classes.len()];
        for dy in -1..=1 {
            for dx in -1..=1 {
                let c = frame.crop(rect_at(r, y, dx, dy).scaled(sx, sy));
                if c.is_empty() {
                    continue;
                }
                let f = icon_features(&c, w, h);
                for (k, cl) in classes.iter().enumerate() {
                    best[k] = best[k].max(sim(&f, &cl.f));
                }
            }
        }
        best
    }

    /// Joint scores (weapon icon + `special_weight` x its special's icon) of every weapon, best first.
    fn ranked<'a>(&'a self, ws: &[f32], special: &std::collections::HashMap<&str, f32>) -> Vec<(f32, &'a str)> {
        let mut v: Vec<(f32, &str)> = self
            .weapons
            .iter()
            .zip(ws)
            .map(|(c, s)| {
                let sp = special_of(&c.key).and_then(|k| special.get(k.as_str()).copied()).unwrap_or(0.0);
                ((s + self.special_weight * sp) / (1.0 + self.special_weight), c.key.as_str())
            })
            .collect();
        v.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        v
    }

    /// The weapon of the scoreboard row at reference y (`sx`, `sy` scale reference coordinates to
    /// the frame). A reading below the thresholds comes back with its runner-up as close as the best
    /// (not confident).
    pub fn read_row(&self, frame: &Frame, sx: f64, sy: f64, y: i32) -> IconMatch {
        let none = IconMatch { key: None, score: 0.0, second: None, second_score: 0.0 };
        let c = frame.crop(rect_at(SB_WEAPON, y, 0, 0).scaled(sx, sy));
        if c.is_empty() || !row_settled(&c) {
            return none;
        }
        let ws = Self::sims(frame, sx, sy, y, SB_WEAPON, &self.weapons);
        let ss = Self::sims(frame, sx, sy, y, SB_SPECIAL, &self.specials);
        let sp: std::collections::HashMap<&str, f32> = self.specials.iter().zip(&ss).map(|(c, s)| (c.key.as_str(), *s)).collect();
        let r = self.ranked(&ws, &sp);
        let Some(&(b, key)) = r.first() else { return none };
        let (s2, k2) = r.get(1).copied().unwrap_or((0.0, ""));
        let ok = b >= self.min_score && b - s2 >= self.min_margin;
        IconMatch { key: Some(key.to_string()), score: b as f64, second: Some(k2.to_string()), second_score: if ok { s2 as f64 } else { b as f64 } }
    }
}

/// Learning the reader from labelled crops (native only).
#[cfg(not(target_arch = "wasm32"))]
pub mod train {
    use std::collections::{BTreeMap, HashMap};
    use std::path::Path;

    use anyhow::{bail, Result};
    use rayon::prelude::*;
    use serde_json::json;

    use super::*;

    struct Sample {
        session: String,
        weapon: String,
        special: Option<String>,
        wf: Vec<f32>,
        sf: Option<Vec<f32>>,
    }

    /// Mean features per key (each half renormalised to unit length, as a single crop's).
    fn means<'a>(items: impl Iterator<Item = (&'a str, &'a Vec<f32>)>) -> Vec<IconClass> {
        let mut acc: BTreeMap<&str, (Vec<f32>, usize)> = BTreeMap::new();
        for (k, f) in items {
            let e = acc.entry(k).or_insert_with(|| (vec![0.0; f.len()], 0));
            for (a, b) in e.0.iter_mut().zip(f.iter()) {
                *a += b;
            }
            e.1 += 1;
        }
        acc.into_iter()
            .map(|(k, (mut v, n))| {
                let half = v.len() / 2;
                let (a, b) = v.split_at_mut(half);
                for part in [a, b] {
                    let nrm = part.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
                    for x in part.iter_mut() {
                        *x = ((*x / nrm) * 1e4).round() / 1e4;
                    }
                }
                IconClass { key: k.to_string(), n, f: v }
            })
            .collect()
    }

    fn sims(f: &[f32], classes: &[IconClass]) -> Vec<f32> {
        classes.iter().map(|c| sim(f, &c.f)).collect()
    }

    /// Learn from `dir` (index.jsonl and the crops of tools/scoreboard_gt.py); the model carries its
    /// held-out accuracy (folds by session) and the thresholds that keep 99 % of readings right.
    pub fn train(dir: &Path, progress: &mut dyn FnMut(&str)) -> Result<SbIcons> {
        let index = std::fs::read_to_string(dir.join("index.jsonl"))?;
        let rows: Vec<serde_json::Value> = index.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        let (ww, wh) = size(SB_WEAPON);
        let (sw, sh) = size(SB_SPECIAL);
        let samples: Vec<Sample> = rows
            .par_iter()
            .filter_map(|r| {
                let (img, _) = crate::frame::load_image(&dir.join(r["w_file"].as_str()?)).ok()?;
                if !row_settled(&img) {
                    return None;
                }
                let sf = r["s_file"].as_str().and_then(|s| crate::frame::load_image(&dir.join(s)).ok()).map(|(i, _)| icon_features(&i, sw, sh));
                Some(Sample {
                    session: r["session"].as_str()?.to_string(),
                    weapon: r["weapon"].as_str()?.to_string(),
                    special: r["special"].as_str().map(str::to_string),
                    wf: icon_features(&img, ww, wh),
                    sf,
                })
            })
            .collect();
        progress(&format!("{} settled crops of {} labelled rows", samples.len(), rows.len()));
        if samples.len() < 200 {
            bail!("too few labelled crops in {}", dir.display());
        }
        let mut sessions: Vec<&str> = samples.iter().map(|s| s.session.as_str()).collect();
        sessions.sort();
        sessions.dedup();
        let fold_of: HashMap<&str, usize> = sessions.iter().enumerate().map(|(i, s)| (*s, i % 5)).collect();
        let lam = 0.5f32;
        let (mut n, mut ok_w, mut ok_s, mut ok_j, mut n_s) = (0usize, 0usize, 0usize, 0usize, 0usize);
        // (score, margin, right) of every held-out reading, for the thresholds
        let mut held: Vec<(f32, f32, bool)> = Vec::new();
        for fold in 0..5 {
            let train: Vec<&Sample> = samples.iter().filter(|s| fold_of[s.session.as_str()] != fold).collect();
            let test: Vec<&Sample> = samples.iter().filter(|s| fold_of[s.session.as_str()] == fold).collect();
            let model = SbIcons {
                version: 1,
                weapons: means(train.iter().map(|s| (s.weapon.as_str(), &s.wf))),
                specials: means(train.iter().filter_map(|s| Some((s.special.as_deref()?, s.sf.as_ref()?)))),
                special_weight: lam,
                min_score: 0.0,
                min_margin: 0.0,
                report: serde_json::Value::Null,
            };
            for s in &test {
                n += 1;
                let ws = sims(&s.wf, &model.weapons);
                let wbest = ws.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).map(|x| x.0).unwrap_or(0);
                ok_w += (model.weapons[wbest].key == s.weapon) as usize;
                let mut sp: HashMap<&str, f32> = HashMap::new();
                if let Some(f) = &s.sf {
                    let ss = sims(f, &model.specials);
                    let sbest = ss.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).map(|x| x.0).unwrap_or(0);
                    if let Some(k) = &s.special {
                        n_s += 1;
                        ok_s += (model.specials[sbest].key == *k) as usize;
                    }
                    sp = model.specials.iter().zip(ss).map(|(c, v)| (c.key.as_str(), v)).collect();
                }
                let r = model.ranked(&ws, &sp);
                let right = r[0].1 == s.weapon;
                ok_j += right as usize;
                held.push((r[0].0, r[0].0 - r.get(1).map_or(0.0, |x| x.0), right));
            }
        }
        // thresholds: of those keeping held-out readings 99 % right, the one that reads the most rows
        let mut pick = (1.0f32, 1.0f32, 0usize, 0usize);
        for ms in [0.0f32, 0.30, 0.40, 0.45, 0.50, 0.55, 0.60, 0.65, 0.70, 0.75, 0.80] {
            for mm in [0.0f32, 0.005, 0.01, 0.02, 0.03, 0.05, 0.08, 0.12] {
                let kept: Vec<&(f32, f32, bool)> = held.iter().filter(|h| h.0 >= ms && h.1 >= mm).collect();
                let right = kept.iter().filter(|h| h.2).count();
                if !kept.is_empty() && right as f64 >= 0.99 * kept.len() as f64 && kept.len() > pick.2 {
                    pick = (ms, mm, kept.len(), right);
                }
            }
        }
        let pct = |a: usize, b: usize| a as f64 / b.max(1) as f64;
        progress(&format!(
            "held out (folds by session): weapon icon alone {:.1} %, special icon {:.1} %, both {:.1} %; read when score >= {} and margin >= {}: {:.1} % of rows, {:.2} % of those right",
            100.0 * pct(ok_w, n), 100.0 * pct(ok_s, n_s), 100.0 * pct(ok_j, n), pick.0, pick.1, 100.0 * pct(pick.2, n), 100.0 * pct(pick.3, pick.2)
        ));
        Ok(SbIcons {
            version: 1,
            weapons: means(samples.iter().map(|s| (s.weapon.as_str(), &s.wf))),
            specials: means(samples.iter().filter_map(|s| Some((s.special.as_deref()?, s.sf.as_ref()?)))),
            special_weight: lam,
            min_score: pick.0,
            min_margin: pick.1,
            report: json!({
                "crops": samples.len(), "sessions": sessions.len(),
                "held_out": {"weapon": pct(ok_w, n), "special": pct(ok_s, n_s), "joint": pct(ok_j, n), "read_share": pct(pick.2, n), "read_right": pct(pick.3, pick.2)},
            }),
        })
    }
}
