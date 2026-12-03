//! The eight player icons at the top of the battle screen (the "squid lamps"): who is splatted and
//! whose special is ready, for every player, allies and opponents alike.
//!
//! What the icons look like (measured on the test recordings, 1280x720 reference frame):
//! - Each icon is a squid-shaped badge filled with the team's ink colour, with the player's weapon
//!   drawn on it as the weapon's flat icon (60 px wide at normal size, centred at y 46), variant
//!   badge included. The centres are x 379, 437, 497, 555 (own team) and 724, 782, 842, 900.
//! - The icons of the team that leads are drawn larger (up to 1.16 times) and those of the other
//!   team smaller (down to 0.86 times). The icon next to the timer stays where it is; the others
//!   move outward or inward with the size: x = centre + n * 58.7 * (size - 1), n the number of
//!   icons between it and the timer's neighbour.
//! - A splatted player's icon loses its badge (the scene shows through), its weapon turns grey and
//!   a grey X is drawn over it until the respawn.
//! - While the special is ready the badge turns pale (pink, yellow, white in turns) and the weapon
//!   stays as it is.
//! - On the map screen and in the moments the HUD is hidden the icons are not drawn at all.
//!
//! So each icon is compared with what it looked like in the battle's first seconds after GO (every
//! player alive, no special ready yet): its reference. A living icon matches its reference
//! (correlation 0.85-0.98, whatever its weapon and whatever the scene behind it, because only the
//! badge's silhouette is compared); a splatted icon does not (under 0.45); a glowing icon keeps its
//! weapon (the weapon's part still matches) while the badge turns pale. The size of each team's
//! icons is followed by trying the neighbouring sizes now and then.

use crate::frame::Frame;

/// Icon centres (x) at normal size, own team then the other team, and their height.
pub const LAMP_CX: [f32; 8] = [379.0, 437.0, 497.0, 555.0, 724.0, 782.0, 842.0, 900.0];
pub const LAMP_CY: f32 = 46.0;
/// Distance between neighbouring icons at normal size.
const SPACING: f32 = 58.7;
/// How many icons lie between an icon and the one next to the timer (negative: to the left).
const OUTWARD: [f32; 8] = [-3.0, -2.0, -1.0, 0.0, 0.0, 1.0, 2.0, 3.0];
/// Side of the compared square (reference pixels at normal size), centred on the icon.
pub const SIDE: usize = 48;
const N: usize = SIDE * SIDE;
/// Icon sizes tried (relative to normal).
pub const SCALES: [f32; 19] = [0.84, 0.86, 0.88, 0.90, 0.92, 0.94, 0.96, 0.98, 1.0, 1.02, 1.04, 1.06, 1.08, 1.10, 1.12, 1.14, 1.16, 1.18, 1.20];
const NORMAL: usize = 8;

/// Where icon `k` is drawn (centre, reference coordinates) when its team's icons are `s` times
/// their normal size.
pub fn centre(k: usize, s: f32) -> (f32, f32) {
    (LAMP_CX[k] + OUTWARD[k] * SPACING * (s - 1.0), LAMP_CY)
}

/// The badge's silhouette in the compared square: a squid's head (narrow at the top) over a
/// rectangle; the corners beside the head show the scene.
fn in_silhouette(x: usize, y: usize) -> bool {
    // square row y is reference y = LAMP_CY - SIDE/2 + y (22..70); the head's tip is at 26
    let ry = y as f32 + (LAMP_CY - SIDE as f32 / 2.0);
    let half = (0.85 * (ry - 25.0) + 2.0).min(SIDE as f32 / 2.0);
    let dx = (x as f32 + 0.5 - SIDE as f32 / 2.0).abs();
    ry >= 25.0 && dx <= half
}

/// The X drawn over a splatted icon: points along its two strokes (square coordinates), the
/// crossing left out. The strokes run from (3, 4) to (45, 48) and from (45, 4) to (3, 46).
fn x_points() -> Vec<(usize, usize)> {
    let mut v = Vec::new();
    for i in 0..=20 {
        let f = i as f32 / 20.0;
        if (f - 0.5).abs() < 0.12 {
            continue;
        }
        v.push(((3.0 + 42.0 * f).round() as usize, (4.0 + 44.0 * f).round() as usize));
        v.push(((45.0 - 42.0 * f).round() as usize, (4.0 + 42.0 * f).round() as usize));
    }
    v
}

/// The square of icon `k` at size `s`, sampled from a frame of any size (bilinear), BGR.
pub fn sample(frame: &Frame, k: usize, s: f32, out: &mut [f32]) {
    let (cx, cy) = centre(k, s);
    let sx = frame.width as f32 / crate::hud::REF_W as f32;
    let sy = frame.height as f32 / crate::hud::REF_H as f32;
    let (w, h) = (frame.width as i32, frame.height as i32);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let rx = cx + (x as f32 + 0.5 - SIDE as f32 / 2.0) * s;
            let ry = cy + (y as f32 + 0.5 - SIDE as f32 / 2.0) * s;
            let fx = (rx * sx - 0.5).max(0.0);
            let fy = (ry * sy - 0.5).max(0.0);
            let x0 = (fx.floor() as i32).min(w - 1).max(0);
            let y0 = (fy.floor() as i32).min(h - 1).max(0);
            let x1 = (x0 + 1).min(w - 1);
            let y1 = (y0 + 1).min(h - 1);
            let (wx, wy) = (fx - x0 as f32, fy - y0 as f32);
            let p = |xx: i32, yy: i32| {
                let i = ((yy as usize) * frame.width + xx as usize) * 3;
                [frame.data[i] as f32, frame.data[i + 1] as f32, frame.data[i + 2] as f32]
            };
            let (a, b, c, d) = (p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1));
            let o = (y * SIDE + x) * 3;
            for ch in 0..3 {
                let top = a[ch] + (b[ch] - a[ch]) * wx;
                let bot = c[ch] + (d[ch] - c[ch]) * wx;
                out[o + ch] = top + (bot - top) * wy;
            }
        }
    }
}

