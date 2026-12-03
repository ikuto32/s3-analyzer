//! Reading HUD text by matching the game's own glyphs, without an OCR model: every field is drawn in
//! a fixed font, so one template per character and field reads it (and runs in the browser, where
//! there is no ONNX Runtime for the OCR model).
//!
//! A crop becomes an "ink" image (whiteness for the white HUD text with its dark outline), the text
//! line is cut out and scaled to `H` rows, and glyph templates (each `H` rows tall and as wide as the
//! character) are matched by normalised cross-correlation at every column. A dynamic programme picks
//! the sequence of glyphs that explains the ink best; wide gaps become spaces.
//!
//! The templates are learnt from analysed recordings (`text::Recorder` samples: crop + what the OCR
//! model read): each line is cut into as many glyphs as its label has characters (forced alignment,
//! with the current templates once there are some) and the glyphs of one character are averaged.

mod learn;
mod segment;

#[cfg(not(target_arch = "wasm32"))]
pub use learn::build_fonts;
pub use learn::{learn, FieldReport};
pub use segment::{align, debug_pieces};
use segment::*;

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::frame::Frame;
use crate::text::Line;
use crate::text::{Field, TextItem, TextReader};

/// Rows of a normalised text line.
pub const H: usize = 32;

/// How text pixels stand out in a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ink {
    /// white text with a dark outline on anything (most of the HUD)
    White,
    /// bright text of any colour (the yellow 延長中!, coloured result banners)
    Bright,
    /// bright text next to dark (its outline or a dark box): white or yellow timer digits, not the
    /// bright scenery around the box
    Outlined,
    /// text whiter or brighter than the box it sits in (the box fills most of the crop): the count
    /// digits, white on the team colour, pale on yellow, yellow on black
    Relative,
    /// white text with a shadow on bright scenery: whiteness where a pixel at least 70 levels
    /// darker lies within 3 px (the カモン label, the intro's stage name, the intro's objective line
    /// on its translucent band)
    Edged,
    /// dark letters on a white bar (the awards after a battle): how far below the bar's white a pixel is
    Dark,
}

impl Ink {
    pub fn for_field(f: Field) -> Ink {
        match f {
            Field::Timer => Ink::Outlined,
            Field::CamonLabel | Field::IntroStage | Field::Objective => Ink::Edged,
            Field::Count | Field::CountFilled | Field::LobbyRule | Field::XPower | Field::XDelta => Ink::Relative,
            // (the result screen's counts are white on a box of the team's colour with a bright wave
            // moving through it: relative to the box's median the wave was ink too, and a digit it
            // passed behind was lost: "86" read as "6". White ink leaves the colours out.)
            Field::Judge | Field::JudgePct => Ink::White,
            Field::Award => Ink::Dark,
            Field::ResultBanner | Field::SbTopLabel | Field::SbBottomLabel => Ink::Bright,
            _ => Ink::White,
        }
    }
}

/// Ink of every pixel in [0, 1], stretched so the brightest text in the crop reaches 1 (faint text:
/// pale digits on an orange flag, a dim or compressed stream).
pub fn ink_map(crop: &Frame, ink: Ink) -> Vec<f32> {
    let mut out = Vec::with_capacity(crop.width * crop.height);
    // the box behind relative text: the median of the darkest and brightest channels (the text is a
    // minority of the pixels)
    let (mn_bg, mx_bg) = if ink == Ink::Relative {
        let mut mns: Vec<u8> = crop.data.chunks_exact(3).map(|p| p[0].min(p[1]).min(p[2])).collect();
        let mut mxs: Vec<u8> = crop.data.chunks_exact(3).map(|p| p[0].max(p[1]).max(p[2])).collect();
        let k = mns.len() / 2;
        if mns.is_empty() {
            (0.0, 0.0)
        } else {
            (*mns.select_nth_unstable(k).1 as f32, *mxs.select_nth_unstable(k).1 as f32)
        }
    } else {
        (0.0, 0.0)
    };
    for p in crop.data.chunks_exact(3) {
        let mn = p[0].min(p[1]).min(p[2]) as f32;
        let mx = p[0].max(p[1]).max(p[2]) as f32;
        let v = match ink {
            Ink::White | Ink::Edged => (mn - 0.6 * (mx - mn) - 60.0) / 195.0,
            Ink::Bright | Ink::Outlined => (mx - 70.0) / 185.0,
            // whiter (a higher darkest channel) and brighter than the box; a dark outline is neither
            Ink::Relative => ((mn - mn_bg) + 0.5 * (mx - mx_bg) - 25.0) / 125.0,
            Ink::Dark => (200.0 - mx) / 140.0,
        };
        out.push(v.clamp(0.0, 1.0));
    }
    if ink == Ink::Outlined {
        // keep bright pixels with a dark pixel (max channel < 90) within 3 px
        let (w, h) = (crop.width, crop.height);
        let dark: Vec<bool> = crop.data.chunks_exact(3).map(|p| p[0].max(p[1]).max(p[2]) < 90).collect();
        // row-wise then column-wise dilation of the dark mask
        let r = 3usize;
        let mut rowd = vec![false; w * h];
        for y in 0..h {
            for x in 0..w {
                let (a, b) = (x.saturating_sub(r), (x + r).min(w - 1));
                rowd[y * w + x] = (a..=b).any(|k| dark[y * w + k]);
            }
        }
        for y in 0..h {
            for x in 0..w {
                let (a, b) = (y.saturating_sub(r), (y + r).min(h - 1));
                if !(a..=b).any(|k| rowd[k * w + x]) {
                    out[y * w + x] = 0.0;
                }
            }
        }
    }
    if ink == Ink::Edged {
        // keep white pixels with a much darker pixel within 3 px (the text's shadow or outline)
        let (w, h) = (crop.width, crop.height);
        let lum: Vec<u8> = crop.data.chunks_exact(3).map(|p| p[0].max(p[1]).max(p[2])).collect();
        let r = 3usize;
        // row-wise then column-wise minimum filter
        let mut rowmin = vec![255u8; w * h];
        for y in 0..h {
            for x in 0..w {
                let (a, b) = (x.saturating_sub(r), (x + r).min(w - 1));
                rowmin[y * w + x] = (a..=b).map(|k| lum[y * w + k]).min().unwrap_or(255);
            }
        }
        for y in 0..h {
            for x in 0..w {
                let (a, b) = (y.saturating_sub(r), (y + r).min(h - 1));
                let m = (a..=b).map(|k| rowmin[k * w + x]).min().unwrap_or(255);
                if (lum[y * w + x] as i32 - m as i32) < 70 {
                    out[y * w + x] = 0.0;
                }
            }
        }
    }
    // the 98th percentile of the inked pixels becomes 1 (not when there is hardly any ink)
    let mut on: Vec<f32> = out.iter().copied().filter(|&v| v > 0.05).collect();
    if on.len() >= 12 {
        let k = ((on.len() as f32 * 0.98) as usize).min(on.len() - 1);
        let (_, hi, _) = on.select_nth_unstable_by(k, |a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let hi = *hi;
        if hi > 0.2 && hi < 0.98 {
            out.iter_mut().for_each(|v| *v = (*v / hi).min(1.0));
        }
    }
    out
}

/// A text line scaled to `H` rows: column-major would be faster for matching but row-major keeps it simple.
#[derive(Clone, Debug)]
pub struct Band {
    pub w: usize,
    /// H x w, row-major
    pub data: Vec<f32>,
}

impl Band {
    #[inline]
    pub fn at(&self, x: usize, y: usize) -> f32 {
        self.data[y * self.w + x]
    }

    pub fn col_ink(&self) -> Vec<f32> {
        let mut c = vec![0f32; self.w];
        for y in 0..H {
            for x in 0..self.w {
                c[x] += self.data[y * self.w + x];
            }
        }
        c
    }
}

/// How the rows of a field's text line are found in its crop. A font is learnt and read with the
/// same rows: a set keeps the way it was learnt (`GlyphSet::rows`), so a font file made before a
/// field's way changed is still read as it was learnt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rows {
    /// from the line's own ink: the rows between the (size-weighted) median top and bottom of
    /// the ink's connected components, with a one-row margin. Stray ink above or below the text
    /// (the "のこり" label's edge, a flag outline) has little weight, so the glyphs come out at the
    /// same scale in every crop
    #[default]
    Ink,
    /// `height` rows centred on the ink of the line's last `tail` pixels (its fixed ending)
    Tail { tail: usize, height: f32 },
    /// rows `y0..y1` of the crop (text drawn at a fixed place and size)
    Fixed { y0: f32, y1: f32 },
}

