//! Where on the stage drawing the player can be: inside the stage outline, plus a margin for the
//! launch platform (drawn behind the spawn marker, partly outside the outline) and the camera-to-player
//! offset at walls. A localisation that puts the player farther out is wrong: a spurious model image
//! far from the play area (a few percent of every model), a map screen, or a mismatch.
//!
//! The outline is what the background around the stage cannot reach without crossing a line of the
//! drawing, like `stage_mask` in tools/stage3d/localize.py.

use crate::frame::Frame;

/// Drawing pixels per grid cell.
const CELL: usize = 4;
/// Darker than this is a line of the drawing.
const LINE: u8 = 160;
/// Accepted distance outside the outline, in 試し打ちライン.
pub const MARGIN_LINES: f64 = 1.5;

pub struct StageBounds {
    w: usize,
    h: usize,
    /// distance (cells) from each cell to the nearest cell inside the outline
    dist: Vec<f32>,
    margin_cells: f32,
}

impl StageBounds {
    /// From a drawing and its content box (stage without title and range table, drawing pixels).
    pub fn from_drawing(drawing: &Frame, content: [f64; 4]) -> StageBounds {
        let (w, h) = (drawing.width.div_ceil(CELL), drawing.height.div_ceil(CELL));
        // a cell is a line when any of its pixels is dark (thin lines survive the reduction)
        let mut line = vec![false; w * h];
        for y in 0..drawing.height {
            for x in 0..drawing.width {
                let p = drawing.px(x, y);
                let g = (p[2] as u32 * 299 + p[1] as u32 * 587 + p[0] as u32 * 114) / 1000;
                if (g as u8) < LINE {
                    line[(y / CELL) * w + x / CELL] = true;
                }
            }
        }
        // close one-cell gaps in the outline
        let mut closed = line.clone();
        for y in 0..h {
            for x in 0..w {
                if line[y * w + x] {
                    for dy in -1i32..=1 {
                        for dx in -1i32..=1 {
                            let (xx, yy) = (x as i32 + dx, y as i32 + dy);
                            if xx >= 0 && yy >= 0 && (xx as usize) < w && (yy as usize) < h {
                                closed[yy as usize * w + xx as usize] = true;
                            }
                        }
                    }
                }
            }
        }
        // flood the background from the border of the content box (widened a little)
        let pad = 30.0 / CELL as f64;
        let x0 = ((content[0] / CELL as f64 - pad).floor().max(0.0)) as usize;
        let y0 = ((content[1] / CELL as f64 - pad).floor().max(0.0)) as usize;
        let x1 = ((content[2] / CELL as f64 + pad).ceil() as usize).min(w - 1);
        let y1 = ((content[3] / CELL as f64 + pad).ceil() as usize).min(h - 1);
        let mut outside = vec![true; w * h];
        for y in y0..=y1 {
            for x in x0..=x1 {
                outside[y * w + x] = false;
            }
        }
        let mut seen = vec![false; w * h];
        let mut stack: Vec<(usize, usize)> = Vec::new();
        for x in x0..=x1 {
            stack.push((x, y0));
            stack.push((x, y1));
        }
        for y in y0..=y1 {
            stack.push((x0, y));
            stack.push((x1, y));
        }
        while let Some((x, y)) = stack.pop() {
            let i = y * w + x;
            if seen[i] || closed[i] {
                continue;
            }
            seen[i] = true;
            outside[i] = true;
            if x > x0 {
                stack.push((x - 1, y));
            }
            if x < x1 {
                stack.push((x + 1, y));
            }
            if y > y0 {
                stack.push((x, y - 1));
            }
            if y < y1 {
                stack.push((x, y + 1));
            }
        }
        // two-pass chamfer distance to the inside (3-4 weights, in cells)
        let big = 1e9f32;
        let mut d: Vec<f32> = outside.iter().map(|&o| if o { big } else { 0.0 }).collect();
        let (a, b) = (1.0f32, std::f32::consts::SQRT_2);
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let mut v = d[i];
                if x > 0 {
                    v = v.min(d[i - 1] + a);
                }
                if y > 0 {
                    v = v.min(d[i - w] + a);
                    if x > 0 {
                        v = v.min(d[i - w - 1] + b);
                    }
                    if x + 1 < w {
                        v = v.min(d[i - w + 1] + b);
                    }
                }
                d[i] = v;
            }
        }
        for y in (0..h).rev() {
            for x in (0..w).rev() {
                let i = y * w + x;
                let mut v = d[i];
                if x + 1 < w {
                    v = v.min(d[i + 1] + a);
                }
                if y + 1 < h {
                    v = v.min(d[i + w] + a);
                    if x + 1 < w {
                        v = v.min(d[i + w + 1] + b);
                    }
                    if x > 0 {
                        v = v.min(d[i + w - 1] + b);
                    }
                }
                d[i] = v;
            }
        }
        let margin_cells = (MARGIN_LINES * super::types::PX_PER_LINE / CELL as f64) as f32;
        StageBounds { w, h, dist: d, margin_cells }
    }

    /// The stage's drawing from data/stage/stages.json.
    pub fn load(stage: &str) -> anyhow::Result<StageBounds> {
        let maps = crate::stagemap::StageMaps::load();
        let m = maps.get(stage).ok_or_else(|| anyhow::anyhow!("no drawing for {stage}"))?;
        let rel = m.file.trim_start_matches("data/").trim_start_matches("data\\");
        let (f, _) = crate::frame::decode_image(&crate::config::read_data(rel).map_err(|e| anyhow::anyhow!("{rel}: {e}"))?)?;
        let content = m.content.unwrap_or([0.0, 0.0, m.width as f64, m.height as f64]);
        Ok(StageBounds::from_drawing(&f, content))
    }

    /// Distance outside the stage outline in drawing pixels (0 inside).
    pub fn outside_px(&self, x: f64, y: f64) -> f64 {
        if !(x.is_finite() && y.is_finite()) || x < 0.0 || y < 0.0 {
            return f64::INFINITY;
        }
        let (cx, cy) = ((x as usize) / CELL, (y as usize) / CELL);
        if cx >= self.w || cy >= self.h {
            return f64::INFINITY;
        }
        self.dist[cy * self.w + cx] as f64 * CELL as f64
    }

    /// The player can be here.
    pub fn contains(&self, x: f64, y: f64) -> bool {
        self.outside_px(x, y) <= self.margin_cells as f64 * CELL as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inside_the_outline_and_within_the_margin() {
        // a 2000x1400 white sheet with a rectangle outline (400..1600, 300..1100) and a wall inside
        let (w, h) = (2000usize, 1400usize);
        let mut f = Frame::new(w, h, vec![255u8; w * h * 3]);
        for x in 400..=1600 {
            for t in 0..3 {
                f.set_px(x, 300 + t, [0, 0, 0]);
                f.set_px(x, 1100 - t, [0, 0, 0]);
            }
        }
        for y in 300..=1100 {
            for t in 0..3 {
                f.set_px(400 + t, y, [0, 0, 0]);
                f.set_px(1600 - t, y, [0, 0, 0]);
            }
        }
        for y in 500..900 {
            f.set_px(1000, y, [0, 0, 0]);
        }
        let b = StageBounds::from_drawing(&f, [380.0, 280.0, 1620.0, 1120.0]);
        assert!(b.contains(800.0, 700.0));
        assert!(b.contains(1200.0, 700.0));
        assert_eq!(b.outside_px(800.0, 700.0), 0.0);
        // 1 line outside the left wall: within the margin; 3 lines out: not
        assert!(b.contains(400.0 - 77.7, 700.0));
        assert!(!b.contains(400.0 - 3.0 * 77.7, 700.0));
        assert!(!b.contains(-5.0, 700.0));
        assert!(!b.contains(f64::NAN, 700.0));
        assert!(!b.contains(5000.0, 700.0));
    }
}
