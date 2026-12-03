//! Objective counts. Every count sits under a white "のこり" label: in two fixed boxes below the timer
//! in ガチエリア/ガチアサリ, and in team-coloured flags hanging from the progress track in
//! ガチヤグラ/ガチホコ, where each flag sits at its team's best progress (the player's own team pushes to
//! the right, so its flag is right of the centre; no flag means no progress, i.e. 100). The labels are
//! found by template matching ([`find_labels`]) and the number under each one goes to OCR.
//!
//! A count never goes up (penalties are separate numbers), so the timeline is the cheapest
//! non-increasing path through the readings ([`CountTrack`] live, [`smooth`] for the whole battle):
//! a misread costs 1, a step down costs a little more when it is large (dropped digits look like big
//! drops), and a single wrong reading cannot drag the count down for good.

use serde::{Deserialize, Serialize};

use crate::frame::{bgr_to_hsv, whiteness, Frame, Rect};
use crate::hud_templates::{COUNT_LABEL, COUNT_LABEL_H, COUNT_LABEL_W};

/// Where the counts are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CountLayout {
    /// two fixed boxes under the timer (エリア, アサリ)
    Boxes,
    /// flags on the progress track (ヤグラ, ホコ)
    Flags,
}

pub fn layout_for(rule: Option<&str>) -> Option<CountLayout> {
    match rule {
        Some("area") | Some("asari") => Some(CountLayout::Boxes),
        Some("yagura") | Some("hoko") => Some(CountLayout::Flags),
        _ => None,
    }
}

/// Search bands for the label's top-left corner, reference 1280x720 coordinates (measured: boxes at
/// y 84-91, x 551 / 697; flags at y 128).
pub const BOX_BAND: Rect = Rect::new(500, 76, 800, 112);
pub const FLAG_BAND: Rect = Rect::new(290, 119, 1000, 154);

/// A "のこり" label: score and the top-left corner of the template in reference coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LabelHit {
    pub score: f32,
    pub x: i32,
    pub y: i32,
}

impl LabelHit {
    pub fn cx(&self) -> i32 {
        self.x + COUNT_LABEL_W as i32 / 2
    }
    /// The number under the label (up to three digits).
    pub fn digits_rect(&self) -> Rect {
        let cx = self.cx();
        Rect::new(cx - 34, self.y + 15, cx + 34, self.y + 46)
    }
    /// The flag/box body around the label (team colour).
    pub fn body_rect(&self) -> Rect {
        Rect::new(self.x - 10, self.y - 2, self.x + COUNT_LABEL_W as i32 + 10, self.y + 44)
    }
}

/// The fixed boxes (エリア/アサリ): the label's left edge of the left box (ours) and the right box
/// (theirs), reference coordinates.
pub const BOX_LABEL_X: [i32; 2] = [551, 697];

/// The label row of the fixed boxes: アサリ draws them 3 px higher than エリア.
pub fn box_label_y(rule: Option<&str>) -> i32 {
    if rule == Some("asari") {
        84
    } else {
        87
    }
}

/// A label this far from a fixed box's place is not that box's (scenery, the box's own edge).
const BOX_DX: i32 = 8;
const BOX_Y: std::ops::RangeInclusive<i32> = 80..=95;
/// A label at least this good is the box's label whatever the box looks like.
const BOX_SURE: f32 = 0.6;
/// A filled box: at least this share of its pixels in a bright colour ...
const FILL_MIN: f32 = 0.4;
/// ... and hardly any of the normal box's black.
const FILL_DARK_MAX: f32 = 0.2;