/// The rows new fonts of a field are learnt with.
///
/// The kill feed ("<name>をたおした！"): set by the ending "たおした！" (about 63 px wide in the
/// 1280x720 frame; the last 56 px are used) at a fixed 20 rows for its 16-row text. A name set
/// them before: with names shown (not hidden as headgear names), a short katakana name or one in
/// Latin letters and symbols moved the line's top or bottom by a row, the ending was read 5-10 %
/// too tall or short, its correlation dropped from 0.75 to 0.5-0.6 and the kill went uncounted
/// (8 of 14 kills of a battle of the 2026-11-11 stream). The two feed rows sit 44 px apart in
/// boxes 43 px apart, so the text is not at the same rows of both boxes: the ending finds it.
///
/// The intro's stage name: always at rows 12-39 of its box (white text with a dark edge), drawn
/// over the moving stage. Rows from its ink took in the scenery (bands from 26 to 50 rows for the
/// same name), and no reading came out of 14 intros of that stream.
pub fn rows_for(field: Field) -> Rows {
    match field {
        Field::Feed => Rows::Tail { tail: 56, height: 20.0 },
        Field::IntroStage => Rows::Fixed { y0: 10.0, y1: 41.0 },
        _ => Rows::Ink,
    }
}

/// The band a field's crop is read on: the field's part of the crop (`text_part`), its rows found
/// the given way.
pub fn field_band(field: Field, crop: &Frame, ink: Ink, rows: Rows) -> Option<Band> {
    band_by(&text_part(field, crop), ink, rows)
}

fn band_by(crop: &Frame, ink: Ink, rows: Rows) -> Option<Band> {
    let (w, h) = (crop.width, crop.height);
    if w < 4 || h < 4 {
        return None;
    }
    let m = ink_map(crop, ink);
    if let Rows::Fixed { y0, y1 } = rows {
        // (a crop without ink says nothing)
        if m.iter().filter(|&&v| v > 0.35).count() < 6 || y1 <= y0 + 3.0 {
            return None;
        }
        return Some(resample_rows(&m, w, h, y0, y1 - y0, h - 1));
    }
    // connected components of the binarised ink (4-connected)
    let on: Vec<bool> = m.iter().map(|&v| v > 0.35).collect();
    let mut seen = vec![false; w * h];
    // top, bottom (exclusive), pixels, touches the left/right edge, right end (exclusive), sum of rows
    let mut comps: Vec<Comp> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    for start in 0..w * h {
        if !on[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let (mut top, mut bot, mut n, mut right, mut sum_y) = (h, 0usize, 0usize, 0usize, 0usize);
        let mut edge = false;
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            top = top.min(y);
            bot = bot.max(y + 1);
            right = right.max(x + 1);
            sum_y += y;
            n += 1;
            edge |= x == 0 || x + 1 == w;
            let mut push = |j: usize| {
                if on[j] && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            };
            if x > 0 {
                push(i - 1);
            }
            if x + 1 < w {
                push(i + 1);
            }
            if y > 0 {
                push(i - w);
            }
            if y + 1 < h {
                push(i + w);
            }
        }
        if n >= 4 {
            comps.push((top, bot, n, edge, right, sum_y));
        }
    }
    if comps.is_empty() {
        return None;
    }
    // scenery reaching into the crop from its sides (a flag outline, the box border) does not set
    // the line, unless there is nothing else
    let inner: Vec<&Comp> = comps.iter().filter(|c| !c.3).collect();
    let pool: Vec<&Comp> = if inner.is_empty() { comps.iter().collect() } else { inner };
    // the line is set by the tall components (glyph bodies), not by dots, dashes or specks
    fn bodies(pool: Vec<&Comp>) -> (usize, Vec<&Comp>) {
        let tallest = pool.iter().map(|c| c.1 - c.0).max().unwrap_or(0);
        (tallest, pool.into_iter().filter(|c| (c.1 - c.0) * 2 >= tallest).collect())
    }
    let (tallest, body) = bodies(pool);
    let total: usize = body.iter().map(|c| c.2).sum();
    if total < 6 || tallest < 4 {
        return None;
    }
    if let Rows::Tail { tail, height } = rows {
        // the ending's glyph bodies (at least three of them, else the whole line's): the centre
        // of their ink, `height` rows around it
        let end = body.iter().map(|c| c.4).max().unwrap_or(w);
        let last: Vec<&Comp> = body.iter().copied().filter(|c| c.4 + tail > end).collect();
        let set = if last.len() >= 3 { &last } else { &body };
        let (sy, n) = set.iter().fold((0usize, 0usize), |a, c| (a.0 + c.5, a.1 + c.2));
        let cy = sy as f32 / n.max(1) as f32;
        return Some(resample_rows(&m, w, h, cy - height / 2.0 + 0.5, height, h - 1));
    }
    let wmedian = |key: &dyn Fn(&Comp) -> usize| -> usize {
        let mut v: Vec<(usize, usize)> = body.iter().map(|c| (key(c), c.2)).collect();
        v.sort_unstable();
        let mut acc = 0;
        for (val, wt) in &v {
            acc += wt;
            if acc * 2 >= total {
                return *val;
            }
        }
        v.last().map(|x| x.0).unwrap_or(0)
    };
    let top = wmedian(&|c| c.0);
    let bot = wmedian(&|c| c.1);
    if bot <= top + 3 {
        return None;
    }
    let (y0, y1) = (top.saturating_sub(1), (bot + 1).min(h));
    Some(resample_rows(&m, w, h, y0 as f32, (y1 - y0) as f32, y1 - 1))
}