/// Normalised correlation of `a` and `b` (BGR squares) over the pixels in `mask`, the three
/// channels together, each channel's mean taken out.
fn ncc(a: &[f32], b: &[f32], mask: &[bool]) -> f32 {
    let mut n = 0f32;
    let (mut ma, mut mb) = ([0f32; 3], [0f32; 3]);
    for (i, m) in mask.iter().enumerate() {
        if *m {
            n += 1.0;
            for c in 0..3 {
                ma[c] += a[i * 3 + c];
                mb[c] += b[i * 3 + c];
            }
        }
    }
    if n < 16.0 {
        return 0.0;
    }
    for c in 0..3 {
        ma[c] /= n;
        mb[c] /= n;
    }
    let (mut ab, mut aa, mut bb) = (0f32, 0f32, 0f32);
    for (i, m) in mask.iter().enumerate() {
        if *m {
            for c in 0..3 {
                let (x, y) = (a[i * 3 + c] - ma[c], b[i * 3 + c] - mb[c]);
                ab += x * y;
                aa += x * x;
                bb += y * y;
            }
        }
    }
    ab / (aa * bb).sqrt().max(1e-3)
}

fn hsv(p: &[f32]) -> (f32, f32) {
    let mx = p[0].max(p[1]).max(p[2]);
    let mn = p[0].min(p[1]).min(p[2]);
    (if mx > 0.0 { (mx - mn) / mx } else { 0.0 }, mx)
}

fn dist(p: &[f32], c: [f32; 3]) -> f32 {
    ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2) + (p[2] - c[2]).powi(2)).sqrt()
}

/// One icon in one frame.
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct LampRead {
    /// correlation with the icon's reference over the badge's silhouette (1: as at the start)
    pub fit: f32,
    /// the same over the weapon only (the badge's team-coloured pixels left out)
    pub art: f32,
    /// share of the badge's pixels still in the team colour
    pub badge: f32,
    /// share of the badge's pixels pale and bright (the glow of a ready special)
    pub pale: f32,
    /// the X: share of its stroke points that are grey, and how even their brightness is (0-1)
    pub x_grey: f32,
    pub x_even: f32,
}

