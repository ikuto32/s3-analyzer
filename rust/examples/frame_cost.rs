//! Where the time of reading a frame goes, on the path the browser takes (`RangeAnalyzer`: glyph
//! templates, the HUD 10 times a second, the icons with every reading). Frames come from ffmpeg as 1280x720 RGBA, as the page and `test/analyze.mjs` hand them over.
//!
//!   cargo run --release --example frame_cost -- VIDEO [--start S] [--seconds D] [--fps 10] [--repeat N]
//!
//! Prints the time of each stage (ms per frame, and its share), the text fields' reading by field,
//! and the parts of the HUD reading called on their own on the same frames. `--repeat`: the frames
//! are read N times (decoded again each time) and the fastest pass is shown, so other work on the
//! PC disturbs less.
use std::collections::BTreeMap;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use s3::detectors::Detectors;
use s3::frame::Frame;
use s3::glyphs::{GlyphFonts, GlyphReader};
use s3::icons::WeaponIconMatcher;
use s3::levels::Levels;
use s3::pipeline::Pipeline;
use s3::text::{Line, TextItem, TextReader};

const W: usize = 1280;
const H: usize = 720;

/// The glyph reader, timed field by field.
struct Timed {
    inner: GlyphReader,
    times: Mutex<BTreeMap<&'static str, (f64, u64)>>,
    /// per field: ink map alone, band, match (ms), crop pixels
    detail: Mutex<BTreeMap<&'static str, [f64; 4]>>,
}