/// A connected component of a crop's ink: top, bottom (exclusive), pixels, whether it touches the
/// crop's left or right edge, right end (exclusive), sum of its pixels' rows.
type Comp = (usize, usize, usize, bool, usize, usize);

/// Rows `y0 .. y0 + bh` of an `w` x `h` ink map (bilinear; `y0` may be fractional and the rows
/// may reach past the crop, which reads as its nearest row up to `last_row`), scaled to `H` rows,
/// the width in proportion.
fn resample_rows(m: &[f32], w: usize, h: usize, y0: f32, bh: f32, last_row: usize) -> Band {
    let last_row = last_row.min(h - 1);
    let scale = H as f32 / bh;
    let bw = ((w as f32 * scale).round() as usize).max(1);
    let mut data = vec![0f32; H * bw];
    for oy in 0..H {
        let sy = (((oy as f32 + 0.5) / scale - 0.5).clamp(0.0, bh - 1.0) + y0).clamp(0.0, last_row as f32);
        let ya = sy.floor() as usize;
        let yb = (ya + 1).min(last_row);
        let fy = sy - ya as f32;
        for ox in 0..bw {
            let sx = ((ox as f32 + 0.5) / scale - 0.5).clamp(0.0, (w - 1) as f32);
            let xa = sx.floor() as usize;
            let xb = (xa + 1).min(w - 1);
            let fx = sx - xa as f32;
            let v = m[ya * w + xa] * (1.0 - fx) * (1.0 - fy) + m[ya * w + xb] * fx * (1.0 - fy) + m[yb * w + xa] * (1.0 - fx) * fy + m[yb * w + xb] * fx * fy;
            data[oy * bw + ox] = v;
        }
    }
    Band { w: bw, data }
}

/// How well glyph `g` explains the ink columns [s, e): its best correlation placed at the group's
/// start or centred on it, within two columns either way (the same in learning and reading).
pub fn group_score(g: &Glyph, band: &Band, s: usize, e: usize) -> f32 {
    group_score_by(g, band, s, e, |x| g.ncc(band, x))
}

/// `group_score` with the glyph's correlation at a column taken from `ncc` (a reading keeps them,
/// `NccMemo`): the same columns in the same order.
fn group_score_by(g: &Glyph, band: &Band, s: usize, e: usize, mut ncc: impl FnMut(usize) -> f32) -> f32 {
    if g.word {
        return word_score(g, band, s, e);
    }
    let gw = (e - s) as i32;
    let centred = s as i32 + (gw - g.w as i32) / 2;
    let mut best = -1f32;
    for base in [s as i32, centred] {
        for dx in -2..=2 {
            let x = base + dx;
            if x >= 0 && (x as usize) + g.w <= band.w {
                best = best.max(ncc(x as usize));
            }
        }
    }
    best
}

/// A whole word's correlation with columns `s..e` resampled to its width: what
/// `g.ncc_window(&resample_cols(band, s, e, g.w))` gives (the same values summed in the same
/// order), without the resampled copy.
fn word_score(g: &Glyph, band: &Band, s: usize, e: usize) -> f32 {
    let w = g.w;
    if w == 0 || band.w == 0 || g.zn.len() != H * w {
        return g.ncc_window(&resample_cols(band, s, e, w));
    }
    let span = (e.saturating_sub(s)).max(1) as f32;
    let cols: Vec<(usize, usize, f32)> = (0..w)
        .map(|x| {
            let sx = (s as f32 + (x as f32 + 0.5) * span / w as f32 - 0.5).clamp(0.0, (band.w.max(1) - 1) as f32);
            let xa = sx.floor() as usize;
            let xb = (xa + 1).min(band.w - 1);
            (xa, xb, sx - xa as f32)
        })
        .collect();
    let (mut sum, mut sum2, mut st) = (0f32, 0f32, 0f32);
    for y in 0..H {
        let row = &band.data[y * band.w..(y + 1) * band.w];
        let tz = &g.zn[y * w..(y + 1) * w];
        for (&(xa, xb, f), &z) in cols.iter().zip(tz) {
            let v = row[xa] * (1.0 - f) + row[xb] * f;
            sum += v;
            sum2 += v * v;
            st += v * z;
        }
    }
    let n = (H * w) as f32;
    let var = sum2 - sum * sum / n;
    if var <= 1e-6 {
        return 0.0;
    }
    st / var.sqrt()
}

/// The correlations of every glyph at every column of one band, as a reading asks for them: eight
/// columns at a time (`Glyph::ncc8`) and kept, since the reading's groups ask for the same columns
/// again and again. Each value is exactly `Glyph::ncc`'s.
struct NccMemo {
    /// per glyph: one value per column it fits at (NaN: not taken yet); empty until asked
    rows: Vec<Vec<f32>>,
}

impl NccMemo {
    fn new(glyphs: usize) -> NccMemo {
        NccMemo { rows: vec![Vec::new(); glyphs] }
    }

    /// `g.ncc(band, x)` of glyph `gi`, for a column it fits at (`x + g.w <= band.w`).
    fn get(&mut self, gi: usize, g: &Glyph, band: &Band, x: usize) -> f32 {
        let last = band.w - g.w;
        let row = &mut self.rows[gi];
        if row.is_empty() {
            *row = vec![f32::NAN; last + 1];
        }
        if row[x].is_nan() {
            if last >= 7 && g.zn.len() == H * g.w {
                let x0 = x.min(last - 7);
                row[x0..x0 + 8].copy_from_slice(&g.ncc8(band, x0));
            } else {
                row[x] = g.ncc(band, x);
            }
        }
        row[x]
    }
}

/// One character of a field's font.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Glyph {
    pub ch: String,
    pub w: usize,
    /// H x w ink, row-major, quantised to 0..=255
    pub data: Vec<u8>,
    /// samples averaged into it
    pub n: usize,
    /// a whole word (`vocab::field_words`): matched after resampling a group to `w` columns
    #[serde(default)]
    pub word: bool,
    #[serde(skip)]
    zn: Vec<f32>,
}

/// Columns `s..e` of a band resampled to `w` columns (linear in x), H x w row-major.
pub fn resample_cols(band: &Band, s: usize, e: usize, w: usize) -> Vec<f32> {
    let mut out = vec![0f32; H * w.max(1)];
    let span = (e.saturating_sub(s)).max(1) as f32;
    for x in 0..w {
        let sx = (s as f32 + (x as f32 + 0.5) * span / w as f32 - 0.5).clamp(0.0, (band.w.max(1) - 1) as f32);
        let xa = sx.floor() as usize;
        let xb = (xa + 1).min(band.w - 1);
        let f = sx - xa as f32;
        for y in 0..H {
            out[y * w + x] = band.at(xa, y) * (1.0 - f) + band.at(xb, y) * f;
        }
    }
    out
}

