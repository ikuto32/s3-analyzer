//! Where the game is in a recording's picture, and how bright the recording is.
//!
//! A recording of the stream page (the OBS output) shows the game in one panel with the data
//! panels around it: the analysis cuts out the game's rectangle. The game moves all the time, the
//! panels around it hardly: the moving part of a couple of dozen frames spread over the recording,
//! fitted to 16:9, its edges then found on full-size frames where the picture stops moving
//! (brightness gradients locked onto a neighbouring panel's border instead).
//!
//! The frames come from whoever decodes: ffmpeg natively (`library`), WebCodecs in the browser
//! (`rust/wasm`, key frames only: any frames spread over the recording do).

/// Size of the small grey frames the moving part is found on.
pub const SMALL_W: usize = 320;
pub const SMALL_H: usize = 180;
/// Frames to sample over the recording, and which of them are also wanted at full size.
pub const SAMPLES: usize = 24;
pub const FULL_FROM: usize = 2;
pub const FULL_TO: usize = 10;

/// The moments (seconds) of a recording of `duration` seconds to take the frames at.
pub fn sample_times(duration: f64) -> Vec<f64> {
    (0..SAMPLES).map(|k| duration * (0.08 + 0.84 * k as f64 / (SAMPLES - 1) as f64)).collect()
}

/// How much each pixel changes from one sampled frame to the next (0..255).
fn activity(frames: &[Vec<u8>], n: usize) -> Vec<f32> {
    let mut a = vec![0f32; n];
    if frames.len() < 2 {
        return a;
    }
    for w in frames.windows(2) {
        for i in 0..n {
            a[i] += (w[0][i] as f32 - w[1][i] as f32).abs();
        }
    }
    let k = 1.0 / (frames.len() - 1) as f32;
    a.iter_mut().for_each(|v| *v *= k);
    a
}

/// Where activity `vals` (at positions first, first+1, ...) steps from moving to still: the position
/// whose `k` neighbours before and after differ most that way (`inside_before`: the moving side
/// comes first, a right or bottom edge; the result is then the first position outside).
fn step_edge(vals: &[f64], first: usize, inside_before: bool, k: usize) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    if vals.len() < 2 * k {
        return None;
    }
    for i in k..=vals.len() - k {
        let before = vals[i - k..i].iter().sum::<f64>() / k as f64;
        let after = vals[i..i + k].iter().sum::<f64>() / k as f64;
        let s = if inside_before { before - after } else { after - before };
        if best.map_or(true, |(_, b)| s > b) {
            best = Some((first + i, s));
        }
    }
    best.filter(|(_, s)| *s > 0.5).map(|(p, _)| p)
}

/// The longest run of `true` in `v`: (start, end exclusive).
fn longest_run(v: &[bool]) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    let mut i = 0;
    while i < v.len() {
        if v[i] {
            let s = i;
            while i < v.len() && v[i] {
                i += 1;
            }
            if best.map_or(true, |(a, b)| i - s > b - a) {
                best = Some((s, i));
            }
        } else {
            i += 1;
        }
    }
    best
}

