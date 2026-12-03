//! The kill feed ("<name> をたおした！" bars at the bottom centre, two rows) followed from frame to
//! frame, and the kills counted from it.
//!
//! What is on screen (checked against stat.ink, see README): every bar announces one kill of the
//! player. A new bar appears in the lower row and pushes the one there up; a bar stays about five
//! seconds and the upper (older) one leaves first; nothing ever moves down.
//!
//! The bars are followed by what they look like, not by what a reader makes of them: a bar is known
//! to be there from its splat icon (`detectors`), and which bar it is from a small picture of its
//! name (`FeedSig`). Reading the text decided both before, and failed at ten readings a second: the
//! ending "をたおした！" was read in some frames and not in others of the same bar (a bar went
//! unread for most of its five seconds, or was lost and counted again), and names read differently
//! from frame to frame could not tell "the same two bars" from "the lower one moved up".

use crate::frame::Frame;

/// Size of a name's picture.
const SIG_W: usize = 48;
const SIG_H: usize = 10;
/// A feed bar's box in the 1280x720 frame is this wide; the text's ending "をたおした！" with the
/// gap before it takes this much of it.
const BOX_W: f32 = 301.0;
const ENDING_W: f32 = 70.0;
/// Columns of ink further apart than this are not one line of text (a speck at the box's edge).
const MAX_GAP: f32 = 14.0;
/// The line of text is centred here in the box (pixels of the 1280x720 frame from its left edge),
/// to within this much: a name's line sits up to 3 px to either side (ベースボール: 3 px right).
const CENTRE: f32 = 154.5;
const OFF_CENTRE: f32 = 1.5;

/// What a feed bar's name looks like: its width and a small normalised picture of it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FeedSig {
    /// width of the name in pixels of the 1280x720 frame
    pub w: f32,
    /// `SIG_W` x `SIG_H`, zero mean, unit length
    pub v: Vec<f32>,
}

/// Whiteness of every pixel of a bar's box (white text on the dark bar), as the readers' white ink.
fn whiteness(c: &Frame) -> Vec<f32> {
    c.data
        .chunks_exact(3)
        .map(|p| {
            let mn = p[0].min(p[1]).min(p[2]) as f32;
            let mx = p[0].max(p[1]).max(p[2]) as f32;
            ((mn - 0.6 * (mx - mn) - 90.0) / 120.0).clamp(0.0, 1.0)
        })
        .collect()
}

/// Where the line of text starts and ends in a bar's box (columns, end exclusive): the widest
/// stretch of inked columns with no gap wider than a space, on the rows the text is drawn on (the
/// scenery shows white under the bar's lower edge and past its slanted ends). The line is centred
/// in the bar: ink reaching further on one side than on the other is scenery, and the longer side
/// is cut back to the shorter one plus the slack of `OFF_CENTRE`. The cut is gradual: with a hard
/// limit (all of the excess cut off once the line's middle was 3 px off) a line sitting right on
/// the limit was whole in one frame and cut in the next, its name 7 px narrower, and that bar was
/// taken for a new one (three battles of the test recordings counted a kill twice).
fn text_extent(ink: &[f32], w: usize, h: usize) -> Option<(f32, f32)> {
    let k = w as f32 / BOX_W;
    let (r0, r1) = (h * 7 / 37, (h * 28 / 37).max(h * 7 / 37 + 1));
    let on: Vec<bool> = (0..w).map(|x| (r0..r1).map(|y| ink[y * w + x]).sum::<f32>() >= 1.0).collect();
    let gap = (MAX_GAP * k).round() as usize;
    let mut best: Option<(usize, usize)> = None;
    let mut x = 0;
    while x < w {
        if !on[x] {
            x += 1;
            continue;
        }
        let s = x;
        let mut e = x + 1;
        let mut q = x + 1;
        while q < w && q - e <= gap {
            if on[q] {
                e = q + 1;
            }
            q += 1;
        }
        if best.map_or(true, |(a, b)| e - s > b - a) {
            best = Some((s, e));
        }
        x = e;
    }
    let (x0, x1) = best?;
    let (mut x0, mut x1) = (x0 as f32, x1 as f32);
    let c = CENTRE * k;
    if ((x0 + x1) / 2.0 - c).abs() > OFF_CENTRE * k {
        let half = (c - x0).min(x1 - c);
        if half < 8.0 * k {
            return None;
        }
        let reach = half + 2.0 * OFF_CENTRE * k;
        x0 = x0.max(c - reach);
        x1 = x1.min(c + reach);
    }
    Some((x0, x1))
}

