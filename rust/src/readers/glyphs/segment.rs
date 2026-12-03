//! Cutting a text line's band into ink pieces, and what leaving a piece out or cutting between two
//! glyphs costs; the forced alignment of a known text with them (for learning).

use super::*;

/// Width of a character relative to the line height (full-width kana/kanji vs half-width).
pub(super) fn width_prior(ch: char) -> f32 {
    if ch.is_ascii_digit() {
        0.62
    } else if ch.is_ascii() {
        if ":.,!'".contains(ch) {
            0.3
        } else {
            0.62
        }
    } else if "ー〜".contains(ch) {
        0.9
    } else if "ァィゥェォッャュョヮぁぃぅぇぉっゃゅょゎ".contains(ch) {
        // small kana
        0.6
    } else if "!?！？。、・".contains(ch) {
        0.45
    } else {
        0.95
    }
}

/// Ink pieces of a band: runs of ink columns; a run wider than `max_w` (two glyphs touching) is
/// split at its clear valleys (a column much weaker than the strokes on both sides), or at its
/// weakest column. Only over-wide runs are split: a round digit has a weak middle column too. A
/// piece is (start, end, ink, soft) where `soft` says it begins at a cut inside a run, not after a gap.
pub(super) fn pieces(col: &[f32], max_w: usize) -> Vec<(usize, usize, f32, bool)> {
    let w = col.len();
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut x = 0;
    while x < w {
        if col[x] <= 0.3 {
            x += 1;
            continue;
        }
        let s = x;
        while x < w && col[x] > 0.3 {
            x += 1;
        }
        runs.push((s, x));
    }
    let mut out = Vec::new();
    for (s, e) in runs {
        let mut cuts = vec![s];
        if e - s > max_w {
            // valleys: local minima at least 3 columns from the last cut, weaker than 60 % of the
            // strongest column on each side
            let mut last = s;
            for m in s + 2..e.saturating_sub(2) {
                if m < last + 3 || e - m < 3 {
                    continue;
                }
                if !(col[m] <= col[m - 1] && col[m] <= col[m + 1]) {
                    continue;
                }
                let left = col[last..m].iter().cloned().fold(0f32, f32::max);
                let right = col[m + 1..e].iter().cloned().fold(0f32, f32::max);
                if col[m] < 0.6 * left.min(right) {
                    cuts.push(m);
                    last = m;
                }
            }
            // no valley: the weakest column away from the ends
            if cuts.len() == 1 && e - s >= 8 {
                let m = (s + 3..e - 3).min_by(|&a, &b| col[a].partial_cmp(&col[b]).unwrap_or(std::cmp::Ordering::Equal)).unwrap_or(s + (e - s) / 2);
                cuts.push(m);
            }
        }
        cuts.push(e);
        for k in 0..cuts.len() - 1 {
            let (a, b) = (cuts[k], cuts[k + 1]);
            if b > a {
                out.push((a, b, col[a..b].iter().sum(), k > 0));
            }
        }
    }
    out
}

/// The ink pieces the reader works on (for checking a font).
pub fn debug_pieces(band: &Band, set: &GlyphSet) -> Vec<(usize, usize, f32, bool)> {
    let col = band.col_ink();
    pieces(&col, set.split_width())
}

/// A piece with less ink than this (a few faint pixels of a 32-row band) is noise, not a glyph or
/// a glyph's part: a dot or a comma has several times more.
pub(super) const SPECK_INK: f32 = 5.0;

/// The cost of leaving an ink piece out of the reading: its share of the line's ink, plus a fixed
/// cost so real glyphs are read rather than dropped; a speck or scenery at the crop's left or right
/// edge (a flag outline, the box border) costs little. Without the cheap speck, "1" followed by a
/// speck had been read as one "7", and "6" + speck as "0".
pub(super) fn skip_cost(ink: f32, total_ink: f32, at_edge: bool) -> f32 {
    if at_edge {
        0.3
    } else if ink < SPECK_INK {
        0.05 + 6.0 * ink / total_ink
    } else {
        6.0 * ink / total_ink + 1.0
    }
}