/// The game's rectangle (x, y, w, h in video pixels) when the recording shows it in a part of the
/// picture, None when the game fills the frame. `small`: grey frames of `SMALL_W` x `SMALL_H`
/// (the whole picture scaled down by area) spread over the recording; `full`: a few of them as grey
/// frames of the video's own size `vw` x `vh` (fewer than 3: the edges stay as the small frames
/// place them).
pub fn detect(small: &[Vec<u8>], full: &[Vec<u8>], vw: usize, vh: usize) -> Option<[usize; 4]> {
    let (w, h) = (SMALL_W, SMALL_H);
    if vw < 320 || vh < 180 || small.len() < 8 || small.iter().any(|f| f.len() != w * h) {
        return None;
    }
    let act = activity(small, w * h);
    let mut sorted: Vec<f32> = act.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let hi = sorted[sorted.len() * 95 / 100].max(1.0);
    let on: Vec<bool> = act.iter().map(|&v| v > hi * 0.15).collect();
    let col_on: Vec<bool> = (0..w).map(|x| (0..h).filter(|&y| on[y * w + x]).count() as f32 > h as f32 * 0.25).collect();
    let row_on: Vec<bool> = (0..h).map(|y| (0..w).filter(|&x| on[y * w + x]).count() as f32 > w as f32 * 0.25).collect();
    let (x0, x1) = longest_run(&col_on)?;
    let (y0, y1) = longest_run(&row_on)?;
    let (bw, bh) = (x1 - x0, y1 - y0);
    // the game fills the frame (or nearly: black bars of a 16:9 game in another shape count as frame)
    if bw as f32 >= w as f32 * 0.95 && bh as f32 >= h as f32 * 0.95 {
        return None;
    }
    if (bw as f32) < w as f32 * 0.3 {
        return None;
    }
    // in video pixels, then 16:9 from the width (the game's panel is as wide as it is shown)
    let sx = vw as f64 / w as f64;
    let sy = vh as f64 / h as f64;
    let (mut gx, mut gy, mut gw) = (x0 as f64 * sx, y0 as f64 * sy, bw as f64 * sx);
    let mut gh = gw * 9.0 / 16.0;
    if (gh - bh as f64 * sy).abs() > 0.08 * gh {
        // the moving part is not 16:9: fit the height instead
        gh = bh as f64 * sy;
        gw = gh * 16.0 / 9.0;
    }
    // sharpen the edges on full-size frames: where the picture stops moving (a panel's border or its
    // text next to the game is a sharper edge than the game's own, but it hardly changes)
    let full: Vec<&Vec<u8>> = full.iter().filter(|f| f.len() == vw * vh).collect();
    if full.len() >= 3 {
        let pairs = full.len() - 1;
        let moving = |x: usize, y: usize| -> f64 { (0..pairs).map(|k| (full[k][y * vw + x] as f64 - full[k + 1][y * vw + x] as f64).abs()).sum::<f64>() / pairs as f64 };
        // activity of the columns (rows) around `c`, over the middle of the game's other side
        let cols = |c: f64, span: f64| -> (usize, Vec<f64>) {
            let r = (span * 0.03).max(8.0);
            let a = (c - r).max(0.0) as usize;
            let b = ((c + r) as usize).min(vw);
            let (y0, y1) = ((gy + gh * 0.1) as usize, ((gy + gh * 0.9) as usize).min(vh));
            (a, (a..b).map(|x| (y0..y1).step_by(3).map(|y| moving(x, y)).sum::<f64>() / ((y1 - y0) / 3).max(1) as f64).collect())
        };
        let rows = |c: f64, span: f64| -> (usize, Vec<f64>) {
            let r = (span * 0.03).max(8.0);
            let a = (c - r).max(0.0) as usize;
            let b = ((c + r) as usize).min(vh);
            let (x0, x1) = ((gx + gw * 0.1) as usize, ((gx + gw * 0.9) as usize).min(vw));
            (a, (a..b).map(|y| (x0..x1).step_by(3).map(|x| moving(x, y)).sum::<f64>() / ((x1 - x0) / 3).max(1) as f64).collect())
        };
        let l = if gx < 2.0 {
            Some(0)
        } else {
            let (a, v) = cols(gx, gw);
            step_edge(&v, a, false, 4)
        };
        let r = if gx + gw > vw as f64 - 2.0 {
            Some(vw)
        } else {
            let (a, v) = cols(gx + gw, gw);
            step_edge(&v, a, true, 4)
        };
        let t = if gy < 2.0 {
            Some(0)
        } else {
            let (a, v) = rows(gy, gh);
            step_edge(&v, a, false, 4)
        };
        let b = if gy + gh > vh as f64 - 2.0 {
            Some(vh)
        } else {
            let (a, v) = rows(gy + gh, gh);
            step_edge(&v, a, true, 4)
        };
        if let (Some(l), Some(r)) = (l, r) {
            gx = l as f64;
            gw = (r - l) as f64;
        }
        if let (Some(t), Some(b)) = (t, b) {
            gy = t as f64;
            gh = (b - t) as f64;
        }
        // the game is 16:9: the size width and height agree on, or the width's when they do not (a
        // panel under the game moves more than one beside it)
        if (gh - gw * 9.0 / 16.0).abs() <= 6.0 {
            gw = (gw + gh * 16.0 / 9.0) / 2.0;
        }
        gh = gw * 9.0 / 16.0;
    }
    let even = |v: f64| ((v / 2.0).round() * 2.0).max(0.0) as usize;
    let (x, y) = (gx.round().max(0.0) as usize, gy.round().max(0.0) as usize);
    if x >= vw || y >= vh {
        return None;
    }
    let cw = even(gw).min(vw - x) & !1;
    let ch = even(gh).min(vh - y) & !1;
    if cw < 320 || ch < 180 {
        return None;
    }
    Some([x, y, cw, ch])
}

