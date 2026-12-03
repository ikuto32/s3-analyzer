//! Recordings in the browser: the file's video track taken apart for WebCodecs (`VideoFile`, the
//! `s3::demux` demuxers over `File.slice`), and what is learnt from a few frames spread over the
//! recording before the analysis starts (`RecordingProbe`: the game's rectangle in a recording of
//! the stream page, the white level of a dimmed recording).

use wasm_bindgen::prelude::*;

use s3::demux::{self, Bytes, Demuxer, Hints, Sample};
use s3::frame::Frame;
use s3::gamearea;

/// The recording's bytes through a JavaScript function `read(offset, length) -> Uint8Array`,
/// synchronous: `FileReaderSync` on `File.slice` in a Web Worker (`fs.readSync` in Node).
struct JsBytes {
    read: js_sys::Function,
    len: u64,
}

impl Bytes for JsBytes {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        let got = self
            .read
            .call2(&JsValue::NULL, &JsValue::from_f64(offset as f64), &JsValue::from_f64(buf.len() as f64))
            .map_err(|e| std::io::Error::other(format!("reading the file failed: {}", e.as_string().or_else(|| js_sys::Error::from(e).message().as_string()).unwrap_or_default())))?;
        let arr = js_sys::Uint8Array::new(&got);
        if arr.length() as usize != buf.len() {
            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "the file ended early (was it changed or moved?)"));
        }
        arr.copy_to(buf);
        Ok(())
    }
}

fn js_err(e: std::io::Error) -> JsError {
    JsError::new(&e.to_string())
}

/// A recording's video track: coded frames in decoding order for a WebCodecs `VideoDecoder`.
#[wasm_bindgen]
pub struct VideoFile {
    d: Box<dyn Demuxer>,
    cur: Option<Sample>,
}

#[wasm_bindgen]
impl VideoFile {
    /// `read(offset, length) -> Uint8Array` (synchronous), the file's length in bytes, and the
    /// index another worker built for this file (`hints_json` of its `VideoFile`, or "").
    #[wasm_bindgen(constructor)]
    pub fn new(read: js_sys::Function, len: f64, hints_json: &str) -> Result<VideoFile, JsError> {
        let hints: Option<Hints> = if hints_json.is_empty() { None } else { serde_json::from_str(hints_json).ok() };
        let d = demux::open(Box::new(JsBytes { read, len: len as u64 }), hints).map_err(js_err)?;
        Ok(VideoFile { d, cur: None })
    }

    /// The track as JSON: `{"container", "codec_name", "codec", "width", "height", "duration",
    /// "fps", "frames"}` (`codec`: the WebCodecs codec string).
    pub fn info_json(&self) -> String {
        serde_json::to_string(self.d.track()).unwrap_or_default()
    }

    /// The decoder's description (H.264 and HEVC: the configuration record), empty when the codec
    /// needs none.
    pub fn description(&self) -> Vec<u8> {
        self.d.track().description.clone()
    }

    /// The index this object had to build by reading through the file ("" when the file has its
    /// own): hand it to the other workers' `VideoFile`s.
    pub fn hints_json(&self) -> String {
        self.d.hints().and_then(|h| serde_json::to_string(&h).ok()).unwrap_or_default()
    }

    /// Continue at the last key frame at or before `t` seconds; returns that frame's time.
    pub fn seek(&mut self, t: f64) -> Result<f64, JsError> {
        self.cur = None;
        self.d.seek(t).map_err(js_err)
    }

    /// Step to the next frame in decoding order; false at the end.
    pub fn next(&mut self) -> Result<bool, JsError> {
        self.cur = self.d.next().map_err(js_err)?;
        Ok(self.cur.is_some())
    }

    /// The current frame's presentation time in seconds.
    pub fn pts(&self) -> f64 {
        self.cur.map_or(f64::NAN, |s| s.pts)
    }

    /// Whether the current frame is a key frame.
    pub fn key(&self) -> bool {
        self.cur.map_or(false, |s| s.key)
    }

    /// The current frame's coded bytes.
    pub fn data(&mut self) -> Result<Vec<u8>, JsError> {
        let Some(s) = self.cur else { return Ok(Vec::new()) };
        self.d.data(&s).map(|b| b.to_vec()).map_err(js_err)
    }

    /// The time of the last key frame at or before `t` (NaN: unknown).
    pub fn key_before(&mut self, t: f64) -> f64 {
        self.d.key_before(t).unwrap_or(f64::NAN)
    }
}

/// The moments (seconds) of a recording of `duration` seconds whose frames a `RecordingProbe`
/// wants (the key frames nearest to them do).
#[wasm_bindgen]
pub fn probe_times(duration: f64) -> Vec<f64> {
    gamearea::sample_times(duration)
}

/// A few frames spread over a recording: where the game is in the picture and how bright the
/// recording is.
#[wasm_bindgen]
pub struct RecordingProbe {
    w: usize,
    h: usize,
    small: Vec<Vec<u8>>,
    full: Vec<Vec<u8>>,
    /// the frames point-sampled (every `step`-th pixel: highlights stay as bright as they are)
    sampled: Vec<Frame>,
    step: usize,
}

#[wasm_bindgen]
impl RecordingProbe {
    #[wasm_bindgen(constructor)]
    pub fn new() -> RecordingProbe {
        RecordingProbe { w: 0, h: 0, small: Vec::new(), full: Vec::new(), sampled: Vec::new(), step: 1 }
    }

    /// Frame number `index` of `probe_times` (RGBA, the video's own size; a frame that could not
    /// be decoded is left out).
    pub fn add(&mut self, index: usize, rgba: &[u8], width: usize, height: usize) {
        if width == 0 || height == 0 || rgba.len() < width * height * 4 {
            return;
        }
        if self.small.is_empty() {
            self.w = width;
            self.h = height;
            self.step = width.div_ceil(1280).max(1);
        }
        if width != self.w || height != self.h {
            return;
        }
        self.small.push(gamearea::small_grey(rgba, width, height));
        if (gamearea::FULL_FROM..gamearea::FULL_TO).contains(&index) {
            self.full.push(gamearea::full_grey(rgba, width, height));
        }
        let (sw, sh) = (width / self.step, height / self.step);
        let mut data = Vec::with_capacity(sw * sh * 3);
        for y in 0..sh {
            for x in 0..sw {
                let i = (y * self.step * width + x * self.step) * 4;
                data.extend_from_slice(&[rgba[i + 2], rgba[i + 1], rgba[i]]);
            }
        }
        self.sampled.push(Frame::new(sw, sh, data));
    }

    /// `{"crop": [x, y, w, h] | null, "white": level | null, "frames": n}`: the game's rectangle in
    /// video pixels (null: the game fills the frame) and the recording's white level inside it
    /// (null: too few frames to tell).
    pub fn result_json(&self) -> String {
        let crop = gamearea::detect(&self.small, &self.full, self.w, self.h);
        let levels: Vec<f32> = self
            .sampled
            .iter()
            .map(|f| match crop {
                Some([x, y, w, h]) => {
                    let s = self.step;
                    let r = s3::frame::Rect::new((x / s) as i32, (y / s) as i32, ((x + w) / s) as i32, ((y + h) / s) as i32);
                    s3::levels::white_level(&f.crop(r))
                }
                None => s3::levels::white_level(f),
            })
            .collect();
        serde_json::json!({ "crop": crop, "white": s3::levels::estimate(&levels), "frames": self.small.len() }).to_string()
    }
}

impl Default for RecordingProbe {
    fn default() -> Self {
        Self::new()
    }
}
