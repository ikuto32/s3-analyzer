//! The overtime label 延長中! of the timer box, told by its shape.
//!
//! In overtime the timer box holds 延長中! in orange letters with a dark outline, and the box fills
//! from the bottom with the colour of the team keeping overtime alive. A full box of a bright
//! colour (yellow, orange, green) is no longer dark, and its letters no longer stand out by colour:
//! the box test (`Detectors::timer_visible`) and the text readers then lose the frame, and with it
//! the kill feed, the splats and the specials of the seconds that decide the battle. What does not
//! change with the fill is the brightness of the letters against their outline. The frame is
//! therefore compared with that pattern on the letters and the two pixels around them only
//! (normalised correlation, so neither the brightness nor the contrast of the recording matters),
//! and the letters have to be warm and bright (they are orange, flashing yellow).
//!
//! The pattern is learnt from analysed recordings: `tools/overtime_label.py` writes
//! `data/models/hud/overtime_label.json`. On the three test recordings every frame with the label
//! scores 0.77 or more and every other frame 0.30 or less (their key frames from end to end).

use serde::Deserialize;

use crate::frame::Frame;

/// A frame shows the label from this score on.
pub const MIN_SCORE: f32 = 0.5;
/// The letters' mean colour: red at least this, and this much over blue.
const MIN_RED: f32 = 160.0;
const MIN_RED_OVER_BLUE: f32 = 110.0;

#[derive(Deserialize)]
struct LabelFile {
    width: usize,
    height: usize,
    /// per pixel of the box: the pattern (zero mean, unit norm over the support), null off it
    pattern: Vec<Vec<Option<f32>>>,
    /// the letters themselves
    core: Vec<Vec<u8>>,
}

#[derive(Clone, Debug)]
pub struct OvertimeLabel {
    pub width: usize,
    pub height: usize,
    /// the support: pixel and the pattern's value there
    cells: Vec<(usize, usize, f32)>,
    /// the letters
    core: Vec<(usize, usize)>,
}

impl OvertimeLabel {
    pub const PATH: &'static str = "models/hud/overtime_label.json";

    /// The learnt pattern (`models/hud/overtime_label.json` in the data folder), if there is one.
    pub fn load() -> Option<Self> {
        Self::from_json(&crate::config::read_data(Self::PATH).ok()?)
    }

    pub fn from_json(bytes: &[u8]) -> Option<Self> {
        let f: LabelFile = serde_json::from_slice(bytes).ok()?;
        let mut cells = Vec::new();
        let mut core = Vec::new();
        for (y, row) in f.pattern.iter().enumerate().take(f.height) {
            for (x, v) in row.iter().enumerate().take(f.width) {
                if let Some(v) = v {
                    cells.push((x, y, *v));
                }
            }
        }
        for (y, row) in f.core.iter().enumerate().take(f.height) {
            for (x, v) in row.iter().enumerate().take(f.width) {
                if *v != 0 {
                    core.push((x, y));
                }
            }
        }
        Self::new(f.width, f.height, cells, core)
    }

    /// A pattern from its cells; the values are brought to zero mean and unit norm.
    pub fn new(width: usize, height: usize, mut cells: Vec<(usize, usize, f32)>, core: Vec<(usize, usize)>) -> Option<Self> {
        if width < 8 || height < 8 || cells.len() < 16 || core.is_empty() {
            return None;
        }
        if cells.iter().any(|c| c.0 >= width || c.1 >= height) || core.iter().any(|c| c.0 >= width || c.1 >= height) {
            return None;
        }
        let mean = cells.iter().map(|c| c.2).sum::<f32>() / cells.len() as f32;
        let norm = cells.iter().map(|c| (c.2 - mean) * (c.2 - mean)).sum::<f32>().sqrt();
        if norm < 1e-6 {
            return None;
        }
        for c in &mut cells {
            c.2 = (c.2 - mean) / norm;
        }
        Some(OvertimeLabel { width, height, cells, core })
    }