/// The battle's icon references and the size each team's icons are drawn at.
// (kept with an open battle in the browser's storage, `pipeline::LiveState`)
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Lamps {
    /// squares (size 1) collected after GO for the references, per slot
    opening: Vec<[Vec<u8>; 8]>,
    refs: Option<Refs>,
    /// index into `SCALES` per team, and when the neighbouring sizes were last tried
    scale: [usize; 2],
    last_search: [f64; 2],
    #[serde(skip)]
    buf: Vec<f32>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Refs {
    px: Vec<Vec<f32>>,
    /// silhouette pixels; badge pixels (team colour in the reference); weapon pixels (the rest)
    mask: Vec<bool>,
    badge: Vec<Vec<bool>>,
    art: Vec<Vec<bool>>,
    team: [[f32; 3]; 2],
}

/// Squares collected before the references are made (a few seconds after GO at 8-10 a second).
const OPENING_FRAMES: usize = 40;
/// Rows of the square that show the squid's head above the weapon (reference y 28-38): where the
/// team colour is read.
const HEAD_ROWS: (usize, usize) = (6, 16);
/// Seconds between tries of the neighbouring sizes.
const SEARCH_EVERY: f64 = 0.5;

thread_local! {
    /// The size search takes the current size's fits from the reading (off only to check that both
    /// ways agree)
    static REUSE_FITS: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

impl Lamps {
    pub fn reset(&mut self) {
        *self = Lamps::default();
    }

    pub fn ready(&self) -> bool {
        self.refs.is_some()
    }

    /// Size of each team's icons (1: normal).
    pub fn scales(&self) -> [f32; 2] {
        [SCALES[self.scale[0]], SCALES[self.scale[1]]]
    }

    /// One frame of the battle's opening (HUD drawn, after GO): kept for the references, which are
    /// made once enough frames are in.
    pub fn add_opening(&mut self, frame: &Frame) -> bool {
        if self.refs.is_some() {
            return true;
        }
        let mut sq = vec![0f32; N * 3];
        let mut one: [Vec<u8>; 8] = Default::default();
        for (k, o) in one.iter_mut().enumerate() {
            sample(frame, k, 1.0, &mut sq);
            *o = sq.iter().map(|v| v.round().clamp(0.0, 255.0) as u8).collect();
        }
        self.opening.push(one);
        if self.opening.len() >= OPENING_FRAMES {
            self.build();
        }
        self.refs.is_some()
    }

    /// The references: per pixel the median of the opening squares (the ink splat of GO, the
    /// scene behind the icons and single odd frames fall out), the team colour as the most common
    /// strong colour of the team's four badges.
    pub fn build(&mut self) {
        if self.opening.len() < 5 {
            return;
        }
        let mask: Vec<bool> = (0..N).map(|i| in_silhouette(i % SIDE, i / SIDE)).collect();
        let mut px = Vec::with_capacity(8);
        let mut vals: Vec<u8> = Vec::with_capacity(self.opening.len());
        for k in 0..8 {
            let mut r = vec![0f32; N * 3];
            for (i, v) in r.iter_mut().enumerate() {
                vals.clear();
                vals.extend(self.opening.iter().map(|o| o[k][i]));
                vals.sort_unstable();
                *v = vals[vals.len() / 2] as f32;
            }
            px.push(r);
        }
        let mut team = [[0f32; 3]; 2];
        for (t, tc) in team.iter_mut().enumerate() {
            // the most common strong colour of the team's four references (hue bins of the saturated
            // silhouette pixels): the badges. Its strong core, not a paler shade, so that the glow's
            // pastel (whose yellow comes close to a lime team colour) does not count as the colour.
            let mut bins = vec![(0f32, [0f32; 3]); 24];
            let mut n_sil = 0f32;
            for r in &px[4 * t..4 * t + 4] {
                for i in 0..N {
                    if !mask[i] {
                        continue;
                    }
                    n_sil += 1.0;
                    let p = &r[i * 3..i * 3 + 3];
                    let (s, v) = hsv(p);
                    if s < 0.45 || v < 90.0 {
                        continue;
                    }
                    let h = crate::frame::bgr_to_hsv([p[0] as u8, p[1] as u8, p[2] as u8])[0] as usize;
                    let b = &mut bins[(h * 24 / 180).min(23)];
                    b.0 += 1.0;
                    for c in 0..3 {
                        b.1[c] += p[c];
                    }
                }
            }
            if let Some(b) = bins.iter().max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal)) {
                if b.0 >= 0.15 * n_sil {
                    *tc = [b.1[0] / b.0, b.1[1] / b.0, b.1[2] / b.0];
                    continue;
                }
            }
            // a pale team colour (cream, light yellow): the most common colour of the squid heads
            // (the badge above the weapon), in coarse colour cells
            // (in cell order: the sums below come out the same, to the last bit, in every run)
            let mut cells: std::collections::BTreeMap<(u8, u8, u8), (f32, [f32; 3])> = std::collections::BTreeMap::new();
            for r in &px[4 * t..4 * t + 4] {
                for i in 0..N {
                    let y = i / SIDE;
                    if !mask[i] || !(HEAD_ROWS.0..HEAD_ROWS.1).contains(&y) {
                        continue;
                    }
                    let p = &r[i * 3..i * 3 + 3];
                    if p[0].max(p[1]).max(p[2]) < 60.0 {
                        continue;
                    }
                    let key = ((p[0] / 24.0) as u8, (p[1] / 24.0) as u8, (p[2] / 24.0) as u8);
                    let e = cells.entry(key).or_insert((0.0, [0.0; 3]));
                    e.0 += 1.0;
                    for c in 0..3 {
                        e.1[c] += p[c];
                    }
                }
            }
            // a cell and its neighbours together (a colour on a cell border splits in two)
            let score = |k: &(u8, u8, u8)| -> f32 {
                let mut s = 0.0;
                for (o, v) in &cells {
                    if (o.0 as i32 - k.0 as i32).abs() <= 1 && (o.1 as i32 - k.1 as i32).abs() <= 1 && (o.2 as i32 - k.2 as i32).abs() <= 1 {
                        s += v.0;
                    }
                }
                s
            };
            if let Some(best) = cells.keys().max_by(|a, b| score(a).partial_cmp(&score(b)).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(b))) {
                let (n, sum) = cells.iter().filter(|(o, _)| (o.0 as i32 - best.0 as i32).abs() <= 1 && (o.1 as i32 - best.1 as i32).abs() <= 1 && (o.2 as i32 - best.2 as i32).abs() <= 1).fold((0f32, [0f32; 3]), |acc, (_, v)| (acc.0 + v.0, [acc.1[0] + v.1[0], acc.1[1] + v.1[1], acc.1[2] + v.1[2]]));
                if n > 0.0 {
                    *tc = [sum[0] / n, sum[1] / n, sum[2] / n];
                }
            }
        }
        let mut badge = Vec::with_capacity(8);
        let mut art = Vec::with_capacity(8);
        for (k, r) in px.iter().enumerate() {
            let tc = team[k / 4];
            let b: Vec<bool> = (0..N).map(|i| mask[i] && dist(&r[i * 3..i * 3 + 3], tc) < 60.0).collect();
            let a: Vec<bool> = (0..N).map(|i| mask[i] && !b[i]).collect();
            badge.push(b);
            art.push(a);
        }
        self.refs = Some(Refs { px, mask, badge, art, team });
        self.opening.clear();
        self.scale = [NORMAL; 2];
    }

    /// The team colours (BGR) the references were made with.
    pub fn team_colors(&self) -> Option<[[f32; 3]; 2]> {
        self.refs.as_ref().map(|r| r.team)
    }

    /// How well icon `k` matches its reference at size `s` (what `read` measures at the team's size).
    fn fit_at(&mut self, frame: &Frame, k: usize, s: f32) -> f32 {
        let Some(refs) = self.refs.as_ref() else { return 0.0 };
        self.buf.resize(N * 3, 0.0);
        sample(frame, k, s, &mut self.buf);
        ncc(&self.buf, &refs.px[k], &refs.mask)
    }

    /// Follow each team's icon size: now and then (or when its icons stop matching) the sizes
    /// next to the current one are tried, and the one its icons match best (summed over the icons
    /// that match at all) is taken.
    fn track_scale(&mut self, t: f64, frame: &Frame, fits: &[f32; 8]) {
        for team in 0..2 {
            let ks = 4 * team..4 * team + 4;
            let alive: Vec<usize> = ks.clone().filter(|&k| fits[k] > 0.5).collect();
            let weak = alive.iter().map(|&k| fits[k]).sum::<f32>() < 0.8 * alive.len().max(1) as f32;
            if t - self.last_search[team] < SEARCH_EVERY && !(weak && t - self.last_search[team] >= 0.1) {
                continue;
            }
            self.last_search[team] = t;
            let cur = self.scale[team];
            // all sizes when nothing matches at the current one, else the neighbours
            let range: Vec<usize> = if alive.is_empty() { (0..SCALES.len()).collect() } else { (cur.saturating_sub(2)..=(cur + 2).min(SCALES.len() - 1)).collect() };
            let mut best = (f32::MIN, cur);
            for si in range {
                let s = SCALES[si];
                let mut sum = 0f32;
                for k in ks.clone() {
                    // (at the current size the reading has just measured the icon: `fits`, the same
                    // number as sampling and comparing it again)
                    let fit = if si == cur && REUSE_FITS.with(|r| r.get()) { fits[k] } else { self.fit_at(frame, k, s) };
                    sum += fit.max(0.3);
                }
                // a small preference for staying (ties from splatted icons)
                if si == cur {
                    sum += 0.02;
                }
                if sum > best.0 {
                    best = (sum, si);
                }
            }
            self.scale[team] = best.1;
        }
    }

    /// Every icon of a battle frame (HUD drawn), once the references are made.
    pub fn read(&mut self, t: f64, frame: &Frame) -> Option<[LampRead; 8]> {
        let refs = self.refs.as_ref()?;
        // each icon's square at its team's size, kept for the reading below when the size stays
        let mut fits = [0f32; 8];
        let mut squares: Vec<Vec<f32>> = Vec::with_capacity(8);
        for k in 0..8 {
            let mut sq = vec![0f32; N * 3];
            sample(frame, k, SCALES[self.scale[k / 4]], &mut sq);
            fits[k] = ncc(&sq, &refs.px[k], &refs.mask);
            squares.push(sq);
        }
        let before = self.scale;
        self.track_scale(t, frame, &fits);
        let refs = self.refs.as_ref()?;
        let xs = x_points();
        let mut out = [LampRead::default(); 8];
        for (k, sq) in squares.iter_mut().enumerate() {
            let same = self.scale[k / 4] == before[k / 4];
            if !same {
                sample(frame, k, SCALES[self.scale[k / 4]], sq);
            }
            let sq: &[f32] = sq;
            let r = &refs.px[k];
            let fit = if same { fits[k] } else { ncc(sq, r, &refs.mask) };
            let art = ncc(&sq, r, &refs.art[k]);
            let tc = refs.team[k / 4];
            let (mut nb, mut inb, mut pale) = (0f32, 0f32, 0f32);
            for i in 0..N {
                if refs.badge[k][i] {
                    nb += 1.0;
                    let p = &sq[i * 3..i * 3 + 3];
                    if dist(p, tc) < 60.0 {
                        inb += 1.0;
                    }
                    let (sat, v) = hsv(p);
                    if v > 185.0 && sat < 0.45 {
                        pale += 1.0;
                    }
                }
            }
            let (mut grey, mut vs) = (0f32, Vec::with_capacity(xs.len()));
            for &(x, y) in &xs {
                let i = (y.min(SIDE - 1) * SIDE + x.min(SIDE - 1)) * 3;
                let (sat, v) = hsv(&sq[i..i + 3]);
                if sat < 0.22 {
                    grey += 1.0;
                }
                vs.push(v);
            }
            let mean = vs.iter().sum::<f32>() / vs.len().max(1) as f32;
            let sd = (vs.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / vs.len().max(1) as f32).sqrt();
            out[k] = LampRead {
                fit,
                art,
                badge: if nb > 0.0 { inb / nb } else { 0.0 },
                pale: if nb > 0.0 { pale / nb } else { 0.0 },
                x_grey: grey / xs.len().max(1) as f32,
                x_even: (1.0 - sd / 60.0).clamp(0.0, 1.0),
            };
        }
        Some(out)
    }
}

