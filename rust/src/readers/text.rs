//! Reading the HUD's text. Every crop is handed over with the field it shows: the OCR model reads
//! all fields alike, a glyph reader matches the game's fonts and needs to know which font a field
//! uses. `Recorder` keeps what a reader saw and read, so the glyph templates can be built from
//! analysed recordings (`s3 analyze --harvest-text DIR`).

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::frame::Frame;

/// One line read from a crop and how sure the reader is (0..1).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub text: String,
    pub score: f32,
}

/// `S3_OCR_TRACE=1` prints every recognised line (calibration aid).
pub fn trace_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("S3_OCR_TRACE").is_some())
}

/// `S3_OCR_PROFILE=1` prints per-batch and per-frame timings.
pub fn profile_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("S3_OCR_PROFILE").is_some())
}

/// Characters OCR confuses for digits in the stylised HUD fonts.
pub fn normalize_digits(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'O' | 'o' | 'D' | 'Q' => '0',
            'I' | 'l' | '|' | 'i' => '1',
            'Z' | 'z' => '2',
            'S' | 's' => '5',
            'B' => '8',
            'g' | 'q' => '9',
            '．' | '。' => '.',
            '：' | ';' => ':',
            '，' => ',',
            'ｘ' | '×' | 'X' => 'x',
            '＋' => '+',
            _ => c,
        })
        .collect()
}

/// A regular expression compiled once, where it is written: `re!(r"...")` is a `&'static Regex`
/// (the readers match the same few patterns on every frame).
macro_rules! re {
    ($pattern:literal) => {{
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        RE.get_or_init(|| regex::Regex::new($pattern).unwrap())
    }};
}
pub(crate) use re;

/// Parse a `m:ss` timer from an OCR string; the whole string must be the timer.
pub fn parse_timer(text: &str) -> Option<u32> {
    let t = normalize_digits(text);
    let m = re!(r"^(\d)\s*[:.]\s*(\d{2})$").captures(t.trim())?;
    let minutes: u32 = m[1].parse().ok()?;
    let secs: u32 = m[2].parse().ok()?;
    if minutes > 5 || secs > 59 {
        return None;
    }
    Some(minutes * 60 + secs)
}

/// What a text crop shows (and so which font it is drawn in).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    // in battle
    Timer,
    Count,
    /// a fixed count box filled with its team's colour (`counts::BoxDigits::filled`): drawn larger,
    /// white digits on the ink colour
    CountFilled,
    Penalty,
    CamonLabel,
    Feed,
    DeathLine1,
    DeathLine2,
    ClockDate,
    ClockTime,
    // other scenes
    SbTopLabel,
    SbBottomLabel,
    ResultBanner,
    Judge,
    Objective,
    Matchmaking,
    XPower,
    /// the result panel's X power: the number alone, big white digits (the lobby's is teal, after
    /// "Xパワー:")
    XPowerResult,
    XDelta,
    IntroRule,
    IntroStage,
    LobbyRule,
    LobbyStage,
    /// one award bar of the lobby's own-result panel after a battle ("バトル No.1"): dark letters on
    /// a white bar
    Award,
    /// the money on the lobby's panel after a battle (white digits)
    Cash,
    /// the rank (ランク) on the same panel (white digits)
    Level,
    /// a team's share of the turf on Turf War's result screen ("50.5%"), where other rules show
    /// "NNカウント" (`Judge`)
    JudgePct,
    /// the lobby's name in the header of the lobby's own-result panel after a battle (all of it,
    /// where the scoreboard's box shows its first letters only)
    PanelLobby,
    // result scoreboard
    SbLobby,
    SbRuleStage,
    SbCountLine,
    SbName,
    SbInked,
    SbStat,
    SbDigit,
}