/// Where the line of text of a feed bar's box starts and ends, in pixels of the 1280x720 frame
/// from the box's left edge (for checking the layout).
pub fn feed_extent(c: &Frame) -> Option<(f32, f32)> {
    let k = c.width as f32 / BOX_W;
    text_extent(&whiteness(c), c.width, c.height).map(|(a, b)| (a / k, b / k))
}

/// The picture of the name in a feed bar's box (the box right of the splat icons, any scale), or
/// None when there is no line of text to find.
pub fn feed_sig(c: &Frame) -> Option<FeedSig> {
    let (w, h) = (c.width, c.height);
    if w < 40 || h < 12 {
        return None;
    }
    let k = w as f32 / BOX_W;
    let ink = whiteness(c);
    let (x0, x1) = text_extent(&ink, w, h)?;
    let name_end = x1 - ENDING_W * k;
    if name_end < x0 + 4.0 * k {
        return None;
    }
    // rows: a window of the text's height around the ink's centre on the rows the text is drawn
    // on (the two rows' boxes hold the text a pixel apart; scenery under the bar's edge is left out)
    let (r0, r1) = (h * 6 / 37, (h * 30 / 37).max(h * 6 / 37 + 1));
    let (mut sy, mut sn) = (0f32, 0f32);
    for y in r0..r1 {
        let r: f32 = (x0.max(0.0) as usize..(name_end as usize).min(w)).map(|x| ink[y * w + x]).sum();
        sy += r * y as f32;
        sn += r;
    }
    if sn < 4.0 {
        return None;
    }
    let mid = h as f32 * 17.5 / 37.0;
    let cy = (sy / sn + 0.5).clamp(mid - 2.0 * k, mid + 2.0 * k);
    let th = h as f32 * 22.0 / 37.0;
    let y0 = cy - th / 2.0;
    // the name's box as SIG_W x SIG_H cells, each the mean of the ink it covers
    let mut v = vec![0f32; SIG_W * SIG_H];
    let (nx0, nw) = (x0, name_end - x0);
    for oy in 0..SIG_H {
        let (ya, yb) = (y0 + th * oy as f32 / SIG_H as f32, y0 + th * (oy + 1) as f32 / SIG_H as f32);
        for ox in 0..SIG_W {
            let (xa, xb) = (nx0 + nw * ox as f32 / SIG_W as f32, nx0 + nw * (ox + 1) as f32 / SIG_W as f32);
            let (mut s, mut n) = (0f32, 0f32);
            let mut y = ya.floor().max(0.0) as usize;
            while (y as f32) < yb && y < h {
                let wy = ((y as f32 + 1.0).min(yb) - (y as f32).max(ya)).max(0.0);
                let mut xx = xa.floor().max(0.0) as usize;
                while (xx as f32) < xb && xx < w {
                    let wx = ((xx as f32 + 1.0).min(xb) - (xx as f32).max(xa)).max(0.0);
                    s += ink[y * w + xx] * wx * wy;
                    n += wx * wy;
                    xx += 1;
                }
                y += 1;
            }
            v[oy * SIG_W + ox] = if n > 0.0 { s / n } else { 0.0 };
        }
    }
    let mean = v.iter().sum::<f32>() / v.len() as f32;
    v.iter_mut().for_each(|a| *a -= mean);
    let norm = v.iter().map(|a| a * a).sum::<f32>().sqrt();
    if norm < 0.3 {
        return None;
    }
    v.iter_mut().for_each(|a| *a /= norm);
    Some(FeedSig { w: nw / k, v })
}