// ------------------------------------------------------------------------------ the map screen

/// The map screen (X) hides the top bar but crosses out every splatted player: on the name tags
/// (the player bottom left, the teammates at the d-pad places) and on the opponents' panel rows
/// (top right) two lines in a light team colour run corner to corner. Line ends per map row,
/// relative to the row's first ability disc (`gear::MAP_ROWS`), measured on the test recordings'
/// map screens (crossed: the player splatted before and after a short look at the map).
const MAP_LINES: [[((f32, f32), (f32, f32)); 2]; 8] = [
    [((-155.0, 12.0), (66.0, -43.0)), ((-156.0, -44.0), (66.0, 5.0))],
    [((-156.0, 9.0), (66.0, -46.0)), ((-158.0, -40.0), (65.0, 15.0))],
    [((-156.0, 9.0), (66.0, -46.0)), ((-156.0, -40.0), (66.0, 15.0))],
    [((-153.0, 16.0), (69.0, -40.0)), ((-154.0, -41.0), (68.0, 16.0))],
    [((-94.0, 15.0), (43.0, -20.0)), ((-94.0, -16.0), (43.0, 17.0))],
    [((-93.0, 18.0), (43.0, -15.0)), ((-94.0, -16.0), (43.0, 17.0))],
    [((-93.0, 18.0), (43.0, -15.0)), ((-94.0, -20.0), (43.0, 14.0))],
    [((-94.0, 15.0), (43.0, -20.0)), ((-94.0, -20.0), (43.0, 14.0))],
];

