//! Positions of a recording's battles, after the battles have been read (the browser's side of
//! `s3::position_pass`, whose rules the native pass follows too): which frames of a battle are
//! localised, what is done with each before the networks see it, and the fixes put into the
//! analysis file.
//!
//! The position worker decodes the battle (`pos_worker.js`), asks `BattlePositions` about every
//! frame, runs the networks on the ones it wants (`StageLocalizer`) and hands the fixes back.

use wasm_bindgen::prelude::*;

use s3::battle::Battle;
use s3::frame::Frame;
use s3::levels::Levels;
use s3::position::mapscreen::MapScreen;
use s3::position::types::Fix;
use s3::position_pass::{grid_step, Fixes, Splats, DEATH_FPS};

/// One battle's position pass.
#[wasm_bindgen]
pub struct BattlePositions {
    index: usize,
    stage: String,
    t0: f64,
    t1: f64,
    splats: Splats,
    /// frames a second the grid lets through; every `step`-th of them is on the regular grid
    grid_fps: f64,
    step: i64,
    last_slot: i64,
    was_dead: bool,
    resets: u32,
    maps: Option<MapScreen>,
    levels: Levels,
    fixes: Fixes,
}

#[wasm_bindgen]
impl BattlePositions {
    /// `battle_json`: the battle as the analysis file has it (its HUD readings are not needed);
    /// `fps`: fixes a second while the player is alive; `white`: the recording's white level (0:
    /// not measured). Needs `stage/stages.json` handed over, and the map screen's marks
    /// (`position/templates/map_close.png`, `map_start_button.png`) to leave map screens out.
    #[wasm_bindgen(constructor)]
    pub fn new(battle_json: &str, fps: f64, white: f32) -> Result<BattlePositions, JsError> {
        let b: Battle = serde_json::from_str(battle_json).map_err(|e| JsError::new(&format!("battle: {e}")))?;
        let (Some(stage), Some(ts), Some(te)) = (b.stage.clone(), b.t_start, b.t_end) else { return Err(JsError::new("the battle has no stage or no times")) };
        let fps = fps.clamp(0.2, DEATH_FPS);
        let step = grid_step(fps);
        Ok(BattlePositions {
            index: b.index,
            fixes: Fixes::new(&b, &stage, ts + 1.0),
            stage,
            t0: ts + 1.0,
            t1: te,
            splats: Splats::of(&b),
            grid_fps: fps * step as f64,
            step,
            last_slot: i64::MIN,
            was_dead: false,
            resets: 0,
            maps: MapScreen::load().ok(),
            levels: Levels::new((white > 0.0).then_some(white)),
        })
    }

    pub fn stage(&self) -> String {
        self.stage.clone()
    }

    /// The stretch of the recording to decode (seconds).
    pub fn start(&self) -> f64 {
        self.t0
    }

    pub fn end(&self) -> f64 {
        self.t1
    }

    /// Whether the frame at `t` seconds is to be localised (frames come in order of time): the
    /// first frame of every slot of the regular grid while the player is alive, and of every
    /// quarter second in the seconds before a splat.
    pub fn wants(&mut self, t: f64) -> bool {
        if t < self.t0 || t > self.t1 {
            return false;
        }
        let slot = (t * self.grid_fps + 1e-6).floor() as i64;
        if slot == self.last_slot {
            return false;
        }
        self.last_slot = slot;
        if self.splats.dead_at(t) {
            self.was_dead = true;
            return false;
        }
        let before_death = self.splats.before_splat(t);
        if slot.rem_euclid(self.step) != 0 && !before_death {
            return false;
        }
        if self.was_dead {
            // respawned: the last fix says nothing about where the player is now
            self.resets = self.resets.wrapping_add(1);
            self.was_dead = false;
        }
        true
    }

    /// A wanted frame's pixels (RGBA, 1280x720), before the networks see them: a dimmed
    /// recording is brought back to normal brightness in place. False when the frame shows the
    /// map (the player stands still and the frame is no view of the stage): it is not localised.
    pub fn check(&mut self, t: f64, rgba: &mut [u8]) -> bool {
        let (w, h) = (1280usize, 720usize);
        if rgba.len() < w * h * 4 {
            return false;
        }
        let mut frame = Frame::from_rgba(w, h, rgba, Vec::new());
        self.levels.process(t, &mut frame);
        if self.levels.gain() != 1.0 {
            for (p, q) in rgba[..w * h * 4].chunks_exact_mut(4).zip(frame.data.chunks_exact(3)) {
                p[0] = q[2];
                p[1] = q[1];
                p[2] = q[0];
            }
        }
        !self.maps.as_ref().map_or(false, |m| m.shown(&frame))
    }

    /// How often the track was started afresh so far (the localiser's `resets`).
    pub fn resets(&self) -> u32 {
        self.resets
    }

    /// The fixes the localiser released for a frame (`StageLocalizer::solve`: `[[t, fix], ...]`).
    pub fn add(&mut self, fixes_json: &str) {
        let Ok(v) = serde_json::from_str::<Vec<(f64, Fix)>>(fixes_json) else { return };
        for (t, f) in v {
            self.fixes.add(t, &f);
        }
    }

    /// Fixes so far.
    pub fn count(&self) -> usize {
        self.fixes.out.len()
    }

    /// The battle's positions: `{"index", "positions": [...], "own_spawn"}` for `attach_positions`.
    pub fn finish(&self) -> String {
        serde_json::json!({ "index": self.index, "positions": self.fixes.out, "own_spawn": self.fixes.own }).to_string()
    }
}