impl FeedSig {
    /// How alike two names look: 1 for the same picture, around 0 for unrelated ones; 0 when the
    /// names differ in width by more than a few pixels (a character is 14 or more). The pictures
    /// are compared with a cell of slack either way: a line found a pixel off (video compression
    /// moves its edges from frame to frame) is still the same line.
    pub fn sim(&self, other: &FeedSig) -> f32 {
        let wide = self.w.max(other.w);
        if (self.w - other.w).abs() > (0.06 * wide).max(4.0) {
            return 0.0;
        }
        let mut best = -1f32;
        for dy in -1i32..=1 {
            for dx in -1i32..=1 {
                let (mut ab, mut aa, mut bb) = (0f32, 0f32, 0f32);
                for y in 0..SIG_H as i32 {
                    let yb = y + dy;
                    if yb < 0 || yb >= SIG_H as i32 {
                        continue;
                    }
                    for x in 0..SIG_W as i32 {
                        let xb = x + dx;
                        if xb < 0 || xb >= SIG_W as i32 {
                            continue;
                        }
                        let a = self.v[y as usize * SIG_W + x as usize];
                        let b = other.v[yb as usize * SIG_W + xb as usize];
                        ab += a * b;
                        aa += a * a;
                        bb += b * b;
                    }
                }
                if aa > 1e-6 && bb > 1e-6 {
                    best = best.max(ab / (aa * bb).sqrt());
                }
            }
        }
        best
    }
}

/// Two pictures at least this alike are the same name. Measured on recordings: the same bar from
/// frame to frame is 0.9 or more (1 % of the frames lower, the median 1.00), bars with different
/// names of the same width are under 0.5, and nothing lies between 0.5 and 0.7.
const SAME: f32 = 0.6;
/// A bar is on screen for about five seconds (4.8-5.0 measured): one followed for longer than
/// `LIFE` has left, one younger than `YOUNG` is still there even when a frame does not show it.
const LIFE: f64 = 5.6;
const YOUNG: f64 = 4.4;

/// A feed bar as one frame shows it.
#[derive(Clone, Debug)]
pub struct FeedObs {
    pub sig: FeedSig,
    /// the name as the text reader made it out ("" when it read nothing usable)
    pub name: String,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Track {
    sig: FeedSig,
    /// the row it was last seen in
    row: usize,
    first: f64,
    last: f64,
    name: String,
}

/// A bar that looks new, waiting for a second frame to agree before it is taken as one.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Pending {
    sig: FeedSig,
    t: f64,
    name: String,
}

/// A kill counted from the feed.
#[derive(Clone, Debug, PartialEq)]
pub struct FeedKill {
    /// when its bar was first seen
    pub t: f64,
    pub name: String,
}

/// Follows the feed's bars through the frames and reports every new one once.
///
/// A bar that looks new is taken as one when two frames in a row show the same new picture, and,
/// while the bar that was in the lower row should still be on screen, only once that one is seen
/// in the upper row: a new bar always pushes the old one up. (Without that, something drawn over
/// a bar for a few frames, such as the respawn prompt crossing it, was a new bar, and the bar
/// itself another when it showed again.)
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct FeedTracker {
    tracks: Vec<Track>,
    /// a new-looking bar per row (0: upper, 1: lower)
    pending: [Option<Pending>; 2],
    /// frames in a row in which the lower bar's picture showed in the upper row too (two kills in
    /// a row of players with the same name), or in the upper row alone (the new bar not yet drawn)
    moved: u32,
    last_t: Option<f64>,
}

fn better_name(a: &str, b: &str) -> bool {
    b.chars().count() > a.chars().count()
}