impl Glyph {
    fn prepare(&mut self) {
        let v: Vec<f32> = self.data.iter().map(|&b| b as f32 / 255.0).collect();
        let mean = v.iter().sum::<f32>() / v.len().max(1) as f32;
        let mut z: Vec<f32> = v.iter().map(|x| x - mean).collect();
        let norm = z.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
        z.iter_mut().for_each(|x| *x /= norm);
        self.zn = z;
    }

    /// Normalised cross-correlation with a window of the glyph's size (H x w, row-major).
    pub fn ncc_window(&self, v: &[f32]) -> f32 {
        let n = v.len() as f32;
        let (mut s, mut s2, mut st) = (0f32, 0f32, 0f32);
        for (a, b) in v.iter().zip(&self.zn) {
            s += a;
            s2 += a * a;
            st += a * b;
        }
        let var = s2 - s * s / n;
        if var <= 1e-6 {
            return 0.0;
        }
        st / var.sqrt()
    }

    /// Normalised cross-correlation with the band at column `x` (window as wide as the glyph).
    pub fn ncc(&self, band: &Band, x: usize) -> f32 {
        if x + self.w > band.w {
            return -1.0;
        }
        let n = (H * self.w) as f32;
        let (mut s, mut s2, mut st) = (0f32, 0f32, 0f32);
        for y in 0..H {
            let row = &band.data[y * band.w + x..y * band.w + x + self.w];
            let tz = &self.zn[y * self.w..(y + 1) * self.w];
            for (a, b) in row.iter().zip(tz) {
                s += a;
                s2 += a * a;
                st += a * b;
            }
        }
        let var = s2 - s * s / n;
        if var <= 1e-6 {
            return 0.0;
        }
        st / var.sqrt()
    }

    /// `ncc(band, x)` for the eight columns `x0 .. x0 + 8` at once (the glyph must fit at all of
    /// them: `x0 + 7 + w <= band.w`): every column's sums are taken in `ncc`'s order, side by side.
    fn ncc8(&self, band: &Band, x0: usize) -> [f32; 8] {
        use crate::lanes::F4;
        let w = self.w;
        debug_assert!(x0 + 7 + w <= band.w && self.zn.len() == H * w);
        let (mut s0, mut s1, mut q0, mut q1, mut t0, mut t1) = (F4::zero(), F4::zero(), F4::zero(), F4::zero(), F4::zero(), F4::zero());
        for y in 0..H {
            let row = &band.data[y * band.w + x0..y * band.w + x0 + w + 7];
            let tz = &self.zn[y * w..(y + 1) * w];
            for (i, &z) in tz.iter().enumerate() {
                let z = F4::splat(z);
                let a0 = F4::load(&row[i..]);
                let a1 = F4::load(&row[i + 4..]);
                s0 = s0.add(a0);
                q0 = q0.add(a0.mul(a0));
                t0 = t0.add(a0.mul(z));
                s1 = s1.add(a1);
                q1 = q1.add(a1.mul(a1));
                t1 = t1.add(a1.mul(z));
            }
        }
        let n = (H * w) as f32;
        let (s, q, t) = ([s0.to_array(), s1.to_array()], [q0.to_array(), q1.to_array()], [t0.to_array(), t1.to_array()]);
        let mut out = [0f32; 8];
        for (k, o) in out.iter_mut().enumerate() {
            let (s, s2, st) = (s[k / 4][k % 4], q[k / 4][k % 4], t[k / 4][k % 4]);
            let var = s2 - s * s / n;
            *o = if var <= 1e-6 { 0.0 } else { st / var.sqrt() };
        }
        out
    }
}

/// The font of one field.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GlyphSet {
    pub field: Field,
    pub ink: Ink,
    pub glyphs: Vec<Glyph>,
    /// lowest correlation a glyph is accepted at
    pub accept: f32,
    /// gap (in band columns) that is a space (`NO_SPACE`: the field has none)
    #[serde(deserialize_with = "de_space")]
    pub space: usize,
    /// second opinion on the character of a glyph group (fields with enough samples)
    #[serde(default)]
    pub net: Option<GlyphNet>,
    /// how the text line's rows are found (the way the set was learnt)
    #[serde(default)]
    pub rows: Rows,
    /// a closed vocabulary drawn right-aligned at a fixed place: its words are matched where the
    /// text ends (`spot_read`), not read glyph by glyph
    #[serde(default)]
    pub spot: Option<Spot>,
    /// per glyph: its character's output in `net`
    #[serde(skip)]
    class_of: Vec<Option<usize>>,
    /// the glyphs of punctuation (".", ",", ":", "："), in order: a speck that one of them fits is text
    #[serde(skip)]
    punct: Vec<usize>,
}

/// The space gap of a field without spaces: no gap is that wide.
pub const NO_SPACE: usize = 1 << 30;

/// Fields read by spotting their words (`GlyphSet::spot_read`): a closed vocabulary drawn
/// right-aligned at one place and size. The intro's stage name sits over the moving stage, whose
/// edges broke the glyph-by-glyph reading into pieces.
pub fn spotted(field: Field) -> bool {
    field == Field::IntroStage
}

/// Where a spotted field's text ends in its band, and how far it may be off (band columns).
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Spot {
    pub end: f32,
    pub tol: f32,
}

/// How far from the learnt end a spotted word may end (band columns, about a pixel each).
const SPOT_TOL: f32 = 6.0;

/// How much wider or narrower than its template a spotted word may be read (a capture scaled a
/// little differently).
const SPOT_STRETCH: f32 = 0.03;

/// How much better than the next word the spotted word must correlate.
const SPOT_MARGIN: f32 = 0.03;

/// Columns `s..e` of a band (fractional; columns outside the band are no ink) resampled to `w`
/// columns, H x w row-major.
fn resample_span(band: &Band, s: f32, e: f32, w: usize) -> Vec<f32> {
    let w = w.max(1);
    let mut out = vec![0f32; H * w];
    if band.w == 0 {
        return out;
    }
    let span = (e - s).max(1.0);
    for x in 0..w {
        let sx = s + (x as f32 + 0.5) * span / w as f32 - 0.5;
        if sx < -0.5 || sx > band.w as f32 - 0.5 {
            continue;
        }
        let sx = sx.clamp(0.0, (band.w - 1) as f32);
        let xa = sx.floor() as usize;
        let xb = (xa + 1).min(band.w - 1);
        let f = sx - xa as f32;
        for y in 0..H {
            out[y * w + x] = band.at(xa, y) * (1.0 - f) + band.at(xb, y) * f;
        }
    }
    out
}