/// An RGBA picture (`w` x `h`) as a grey frame of `SMALL_W` x `SMALL_H`, every pixel the mean of
/// the area it covers.
pub fn small_grey(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; SMALL_W * SMALL_H];
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return out;
    }
    for oy in 0..SMALL_H {
        let y0 = oy * h / SMALL_H;
        let y1 = ((oy + 1) * h / SMALL_H).max(y0 + 1).min(h);
        for ox in 0..SMALL_W {
            let x0 = ox * w / SMALL_W;
            let x1 = ((ox + 1) * w / SMALL_W).max(x0 + 1).min(w);
            let mut sum = 0u32;
            for y in y0..y1 {
                let row = &rgba[(y * w + x0) * 4..(y * w + x1) * 4];
                for p in row.chunks_exact(4) {
                    sum += (p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8;
                }
            }
            out[oy * SMALL_W + ox] = (sum / ((y1 - y0) * (x1 - x0)) as u32) as u8;
        }
    }
    out
}

/// An RGBA picture as a grey frame of its own size.
pub fn full_grey(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    rgba.chunks_exact(4).take(w * h).map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs() {
        assert_eq!(longest_run(&[false, true, true, false, true]), Some((1, 3)));
        assert_eq!(longest_run(&[false, false]), None);
    }

    #[test]
    fn edges_where_the_picture_stops_moving() {
        // moving (20) up to position 110, still (1) from there, a sharp still border at 116
        let v: Vec<f64> = (100..130).map(|p| if p < 110 { 20.0 } else if p == 116 { 3.0 } else { 1.0 }).collect();
        assert_eq!(step_edge(&v, 100, true, 4), Some(110));
        // a left edge: still before 105, moving from there
        let v: Vec<f64> = (100..130).map(|p| if p < 105 { 1.0 } else { 15.0 }).collect();
        assert_eq!(step_edge(&v, 100, false, 4), Some(105));
        // nothing changes: no edge
        assert_eq!(step_edge(&[2.0; 20], 0, true, 4), None);
    }

    /// Frames of a 1920x1080 stream layout: the game moves in `game` (x, y, w, h), the rest is still
    /// apart from a little noise in a panel.
    fn layout_frames(game: [usize; 4], n: usize) -> Vec<Vec<u8>> {
        let (vw, vh) = (1920usize, 1080usize);
        let mut seed = 12345u32;
        let mut rnd = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        };
        (0..n)
            .map(|k| {
                let mut f = vec![0u8; vw * vh * 4];
                for y in 0..vh {
                    for x in 0..vw {
                        let inside = x >= game[0] && x < game[0] + game[2] && y >= game[1] && y < game[1] + game[3];
                        let v = if inside {
                            // blocks that change from frame to frame
                            let b = ((x / 16) * 31 + (y / 16) * 17 + k * 7919) % 251;
                            (b as u8).wrapping_mul(37) ^ rnd() >> 3
                        } else if y > 900 && x < 400 {
                            // a panel with a number that changes slightly
                            40 + (k % 3) as u8
                        } else {
                            30
                        };
                        let i = (y * vw + x) * 4;
                        f[i] = v;
                        f[i + 1] = v;
                        f[i + 2] = v;
                        f[i + 3] = 255;
                    }
                }
                f
            })
            .collect()
    }

    #[test]
    fn the_game_panel_of_a_stream_layout() {
        let game = [0usize, 0, 1440, 810];
        let frames = layout_frames(game, 12);
        let small: Vec<Vec<u8>> = frames.iter().map(|f| small_grey(f, 1920, 1080)).collect();
        let full: Vec<Vec<u8>> = frames[2..10].iter().map(|f| full_grey(f, 1920, 1080)).collect();
        assert_eq!(detect(&small, &full, 1920, 1080), Some(game));
        // without full-size frames the box is as coarse as the small frames (6 px a cell)
        let coarse = detect(&small, &[], 1920, 1080).unwrap();
        assert!((coarse[2] as i32 - 1440).abs() <= 12 && (coarse[3] as i32 - 810).abs() <= 12, "{coarse:?}");
    }

    #[test]
    fn a_game_that_fills_the_frame_is_left_alone() {
        let frames = layout_frames([0, 0, 1920, 1080], 10);
        let small: Vec<Vec<u8>> = frames.iter().map(|f| small_grey(f, 1920, 1080)).collect();
        assert_eq!(detect(&small, &[], 1920, 1080), None);
        // too few frames to tell
        assert_eq!(detect(&small[..4], &[], 1920, 1080), None);
    }

    #[test]
    fn sample_moments() {
        let t = sample_times(1000.0);
        assert_eq!(t.len(), SAMPLES);
        assert!((t[0] - 80.0).abs() < 1e-9 && (t[SAMPLES - 1] - 920.0).abs() < 1e-9);
    }
}
