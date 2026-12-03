//! What the picture itself says of the player's state, beside the HUD: the damage overlay. When the
//! player is hit, the edges of the screen fill with dark blotches of the opponents' ink colour; the
//! more damage, the more of the edge they cover, and they fade as the player recovers. A splat
//! without any overlay before it came in one blow (or faster than the player could react).
//!
//! The measure is the share of an edge ring (left and right edges, the bottom strip; the top holds
//! the HUD's icons in both teams' colours) covered by dark pixels of the opponents' hue, minus the
//! same share in the middle of the screen: opponents' ink in shadow on the ground or walls is as
//! common in the middle as at the edges, the overlay is not. Measured on the frames of the three
//! test recordings: calm frames (after a respawn) stay at or under 0.03; frames of a fight lost
//! reach 0.1 to 0.4.

use crate::frame::{bgr_to_hsv, whiteness, Frame};

/// Pixels of the opponents' hue: within this many hue steps (OpenCV's 0-180 scale).
const HUE_NEAR: i32 = 12;
/// Dark: under this share of the opponents' ink brightness, and not black.
const DARK_OF_INK: f32 = 0.6;

/// The ring and the middle, as shares of the frame (x0, y0, x1, y1).
const RING: [[f32; 4]; 3] = [
    // left edge (under the map button, above the signal labels' row)
    [0.0, 60.0 / 360.0, 40.0 / 640.0, 330.0 / 360.0],
    // right edge (under the special gauge)
    [600.0 / 640.0, 80.0 / 360.0, 1.0, 330.0 / 360.0],
    // bottom strip (between the signal labels and the corner)
    [120.0 / 640.0, 332.0 / 360.0, 520.0 / 640.0, 1.0],
];
const MIDDLE: [f32; 4] = [160.0 / 640.0, 90.0 / 360.0, 480.0 / 640.0, 270.0 / 360.0];

/// Every `step`-th pixel of a box (step chosen for about 640 px across).
fn share(f: &Frame, b: [f32; 4], pred: &impl Fn([u8; 3]) -> bool) -> (usize, usize) {
    let step = (f.width / 640).max(1) * 2;
    let (x0, y0) = ((b[0] * f.width as f32) as usize, (b[1] * f.height as f32) as usize);
    let (x1, y1) = (((b[2] * f.width as f32) as usize).min(f.width), ((b[3] * f.height as f32) as usize).min(f.height));
    let (mut hit, mut n) = (0, 0);
    let mut y = y0;
    while y < y1 {
        let mut x = x0;
        while x < x1 {
            n += 1;
            if pred(f.px(x, y)) {
                hit += 1;
            }
            x += step;
        }
        y += step;
    }
    (hit, n)
}

/// The damage overlay's strength on a frame (0-100), given the opponents' ink colour (BGR, as read
/// on their icons). None without the colour.
pub fn hurt(f: &Frame, enemy_bgr: Option<[u8; 3]>) -> Option<u8> {
    let e = enemy_bgr?;
    if f.width < 64 || f.height < 36 {
        return None;
    }
    let [eh, es, ev] = bgr_to_hsv(e);
    if es < 40 || ev < 40 {
        // (a grey or black reading of the colour: no hue to look for)
        return None;
    }
    let dark_max = ev as f32 * DARK_OF_INK;
    let pred = |p: [u8; 3]| {
        let [h, s, v] = bgr_to_hsv(p);
        let dh = (h as i32 - eh as i32).abs();
        let dh = dh.min(180 - dh);
        dh <= HUE_NEAR && s > 60 && v > 15 && (v as f32) < dark_max
    };
    let (mut hit, mut n) = (0, 0);
    for b in RING {
        let (h, k) = share(f, b, &pred);
        hit += h;
        n += k;
    }
    let (mh, mn) = share(f, MIDDLE, &pred);
    let ring = hit as f32 / n.max(1) as f32;
    let middle = mh as f32 / mn.max(1) as f32;
    Some(((ring - middle).max(0.0) * 100.0).round().min(100.0) as u8)
}

