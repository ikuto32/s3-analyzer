//! Brightness correction for dimmed video. Some recordings come out with the whole picture scaled
//! down (three of the 75 archived streams: white at 140-200 instead of ~250). Every check that looks
//! for the white HUD text then fails, and those recordings yielded no battles at all. The white
//! level is measured from the frames themselves (the brightest 0.1 % of a frame: nearly every frame
//! shows white HUD text or highlights) and a gain brings it back before any reader sees the frame.
//! Normal video is left untouched.
use std::collections::VecDeque;
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

use crate::frame::Frame;

/// White levels at or above this are left alone: normal captures sit at 245-255, slightly low ones
/// (~235, limited-range video) still read fine.
pub const OK_WHITE: f32 = 238.0;
/// White after correction.
const TARGET_WHITE: f32 = 250.0;
const MAX_GAIN: f32 = 2.2;
/// A frame whose white is below this is blank (black transition, fade): it says nothing.
const MIN_WHITE: f32 = 60.0;
/// Seconds between samples, samples kept (2 minutes), samples needed before they replace the seed.
const SAMPLE_EVERY: f64 = 0.5;
const WINDOW: usize = 240;
const MIN_SAMPLES: usize = 20;
/// The estimate is a high quantile of the per-frame levels, so dark scenes do not pull it down.
const QUANTILE: f64 = 0.8;
/// Gain changes smaller than this are ignored (no flicker between nearly equal gains).
const GAIN_STEP: f32 = 0.03;

/// Luma of the brightest 0.1 % of the frame, on a grid of every 4th pixel and row.
pub fn white_level(f: &Frame) -> f32 {
    let mut hist = [0u32; 256];
    let mut n = 0u32;
    let row = f.width * 3;
    for y in (0..f.height).step_by(4) {
        for p in f.data[y * row..(y + 1) * row].chunks_exact(12) {
            let l = (p[2] as u32 * 77 + p[1] as u32 * 150 + p[0] as u32 * 29) >> 8;
            hist[l.min(255) as usize] += 1;
            n += 1;
        }
    }
    let k = ((n as f64) * 0.001).ceil().max(1.0) as u32;
    let mut acc = 0u32;
    for v in (0..256).rev() {
        acc += hist[v];
        if acc >= k {
            return v as f32;
        }
    }
    0.0
}

/// Gain that brings a measured white level back to normal (1 for normal video).
pub fn gain_for(white: f32) -> f32 {
    if white >= OK_WHITE || white < MIN_WHITE {
        1.0
    } else {
        (TARGET_WHITE / white).min(MAX_GAIN)
    }
}

/// Tracks the white level of a stream and corrects its frames.
#[derive(Clone, Debug)]
pub struct Levels {
    samples: VecDeque<u8>,
    seed: Option<f32>,
    last_t: f64,
    gain: f32,
    lut: [u8; 256],
}

impl Default for Levels {
    fn default() -> Self {
        Levels::new(None)
    }
}

impl Levels {
    /// `seed`: the white level measured beforehand (a whole recording), used until enough frames
    /// have been seen.
    pub fn new(seed: Option<f32>) -> Self {
        let mut l = Levels { samples: VecDeque::with_capacity(WINDOW + 1), seed, last_t: f64::NEG_INFINITY, gain: 1.0, lut: [0; 256] };
        l.set_gain(seed.map_or(1.0, gain_for));
        l
    }

    pub fn gain(&self) -> f32 {
        self.gain
    }

    /// Current white-level estimate.
    pub fn white(&self) -> Option<f32> {
        if self.samples.len() < MIN_SAMPLES {
            return self.seed;
        }
        let mut v: Vec<u8> = self.samples.iter().copied().collect();
        v.sort_unstable();
        Some(v[((v.len() - 1) as f64 * QUANTILE).round() as usize] as f32)
    }

    fn set_gain(&mut self, g: f32) {
        self.gain = g;
        for (i, x) in self.lut.iter_mut().enumerate() {
            *x = (i as f32 * g).round().min(255.0) as u8;
        }
    }

