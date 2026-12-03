//! Whole-video analysis: the recording is split into time ranges that run on separate threads, each
//! with its own decoder, OCR session and battle state machine. A worker keeps going past the end of
//! its range until the battle in progress (and the lobby panel after it) has been seen, and only
//! reports battles that started inside its range, so no battle is cut or counted twice.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result};

use crate::battle::Battle;
use crate::detectors::Detectors;
use crate::ffmpeg::{probe, DecodeOptions, HwAccel, VideoSource};
use crate::icons::WeaponIconMatcher;
use crate::ocr::{Device, Ocr};
use crate::pipeline::{Observer, Pipeline};
use crate::ranges::{self, Range};

#[derive(Clone, Debug)]
pub struct AnalyzeOptions {
    pub fps: f64,
    pub start: f64,
    pub end: Option<f64>,
    /// worker threads (each owns a decoder and an OCR session); capped by the video length
    pub jobs: usize,
    pub device: Device,
    /// OCR intra-op threads per worker
    pub threads: usize,
    pub hwaccel: HwAccel,
    pub skip_noref: bool,
    pub width: Option<usize>,
    pub decode_threads: usize,
    pub clock_offset: Option<f64>,
    pub read_clock: bool,
    pub model: std::path::PathBuf,
    /// extra seconds a worker may run past its range to finish the current battle
    pub tail: f64,
    pub quiet: bool,
    /// seconds between progress lines
    pub progress_every: f64,
    /// HUD icon reads per second (the special glow), 0 = none: the decode rate when above `fps`
    pub icon_fps: f64,
    /// keep text crops and what OCR read (crate::text::Recorder) in this folder, files named after `harvest_run`
    pub harvest: Option<std::path::PathBuf>,
    pub harvest_run: String,
    /// read the fields these glyph sets cover by template matching (the rest by OCR)
    pub glyph_fonts: Option<Arc<crate::glyphs::GlyphFonts>>,
}

impl Default for AnalyzeOptions {
    fn default() -> Self {
        AnalyzeOptions {
            fps: 2.0,
            start: 0.0,
            end: None,
            jobs: 1,
            device: Device::Cpu,
            threads: 2,
            hwaccel: HwAccel::None,
            skip_noref: true,
            width: None,
            decode_threads: 0,
            clock_offset: None,
            read_clock: true,
            model: std::path::PathBuf::new(),
            tail: 600.0,
            quiet: false,
            progress_every: 30.0,
            icon_fps: 10.0,
            harvest: None,
            harvest_run: String::new(),
            glyph_fonts: None,
        }
    }
}

/// Shared progress counters (tenths of a second of video processed per worker).
pub struct Progress {
    pub done: Vec<AtomicU64>,
    pub stop: AtomicBool,
}

struct ChunkObserver {
    quiet: bool,
    prefix: String,
}