/// The 「やられた!」 signal the player sent: after a splat, Up on the D-pad sends 「やられた！」 to the
/// teammates, and the player's own screen shows the text in white with a dark outline near the
/// bottom middle while the camera follows the splatter. The best normalised correlation (0-100) of
/// the frame's whiteness with the text's template (`crate::hud_templates::OUCH`) over where it is
/// drawn: anywhere from x `OUCH_X0` to `OUCH_X1` at about the height `OUCH_Y`. A window whose
/// whiteness hardly varies (a flat patch: its correlation is noise) does not count. Over the
/// readings of the 10 s after each of the 832 splats of the test recordings, the deaths that
/// showed the text score 49-99 (nine in ten over 70; under 60 only where it fades or is half
/// covered); the others 46 and less: the kill message 「〇〇をたおした!」 shown in the same place, the
/// teammates' 「ナイス!」, the player's own 「カモン!」 sent just before the splat.
pub fn ouch_signal(f: &Frame) -> u8 {
    use crate::hud_templates::{OUCH, OUCH_H, OUCH_W, OUCH_X0, OUCH_X1, OUCH_Y};
    if f.width < 64 || f.height < 36 {
        return 0;
    }
    let (sx, sy) = (f.width as f32 / 1280.0, f.height as f32 / 720.0);
    // the region at half resolution of a 1280x720 frame: the text's span across, and OUCH_SHIFT
    // rows above and below its height
    let rw = (OUCH_X1 - OUCH_X0) / 2;
    let rh = OUCH_H + 2 * OUCH_SHIFT;
    let (x0, y0) = (OUCH_X0 as f32 / 2.0, OUCH_Y as f32 / 2.0 - OUCH_SHIFT as f32);
    let mut region = vec![0f32; rw * rh];
    for y in 0..rh {
        for x in 0..rw {
            let mut acc = 0.0;
            for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                let px = (((x0 + x as f32) * 2.0 + dx + 0.5) * sx) as usize;
                let py = (((y0 + y as f32) * 2.0 + dy + 0.5) * sy) as usize;
                acc += whiteness(f.px(px.min(f.width - 1), py.min(f.height - 1)));
            }
            region[y * rw + x] = acc / 4.0;
        }
    }
    // each window's mean and spread from running sums over the region (a window is the
    // template's size), the dot product with the template's deviations
    let n = (OUCH_W * OUCH_H) as f32;
    let tmean = OUCH.iter().map(|&v| v as f32).sum::<f32>() / n;
    let tz: Vec<f32> = OUCH.iter().map(|&v| v as f32 - tmean).collect();
    let tnorm = tz.iter().map(|v| v * v).sum::<f32>().sqrt();
    if tnorm <= 0.0 {
        return 0;
    }
    let iw = rw + 1;
    let mut s1 = vec![0f64; (rh + 1) * iw];
    let mut s2 = vec![0f64; (rh + 1) * iw];
    for y in 0..rh {
        let (mut a, mut b) = (0f64, 0f64);
        for x in 0..rw {
            let v = region[y * rw + x] as f64;
            a += v;
            b += v * v;
            s1[(y + 1) * iw + x + 1] = s1[y * iw + x + 1] + a;
            s2[(y + 1) * iw + x + 1] = s2[y * iw + x + 1] + b;
        }
    }
    let sum = |s: &[f64], x: usize, y: usize| s[(y + OUCH_H) * iw + x + OUCH_W] - s[y * iw + x + OUCH_W] - s[(y + OUCH_H) * iw + x] + s[y * iw + x];
    let mut best = 0.0f32;
    for oy in 0..=(rh - OUCH_H) {
        for ox in 0..=(rw - OUCH_W) {
            let (a, b) = (sum(&s1, ox, oy), sum(&s2, ox, oy));
            let var = b - a * a / n as f64;
            if var < OUCH_MIN_STD * OUCH_MIN_STD * n as f64 {
                continue;
            }
            // (the template's deviations sum to 0: the window's mean drops out of the dot product)
            let mut dot = 0.0f32;
            for y in 0..OUCH_H {
                let row = &region[(oy + y) * rw + ox..(oy + y) * rw + ox + OUCH_W];
                let t = &tz[y * OUCH_W..(y + 1) * OUCH_W];
                for x in 0..OUCH_W {
                    dot += row[x] * t[x];
                }
            }
            best = best.max(dot / ((var as f32).sqrt() * tnorm));
        }
    }
    (best.max(0.0) * 100.0).round().min(100.0) as u8
}

