//! The teams' ink colours from the eight player icons at the top of the HUD (the badges are
//! filled with them). The icons' states (splatted, special ready) are read by `crate::lamps`.

use crate::frame::{Frame, Rect};
use crate::hud::Layout;

/// The two teams' ink colours (BGR) from the icons of a battle frame: per team, the most common
/// colour among the alive icons' upper halves, each icon voting with its own share (so one glowing
/// icon does not decide it; splatted icons are grey and left out). An ink colour wins over greys
/// unless the team colour itself is pale (cream, white). None when no icon is readable.
pub fn team_colors(frame: &Frame, layout: &Layout) -> [Option<[u8; 3]>; 2] {
    let sx = frame.width as f64 / crate::hud::REF_W;
    let sy = frame.height as f64 / crate::hud::REF_H;
    let (lb, rb) = layout.icon_boxes();
    let one = |boxes: [Rect; 4]| -> Option<[u8; 3]> {
        // coarse colour bins: hue 15 degrees (12 bins) x 3 saturation x 3 brightness, plus greys
        const NB: usize = 12 * 9 + 3;
        let mut votes = vec![0f32; NB];
        let mut sums = vec![[0f64; 4]; NB];
        for r in boxes {
            let r = Rect::new(r.x1 + 4, r.y1 + 2, r.x2 - 4, (r.y1 + r.y2) / 2 + 4).scaled(sx, sy);
            let c = frame.crop(r);
            if c.is_empty() {
                continue;
            }
            // a splatted icon (greyed with an X) says nothing about the team colour
            let dark = c.data.chunks_exact(3).filter(|p| p[0].max(p[1]).max(p[2]) < 90).count() as f32 / (c.width * c.height) as f32;
            if dark > 0.3 {
                continue;
            }
            let mut hist = vec![0f32; NB];
            let n = (c.width * c.height) as f32;
            for px in c.data.chunks_exact(3) {
                let hsv = crate::frame::bgr_to_hsv([px[0], px[1], px[2]]);
                let (h, s, v) = (hsv[0] as usize, hsv[1] as usize, hsv[2] as usize);
                if v < 60 {
                    continue;
                }
                let bin = if s < 50 { 12 * 9 + (v * 3 / 256).min(2) } else { (h * 12 / 180).min(11) * 9 + (s * 3 / 256).min(2) * 3 + (v * 3 / 256).min(2) };
                hist[bin] += 1.0 / n;
                let e = &mut sums[bin];
                e[0] += px[0] as f64;
                e[1] += px[1] as f64;
                e[2] += px[2] as f64;
                e[3] += 1.0;
            }
            for (v, h) in votes.iter_mut().zip(&hist) {
                *v += h;
            }
        }
        let pick = |range: std::ops::Range<usize>| range.map(|i| (i, votes[i])).max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        let ink = pick(0..12 * 9);
        let grey = pick(12 * 9..NB);
        let (best, w) = match (ink, grey) {
            (Some(i), Some(g)) => if i.1 >= 0.5 || i.1 >= g.1 { i } else { g },
            (Some(i), None) => i,
            (None, Some(g)) => g,
            (None, None) => return None,
        };
        if w < 0.5 || sums[best][3] < 1.0 {
            return None;
        }
        let e = sums[best];
        Some([(e[0] / e[3]).round() as u8, (e[1] / e[3]).round() as u8, (e[2] / e[3]).round() as u8])
    };
    [one(lb), one(rb)]
}