impl Observer for ChunkObserver {
    fn log(&mut self, msg: &str) {
        if !self.quiet {
            eprintln!("{}{}", self.prefix, msg);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_range(path: &Path, opts: &AnalyzeOptions, range: Range, white: Option<f32>, icons: &WeaponIconMatcher, progress: &AtomicU64, prefix: &str) -> Result<Vec<Battle>> {
    let (range_start, hard_end) = (range.start, range.hard_end);
    let ocr: Arc<dyn crate::text::TextReader> = Arc::new(Ocr::load(&opts.model, opts.device, opts.threads)?);
    let ocr: Arc<dyn crate::text::TextReader> = match &opts.glyph_fonts {
        Some(f) => Arc::new(crate::glyphs::GlyphReader { fonts: (**f).clone(), fallback: Some(ocr) }),
        None => ocr,
    };
    // every worker records into its own files (named after where its range starts)
    let reader: Arc<dyn crate::text::TextReader> = match &opts.harvest {
        Some(dir) => Arc::new(crate::text::Recorder::new(ocr, dir, &format!("{}_{:06.0}", opts.harvest_run, range_start), crate::text::RecordLimits::default())?),
        None => ocr,
    };
    let det = Detectors::new(reader, opts.read_clock);
    let (decode_fps, every) = decode_rate(opts.fps, opts.icon_fps);
    let dec = DecodeOptions { fps: decode_fps, start: range_start, end: Some(hard_end), hw: opts.hwaccel, width: opts.width, skip_noref: opts.skip_noref, threads: opts.decode_threads };
    let src = VideoSource::open_with(path, &dec).with_context(|| format!("opening {}", path.display()))?;
    let source = path.to_string_lossy().to_string();
    let mut pipe = Pipeline::new(&det, icons, &source, opts.clock_offset).with_rates(opts.icon_fps, 0.0).with_observer(Box::new(ChunkObserver { quiet: opts.quiet, prefix: prefix.to_string() }));
    let mut last_t = range_start;
    // dimmed recordings are brought back to normal brightness before anything reads them
    let mut levels = crate::levels::Levels::new(white);
    for (i, (t, mut frame)) in src.enumerate() {
        levels.process(t, &mut frame);
        pipe.feed_frame(t, &frame);
        if i % every != 0 {
            continue;
        }
        pipe.feed(t, &frame);
        last_t = t;
        progress.store(((t - range_start).max(0.0) * 10.0) as u64, Ordering::Relaxed);
        if ranges::finished(&pipe, &range, t) {
            break;
        }
    }
    pipe.finish(last_t);
    // only the battles that started inside this range (`ranges::keep`)
    Ok(ranges::keep(pipe.battles, &range))
}

/// Decode rate and the stride between HUD samples: the icons are read on `icon_fps` frames a
/// second, the HUD on `fps` of them.
pub fn decode_rate(fps: f64, icon_fps: f64) -> (f64, usize) {
    let every = (icon_fps / fps).round().max(1.0) as usize;
    (fps * every as f64, every)
}

/// Analyze `path` with up to `opts.jobs` parallel workers; returns battles sorted and re-indexed.
pub fn analyze_video(path: &Path, opts: &AnalyzeOptions, icons: &WeaponIconMatcher) -> Result<Vec<Battle>> {
    let info = probe(path)?;
    // white level of the whole recording: every worker starts with the same brightness correction
    let white = crate::levels::estimate_file(path, 16);
    if let Some(w) = white {
        let g = crate::levels::gain_for(w);
        if g != 1.0 && !opts.quiet {
            eprintln!("映像が暗いため明るさを補正します (白 {w:.0} → x{g:.2})");
        }
    }
    let start = opts.start.max(0.0);
    let end = opts.end.unwrap_or(info.duration).max(start);
    let span = end - start;
    // (ranges shorter than ~10 minutes hold a battle or two: more workers would not help)
    let plan = ranges::plan(start, end, opts.jobs, opts.tail);
    let jobs = plan.len();
    let t0 = Instant::now();
    let progress = Arc::new(Progress { done: (0..jobs).map(|_| AtomicU64::new(0)).collect(), stop: AtomicBool::new(false) });
    let mut results: Vec<Result<Vec<Battle>>> = Vec::with_capacity(jobs);
    std::thread::scope(|s| {
        let mut handles = Vec::new();
        for (i, range) in plan.iter().copied().enumerate() {
            // (analysed from `--start` on: a battle running at that moment is dropped, as before)
            let range = Range { first: range.start <= 0.0, ..range };
            let prog = progress.clone();
            let prefix = if jobs > 1 { format!("[w{i}] ") } else { String::new() };
            handles.push(s.spawn(move || run_range(path, opts, range, white, icons, &prog.done[i], &prefix)));
        }
        let reporter = {
            let prog = progress.clone();
            let quiet = opts.quiet;
            let every = opts.progress_every.max(0.5);
            s.spawn(move || {
                let mut last = Instant::now();
                while !prog.stop.load(Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    if !quiet && last.elapsed().as_secs_f64() >= every {
                        last = Instant::now();
                        let done: f64 = prog.done.iter().map(|d| d.load(Ordering::Relaxed) as f64 / 10.0).sum();
                        let pct = if span > 0.0 { (done / span).min(1.0) * 100.0 } else { 100.0 };
                        eprintln!("  {pct:5.1}%  processed {done:.0}s of {span:.0}s  elapsed {:.0}s", t0.elapsed().as_secs_f64());
                    }
                }
            })
        };
        for h in handles {
            results.push(h.join().unwrap_or_else(|_| Err(anyhow::anyhow!("worker panicked"))));
        }
        progress.stop.store(true, Ordering::Relaxed);
        let _ = reporter.join();
    });
    let mut battles: Vec<Battle> = Vec::new();
    for r in results {
        battles.extend(r?);
    }
    let merged = ranges::merge(battles);
    if !opts.quiet {
        eprintln!("analyzed {} battles in {:.0}s with {jobs} worker(s)", merged.len(), t0.elapsed().as_secs_f64());
    }
    Ok(merged)
}