/// How far up or down from `OUCH_Y` the signal's text is looked for (half-resolution rows).
const OUCH_SHIFT: usize = 4;
/// A window whose whiteness spreads less than this (standard deviation) is a flat patch.
const OUCH_MIN_STD: f64 = 20.0;

/// How far the low-ink warning's position moves (the box pops in): half-resolution steps either way.
const LOW_INK_SHIFT: i32 = 6;

/// The low-ink warning 「インク不足！」 on a frame: the best normalised correlation (0-100) of the
/// frame's whiteness with the warning's template (`crate::hud_templates::LOW_INK`) around its place.
/// The warning's frames in the test recordings score 82-97; frames without it 53 or less.
pub fn low_ink(f: &Frame) -> u8 {
    use crate::hud_templates::{LOW_INK, LOW_INK_H, LOW_INK_W, LOW_INK_X, LOW_INK_Y};
    if f.width < 64 || f.height < 36 {
        return 0;
    }
    let (sx, sy) = (f.width as f32 / 1280.0, f.height as f32 / 720.0);
    // the region at half resolution of a 1280x720 frame: the template's place and the shifts around it
    let (rw, rh) = (LOW_INK_W + 2 * LOW_INK_SHIFT as usize, LOW_INK_H + 2 * LOW_INK_SHIFT as usize);
    let (x0, y0) = (LOW_INK_X as f32 / 2.0 - LOW_INK_SHIFT as f32, LOW_INK_Y as f32 / 2.0 - LOW_INK_SHIFT as f32);
    let mut region = vec![0f32; rw * rh];
    for y in 0..rh {
        for x in 0..rw {
            // the mean of the 2x2 block of the 1280x720 frame, sampled on this frame
            let mut acc = 0.0;
            for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                let px = (((x0 + x as f32) * 2.0 + dx + 0.5) * sx) as usize;
                let py = (((y0 + y as f32) * 2.0 + dy + 0.5) * sy) as usize;
                acc += whiteness(f.px(px.min(f.width - 1), py.min(f.height - 1)));
            }
            region[y * rw + x] = acc / 4.0;
        }
    }
    let n = (LOW_INK_W * LOW_INK_H) as f32;
    let tmean = LOW_INK.iter().map(|&v| v as f32).sum::<f32>() / n;
    let tz: Vec<f32> = LOW_INK.iter().map(|&v| v as f32 - tmean).collect();
    let tnorm = tz.iter().map(|v| v * v).sum::<f32>().sqrt();
    let shifts = (2 * LOW_INK_SHIFT) as usize + 1;
    let mut best = 0.0f32;
    for oy in 0..shifts {
        // the shifts of a row four at a time (each one's sums in the plain order), the rest one by one
        let mut ox = 0;
        while ox < shifts {
            let k = if ox + 4 <= shifts { 4 } else { 1 };
            let (dot, norm) = if k == 4 { low_ink_fit4(&region, rw, ox, oy, &tz, n) } else { low_ink_fit(&region, rw, ox, oy, &tz, n) };
            for l in 0..k {
                if norm[l] > 0.0 && tnorm > 0.0 {
                    best = best.max(dot[l] / (norm[l].sqrt() * tnorm));
                }
            }
            ox += k;
        }
    }
    (best.max(0.0) * 100.0).round() as u8
}