/// A word's best correlation ending within `sp.tol` of `sp.end`, at its template's width times
/// 1 +- `stretch`; with the end and width it is best at. Steps of two columns, then the best
/// one's neighbours.
pub fn spot_score(g: &Glyph, band: &Band, sp: Spot, stretch: f32) -> (f32, f32, f32) {
    let w0 = g.w as f32;
    let dw = (w0 * stretch).max(1.0);
    let mut first: Vec<(f32, f32)> = Vec::new();
    let mut e = sp.end - sp.tol;
    while e <= sp.end + sp.tol + 1e-3 {
        let mut w = w0 - dw;
        while w <= w0 + dw + 1e-3 {
            first.push((e, w));
            w += 2.0;
        }
        e += 2.0;
    }
    let mut best = (-1f32, sp.end, w0);
    for (r, (e, w)) in span_scores(g, band, &first).into_iter().zip(first) {
        if r > best.0 {
            best = (r, e, w);
        }
    }
    let (_, e0, ww) = best;
    let mut near: Vec<(f32, f32)> = Vec::with_capacity(8);
    for de in [-1.0f32, 0.0, 1.0] {
        for dd in [-1.0f32, 0.0, 1.0] {
            if de != 0.0 || dd != 0.0 {
                near.push((e0 + de, ww + dd));
            }
        }
    }
    for (r, (e, w)) in span_scores(g, band, &near).into_iter().zip(near) {
        if r > best.0 {
            best = (r, e, w);
        }
    }
    best
}

/// The columns `resample_span(band, s, e, w)` interpolates: per output column the two band columns
/// and the weight of the second (`None`: outside the band, no ink).
fn span_cols(band: &Band, s: f32, e: f32, w: usize) -> Vec<Option<(usize, usize, f32)>> {
    let w = w.max(1);
    if band.w == 0 {
        return vec![None; w];
    }
    let span = (e - s).max(1.0);
    (0..w)
        .map(|x| {
            let sx = s + (x as f32 + 0.5) * span / w as f32 - 0.5;
            if sx < -0.5 || sx > band.w as f32 - 0.5 {
                return None;
            }
            let sx = sx.clamp(0.0, (band.w - 1) as f32);
            let xa = sx.floor() as usize;
            let xb = (xa + 1).min(band.w - 1);
            Some((xa, xb, sx - xa as f32))
        })
        .collect()
}

/// For each (end, width): `g.ncc_window(&resample_span(band, end - width, end, g.w))`, four at a
/// time, each summed in that order (so each is the same, bit for bit) without the resampled copies.
fn span_scores(g: &Glyph, band: &Band, cands: &[(f32, f32)]) -> Vec<f32> {
    let w = g.w.max(1);
    if g.zn.len() != H * w {
        return cands.iter().map(|&(e, ww)| g.ncc_window(&resample_span(band, e - ww, e, g.w))).collect();
    }
    let mut out = Vec::with_capacity(cands.len());
    for chunk in cands.chunks(4) {
        // (a short last chunk repeats its first candidate; the repeats are dropped)
        let lane = |l: usize| chunk[l.min(chunk.len() - 1)];
        let cols: [Vec<Option<(usize, usize, f32)>>; 4] = std::array::from_fn(|l| {
            let (e, ww) = lane(l);
            span_cols(band, e - ww, e, w)
        });
        let (mut s, mut s2, mut st) = ([0f32; 4], [0f32; 4], [0f32; 4]);
        for y in 0..H {
            let row = &band.data[y * band.w..(y + 1) * band.w];
            let tz = &g.zn[y * w..(y + 1) * w];
            for (x, &z) in tz.iter().enumerate() {
                for l in 0..4 {
                    let v = match cols[l][x] {
                        Some((xa, xb, f)) => row[xa] * (1.0 - f) + row[xb] * f,
                        None => 0.0,
                    };
                    s[l] += v;
                    s2[l] += v * v;
                    st[l] += v * z;
                }
            }
        }
        let n = (H * w) as f32;
        for l in 0..chunk.len() {
            let var = s2[l] - s[l] * s[l] / n;
            out.push(if var <= 1e-6 { 0.0 } else { st[l] / var.sqrt() });
        }
    }
    out
}

/// Spaces as written by any build: older font files used `usize::MAX / 4` of a 64-bit build, which
/// does not fit the browser build's 32-bit usize.
fn de_space<'de, D: serde::Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
    let v = u64::deserialize(d)?;
    Ok(v.min(NO_SPACE as u64) as usize)
}

/// Weight of the network's -ln p in the reading cost (the template term is (1 - ncc) * 3).
const NET_WEIGHT: f32 = 0.35;

/// The network's term for a glyph it has no output for (a whole word, a rare character): -ln 0.5.
const NET_NEUTRAL: f32 = 0.69;

/// The network of a field: which character a glyph group is, from a window of the band centred
/// on the group.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GlyphNet {
    /// the character of each output
    pub classes: Vec<String>,
    /// window width in band columns
    pub win: usize,
    pub mlp: crate::mlp::Mlp,
}

impl GlyphNet {
    /// Output probabilities for the glyph group `s..e` of a band.
    pub fn probs(&self, band: &Band, s: usize, e: usize) -> Vec<f32> {
        self.mlp.probs(&glyph_window(band, (s + e) as f32 / 2.0, self.win, 0))
    }
}

/// The network's input: `win` columns of the band centred at column `centre` (zero outside the
/// band), shifted `dy` rows, normalised to zero mean and unit variance (contrast does not matter,
/// as with the templates' correlation).
pub fn glyph_window(band: &Band, centre: f32, win: usize, dy: i32) -> Vec<f32> {
    let x0 = (centre - win as f32 / 2.0).round() as i32;
    let mut v = vec![0f32; H * win];
    for y in 0..H {
        let sy = y as i32 + dy;
        if sy < 0 || sy >= H as i32 {
            continue;
        }
        for x in 0..win {
            let sx = x0 + x as i32;
            if sx >= 0 && (sx as usize) < band.w {
                v[y * win + x] = band.at(sx as usize, sy as usize);
            }
        }
    }
    let n = v.len() as f32;
    let mean = v.iter().sum::<f32>() / n;
    let var = v.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / n;
    let sd = var.sqrt().max(1e-3);
    v.iter_mut().for_each(|x| *x = (*x - mean) / sd);
    v
}

/// The part of a crop a field's text is in: a scoreboard stat cell holds its icon above the
/// "x08" digits, the reader takes the lower half only.
pub fn text_part(field: Field, crop: &Frame) -> std::borrow::Cow<'_, Frame> {
    match field {
        Field::SbStat if crop.height >= 8 => {
            let y0 = (crop.height * 45 / 100) as i32;
            std::borrow::Cow::Owned(crop.crop(crate::frame::Rect::new(0, y0, crop.width as i32, crop.height as i32)))
        }
        // the lobby's "Xパワー:2512.2": the number right of the colon
        Field::XPower if crop.width >= 40 => {
            let x0 = (crop.width * 46 / 100) as i32;
            std::borrow::Cow::Owned(crop.crop(crate::frame::Rect::new(x0, 0, crop.width as i32, crop.height as i32)))
        }
        _ => std::borrow::Cow::Borrowed(crop),
    }
}

impl GlyphSet {
    /// Ink runs wider than this are two or more glyphs touching and get split (`pieces`): a bit
    /// more than a typical glyph of the set. Not the widest glyph: the timer's kanji (延長中！) are
    /// as wide as two digits. A wide glyph cut in two is put back together by the reading DP.
    pub fn split_width(&self) -> usize {
        let mut w: Vec<usize> = self.glyphs.iter().map(|g| g.w).collect();
        if w.is_empty() {
            return H;
        }
        w.sort_unstable();
        let typical = w[(w.len() * 3 / 4).min(w.len() - 1)];
        (typical as f32 * 1.3) as usize + 2
    }

