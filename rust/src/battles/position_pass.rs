//! The position pass over an analysed battle: which of its frames are localised against the stage
//! model, and how the fixes are kept. One set of rules for the native pass (`annotate`: `s3 analyze
//! --position-fps`, `s3 positions`) and the browser's (the wasm `BattlePositions`, driven by
//! `pos_worker.js`). The networks and the model are `crate::position`'s.

use crate::battle::Battle;
use crate::position::types::{Fix, PosSample};

/// Frames a second localised in the seconds before a splat, where its place comes from (those
/// moments are fights and most of their frames do not match the stage model: at one frame a
/// second 55 of 92 splats of a test session (2026-04-23) got no place, four a second found one for
/// 28 more).
pub const DEATH_FPS: f64 = 4.0;

/// The first fixes of a battle are on the player's own spawn pad: those of this many seconds,
/// counted from the battle's start while it is played and from the pass's first frame (a second
/// after the start) when its positions are found afterwards.
pub const OWN_SPAWN_SECS: f64 = 10.0;

/// The spawn pad a fix at `t` on the drawing's point `at` tells (the nearest of the stage's two for
/// the rule), when it is one of the first: within `OWN_SPAWN_SECS` of `since`.
pub fn own_spawn_at(stage: &str, rule: Option<&str>, since: f64, t: f64, at: [f64; 2]) -> Option<u8> {
    if t - since < OWN_SPAWN_SECS {
        crate::position::nearest_spawn(stage, rule, at)
    } else {
        None
    }
}

/// A grid at `fps * step` frames a second, every `step`-th of them on the regular grid at `fps`:
/// the frames between are localised only before a splat (at `DEATH_FPS`).
pub fn grid_step(fps: f64) -> i64 {
    ((DEATH_FPS / fps).round() as i64).max(1)
}

/// When the player of a battle is splatted, and the splats.
#[derive(Clone, Debug, Default)]
pub struct Splats {
    /// from a little before each splat to a little after the respawn after it (10 s when none came)
    dead: Vec<(f64, f64)>,
    deaths: Vec<f64>,
}

impl Splats {
    pub fn of(b: &Battle) -> Splats {
        let resp: Vec<f64> = b.events.iter().filter(|e| e.kind == "respawn").map(|e| e.t).collect();
        let deaths: Vec<f64> = b.events.iter().filter(|e| e.kind == "death").map(|e| e.t).collect();
        let dead = deaths
            .iter()
            .map(|&d| {
                let r = resp.iter().copied().filter(|&r| r > d).fold(f64::INFINITY, f64::min);
                (d - 0.5, if r.is_finite() { r + 0.5 } else { d + 10.0 })
            })
            .collect();
        Splats { dead, deaths }
    }

    /// The player is splatted at `t` (the frame shows no view of the stage worth localising).
    pub fn dead_at(&self, t: f64) -> bool {
        self.dead.iter().any(|&(s, e)| t >= s && t <= e)
    }

    /// `t` lies in the seconds before a splat whose place is looked for (`deaths::PLACE_WINDOW`).
    pub fn before_splat(&self, t: f64) -> bool {
        self.deaths.iter().any(|&d| t >= d - crate::deaths::PLACE_WINDOW && t < d)
    }
}

/// The fixes of one battle as they come, and the player's own spawn from the first of them.
#[derive(Clone, Debug)]
pub struct Fixes {
    stage: String,
    rule: Option<String>,
    /// when the pass starts (a second after the battle's start)
    t0: f64,
    pub out: Vec<PosSample>,
    pub own: Option<u8>,
}

impl Fixes {
    pub fn new(b: &Battle, stage: &str, t0: f64) -> Fixes {
        Fixes { stage: stage.to_string(), rule: b.rule.clone(), t0, out: Vec::new(), own: b.own_spawn }
    }