/// The low-ink template's dot product with the region at shift (`ox`, `oy`) after removing the
/// window's mean, and the window's sum of squares (`[value, unused...]`).
fn low_ink_fit(region: &[f32], rw: usize, ox: usize, oy: usize, tz: &[f32], n: f32) -> ([f32; 4], [f32; 4]) {
    use crate::hud_templates::{LOW_INK_H, LOW_INK_W};
    let at = |x: usize, y: usize| region[(oy + y) * rw + ox + x];
    let mut mean = 0.0;
    for y in 0..LOW_INK_H {
        for x in 0..LOW_INK_W {
            mean += at(x, y);
        }
    }
    mean /= n;
    let (mut dot, mut norm) = (0.0, 0.0);
    for y in 0..LOW_INK_H {
        for x in 0..LOW_INK_W {
            let v = at(x, y) - mean;
            dot += v * tz[y * LOW_INK_W + x];
            norm += v * v;
        }
    }
    ([dot, 0.0, 0.0, 0.0], [norm, 0.0, 0.0, 0.0])
}

/// `low_ink_fit` at the four shifts `ox .. ox + 4` of row `oy`, side by side (the same sums).
fn low_ink_fit4(region: &[f32], rw: usize, ox: usize, oy: usize, tz: &[f32], n: f32) -> ([f32; 4], [f32; 4]) {
    use crate::hud_templates::{LOW_INK_H, LOW_INK_W};
    use crate::lanes::F4;
    let row = |y: usize| &region[(oy + y) * rw + ox..(oy + y) * rw + ox + LOW_INK_W + 3];
    let mut mean = F4::zero();
    for y in 0..LOW_INK_H {
        let r = row(y);
        for x in 0..LOW_INK_W {
            mean = mean.add(F4::load(&r[x..]));
        }
    }
    let m = mean.to_array();
    let mean = F4::new([m[0] / n, m[1] / n, m[2] / n, m[3] / n]);
    let (mut dot, mut norm) = (F4::zero(), F4::zero());
    for y in 0..LOW_INK_H {
        let r = row(y);
        for x in 0..LOW_INK_W {
            let v = F4::load(&r[x..]).sub(mean);
            dot = dot.add(v.mul(F4::splat(tz[y * LOW_INK_W + x])));
            norm = norm.add(v.mul(v));
        }
    }
    (dot.to_array(), norm.to_array())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Four shifts side by side give each shift's plain sums, bit for bit.
    #[test]
    fn low_ink_shifts_side_by_side_are_exact() {
        use crate::hud_templates::{LOW_INK, LOW_INK_H, LOW_INK_W};
        let (rw, rh) = (LOW_INK_W + 12, LOW_INK_H + 12);
        let mut r = crate::mlp::Rng::new(3);
        let region: Vec<f32> = (0..rw * rh).map(|_| r.uniform() * 255.0).collect();
        let n = (LOW_INK_W * LOW_INK_H) as f32;
        let tmean = LOW_INK.iter().map(|&v| v as f32).sum::<f32>() / n;
        let tz: Vec<f32> = LOW_INK.iter().map(|&v| v as f32 - tmean).collect();
        for oy in 0..13 {
            for ox in 0..=9 {
                let (d4, n4) = low_ink_fit4(&region, rw, ox, oy, &tz, n);
                for l in 0..4 {
                    let (d, nn) = low_ink_fit(&region, rw, ox + l, oy, &tz, n);
                    assert_eq!((d4[l].to_bits(), n4[l].to_bits()), (d[0].to_bits(), nn[0].to_bits()), "shift {} {oy}", ox + l);
                }
            }
        }
    }

    /// The template drawn into a grey 1280x720 frame (2x2 per template pixel), moved by (dx, dy).
    fn with_warning(dx: i32, dy: i32) -> Frame {
        use crate::hud_templates::{LOW_INK, LOW_INK_H, LOW_INK_W, LOW_INK_X, LOW_INK_Y};
        let (w, h) = (1280, 720);
        let mut data = vec![90u8; w * h * 3];
        for y in 0..LOW_INK_H * 2 {
            for x in 0..LOW_INK_W * 2 {
                let v = LOW_INK[(y / 2) * LOW_INK_W + x / 2];
                let (px, py) = ((LOW_INK_X as i32 + x as i32 + dx) as usize, (LOW_INK_Y as i32 + y as i32 + dy) as usize);
                data[(py * w + px) * 3..(py * w + px) * 3 + 3].copy_from_slice(&[v, v, v]);
            }
        }
        Frame::new(w, h, data)
    }

    #[test]
    fn the_low_ink_warning_where_it_pops_in() {
        assert!(low_ink(&with_warning(0, 0)) >= 95);
        assert!(low_ink(&with_warning(8, -6)) >= 90, "moved while popping in");
        let plain = Frame::new(1280, 720, vec![90u8; 1280 * 720 * 3]);
        assert_eq!(low_ink(&plain), 0);
        // a smaller frame of the same picture
        let f = with_warning(0, 0);
        let mut half = vec![0u8; 640 * 360 * 3];
        for y in 0..360 {
            for x in 0..640 {
                half[(y * 640 + x) * 3..(y * 640 + x) * 3 + 3].copy_from_slice(&f.px(x * 2, y * 2));
            }
        }
        assert!(low_ink(&Frame::new(640, 360, half)) >= 80);
    }

    /// A 1280x720 frame of grey ground, `ring` of the edges covered by dark purple.
    fn frame(edge_dark: bool, middle_dark: bool) -> Frame {
        let (w, h) = (1280, 720);
        let mut data = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let edge = x < 80 || x >= 1200 || y >= 664;
                let mid = (320..960).contains(&x) && (180..540).contains(&y);
                // dark purple (BGR) where covered, a mid grey elsewhere
                let p = if (edge && edge_dark) || (mid && middle_dark) { [70, 20, 50] } else { [128, 128, 128] };
                data[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&p);
            }
        }
        Frame::new(w, h, data)
    }

    #[test]
    fn the_overlay_at_the_edges_not_ink_everywhere() {
        let purple = Some([200, 50, 150]);
        assert_eq!(hurt(&frame(false, false), purple), Some(0));
        let hit = hurt(&frame(true, false), purple).unwrap();
        assert!(hit >= 90, "{hit}");
        // the same dark ink in the middle too: shadowed ink on the ground, not the overlay
        assert!(hurt(&frame(true, true), purple).unwrap() <= 5);
        // another hue (the own team's yellow) is not the opponents'
        assert_eq!(hurt(&frame(true, false), Some([40, 200, 220])), Some(0));
        assert_eq!(hurt(&frame(true, false), None), None);
    }

    /// A 1280x720 frame of mid grey with the signal's text drawn from its template, its top-left
    /// corner at (`x`, `y`).
    fn with_signal(x: usize, y: usize) -> Frame {
        use crate::hud_templates::{OUCH, OUCH_H, OUCH_W};
        let (w, h) = (1280, 720);
        let mut data = vec![90u8; w * h * 3];
        for ty in 0..OUCH_H * 2 {
            for tx in 0..OUCH_W * 2 {
                let v = OUCH[(ty / 2) * OUCH_W + tx / 2];
                let i = ((y + ty) * w + x + tx) * 3;
                data[i..i + 3].copy_from_slice(&[v, v, v]);
            }
        }
        Frame::new(w, h, data)
    }

    // the sent signal's text is found wherever along the bottom it is drawn; a flat patch or noise
    // is no text
    #[test]
    fn the_signal_wherever_it_is_drawn() {
        use crate::hud_templates::{OUCH_W, OUCH_X0, OUCH_X1, OUCH_Y};
        for x in [OUCH_X0, 600, OUCH_X1 - 2 * OUCH_W] {
            for y in [OUCH_Y - 8, OUCH_Y, OUCH_Y + 6] {
                let s = ouch_signal(&with_signal(x, y));
                assert!(s >= 95, "x {x} y {y}: {s}");
            }
        }
        assert_eq!(ouch_signal(&Frame::new(1280, 720, vec![90u8; 1280 * 720 * 3])), 0);
        let mut r = crate::mlp::Rng::new(3);
        let noise: Vec<u8> = (0..1280 * 720 * 3).map(|_| (r.uniform() * 255.0) as u8).collect();
        assert!(ouch_signal(&Frame::new(1280, 720, noise)) < 40);
        // drawn left of the span searched: not found
        assert!(ouch_signal(&with_signal(40, OUCH_Y)) < 40);
    }
}
