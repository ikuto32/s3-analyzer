//! A recording analysed in full (the review page): the recording is split into time ranges, each
//! read by its own Web Worker with its own instance of this module (`RangeAnalyzer`), the workers'
//! battles are merged into one session (`merge_ranges`) and the review data is built from it
//! (`build_review`). The same range rules as the native `s3 analyze` (`s3::ranges`).
//!
//! Analysis files cross the boundary as UTF-8 JSON bytes (a session with its HUD readings is tens
//! of megabytes: no JavaScript strings of that size).

use std::sync::Arc;

use wasm_bindgen::prelude::*;

use s3::battle::{Battle, BattleFile};
use s3::detectors::Detectors;
use s3::frame::Frame;
use s3::glyphs::{GlyphFonts, GlyphReader};
use s3::icons::WeaponIconMatcher;
use s3::levels::Levels;
use s3::pipeline::Pipeline;
use s3::ranges::{self, FrameGrid, Range};
use s3::text::TextReader;

/// The ranges `jobs` workers read of `start..end` seconds of video, as JSON
/// `[{"start", "end", "hard_end", "first"}, ...]` (fewer than `jobs` for a short recording). A
/// worker may run `tail` seconds past its range to see the end of a battle.
#[wasm_bindgen]
pub fn plan_ranges(start: f64, end: f64, jobs: usize, tail: f64) -> String {
    serde_json::to_string(&ranges::plan(start, end, jobs, tail)).unwrap_or_else(|_| "[]".into())
}

#[derive(Default, serde::Serialize)]
struct RangeStats {
    /// frames taken (icons) and HUD readings among them
    frames: u64,
    hud_frames: u64,
    /// milliseconds spent in the analysis
    busy_ms: f64,
    battles: usize,
    scene: String,
    /// brightness correction (1 = none)
    gain: f32,
}

/// One worker's analysis of its range of a recording.
#[wasm_bindgen]
pub struct RangeAnalyzer {
    pipe: Pipeline<'static>,
    levels: Levels,
    grid: FrameGrid,
    range: Range,
    last_t: f64,
    done: bool,
    frame: Frame,
    stats: RangeStats,
}

#[wasm_bindgen]
impl RangeAnalyzer {
    /// `range_json`: one element of `plan_ranges`. `hud_fps` HUD readings a second with `between`
    /// more frames between two of them for the icon reader (the native analysis reads
    /// the HUD twice a second with 4 between). `white`: the recording's white level (0: not
    /// measured), so every worker corrects a dimmed recording alike. `epoch_ms`: the wall-clock
    /// time (ms since 1970) of the recording's first frame when it is known (a recording named
    /// after its start, as OBS does), so battles get their date and time of day (0: unknown).
    /// Needs `glyphs/fonts.json` and the other data files handed over (`set_data_file`).
    #[wasm_bindgen(constructor)]
    pub fn new(label: &str, range_json: &str, hud_fps: f64, between: usize, white: f32, epoch_ms: f64) -> Result<RangeAnalyzer, JsError> {
        let range: Range = serde_json::from_str(range_json).map_err(|e| JsError::new(&format!("range: {e}")))?;
        let fonts = GlyphFonts::load_default().map_err(|e| JsError::new(&format!("glyphs/fonts.json: {e:#}")))?;
        let reader: Arc<dyn TextReader> = Arc::new(GlyphReader { fonts, fallback: None });
        // the pipeline borrows these for its whole life: one analyzer per worker
        let det: &'static Detectors = Box::leak(Box::new(Detectors::new(reader, false)));
        let icons: &'static WeaponIconMatcher = Box::leak(Box::new(WeaponIconMatcher::load()));
        let grid = FrameGrid::new(hud_fps, between);
        // (the icons are read on every frame of the grid)
        let clock = (epoch_ms.is_finite() && epoch_ms > 0.0).then_some(epoch_ms / 1000.0);
        let pipe = Pipeline::new(det, icons, label, clock).with_rates(1000.0, 0.0);
        crate::release_read_files();
        Ok(RangeAnalyzer {
            pipe,
            levels: Levels::new((white > 0.0).then_some(white)),
            grid,
            range,
            last_t: range.start,
            done: false,
            frame: Frame::zeros(0, 0),
            stats: RangeStats { gain: 1.0, ..Default::default() },
        })
    }

    /// Whether the frame at `t` seconds is one to hand over (`feed`); the others need not be read
    /// back from the decoder. Frames are asked about in order of time.
    pub fn wants(&self, t: f64) -> bool {
        !self.done && self.grid.wants(t)
    }