/// How a fixed box looks: the share of its pixels in a bright, saturated colour (a box filled with
/// its team's colour) and the share of dark ones (the normal black box). The box around the label
/// at row `y`, reference coordinates.
pub fn box_fill(frame: &Frame, side: usize, y: i32) -> (f32, f32) {
    let sx = frame.width as f64 / crate::hud::REF_W;
    let sy = frame.height as f64 / crate::hud::REF_H;
    let x = BOX_LABEL_X[side.min(1)];
    let c = frame.crop(Rect::new(x - 8, y, x + COUNT_LABEL_W as i32 + 8, y + 44).scaled(sx, sy));
    let n = (c.width * c.height).max(1) as f32;
    let (mut bright, mut dark) = (0usize, 0usize);
    for p in c.data.chunks_exact(3) {
        let mx = p[0].max(p[1]).max(p[2]) as i32;
        let mn = p[0].min(p[1]).min(p[2]) as i32;
        if mx >= 140 && mx - mn >= 60 {
            bright += 1;
        } else if mx < 60 {
            dark += 1;
        }
    }
    (bright as f32 / n, dark as f32 / n)
}

/// The count of one fixed box in a frame: where its digits are and how the box looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxDigits {
    /// the digits, reference coordinates
    pub rect: Rect,
    /// filled with its team's colour: the scoring team's box in エリア (it holds the zone) and アサリ
    /// (the basket is open) is drawn larger, filled with the ink colour, its white digits faint on a
    /// light colour and its のこり label too faint to be found
    pub filled: bool,
    /// the label the digits are under (None for a filled box read at its fixed place)
    pub label: Option<LabelHit>,
}

/// The digits of a filled box at its fixed place: a little taller than under a found label (the box
/// is drawn larger and its digits with it).
pub fn filled_digits_rect(side: usize, y: i32) -> Rect {
    let cx = BOX_LABEL_X[side.min(1)] + COUNT_LABEL_W as i32 / 2;
    Rect::new(cx - 38, y + 14, cx + 38, y + 50)
}

/// The digits of both fixed boxes (ours, theirs) from the labels found in `BOX_BAND`: under a
/// label found at a box's place; a filled box (`BoxDigits::filled`) at its fixed place, unless its
/// label was found clearly. `rule` sets the boxes' row when no label gives it.
pub fn box_digits(frame: &Frame, labels: &[LabelHit], rule: Option<&str>) -> [Option<BoxDigits>; 2] {
    let at = |side: usize| -> Option<LabelHit> {
        labels
            .iter()
            .filter(|h| (h.x - BOX_LABEL_X[side]).abs() <= BOX_DX && BOX_Y.contains(&h.y))
            .copied()
            .max_by(|a, b| a.score.partial_cmp(&b.score).unwrap_or(std::cmp::Ordering::Equal))
    };
    let hits = [at(0), at(1)];
    // both boxes sit on one row: a clear label of either gives it
    let row = hits.iter().flatten().filter(|h| h.score >= BOX_SURE).map(|h| h.y).next().unwrap_or_else(|| box_label_y(rule));
    let mut out = [None, None];
    for side in 0..2 {
        let hit = hits[side];
        if let Some(h) = hit.filter(|h| h.score >= BOX_SURE) {
            out[side] = Some(BoxDigits { rect: h.digits_rect(), filled: false, label: Some(h) });
            continue;
        }
        let (fill, dark) = box_fill(frame, side, row);
        if fill >= FILL_MIN && dark <= FILL_DARK_MAX {
            out[side] = Some(BoxDigits { rect: filled_digits_rect(side, row), filled: true, label: None });
        } else if let Some(h) = hit {
            out[side] = Some(BoxDigits { rect: h.digits_rect(), filled: false, label: Some(h) });
        }
    }
    out
}

