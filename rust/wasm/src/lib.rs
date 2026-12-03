//! The s3 analyzer in the browser: the same analysis core as the native `s3 live` (HUD readers,
//! battle pipeline, dashboard state), compiled to WebAssembly. Text is read with the glyph
//! templates (`glyphs/fonts.json`); there is no OCR model in the browser.
//!
//! The page (`web/app/`) fetches the data files and hands them over with `set_data_file`, then
//! feeds captured frames to an `Analyzer` in a Web Worker and shows `state_json()`.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use wasm_bindgen::prelude::*;

pub mod file;
pub mod insights;
pub mod media;
pub mod positions;

use s3::battle::{BattleFile, BattleFileRef};
use s3::detectors::Detectors;
use s3::frame::Frame;
use s3::glyphs::{GlyphFonts, GlyphReader};
use s3::icons::WeaponIconMatcher;
use s3::levels::Levels;
use s3::pipeline::{MultiObserver, Observer, Pipeline};
use s3::position::feat;
use s3::position::locate::{LocalizerCore, Track};
use s3::position::model::StageModel;
use s3::position::types::{Fix, PositionSource};
use s3::text::TextReader;
use s3::web;

/// Frames the pipeline offers for localisation, picked up by the page (which runs the feature
/// network and the matcher on the GPU in its position worker), and the fixes it sends back.
#[derive(Default)]
struct Positions {
    stages: Vec<String>,
    pending: RefCell<Option<(f64, String)>>,
    busy: Cell<bool>,
    resets: Cell<u32>,
    fixes: RefCell<Vec<(f64, String, Option<Fix>)>>,
}

impl PositionSource for Positions {
    fn stages(&self) -> Vec<String> {
        self.stages.clone()
    }

    fn submit(&self, t: f64, stage: &str, _frame: &Frame) -> bool {
        if self.busy.get() || self.pending.borrow().is_some() {
            return false;
        }
        *self.pending.borrow_mut() = Some((t, stage.to_string()));
        true
    }

    fn reset(&self) {
        self.resets.set(self.resets.get().wrapping_add(1));
    }

    fn poll(&self) -> Vec<(f64, String, Option<Fix>)> {
        std::mem::take(&mut *self.fixes.borrow_mut())
    }
}

#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
}