impl Field {
    pub const ALL: [Field; 35] = [
        Field::Timer,
        Field::Count,
        Field::CountFilled,
        Field::Penalty,
        Field::CamonLabel,
        Field::Feed,
        Field::DeathLine1,
        Field::DeathLine2,
        Field::ClockDate,
        Field::ClockTime,
        Field::SbTopLabel,
        Field::SbBottomLabel,
        Field::ResultBanner,
        Field::Judge,
        Field::Objective,
        Field::Matchmaking,
        Field::XPower,
        Field::XPowerResult,
        Field::XDelta,
        Field::IntroRule,
        Field::IntroStage,
        Field::LobbyRule,
        Field::LobbyStage,
        Field::Award,
        Field::Cash,
        Field::Level,
        Field::JudgePct,
        Field::PanelLobby,
        Field::SbLobby,
        Field::SbRuleStage,
        Field::SbCountLine,
        Field::SbName,
        Field::SbInked,
        Field::SbStat,
        Field::SbDigit,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Field::Timer => "timer",
            Field::Count => "count",
            Field::CountFilled => "count_filled",
            Field::Penalty => "penalty",
            Field::CamonLabel => "camon_label",
            Field::Feed => "feed",
            Field::DeathLine1 => "death_line1",
            Field::DeathLine2 => "death_line2",
            Field::ClockDate => "clock_date",
            Field::ClockTime => "clock_time",
            Field::SbTopLabel => "sb_top_label",
            Field::SbBottomLabel => "sb_bottom_label",
            Field::ResultBanner => "result_banner",
            Field::Judge => "judge",
            Field::Objective => "objective",
            Field::Matchmaking => "matchmaking",
            Field::XPower => "x_power",
            Field::XPowerResult => "x_power_result",
            Field::XDelta => "x_delta",
            Field::IntroRule => "intro_rule",
            Field::IntroStage => "intro_stage",
            Field::LobbyRule => "lobby_rule",
            Field::LobbyStage => "lobby_stage",
            Field::Award => "award",
            Field::Cash => "cash",
            Field::Level => "level",
            Field::JudgePct => "judge_pct",
            Field::PanelLobby => "panel_lobby",
            Field::SbLobby => "sb_lobby",
            Field::SbRuleStage => "sb_rule_stage",
            Field::SbCountLine => "sb_count_line",
            Field::SbName => "sb_name",
            Field::SbInked => "sb_inked",
            Field::SbStat => "sb_stat",
            Field::SbDigit => "sb_digit",
        }
    }

    pub fn from_name(s: &str) -> Option<Field> {
        Field::ALL.iter().copied().find(|f| f.name() == s)
    }
}

/// One crop to read: the field, the crop as cut from the 1280x720 frame, and the scale the OCR
/// model reads it at (each call site's own; a glyph reader works on the crop as it is).
pub struct TextItem<'a> {
    pub field: Field,
    pub crop: &'a Frame,
    pub ocr_scale: f64,
}

impl<'a> TextItem<'a> {
    pub fn new(field: Field, crop: &'a Frame, ocr_scale: f64) -> Self {
        TextItem { field, crop, ocr_scale }
    }
}

