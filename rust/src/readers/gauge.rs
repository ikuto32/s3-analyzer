//! The special gauge at the top right: a 270° ring of 23 segments around the special's icon. They
//! light up orange one by one from 12 o'clock clockwise while the special charges, all turn white
//! (with 押しこみ R) when it is ready, and drain back from the end while it is in use. Geometry
//! measured on 1280x720 recordings (2026-11-09): centre (1181.6, 81.9) from the dark backing disc,
//! segments between radius ~37 and ~52, gaps every ~11.9° starting at 13°. One segment is 1/23 of the
//! gauge (4.3 %); the leading segment lights as a whole, so that is the resolution.

use serde::{Deserialize, Serialize};

use crate::frame::{bgr_to_hsv, Frame};

pub const SEGMENTS: usize = 23;
const CENTER: (f64, f64) = (1181.55, 81.86);
const R_IN: f64 = 39.0;
const R_OUT: f64 = 50.0;
/// segment centres, degrees clockwise from 12 o'clock (midway between the measured gaps)
const SEG_DEG: [f64; SEGMENTS] = [
    7.0, 19.0, 30.5, 42.0, 53.5, 64.5, 76.0, 88.0, 100.0, 111.5, 122.5, 134.0, 145.5, 157.5, 169.5, 181.5, 194.0, 206.0, 218.5, 231.0, 243.5, 256.0,
    268.5,
];
/// dark gaps between the segments
const GAP_DEG: [f64; SEGMENTS - 1] = [
    13.0, 25.0, 36.0, 48.0, 59.0, 70.0, 82.0, 94.0, 106.0, 117.0, 128.0, 140.0, 151.0, 164.0, 175.0, 188.0, 200.0, 212.0, 225.0, 237.0, 250.0, 262.0,
];

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Gauge {
    /// lit segments counted from 12 o'clock (0..=23)
    pub segments: u8,
    /// bit k = segment k lit
    pub lit: u32,
    /// share of the lit pixels that are white/pastel (the ready ring)
    pub white: f32,
    /// the ring is on screen (the gaps between segments are dark)
    pub visible: bool,
}

impl Gauge {
    /// Fill in percent (0..=100).
    pub fn pct(&self) -> u8 {
        ((self.segments as f64 / SEGMENTS as f64) * 100.0).round() as u8
    }
    pub fn full(&self) -> bool {
        self.segments as usize == SEGMENTS
    }
    /// Ready to fire: the whole ring lit and white.
    pub fn ready(&self) -> bool {
        self.visible && self.full() && self.white >= 0.5
    }
}

/// Visit the pixels of an annular sector (angles in degrees, 1° steps; radii in 1.5 px steps).
fn sector(frame: &Frame, deg: f64, half: f64, r0: f64, r1: f64, mut f: impl FnMut([u8; 3])) {
    let sx = frame.width as f64 / crate::hud::REF_W;
    let sy = frame.height as f64 / crate::hud::REF_H;
    let mut a = deg - half;
    while a <= deg + half + 1e-9 {
        let (s, c) = a.to_radians().sin_cos();
        let mut r = r0;
        while r <= r1 + 1e-9 {
            let x = ((CENTER.0 + r * s) * sx).round();
            let y = ((CENTER.1 - r * c) * sy).round();
            if x >= 0.0 && y >= 0.0 && (x as usize) < frame.width && (y as usize) < frame.height {
                f(frame.px(x as usize, y as usize));
            }
            r += 1.5;
        }
        a += 1.0;
    }
}