    pub fn prepare(&mut self) {
        for g in &mut self.glyphs {
            g.prepare();
        }
        self.class_of = self.glyphs.iter().map(|g| self.net.as_ref().and_then(|n| n.classes.iter().position(|c| *c == g.ch))).collect();
        self.punct = self.glyphs.iter().enumerate().filter(|(_, g)| matches!(g.ch.as_str(), "." | "," | ":" | "：")).map(|(i, _)| i).collect();
        if let Some(net) = &mut self.net {
            net.mlp.prepare();
        }
    }

    /// The band of a crop, its rows found the way the set was learnt.
    pub fn band(&self, crop: &Frame) -> Option<Band> {
        field_band(self.field, crop, self.ink, self.rows)
    }

    /// Read a crop: the glyph sequence that explains the line's ink best (the word found where the
    /// text ends, for a spotted field).
    pub fn read(&self, crop: &Frame) -> Line {
        match (self.band(crop), self.spot) {
            (Some(b), Some(sp)) => self.spot_read(&b, sp),
            (Some(b), None) => self.read_band(&b),
            (None, _) => Line::default(),
        }
    }

    /// The word of a spotted field: every word correlated where the text ends (`spot_score`); the
    /// best one when it is good enough and clearly better than the next word.
    pub fn spot_read(&self, band: &Band, sp: Spot) -> Line {
        let mut best: Option<(usize, f32)> = None;
        let mut second = f32::MIN;
        for (gi, g) in self.glyphs.iter().enumerate() {
            let (r, _, _) = spot_score(g, band, sp, SPOT_STRETCH);
            match best {
                Some((_, b)) if r <= b => second = second.max(r),
                _ => {
                    if let Some((_, b)) = best {
                        second = second.max(b);
                    }
                    best = Some((gi, r));
                }
            }
        }
        match best {
            Some((gi, r)) if r >= self.accept && r - second >= SPOT_MARGIN => Line { text: self.glyphs[gi].ch.clone(), score: r },
            _ => Line::default(),
        }
    }

    pub fn read_band(&self, band: &Band) -> Line {
        if self.glyphs.is_empty() || band.w == 0 {
            return Line::default();
        }
        let col = band.col_ink();
        let max_gw = self.glyphs.iter().map(|g| g.w).max().unwrap_or(H);
        let ps = pieces(&col, self.split_width());
        let k = ps.len();
        if k == 0 {
            return Line::default();
        }
        let total_ink: f32 = ps.iter().map(|p| p.2).sum::<f32>().max(1.0);
        let peak = col_peak(&col);
        let mut memo = NccMemo::new(self.glyphs.len());
        const INF: f32 = 1e30;
        // dp[j]: pieces 0..j read (as glyphs or left out)
        let mut dp = vec![INF; k + 1];
        let mut back: Vec<(usize, Option<(usize, f32)>)> = vec![(usize::MAX, None); k + 1];
        dp[0] = 0.0;
        for j in 0..k {
            if dp[j] >= INF {
                continue;
            }
            // leave piece j out (stray ink, an icon): costs its share of the line's ink; ink touching the
            // crop's left or right edge is mostly scenery (a flag outline, the box border)
            let at_edge = ps[j].0 == 0 || ps[j].1 >= band.w;
            // a small piece that a small glyph fits well (the "." of "2381.4") is text, not a speck:
            // leaving it out costs as much as any glyph
            let speck_glyph = ps[j].2 < SPECK_INK
                && self.punct.iter().any(|&gi| {
                    let g = &self.glyphs[gi];
                    let gw = (ps[j].1 - ps[j].0) as f32;
                    let pw = g.w as f32;
                    gw <= pw + (pw * 0.15).max(3.0) && gw >= pw * 0.4 - 2.0 && group_score_by(g, band, ps[j].0, ps[j].1, |x| memo.get(gi, g, band, x)) >= self.accept.max(0.85)
                });
            let skip = if speck_glyph && !at_edge { 6.0 * ps[j].2 / total_ink + 1.0 } else { skip_cost(ps[j].2, total_ink, at_edge) };
            let c = dp[j] + skip + cut_cost_at(&ps, j, &col, peak);
            if c < dp[j + 1] {
                dp[j + 1] = c;
                back[j + 1] = (j, None);
            }
            for b in j + 1..=k {
                let (s, e) = (ps[j].0, ps[b - 1].1);
                let gw = (e - s) as f32;
                if gw > max_gw as f32 * 1.6 + 4.0 {
                    break;
                }
                let max_gap = (j + 1..b).map(|q| ps[q].0 - ps[q - 1].1).max().unwrap_or(0);
                let mut best: Option<(usize, f32, f32)> = None; // glyph, score, cost
                let mut probs: Option<Vec<f32>> = None;
                for (gi, g) in self.glyphs.iter().enumerate() {
                    let pw = g.w as f32;
                    let (lo, hi) = if g.word { (pw * 0.75 - 3.0, pw * 1.3 + 3.0) } else { (pw * 0.4 - 2.0, pw + (pw * 0.15).max(3.0)) };
                    if gw > hi || gw < lo {
                        continue;
                    }
                    if b > j + 1 && max_gap as f32 > pw * 0.5 {
                        continue;
                    }
                    let r = group_score_by(g, band, s, e, |x| memo.get(gi, g, band, x));
                    if r < self.accept {
                        continue;
                    }
                    let mut cost = (1.0 - r) * 3.0 + ((gw - pw) / pw.max(H as f32 / 3.0)).powi(2) * 2.0;
                    if let Some(net) = &self.net {
                        let p = probs.get_or_insert_with(|| net.probs(band, s, e));
                        cost += NET_WEIGHT
                            * match self.class_of.get(gi).copied().flatten() {
                                Some(c) => -(p[c] + 1e-4).ln(),
                                None => NET_NEUTRAL,
                            };
                    }
                    if best.map_or(true, |bb| cost < bb.2) {
                        best = Some((gi, r, cost));
                    }
                }
                if let Some((gi, r, cost)) = best {
                    let c = dp[j] + cost + cut_cost_at(&ps, j, &col, peak);
                    if c < dp[b] {
                        dp[b] = c;
                        back[b] = (j, Some((gi, r)));
                    }
                }
            }
        }
        let mut picks: Vec<(usize, usize, usize, f32)> = Vec::new(); // start, end, glyph, score
        let mut j = k;
        while j > 0 {
            let (pj, pick) = back[j];
            if pj == usize::MAX {
                break;
            }
            if let Some((gi, r)) = pick {
                picks.push((ps[pj].0, ps[j - 1].1, gi, r));
            }
            j = pj;
        }
        picks.reverse();
        if picks.is_empty() {
            return Line::default();
        }
        let mut text = String::new();
        let mut last_end: Option<usize> = None;
        let mut ssum = 0f32;
        let mut covered = 0f32;
        for &(s, e, gi, r) in &picks {
            if let Some(le) = last_end {
                if s > le + self.space {
                    text.push(' ');
                }
            }
            text.push_str(&self.glyphs[gi].ch);
            last_end = Some(e);
            ssum += r;
            covered += col[s..e].iter().sum::<f32>();
        }
        let score = (ssum / picks.len() as f32) * (covered / total_ink).clamp(0.0, 1.0);
        Line { text, score }
    }
}

