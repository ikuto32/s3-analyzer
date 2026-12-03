//! The lobby's panels after a battle: the player's own result with the awards they got
//! ("ゲットした表彰", three white bars), and the challenge panel of an X Match or Anarchy (Series)
//! challenge (the wins and losses so far, as marks).
//!
//! Both are drawn at fixed places over the lobby for about a second and a half each, the awards
//! panel first. The awards are read as text (whole names, `Field::Award`); the challenge is read
//! from its marks alone: a won battle fills a circle of the upper row with a yellow WIN splat, a
//! lost one turns an orange squid of the lower row grey with an X. (The panel opens showing the
//! state before the battle and the battle's mark pops in a moment later: the pipeline keeps the
//! last steady reading.) The battle that ends a challenge shows another panel instead: the final
//! score over a grid of one cell per battle of the challenge (a yellow WIN or a purple LOSE, three
//! to a row), above the X power.

use super::*;
use crate::frame::bgr_to_hsv;

/// The lowest score an award bar's reading is taken at (measured 2026-11-28 on 4,970 bars: names
/// left out of the glyphs' learning read as another name at 0.67 at most; the right readings of
/// learnt names at 0.97 and more in 95 of 100, lower only in frames of the panel sliding in).
pub const AWARD_SURE: f32 = 0.8;

/// One reading of the challenge panel's marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChallengeMarks {
    /// circles filled with a WIN splat
    pub wins: u8,
    /// squids turned grey (lost battles)
    pub losses: u8,
    /// every loss mark, grey or orange (the losses a challenge allows: 3); 0 on the panel that
    /// ends a challenge, which draws none
    pub loss_slots: u8,
    /// the panel that ends the challenge (its battles as WIN / LOSE cells)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub done: bool,
}

/// A blob of a mask: its centre, pixel count and bounding box size.
#[derive(Clone, Copy, Debug)]
struct Blob {
    area: usize,
    w: usize,
    h: usize,
}

/// One reading of the lobby's money and rank panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CashLevel {
    pub cash: Option<u32>,
    pub level: Option<u32>,
}

