//! Parser for the post-battle result scoreboard (WIN!/LOSE... boxes with eight player rows).

use crate::text::{Field, TextItem};
use serde::{Deserialize, Serialize};

use crate::detectors::{lobby_from_text, result_from_text, rule_from_text, Detectors, Outcome};
use crate::frame::{hsv_frac, Frame, Rect};
use crate::hud::ScoreRow;
use crate::icons::WeaponIconMatcher;
use crate::text::normalize_digits;
use crate::refdata;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PlayerRow {
    pub team: String, // "top" | "bottom"
    pub rank_in_team: u32,
    pub name: String,
    pub weapon: Option<String>,
    pub weapon_score: f64,
    pub kill_or_assist: Option<i32>,
    pub assist: Option<i32>,
    pub death: Option<i32>,
    pub special: Option<i32>,
    pub inked: Option<i32>,
    pub me: bool,
}

impl PlayerRow {
    pub fn complete(&self) -> bool {
        self.kill_or_assist.is_some() && self.death.is_some() && self.special.is_some() && self.inked.is_some()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct ScoreboardReading {
    pub t: f64,
    pub lobby: Option<String>,
    pub rule: Option<String>,
    pub stage: Option<String>,
    pub knockout: Option<bool>,
    pub count_text: String,
    pub top_result: Option<Outcome>,
    pub top: Vec<PlayerRow>,
    pub bottom: Vec<PlayerRow>,
}

impl ScoreboardReading {
    pub fn me_team(&self) -> Option<&'static str> {
        if self.top.iter().any(|p| p.me) {
            Some("top")
        } else if self.bottom.iter().any(|p| p.me) {
            Some("bottom")
        } else {
            None
        }
    }

    pub fn my_result(&self) -> Option<Outcome> {
        let mt = self.me_team()?;
        let top = self.top_result?;
        Some(if mt == "top" { top } else if top == Outcome::Win { Outcome::Lose } else { Outcome::Win })
    }

    pub fn our(&self) -> &[PlayerRow] {
        if self.me_team() == Some("top") { &self.top } else { &self.bottom }
    }

    pub fn their(&self) -> &[PlayerRow] {
        if self.me_team() == Some("top") { &self.bottom } else { &self.top }
    }

    pub fn me(&self) -> Option<&PlayerRow> {
        self.top.iter().chain(self.bottom.iter()).find(|p| p.me)
    }

    /// A reading worth keeping: at least three players with all four numbers read.
    pub fn usable(&self) -> bool {
        self.top.iter().chain(self.bottom.iter()).filter(|r| r.complete()).count() >= 3
    }

    /// Whether any row's weapon was told. Where the weapons can be read at all (the icon reader
    /// has its data), a panel none of whose eight weapons is told is the panel on its way in or
    /// out, and its numbers are not the scoreboard's: in the recordings of six other players
    /// (2026-11-27) 9 of 366 scoreboards had no weapon, with deaths and specials like 17 and 14
    /// where the panel said 7 and 4, and every other one had five weapons or more (so had all 167
    /// of the test recordings).
    pub fn any_weapon(&self) -> bool {
        self.top.iter().chain(self.bottom.iter()).any(|r| r.weapon.is_some())
    }

    /// 0..1 score used to pick the best of several frames of the same scoreboard.
    pub fn quality(&self) -> f64 {
        let rows: Vec<&PlayerRow> = self.top.iter().chain(self.bottom.iter()).collect();
        if rows.is_empty() {
            return 0.0;
        }
        let complete = rows.iter().filter(|r| r.complete()).count() as f64 / rows.len() as f64;
        let named = rows.iter().filter(|r| !r.name.is_empty()).count() as f64 / rows.len() as f64;
        let mut s = 0.5 * complete + 0.2 * named;
        if self.me_team().is_some() {
            s += 0.1;
        }
        if self.top_result.is_some() {
            s += 0.1;
        }
        if self.rule.is_some() {
            s += 0.05;
        }
        if self.stage.is_some() {
            s += 0.05;
        }
        s
    }
}

pub struct ScoreboardParser<'a> {
    pub det: &'a Detectors,
    pub icons: &'a WeaponIconMatcher,
}

const STAT_VARIANTS: &[(i32, f64)] = &[(12, 2.0), (18, 3.0), (16, 3.0), (14, 3.0)];

impl<'a> ScoreboardParser<'a> {
    pub fn new(det: &'a Detectors, icons: &'a WeaponIconMatcher) -> Self {
        ScoreboardParser { det, icons }
    }