/// Glyph sets of all fields that have one.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GlyphFonts {
    pub sets: Vec<GlyphSet>,
    #[serde(skip)]
    by_field: HashMap<Field, usize>,
}

impl GlyphFonts {
    pub fn from_json(s: &str) -> anyhow::Result<GlyphFonts> {
        let mut f: GlyphFonts = serde_json::from_str(s)?;
        f.prepare();
        Ok(f)
    }

    pub fn prepare(&mut self) {
        self.by_field.clear();
        for (i, s) in self.sets.iter_mut().enumerate() {
            s.prepare();
            self.by_field.insert(s.field, i);
        }
    }

    pub fn get(&self, f: Field) -> Option<&GlyphSet> {
        self.by_field.get(&f).map(|&i| &self.sets[i])
    }

    /// The filled count box's set also reads with the count set's glyphs: in a clear picture a
    /// filled box's digits look like a normal box's, and the count set was learnt from far more
    /// samples; the filled glyphs add the faint white-on-colour look. (Its network stays the one
    /// learnt on filled boxes.) Nothing to do without both sets. For a freshly learnt set.
    pub fn add_count_glyphs_to_filled(&mut self) {
        let (Some(&c), Some(&f)) = (self.by_field.get(&Field::Count), self.by_field.get(&Field::CountFilled)) else { return };
        let extra: Vec<Glyph> = self.sets[c].glyphs.clone();
        let set = &mut self.sets[f];
        let before = set.glyphs.len();
        set.glyphs.extend(extra);
        set.glyphs.sort_by(|a, b| a.ch.cmp(&b.ch));
        eprintln!("count_filled: {before} glyphs learnt on filled boxes + {} of the count set", set.glyphs.len() - before);
        self.prepare();
    }

    /// `data/glyphs/fonts.json` (the file named by `S3_GLYPH_FONTS` instead, for trying a rebuilt
    /// font before it replaces that one).
    pub fn load_default() -> anyhow::Result<GlyphFonts> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(p) = std::env::var_os("S3_GLYPH_FONTS") {
            let p = std::path::PathBuf::from(p);
            return GlyphFonts::from_json(&std::fs::read_to_string(&p).map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))?);
        }
        GlyphFonts::from_json(&crate::config::read_data_string("glyphs/fonts.json").map_err(|e| anyhow::anyhow!("glyphs/fonts.json: {e}"))?)
    }
}

/// Text reader from glyph templates; fields without a glyph set go to `fallback` (or read empty).
pub struct GlyphReader {
    pub fonts: GlyphFonts,
    pub fallback: Option<std::sync::Arc<dyn TextReader>>,
}