/// Blobs of a mask (8-connected) at least `min_area` pixels large.
fn blobs(mask: &[bool], w: usize, h: usize, min_area: usize) -> Vec<Blob> {
    let mut seen = vec![false; mask.len()];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..mask.len() {
        if !mask[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let (mut n, mut x0, mut x1, mut y0, mut y1) = (0usize, usize::MAX, 0usize, usize::MAX, 0usize);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            n += 1;
            (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                    if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                        continue;
                    }
                    let j = ny as usize * w + nx as usize;
                    if mask[j] && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        if n >= min_area {
            out.push(Blob { area: n, w: x1 - x0 + 1, h: y1 - y0 + 1 });
        }
    }
    out
}

/// The mask with every pixel within `d` columns of a set one set too (letters joined into words).
fn dilate_rows(mask: &[bool], w: usize, h: usize, d: usize) -> Vec<bool> {
    let mut out = vec![false; mask.len()];
    for y in 0..h {
        let row = &mask[y * w..(y + 1) * w];
        let mut last: Option<usize> = None;
        for x in 0..w {
            if row[x] {
                last = Some(x);
            }
            if last.is_some_and(|l| x - l <= d) {
                out[y * w + x] = true;
            }
        }
        let mut next: Option<usize> = None;
        for x in (0..w).rev() {
            if row[x] {
                next = Some(x);
            }
            if next.is_some_and(|n| n - x <= d) {
                out[y * w + x] = true;
            }
        }
    }
    out
}

impl Detectors {
    /// The frame's pixel area relative to 1280x720 (blob sizes are measured at 720p).
    fn area_scale(&self, frame: &Frame) -> f64 {
        (frame.width * frame.height) as f64 / (crate::hud::REF_W * crate::hud::REF_H)
    }

    /// The lobby's own-result panel with its awards: the white "ゲットした表彰" heading on the
    /// dark panel, and the text boxes of its bars, three, two or one, top to bottom (a battle with
    /// no award shows no bar: nothing to read). The count is told by where the first bar ends
    /// (`Layout::award_ends`), and every bar of it must be white (not the panel sliding in).
    pub fn award_layout(&self, frame: &Frame) -> Option<Vec<Rect>> {
        let l = &self.layout;
        if !self.own_result_panel(frame) {
            return None;
        }
        let layouts: [Vec<Rect>; 3] = [l.award_bars.to_vec(), l.award_bars2.to_vec(), vec![l.award_bar1]];
        for (bars, (inside, outside)) in layouts.into_iter().zip(l.award_ends) {
            let ends_here = self.bright_in(frame, inside, 200) > 0.6 && self.dark_in(frame, outside, 70) > 0.6;
            if ends_here && bars.iter().all(|r| self.bright_in(frame, *r, 200) > 0.5) {
                return Some(bars);
            }
        }
        None
    }

    /// The lobby's own-result panel is on screen: its white "ゲットした表彰" heading on the dark
    /// panel (with or without awards under it).
    pub fn own_result_panel(&self, frame: &Frame) -> bool {
        let lab = self.layout.awards_label;
        let bright = self.bright_in(frame, lab, 200);
        (0.08..0.45).contains(&bright) && self.dark_in(frame, lab, 70) > 0.4
    }

    /// The lobby the own-result panel's header names ("Xマッチ", "バンカラマッチ(チャレンジ)"...):
    /// a stat.ink lobby key. (Read as a field of its own: the scoreboard's lobby glyphs were learnt
    /// from a box that holds "Xマッチ" whole but cuts the longer names, and read an Anarchy header
    /// as "Xマッチ" by the letters the two share.)
    pub fn read_panel_lobby(&self, frame: &Frame) -> Option<String> {
        let line = self.reader.read_one(Field::PanelLobby, &self.crop(frame, self.layout.own_lobby), 2.0);
        (line.score >= 0.8).then(|| lobby_from_text(&line.text)).flatten()
    }

    /// The award bars of the panel, top to bottom, read as text: the award each names, with the
    /// reading's score (`None` where the reading names none).
    pub fn read_awards(&self, frame: &Frame, bars: &[Rect]) -> Vec<Option<(String, f32)>> {
        let crops: Vec<Frame> = bars.iter().map(|r| self.crop(frame, *r)).collect();
        let items: Vec<TextItem> = crops.iter().map(|c| TextItem::new(Field::Award, c, 2.0)).collect();
        let lines = if items.is_empty() { Vec::new() } else { self.reader.read(&items) };
        // (a name the glyphs were never learnt from reads as the nearest learnt one at 0.51-0.67;
        // right readings score 0.97 and more but while the panel slides in: only sure ones count)
        lines.into_iter().map(|line| crate::vocab::award_key(&line.text).filter(|_| line.score >= AWARD_SURE).map(|k| (k.to_string(), line.score))).collect()
    }

    /// The lobby's money and rank panel after a battle: the orange "おカネ" label on its dark box;
    /// the rank where the green "ランク" label stands beside it.
    pub fn read_cash_level(&self, frame: &Frame) -> Option<CashLevel> {
        let l = &self.layout;
        let orange = hsv_frac(&self.crop(frame, l.cash_label), |h, s, v| (10..=25).contains(&h) && s > 150 && v > 150);
        // (and the yellow coin before the number: other screens have orange and dark there too)
        let coin = hsv_frac(&self.crop(frame, l.cash_coin), |h, s, v| (20..=35).contains(&h) && s > 120 && v > 170);
        if orange < 0.15 || coin < 0.3 || self.dark_in(frame, l.cash_box, 60) < 0.6 {
            return None;
        }
        let green = hsv_frac(&self.crop(frame, l.level_label), |h, s, v| (45..=65).contains(&h) && s > 150 && v > 150) >= 0.1;
        let cash_crop = self.crop(frame, l.cash);
        let level_crop = self.crop(frame, l.level);
        let mut items = vec![TextItem::new(Field::Cash, &cash_crop, 2.0)];
        if green {
            items.push(TextItem::new(Field::Level, &level_crop, 2.0));
        }
        let lines = self.reader.read(&items);
        let num = |line: &Line, max: u32| -> Option<u32> {
            let d = normalize_digits(&line.text);
            let d: String = d.chars().filter(|c| !c.is_whitespace() && *c != ',').collect();
            (line.score >= 0.7 && !d.is_empty() && d.chars().all(|c| c.is_ascii_digit())).then(|| d.parse::<u32>().ok()).flatten().filter(|v| *v <= max)
        };
        let cash = lines.first().and_then(|x| num(x, 9_999_999));
        let level = if green { lines.get(1).and_then(|x| num(x, 999)).filter(|v| *v >= 1) } else { None };
        (cash.is_some() || level.is_some()).then_some(CashLevel { cash, level })
    }

    /// The challenge panel's marks, when the panel is on screen: the dark panel with the white
    /// "WIN LOSE" labels, and at least one loss mark (the squids are drawn in every state).
    pub fn read_challenge(&self, frame: &Frame) -> Option<ChallengeMarks> {
        let l = &self.layout;
        if let Some(done) = self.read_challenge_done(frame) {
            return Some(done);
        }
        if self.dark_in(frame, l.challenge_panel, 50) < 0.8 {
            return None;
        }
        let lab = self.bright_in(frame, l.challenge_labels, 200);
        if !(0.12..0.7).contains(&lab) {
            return None;
        }
        let scale = self.area_scale(frame);
        let count = |r: Rect, pred: &dyn Fn(u8, u8, u8) -> bool, min_area: f64| -> usize {
            let c = self.crop(frame, r);
            let mask: Vec<bool> = c.data.chunks_exact(3).map(|p| {
                let [h, s, v] = bgr_to_hsv([p[0], p[1], p[2]]);
                pred(h, s, v)
            }).collect();
            blobs(&mask, c.width, c.height, (min_area * scale).max(4.0) as usize).len()
        };
        // a WIN splat is ~2,500-3,200 px yellow at 720p; an orange squid ~850 px, a grey X ~190 px
        let wins = count(l.challenge_wins, &|h, s, v| (23..=35).contains(&h) && s > 150 && v > 175, 900.0);
        let orange = count(l.challenge_losses, &|h, s, v| (5..=20).contains(&h) && s > 150 && v > 150, 400.0);
        let grey = count(l.challenge_losses, &|_, s, v| s < 31 && (115..=217).contains(&v), 100.0);
        // (a challenge allows three losses: a panel caught with a mark half drawn, or another dark
        // panel with grey letters, is no reading)
        if orange + grey != 3 || wins > 5 {
            return None;
        }
        Some(ChallengeMarks { wins: wins as u8, losses: grey as u8, loss_slots: 3, done: false })
    }

    /// The panel that ends a challenge: its upper part dark, and under the final score a cell per
    /// battle, the word WIN in yellow or LOSE in purple.
    fn read_challenge_done(&self, frame: &Frame) -> Option<ChallengeMarks> {
        let l = &self.layout;
        if self.dark_in(frame, l.challenge_done_top, 50) < 0.85 {
            return None;
        }
        let c = self.crop(frame, l.challenge_cells);
        let scale = self.area_scale(frame);
        let d = (8.0 * (frame.width as f64 / crate::hud::REF_W)).round().max(2.0) as usize;
        let words = |pred: &dyn Fn(u8, u8, u8) -> bool| -> Option<usize> {
            let mask: Vec<bool> = c.data.chunks_exact(3).map(|p| {
                let [h, s, v] = bgr_to_hsv([p[0], p[1], p[2]]);
                pred(h, s, v)
            }).collect();
            // a word's letters joined are ~880-1,030 px, 55-75 px wide and ~16 px high at 720p; anything
            // else of those colours there (another screen's team panels) is no cell
            let joined = dilate_rows(&mask, c.width, c.height, d);
            let sx = frame.width as f64 / crate::hud::REF_W;
            let sy = frame.height as f64 / crate::hud::REF_H;
            let found = blobs(&joined, c.width, c.height, (150.0 * scale) as usize);
            let word = |b: &Blob| (40.0 * sx..95.0 * sx).contains(&(b.w as f64)) && (8.0 * sy..26.0 * sy).contains(&(b.h as f64)) && b.area as f64 >= 500.0 * scale;
            if found.iter().all(word) { Some(found.len()) } else { None }
        };
        let wins = words(&|h, s, v| (23..=35).contains(&h) && s > 150 && v > 175)?;
        let losses = words(&|h, s, v| (110..=140).contains(&h) && s > 90 && v > 140)?;
        if wins + losses == 0 || wins > 5 || losses > 3 {
            return None;
        }
        Some(ChallengeMarks { wins: wins as u8, losses: losses as u8, loss_slots: 0, done: true })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blobs_counts_separate_shapes() {
        let (w, h) = (20, 6);
        let mut m = vec![false; w * h];
        for y in 1..4 {
            for x in 1..4 {
                m[y * w + x] = true;
                m[y * w + x + 10] = true;
            }
        }
        m[5 * w + 19] = true;
        let b = blobs(&m, w, h, 2);
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].area, 9);
        assert_eq!((b[0].w, b[0].h), (3, 3));
    }
}