/// How clearly map row `row` is crossed out (0-1): per line, the share of its points that stand out
/// as a light line (the brightest pixel across its width at least 130 and 20 above the pixels
/// 5 px above and below it), at the best of a few heights; the weaker of the two lines. Crossed
/// rows give 0.65-0.9, plain ones at most 0.4 (an opponent's row drawn light while the player
/// waits to respawn included: its pixels around the line are as light as the line).
pub fn map_cross(frame: &Frame, row: usize) -> f32 {
    let sx = frame.width as f32 / crate::hud::REF_W as f32;
    let sy = frame.height as f32 / crate::hud::REF_H as f32;
    let (ax, ay) = crate::gear::MAP_ROWS[row];
    let v = |x: f32, y: f32| -> Option<f32> {
        let (fx, fy) = ((x * sx) as i32, (y * sy) as i32);
        if fx < 0 || fy < 0 || fx >= frame.width as i32 || fy >= frame.height as i32 {
            return None;
        }
        let p = frame.px(fx as usize, fy as usize);
        Some(p[0].max(p[1]).max(p[2]) as f32)
    };
    let mut worst = 1f32;
    for &((x0, y0), (x1, y1)) in &MAP_LINES[row] {
        let mut best = 0f32;
        for dy in -3..=3 {
            let (mut hits, mut n) = (0u32, 0u32);
            for i in 0..24 {
                let f = 0.06 + 0.88 * i as f32 / 23.0;
                if (f - 0.5).abs() < 0.08 {
                    continue;
                }
                let x = ax + x0 + (x1 - x0) * f;
                let y = ay + y0 + (y1 - y0) * f + dy as f32;
                let (Some(a), Some(b)) = (v(x, y - 5.0), v(x, y + 5.0)) else { continue };
                let band = [-1.0, 0.0, 1.0].iter().filter_map(|d| v(x, y + d)).fold(0f32, f32::max);
                n += 1;
                if band >= 130.0 && band - a.max(b) >= 20.0 {
                    hits += 1;
                }
            }
            if n > 0 {
                best = best.max(hits as f32 / n as f32);
            }
        }
        worst = worst.min(best);
    }
    worst
}

/// The icon (0-3 own team, 4-7 the other team) of map row `row`: row 0 is the player, the d-pad
/// places left, up and right are the teammates in the order of their icons (the player's left
/// out), the opponents' rows top to bottom are their icons left to right. Checked on the test
/// recordings by the weapons the map shows (650 of 664 rows; the rest were weapons misread).
pub fn map_row_slot(row: usize, my_slot: usize) -> usize {
    let mates: Vec<usize> = (0..4).filter(|&k| k != my_slot.min(3)).collect();
    match row {
        0 => my_slot.min(3),
        2 => mates[0],
        1 => mates[1],
        3 => mates[2],
        r => r.min(7),
    }
}

// ------------------------------------------------------------------------------ states over time

/// What one reading of an icon shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// something else: covered, the Rainmaker drawn instead of the weapon, a moment of an animation
    Unsure,
    /// alive, special not ready: the badge in the team colour and the weapon drawn
    Normal,
    /// the special is ready: the badge pale, the weapon drawn
    Glow,
    /// clearly the glow (pale, weapon well matched, no X): one reading is enough, because a player
    /// who fires the moment the gauge fills glows for a frame or two only
    SureGlow,
    /// splatted: the grey X over an icon without its badge
    Splat,
    /// alive, something else drawn in place of the weapon: the Rainmaker's carrier shows the
    /// Rainmaker. It ends a splat and nothing else (the glow, if any, does not show).
    Carrying,
    /// the map screen crosses the player out. (A row not crossed out is no evidence of anything:
    /// a crossed row is sometimes drawn so that the lines barely stand out, the player's own tag
    /// among them while the player waits to respawn, and taking that for a respawn split one splat
    /// into two.)
    MapSplat,
}

impl LampRead {
    fn x(&self) -> f32 {
        self.x_grey + self.x_even
    }

    /// The reading's look. The thresholds come from the test recordings (tools/accuracy.py with
    /// tools/slot_players.py): on splatted icons the X's points are grey (median 0.94) and even
    /// (0.86), on living ones 0.12 and 0.21; the badge keeps 0.92 of its team colour while normal,
    /// 0.05 while glowing (pale 0.51) and none while splatted.
    pub fn look(&self) -> Look {
        let x = self.x();
        let normal = self.badge >= 0.5 && self.art >= 0.3;
        if normal {
            return Look::Normal;
        }
        if self.pale >= 0.3 && self.badge < 0.35 && self.art >= 0.55 && x < 1.3 {
            return Look::SureGlow;
        }
        if self.badge < 0.4 && self.pale >= 0.2 && x < 1.3 && self.art >= 0.3 {
            return Look::Glow;
        }
        if self.badge < 0.35 && x > 1.2 && self.pale < 0.3 {
            return Look::Splat;
        }
        if self.badge >= 0.5 && self.art < 0.3 && x < 1.0 {
            return Look::Carrying;
        }
        Look::Unsure
    }
}

/// The state of a player as the icon tells it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LampState {
    #[default]
    Alive,
    Ready,
    Splatted,
}

/// What the icons told, as it happened.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LampEvent {
    Splat { slot: usize, t: f64 },
    Respawn { slot: usize, t: f64 },
    Ready { slot: usize, t: f64 },
    /// the glow ended with the player alive: the special was fired (`held`: seconds it was ready)
    Used { slot: usize, t: f64, held: f64 },
    /// the glow ended in a splat: the gauge was lost
    Lost { slot: usize, t: f64 },
}