/// First and last ink column of a band's text: its pieces with ink, leaving out the ones touching
/// the crop's left or right edge (scenery).
pub(super) fn line_span(band: &Band) -> Option<(usize, usize)> {
    let col = band.col_ink();
    let ps = pieces(&col, band.w.max(1));
    let inner: Vec<&(usize, usize, f32, bool)> = ps.iter().filter(|p| p.2 >= SPECK_INK && p.0 > 0 && p.1 < band.w).collect();
    Some((inner.first()?.0, inner.last()?.1))
}

/// The width prior of a line's characters scaled so that, with the templates' widths for the
/// characters that have one, they fill the line's ink span.
pub(super) fn line_scale(band: &Band, chars: &[char], templates: &HashMap<String, Glyph>, prior: &dyn Fn(char) -> f32) -> f32 {
    // short labels (a count, a timer) keep the global prior: stray ink beside a few digits would
    // stretch them, and digit widths are known well enough
    if chars.iter().filter(|c| !('\u{E000}'..='\u{F8FF}').contains(*c)).count() < 5 {
        return 1.0;
    }
    let Some((a, b)) = line_span(band) else { return 1.0 };
    let span = (b - a) as f32 / H as f32;
    let (mut fixed, mut free) = (0f32, 0f32);
    for &c in chars {
        match templates.get(&c.to_string()) {
            Some(g) => fixed += g.w as f32 / H as f32,
            None => free += prior(c),
        }
    }
    if free <= 0.0 {
        return 1.0;
    }
    ((span - fixed) / free).clamp(0.55, 1.6)
}

/// Cost of cutting between two glyphs at piece `j`'s start when it is a valley inside a run.
pub(super) fn cut_cost(ps: &[(usize, usize, f32, bool)], j: usize, col: &[f32]) -> f32 {
    cut_cost_at(ps, j, col, col_peak(col))
}

/// The strongest ink column (`cut_cost`'s scale).
pub(super) fn col_peak(col: &[f32]) -> f32 {
    col.iter().cloned().fold(1e-3f32, f32::max)
}

/// `cut_cost` with the line's `col_peak` taken once.
pub(super) fn cut_cost_at(ps: &[(usize, usize, f32, bool)], j: usize, col: &[f32], peak: f32) -> f32 {
    if j < ps.len() && ps[j].3 {
        col[ps[j].0] / peak
    } else {
        0.0
    }
}