    /// A fix the track released for time `t`.
    pub fn add(&mut self, t: f64, f: &Fix) {
        if self.own.is_none() {
            self.own = own_spawn_at(&self.stage, self.rule.as_deref(), self.t0, t, [f.x, f.y]);
        }
        self.out.push(PosSample::from_fix(t, f));
    }
}

/// Add positions to analysed battles: decode each battle of a stage that has a model at `fps`
/// (alive time only), localise every frame and store the fixes and the player's spawn. Battles are
/// shared among `jobs` threads (0 = 2), each with its own networks (the GPU overlaps their work).
/// Returns the number of battles annotated.
#[cfg(not(target_arch = "wasm32"))]
pub fn annotate(video: &std::path::Path, battles: &mut [Battle], fps: f64, device: &str, quiet: bool, jobs: usize) -> anyhow::Result<usize> {
    use crate::position::{load_networks, localizer, mapscreen, model, service};

    let stages = service::available_stages();
    if stages.is_empty() || !service::feature_model_path().exists() {
        return Ok(0);
    }
    let todo: Vec<usize> = (0..battles.len())
        .filter(|&i| battles[i].stage.as_ref().map_or(false, |s| stages.contains(s)) && battles[i].t_start.is_some() && battles[i].t_end.is_some())
        .collect();
    if todo.is_empty() {
        return Ok(0);
    }
    let t_all = std::time::Instant::now();
    // the same brightness correction as the analysis (dimmed recordings)
    let white = crate::levels::estimate_file(video, 16);
    let workers = (if jobs == 0 { 2 } else { jobs }).min(todo.len());
    // map screens are no gameplay views (mapscreen.rs)
    let maps = match mapscreen::MapScreen::load() {
        Ok(m) => Some(m),
        Err(e) => {
            eprintln!("position: map screen templates not loaded ({e:#}); map screens are localised too");
            None
        }
    };
    let next = std::sync::atomic::AtomicUsize::new(0);
    let snapshot: Vec<Battle> = battles.to_vec();
    let results: std::sync::Mutex<Vec<(usize, Vec<PosSample>, Option<u8>)>> = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|sc| -> anyhow::Result<()> {
        let mut handles = Vec::new();
        for _ in 0..workers {
            handles.push(sc.spawn(|| -> anyhow::Result<()> {
                let (ext, lg) = load_networks(device)?;
                let lg = std::sync::Arc::new(lg);
                let mut locs: std::collections::HashMap<String, localizer::Localizer> = std::collections::HashMap::new();
                loop {
                    let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(&i) = todo.get(k) else { break };
                    let b = &snapshot[i];
                    let stage = b.stage.clone().unwrap();
                    if !locs.contains_key(&stage) {
                        locs.insert(stage.clone(), localizer::Localizer::new(model::StageModel::load(&stage)?, lg.clone()));
                    }
                    let loc = locs.get_mut(&stage).unwrap();
                    let fixes = annotate_battle(video, b, &stage, fps, white, &ext, loc, maps.as_ref())?;
                    let mut res = results.lock().unwrap();
                    res.push((i, fixes.out.clone(), fixes.own));
                    if !quiet {
                        eprintln!("  positions #{} {stage}: {} fixes over {:.0}s", b.index, fixes.out.len(), b.t_end.unwrap() - b.t_start.unwrap());
                        // (the review page's progress bar reads this line)
                        eprintln!("positions {}/{}", res.len(), todo.len());
                    }
                }
                Ok(())
            }));
        }
        for h in handles {
            h.join().map_err(|_| anyhow::anyhow!("position worker panicked"))??;
        }
        Ok(())
    })?;
    for (i, pos, own) in results.into_inner().unwrap() {
        battles[i].positions = pos;
        if own.is_some() {
            battles[i].own_spawn = own;
        }
    }
    if !quiet {
        eprintln!("positions for {} battles in {:.0}s", todo.len(), t_all.elapsed().as_secs_f64());
    }
    Ok(todo.len())
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn annotate_battle(
    video: &std::path::Path,
    b: &Battle,
    stage: &str,
    fps: f64,
    white: Option<f32>,
    ext: &crate::position::features::Extractor,
    loc: &mut crate::position::localizer::Localizer,
    maps: Option<&crate::position::mapscreen::MapScreen>,
) -> anyhow::Result<Fixes> {
    loc.reset_tracking();
    let (t0, t1) = (b.t_start.unwrap() + 1.0, b.t_end.unwrap());
    let splats = Splats::of(b);
    // decoded at a multiple of `fps`: every `step`-th frame is on the regular grid, the frames in
    // between are localised only in the moments before a death (where its place comes from)
    let step = grid_step(fps) as usize;
    let dec = crate::ffmpeg::DecodeOptions { fps: fps * step as f64, start: t0, end: Some(t1), width: Some(crate::position::features::W), ..Default::default() };
    let src = crate::ffmpeg::VideoSource::open_with(video, &dec)?;
    let mut fixes = Fixes::new(b, stage, t0);
    let mut was_dead = false;
    let mut track = crate::position::localizer::Track::default();
    let mut levels = crate::levels::Levels::new(white);
    for (k, (t, mut frame)) in src.enumerate() {
        let dead_now = splats.dead_at(t);
        let before_death = !dead_now && splats.before_splat(t);
        if k % step != 0 && !before_death {
            was_dead |= dead_now;
            continue;
        }
        levels.process(t, &mut frame);
        if dead_now {
            was_dead = true;
            continue;
        }
        if was_dead {
            loc.reset_tracking();
            track.reset();
            was_dead = false;
        }
        // the map is open: the player stands still, the frame shows no stage view
        if maps.map_or(false, |m| m.shown(&frame)) {
            continue;
        }
        let feats = ext.extract(&frame)?;
        if let Some(f) = loc.localize(&feats)? {
            for (tt, ff) in track.accept(t, f) {
                fixes.add(tt, &ff);
            }
        }
    }
    Ok(fixes)
}