/// Readings needed in a row to change the state (the sure glow: one).
const NEED: u8 = 2;
/// A glow that comes back within this many seconds of ending was the same ready special (the
/// pale badge flickering); after a fire the gauge starts from empty and takes far longer to fill.
const GLOW_REJOIN: f64 = 2.0;
/// A splat lasts 7.5-8.5 s (3.5 s at the least with Quick Respawn, a little longer with the
/// Respawn Punisher; 1,138 clean splats of the test recordings: none over 10 s). A splatted icon
/// seen for longer, with the HUD hidden for a while in between (the map open), was splatted again
/// after a respawn nobody saw: one more splat per this many seconds.
const LONG_SPLAT: f64 = 12.0;
const SPLAT_SPAN: f64 = 10.0;
/// Readings further apart than this had the HUD hidden between them.
const GAP: f64 = 0.5;

/// One player's icon over a battle: splats (runs of the X), ready periods (glows), fires and
/// gauges lost, from the readings the HUD showed (frames without the HUD are left out).
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct LampTrack {
    pub state: LampState,
    streak_look: Option<LampState>,
    streak: u8,
    streak_t: f64,
    last_t: Option<f64>,
    /// the splat or glow under way: start, last reading in it, and whether the HUD was hidden inside
    since: f64,
    last_in: f64,
    hidden_in: bool,
    /// a fire waiting for GLOW_REJOIN (the glow may come back): (ready since, ended)
    pending: Option<(f64, f64)>,
    pub splats: Vec<(f64, f64)>,
    /// splats counted (a long run with a hidden respawn holds more than one)
    pub deaths: u32,
    pub glows: Vec<(f64, f64)>,
    pub uses: Vec<f64>,
    pub lost: Vec<f64>,
}

impl LampTrack {
    /// When the splat under way began (None while alive).
    pub fn splat_since(&self) -> Option<f64> {
        (self.state == LampState::Splatted).then_some(self.since)
    }

    /// The splat under way ends: counted, with the splats a long run held (told at its end).
    fn end_splat(&mut self, slot: usize, out: &mut Vec<LampEvent>) {
        let (s, e) = (self.since, self.last_in);
        self.splats.push((s, e));
        let n = if e - s > LONG_SPLAT && self.hidden_in { 1 + ((e - s - 1.5) / SPLAT_SPAN) as u32 } else { 1 };
        self.deaths += n;
        for _ in 1..n {
            out.push(LampEvent::Splat { slot, t: e });
        }
    }

    /// One reading of the icon (only frames with the HUD drawn).
    pub fn feed(&mut self, slot: usize, t: f64, look: Look, out: &mut Vec<LampEvent>) {
        if self.last_t.is_some_and(|l| t - l > GAP) {
            self.hidden_in = true;
        }
        self.last_t = Some(t);
        // a fire is told once the glow has not come back for a while
        if let Some((since, end)) = self.pending {
            if t - end >= GLOW_REJOIN && self.state != LampState::Ready {
                self.pending = None;
                self.uses.push(end);
                out.push(LampEvent::Used { slot, t: end, held: (end - since).max(0.0) });
            }
        }
        let (want, sure) = match look {
            Look::Unsure => return,
            Look::Normal => (LampState::Alive, false),
            Look::Glow => (LampState::Ready, false),
            Look::SureGlow => (LampState::Ready, true),
            Look::Splat | Look::MapSplat => (LampState::Splatted, false),
            Look::Carrying if self.state == LampState::Splatted => (LampState::Alive, false),
            Look::Carrying => {
                if self.state == LampState::Alive {
                    self.last_in = t;
                }
                self.streak_look = None;
                self.streak = 0;
                return;
            }
        };
        if want == self.state {
            self.streak_look = None;
            self.streak = 0;
            self.last_in = t;
            return;
        }
        if self.streak_look != Some(want) {
            self.streak_look = Some(want);
            self.streak = 1;
            self.streak_t = t;
        } else {
            self.streak += 1;
        }
        if self.streak < if sure { 1 } else { NEED } {
            return;
        }
        let at = self.streak_t;
        match (self.state, want) {
            (LampState::Splatted, _) => {
                self.end_splat(slot, out);
                out.push(LampEvent::Respawn { slot, t: at });
            }
            (LampState::Ready, LampState::Alive) => {
                self.glows.push((self.since, self.last_in));
                self.pending = Some((self.since, at));
            }
            (LampState::Ready, LampState::Splatted) => {
                self.glows.push((self.since, self.last_in));
                self.lost.push(at);
                out.push(LampEvent::Lost { slot, t: at });
            }
            _ => {}
        }
        match want {
            LampState::Splatted => {
                // a fire just before the splat still counts
                if let Some((since, end)) = self.pending.take() {
                    self.uses.push(end);
                    out.push(LampEvent::Used { slot, t: end, held: (end - since).max(0.0) });
                }
                out.push(LampEvent::Splat { slot, t: at });
            }
            LampState::Ready => {
                if let Some((since, end)) = self.pending.take() {
                    if at - end < GLOW_REJOIN {
                        // the same glow, back after a flicker
                        self.glows.pop();
                        self.state = LampState::Ready;
                        self.since = since;
                        self.last_in = t;
                        self.hidden_in = false;
                        self.streak_look = None;
                        self.streak = 0;
                        return;
                    }
                    self.uses.push(end);
                    out.push(LampEvent::Used { slot, t: end, held: (end - since).max(0.0) });
                }
                out.push(LampEvent::Ready { slot, t: at });
            }
            LampState::Alive => {}
        }
        self.state = want;
        self.since = at;
        self.last_in = t;
        self.hidden_in = false;
        self.streak_look = None;
        self.streak = 0;
    }