impl Track {
    fn see(&mut self, t: f64, row: usize, o: &FeedObs) {
        // the picture follows the bar slowly (noise averages out, a wrong frame does little)
        let mut v: Vec<f32> = self.sig.v.iter().zip(&o.sig.v).map(|(a, b)| a * 0.8 + b * 0.2).collect();
        let n = v.iter().map(|a| a * a).sum::<f32>().sqrt().max(1e-6);
        v.iter_mut().for_each(|a| *a /= n);
        self.sig.v = v;
        self.sig.w = self.sig.w * 0.8 + o.sig.w * 0.2;
        self.last = t;
        self.row = row;
        if better_name(&self.name, &o.name) {
            self.name = o.name.clone();
        }
    }
}

impl FeedTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// The bar last seen in `row` (the newest one).
    fn in_row(&self, row: usize) -> Option<usize> {
        self.tracks.iter().rposition(|k| k.row == row)
    }

    fn start(&mut self, row: usize, p: &Pending, o: &FeedObs, t: f64) -> FeedKill {
        let name = if better_name(&p.name, &o.name) { o.name.clone() } else { p.name.clone() };
        let mut k = Track { sig: p.sig.clone(), row, first: p.t, last: t, name: name.clone() };
        k.see(t, row, o);
        self.tracks.push(k);
        FeedKill { t: p.t, name }
    }

    /// The bar that was in the lower row goes up; the one that was up there has left.
    fn move_up(&mut self, i: usize) {
        let gone: Vec<usize> = (0..self.tracks.len()).filter(|&j| j != i && self.tracks[j].row == 0).collect();
        self.tracks[i].row = 0;
        for j in gone.into_iter().rev() {
            self.tracks.remove(j);
        }
    }

    /// One frame with a readable HUD: the upper and the lower bar as seen (None: no bar there).
    /// Returns the kills whose bars are new.
    pub fn update(&mut self, t: f64, upper: Option<FeedObs>, lower: Option<FeedObs>) -> Vec<FeedKill> {
        let mut kills = Vec::new();
        // frames without a readable HUD (the map, the respawn view) do not age the bars
        if let Some(last) = self.last_t {
            let gap = t - last;
            if gap > 0.75 && gap < 30.0 {
                for k in &mut self.tracks {
                    k.first += gap - 0.5;
                    k.last += gap - 0.5;
                }
                for p in self.pending.iter_mut().flatten() {
                    p.t += gap - 0.5;
                }
            } else if !(0.0..30.0).contains(&gap) {
                self.tracks.clear();
                self.pending = [None, None];
            }
        }
        self.last_t = Some(t);
        self.tracks.retain(|k| t - k.first <= LIFE);
        let alike = |o: &FeedObs, k: &Track| o.sig.sim(&k.sig) >= SAME;
        // the bar of the lower row, and whether the upper row shows it now (it was pushed up)
        let low = self.in_row(1);
        let low_is_up = match (&upper, low) {
            (Some(u), Some(i)) => alike(u, &self.tracks[i]) && self.in_row(0).map_or(true, |j| !alike(u, &self.tracks[j]) || t - self.tracks[j].first >= YOUNG),
            _ => false,
        };

        // ---- the lower row: where every new bar appears
        let mut lower_same = false;
        match (&lower, low) {
            (Some(o), Some(i)) if alike(o, &self.tracks[i]) => {
                self.tracks[i].see(t, 1, o);
                self.pending[1] = None;
                lower_same = true;
            }
            (Some(o), _) => {
                // another picture than the lower row's bar (or no bar was there): new when a
                // second frame shows it too
                match self.pending[1].take() {
                    Some(p) if o.sig.sim(&p.sig) >= SAME => {
                        let young = low.filter(|&i| t - self.tracks[i].first < YOUNG);
                        match young {
                            // the old bar should still be on screen: it must have gone up
                            Some(i) if low_is_up => {
                                self.move_up(i);
                                kills.push(self.start(1, &p, o, t));
                            }
                            // not seen up there: something is over the bar; wait
                            Some(_) => self.pending[1] = Some(p),
                            None => {
                                if let Some(i) = low {
                                    if low_is_up {
                                        self.move_up(i);
                                    } else {
                                        self.tracks.remove(i);
                                    }
                                }
                                kills.push(self.start(1, &p, o, t));
                            }
                        }
                    }
                    _ => self.pending[1] = Some(Pending { sig: o.sig.clone(), t, name: o.name.clone() }),
                }
            }
            (None, _) => self.pending[1] = None,
        }

        // ---- the upper row: only ever a bar that was in the lower row
        let up = self.in_row(0);
        let low = self.in_row(1);
        let mut moved = false;
        match (&upper, up) {
            (Some(u), Some(j)) if alike(u, &self.tracks[j]) => {
                self.tracks[j].see(t, 0, u);
                self.pending[0] = None;
            }
            (Some(u), _) => {
                match low.filter(|&i| alike(u, &self.tracks[i])) {
                    Some(i) => {
                        // the lower row's bar shows up here. With the same picture still below, a
                        // bar with the same name came in under it; with nothing below, the new bar
                        // is not drawn yet. Either way it has moved once two frames agree.
                        moved = lower_same || lower.is_none();
                        if moved && self.moved >= 1 {
                            self.move_up(i);
                            let i = self.in_row(0).unwrap();
                            self.tracks[i].see(t, 0, u);
                            if let (true, Some(lo)) = (lower_same, lower.as_ref()) {
                                let p = Pending { sig: lo.sig.clone(), t, name: lo.name.clone() };
                                kills.push(self.start(1, &p, lo, t));
                            }
                            moved = false;
                        }
                        self.pending[0] = None;
                    }
                    None => {
                        // a bar never seen below (it came while the HUD was not readable): a kill too
                        match self.pending[0].take() {
                            Some(p) if u.sig.sim(&p.sig) >= SAME => {
                                if let Some(j) = up {
                                    self.tracks.remove(j);
                                }
                                kills.push(self.start(0, &p, u, t));
                            }
                            _ => self.pending[0] = Some(Pending { sig: u.sig.clone(), t, name: u.name.clone() }),
                        }
                    }
                }
            }
            (None, _) => self.pending[0] = None,
        }
        self.moved = if moved { self.moved + 1 } else { 0 };
        kills
    }

    /// Forget everything (a new battle).
    pub fn reset(&mut self) {
        *self = FeedTracker::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up name picture: a pattern from `seed`, `w` pixels wide.
    fn sig(seed: u32, w: f32) -> FeedSig {
        let mut s = seed.wrapping_mul(2_654_435_761).wrapping_add(12345);
        let mut v: Vec<f32> = (0..SIG_W * SIG_H)
            .map(|_| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((s >> 16) & 0xff) as f32 / 255.0
            })
            .collect();
        let mean = v.iter().sum::<f32>() / v.len() as f32;
        v.iter_mut().for_each(|a| *a -= mean);
        let n = v.iter().map(|a| a * a).sum::<f32>().sqrt();
        v.iter_mut().for_each(|a| *a /= n);
        FeedSig { w, v }
    }

    fn obs(seed: u32, w: f32) -> Option<FeedObs> {
        Some(FeedObs { sig: sig(seed, w), name: format!("n{seed}") })
    }

    /// Frames every 0.1 s: (upper, lower) as name seeds (0: no bar); the times (in tenths of a
    /// second) and names the kills were reported with.
    fn run(frames: &[(u32, u32)]) -> Vec<(i32, String)> {
        let mut tr = FeedTracker::new();
        let mut out = Vec::new();
        for (i, &(u, l)) in frames.iter().enumerate() {
            let t = i as f64 * 0.1;
            let o = |s: u32| if s == 0 { None } else { obs(s, 60.0 + (s % 7) as f32 * 9.0) };
            for k in tr.update(t, o(u), o(l)) {
                out.push(((k.t * 10.0).round() as i32, k.name));
            }
        }
        out
    }

    fn rep(x: (u32, u32), n: usize) -> Vec<(u32, u32)> {
        vec![x; n]
    }

    /// Ink of a bar's box (301 x 37) with a line of text on columns `x0..x1`, and specks elsewhere.
    fn line(x0: usize, x1: usize, specks: &[(usize, usize)]) -> Vec<f32> {
        let (w, h) = (301usize, 37usize);
        let mut ink = vec![0f32; w * h];
        for y in 10..26 {
            // letters 10 px wide with 4 px between them: no gap wider than a space
            for x in x0..x1 {
                if (x - x0) % 14 < 10 || x + 2 >= x1 {
                    ink[y * w + x] = 1.0;
                }
            }
            for &(a, b) in specks {
                for x in a..b {
                    ink[y * w + x] = 1.0;
                }
            }
        }
        ink
    }

    #[test]
    fn the_line_of_text_is_found_between_the_scenery() {
        let ext = |x0, x1, specks: &[(usize, usize)]| text_extent(&line(x0, x1, specks), 301, 37);
        // a centred line is taken whole, and one within the slack too
        assert_eq!(ext(85, 224, &[]), Some((85.0, 224.0)));
        assert_eq!(ext(86, 225, &[]), Some((86.0, 225.0)));
        // scenery right of the line, close enough to count as its ink: cut back to the left side's
        // reach plus the slack
        assert_eq!(ext(85, 224, &[(230, 290)]), Some((85.0, 227.0)));
        assert_eq!(ext(85, 224, &[(20, 78)]), Some((82.0, 224.0)));
        // a speck far from the line is not part of it
        assert_eq!(ext(85, 224, &[(280, 284)]), Some((85.0, 224.0)));
        // ink at one edge of the box only is no line
        assert_eq!(ext(150, 290, &[]), None);
    }

    #[test]
    fn a_line_off_centre_keeps_its_width_from_frame_to_frame() {
        let ext = |x0, x1| text_extent(&line(x0, x1, &[]), 301, 37).unwrap();
        let spread = |lines: &[(usize, usize)]| {
            let widths: Vec<f32> = lines.iter().map(|&(a, b)| { let (x0, x1) = ext(a, b); x1 - x0 }).collect();
            widths.iter().cloned().fold(f32::MIN, f32::max) - widths.iter().cloned().fold(f32::MAX, f32::min)
        };
        // ベースボール をたおした！ sits 3 px right of the centre. The columns one of its bars was
        // found on, frame by frame (with the hard limit the last one was cut to 79-230, 8 px less):
        assert!(spread(&[(78, 237), (79, 236), (78, 236), (79, 238)]) <= 2.0);
        // a pixel more or less at either end: the name's width (the line less its ending) stays
        // within the 4 px that two pictures of one bar may differ by
        assert!(spread(&[(78, 237), (79, 237), (77, 237), (78, 238), (78, 236)]) <= 4.0);
        // and the same for a line left of the centre (あいちゃん: 76/77-229)
        let (a, b) = (ext(76, 229), ext(77, 229));
        assert!(((a.1 - a.0) - (b.1 - b.0)).abs() <= 1.0, "{a:?} {b:?}");
    }

    #[test]
    fn pictures_tell_names_apart() {
        assert!(sig(1, 80.0).sim(&sig(1, 80.0)) > 0.99);
        assert!(sig(1, 80.0).sim(&sig(2, 80.0)).abs() < 0.3);
        // the same picture at another width is another name
        assert_eq!(sig(1, 80.0).sim(&sig(1, 100.0)), 0.0);
        assert!(sig(1, 80.0).sim(&sig(1, 83.0)) > 0.99);
    }

    #[test]
    fn one_bar_is_one_kill() {
        // five seconds in the lower row, not drawn for 0.4 s in the middle
        let f = [rep((0, 0), 5), rep((0, 1), 20), rep((0, 0), 4), rep((0, 1), 26), rep((0, 0), 10)].concat();
        assert_eq!(run(&f), vec![(5, "n1".to_string())]);
        // a single frame of something bar-like is nothing
        assert_eq!(run(&[rep((0, 0), 3), rep((0, 9), 1), rep((0, 0), 3)].concat()), vec![]);
    }

    #[test]
    fn something_over_a_bar_is_not_a_new_bar() {
        // the respawn prompt crosses the bar for four frames (another picture, the same every
        // frame), then the bar shows again
        let f = [rep((0, 1), 20), rep((0, 9), 4), rep((0, 1), 24), rep((0, 0), 10)].concat();
        assert_eq!(run(&f), vec![(0, "n1".to_string())]);
        // the same over a bar in each row
        let f = [rep((0, 1), 10), rep((1, 2), 10), rep((1, 9), 4), rep((1, 2), 20)].concat();
        assert_eq!(run(&f).len(), 2);
    }

    #[test]
    fn a_new_bar_pushes_the_old_one_up() {
        // 1 alone, then 2 comes (1 moves up), then 3 comes (1 leaves, 2 moves up)
        let f = [rep((0, 1), 20), rep((1, 2), 15), rep((2, 3), 15), rep((0, 3), 20), rep((0, 0), 5)].concat();
        assert_eq!(run(&f), vec![(0, "n1".into()), (20, "n2".into()), (35, "n3".into())]);
        // the same with the rows unreadable for a frame while the bars move
        let f = [rep((0, 1), 20), rep((0, 0), 1), rep((1, 2), 15), rep((0, 0), 1), rep((2, 3), 15)].concat();
        assert_eq!(run(&f).len(), 3);
        // the old bar is drawn in the upper row a few frames before the new one is drawn below
        let f = [rep((0, 1), 20), rep((1, 0), 3), rep((1, 2), 15)].concat();
        assert_eq!(run(&f).len(), 2);
        // the upper row unreadable while the new bar comes in: counted once the old one is seen up
        // there, or once its time is up
        let f = [rep((0, 1), 20), rep((0, 2), 6), rep((1, 2), 10)].concat();
        assert_eq!(run(&f).len(), 2);
        let f = [rep((0, 1), 20), rep((0, 2), 40)].concat();
        assert_eq!(run(&f).len(), 2);
    }

    #[test]
    fn two_players_with_the_same_name() {
        // the second kill's bar looks like the first: the first is seen in the upper row
        let f = [rep((0, 1), 20), rep((1, 1), 20), rep((0, 1), 15)].concat();
        assert_eq!(run(&f).len(), 2);
        // and a bar that just stays is not two kills
        assert_eq!(run(&rep((0, 1), 48)).len(), 1);
        // three in a row: the third pushes the second up while the first is still young
        // three in a row: nothing changes on screen when the third comes in; it shows once the
        // upper row is still taken after the first bar's five seconds are over
        let f = [rep((0, 1), 15), rep((1, 1), 15), rep((1, 1), 30)].concat();
        assert_eq!(run(&f).len(), 3);
    }

    #[test]
    fn a_bar_that_outlives_five_seconds_is_another_kill() {
        // the same name again right as the first bar's time is up (no upper row to show it)
        let f = [rep((0, 1), 49), rep((0, 0), 2), rep((0, 1), 30)].concat();
        assert_eq!(run(&f).len(), 2);
    }

    #[test]
    fn a_bar_first_seen_in_the_upper_row() {
        // the HUD was away while the kill came in; two bars show when it is back
        assert_eq!(run(&rep((1, 2), 10)).len(), 2);
    }

    #[test]
    fn time_without_the_hud_does_not_age_the_bars() {
        let mut tr = FeedTracker::new();
        let mut n = 0;
        for i in 0..20 {
            n += tr.update(i as f64 * 0.1, None, obs(1, 70.0)).len();
        }
        // the map open for three seconds, the same bar still there after it
        for i in 0..20 {
            n += tr.update(5.0 + i as f64 * 0.1, None, obs(1, 70.0)).len();
        }
        assert_eq!(n, 1);
    }
}