thread_local! {
    /// Eight places side by side in `find_labels` (off only to check that both ways agree)
    static LABEL_LANES: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// Normalised cross-correlation of the label template over `band` (reference coordinates); up to
/// `max_hits` peaks at least `min_score`, at least a label width apart horizontally.
pub fn find_labels(frame: &Frame, band: Rect, max_hits: usize, min_score: f32) -> Vec<LabelHit> {
    let sx = frame.width as f64 / crate::hud::REF_W;
    let sy = frame.height as f64 / crate::hud::REF_H;
    let crop = frame.crop(band.scaled(sx, sy));
    if crop.is_empty() {
        return Vec::new();
    }
    let (bw, bh) = (band.width() as usize, band.height() as usize);
    let img = if crop.width != bw || crop.height != bh { crop.resize(bw, bh) } else { crop };
    let (tw, th) = (COUNT_LABEL_W, COUNT_LABEL_H);
    if bw < tw || bh < th {
        return Vec::new();
    }
    let w: Vec<f32> = (0..bh * bw).map(|i| whiteness(img.px(i % bw, i / bw))).collect();
    let n = (tw * th) as f64;
    let tmean = COUNT_LABEL.iter().map(|&v| v as f64).sum::<f64>() / n;
    let t: Vec<f32> = COUNT_LABEL.iter().map(|&v| (v as f64 - tmean) as f32).collect();
    let tnorm = t.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>().sqrt();
    // integral images of w and w^2
    let iw = bw + 1;
    let mut s1 = vec![0f64; (bh + 1) * iw];
    let mut s2 = vec![0f64; (bh + 1) * iw];
    for y in 0..bh {
        let (mut r1, mut r2) = (0f64, 0f64);
        for x in 0..bw {
            let v = w[y * bw + x] as f64;
            r1 += v;
            r2 += v * v;
            s1[(y + 1) * iw + x + 1] = s1[y * iw + x + 1] + r1;
            s2[(y + 1) * iw + x + 1] = s2[y * iw + x + 1] + r2;
        }
    }
    let rect_sum = |s: &[f64], x: usize, y: usize| s[(y + th) * iw + x + tw] - s[y * iw + x + tw] - s[(y + th) * iw + x] + s[y * iw + x];
    let (nx, ny) = (bw - tw + 1, bh - th + 1);
    let mut score = vec![-1f32; nx * ny];
    // the template's dot product at a place, each summed row by row as one loop would
    let dot_at = |x: usize, y: usize| -> f32 {
        let mut dot = 0f32;
        for j in 0..th {
            let row = &w[(y + j) * bw + x..(y + j) * bw + x + tw];
            let trow = &t[j * tw..(j + 1) * tw];
            for i in 0..tw {
                dot += row[i] * trow[i];
            }
        }
        dot
    };
    // ... and at eight places side by side (the same sums)
    let dot8_at = |x: usize, y: usize| -> [f32; 8] {
        use crate::lanes::F4;
        let (mut d0, mut d1) = (F4::zero(), F4::zero());
        for j in 0..th {
            let row = &w[(y + j) * bw + x..(y + j) * bw + x + tw + 7];
            let trow = &t[j * tw..(j + 1) * tw];
            for (i, &tv) in trow.iter().enumerate() {
                let tv = F4::splat(tv);
                d0 = d0.add(F4::load(&row[i..]).mul(tv));
                d1 = d1.add(F4::load(&row[i + 4..]).mul(tv));
            }
        }
        let (a, b) = (d0.to_array(), d1.to_array());
        [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]]
    };
    for y in 0..ny {
        let mut x = 0;
        while x < nx {
            let eight = (LABEL_LANES.with(|l| l.get()) && x + 8 <= nx).then(|| dot8_at(x, y));
            let k = if eight.is_some() { 8 } else { 1 };
            for (d, xx) in (x..x + k).enumerate() {
                let sum = rect_sum(&s1, xx, y);
                let sum2 = rect_sum(&s2, xx, y);
                let var = sum2 - sum * sum / n;
                if var < 25.0 * n {
                    continue; // flat patch (std < 5)
                }
                let dot = match &eight {
                    Some(e) => e[d],
                    None => dot_at(xx, y),
                };
                score[y * nx + xx] = (dot as f64 / (var.sqrt() * tnorm)) as f32;
            }
            x += k;
        }
    }
    let mut hits = Vec::new();
    for _ in 0..max_hits {
        let Some((best, &s)) = score.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal)) else { break };
        if s < min_score {
            break;
        }
        let (bx, by) = (best % nx, best / nx);
        hits.push(LabelHit { score: s, x: band.x1 + bx as i32, y: band.y1 + by as i32 });
        for y in 0..ny {
            for x in bx.saturating_sub(tw)..(bx + tw).min(nx) {
                score[y * nx + x] = -1.0;
            }
        }
    }
    hits
}