    /// The battle is over: a splat under way ends here, a fire waiting is told, a glow still on is
    /// a special kept to the end (neither fired nor lost).
    pub fn close(&mut self, slot: usize, out: &mut Vec<LampEvent>) {
        match self.state {
            LampState::Splatted => {
                self.end_splat(slot, out);
            }
            LampState::Ready => self.glows.push((self.since, self.last_in)),
            LampState::Alive => {}
        }
        if let Some((since, end)) = self.pending.take() {
            self.uses.push(end);
            out.push(LampEvent::Used { slot, t: end, held: (end - since).max(0.0) });
        }
        self.state = LampState::Alive;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_counts_splats_fires_and_losses() {
        let mut tr = LampTrack::default();
        let mut ev = Vec::new();
        let feed = |tr: &mut LampTrack, from: f64, to: f64, look: Look, ev: &mut Vec<LampEvent>| {
            let mut t = from;
            while t < to - 1e-9 {
                tr.feed(0, t, look, ev);
                t += 0.1;
            }
        };
        feed(&mut tr, 0.0, 10.0, Look::Normal, &mut ev);
        // one odd reading changes nothing
        feed(&mut tr, 10.0, 10.1, Look::Splat, &mut ev);
        feed(&mut tr, 10.1, 12.0, Look::Normal, &mut ev);
        assert_eq!(tr.state, LampState::Alive);
        // a splat of 7.5 s, unsure readings inside
        feed(&mut tr, 12.0, 15.0, Look::Splat, &mut ev);
        feed(&mut tr, 15.0, 15.5, Look::Unsure, &mut ev);
        feed(&mut tr, 15.5, 19.5, Look::Splat, &mut ev);
        feed(&mut tr, 19.5, 30.0, Look::Normal, &mut ev);
        assert_eq!(tr.deaths, 1);
        // a glow that flickers back is one ready period; then fired
        feed(&mut tr, 30.0, 34.0, Look::Glow, &mut ev);
        feed(&mut tr, 34.0, 34.5, Look::Normal, &mut ev);
        feed(&mut tr, 34.5, 38.0, Look::Glow, &mut ev);
        feed(&mut tr, 38.0, 45.0, Look::Normal, &mut ev);
        assert_eq!(tr.uses.len(), 1, "{ev:?}");
        // fired the moment the gauge filled: one sure reading
        feed(&mut tr, 45.0, 45.1, Look::SureGlow, &mut ev);
        feed(&mut tr, 45.1, 52.0, Look::Normal, &mut ev);
        assert_eq!(tr.uses.len(), 2, "{ev:?}");
        // ready, then splatted: the gauge lost
        feed(&mut tr, 52.0, 56.0, Look::Glow, &mut ev);
        feed(&mut tr, 56.0, 63.0, Look::Splat, &mut ev);
        feed(&mut tr, 63.0, 66.0, Look::Normal, &mut ev);
        assert_eq!((tr.uses.len(), tr.lost.len(), tr.deaths), (2, 1, 2));
        // splatted, map open over the respawn, splatted again: 21 s of X with a gap inside
        feed(&mut tr, 66.0, 73.0, Look::Splat, &mut ev);
        tr.feed(0, 80.0, Look::Splat, &mut ev);
        feed(&mut tr, 80.1, 87.0, Look::Splat, &mut ev);
        feed(&mut tr, 87.0, 90.0, Look::Normal, &mut ev);
        assert_eq!(tr.deaths, 4);
        let fired: Vec<f64> = ev.iter().filter_map(|e| if let LampEvent::Used { t, .. } = e { Some(*t) } else { None }).collect();
        assert_eq!(fired.len(), 2);
        assert!((fired[0] - 38.0).abs() < 0.05 && (fired[1] - 45.1).abs() < 0.05, "{fired:?}");
    }

    #[test]
    fn carrying_the_rainmaker_ends_a_splat_and_keeps_a_glow() {
        let mut tr = LampTrack::default();
        let mut ev = Vec::new();
        let mut t = 0.0;
        let mut feed = |tr: &mut LampTrack, n: usize, look: Look, ev: &mut Vec<LampEvent>| {
            for _ in 0..n {
                tr.feed(0, t, look, ev);
                t += 0.1;
            }
        };
        feed(&mut tr, 50, Look::Normal, &mut ev);
        feed(&mut tr, 75, Look::Splat, &mut ev);
        // respawned and took the Rainmaker: the icon shows it for half a minute
        feed(&mut tr, 300, Look::Carrying, &mut ev);
        feed(&mut tr, 75, Look::Splat, &mut ev);
        feed(&mut tr, 30, Look::Normal, &mut ev);
        assert_eq!(tr.deaths, 2, "{:?}", tr.splats);
        // ready, then the Rainmaker, then ready again: one glow, fired at the end
        feed(&mut tr, 30, Look::Glow, &mut ev);
        feed(&mut tr, 50, Look::Carrying, &mut ev);
        feed(&mut tr, 30, Look::Glow, &mut ev);
        feed(&mut tr, 40, Look::Normal, &mut ev);
        assert_eq!((tr.glows.len(), tr.uses.len()), (1, 1), "{ev:?}");
    }

    #[test]
    fn layout_follows_the_size() {
        // the icons next to the timer stay; the outer ones move by 58.7 px per icon and size step
        assert_eq!(centre(3, 1.1), (555.0, 46.0));
        assert_eq!(centre(4, 0.9), (724.0, 46.0));
        let (x0, _) = centre(0, 0.9);
        assert!((x0 - (379.0 + 3.0 * 58.7 * 0.1)).abs() < 1e-3);
        let (x7, _) = centre(7, 1.1);
        assert!((x7 - (900.0 + 3.0 * 58.7 * 0.1)).abs() < 1e-3);
        // the silhouette is narrow at the top and full below
        assert!(!in_silhouette(2, 6) && in_silhouette(24, 6));
        assert!(in_silhouette(1, 40) && in_silhouette(46, 40));
        assert_eq!(x_points().len(), 2 * (21 - 5));
    }

    #[test]
    fn a_living_icon_matches_its_reference_and_a_splatted_one_does_not() {
        // a frame with a badge of team colour and a two-tone weapon on each icon
        let draw = |dead: bool, scale: f32| {
            let mut f = Frame::zeros(1280, 720);
            for y in 0..720 {
                for x in 0..1280 {
                    // a scene that changes from frame to frame
                    let v = ((x * 7 + y * 13) % 97) as u8;
                    f.set_px(x, y, [v, v / 2, 60]);
                }
            }
            for k in 0..8 {
                let (cx, cy) = centre(k, scale);
                for y in 0..SIDE {
                    for x in 0..SIDE {
                        if !in_silhouette(x, y) {
                            continue;
                        }
                        // a weapon: a block and a white bar, different on every icon
                        let block = (8 + k..36 + k).contains(&x) && (18..30).contains(&y);
                        let bar = (x as i32 - y as i32 - k as i32).abs() < 3 && y > 10;
                        let p = if dead {
                            if (x as i32 + y as i32 - 48).abs() < 3 { [100, 100, 100] } else if block || bar { [70, 70, 70] } else { [20, 90, 30] }
                        } else if bar {
                            [235, 235, 235]
                        } else if block {
                            [30, 30, 220]
                        } else if k < 4 {
                            [220, 60, 40]
                        } else {
                            [30, 120, 240]
                        };
                        // every frame pixel the enlarged square covers
                        let x0 = (cx + (x as f32 - 24.0) * scale).floor() as usize;
                        let x1 = (cx + (x as f32 + 1.0 - 24.0) * scale).ceil() as usize;
                        let y0 = (cy + (y as f32 - 24.0) * scale).floor() as usize;
                        let y1 = (cy + (y as f32 + 1.0 - 24.0) * scale).ceil() as usize;
                        for yy in y0..y1 {
                            for xx in x0..x1 {
                                f.set_px(xx, yy, p);
                            }
                        }
                    }
                }
            }
            f
        };
        let mut l = Lamps::default();
        let alive = draw(false, 1.0);
        for _ in 0..OPENING_FRAMES {
            l.add_opening(&alive);
        }
        assert!(l.ready());
        let r = l.read(0.0, &alive).unwrap();
        assert!(r.iter().all(|x| x.fit > 0.95), "{r:?}");
        let r = l.read(1.0, &draw(true, 1.0)).unwrap();
        assert!(r.iter().all(|x| x.fit < 0.5 && x.badge < 0.2), "{r:?}");
        // the icons drawn larger: the size is found again within a few tries
        let big = draw(false, 1.08);
        let mut t = 2.0;
        for _ in 0..6 {
            l.read(t, &big);
            t += 0.6;
        }
        assert!(l.scales().iter().all(|s| (s - 1.08).abs() < 0.011), "{:?}", l.scales());
        let r = l.read(t, &big).unwrap();
        assert!(r.iter().all(|x| x.fit > 0.9 && x.art > 0.9), "{r:?}");

        // the size search takes the current size's fits from the reading: the same sizes and the
        // same readings, bit for bit, as measuring them again (icons growing, shrinking, splatted;
        // readings 0.6 s and 0.1 s apart: a search with every reading, and between searches)
        let frames = [draw(false, 1.0), draw(false, 1.06), draw(true, 1.06), draw(false, 0.94), draw(false, 0.94), draw(true, 1.0), draw(false, 1.12), draw(false, 1.12)];
        let run = |reuse: bool| {
            REUSE_FITS.with(|r| r.set(reuse));
            let mut l = Lamps::default();
            for _ in 0..OPENING_FRAMES {
                l.add_opening(&alive);
            }
            let (mut t, mut out, mut ms) = (0.0, Vec::new(), 0.0);
            for round in 0..3 {
                for f in &frames {
                    let t0 = std::time::Instant::now();
                    let r = l.read(t, f).unwrap();
                    ms += t0.elapsed().as_secs_f64() * 1e3;
                    out.push((l.scale, r.map(|x| [x.fit, x.art, x.badge, x.pale, x.x_grey, x.x_even].map(f32::to_bits))));
                    t += if round == 1 { 0.1 } else { 0.6 };
                }
            }
            REUSE_FITS.with(|r| r.set(true));
            (out, ms / (3 * frames.len()) as f64)
        };
        let ((kept, mut kept_ms), (again, mut again_ms)) = (run(true), run(false));
        assert!(kept.iter().any(|x| x.0 != [NORMAL; 2]), "the sizes never moved");
        assert_eq!(kept, again);
        // (the time of a reading in this sequence, where nearly every reading searches: the best of
        // four runs each way, taken in turns)
        for _ in 0..3 {
            kept_ms = kept_ms.min(run(true).1);
            again_ms = again_ms.min(run(false).1);
        }
        eprintln!("a reading of the eight icons: {kept_ms:.3} ms with the reading's fits, {again_ms:.3} ms measuring the current size again");
    }
}
