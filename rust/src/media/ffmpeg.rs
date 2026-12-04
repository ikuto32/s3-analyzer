//! Frame sources through ffmpeg/ffprobe subprocesses: video files (sampled at a fixed rate, optionally
//! hardware-decoded) and live capture devices (DirectShow) or stream URLs.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{anyhow, Context, Result};

use crate::frame::Frame;

#[derive(Clone, Debug)]
pub struct VideoInfo {
    pub width: usize,
    pub height: usize,
    pub fps: f64,
    pub duration: f64,
}

/// `ffprobe` the first video stream.
pub fn probe(path: &Path) -> Result<VideoInfo> {
    // (`-i` before the path, as the ffmpeg calls have it: a relative name that begins with `-`
    // is the input then, not an option)
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height,r_frame_rate:format=duration", "-of", "json", "-i"])
        .arg(path)
        .output()
        .context("ffprobe not found on PATH")?;
    if !out.status.success() {
        return Err(anyhow!("ffprobe failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let s = &v["streams"][0];
    let width = s["width"].as_u64().ok_or_else(|| anyhow!("no width"))? as usize;
    let height = s["height"].as_u64().ok_or_else(|| anyhow!("no height"))? as usize;
    let fps = parse_ratio(s["r_frame_rate"].as_str().unwrap_or("30/1")).unwrap_or(30.0);
    let duration = v["format"]["duration"].as_str().and_then(|d| d.parse::<f64>().ok()).unwrap_or(0.0);
    Ok(VideoInfo { width, height, fps, duration })
}

fn parse_ratio(s: &str) -> Option<f64> {
    let mut it = s.split('/');
    let a: f64 = it.next()?.parse().ok()?;
    let b: f64 = it.next().unwrap_or("1").parse().ok()?;
    if b == 0.0 { None } else { Some(a / b) }
}

/// Time of the source frame that ffmpeg's `fps` filter hands over for output slot `n` (input
/// seeked to `start`). The filter rounds every input timestamp to the nearest slot and keeps the
/// last frame of a slot, so slot n shows the last source frame before `start + (n + 0.5) / fps`.
/// Measured with a frame-counter clip (30 fps, with and without -skip_frame noref, with and without
/// a seek): +0.467 s after `n / fps` at 1 fps, +0.233 s at 2 fps, +0.100/+0.117 s at 4 fps. Until
/// 2026-11-09 frames were labelled `start + n / fps`, i.e. that much too early. With non-reference
/// frames skipped the frame can be one or two source frames earlier still.
pub fn slot_time(start: f64, n: u64, fps: f64, src_fps: f64) -> f64 {
    let nominal = start + n as f64 / fps;
    if !(src_fps > 0.0) || !(fps > 0.0) {
        return nominal;
    }
    let edge = start + (n as f64 + 0.5) / fps;
    let k = (edge * src_fps - 1e-6).ceil() - 1.0;
    (k / src_fps).max(nominal - 0.5 / src_fps)
}

/// Which hardware decoder to ask ffmpeg for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwAccel {
    Auto,
    Cuda,
    None,
}

impl std::str::FromStr for HwAccel {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s.to_ascii_lowercase().as_str() {
            "auto" => Ok(HwAccel::Auto),
            "cuda" | "nvdec" => Ok(HwAccel::Cuda),
            "none" | "sw" | "cpu" => Ok(HwAccel::None),
            other => Err(anyhow!("unknown hwaccel {other} (auto|cuda|none)")),
        }
    }
}

/// How to decode a recording for analysis.
#[derive(Clone, Debug)]
pub struct DecodeOptions {
    /// samples per second handed to the analyzer
    pub fps: f64,
    pub start: f64,
    pub end: Option<f64>,
    pub hw: HwAccel,
    /// downscale to this width (aspect kept) when smaller than the source
    pub width: Option<usize>,
    /// let the decoder skip non-reference frames: exact for every frame that is kept, and the
    /// sampled frame is at most one frame period away from the nominal time
    pub skip_noref: bool,
    /// decoder threads (0 = ffmpeg default)
    pub threads: usize,
}

/// The width frames larger than 1080p are read at when no width is asked for: the browser reads every
/// recording at 1280x720, and the readers' pixel rules (the glyph reader's outline and shadow radii,
/// blob sizes) are set for 720p and 1080p. A 4K recording read at its own size lost its timer,
/// counts and intro text (2026-12-04: no battle found in a 4K60 AV1 OBS recording).
pub const READ_WIDTH: usize = 1280;

fn above_1080p(w: usize, h: usize) -> bool {
    w > 1920 || h > 1080
}

/// A rectangle (x, y, w, h in source pixels) cut out of every decoded frame before any scaling, for
/// the whole process (`s3 analyze --crop`): a recording of the stream page (the OBS output) has the
/// game in its panel, not across the frame. The position pass decodes the same video again, so it
/// is a process setting rather than a decode option.
static CROP: std::sync::OnceLock<(usize, usize, usize, usize)> = std::sync::OnceLock::new();

pub fn set_crop(x: usize, y: usize, w: usize, h: usize) {
    let _ = CROP.set((x, y, w, h));
}

fn crop() -> Option<(usize, usize, usize, usize)> {
    CROP.get().copied()
}

impl Default for DecodeOptions {
    fn default() -> Self {
        DecodeOptions { fps: 2.0, start: 0.0, end: None, hw: HwAccel::None, width: None, skip_noref: true, threads: 0 }
    }
}

/// Streams BGR frames from a file at `fps` samples per second.
pub struct VideoSource {
    child: Child,
    width: usize,
    height: usize,
    fps: f64,
    /// frame rate of the recording (which source frame a slot shows: `slot_time`)
    src_fps: f64,
    start: f64,
    index: u64,
    nbytes: usize,
    pending: Option<Frame>,
}

impl VideoSource {
    pub fn open(path: &Path, fps: f64, start: f64, end: Option<f64>, hw: HwAccel, width: Option<usize>) -> Result<Self> {
        Self::open_with(path, &DecodeOptions { fps, start, end, hw, width, skip_noref: false, threads: 0 })
    }

    pub fn open_with(path: &Path, o: &DecodeOptions) -> Result<Self> {
        let info = probe(path)?;
        let (mut w, mut h) = match crop() {
            Some((_, _, cw, ch)) => (cw.min(info.width), ch.min(info.height)),
            None => (info.width, info.height),
        };
        let width = o.width.or_else(|| above_1080p(w, h).then_some(READ_WIDTH));
        if let Some(tw) = width {
            if tw < w {
                h = ((h as f64 * tw as f64 / w as f64).round() as usize) / 2 * 2;
                w = tw;
            }
        }
        let modes: Vec<HwAccel> = match o.hw {
            HwAccel::Auto => vec![HwAccel::Cuda, HwAccel::None],
            m => vec![m],
        };
        let mut last_err = None;
        for mode in modes {
            match Self::spawn(path, o, mode, w, h, width.is_some(), info.fps) {
                Ok(mut src) => {
                    // probe the first frame so a failing hwaccel falls back immediately
                    if src.peek_ready() {
                        return Ok(src);
                    }
                    last_err = Some(anyhow!("ffmpeg produced no frames with hwaccel {:?}", mode));
                }
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| anyhow!("could not open {}", path.display())))
    }

    fn spawn(path: &Path, o: &DecodeOptions, mode: HwAccel, w: usize, h: usize, scale: bool, src_fps: f64) -> Result<Self> {
        let (fps, start, end) = (o.fps, o.start, o.end);
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-v", "error", "-nostdin"]);
        if mode == HwAccel::Cuda {
            cmd.args(["-hwaccel", "cuda"]);
        }
        if o.skip_noref {
            cmd.args(["-skip_frame", "noref"]);
        }
        if o.threads > 0 {
            cmd.args(["-threads", &o.threads.to_string()]);
        }
        if start > 0.0 {
            cmd.args(["-ss", &format!("{start:.3}")]);
        }
        cmd.arg("-i").arg(path);
        if let Some(e) = end {
            cmd.args(["-t", &format!("{:.3}", (e - start).max(0.0))]);
        }
        let mut vf = format!("fps={fps}");
        if let Some((x, y, cw, ch)) = crop() {
            vf.push_str(&format!(",crop={cw}:{ch}:{x}:{y}"));
        }
        if scale {
            vf.push_str(&format!(",scale={w}:{h}"));
        }
        cmd.args(["-vf", &vf, "-f", "rawvideo", "-pix_fmt", "bgr24", "-"]);
        cmd.stdout(Stdio::piped()).stderr(Stdio::null()).stdin(Stdio::null());
        let child = cmd.spawn().context("ffmpeg not found on PATH")?;
        Ok(VideoSource { child, width: w, height: h, fps, src_fps, start, index: 0, nbytes: w * h * 3, pending: None })
    }

    fn peek_ready(&mut self) -> bool {
        // read one byte-sized probe by trying a full frame; keep it in a pending buffer
        self.pending = None;
        match self.read_frame() {
            Some(f) => {
                self.pending = Some(f);
                true
            }
            None => false,
        }
    }

    fn read_frame(&mut self) -> Option<Frame> {
        let stdout = self.child.stdout.as_mut()?;
        let mut buf = vec![0u8; self.nbytes];
        let mut got = 0;
        while got < self.nbytes {
            match stdout.read(&mut buf[got..]) {
                Ok(0) => return None,
                Ok(n) => got += n,
                Err(_) => return None,
            }
        }
        Some(Frame::new(self.width, self.height, buf))
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }
}

/// Iterator yielding `(timestamp_seconds, frame)`.
impl Iterator for VideoSource {
    type Item = (f64, Frame);

    fn next(&mut self) -> Option<Self::Item> {
        let frame = match self.pending.take() {
            Some(f) => f,
            None => self.read_frame()?,
        };
        let t = slot_time(self.start, self.index, self.fps, self.src_fps);
        self.index += 1;
        Some((t, frame))
    }
}

impl Drop for VideoSource {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The lines a child process writes (its stderr), each as text whatever its bytes: a line that is
/// not UTF-8 (a message of Windows, a driver or a library in the system's code page) comes with
/// U+FFFD where it cannot be read, and the lines after it still come. `BufRead::lines` gives an
/// error for such a line; a reader that stops there lets go of the pipe, and a child that writes
/// its next message into the closed pipe fails at it.
pub fn lossy_lines(from: impl Read) -> impl Iterator<Item = String> {
    let mut from = BufReader::new(from);
    let mut line = Vec::new();
    std::iter::from_fn(move || {
        line.clear();
        match from.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => {
                if line.last() == Some(&b'\n') {
                    line.pop();
                    if line.last() == Some(&b'\r') {
                        line.pop();
                    }
                }
                Some(String::from_utf8_lossy(&line).into_owned())
            }
        }
    })
}

#[cfg(test)]
mod line_tests {
    use super::lossy_lines;

    #[test]
    fn every_line_of_a_child_comes_whatever_its_bytes() {
        // between two lines of the analysis' own, a message with Windows' text as it writes it on
        // a Japanese system (「指定された」 in code page 932: no UTF-8), then an empty line
        let mut bytes = b"  12.0%  processed 120s of 1000s  elapsed 6s\r\n".to_vec();
        bytes.extend_from_slice(b"LoadLibrary failed with error 126 \"");
        bytes.extend_from_slice(&[0x8e, 0x77, 0x92, 0xe8, 0x82, 0xb3, 0x82, 0xea, 0x82, 0xbd]);
        bytes.extend_from_slice(b"\"\n\nanalyzed 3 battles in 60s with 2 worker(s)");
        let lines: Vec<String> = lossy_lines(&bytes[..]).collect();
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert_eq!(lines[0], "  12.0%  processed 120s of 1000s  elapsed 6s");
        assert!(lines[1].starts_with("LoadLibrary failed with error 126 \"") && lines[1].contains('\u{fffd}') && lines[1].ends_with('"'), "{:?}", lines[1]);
        assert_eq!(lines[2], "");
        assert_eq!(lines[3], "analyzed 3 battles in 60s with 2 worker(s)");
        // (the standard line reader ends at the second line: the two after it never came)
        use std::io::BufRead;
        assert_eq!(std::io::BufReader::new(&bytes[..]).lines().map_while(|l| l.ok()).count(), 1);
        // nothing written: no line
        assert_eq!(lossy_lines(&b""[..]).count(), 0);
    }
}

/// Live capture via ffmpeg: a DirectShow device name (Windows), a V4L2 device, or any stream URL.
pub struct CaptureSource {
    child: Child,
    width: usize,
    height: usize,
    nbytes: usize,
    t0: Instant,
    errors: Arc<Mutex<VecDeque<String>>>,
    stderr_reader: Option<std::thread::JoinHandle<()>>,
}

impl CaptureSource {
    /// `source` examples: `video=OBS Virtual Camera` (dshow), `rtmp://...`, `udp://...`, a file path.
    /// `start`: for a file source, replay from this many seconds in. Frame times are measured from
    /// `t0`, so that one clock runs across reconnects.
    pub fn open_at(source: &str, fps: f64, width: usize, height: usize, start: f64, t0: Instant) -> Result<Self> {
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-v", "error", "-nostdin"]);
        if source.starts_with("video=") {
            cmd.args(["-f", "dshow", "-rtbufsize", "256M"]);
        } else if source.starts_with("/dev/video") {
            cmd.args(["-f", "v4l2"]);
        } else if Self::is_file(source) {
            cmd.arg("-re"); // replay a file at its native rate (for testing)
            if start > 0.0 {
                cmd.args(["-ss", &format!("{start:.3}")]);
            }
        }
        cmd.arg("-i").arg(source);
        cmd.args(["-vf", &format!("fps={fps},scale={width}:{height}"), "-f", "rawvideo", "-pix_fmt", "bgr24", "-"]);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null());
        let mut child = cmd.spawn().context("ffmpeg not found on PATH")?;
        // keep ffmpeg's last error lines: they say why a device could not be opened or an input ended
        let errors: Arc<Mutex<VecDeque<String>>> = Arc::default();
        let stderr_reader = child.stderr.take().map(|err| {
            let sink = errors.clone();
            std::thread::spawn(move || {
                for line in lossy_lines(err) {
                    let line = line.trim();
                    if line.is_empty() {
                        continue;
                    }
                    if let Ok(mut q) = sink.lock() {
                        q.push_back(line.to_string());
                        while q.len() > 8 {
                            q.pop_front();
                        }
                    }
                }
            })
        });
        Ok(CaptureSource { child, width, height, nbytes: width * height * 3, t0, errors, stderr_reader })
    }

    /// A file being replayed: it ends for good, while a device or stream may come back.
    pub fn is_file(source: &str) -> bool {
        Path::new(source).is_file()
    }

    /// Stop ffmpeg and return its last error lines.
    pub fn finish(mut self) -> Vec<String> {
        // at the end of its output ffmpeg exits by itself; give it a moment to flush its errors
        for _ in 0..10 {
            if !matches!(self.child.try_wait(), Ok(None)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(h) = self.stderr_reader.take() {
            let _ = h.join();
        }
        self.errors.lock().map(|q| q.iter().cloned().collect()).unwrap_or_default()
    }
}

impl Iterator for CaptureSource {
    type Item = (f64, Frame);

    fn next(&mut self) -> Option<Self::Item> {
        let stdout = self.child.stdout.as_mut()?;
        let mut buf = vec![0u8; self.nbytes];
        let mut got = 0;
        while got < self.nbytes {
            match stdout.read(&mut buf[got..]) {
                Ok(0) => return None,
                Ok(n) => got += n,
                Err(_) => return None,
            }
        }
        Some((self.t0.elapsed().as_secs_f64(), Frame::new(self.width, self.height, buf)))
    }
}

impl Drop for CaptureSource {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Extract one frame at `t` seconds (debug/calibration).
pub fn frame_at(path: &Path, t: f64) -> Result<Frame> {
    let mut src = VideoSource::open(path, 5.0, t, Some(t + 1.0), HwAccel::None, None)?;
    src.next().map(|(_, f)| f).ok_or_else(|| anyhow!("no frame at {t}"))
}

#[cfg(test)]
mod slot_tests {
    use super::slot_time;

    #[test]
    fn slot_time_is_the_frame_the_fps_filter_keeps() {
        // measured with a 30 fps frame-counter clip (see slot_time)
        let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
        assert!(close(slot_time(0.0, 0, 1.0, 30.0), 14.0 / 30.0));
        assert!(close(slot_time(2.0, 3, 1.0, 30.0), 5.0 + 14.0 / 30.0));
        assert!(close(slot_time(0.0, 5, 2.0, 30.0), 2.5 + 7.0 / 30.0));
        assert!(close(slot_time(0.0, 0, 4.0, 30.0), 3.0 / 30.0));
        assert!(close(slot_time(0.0, 1, 4.0, 30.0), 11.0 / 30.0));
        // a seek between two source frames: the frame grid stays on the recording's own times
        assert!(close(slot_time(10.01, 0, 2.0, 30.0), 307.0 / 30.0));
        // unknown source rate: the nominal time
        assert!(close(slot_time(1.0, 2, 2.0, 0.0), 2.0));
        // sampling at the source rate or above: the frame itself
        assert!(close(slot_time(0.0, 7, 30.0, 30.0), 7.0 / 30.0));
    }
}