    fn is_me(&self, frame: &Frame, row: &ScoreRow) -> bool {
        let c = self.det.screen(frame).crop(frame, row.arrow);
        !c.is_empty() && hsv_frac(&c, |h, s, v| (18..=40).contains(&h) && s > 120 && v > 150) > 0.06
    }

    /// Read the two-digit stat ("x05") of one cell. The two digit cells read separately come first
    /// (each holds exactly one glyph, so neither the "x" nor CTC merging "11" into "1" can interfere);
    /// then a clean two-digit reading of the whole cell; then a single digit.
    /// `merged`: the two glyphs touched and were split geometrically, so the halves are weak evidence.
    fn stat_value(whole: &[crate::text::Line], h0: &[crate::text::Line], h1: &[crate::text::Line], merged: bool) -> Option<i32> {
        let digits_of = |l: &crate::text::Line| -> String { normalize_digits(&l.text.replace('品', "0")).chars().filter(|c| c.is_ascii_digit()).collect() };
        let half = |ls: &[crate::text::Line]| -> Option<i32> {
            let l = ls.first()?;
            if l.score < 0.45 {
                return None;
            }
            let d = digits_of(l);
            match d.len() {
                1 => d.parse().ok(),
                // a cell holds one digit: a second one is the "x" (or a neighbour's edge) read as a digit
                2 if d.starts_with('1') => d[1..].parse().ok(),
                _ => None,
            }
        };
        let halves = match (half(h0), half(h1)) {
            (Some(a), Some(b)) => Some((a, b)),
            _ => None,
        };
        if !merged {
            if let Some((a, b)) = halves {
                return Some(a * 10 + b);
            }
        }
        let mut single = None;
        for l in whole {
            if l.score < 0.3 {
                continue;
            }
            let digits = digits_of(l);
            if digits.len() == 2 {
                return digits.parse().ok();
            }
            if digits.len() == 1 && single.is_none() {
                single = digits.parse().ok();
            }
        }
        if merged {
            // two glyphs on screen but one digit read: either the leading "0" was dropped or CTC
            // collapsed a repeated digit. The left half (cut at the glyph boundary) tells which.
            if let Some(d) = single {
                return Some(match half(h0) {
                    Some(tens) => tens * 10 + d,
                    None => d * 10 + d,
                });
            }
            return match halves {
                Some((a, b)) if a == b => Some(a * 10 + b),
                _ => None,
            };
        }
        single
    }