    /// One frame of the recording (RGBA, `width` x `height`; 1280x720 is what the readers were
    /// made on). Returns true once the worker has seen all it needs.
    pub fn feed(&mut self, t: f64, rgba: &[u8], width: usize, height: usize) -> bool {
        if self.done {
            return true;
        }
        let Some(hud) = self.grid.take(t) else { return false };
        let n = width * height;
        if rgba.len() < n * 4 || n == 0 {
            return false;
        }
        let a = js_sys::Date::now();
        self.frame = Frame::from_rgba(width, height, rgba, std::mem::take(&mut self.frame.data));
        if self.levels.process(t, &mut self.frame) {
            self.stats.gain = self.levels.gain();
        }
        self.pipe.feed_frame(t, &self.frame);
        self.stats.frames += 1;
        if hud {
            let scene = self.pipe.feed(t, &self.frame);
            self.last_t = t;
            self.stats.hud_frames += 1;
            self.stats.scene = format!("{scene:?}");
            self.stats.battles = self.pipe.battles.len();
            self.done = ranges::finished(&self.pipe, &self.range, t);
        }
        self.stats.busy_ms += js_sys::Date::now() - a;
        self.done
    }

    /// Seconds of the range read so far (for the progress bar; at most the range's length).
    pub fn progress(&self) -> f64 {
        (self.last_t - self.range.start).clamp(0.0, self.range.end - self.range.start)
    }

    /// The recording (or the worker's share of it) ended: the battles that started in the range,
    /// with their HUD readings, as JSON `[battle, ...]`.
    pub fn finish(&mut self) -> Vec<u8> {
        self.done = true;
        self.pipe.finish(self.last_t);
        let battles = ranges::keep(std::mem::take(&mut self.pipe.battles), &self.range);
        serde_json::to_vec(&battles).unwrap_or_else(|_| b"[]".to_vec())
    }

    /// Frame counts and the time spent, as JSON.
    pub fn stats_json(&self) -> String {
        serde_json::to_string(&self.stats).unwrap_or_default()
    }
}

/// The workers' battles (`RangeAnalyzer::finish` of each, as an array of byte arrays) as one
/// session: an analysis file (the JSON `s3 analyze --readings` writes) named after `source`.
#[wasm_bindgen]
pub fn merge_ranges(source: &str, parts: js_sys::Array) -> Result<Vec<u8>, JsError> {
    serde_json::to_vec(&merged_file(source, parts)?).map_err(|e| JsError::new(&e.to_string()))
}

/// The workers' battles (each part a JSON array of battles) merged into one session's analysis
/// file named after `source`.
fn merged_file(source: &str, parts: js_sys::Array) -> Result<BattleFile, JsError> {
    let mut all: Vec<Battle> = Vec::new();
    for p in parts.iter() {
        let bytes = js_sys::Uint8Array::new(&p).to_vec();
        let mut bs: Vec<Battle> = serde_json::from_slice(&bytes).map_err(|e| JsError::new(&format!("battles: {e}")))?;
        all.append(&mut bs);
    }
    let mut merged = ranges::merge(all);
    for b in &mut merged {
        b.source = source.to_string();
    }
    Ok(BattleFile::new(source, merged))
}

/// A few numbers of an analysis file for the list of recordings:
/// `{"battles", "wins", "losses", "created", "version", "source", "readings", "positions"}`.
#[wasm_bindgen]
pub fn analysis_summary(file: &[u8]) -> Result<String, JsError> {
    let f: BattleFile = serde_json::from_slice(file).map_err(|e| JsError::new(&format!("analysis file: {e}")))?;
    Ok(summary(&f).to_string())
}

/// The review of an analysed recording (`s3::session_review`: every battle's flow, deaths, gear,
/// the evaluation once a second, the scoreboard review, the position track) as JSON, in the
/// display language `lang`. Uses `stage/stages.json`, `models/eval/live.json` and
/// `models/eval/players.json` when handed over.
#[wasm_bindgen]
pub fn build_review(file: &[u8], lang: &str) -> Result<String, JsError> {
    let f: BattleFile = serde_json::from_slice(file).map_err(|e| JsError::new(&format!("analysis file: {e}")))?;
    review(&f, lang)
}

/// An analysed recording (or a live session) held by the page's job worker: the analysis file
/// parsed once, so what is asked of it again and again (its review in a language, a battle for
/// the position pass, positions put in as they come) does not read tens of megabytes each time.
#[wasm_bindgen]
pub struct Recording {
    file: BattleFile,
}

#[wasm_bindgen]
impl Recording {
    /// The workers' battles (`RangeAnalyzer::finish` of each) as one session named after `source`.
    pub fn merge(source: &str, parts: js_sys::Array) -> Result<Recording, JsError> {
        Ok(Recording { file: merged_file(source, parts)? })
    }

    /// An analysis file (UTF-8 JSON: what `to_bytes` or `s3 analyze` wrote).
    pub fn load(bytes: &[u8]) -> Result<Recording, JsError> {
        let mut file: BattleFile = serde_json::from_slice(bytes).map_err(|e| JsError::new(&format!("analysis file: {e}")))?;
        // (an analysis made before the X powers were settled rule by rule)
        s3::battle::settle_x_power(&mut file.battles);
        Ok(Recording { file })
    }

    /// A few numbers for the list of recordings: `{"battles", "wins", "losses", "created",
    /// "version", "source", "readings", "positions"}`.
    pub fn summary_json(&self) -> String {
        summary(&self.file).to_string()
    }