    /// How well the timer box (BGR, of any size) matches the label: the normalised correlation of
    /// its brightness with the pattern, the best over shifts of one pixel (a capture that is off
    /// by a pixel). 0 when the letters' place is not warm and bright.
    pub fn score(&self, timer_box: &Frame) -> f32 {
        if timer_box.is_empty() {
            return 0.0;
        }
        let resized;
        let b = if timer_box.width == self.width && timer_box.height == self.height {
            timer_box
        } else {
            resized = timer_box.resize(self.width, self.height);
            &resized
        };
        // the letters' colour
        let (mut red, mut blue) = (0f32, 0f32);
        for &(x, y) in &self.core {
            let p = b.px(x, y);
            blue += p[0] as f32;
            red += p[2] as f32;
        }
        let n = self.core.len() as f32;
        if red / n < MIN_RED || (red - blue) / n < MIN_RED_OVER_BLUE {
            return 0.0;
        }
        let luma: Vec<f32> = b.data.chunks_exact(3).map(|p| 0.114 * p[0] as f32 + 0.587 * p[1] as f32 + 0.299 * p[2] as f32).collect();
        let (w, h) = (self.width as i32, self.height as i32);
        let mut best = -1f32;
        for dy in -1i32..=1 {
            for dx in -1i32..=1 {
                let (mut sum, mut sq, mut dot) = (0f32, 0f32, 0f32);
                for &(x, y, t) in &self.cells {
                    let xx = (x as i32 + dx).clamp(0, w - 1) as usize;
                    let yy = (y as i32 + dy).clamp(0, h - 1) as usize;
                    let v = luma[yy * self.width + xx];
                    sum += v;
                    sq += v * v;
                    dot += t * v;
                }
                let m = self.cells.len() as f32;
                let var = sq - sum * sum / m;
                // a flat picture (deviation under two grey levels) matches nothing
                if var > 4.0 * m {
                    best = best.max(dot / var.sqrt());
                }
            }
        }
        best.max(0.0)
    }