impl TextReader for GlyphReader {
    fn read(&self, items: &[TextItem<'_>]) -> Vec<Line> {
        let mut out = vec![Line::default(); items.len()];
        let mut rest: Vec<usize> = Vec::new();
        for (i, it) in items.iter().enumerate() {
            // a filled count box is read with the count font until it has a font of its own
            let set = self.fonts.get(it.field).or_else(|| if it.field == Field::CountFilled { self.fonts.get(Field::Count) } else { None });
            match set {
                Some(set) => out[i] = set.read(it.crop),
                None => rest.push(i),
            }
        }
        if let (Some(fb), false) = (&self.fallback, rest.is_empty()) {
            let sub: Vec<TextItem> = rest.iter().map(|&i| TextItem::new(items[i].field, items[i].crop, items[i].ocr_scale)).collect();
            for (k, l) in fb.read(&sub).into_iter().enumerate() {
                out[rest[k]] = l;
            }
        }
        out
    }

    /// Every crop is read on its own; only an OCR fallback for fields without a font batches.
    fn batches(&self) -> bool {
        self.fallback.as_ref().map_or(false, |f| f.batches())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draw a few blocky glyphs into a crop and read them back.
    fn draw(text: &[u8; 3], shapes: &HashMap<u8, Vec<&str>>) -> Frame {
        let (w, h) = (60usize, 24usize);
        let mut f = Frame::new(w, h, vec![30u8; w * h * 3]);
        for (k, c) in text.iter().enumerate() {
            let rows = &shapes[c];
            for (y, row) in rows.iter().enumerate() {
                for (x, ch) in row.chars().enumerate() {
                    if ch == '#' {
                        for dy in 0..2 {
                            for dx in 0..2 {
                                f.set_px(4 + k * 18 + x * 2 + dx, 4 + y * 2 + dy, [255, 255, 255]);
                            }
                        }
                    }
                }
            }
        }
        f
    }

    /// Reading of labelled samples kept out of learning: `S3_GLYPH_EVAL="intro_stage|DIR"` (a
    /// recorder directory, `analyze --harvest-text` or tools that write its format)
    /// `cargo test --release --lib glyphs::tests::eval -- --ignored --nocapture`; the font is
    /// `S3_GLYPH_FONTS` or the data folder's.
    #[test]
    #[ignore]
    fn eval() {
        let spec = std::env::var("S3_GLYPH_EVAL").expect("S3_GLYPH_EVAL=field|dir");
        let (field, dir) = spec.split_once('|').unwrap();
        let field = Field::from_name(field).expect("field name");
        let fonts = GlyphFonts::load_default().unwrap();
        let set = fonts.get(field).expect("no glyph set");
        let dir = std::path::Path::new(dir);
        let (mut n, mut same, mut empty) = (0, 0, 0);
        let mut runs: Vec<String> = std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).filter_map(|e| e.file_name().to_str().and_then(|s| s.strip_suffix(".jsonl")).map(|s| s.to_string())).collect();
        runs.sort();
        for run in runs {
            for (s, crop) in crate::text::load_samples(dir, &run).unwrap() {
                if s.field != field {
                    continue;
                }
                let Some(label) = crate::vocab::canonical_label(field, &s.text, s.score) else { continue };
                let got = set.read(&crop);
                n += 1;
                if crate::vocab::same_meaning(field, &got.text, &label) {
                    same += 1;
                } else {
                    if got.text.is_empty() {
                        empty += 1;
                    }
                    eprintln!("  {run}@{}: {label:?} -> {:?} ({:.3})", s.offset, got.text, got.score);
                }
            }
        }
        eprintln!("{}: {same} of {n} read as their label ({:.1}%), {empty} not read", field.name(), same as f64 * 100.0 / n.max(1) as f64);
    }

    /// Debugging aid: `S3_GLYPH_PROBE="feed|a.png;b.png" cargo test --release --lib probe -- --ignored --nocapture`
    /// prints each crop's band, ink pieces, reading and where the field's whole words fit best.
    #[test]
    #[ignore]
    fn probe() {
        let spec = std::env::var("S3_GLYPH_PROBE").expect("S3_GLYPH_PROBE=field|png;png");
        let (field, files) = spec.split_once('|').unwrap();
        let field = Field::from_name(field).expect("field name");
        let fonts = GlyphFonts::load_default().unwrap();
        let set = fonts.get(field).expect("no glyph set");
        eprintln!("{} glyphs, split {} accept {} space {}", set.glyphs.len(), set.split_width(), set.accept, set.space);
        for g in set.glyphs.iter().filter(|g| g.word) {
            eprintln!("  word {} w {} n {}", g.ch, g.w, g.n);
        }
        for f in files.split(';') {
            let (crop, _) = crate::frame::load_image(std::path::Path::new(f)).unwrap();
            let line = set.read(&crop);
            let Some(band) = set.band(&crop) else {
                eprintln!("{f}: no band");
                continue;
            };
            let ps = debug_pieces(&band, set);
            eprintln!("{f}: {}x{} band w {} -> {:?} ({:.2})", crop.width, crop.height, band.w, line.text, line.score);
            if let Some(sp) = set.spot {
                let mut v: Vec<(f32, f32, &str)> = set.glyphs.iter().map(|g| { let (r, e, _) = spot_score(g, &band, sp, SPOT_STRETCH); (r, e, g.ch.as_str()) }).collect();
                v.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
                eprintln!("   spot (end {:.1}): {}", sp.end, v.iter().take(3).map(|(r, e, c)| format!("{c} {r:.3} @{e:.0}")).collect::<Vec<_>>().join(", "));
                continue;
            }
            eprintln!("   pieces {:?}", ps.iter().map(|p| (p.0, p.1, p.2 as i32)).collect::<Vec<_>>());
            for g in set.glyphs.iter().filter(|g| g.word) {
                let mut best = (-1f32, 0usize, 0usize);
                for w in (g.w * 8 / 10)..=(g.w * 12 / 10) {
                    for x in 0..band.w.saturating_sub(w) {
                        let r = g.ncc_window(&resample_cols(&band, x, x + w, g.w));
                        if r > best.0 {
                            best = (r, x, w);
                        }
                    }
                }
                eprintln!("   word {} best ncc {:.3} at {}..{} (w {})", g.ch, best.0, best.1, best.1 + best.2, best.2);
            }
        }
    }

    #[test]
    fn learns_and_reads_blocky_digits() {
        let mut shapes: HashMap<u8, Vec<&str>> = HashMap::new();
        shapes.insert(b'1', vec!["..#..", ".##..", "..#..", "..#..", "..#..", "..#..", "..#..", ".###."]);
        shapes.insert(b'2', vec![".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#....", "#####"]);
        shapes.insert(b'7', vec!["#####", "....#", "...#.", "..#..", "..#..", ".#...", ".#...", ".#..."]);
        let texts: [&[u8; 3]; 6] = [b"127", b"271", b"712", b"177", b"222", b"721"];
        let mut samples = Vec::new();
        for t in texts.iter().cycle().take(18) {
            samples.push((String::from_utf8(t.to_vec()).unwrap(), draw(t, &shapes)));
        }
        let set = learn(Field::Count, &samples, 3, 2);
        assert_eq!(set.glyphs.len(), 3, "{:?}", set.glyphs.iter().map(|g| &g.ch).collect::<Vec<_>>());
        for t in [b"712", b"221", b"117"] {
            let line = set.read(&draw(t, &shapes));
            assert_eq!(line.text, String::from_utf8(t.to_vec()).unwrap(), "score {}", line.score);
            assert!(line.score > 0.8, "{}", line.score);
        }
    }

    /// A band and a glyph of pseudo-random ink (values that round differently when summed in
    /// another order).
    fn noise_band(w: usize, seed: u64) -> Band {
        let mut r = crate::mlp::Rng::new(seed);
        Band { w, data: (0..H * w).map(|_| (r.uniform() * 1.3 - 0.15).clamp(0.0, 1.0)).collect() }
    }

    fn noise_glyph(w: usize, seed: u64, word: bool) -> Glyph {
        let mut r = crate::mlp::Rng::new(seed);
        let mut g = Glyph { ch: "x".into(), w, data: (0..H * w).map(|_| (r.uniform() * 255.0) as u8).collect(), n: 1, word, zn: Vec::new() };
        g.prepare();
        g
    }

    /// The faster correlations are the plain ones, bit for bit: eight columns at a time, kept
    /// columns, words without their resampled copy, spotted words four candidates at a time.
    #[test]
    fn fast_correlations_are_exact() {
        let bits = |v: f32| v.to_bits();
        for (bw, gw, seed) in [(120usize, 17usize, 1u64), (40, 33, 2), (64, 9, 3)] {
            let band = noise_band(bw, seed);
            let g = noise_glyph(gw, seed + 10, false);
            for x0 in 0..=bw - gw - 7 {
                let got = g.ncc8(&band, x0);
                for (k, v) in got.iter().enumerate() {
                    assert_eq!(bits(*v), bits(g.ncc(&band, x0 + k)), "ncc8 at {}", x0 + k);
                }
            }
            let mut memo = NccMemo::new(1);
            for x in (0..=bw - gw).rev() {
                assert_eq!(bits(memo.get(0, &g, &band, x)), bits(g.ncc(&band, x)), "memo at {x}");
            }
            for (s, e) in [(0usize, gw), (3, gw + 5), (bw - gw, bw), (5, 6)] {
                let plain = {
                    let gw = (e - s) as i32;
                    let centred = s as i32 + (gw - g.w as i32) / 2;
                    let mut best = -1f32;
                    for base in [s as i32, centred] {
                        for dx in -2..=2 {
                            let x = base + dx;
                            if x >= 0 && (x as usize) + g.w <= band.w {
                                best = best.max(g.ncc(&band, x as usize));
                            }
                        }
                    }
                    best
                };
                assert_eq!(bits(group_score(&g, &band, s, e)), bits(plain), "group {s}..{e}");
                let word = noise_glyph(gw + 4, seed + 20, true);
                assert_eq!(bits(group_score(&word, &band, s, e)), bits(word.ncc_window(&resample_cols(&band, s, e, word.w))), "word {s}..{e}");
            }
            // spotted words: ends past the band's end too (columns outside it are no ink)
            let word = noise_glyph(gw.min(bw / 2), seed + 30, true);
            let cands: Vec<(f32, f32)> = (0..11).map(|i| (bw as f32 - 6.0 + i as f32 * 1.5, word.w as f32 * (0.97 + i as f32 * 0.007))).collect();
            let fast = span_scores(&word, &band, &cands);
            for (k, &(e, w)) in cands.iter().enumerate() {
                assert_eq!(bits(fast[k]), bits(word.ncc_window(&resample_span(&band, e - w, e, word.w))), "span {k}");
            }
        }
    }
}