    /// The review of the recording in the display language `lang` (`s3::session_review`).
    pub fn review_json(&self, lang: &str) -> Result<String, JsError> {
        review(&self.file, lang)
    }

    /// The battles that can be given positions: `[{"index", "stage", "seconds", "done"}]` for those
    /// whose stage is one of `stages` (the stages with a 3D model).
    pub fn position_battles(&self, stages: Vec<String>) -> String {
        let v: Vec<serde_json::Value> = self
            .file
            .battles
            .iter()
            .filter(|b| b.t_start.is_some() && b.t_end.is_some() && b.stage.as_ref().map_or(false, |s| stages.contains(s)))
            .map(|b| serde_json::json!({ "index": b.index, "stage": b.stage, "seconds": b.t_end.unwrap() - b.t_start.unwrap(), "done": !b.positions.is_empty() }))
            .collect();
        serde_json::Value::Array(v).to_string()
    }

    /// One battle as JSON without its HUD readings (what a position pass needs), or "".
    pub fn battle_json(&self, index: usize) -> String {
        self.file
            .battles
            .iter()
            .find(|b| b.index == index)
            .map(|b| serde_json::to_string(&b.without_readings()).unwrap_or_default())
            .unwrap_or_default()
    }

    /// Put one battle's positions in (`BattlePositions::finish`): the track, the player's spawn,
    /// and the place of every splat from the fixes before it. Needs `stage/stages.json` handed
    /// over. False when the text is no such result.
    pub fn attach_positions(&mut self, result_json: &str) -> bool {
        #[derive(serde::Deserialize)]
        struct Placed {
            index: usize,
            positions: Vec<s3::position::types::PosSample>,
            own_spawn: Option<u8>,
        }
        let Ok(p) = serde_json::from_str::<Placed>(result_json) else { return false };
        let Some(b) = self.file.battles.iter_mut().find(|b| b.index == p.index) else { return false };
        b.positions = p.positions;
        if p.own_spawn.is_some() {
            b.own_spawn = p.own_spawn;
        }
        s3::deaths::attach_positions(b);
        true
    }

    /// Every battle as the stat.ink payload it would be sent as, checked against stat.ink's rules
    /// (`statink::session_payloads`): `epoch_ms` the wall-clock time of the recording's start (ms
    /// since 1970; 0 or NaN: unknown) for battles whose time the recording does not show.
    pub fn statink_json(&self, epoch_ms: f64) -> String {
        let epoch = (epoch_ms.is_finite() && epoch_ms > 0.0).then_some(epoch_ms / 1000.0);
        s3::statink::session_payloads(&self.file.battles, epoch).to_string()
    }

    /// The analysis file (UTF-8 JSON), with the HUD readings or without.
    pub fn to_bytes(&self, readings: bool) -> Vec<u8> {
        if readings {
            return serde_json::to_vec(&self.file).unwrap_or_default();
        }
        // (copies that never held the readings)
        let slim: Vec<Battle> = self.file.battles.iter().map(Battle::without_readings).collect();
        serde_json::to_vec(&s3::battle::BattleFileRef { version: &self.file.version, source: &self.file.source, created: self.file.created.clone(), battles: &slim }).unwrap_or_default()
    }
}

fn summary(f: &BattleFile) -> serde_json::Value {
    summary_of(&f.battles, &f.created, &f.version, &f.source)
}

/// The summary of an analysis file from what it holds (a live session's battles are summed up
/// where they are: its file is not parsed again for it).
pub(crate) fn summary_of(battles: &[Battle], created: &str, version: &str, source: &str) -> serde_json::Value {
    let played: Vec<&Battle> = battles.iter().filter(|b| b.t_start.is_some()).collect();
    let wins = played.iter().filter(|b| b.result == Some(s3::detectors::Outcome::Win)).count();
    let losses = played.iter().filter(|b| b.result == Some(s3::detectors::Outcome::Lose)).count();
    serde_json::json!({
        "battles": played.len(),
        "wins": wins,
        "losses": losses,
        "created": created,
        "version": version,
        "source": source,
        "readings": battles.iter().any(|b| !b.readings.is_empty()),
        "positions": battles.iter().filter(|b| !b.positions.is_empty()).count(),
    })
}

fn review(f: &BattleFile, lang: &str) -> Result<String, JsError> {
    s3::lang::set_lang(lang);
    let maps = s3::stagemap::StageMaps::load();
    let model = s3::evaluate::EvalModel::load();
    let players = s3::review::PlayersModel::load();
    let r = s3::session_review::build(f, &maps, model.as_ref(), players.as_ref());
    let mut v = serde_json::to_value(&r).map_err(|e| JsError::new(&e.to_string()))?;
    if let serde_json::Value::Object(m) = &mut v {
        m.insert("created".into(), serde_json::json!(f.created));
        m.insert("source".into(), serde_json::json!(f.source));
    }
    Ok(v.to_string())
}