pub fn read(frame: &Frame) -> Gauge {
    let mut g = Gauge::default();
    if frame.is_empty() {
        return g;
    }
    let (mut lit_px, mut white_px) = (0usize, 0usize);
    let mut lit = [false; SEGMENTS];
    // mean brightness of the lit pixels of each segment
    let mut seg_v = [0f32; SEGMENTS];
    for (k, &deg) in SEG_DEG.iter().enumerate() {
        let (mut n, mut on, mut wh, mut v_on) = (0usize, 0usize, 0usize, 0u32);
        sector(frame, deg, 3.0, R_IN, R_OUT, |p| {
            let [_, s, v] = bgr_to_hsv(p);
            n += 1;
            if v >= 150 {
                on += 1;
                v_on += v as u32;
                if s < 110 && v >= 170 {
                    wh += 1;
                }
            }
        });
        if n > 0 && on * 2 >= n {
            lit[k] = true;
            g.lit |= 1 << k;
            lit_px += on;
            white_px += wh;
            seg_v[k] = v_on as f32 / on as f32;
        }
    }
    // a gap is dark outright, or clearly darker than its two lit neighbours: in a soft (or
    // brightened) picture the glow of the lit segments spreads into the gaps
    let (mut gn, mut gdark) = (0usize, 0usize);
    for (j, &deg) in GAP_DEG.iter().enumerate() {
        let near = if lit[j] && lit[j + 1] { 0.8 * (seg_v[j] + seg_v[j + 1]) / 2.0 } else { 0.0 };
        sector(frame, deg, 0.0, 41.0, 48.0, |p| {
            gn += 1;
            let v = bgr_to_hsv(p)[2];
            if v < 125 || (v as f32) <= near {
                gdark += 1;
            }
        });
    }
    g.visible = gn > 0 && gdark as f64 / gn as f64 >= 0.45;
    g.white = if lit_px > 0 { white_px as f32 / lit_px as f32 } else { 0.0 };
    // contiguous run from 12 o'clock; a single unlit segment between lit ones is a glitch (particles)
    let mut end = 0usize;
    let mut k = 0usize;
    while k < SEGMENTS {
        if lit[k] {
            end = k + 1;
        } else if !(k + 2 < SEGMENTS && lit[k + 1] && lit[k + 2]) {
            break;
        }
        k += 1;
    }
    g.segments = if g.visible { end as u8 } else { 0 };
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic 1280x720 frame with a dark disc and `n` lit segments of the given colour.
    fn synth(n: usize, color: [u8; 3]) -> Frame {
        let mut f = Frame::zeros(1280, 720);
        for y in 0..720 {
            for x in 0..1280 {
                f.set_px(x, y, [90, 140, 200]);
            }
        }
        for y in 20..150usize {
            for x in 1110..1260usize {
                let (dx, dy) = (x as f64 - CENTER.0, y as f64 - CENTER.1);
                let r = (dx * dx + dy * dy).sqrt();
                if r > 55.0 {
                    continue;
                }
                let a = (dx.atan2(-dy).to_degrees() + 360.0) % 360.0;
                let mut p = [30, 30, 30];
                if (36.0..=53.0).contains(&r) {
                    for (k, &deg) in SEG_DEG.iter().enumerate() {
                        if k < n && (a - deg).abs() <= 4.5 {
                            p = color;
                        }
                    }
                }
                f.set_px(x, y, p);
            }
        }
        f
    }

    #[test]
    fn reads_fill_and_ready() {
        let orange = [20, 160, 250];
        for n in [0usize, 1, 7, 12, 22] {
            let g = read(&synth(n, orange));
            assert!(g.visible, "n={n}");
            assert_eq!(g.segments as usize, n, "n={n}");
            assert!(!g.ready());
        }
        let g = read(&synth(SEGMENTS, [235, 225, 245]));
        assert!(g.full() && g.ready(), "{g:?}");
        assert_eq!(g.pct(), 100);
        // no ring on screen (plain scene): not visible, no fill
        let mut plain = Frame::zeros(1280, 720);
        for y in 0..720 {
            for x in 0..1280 {
                plain.set_px(x, y, [200, 210, 220]);
            }
        }
        let g = read(&plain);
        assert!(!g.visible && g.segments == 0);
    }
}