/// Circular mean hue (0..180, OpenCV scale) of the saturated pixels in `r` (reference coordinates),
/// when at least `min_frac` of them are saturated.
pub fn dominant_hue(frame: &Frame, r: Rect, min_frac: f64) -> Option<f32> {
    let sx = frame.width as f64 / crate::hud::REF_W;
    let sy = frame.height as f64 / crate::hud::REF_H;
    let c = frame.crop(r.scaled(sx, sy));
    if c.is_empty() {
        return None;
    }
    let (mut n, mut k, mut cs, mut sn) = (0usize, 0usize, 0f64, 0f64);
    for y in 0..c.height {
        for x in 0..c.width {
            let [h, s, v] = bgr_to_hsv(c.px(x, y));
            n += 1;
            if s >= 110 && v >= 90 {
                k += 1;
                let a = (h as f64) * 2.0 * std::f64::consts::PI / 180.0;
                cs += a.cos();
                sn += a.sin();
            }
        }
    }
    if n == 0 || (k as f64) < min_frac * n as f64 {
        return None;
    }
    let a = sn.atan2(cs).rem_euclid(2.0 * std::f64::consts::PI);
    Some((a * 180.0 / (2.0 * std::f64::consts::PI)) as f32)
}

/// Distance between two hues on the 0..180 circle.
pub fn hue_dist(a: f32, b: f32) -> f32 {
    let d = (a - b).abs() % 180.0;
    d.min(180.0 - d)
}

// ---------------------------------------------------------------------- timeline filter

const MAX: usize = 100;
/// cost of a reading that disagrees with the count
const MISREAD: f32 = 1.0;
/// cost of a step down by d: STEP + STEP_SIZE * min(1, d / 30). Splitting a step never costs less
/// (no invented intermediate counts), and a drop of more than ~24 costs more than one misread, so a
/// single stray reading (80 read as 8) cannot pull the count down; two agreeing readings can.
const STEP: f32 = 0.15;
const STEP_SIZE: f32 = 1.05;
/// steps up to this size show on the live display as soon as they are the cheapest count
const SMALL_STEP: usize = 8;
/// starting below 100 (joined mid-battle) costs as much as this many misreads
const START_BELOW: f32 = 2.5;

fn step_cost(d: usize) -> f32 {
    if d == 0 {
        0.0
    } else {
        STEP + STEP_SIZE * (d as f32 / 30.0).min(1.0)
    }
}

/// One time step of the non-increasing path: out[v] = min over u >= v of prev[u] + step_cost(u - v).
/// Ties go to the larger previous count, so a step is placed as late as the readings allow.
fn step(prev: &[f32; MAX + 1]) -> ([f32; MAX + 1], [u8; MAX + 1]) {
    let mut out = [f32::INFINITY; MAX + 1];
    let mut from = [0u8; MAX + 1];
    for v in 0..=MAX {
        let (mut best, mut at) = (prev[v], v);
        for u in v + 1..=MAX {
            let c = prev[u] + step_cost(u - v);
            if c <= best + 1e-4 && (c < best - 1e-4 || u > at) {
                best = c.min(best);
                at = u;
            }
        }
        out[v] = best;
        from[v] = at as u8;
    }
    (out, from)
}

/// A reading worth `w` readings (the costs were tuned at 2 readings a second).
fn observe_w(c: &mut [f32; MAX + 1], r: Option<i32>, w: f32) {
    if let Some(r) = r.filter(|r| (0..=MAX as i32).contains(r)) {
        for (v, x) in c.iter_mut().enumerate() {
            if v as i32 != r {
                *x += MISREAD * w;
            }
        }
    }
}