/// Cut a band into `chars.len()` glyphs. The band's ink pieces (column runs, over-wide ones split)
/// are grouped into consecutive groups, one per character, so a cut never goes through a stroke; a
/// group's width should be near the character's prior (or its template's width), and with a template
/// the group start is scored by correlation. Stray pieces (icons beside the text) can be left out at
/// a cost. Returns (start, end) per character and the mean template correlation (0 without
/// templates), or `None` when no plausible grouping exists.
pub fn align(band: &Band, chars: &[char], templates: &HashMap<String, Glyph>, prior: &dyn Fn(char) -> f32) -> Option<(Vec<(usize, usize)>, f32)> {
    let n = chars.len();
    if n == 0 {
        return None;
    }
    let col = band.col_ink();
    let widest = chars
        .iter()
        .map(|c| templates.get(&c.to_string()).map(|g| g.w as f32).unwrap_or(prior(*c) * H as f32))
        .fold(0f32, f32::max);
    let ps = pieces(&col, (widest * 1.3) as usize + 2);
    let k = ps.len();
    if k < n {
        return None;
    }
    // a label that is one whole word: the line's ink cluster (letters are closer than 0.6 H; a
    // badge or scenery beside the word is farther), not whatever the width prior would take
    if n == 1 && ('\u{E000}'..='\u{F8FF}').contains(&chars[0]) {
        let gap = (H as f32 * 0.6) as usize;
        let inked: Vec<&(usize, usize, f32, bool)> = ps.iter().filter(|p| p.2 >= SPECK_INK && p.0 > 0 && p.1 < band.w).collect();
        let mut best: Option<(usize, usize, f32)> = None;
        let mut i = 0;
        while i < inked.len() {
            let (s0, mut e0, mut ink) = (inked[i].0, inked[i].1, inked[i].2);
            let mut j = i + 1;
            while j < inked.len() && inked[j].0 <= e0 + gap {
                e0 = inked[j].1;
                ink += inked[j].2;
                j += 1;
            }
            if best.map_or(true, |b| ink > b.2) {
                best = Some((s0, e0, ink));
            }
            i = j;
        }
        let (s0, e0, _) = best?;
        let corr = templates.get(&chars[0].to_string()).map(|g| group_score(g, band, s0, e0)).unwrap_or(0.0);
        return Some((vec![(s0, e0)], corr));
    }
    let total_ink: f32 = ps.iter().map(|p| p.2).sum::<f32>().max(1.0);
    const INF: f32 = 1e30;
    // dp[i][j]: chars 0..i placed, pieces 0..j used (assigned or skipped)
    let mut dp = vec![vec![INF; k + 1]; n + 1];
    let mut back = vec![vec![(usize::MAX, false); k + 1]; n + 1];
    dp[0][0] = 0.0;
    for i in 0..=n {
        for j in 0..=k {
            let cur = dp[i][j];
            if cur >= INF {
                continue;
            }
            // skip piece j (stray ink): costs its share of the line's ink
            if j < k {
                let speck = if ps[j].2 < SPECK_INK { 0.05 } else { 0.5 };
                let c = cur + 4.0 * ps[j].2 / total_ink * n as f32 + speck + cut_cost(&ps, j, &col);
                if c < dp[i][j + 1] {
                    dp[i][j + 1] = c;
                    back[i][j + 1] = (j, false);
                }
            }
            if i == n {
                continue;
            }
            let ch = chars[i].to_string();
            let t = templates.get(&ch);
            let pw = t.map(|g| g.w as f32).unwrap_or(prior(chars[i]) * H as f32);
            // char i takes pieces j..b
            for b in j + 1..=k {
                let (s, e) = (ps[j].0, ps[b - 1].1);
                let gw = (e - s) as f32;
                if gw > pw * 1.8 + 4.0 {
                    break;
                }
                // an inner gap wider than half the glyph is two glyphs
                let max_gap = (j + 1..b).map(|q| ps[q].0 - ps[q - 1].1).max().unwrap_or(0);
                if b > j + 1 && max_gap as f32 > pw * 0.5 {
                    break;
                }
                let dev = ((gw - pw) / pw.max(H as f32 / 3.0)).powi(2) * 2.0;
                let mut c = cur + dev + cut_cost(&ps, j, &col);
                if let Some(g) = t {
                    c += (1.0 - group_score(g, band, s, e).max(-1.0)) * 3.0;
                }
                if c < dp[i + 1][b] {
                    dp[i + 1][b] = c;
                    back[i + 1][b] = (j, true);
                }
            }
        }
    }
    if dp[n][k] >= INF {
        return None;
    }
    let mut segs = vec![(0usize, 0usize); n];
    let (mut i, mut j) = (n, k);
    while j > 0 || i > 0 {
        let (pj, assigned) = back[i][j];
        if pj == usize::MAX {
            return None;
        }
        if assigned {
            segs[i - 1] = (ps[pj].0, ps[j - 1].1);
            i -= 1;
        }
        j = pj;
    }
    let mut corr = 0f32;
    let mut m = 0;
    for (idx, &(s, e)) in segs.iter().enumerate() {
        if let Some(g) = templates.get(&chars[idx].to_string()) {
            corr += group_score(g, band, s, e);
            m += 1;
        }
    }
    Some((segs, if m > 0 { corr / m as f32 } else { 0.0 }))
}