impl TextReader for Timed {
    fn read(&self, items: &[TextItem<'_>]) -> Vec<Line> {
        let mut out = Vec::with_capacity(items.len());
        for it in items {
            let set = self.inner.fonts.get(it.field).or_else(|| if it.field == s3::text::Field::CountFilled { self.inner.fonts.get(s3::text::Field::Count) } else { None });
            let Some(set) = set else {
                out.push(Line::default());
                continue;
            };
            // the ink map alone (not part of the reading's time), the band (ink map, rows), the match
            let a = Instant::now();
            let _ = s3::glyphs::ink_map(&s3::glyphs::text_part(it.field, it.crop), set.ink);
            let ink = a.elapsed().as_secs_f64() * 1e3;
            let a = Instant::now();
            let band = set.band(it.crop);
            let band_ms = a.elapsed().as_secs_f64() * 1e3;
            let a = Instant::now();
            let l = match (band, set.spot) {
                (Some(b), Some(sp)) => set.spot_read(&b, sp),
                (Some(b), None) => set.read_band(&b),
                (None, _) => Line::default(),
            };
            let match_ms = a.elapsed().as_secs_f64() * 1e3;
            let mut m = self.times.lock().unwrap();
            for (k, v) in [(it.field.name(), band_ms + match_ms)] {
                let e = m.entry(k).or_insert((0.0, 0));
                e.0 += v;
                e.1 += 1;
            }
            let mut d = self.detail.lock().unwrap();
            let e = d.entry(it.field.name()).or_insert([0.0; 4]);
            e[0] += ink;
            e[1] += band_ms;
            e[2] += match_ms;
            e[3] += (it.crop.width * it.crop.height) as f64;
            out.push(l);
        }
        out
    }

    /// (as the glyph reader: each crop on its own)
    fn batches(&self) -> bool {
        self.inner.batches()
    }
}

#[derive(Default)]
struct Acc(BTreeMap<&'static str, (f64, u64)>);

impl Acc {
    fn add(&mut self, k: &'static str, ms: f64) {
        let e = self.0.entry(k).or_insert((0.0, 0));
        e.0 += ms;
        e.1 += 1;
    }
    fn time<T>(&mut self, k: &'static str, f: impl FnOnce() -> T) -> T {
        let a = Instant::now();
        let r = f();
        self.add(k, a.elapsed().as_secs_f64() * 1e3);
        r
    }
}

fn arg(args: &[String], name: &str, def: f64) -> f64 {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(def)
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let video = args.first().filter(|a| !a.starts_with("--")).cloned().ok_or_else(|| anyhow::anyhow!("usage: frame_cost VIDEO [--start S] [--seconds D] [--fps 10] [--repeat N]"))?;
    let start = arg(&args, "--start", 0.0);
    let seconds = arg(&args, "--seconds", 1e9);
    let fps = arg(&args, "--fps", 10.0);
    let repeat = arg(&args, "--repeat", 1.0).max(1.0) as usize;

    let mut best: Option<(f64, Acc, BTreeMap<&'static str, (f64, u64)>, Acc, BTreeMap<&'static str, [f64; 4]>)> = None;
    let mut frames_n = 0usize;
    for pass in 0..repeat {
        let fonts = GlyphFonts::load_default()?;
        let timed = Arc::new(Timed { inner: GlyphReader { fonts, fallback: None }, times: Mutex::new(BTreeMap::new()), detail: Mutex::new(BTreeMap::new()) });
        let det = Detectors::new(timed.clone(), false);
        let icons = WeaponIconMatcher::load();
        let mut pipe = Pipeline::new(&det, &icons, "frame_cost", None).with_rates(1000.0, 0.0);
        let mut levels = Levels::new(None);
        let mut acc = Acc::default();
        let mut parts = Acc::default();
        let mut frame = Frame::zeros(0, 0);
        // the frames as RGBA (as the page has them), one at a time from ffmpeg
        let mut ff = Command::new("ffmpeg");
        ff.args(["-v", "error", "-ss", &start.to_string(), "-i", &video, "-t", &seconds.to_string(), "-an", "-vf", &format!("fps={fps},scale={W}:{H}"), "-f", "rawvideo", "-pix_fmt", "rgba", "-"]);
        let mut child = ff.stdout(Stdio::piped()).spawn()?;
        let mut out = child.stdout.take().unwrap();
        let mut rgba_buf = vec![0u8; W * H * 4];
        let mut nframes = 0usize;
        let mut t_all = 0.0f64;
        for i in 0.. {
            if out.read_exact(&mut rgba_buf).is_err() {
                break;
            }
            nframes += 1;
            let a_all = Instant::now();
            let rgba = &rgba_buf;
            let t = start + i as f64 / fps;
            let buf = std::mem::take(&mut frame.data);
            frame = acc.time("1 rgba->bgr", || Frame::from_rgba(W, H, rgba, buf));
            acc.time("2 levels", || levels.process(t, &mut frame));
            acc.time("3 icons", || pipe.feed_icons(t, &frame));
            let scene = acc.time("4 hud", || pipe.feed(t, &frame));
            // the HUD reading's parts on their own (not part of the total)
            let layout = s3::hud::Layout::default();
            parts.time("timer_visible", || det.timer_visible(&frame));
            parts.time("overtime_label_shown", || det.overtime_label_shown(&frame));
            parts.time("map_open", || det.map_open(&frame));
            parts.time("dead_overlay", || det.dead_overlay(&frame));
            if scene == s3::detectors::Scene::Battle {
                parts.time("battle: find_labels box", || s3::counts::find_labels(&frame, s3::counts::BOX_BAND, 2, 0.45));
                parts.time("battle: find_labels flag", || s3::counts::find_labels(&frame, s3::counts::FLAG_BAND, 2, 0.55));
                parts.time("battle: gauge", || s3::gauge::read(&frame));
                parts.time("battle: low_ink", || s3::effects::low_ink(&frame));
                parts.time("battle: hurt", || s3::effects::hurt(&frame, None));
                parts.time("battle: team_colors", || s3::icon_state::team_colors(&frame, &layout));
                parts.time("battle: read_lead", || det.read_lead(&frame));
            } else {
                parts.time("other: scene_non_battle", || det.scene_non_battle(&frame, true));
            }
            parts.add(match scene {
                s3::detectors::Scene::Battle => "scene Battle",
                s3::detectors::Scene::Other => "scene Other",
                _ => "scene (other screens)",
            }, 0.0);
            t_all += a_all.elapsed().as_secs_f64() * 1e3;
        }
        let _ = child.wait();
        let total = t_all;
        frames_n = nframes;
        let fields = std::mem::take(&mut *timed.times.lock().unwrap());
        let detail = std::mem::take(&mut *timed.detail.lock().unwrap());
        let main: f64 = acc.0.values().map(|v| v.0).sum();
        eprintln!("pass {}: {:.1} ms a frame with the parts ({} frames, stages {:.1})", pass + 1, total / nframes.max(1) as f64, nframes, main / nframes.max(1) as f64);
        if best.as_ref().map_or(true, |b| main < b.0) {
            best = Some((main, acc, fields, parts, detail));
        }
        drop(pipe);
    }
    let (main, acc, fields, parts, detail) = best.unwrap();
    let n = frames_n.max(1) as f64;
    println!("== stages (ms per frame over {frames_n} frames; share of the stages' sum)");
    for (k, (ms, c)) in &acc.0 {
        println!("{k:<28} {:>7.3} ms/frame  {:>5.1} %  ({c} calls, {:.3} ms each)", ms / n, ms / main * 100.0, ms / *c as f64);
    }
    println!("{:<28} {:>7.3} ms/frame", "sum", main / n);
    let text: f64 = fields.values().map(|v| v.0).sum();
    println!("== text fields read inside the stages: {:.3} ms/frame ({:.1} % of the sum)", text / n, text / main * 100.0);
    let mut fv: Vec<_> = fields.iter().collect();
    fv.sort_by(|a, b| b.1 .0.partial_cmp(&a.1 .0).unwrap());
    for (k, (ms, c)) in fv {
        let d = detail.get(k).copied().unwrap_or_default();
        let c = *c as f64;
        println!("{k:<28} {:>7.3} ms/frame  {:>5.1} %  ({c} reads, {:.3} ms each: band {:.3} (ink map {:.3}), match {:.3}; {:.0} px)", ms / n, ms / main * 100.0, ms / c, d[1] / c, d[0] / c, d[2] / c, d[3] / c);
    }
    println!("== parts called on their own (ms per call)");
    for (k, (ms, c)) in &parts.0 {
        if k.starts_with("scene") {
            println!("{k:<28} {c} frames");
        } else {
            println!("{k:<28} {:>7.3} ms each ({c} calls)", ms / *c as f64);
        }
    }
    Ok(())
}