#[cfg(test)]
mod tests {
    use super::*;

    // the player's pad comes from a fix of the first seconds only, by the one rule the live page
    // and the pass after a battle share
    #[test]
    fn the_own_spawn_is_told_by_a_fix_of_the_first_seconds() {
        assert_eq!(own_spawn_at("no such stage", None, 100.0, 101.0, [0.0, 0.0]), None);
        // (with the stage drawings at hand: fixes on the pads of a stage)
        let maps = crate::stagemap::StageMaps::load();
        let Some(m) = maps.stages.iter().find(|m| m.spawns.len() == 2 && m.spawns[0] != m.spawns[1]) else { return };
        let pad = m.spawns[1];
        // (the rule as the live page had it)
        let plain = |t: f64| if t - 100.0 < 10.0 { crate::position::nearest_spawn(&m.key, None, pad) } else { None };
        for t in [100.0, 104.0, 109.9, 110.0, 150.0] {
            assert_eq!(own_spawn_at(&m.key, None, 100.0, t, pad), plain(t), "t={t}");
        }
        assert_eq!(own_spawn_at(&m.key, None, 100.0, 109.9, pad), Some(1));
        assert_eq!(own_spawn_at(&m.key, None, 100.0, 110.0, pad), None);
        // the pass's record takes the pad from its first fix in time, once
        let b = Battle { stage: Some(m.key.clone()), ..Default::default() };
        let mut fixes = Fixes::new(&b, &m.key, 101.0);
        let fix = |at: [f64; 2]| Fix { x: at[0], y: at[1], heading: 0.0, inliers: 50, matches: 80, height: 0.0 };
        fixes.add(120.0, &fix(m.spawns[1]));
        assert_eq!(fixes.own, None);
        fixes.add(105.0, &fix(m.spawns[0]));
        assert_eq!(fixes.own, Some(0));
        fixes.add(106.0, &fix(m.spawns[1]));
        assert_eq!((fixes.own, fixes.out.len()), (Some(0), 3));
    }
}