/// The reading interval the filter's costs were tuned at (the native analysis reads the HUD twice
/// a second). Faster readings each count for their share of it, so a misread has to last as long
/// (in seconds) to move the count at 10 readings a second (the browser) as at 2.
pub const TUNED_INTERVAL: f64 = 0.5;

fn start_costs() -> [f32; MAX + 1] {
    let mut c = [START_BELOW; MAX + 1];
    c[MAX] = 0.0;
    c
}

fn argmin_high(c: &[f32; MAX + 1]) -> usize {
    // ties: the larger count (less progress) wins
    let mut best = MAX;
    for v in (0..=MAX).rev() {
        if c[v] < c[best] {
            best = v;
        }
    }
    best
}

/// Live filter of one team's count: feed raw readings, read the current estimate.
#[derive(Clone, Debug)]
pub struct CountTrack {
    cost: [f32; MAX + 1],
    shown: i32,
    pub readings: usize,
    last_t: Option<f64>,
}

impl Default for CountTrack {
    fn default() -> Self {
        CountTrack { cost: start_costs(), shown: MAX as i32, readings: 0, last_t: None }
    }
}

impl CountTrack {
    /// A reading at time `t` (seconds): it weighs as much as the time since the previous one allows
    /// (see TUNED_INTERVAL).
    pub fn update_at(&mut self, t: f64, raw: Option<i32>) -> i32 {
        let w = self.last_t.map_or(1.0, |p| ((t - p) / TUNED_INTERVAL).clamp(0.1, 1.0)) as f32;
        self.last_t = Some(t);
        self.update_w(raw, w)
    }

    pub fn update(&mut self, raw: Option<i32>) -> i32 {
        self.update_w(raw, 1.0)
    }

    fn update_w(&mut self, raw: Option<i32>, w: f32) -> i32 {
        let (mut c, _) = step(&self.cost);
        observe_w(&mut c, raw, w);
        let m = c.iter().cloned().fold(f32::INFINITY, f32::min);
        for x in c.iter_mut() {
            *x -= m;
        }
        self.cost = c;
        if raw.is_some() {
            self.readings += 1;
        }
        // hysteresis: a small step shows as soon as it is the cheapest count; a large jump (or one up)
        // only when clearly cheaper, so a single misread does not move the display and two agreeing
        // readings do
        let best = argmin_high(&c);
        let shown = self.shown.clamp(0, MAX as i32) as usize;
        let margin = if best <= shown && shown - best <= SMALL_STEP { 0.5 } else { 0.6 };
        if c[best] + margin <= c[shown] {
            self.shown = best as i32;
        }
        self.shown
    }

    pub fn current(&self) -> i32 {
        self.shown
    }
}

/// Best non-increasing count path through a battle's raw readings (Viterbi).
pub fn smooth(raw: &[Option<i32>]) -> Vec<i32> {
    smooth_w(raw, |_| 1.0)
}

/// `smooth` for readings taken at times `t` (seconds): each reading weighs as much as the time
/// since the previous one allows (as `CountTrack::update_at`), so 10 readings a second carry as
/// much evidence per second as 2. The same as `smooth` at 2 readings a second.
pub fn smooth_at(t: &[f64], raw: &[Option<i32>]) -> Vec<i32> {
    smooth_w(raw, |i| if i == 0 { 1.0 } else { ((t[i] - t[i - 1]) / TUNED_INTERVAL).clamp(0.1, 1.0) as f32 })
}