/// Version of the analysis core.
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Hand over a data file (`path`: its path under the project's data folder, e.g.
/// `glyphs/fonts.json`, `assets/weapon_flat/Path_Wst_0.png`).
#[wasm_bindgen]
pub fn set_data_file(path: &str, bytes: &[u8]) {
    s3::config::set_data_file(path, bytes.to_vec());
}

/// The data files an analyzer reads once, as it is made (into the glyph fonts, the gear and
/// scoreboard icon readers, the overtime label): what was handed over for them is let go. The
/// fonts file alone is 17 MB of text, which stayed in the worker's memory beside the fonts for as
/// long as it lived. Another analyzer in the same worker needs them handed over again (as every
/// page does before it makes one).
pub(crate) fn release_read_files() {
    for f in ["glyphs/fonts.json", s3::gear::GearIcons::PATH, s3::sb_icons::SbIcons::PATH, s3::overtime_label::OvertimeLabel::PATH] {
        s3::config::forget_data_file(f);
    }
}

/// Live analysis of captured frames.
#[wasm_bindgen]
pub struct Analyzer {
    pipe: Pipeline<'static>,
    positions: &'static Positions,
    levels: Levels,
    state: web::Shared,
    label: String,
    hud_interval: f64,
    camera_interval: f64,
    last_hud: f64,
    /// the next HUD reading's and the position estimate's next frame's slot (see `feed`)
    next_hud: f64,
    next_camera: f64,
    frame: Frame,
    stats: Stats,
    /// whether the input shows the game at all
    look: s3::look::Look,
}

#[derive(Default, serde::Serialize)]
struct Stats {
    frames: u64,
    hud_frames: u64,
    camera_frames: u64,
    /// mean milliseconds of one HUD analysis / one frame of the position estimate (exponential average)
    hud_ms: f64,
    camera_ms: f64,
    /// brightness correction of a dimmed capture (1 = none)
    gain: f32,
    battles: usize,
    scene: String,
}

fn now_ms() -> f64 {
    js_sys::Date::now()
}

#[wasm_bindgen]
impl Analyzer {
    /// `hud_fps`: HUD readings per second (the native live default is 2); `camera_fps`: frames per
    /// second for the position estimate (taken only with `position_stages`; native 4). Needs
    /// `glyphs/fonts.json` handed over; weapon icons
    /// (`assets/...`) and the stage index (`stage/stages.json`) are used when present.
    /// `position_stages`: stages whose 3D model the page can localise against (empty: no positions).
    /// `epoch_ms`: the wall-clock time (ms since 1970) of the capture's time 0, so battles get
    /// their date and time of day (0 or NaN: unknown).
    #[wasm_bindgen(constructor)]
    pub fn new(hud_fps: f64, camera_fps: f64, label: &str, position_stages: Vec<String>, epoch_ms: f64) -> Result<Analyzer, JsError> {
        let fonts = GlyphFonts::load_default().map_err(|e| JsError::new(&format!("字形ファイルを読めません: {e:#}")))?;
        let reader: Arc<dyn TextReader> = Arc::new(GlyphReader { fonts, fallback: None });
        // the pipeline borrows these for its whole life: one analyzer per page
        let det: &'static Detectors = Box::leak(Box::new(Detectors::new(reader, false)));
        let icons: &'static WeaponIconMatcher = Box::leak(Box::new(WeaponIconMatcher::load()));
        let state = web::new_state();
        let observers: Vec<Box<dyn Observer>> = vec![Box::new(web::WebObserver::new(state.clone()))];
        let label = format!("browser:{label}");
        let positions: &'static Positions = Box::leak(Box::new(Positions { stages: position_stages, ..Default::default() }));
        let source: Option<&'static dyn PositionSource> = if positions.stages.is_empty() { None } else { Some(positions) };
        let clock = (epoch_ms.is_finite() && epoch_ms > 0.0).then_some(epoch_ms / 1000.0);
        // (the icons are read with every HUD reading, `feed`; the camera at its own rate)
        let pipe = Pipeline::new(det, icons, &label, clock).with_rates(1000.0, 0.0).with_observer(Box::new(MultiObserver(observers))).with_position(source);
        release_read_files();
        Ok(Analyzer {
            pipe,
            positions,
            levels: Levels::new(None),
            state,
            label,
            hud_interval: 1.0 / hud_fps.clamp(0.5, 60.0),
            camera_interval: 1.0 / camera_fps.clamp(0.5, 60.0),
            last_hud: f64::NEG_INFINITY,
            next_hud: f64::NEG_INFINITY,
            next_camera: f64::NEG_INFINITY,
            frame: Frame::zeros(0, 0),
            stats: Stats { gain: 1.0, ..Default::default() },
            look: Default::default(),
        })
    }

    /// Change the analysis rates while running.
    pub fn set_rates(&mut self, hud_fps: f64, camera_fps: f64) {
        self.hud_interval = 1.0 / hud_fps.clamp(0.5, 60.0);
        self.camera_interval = 1.0 / camera_fps.clamp(0.5, 60.0);
    }

    /// One captured frame: RGBA pixels (`width` x `height`, any size; 1280x720 is the fastest) at
    /// capture time `t` seconds. The frame is analysed when a HUD reading is due (or, with stage
    /// models, a frame for the position estimate). Returns 0 (skipped), 1 (position), 2 (HUD) or 3
    /// (both).
    pub fn feed(&mut self, t: f64, rgba: &[u8], width: usize, height: usize) -> u8 {
        self.stats.frames += 1;
        // (a time that is not a number is due for nothing below; an endless one would be due and
        // leave no slot after it)
        if !t.is_finite() {
            return 0;
        }
        // Readings at a steady rate: each at the next slot of the rate's grid, taken by the first
        // frame at or after it (frames come 20 a second: the HUD on every other one, 10 a second, as
        // the recording reader reads it; from a 30 fps card 15 a second: still 10 HUD readings). A
        // slot that went by unseen (the page was busy) is not made up for, and a late frame does not
        // push the slots after it. (Reading when the interval had passed since the last reading read
        // every other frame of 15 a second: 6.5 HUD readings a second.)
        let hud_due = t >= self.next_hud - SLOT_EARLY;
        let camera_due = !self.positions.stages.is_empty() && t >= self.next_camera - SLOT_EARLY;
        if !hud_due && !camera_due {
            return 0;
        }
        if rgba.len() < width * height * 4 {
            return 0;
        }
        // RGBA -> BGR (the analysis' pixel order), in the last frame's buffer
        self.frame = Frame::from_rgba(width, height, rgba, std::mem::take(&mut self.frame.data));
        if self.levels.process(t, &mut self.frame) {
            self.stats.gain = self.levels.gain();
        }
        let mut done = 0;
        if camera_due {
            let a = now_ms();
            self.pipe.feed_camera(t, &self.frame);
            self.next_camera = next_slot(self.next_camera, t, self.camera_interval);
            self.stats.camera_frames += 1;
            self.stats.camera_ms = avg(self.stats.camera_ms, now_ms() - a, self.stats.camera_frames);
            done |= 1;
        }
        if hud_due {
            let a = now_ms();
            // (the icons first, as the recording reader does: the HUD reading takes their state)
            self.pipe.feed_icons(t, &self.frame);
            let scene = self.pipe.feed(t, &self.frame);
            self.last_hud = t;
            self.next_hud = next_slot(self.next_hud, t, self.hud_interval);
            self.stats.hud_frames += 1;
            self.stats.hud_ms = avg(self.stats.hud_ms, now_ms() - a, self.stats.hud_frames);
            self.stats.scene = format!("{scene:?}");
            // (whether the input shows the game at all: the pages say so when it does not)
            let l = self.look.feed(t, &self.frame, scene != s3::detectors::Scene::Other);
            web::set_look(&self.state, l);
            self.stats.battles = self.pipe.battles.len();
            done |= 2;
        }
        done
    }

    /// A frame the pipeline wants localised (the one just fed): `{"t":..,"stage":..,"resets":n}`
    /// JSON, or "" (nothing wanted). Taking it marks the localiser busy until `position_result`.
    pub fn position_job(&self) -> String {
        match self.positions.pending.borrow_mut().take() {
            Some((t, stage)) => {
                self.positions.busy.set(true);
                serde_json::json!({ "t": t, "stage": stage, "resets": self.positions.resets.get() }).to_string()
            }
            None => String::new(),
        }
    }

    /// The localiser's answer for the job at `t`: fixes as JSON `[[t, fix], ...]` (the track may
    /// release two, or none); the localiser is free again.
    pub fn position_result(&self, stage: &str, fixes_json: &str) {
        self.positions.busy.set(false);
        if let Ok(v) = serde_json::from_str::<Vec<(f64, Fix)>>(fixes_json) {
            let mut q = self.positions.fixes.borrow_mut();
            for (t, f) in v {
                q.push((t, stage.to_string(), Some(f)));
            }
        }
    }

    /// The capture status shown in the dashboard header.
    pub fn set_input(&mut self, ok: bool, msg: &str) {
        // (another input: what its picture looks like is seen anew)
        if ok {
            self.look = Default::default();
        }
        web::set_input(&self.state, ok, msg);
    }

    /// The dashboard state: the same JSON as the native dashboard's `/state` (names and advice in
    /// the display language, `set_lang`).
    pub fn state_json(&self) -> String {
        self.state.lock().map(|s| s.shown_json()).unwrap_or_else(|_| "{}".into())
    }

    /// The language of the texts for the player: "en" (English) or anything else (Japanese).
    pub fn set_lang(&self, lang: &str) {
        s3::lang::set_lang(lang);
    }

    /// A message catalog for a language that is not built in (JSON `{id: template}`, the page's
    /// locales/<lang>.json), or texts replacing a built-in one's.
    pub fn add_catalog(&self, lang: &str, json: &str) {
        s3::lang::add_catalog(lang, json);
    }

    /// Sequence number of the dashboard state (changes whenever the state does).
    pub fn state_seq(&self) -> f64 {
        self.state.lock().map(|s| s.seq as f64).unwrap_or(0.0)
    }

    /// A finished battle's review data (the native dashboard's `/battle/<index>`), or "".
    pub fn battle_detail_json(&self, index: usize) -> String {
        web::battle_detail_json(index).unwrap_or_default()
    }

    /// Battles finished so far.
    pub fn battle_count(&self) -> usize {
        self.pipe.battles.len()
    }

    /// All battles so far as an analysis file (the JSON `s3 analyze` writes); `readings`: keep the
    /// per-frame HUD readings (large).
    pub fn battles_json(&self, readings: bool) -> String {
        String::from_utf8(self.session_bytes(readings)).unwrap_or_default()
    }

    /// The session so far as an analysis file (UTF-8 JSON, the file `s3 analyze` writes), with the
    /// HUD readings when `readings` (what the page keeps in the browser: the review of a session
    /// is made from them).
    pub fn battles_file(&self, readings: bool) -> Vec<u8> {
        self.session_bytes(readings)
    }

    /// A number that moves whenever the session's finished battles changed (a battle closed, or
    /// its scoreboard, its gear panel or its X power came in after it): the file `battles_file`
    /// gives is worth keeping again when it moved, and is the one already kept when it did not.
    pub fn session_rev(&self) -> f64 {
        self.pipe.battles_rev() as f64
    }

    /// A few numbers of the session so far, as `analysis_summary` gives them for its file:
    /// `{"battles", "wins", "losses", "created", "version", "source", "readings", "positions"}`.
    pub fn session_summary(&self) -> String {
        let f = BattleFileRef::new(&self.label, &self.pipe.battles);
        file::summary_of(f.battles, &f.created, f.version, f.source).to_string()
    }

    /// Take up the session of an analysis file kept by an earlier page (`battles_file(true)`): its
    /// battles become this session's history and new battles are numbered after them. Before any
    /// frame is fed. Returns the number of battles taken up.
    pub fn restore(&mut self, file: &[u8]) -> Result<usize, JsError> {
        let f: BattleFile = serde_json::from_slice(file).map_err(|e| JsError::new(&format!("analysis file: {e}")))?;
        self.pipe.restore(f.battles);
        self.stats.battles = self.pipe.battles.len();
        Ok(self.pipe.battles.len())
    }

    /// The open battle's state for the browser's storage while it goes on (JSON; "" when no
    /// battle is open): the battle without its readings and the state of the readers that follow it.
    pub fn live_state_json(&self) -> String {
        self.pipe.live_state().and_then(|s| serde_json::to_string(&s).ok()).unwrap_or_default()
    }

    /// The open battle's readings from the `from`-th on (a JSON array).
    pub fn live_readings_json(&self, from: usize) -> String {
        serde_json::to_string(self.pipe.live_readings(from)).unwrap_or_else(|_| "[]".into())
    }

    /// The open battle's number and how many readings it has (0, 0: none open).
    pub fn live_index(&self) -> usize {
        self.pipe.current().filter(|b| !b.finalized).map_or(0, |b| b.index)
    }
    pub fn live_reading_count(&self) -> usize {
        self.pipe.live_readings(0).len()
    }

    /// Take up the open battle an earlier page kept (`live_state_json` and all its readings, a JSON
    /// array): after `restore`, before any frame. True when the battle goes on here.
    pub fn resume_live(&mut self, state: &str, readings: &str) -> Result<bool, JsError> {
        let st: s3::pipeline::LiveState = serde_json::from_str(state).map_err(|e| JsError::new(&format!("open battle: {e}")))?;
        let rs: Vec<s3::detectors::HudReading> = serde_json::from_str(readings).map_err(|e| JsError::new(&format!("open battle's readings: {e}")))?;
        let last = rs.last().map(|r| r.t);
        let ok = self.pipe.resume_live(st, rs);
        if ok {
            if let Some(t) = last {
                self.last_hud = t;
            }
        }
        Ok(ok)
    }

    /// The player's 「試合終了」: the open battle is closed now, as an automatic end closes it
    /// (`Pipeline::end_by_hand`). False when no battle was open.
    pub fn end_battle(&mut self) -> bool {
        let ended = self.pipe.end_by_hand(self.last_hud.max(0.0));
        self.stats.battles = self.pipe.battles.len();
        ended
    }

    /// The capture ended: close the battle in progress.
    pub fn finish(&mut self) {
        self.pipe.finish(self.last_hud.max(0.0));
    }

    /// Frame counts and mean timings (ms) of the analysis.
    pub fn stats_json(&self) -> String {
        serde_json::to_string(&self.stats).unwrap_or_default()
    }
}

impl Analyzer {
    /// The session so far as an analysis file's JSON. With the HUD readings the battles are
    /// written where they are (a session's readings are a megabyte a battle: no copy of them is
    /// made first); without them from copies that never held them.
    fn session_bytes(&self, readings: bool) -> Vec<u8> {
        if readings {
            return serde_json::to_vec(&BattleFileRef::new(&self.label, &self.pipe.battles)).unwrap_or_default();
        }
        let slim: Vec<s3::battle::Battle> = self.pipe.battles.iter().map(s3::battle::Battle::without_readings).collect();
        serde_json::to_vec(&BattleFileRef::new(&self.label, &slim)).unwrap_or_default()
    }
}

/// How early a frame may come for its slot (its time stamp jitters by a few ms).
const SLOT_EARLY: f64 = 0.004;

/// The slot after a reading at `t` taken for `slot`: one interval on, or one interval after `t`
/// when the frames fell behind by a whole interval (the first reading, a busy page).
fn next_slot(slot: f64, t: f64, interval: f64) -> f64 {
    if !slot.is_finite() || t - slot >= interval {
        t + interval
    } else {
        slot + interval
    }
}

/// Running mean over the first frames, then an exponential average (recent speed).
fn avg(prev: f64, x: f64, n: u64) -> f64 {
    if n <= 1 {
        x
    } else {
        let k = (1.0 / n as f64).max(0.02);
        prev + (x - prev) * k
    }
}

/// Localisation against one stage's 3D model (its files handed over first:
/// `position/models/<stage>/{model.json, centroids.f32, points.bin, frames.bin}`, and the stage
/// drawing for the outline). The page runs ALIKED and LightGlue; this picks the model images to
/// match, solves the camera pose and places the player on the drawing.
#[wasm_bindgen]
pub struct StageLocalizer {
    core: LocalizerCore,
    track: Track,
    feats: feat::Features,
    cand: Vec<usize>,
    /// matches of the frame against each candidate (frame keypoint, image keypoint, probability)
    pending_matches: Vec<Vec<(usize, usize, f32)>>,
    resets: u32,
}

#[wasm_bindgen]
impl StageLocalizer {
    #[wasm_bindgen(constructor)]
    pub fn new(stage: &str) -> Result<StageLocalizer, JsError> {
        let model = StageModel::load(stage).map_err(|e| JsError::new(&format!("{e:#}")))?;
        Ok(StageLocalizer { core: LocalizerCore::new(model), track: Track::default(), feats: feat::Features::default(), cand: Vec::new(), pending_matches: Vec::new(), resets: 0 })
    }

    /// The feature network's output for a 1280x720 RGBA frame (`kp` x,y pairs, `scores`, 128-float
    /// descriptors): keeps the usable keypoints and picks the model images to match. `resets`: the
    /// pipeline's reset count (a respawn or jump forgets the track). Returns the number of
    /// candidate images (0: too few features).
    pub fn prepare(&mut self, rgba: &[u8], kp: &[f32], scores: &[f32], desc: &[f32], resets: u32) -> usize {
        if resets != self.resets {
            self.resets = resets;
            self.core.reset_tracking();
            self.track.reset();
        }
        let n = 1280 * 720;
        if rgba.len() < n * 4 {
            self.feats = feat::Features::default();
            self.cand.clear();
            self.pending_matches.clear();
            return 0;
        }
        let frame = Frame::from_rgba(1280, 720, rgba, Vec::new());
        self.feats = feat::select(&frame, kp, scores, desc);
        self.cand = self.core.candidates(&self.feats).unwrap_or_default();
        self.pending_matches = vec![Vec::new(); self.cand.len()];
        self.cand.len()
    }

    /// The kept keypoints (x,y pairs) and descriptors of the frame: LightGlue's first input.
    pub fn frame_kp(&self) -> Vec<f32> {
        self.feats.kp.iter().flat_map(|p| [p[0], p[1]]).collect()
    }

    pub fn frame_desc(&self) -> Vec<f32> {
        self.feats.desc.clone()
    }

    /// Candidate image `c`'s keypoints (that have 3D points) and their descriptors: LightGlue's
    /// second input.
    pub fn cand_kp(&self, c: usize) -> Vec<f32> {
        self.cand.get(c).map(|&i| self.core.model.frames[i].kp.iter().flat_map(|p| [p[0], p[1]]).collect()).unwrap_or_default()
    }

    pub fn cand_desc(&self, c: usize) -> Vec<f32> {
        self.cand.get(c).map(|&i| self.core.model.frame_desc(&self.core.model.frames[i])).unwrap_or_default()
    }

    /// LightGlue's log-assignment for candidate `c` (`n` x `cols` row-major) into matches; call
    /// once per candidate, in order, then `solve`.
    pub fn add_matches(&mut self, c: usize, log_assignment: &[f32], n: usize, m: usize, cols: usize) {
        let ms = feat::mutual_matches(log_assignment, n, m, cols);
        while self.pending_matches.len() <= c {
            self.pending_matches.push(Vec::new());
        }
        self.pending_matches[c] = ms;
    }

    /// The camera pose from all candidates' matches, through the track (an isolated far jump waits
    /// for confirmation): the accepted fixes as JSON `[[t, fix], ...]` for
    /// `Analyzer::position_result`.
    pub fn solve(&mut self, t: f64) -> String {
        let matches = std::mem::take(&mut self.pending_matches);
        let fix = if self.cand.is_empty() { None } else { self.core.solve(&self.feats, &self.cand, &matches) };
        let out: Vec<(f64, Fix)> = match fix {
            Some(f) => self.track.accept(t, f),
            None => Vec::new(),
        };
        serde_json::to_string(&out).unwrap_or_else(|_| "[]".into())
    }

    /// Model images of the stage (for a progress note).
    pub fn model_images(&self) -> usize {
        self.core.model.frames.len()
    }
}