    /// Measure the raw frame now and then, and correct it in place. True when the gain changed.
    pub fn process(&mut self, t: f64, f: &mut Frame) -> bool {
        let mut changed = false;
        // (a time going backwards is a new stream: sample at once)
        if t - self.last_t >= SAMPLE_EVERY || t < self.last_t {
            self.last_t = t;
            let w = white_level(f);
            if w >= MIN_WHITE {
                self.samples.push_back(w as u8);
                if self.samples.len() > WINDOW {
                    self.samples.pop_front();
                }
                if let Some(e) = self.white() {
                    let g = gain_for(e);
                    if (g - self.gain).abs() > GAIN_STEP || ((g == 1.0) != (self.gain == 1.0)) {
                        self.set_gain(g);
                        changed = true;
                    }
                }
            }
        }
        self.apply(f);
        changed
    }

    /// Correct a frame with the current gain.
    pub fn apply(&self, f: &mut Frame) {
        if self.gain != 1.0 {
            for b in f.data.iter_mut() {
                *b = self.lut[*b as usize];
            }
        }
    }
}

/// White level of a recording from the white levels (`white_level`) of frames spread over it (None
/// when too few of them show anything).
pub fn estimate(levels: &[f32]) -> Option<f32> {
    let mut ws: Vec<f32> = levels.iter().copied().filter(|&w| w >= MIN_WHITE).collect();
    if ws.len() < 3 {
        return None;
    }
    ws.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Some(ws[((ws.len() - 1) as f64 * QUANTILE).round() as usize])
}

/// White level of a recording from `n` frames spread over it (None when too few can be read).
#[cfg(not(target_arch = "wasm32"))]
pub fn estimate_file(path: &Path, n: usize) -> Option<f32> {
    let info = crate::ffmpeg::probe(path).ok()?;
    if info.duration <= 0.0 {
        return None;
    }
    let n = n.max(3);
    let ws: Vec<f32> = (0..n)
        .filter_map(|i| {
            let t = info.duration * (0.05 + 0.9 * i as f64 / (n - 1) as f64);
            crate::ffmpeg::frame_at(path, t).ok().map(|f| white_level(&f))
        })
        .collect();
    estimate(&ws)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grey frame with a white patch (the HUD text), all scaled by `k`.
    fn frame(k: f32) -> Frame {
        let (w, h) = (320, 180);
        let mut data = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let v = if (10..30).contains(&y) && (140..180).contains(&x) { 255.0 } else { 60.0 + (x % 50) as f32 };
                let i = (y * w + x) * 3;
                data[i..i + 3].fill((v * k).round() as u8);
            }
        }
        Frame::new(w, h, data)
    }

    #[test]
    fn normal_video_is_untouched() {
        let mut l = Levels::new(None);
        for i in 0..100 {
            let mut f = frame(1.0);
            let before = f.data.clone();
            l.process(i as f64 * 0.5, &mut f);
            assert_eq!(f.data, before);
        }
        assert_eq!(l.gain(), 1.0);
    }

    #[test]
    fn dimmed_video_is_restored() {
        let mut l = Levels::new(None);
        let mut last = frame(0.6);
        for i in 0..40 {
            last = frame(0.6);
            l.process(i as f64 * 0.5, &mut last);
        }
        let w = l.white().unwrap();
        assert!((w - 153.0).abs() <= 2.0, "white {w}");
        assert!(white_level(&last) >= 245.0, "corrected white {}", white_level(&last));
        // the seed corrects from the first frame
        let mut s = Levels::new(Some(153.0));
        let mut f = frame(0.6);
        s.process(0.0, &mut f);
        assert!(white_level(&f) >= 245.0);
    }

    #[test]
    fn blank_frames_do_not_count() {
        let mut l = Levels::new(None);
        for i in 0..100 {
            let mut f = Frame::new(64, 36, vec![5u8; 64 * 36 * 3]);
            l.process(i as f64 * 0.5, &mut f);
        }
        assert_eq!(l.gain(), 1.0);
        assert!(l.white().is_none());
    }
}