    pub fn shown(&self, timer_box: &Frame) -> bool {
        self.score(timer_box) >= MIN_SCORE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 100;
    const H: usize = 40;

    /// Letters of a made-up label: three upright bars and a crossbar.
    fn letter(x: usize, y: usize) -> bool {
        let bar = |x0: usize| (x0..x0 + 6).contains(&x) && (8..32).contains(&y);
        bar(20) || bar(45) || bar(70) || ((20..76).contains(&x) && (18..22).contains(&y))
    }

    fn near_letter(x: usize, y: usize) -> bool {
        (-2i32..=2).any(|dy| (-2i32..=2).any(|dx| {
            let (xx, yy) = (x as i32 + dx, y as i32 + dy);
            xx >= 0 && yy >= 0 && letter(xx as usize, yy as usize)
        }))
    }

    fn model() -> OvertimeLabel {
        let mut cells = Vec::new();
        let mut core = Vec::new();
        for y in 0..H {
            for x in 0..W {
                if letter(x, y) {
                    cells.push((x, y, 1.0));
                    core.push((x, y));
                } else if near_letter(x, y) {
                    cells.push((x, y, -1.0));
                }
            }
        }
        OvertimeLabel::new(W, H, cells, core).unwrap()
    }

    /// The box with the label: letters in `ink`, their outline dark, the rest filled with `fill`
    /// from the row `level` down and black above (BGR).
    fn boxed(ink: [u8; 3], fill: [u8; 3], level: usize, shift: (i32, i32)) -> Frame {
        let mut f = Frame::zeros(W, H);
        for y in 0..H {
            for x in 0..W {
                let (sx, sy) = (x as i32 - shift.0, y as i32 - shift.1);
                let inside = sx >= 0 && sy >= 0;
                let p = if inside && letter(sx as usize, sy as usize) {
                    ink
                } else if inside && near_letter(sx as usize, sy as usize) {
                    [20, 15, 30]
                } else if y >= level {
                    fill
                } else {
                    [0, 0, 0]
                };
                let i = (y * W + x) * 3;
                f.data[i..i + 3].copy_from_slice(&p);
            }
        }
        f
    }

    const ORANGE: [u8; 3] = [30, 110, 240];
    const FLASH: [u8; 3] = [55, 207, 222];

    #[test]
    fn the_label_is_found_on_any_fill() {
        let m = model();
        // an empty box, and boxes full of yellow, mustard, green, blue, magenta and red-orange
        for fill in [[0u8, 0, 0], [104, 185, 196], [33, 149, 208], [60, 200, 150], [189, 85, 33], [140, 60, 220], [40, 90, 235]] {
            for level in [0usize, 14, 40] {
                assert!(m.score(&boxed(ORANGE, fill, level, (0, 0))) > 0.9, "fill {fill:?} from row {level}");
            }
        }
        // the letters flash yellow about once a second
        assert!(m.shown(&boxed(FLASH, [104, 185, 196], 0, (0, 0))));
        // a capture off by one pixel, and a frame of another size
        assert!(m.shown(&boxed(ORANGE, [104, 185, 196], 0, (1, -1))));
        assert!(m.shown(&boxed(ORANGE, [33, 149, 208], 6, (0, 0)).resize(150, 60)));
        assert!(m.shown(&boxed(ORANGE, [33, 149, 208], 6, (0, 0)).resize(50, 20)));
    }

    #[test]
    fn other_pictures_in_the_box_are_not_the_label() {
        let m = model();
        // a box full of team ink without the label (orange ink included), and an empty box
        for fill in [[33u8, 149, 208], [30, 110, 240], [104, 185, 196], [0, 0, 0]] {
            let mut f = Frame::zeros(W, H);
            for p in f.data.chunks_exact_mut(3) {
                p.copy_from_slice(&fill);
            }
            assert_eq!(m.score(&f), 0.0, "fill {fill:?}");
        }
        // the clock: white digits on the dark box
        assert_eq!(m.score(&boxed([255, 255, 255], [0, 0, 0], 40, (0, 0))), 0.0);
        // orange letters elsewhere in the box (another text, half a box away)
        assert!(!m.shown(&boxed(ORANGE, [0, 0, 0], 40, (12, 0))));
        // an orange picture with stripes that have nothing to do with the letters
        let mut f = Frame::zeros(W, H);
        for y in 0..H {
            for x in 0..W {
                let p = if (x + 2 * y) % 9 < 4 { [30u8, 110, 240] } else { [20, 60, 200] };
                let i = (y * W + x) * 3;
                f.data[i..i + 3].copy_from_slice(&p);
            }
        }
        assert!(!m.shown(&f));
        assert_eq!(m.score(&Frame::zeros(0, 0)), 0.0);
    }

    #[test]
    fn a_pattern_needs_cells_inside_the_box() {
        assert!(OvertimeLabel::new(W, H, vec![(0, 0, 1.0); 4], vec![(0, 0)]).is_none());
        assert!(OvertimeLabel::new(W, H, (0..32).map(|i| (i, 0, 1.0)).collect(), vec![(0, 0)]).is_none(), "a flat pattern");
        assert!(OvertimeLabel::new(W, H, (0..32).map(|i| (i + 90, 0, i as f32)).collect(), vec![(0, 0)]).is_none(), "cells outside");
        let json = br#"{"width":8,"height":8,"pattern":[[1,1,1,1,-1,-1,-1,-1],[1,1,1,1,-1,-1,-1,-1],[null,null,null,null,null,null,null,null]],"core":[[1,1,1,1,0,0,0,0]]}"#;
        let m = OvertimeLabel::from_json(json).unwrap();
        assert_eq!((m.cells.len(), m.core.len()), (16, 4));
        assert!(OvertimeLabel::from_json(b"{}").is_none());
    }
}