pub trait TextReader: Send + Sync {
    /// Read several crops (one batch where the reader can batch).
    fn read(&self, items: &[TextItem<'_>]) -> Vec<Line>;

    fn read_one(&self, field: Field, crop: &Frame, ocr_scale: f64) -> Line {
        self.read(&[TextItem::new(field, crop, ocr_scale)]).into_iter().next().unwrap_or_default()
    }

    /// Whether the crops a decision may need are best read in one batch (the OCR model on the
    /// GPU, whose batch also sets the padding every crop is read with; a harvest that keeps every
    /// crop read), rather than one at a time and only as far as the decision needs them (a reader
    /// that reads each crop on its own, as the glyph templates do).
    fn batches(&self) -> bool {
        true
    }
}

impl<T: TextReader + ?Sized> TextReader for Arc<T> {
    fn read(&self, items: &[TextItem<'_>]) -> Vec<Line> {
        (**self).read(items)
    }

    fn batches(&self) -> bool {
        (**self).batches()
    }
}

/// How many samples a `Recorder` keeps.
#[derive(Clone, Copy, Debug)]
pub struct RecordLimits {
    /// copies of one text in one field (different backgrounds, positions, frames)
    pub per_text: usize,
    /// samples of one field in this run
    pub per_field: usize,
    /// lowest reader score kept
    pub min_score: f32,
}

impl Default for RecordLimits {
    fn default() -> Self {
        RecordLimits { per_text: 6, per_field: 600, min_score: 0.6 }
    }
}

/// One kept sample in `<dir>/<run>.jsonl`; the crop is BGR bytes at `offset` in `<dir>/<run>.bin`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sample {
    pub field: Field,
    pub text: String,
    pub score: f32,
    pub width: usize,
    pub height: usize,
    pub offset: u64,
}

struct RecState {
    per_field: HashMap<Field, usize>,
    per_text: HashMap<(Field, String, u8), usize>,
    /// times each (field, text, look) was read, kept or not
    sightings: HashMap<(Field, String, u8), usize>,
    /// reads per field
    calls: HashMap<Field, usize>,
    bin: std::io::BufWriter<std::fs::File>,
    index: std::io::BufWriter<std::fs::File>,
    offset: u64,
}

/// A coarse class of how a crop looks (dark, grey, light, or the hue of a coloured box), so the
/// samples of one text cover the box colours it appears on (the count digits are white on the team
/// colour, pale on yellow and yellow on black).
fn look_class(crop: &Frame) -> u8 {
    let n = (crop.width * crop.height).max(1) as f64;
    let mut s = [0f64; 3];
    for p in crop.data.chunks_exact(3) {
        for c in 0..3 {
            s[c] += p[c] as f64;
        }
    }
    let (b, g, r) = (s[0] / n, s[1] / n, s[2] / n);
    let mx = b.max(g).max(r);
    let mn = b.min(g).min(r);
    if mx < 60.0 {
        return 0;
    }
    if (mx - mn) / mx < 0.25 {
        return if mx > 170.0 { 2 } else { 1 };
    }
    let hsv = crate::frame::bgr_to_hsv([b as u8, g as u8, r as u8]);
    3 + (hsv[0] as u16 * 6 / 180).min(5) as u8
}

fn is_fib(n: usize) -> bool {
    let (mut a, mut b) = (1usize, 2usize);
    if n == 1 {
        return true;
    }
    while b < n {
        let c = a + b;
        a = b;
        b = c;
    }
    b == n
}

/// A reader that keeps a share of what the reader inside it saw and read.
pub struct Recorder {
    inner: Arc<dyn TextReader>,
    limits: RecordLimits,
    state: Mutex<RecState>,
}

impl Recorder {
    /// Samples go to `<dir>/<run>.bin` and `<dir>/<run>.jsonl` (appended).
    pub fn new(inner: Arc<dyn TextReader>, dir: &Path, run: &str, limits: RecordLimits) -> Result<Recorder> {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        let bin_path: PathBuf = dir.join(format!("{run}.bin"));
        let offset = std::fs::metadata(&bin_path).map(|m| m.len()).unwrap_or(0);
        let bin = std::fs::OpenOptions::new().create(true).append(true).open(&bin_path)?;
        let index = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(format!("{run}.jsonl")))?;
        Ok(Recorder {
            inner,
            limits,
            state: Mutex::new(RecState {
                per_field: HashMap::new(),
                per_text: HashMap::new(),
                sightings: HashMap::new(),
                calls: HashMap::new(),
                bin: std::io::BufWriter::new(bin),
                index: std::io::BufWriter::new(index),
                offset,
            }),
        })
    }

    fn keep(&self, item: &TextItem<'_>, line: &Line) -> Result<()> {
        if item.crop.is_empty() || line.score < self.limits.min_score || line.text.trim().is_empty() {
            return Ok(());
        }
        let look = look_class(item.crop);
        let mut st = self.state.lock().map_err(|_| anyhow::anyhow!("recorder lock"))?;
        let calls = {
            let c = st.calls.entry(item.field).or_insert(0);
            *c += 1;
            *c
        };
        let nf = *st.per_field.get(&item.field).unwrap_or(&0);
        let key = (item.field, line.text.clone(), look);
        let seen = {
            let c = st.sightings.entry(key.clone()).or_insert(0);
            *c += 1;
            *c
        };
        let nt = *st.per_text.get(&key).unwrap_or(&0);
        if nf >= self.limits.per_field || nt >= self.limits.per_text {
            return Ok(());
        }
        // spread over the run: one text in one look is kept at its 1st, 2nd, 3rd, 5th, 8th, 13th..
        // sighting (not its first six frames), and once a field has a base of samples only every
        // 8th read of it is a candidate (not the run's first minutes only)
        if !is_fib(seen) || (nf >= self.limits.per_field / 6 && calls % 8 != 0) {
            return Ok(());
        }
        st.per_field.insert(item.field, nf + 1);
        st.per_text.insert(key, nt + 1);
        let s = Sample { field: item.field, text: line.text.clone(), score: line.score, width: item.crop.width, height: item.crop.height, offset: st.offset };
        st.bin.write_all(&item.crop.data)?;
        st.offset += item.crop.data.len() as u64;
        serde_json::to_writer(&mut st.index, &s)?;
        st.index.write_all(b"\n")?;
        Ok(())
    }

    pub fn flush(&self) {
        if let Ok(mut st) = self.state.lock() {
            let _ = st.bin.flush();
            let _ = st.index.flush();
        }
    }
}

impl TextReader for Recorder {
    fn read(&self, items: &[TextItem<'_>]) -> Vec<Line> {
        let lines = self.inner.read(items);
        for (it, l) in items.iter().zip(lines.iter()) {
            if let Err(e) = self.keep(it, l) {
                eprintln!("harvest: {e:#}");
            }
        }
        lines
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.flush();
    }
}

/// The samples of one run (`<dir>/<run>.jsonl` + `.bin`), crops included.
pub fn load_samples(dir: &Path, run: &str) -> Result<Vec<(Sample, Frame)>> {
    let index = std::fs::read_to_string(dir.join(format!("{run}.jsonl")))?;
    let bin = std::fs::read(dir.join(format!("{run}.bin")))?;
    let mut out = Vec::new();
    for line in index.lines().filter(|l| !l.trim().is_empty()) {
        // the last line of a run that is still writing can be cut short
        let Ok(s) = serde_json::from_str::<Sample>(line) else { break };
        let n = s.width * s.height * 3;
        let start = s.offset as usize;
        if start + n > bin.len() {
            break; // a run stopped while writing
        }
        let f = Frame::new(s.width, s.height, bin[start..start + n].to_vec());
        out.push((s, f));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timer_parsing_is_anchored() {
        assert_eq!(parse_timer("4:38"), Some(278));
        assert_eq!(parse_timer("0:05"), Some(5));
        assert_eq!(parse_timer("7/4 00:25"), None);
        assert_eq!(parse_timer("4:60"), None);
        assert_eq!(parse_timer("S:O5"), Some(305));
    }
}