fn smooth_w(raw: &[Option<i32>], weight: impl Fn(usize) -> f32) -> Vec<i32> {
    if raw.is_empty() {
        return Vec::new();
    }
    let mut c = start_costs();
    let mut back: Vec<[u8; MAX + 1]> = Vec::with_capacity(raw.len());
    for (i, r) in raw.iter().enumerate() {
        let (mut nc, from) = if i == 0 {
            let mut f = [0u8; MAX + 1];
            for (v, x) in f.iter_mut().enumerate() {
                *x = v as u8;
            }
            (c, f)
        } else {
            step(&c)
        };
        observe_w(&mut nc, *r, weight(i));
        let m = nc.iter().cloned().fold(f32::INFINITY, f32::min);
        for x in nc.iter_mut() {
            *x -= m;
        }
        c = nc;
        back.push(from);
    }
    let mut v = argmin_high(&c);
    let mut out = vec![0i32; raw.len()];
    for i in (0..raw.len()).rev() {
        out[i] = v as i32;
        v = back[i][v] as usize;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The label search gives the same hits, scores bit for bit, with places side by side as one
    /// at a time (a frame of noise with the label drawn into it twice, at 1280x720 and 1920x1080).
    #[test]
    fn label_search_lanes_are_exact() {
        for (w, h) in [(1280usize, 720usize), (1920, 1080)] {
            let mut r = crate::mlp::Rng::new(w as u64);
            let mut f = Frame::new(w, h, (0..w * h * 3).map(|_| (r.uniform() * 255.0) as u8).collect());
            let (sx, sy) = (w as f64 / crate::hud::REF_W, h as f64 / crate::hud::REF_H);
            for (lx, ly) in [(560i32, 88i32), (705, 90)] {
                for ty in 0..COUNT_LABEL_H {
                    for tx in 0..COUNT_LABEL_W {
                        let v = COUNT_LABEL[ty * COUNT_LABEL_W + tx];
                        let (px, py) = (((lx + tx as i32) as f64 * sx) as usize, ((ly + ty as i32) as f64 * sy) as usize);
                        f.set_px(px, py, [v, v, v]);
                    }
                }
            }
            let one_way = |lanes: bool| {
                LABEL_LANES.with(|l| l.set(lanes));
                let hits = [find_labels(&f, BOX_BAND, 2, 0.1), find_labels(&f, FLAG_BAND, 2, -1.0)];
                LABEL_LANES.with(|l| l.set(true));
                hits.map(|v| v.iter().map(|h| (h.score.to_bits(), h.x, h.y)).collect::<Vec<_>>())
            };
            let (fast, plain) = (one_way(true), one_way(false));
            assert!(!fast[0].is_empty());
            assert_eq!(fast, plain, "{w}x{h}");
        }
    }

    #[test]
    fn smooth_ignores_misreads_and_keeps_steps() {
        let raw = vec![None, Some(100), Some(99), Some(9), Some(99), Some(97), Some(97), Some(10), Some(96), None, Some(80), Some(80), Some(79)];
        let s = smooth(&raw);
        assert_eq!(s, vec![100, 100, 99, 99, 99, 97, 97, 97, 96, 96, 80, 80, 79]);
        // gaps without readings do not get invented intermediate counts
        assert_eq!(smooth(&[Some(100), Some(96), None, None, Some(80)]), vec![100, 96, 96, 96, 80]);
        // a single misread at the very end is not the final count
        assert_eq!(smooth(&[Some(100), Some(80), Some(80), Some(8)]), vec![100, 80, 80, 80]);
        // a real big drop (asari goal) confirmed by two readings is taken
        let s = smooth(&[Some(100), Some(100), Some(60), Some(60), Some(58)]);
        assert_eq!(s, vec![100, 100, 60, 60, 58]);
        // counts never go up: a late higher reading is a misread
        let s = smooth(&[Some(100), Some(50), Some(50), Some(70), Some(49)]);
        assert_eq!(s, vec![100, 50, 50, 50, 49]);
    }

    #[test]
    fn live_track_needs_two_readings_for_a_jump() {
        let mut t = CountTrack::default();
        assert_eq!(t.update(Some(100)), 100);
        assert_eq!(t.update(Some(99)), 99);
        assert_eq!(t.update(Some(9)), 99, "one misread does not move the display");
        assert_eq!(t.update(Some(98)), 98);
        assert_eq!(t.update(Some(60)), 98);
        assert_eq!(t.update(Some(60)), 60, "two agreeing readings do");
        assert_eq!(t.update(None), 60);
    }

    #[test]
    fn live_track_weighs_readings_by_time() {
        // at 10 readings a second, two (or five) stray "4"s in a row are 0.2 (0.5) s of evidence: not enough
        let mut t = CountTrack::default();
        let mut now = 0.0;
        let mut feed = |t: &mut CountTrack, v: Option<i32>| {
            now += 0.1;
            t.update_at(now, v)
        };
        assert_eq!(feed(&mut t, Some(54)), 100);
        for _ in 0..30 {
            feed(&mut t, Some(54));
        }
        assert_eq!(t.current(), 54);
        for _ in 0..5 {
            assert_eq!(feed(&mut t, Some(4)), 54);
        }
        for _ in 0..5 {
            feed(&mut t, None);
        }
        assert_eq!(feed(&mut t, Some(54)), 54);
        // a real step down that lasts about a second shows, as at 2 readings a second
        let mut shown = 54;
        for _ in 0..12 {
            shown = feed(&mut t, Some(30));
        }
        assert_eq!(shown, 30);
    }

    #[test]
    fn smooth_at_weighs_readings_by_time() {
        // at 2 readings a second it is `smooth`
        let raw = vec![None, Some(100), Some(99), Some(9), Some(99), Some(97), Some(80), Some(80), Some(8)];
        let t: Vec<f64> = (0..raw.len()).map(|i| i as f64 * 0.5).collect();
        assert_eq!(smooth_at(&t, &raw), smooth(&raw));
        // at 10 a second, half a second of a dropped digit ("4" for "54") at the end is not a drop
        let mut raw = vec![Some(54); 30];
        raw.extend(vec![Some(4); 5]);
        let t: Vec<f64> = (0..raw.len()).map(|i| i as f64 * 0.1).collect();
        assert_eq!(*smooth(&raw).last().unwrap(), 4, "unweighted, five readings are five misreads");
        assert_eq!(*smooth_at(&t, &raw).last().unwrap(), 54);
    }

    #[test]
    fn a_filled_box_is_read_at_its_place() {
        use crate::hud_templates::COUNT_LABEL;
        let (w, h) = (1280usize, 720usize);
        let mut f = Frame::new(w, h, vec![40u8; w * h * 3]);
        // left box: black, its のこり label at (551, 87)
        for y in 85..131 {
            for x in 541..603 {
                f.set_px(x, y, [10, 10, 10]);
            }
        }
        for j in 0..COUNT_LABEL_H {
            for i in 0..COUNT_LABEL_W {
                let v = COUNT_LABEL[j * COUNT_LABEL_W + i];
                f.set_px(551 + i, 87 + j, [v, v, v]);
            }
        }
        // right box: filled with yellow (BGR), its label too faint to find
        for y in 80..136 {
            for x in 680..752 {
                f.set_px(x, y, [60, 210, 220]);
            }
        }
        let labels = find_labels(&f, BOX_BAND, 2, 0.45);
        let b = box_digits(&f, &labels, Some("area"));
        let l = b[0].expect("left box");
        assert!(!l.filled);
        assert_eq!(l.label.map(|h| (h.x, h.y)), Some((551, 87)));
        assert_eq!(l.rect, l.label.unwrap().digits_rect());
        let r = b[1].expect("right box");
        assert!(r.filled);
        assert_eq!(r.rect, filled_digits_rect(1, 87));
        // nothing filled or labelled: nothing to read
        let blank = Frame::new(w, h, vec![40u8; w * h * 3]);
        assert_eq!(box_digits(&blank, &[], Some("area")), [None, None]);
    }

    #[test]
    fn hue_distance_wraps() {
        assert_eq!(hue_dist(5.0, 175.0), 10.0);
        assert_eq!(hue_dist(20.0, 110.0), 90.0);
    }
}
