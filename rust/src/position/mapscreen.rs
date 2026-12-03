//! The in-game map screen (X button, or the map shown while waiting to respawn) is not a gameplay
//! view. Its overlay looks the same in every battle, so map frames that slip into a stage model form
//! a cluster of their own far from the play area, and later map frames localise there with many
//! inliers (カジキ空港 2026-11-10: 17 of 98 ground-truth views landed on 6 map images). Frames showing
//! it are not localised.
//!
//! Two fixed parts are template-matched as in tools/scan_map_open.py, by normalised cross-correlation
//! (OpenCV's TM_CCOEFF_NORMED) within a small search window: the close button at the top left (the X
//! map) and the "スタート地点" button at the bottom (both maps; the respawn map has no close button).
//! On 98,000 model images of 23 stages map screens scored 0.95-0.98 on one of them and gameplay at
//! most 0.76.


use crate::frame::{Frame, Rect};

/// A part counts as shown from this score.
pub const MIN_SCORE: f32 = 0.85;

struct Part {
    w: usize,
    h: usize,
    /// search window in 1280x720 coordinates
    win: Rect,
    /// zero-mean template, row-major
    t: Vec<f32>,
    /// sqrt of the sum of squares of `t`
    norm: f32,
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    // eight independent sums so the loop vectorises
    let mut acc = [0f32; 8];
    let n8 = a.len() / 8 * 8;
    for i in (0..n8).step_by(8) {
        for k in 0..8 {
            acc[k] += a[i + k] * b[i + k];
        }
    }
    let mut s: f32 = acc.iter().sum();
    for i in n8..a.len() {
        s += a[i] * b[i];
    }
    s
}

impl Part {
    fn load(rel: &str, x: i32, y: i32, margin: i32) -> anyhow::Result<Part> {
        let (f, _) = crate::frame::decode_image(&crate::config::read_data(rel).map_err(|e| anyhow::anyhow!("{rel}: {e}"))?)?;
        let g: Vec<f32> = f.gray().into_iter().map(f32::from).collect();
        let mean = g.iter().sum::<f32>() / g.len().max(1) as f32;
        let t: Vec<f32> = g.iter().map(|v| v - mean).collect();
        let norm = t.iter().map(|v| v * v).sum::<f32>().sqrt();
        let (w, h) = (f.width, f.height);
        let win = Rect::new((x - margin).max(0), (y - margin).max(0), (x + w as i32 + margin).min(1280), (y + h as i32 + margin).min(720));
        Ok(Part { w, h, win, t, norm })
    }

    /// Best normalised cross-correlation of the template inside its search window.
    fn score(&self, frame: &Frame) -> f32 {
        let (sx, sy) = (frame.width as f64 / 1280.0, frame.height as f64 / 720.0);
        let (ww, wh) = (self.win.width() as usize, self.win.height() as usize);
        let mut c = frame.crop(self.win.scaled(sx, sy));
        if c.width != ww || c.height != wh {
            c = c.resize(ww, wh);
        }
        if c.width < self.w || c.height < self.h || self.norm <= 1e-6 {
            return 0.0;
        }
        let g: Vec<f32> = c.gray().into_iter().map(f32::from).collect();
        // integral images of I and I^2 for the patch means and variances
        let iw = ww + 1;
        let mut s1 = vec![0f64; iw * (wh + 1)];
        let mut s2 = vec![0f64; iw * (wh + 1)];
        for y in 0..wh {
            let (mut r1, mut r2) = (0f64, 0f64);
            for x in 0..ww {
                let v = g[y * ww + x] as f64;
                r1 += v;
                r2 += v * v;
                s1[(y + 1) * iw + x + 1] = s1[y * iw + x + 1] + r1;
                s2[(y + 1) * iw + x + 1] = s2[y * iw + x + 1] + r2;
            }
        }
        let n = (self.w * self.h) as f64;
        let rect = |s: &[f64], x: usize, y: usize| s[(y + self.h) * iw + x + self.w] - s[y * iw + x + self.w] - s[(y + self.h) * iw + x] + s[y * iw + x];
        let mut best = -1f32;
        for oy in 0..=(wh - self.h) {
            for ox in 0..=(ww - self.w) {
                let sum = rect(&s1, ox, oy);
                let var = rect(&s2, ox, oy) - sum * sum / n;
                if var <= 1e-6 {
                    continue;
                }
                // Σ (I - mean)·T' = Σ I·T' because T' has zero mean
                let mut cross = 0f32;
                for r in 0..self.h {
                    let row = &g[(oy + r) * ww + ox..(oy + r) * ww + ox + self.w];
                    cross += dot(row, &self.t[r * self.w..(r + 1) * self.w]);
                }
                let v = cross / (var.sqrt() as f32 * self.norm);
                if v > best {
                    best = v;
                }
            }
        }
        best.max(0.0)
    }
}

pub struct MapScreen {
    close: Part,
    start: Part,
}

impl MapScreen {
    /// The templates in data/position/templates (cut from 1280x720 frames; the same files and places
    /// as tools/scan_map_open.py).
    pub fn load() -> anyhow::Result<MapScreen> {
        Ok(MapScreen {
            close: Part::load("position/templates/map_close.png", 44, 28, 24)?,
            start: Part::load("position/templates/map_start_button.png", 560, 640, 24)?,
        })
    }

    /// (close button, スタート地点 button) scores.
    pub fn scores(&self, frame: &Frame) -> (f32, f32) {
        (self.close.score(frame), self.start.score(frame))
    }

    /// Either map screen is on screen.
    pub fn shown(&self, frame: &Frame) -> bool {
        self.close.score(frame) >= MIN_SCORE || self.start.score(frame) >= MIN_SCORE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(w: usize, h: usize, seed: u64) -> Frame {
        let mut s = seed;
        let data = (0..w * h * 3)
            .map(|_| {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (s >> 56) as u8
            })
            .collect();
        Frame::new(w, h, data)
    }

    #[test]
    fn finds_the_map_buttons_and_ignores_noise() {
        let Ok(m) = MapScreen::load() else {
            eprintln!("templates missing: skipped");
            return;
        };
        let mut f = noise(1280, 720, 7);
        assert!(!m.shown(&f), "noise taken for a map screen: {:?}", m.scores(&f));
        // paste the start-button template a few pixels off its place
        let dir = crate::config::data_dir().join("position").join("templates");
        let (t, _) = crate::frame::load_image(&dir.join("map_start_button.png")).unwrap();
        for y in 0..t.height {
            for x in 0..t.width {
                f.set_px(560 + 5 + x, 640 - 3 + y, t.px(x, y));
            }
        }
        let (c, s) = m.scores(&f);
        assert!(s > 0.99, "start button score {s}");
        assert!(c < MIN_SCORE, "close button score {c}");
        assert!(m.shown(&f));
        // the same at 1920x1080 (live capture)
        let big = f.resize(1920, 1080);
        assert!(m.shown(&big), "{:?}", m.scores(&big));
    }
}