    pub fn parse(&self, frame: &Frame, t: f64) -> ScoreboardReading {
        let scr = self.det.screen(frame);
        let l = &self.det.layout;
        let reader = &self.det.reader;
        let mut r = ScoreboardReading { t, ..Default::default() };
        // header texts in one batch
        let header = [
            scr.crop(frame, l.sb_lobby),
            scr.crop(frame, l.sb_rule_stage),
            scr.crop(frame, l.sb_count_line),
            scr.crop(frame, l.sb_top_label),
            scr.crop(frame, l.sb_bottom_label),
        ];
        let hfields = [Field::SbLobby, Field::SbRuleStage, Field::SbCountLine, Field::SbTopLabel, Field::SbBottomLabel];
        let hitems: Vec<TextItem> = header.iter().zip(hfields).map(|(c, f)| TextItem::new(f, c, 2.0)).collect();
        let hl = reader.read(&hitems);
        r.lobby = lobby_from_text(&hl[0].text);
        let rs = hl[1].text.clone();
        r.rule = rule_from_text(&rs);
        let mut stage_txt = rs.clone();
        for needle in ["エリア", "ヤグラ", "ホコ", "アサリ", "ナワバリ", "トリカラ"] {
            if let Some(pos) = rs.find(needle) {
                stage_txt = rs[pos + needle.len()..].to_string();
                break;
            }
        }
        r.stage = refdata::fuzzy_key("stage", &stage_txt, 0.45).or_else(|| refdata::fuzzy_key("stage", &rs, 0.45)).map(|(k, _)| k.to_string());
        r.count_text = hl[2].text.clone();
        r.knockout = if ["ノックアウト", "ックア", "クアウ", "ノック"].iter().any(|k| r.count_text.contains(k)) { Some(true) } else { None };
        r.top_result = result_from_text(&hl[3].text);
        if r.top_result.is_none() {
            r.top_result = result_from_text(&hl[4].text).map(|b| if b == Outcome::Win { Outcome::Lose } else { Outcome::Win });
        }
        // all row cells in one batch: name, inked, and the stat variants
        let rows: Vec<(&str, &ScoreRow)> = l.rows_top.iter().map(|x| ("top", x)).chain(l.rows_bottom.iter().map(|x| ("bottom", x))).collect();
        let mut crops: Vec<(Field, Frame, f64)> = Vec::new();
        let mut plan: Vec<(usize, &'static str, usize)> = Vec::new(); // (row index, field, crop index)
        let mut merged: std::collections::HashSet<(usize, &'static str)> = std::collections::HashSet::new();
        for (ri, (_, row)) in rows.iter().enumerate() {
            plan.push((ri, "name", crops.len()));
            crops.push((Field::SbName, scr.crop(frame, row.name), 2.0));
            plan.push((ri, "inked", crops.len()));
            crops.push((Field::SbInked, scr.crop(frame, row.inked), 2.0));
            for (field, h0, h1, rect) in [("kill", "kill_h0", "kill_h1", row.kill), ("death", "death_h0", "death_h1", row.death), ("special", "special_h0", "special_h1", row.special)] {
                for (off, sc) in STAT_VARIANTS {
                    plan.push((ri, field, crops.len()));
                    crops.push((Field::SbStat, scr.crop_offset(frame, rect, *off), *sc));
                }
                // each digit on its own: CTC decoding collapses repeated characters ("x11" read whole
                // comes out as "1") and the "x" bleeds into whole-cell readings. The glyphs are found
                // from the bright column profile of the digit band below the icon.
                let band = scr.crop(frame, Rect::new(rect.x1 + 2, row.y + 1, rect.x2, rect.y2));
                if crate::text::trace_enabled() {
                    eprintln!("stat {} row{ri} band {}x{} glyph columns {:?}", field, band.width, band.height, glyph_columns(&band));
                }
                if let Some((c1, c2, was_merged)) = digit_cells(&band) {
                    plan.push((ri, h0, crops.len()));
                    crops.push((Field::SbDigit, c1, 3.0));
                    plan.push((ri, h1, crops.len()));
                    crops.push((Field::SbDigit, c2, 3.0));
                    if was_merged {
                        merged.insert((ri, field));
                    }
                }
            }
        }
        let items: Vec<TextItem> = crops.iter().map(|(f, c, s)| TextItem::new(*f, c, *s)).collect();
        let lines = reader.read(&items);
        let inked_re = crate::text::re!(r"(\d{2,4})\s*[pP]?");
        for (ri, (team, row)) in rows.iter().enumerate() {
            let pick = |field: &str| -> Vec<crate::text::Line> {
                plan.iter().filter(|(i, f, _)| *i == ri && *f == field).map(|(_, _, ci)| lines[*ci].clone()).collect()
            };
            let name = pick("name").into_iter().next().map(|l| l.text).unwrap_or_default();
            let inked = pick("inked").into_iter().next().and_then(|l| {
                if l.score < 0.35 {
                    return None;
                }
                inked_re.captures(&normalize_digits(&l.text)).and_then(|m| m[1].parse().ok())
            });
            let mut p = PlayerRow {
                team: (*team).to_string(),
                rank_in_team: (ri % 4 + 1) as u32,
                name,
                weapon: None,
                weapon_score: 0.0,
                kill_or_assist: Self::stat_value(&pick("kill"), &pick("kill_h0"), &pick("kill_h1"), merged.contains(&(ri, "kill"))),
                assist: None,
                death: Self::stat_value(&pick("death"), &pick("death_h0"), &pick("death_h1"), merged.contains(&(ri, "death"))),
                special: Self::stat_value(&pick("special"), &pick("special_h0"), &pick("special_h1"), merged.contains(&(ri, "special"))),
                inked,
                me: self.is_me(frame, row),
            };
            if self.icons.available() {
                let m = self.icons.read_row(frame, scr.sx, scr.sy, row.y);
                p.weapon_score = m.score;
                if m.confident() {
                    p.weapon = m.key;
                }
            }
            if *team == "top" { r.top.push(p) } else { r.bottom.push(p) }
        }
        let mes = r.top.iter().chain(r.bottom.iter()).filter(|p| p.me).count();
        if mes > 1 {
            for p in r.top.iter_mut().chain(r.bottom.iter_mut()) {
                p.me = false;
            }
        }
        r
    }
}

/// Column spans `(start, end)` of bright glyphs in a crop (white text on the dark stat cell).
fn glyph_columns(cell: &Frame) -> Vec<(usize, usize)> {
    let (w, h) = (cell.width, cell.height);
    let mut col = vec![0usize; w];
    for y in 0..h {
        for x in 0..w {
            let p = cell.px(x, y);
            if p[0].max(p[1]).max(p[2]) > 130 {
                col[x] += 1;
            }
        }
    }
    // any bright pixel makes a glyph column (the thin arcs of "0" or the bar of "4" cover only a few
    // rows); fragments separated by a single dark column are the same glyph
    let mut segs: Vec<(usize, usize)> = Vec::new();
    let mut start = None;
    for (x, &c) in col.iter().enumerate() {
        if c >= 1 {
            if start.is_none() {
                start = Some(x);
            }
        } else if let Some(s) = start.take() {
            segs.push((s, x));
        }
    }
    if let Some(s) = start {
        segs.push((s, w));
    }
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for seg in segs {
        if let Some(last) = merged.last_mut() {
            if seg.0 - last.1 <= 1 {
                last.1 = seg.1;
                continue;
            }
        }
        merged.push(seg);
    }
    merged
}

/// One glyph cut out of the band with some margin, everything outside the glyph's columns blanked.
fn isolate(band: &Frame, (s, e): (usize, usize)) -> Frame {
    let pad = (band.height / 3).max(3);
    let x1 = s.saturating_sub(pad);
    let x2 = (e + pad).min(band.width);
    let mut c = band.crop(Rect::new(x1 as i32, 0, x2 as i32, band.height as i32));
    for y in 0..c.height {
        for x in 0..c.width {
            let gx = x1 + x;
            if gx < s || gx >= e {
                c.set_px(x, y, [0, 0, 0]);
            }
        }
    }
    c
}

/// The two digit glyphs of a stat cell ("x05" -> "0", "5"): the last two glyph columns of the band
/// (the "x" comes first), each isolated on a dark background. The flag says the two glyphs touched
/// and were split geometrically.
pub fn digit_cells(band: &Frame) -> Option<(Frame, Frame, bool)> {
    let mut was_merged = false;
    let mut segs: Vec<(usize, usize)> = glyph_columns(band).into_iter().filter(|(s, e)| e - s >= 2).collect();
    // two digits touching (common at 720p) form one wide span: the digits have equal advance, so
    // split in the middle, on whichever of the three central columns carries the least ink
    if let Some(&(s, e)) = segs.last() {
        if e - s > band.height * 3 / 4 {
            let mut col = vec![0usize; band.width];
            for y in 0..band.height {
                for (x, c) in col.iter_mut().enumerate() {
                    let p = band.px(x, y);
                    if p[0].max(p[1]).max(p[2]) > 130 {
                        *c += 1;
                    }
                }
            }
            let mid = s + (e - s) / 2;
            if let Some(cut) = (mid.saturating_sub(1).max(s + 1)..=(mid + 1).min(e - 1)).min_by_key(|&x| col[x]) {
                segs.pop();
                segs.push((s, cut));
                segs.push((cut, e));
                was_merged = true;
            }
        }
    }
    if segs.len() < 2 {
        return None;
    }
    let (d1, d2) = (segs[segs.len() - 2], segs[segs.len() - 1]);
    // the digits sit next to each other; a wider gap means one of them is not a digit
    if d2.0.saturating_sub(d1.1) > band.width / 3 {
        return None;
    }
    Some((isolate(band, d1), isolate(band, d2), was_merged))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn band_with(cols: &[(usize, usize)], w: usize, h: usize) -> Frame {
        let mut f = Frame::zeros(w, h);
        for &(s, e) in cols {
            for x in s..e {
                for y in 2..h - 2 {
                    f.set_px(x, y, [255, 255, 255]);
                }
            }
        }
        f
    }

    #[test]
    fn digit_cells_take_the_last_two_glyphs() {
        // "x", digit, digit as separate column spans
        let band = band_with(&[(8, 12), (16, 22), (25, 31)], 44, 18);
        assert_eq!(glyph_columns(&band), vec![(8, 12), (16, 22), (25, 31)]);
        let (a, b, merged) = digit_cells(&band).expect("two digits");
        assert!(!merged);
        assert!(a.width > 6 && b.width > 6);
        // the isolated crops keep only their own glyph: the right crop is dark where the left glyph was
        assert_eq!(b.px(0, 9), [0, 0, 0]);
        // touching digits form one wide span and are split in the middle
        let band = band_with(&[(8, 12), (16, 30)], 44, 18);
        let (_, _, merged) = digit_cells(&band).expect("split");
        assert!(merged);
        // a lone glyph is not a pair
        assert!(digit_cells(&band_with(&[(16, 22)], 44, 18)).is_none());
    }
}

/// Combine several frames of the same scoreboard: best-quality frame first, missing fields filled
/// from the others.
pub fn merge_readings(mut readings: Vec<ScoreboardReading>) -> Option<ScoreboardReading> {
    if readings.is_empty() {
        return None;
    }
    readings.sort_by(|a, b| b.quality().partial_cmp(&a.quality()).unwrap_or(std::cmp::Ordering::Equal));
    let mut best = readings[0].clone();
    for other in &readings[1..] {
        if best.lobby.is_none() { best.lobby = other.lobby.clone(); }
        if best.rule.is_none() { best.rule = other.rule.clone(); }
        if best.stage.is_none() { best.stage = other.stage.clone(); }
        if best.top_result.is_none() { best.top_result = other.top_result; }
        if best.knockout.is_none() { best.knockout = other.knockout; }
    }
    // the panel is static, so every number is decided by majority vote across the frames (ties go
    // to the best frame, which comes first)
    let all: Vec<Vec<&PlayerRow>> = readings.iter().map(|r| r.top.iter().chain(r.bottom.iter()).collect()).collect();
    let k = all[0].len();
    if all.iter().all(|v| v.len() == k) {
        let me_rows: Vec<usize> = (0..k).filter(|&i| all.iter().any(|v| v[i].me)).collect();
        for (i, ra) in best.top.iter_mut().chain(best.bottom.iter_mut()).enumerate() {
            ra.kill_or_assist = vote(all.iter().map(|v| v[i].kill_or_assist));
            ra.assist = vote(all.iter().map(|v| v[i].assist));
            ra.death = vote(all.iter().map(|v| v[i].death));
            ra.special = vote(all.iter().map(|v| v[i].special));
            ra.inked = vote(all.iter().map(|v| v[i].inked));
            if ra.weapon.is_none() {
                ra.weapon = all.iter().find_map(|v| v[i].weapon.clone());
            }
            if ra.name.is_empty() {
                ra.name = all.iter().map(|v| v[i].name.clone()).find(|s| !s.is_empty()).unwrap_or_default();
            }
            if me_rows.len() == 1 && me_rows[0] == i {
                ra.me = true;
            }
        }
    }
    Some(best)
}

/// Most frequent value; ties resolved in favour of the earliest.
fn vote<T: PartialEq + Copy>(vals: impl Iterator<Item = Option<T>>) -> Option<T> {
    let vals: Vec<T> = vals.flatten().collect();
    let mut best: Option<(T, usize)> = None;
    for v in &vals {
        let c = vals.iter().filter(|x| *x == v).count();
        if best.map_or(true, |(_, bc)| c > bc) {
            best = Some((*v, c));
        }
    }
    best.map(|(v, _)| v)
}

/// Keep `base` and fill only its missing fields from `others` (best quality first).
pub fn merge_with_base(mut best: ScoreboardReading, mut others: Vec<ScoreboardReading>) -> Option<ScoreboardReading> {
    others.sort_by(|a, b| b.quality().partial_cmp(&a.quality()).unwrap_or(std::cmp::Ordering::Equal));
    for other in others {
        if best.lobby.is_none() { best.lobby = other.lobby.clone(); }
        if best.rule.is_none() { best.rule = other.rule.clone(); }
        if best.stage.is_none() { best.stage = other.stage.clone(); }
        if best.top_result.is_none() { best.top_result = other.top_result; }
        if best.knockout.is_none() { best.knockout = other.knockout; }
        let has_me = best.top.iter().chain(best.bottom.iter()).any(|p| p.me);
        for (ra, rb) in best.top.iter_mut().zip(other.top.iter()).chain(best.bottom.iter_mut().zip(other.bottom.iter())) {
            if ra.kill_or_assist.is_none() { ra.kill_or_assist = rb.kill_or_assist; }
            if ra.assist.is_none() { ra.assist = rb.assist; }
            if ra.death.is_none() { ra.death = rb.death; }
            if ra.special.is_none() { ra.special = rb.special; }
            if ra.inked.is_none() { ra.inked = rb.inked; }
            if ra.weapon.is_none() { ra.weapon = rb.weapon.clone(); }
            if ra.name.is_empty() && !rb.name.is_empty() { ra.name = rb.name.clone(); }
            if !has_me && rb.me && !ra.me { ra.me = true; }
        }
    }
    Some(best)
}
