//! Scene classification and HUD readers: cheap pixel statistics first, one batched OCR call per
//! battle frame for everything that needs text.

mod parse;
mod post_battle;
mod types;

pub use parse::*;
pub use post_battle::{CashLevel, ChallengeMarks, AWARD_SURE};
pub use types::*;

use std::sync::Arc;

use chrono::NaiveDateTime;

use serde::{Deserialize, Serialize};

use crate::frame::{bright_frac, dark_frac, hsv_frac, Frame, Rect};
use crate::hud::{Layout, Screen};
use crate::text::{normalize_digits, parse_timer, re, Line};
use crate::text::{Field, TextItem, TextReader};
use crate::refdata;

/// The lowest reading score of a filled count box (`counts::BoxDigits::filled`): the line score
/// is the glyphs' correlation times the share of the ink they cover, and a reading that leaves a
/// faint digit out ("4" for "54") covers too little of it.
pub const FILLED_COUNT_MIN_SCORE: f32 = 0.6;

/// Death banner lines ("〇〇で" / "やられた!") above the screen centre, reference coordinates.
pub const DEATH_LINE1: Rect = Rect::new(440, 238, 840, 268);

pub const DEATH_LINE2: Rect = Rect::new(540, 272, 740, 308);

/// White text only: whiteness (min - 0.6 * (max - min)) stretched to black..white. The banner font
/// has a thick dark outline over a busy background, which the recogniser misreads (ダイナモローラー ->
/// スダけモロ-ラ-); on the whiteness image it reads cleanly (0.84 vs 0.6 confidence).
pub fn white_text(f: &Frame) -> Frame {
    let mut out = Frame::zeros(f.width, f.height);
    for y in 0..f.height {
        for x in 0..f.width {
            let p = f.px(x, y);
            let mn = p[0].min(p[1]).min(p[2]) as f32;
            let mx = p[0].max(p[1]).max(p[2]) as f32;
            let w = ((mn - 0.6 * (mx - mn) - 60.0) * 255.0 / 195.0).clamp(0.0, 255.0) as u8;
            out.set_px(x, y, [w, w, w]);
        }
    }
    out
}

pub struct Detectors {
    pub reader: Arc<dyn TextReader>,
    pub layout: Layout,
    pub read_clock_overlay: bool,
    /// the gear readers (map, death screen, gear panel after the battle), when their model is there
    pub gear_model: Option<crate::gear::GearIcons>,
    /// the overtime label's shape (`models/hud/overtime_label.json`), when it is there: overtime
    /// on a timer box full of a bright team colour, which is neither dark nor readable as text
    pub overtime_label: Option<crate::overtime_label::OvertimeLabel>,
}

/// The timer box shows the orange 延長中! (outlined in dark): at least 6 % of the box is orange
/// next to dark. The m:ss digits are white, or yellow in the last minute; orange team ink behind
/// the box only counts when the reader found no m:ss.
pub fn overtime_text(timer_box: &Frame) -> bool {
    let (w, h) = (timer_box.width, timer_box.height);
    if w < 8 || h < 8 {
        return false;
    }
    let hsv = timer_box.hsv();
    let dark: Vec<bool> = hsv.iter().map(|p| p[2] < 60).collect();
    let mut hit = 0usize;
    for y in 0..h {
        for x in 0..w {
            let [hh, ss, vv] = hsv[y * w + x];
            if !((4..=20).contains(&hh) && ss >= 140 && vv >= 140) {
                continue;
            }
            let near_dark = (y.saturating_sub(2)..(y + 3).min(h)).any(|yy| (x.saturating_sub(2)..(x + 3).min(w)).any(|xx| dark[yy * w + xx]));
            if near_dark {
                hit += 1;
            }
        }
    }
    hit as f64 / (w * h) as f64 >= 0.06
}

/// The overtime gauge in the 延長中! box (x 598-682, y 31-77 at 1280x720): the box is filled with the
/// colour of the team keeping overtime alive and drains from the top while that team lacks the
/// objective (エリア 10 s, ヤグラ 5 s, ホコ 15 s, アサリ 20 s of grace). Read on the box's left and right
/// edge strips, which the yellow text does not reach: which team's colour fills them, and the
/// filled share of the box height. None when neither team's colour is in the box.
pub fn overtime_gauge(frame: &Frame, teams: [Option<[u8; 3]>; 2]) -> Option<(Side, f32)> {
    let sx = frame.width as f64 / crate::hud::REF_W;
    let sy = frame.height as f64 / crate::hud::REF_H;
    // the box's rows (its top and bottom edges are dark)
    let (y0, y1) = (33i32, 72i32);
    let strips = [(599i32, 605i32), (676i32, 681i32)];
    let close = |p: [u8; 3], c: [u8; 3]| {
        let d = ((p[0] as f32 - c[0] as f32).powi(2) + (p[1] as f32 - c[1] as f32).powi(2) + (p[2] as f32 - c[2] as f32).powi(2)).sqrt() / 441.7;
        d < 0.16
    };
    let mut best: Option<(Side, f32, f32)> = None;
    for (k, side) in [(0usize, Side::Our), (1, Side::Their)] {
        let Some(c) = teams[k] else { continue };
        // per row: share of the strip pixels in this team's colour
        let mut rows = Vec::new();
        for y in y0..y1 {
            let (mut n, mut hit) = (0usize, 0usize);
            for &(x0, x1) in &strips {
                for x in x0..x1 {
                    let (px, py) = ((x as f64 * sx) as usize, (y as f64 * sy) as usize);
                    if px < frame.width && py < frame.height {
                        n += 1;
                        if close(frame.px(px, py), c) {
                            hit += 1;
                        }
                    }
                }
            }
            rows.push(if n > 0 { hit as f32 / n as f32 } else { 0.0 });
        }
        let total: f32 = rows.iter().sum::<f32>() / rows.len().max(1) as f32;
        // the fill is a block at the bottom of the box: the share of its rows in the colour
        let fill = rows.iter().filter(|v| **v >= 0.5).count() as f32 / rows.len().max(1) as f32;
        if total >= 0.08 && best.map_or(true, |b| total > b.2) {
            best = Some((side, fill, total));
        }
    }
    best.map(|(s, f, _)| (s, f))
}

/// The share of a rectangle's pixels (frame coordinates) for which `pred(b, g, r)` holds, read
/// where they are: the rectangle is clamped to the frame as `Frame::crop` clamps it, and the share
/// is what the crop's `dark_frac` / `bright_frac` / `hsv_frac` give (0 when nothing of it is left),
/// without the copy of the pixels and the grey or HSV picture made of it. The screen checks ask it
/// of every frame, some of them of half the screen.
fn frac_in(frame: &Frame, r: Rect, pred: impl Fn(u8, u8, u8) -> bool) -> f64 {
    let x1 = r.x1.clamp(0, frame.width as i32) as usize;
    let x2 = r.x2.clamp(0, frame.width as i32) as usize;
    let y1 = r.y1.clamp(0, frame.height as i32) as usize;
    let y2 = r.y2.clamp(0, frame.height as i32) as usize;
    if x2 <= x1 || y2 <= y1 {
        return 0.0;
    }
    let mut hit = 0usize;
    for y in y1..y2 {
        let s = (y * frame.width + x1) * 3;
        for p in frame.data[s..s + (x2 - x1) * 3].chunks_exact(3) {
            hit += pred(p[0], p[1], p[2]) as usize;
        }
    }
    hit as f64 / ((x2 - x1) * (y2 - y1)) as f64
}

/// 1000 times the luma (BT.601) of a pixel. `Frame::gray` is this divided by 1000 and rounded
/// down, so "grey under th" is "this under 1000 th", and "grey over th" is "this at least
/// 1000 (th + 1)".
#[inline]
fn luma1000(b: u8, g: u8, r: u8) -> u32 {
    r as u32 * 299 + g as u32 * 587 + b as u32 * 114
}

/// "Dark, or a strong colour" as the judge band is (`v < 40 || (s > 120 && v > 120)` of
/// `bgr_to_hsv`), in whole numbers and without the hue it does not look at: v is the largest
/// channel, and s, 255 x (largest - smallest) / largest rounded, is over 120 exactly when
/// 510 x (largest - smallest) >= 241 x largest (the quotients next to 120.5 are 1/510 away from
/// it, far more than the float's rounding). Checked for every colour in the tests.
#[inline]
fn dark_or_strong(b: u8, g: u8, r: u8) -> bool {
    let mx = b.max(g).max(r) as u32;
    let mn = b.min(g).min(r) as u32;
    (mx < 40) | ((mx > 120) & (510 * (mx - mn) >= 241 * mx))
}

impl Detectors {
    pub fn new(reader: Arc<dyn TextReader>, read_clock: bool) -> Self {
        Detectors { reader, layout: Layout::default(), read_clock_overlay: read_clock, gear_model: crate::gear::GearIcons::load(), overtime_label: crate::overtime_label::OvertimeLabel::load() }
    }

    pub fn screen(&self, frame: &Frame) -> Screen {
        Screen::new(frame.width, frame.height)
    }

    /// A layout rectangle (given for 1280x720) of a frame of any size.
    pub fn crop(&self, frame: &Frame, r: Rect) -> Frame {
        self.screen(frame).crop(frame, r)
    }

    /// The share of a layout rectangle's pixels darker than `th` (luma): `dark_frac` of its crop,
    /// read in place (`frac_in`).
    fn dark_in(&self, frame: &Frame, r: Rect, th: u8) -> f64 {
        let under = th as u32 * 1000;
        frac_in(frame, r.scaled(frame.width as f64 / crate::hud::REF_W, frame.height as f64 / crate::hud::REF_H), |b, g, r| luma1000(b, g, r) < under)
    }

    /// The share of a layout rectangle's pixels brighter than `th` (luma): `bright_frac` of its crop.
    fn bright_in(&self, frame: &Frame, r: Rect, th: u8) -> f64 {
        let from = (th as u32 + 1) * 1000;
        frac_in(frame, r.scaled(frame.width as f64 / crate::hud::REF_W, frame.height as f64 / crate::hud::REF_H), |b, g, r| luma1000(b, g, r) >= from)
    }

    // ------------------------------------------------------------------ cheap presence checks
    pub fn timer_visible(&self, frame: &Frame) -> bool {
        let t = self.layout.timer;
        // white m:ss, or the yellow 延長中! of overtime (its luma stays under 190)
        (self.dark_in(frame, t, 60) > 0.25 && (self.bright_in(frame, t, 190) > 0.04 || hsv_frac(&self.crop(frame, t), |h, s, v| (12..=40).contains(&h) && s > 120 && v > 170) > 0.04))
            // overtime with the box full of a bright team colour: no longer dark, told by the label's shape
            || self.overtime_label_shown(frame)
    }

    /// The timer box shows 延長中!, by the label's shape (false without the learnt pattern).
    pub fn overtime_label_shown(&self, frame: &Frame) -> bool {
        self.overtime_label.as_ref().map_or(false, |m| m.shown(&self.crop(frame, self.layout.timer)))
    }

    /// The map screen (opened with X, alive or splatted): the close button's white X on a dark disc
    /// at the top left. The battle HUD's top bar is not drawn then.
    pub fn map_open(&self, frame: &Frame) -> bool {
        let x = self.layout.map_close;
        self.bright_in(frame, x, 200) > 0.10 && self.dark_in(frame, x, 80) > 0.30
    }

    /// Respawn map overlay: white "復活まであと N秒" on a dark badge and the map-close disc.
    pub fn dead_overlay(&self, frame: &Frame) -> bool {
        let lab = self.layout.respawn_label;
        self.bright_in(frame, lab, 200) > 0.12 && self.dark_in(frame, lab, 80) > 0.25 && self.map_open(frame)
    }

    /// The judge band is dark, or filled with the winning team's colour on a knockout.
    pub fn judge_visible(&self, frame: &Frame) -> bool {
        // (the whole width of the screen: in place and in whole numbers, `dark_or_strong`)
        let band = self.layout.judge_band.scaled(frame.width as f64 / crate::hud::REF_W, frame.height as f64 / crate::hud::REF_H);
        frac_in(frame, band, dark_or_strong) > 0.5
    }

    // ------------------------------------------------------------------ battle frame (one OCR batch)
    pub fn read_battle_frame(&self, frame: &Frame, t: f64, with_clock: bool, ctx: FrameContext) -> BattleFrame {
        use crate::counts::{dominant_hue, find_labels, hue_dist, layout_for, CountLayout, LabelHit, BOX_BAND, FLAG_BAND};
        let scr = self.screen(frame);
        let l = &self.layout;
        let prof = crate::text::profile_enabled();
        let t0 = crate::clock::Instant::now();
        // text crops, each with its field and the scale the OCR model reads it at
        let mut crops: Vec<(Field, Frame, f64)> = Vec::with_capacity(12);
        let mut idx = std::collections::HashMap::new();
        let mut push = |key: &'static str, field: Field, f: Frame, ocr_scale: f64| {
            idx.insert(key, crops.len());
            crops.push((field, f, ocr_scale));
        };
        push("timer", Field::Timer, scr.crop(frame, l.timer), 2.0);
        // counts: under the "のこり" labels (fixed boxes or flags on the track, depending on the rule)
        let layout = layout_for(ctx.rule);
        // ナワバリ / トリカラ have no counts: what a search finds there is scenery
        let no_counts = matches!(ctx.rule, Some("nawabari") | Some("tricolor"));
        let mut labels: Vec<LabelHit> = Vec::new();
        let mut used_layout = None;
        if !no_counts && matches!(layout, Some(CountLayout::Boxes) | None) {
            labels = find_labels(frame, BOX_BAND, 2, 0.45);
            if !labels.is_empty() {
                used_layout = Some(CountLayout::Boxes);
            }
        }
        if !no_counts && labels.is_empty() && matches!(layout, Some(CountLayout::Flags) | None) {
            labels = find_labels(frame, FLAG_BAND, 2, 0.55).into_iter().filter(|h| (h.y - 128).abs() <= 3).collect();
            if !labels.is_empty() {
                used_layout = Some(CountLayout::Flags);
            }
        }
        // whose count: the boxes are ours on the left; a flag is ours when it has our colour (the team
        // colours come from the player icons) and otherwise when it is right of the centre
        let mut side_of: Vec<Side> = Vec::new();
        if used_layout == Some(CountLayout::Flags) {
            let (lb, rb) = l.icon_boxes();
            let team = |bx: &[Rect; 4]| -> Option<f32> {
                let mut r = bx[0];
                r.x2 = bx[3].x2;
                dominant_hue(frame, r, 0.15)
            };
            let (ours, theirs) = (team(&lb), team(&rb));
            for h in &labels {
                let by_pos = if h.cx() >= 640 { Side::Our } else { Side::Their };
                let side = match (dominant_hue(frame, h.body_rect(), 0.25), ours, theirs) {
                    (Some(fh), Some(o), Some(th)) if hue_dist(o, th) >= 20.0 => {
                        if hue_dist(fh, o) + 8.0 < hue_dist(fh, th) {
                            Side::Our
                        } else if hue_dist(fh, th) + 8.0 < hue_dist(fh, o) {
                            Side::Their
                        } else {
                            by_pos
                        }
                    }
                    _ => by_pos,
                };
                side_of.push(side);
            }
            // two flags claimed by one team: the one on the wrong side of the centre is the other's
            if side_of.len() == 2 && side_of[0] == side_of[1] {
                let pos: Vec<Side> = labels.iter().map(|h| if h.cx() >= 640 { Side::Our } else { Side::Their }).collect();
                side_of = if pos[0] != pos[1] { pos } else { vec![Side::Our, Side::Their] };
            }
        } else {
            side_of = labels.iter().map(|h| if h.cx() < 640 { Side::Our } else { Side::Their }).collect();
        }
        // fixed boxes: under their labels, or at their place when filled with the team colour (the
        // label is not found there: エリア held, アサリ basket open); not on a guess before a box
        // has been seen (ヤグラ/ホコ scenery fills the same place)
        if used_layout == Some(CountLayout::Boxes) || layout == Some(CountLayout::Boxes) {
            let fixed = crate::counts::box_digits(frame, &labels, ctx.rule);
            for (side, key) in [(0usize, "count_l"), (1, "count_r")] {
                if let Some(b) = fixed[side] {
                    push(key, if b.filled { Field::CountFilled } else { Field::Count }, scr.crop(frame, b.rect), 2.0);
                }
            }
        } else {
            let (mut have_l, mut have_r) = (false, false);
            for (h, side) in labels.iter().zip(side_of.iter()) {
                if *side == Side::Our && !have_l {
                    have_l = true;
                    push("count_l", Field::Count, scr.crop(frame, h.digits_rect()), 2.0);
                } else if *side == Side::Their && !have_r {
                    have_r = true;
                    push("count_r", Field::Count, scr.crop(frame, h.digits_rect()), 2.0);
                }
            }
        }
        // penalties sit under the fixed boxes (エリア/アサリ)
        let boxes = used_layout == Some(CountLayout::Boxes) || layout == Some(CountLayout::Boxes);
        let pl = scr.crop(frame, l.penalty_l);
        let pr = scr.crop(frame, l.penalty_r);
        let pl_on = boxes && bright_frac(&pl, 200) >= 0.03;
        let pr_on = boxes && bright_frac(&pr, 200) >= 0.03;
        if pl_on {
            push("pen_l", Field::Penalty, pl, 2.0);
        }
        if pr_on {
            push("pen_r", Field::Penalty, pr, 2.0);
        }
        let lab = scr.crop(frame, l.camon_label);
        let lab_on = bright_frac(&lab, 180) >= 0.02;
        if lab_on {
            push("label", Field::CamonLabel, lab, 3.0);
        }
        let mut feed_sigs: [Option<crate::feed::FeedSig>; 2] = [None, None];
        let mut feed_bars = [false; 2];
        for (i, r) in l.feed_rows.iter().enumerate() {
            let c = scr.crop(frame, *r);
            // a feed bar has its splat icons left of the text: a white icon (9-11 % of the box) on
            // the dark bar (51-72 %) in every bar checked, 1080p and 720p. The respawn-point prompt
            // ("+ スタート地点") sits where the upper bar goes and passes the text checks; with
            // scenery beside it the icon box is at most 27 % dark. Taken for the older bar moving
            // up, it made the lower bar a new kill (2026-11-11 stream, battle 15).
            //
            // Over bright ink the bar and its icon come out lighter: the icon box of a true bar is
            // 5-10 % white but only 32-45 % dark for as long as the bright ink is behind it (603 bar
            // frames of the test recordings; the text box stays 70 % dark or more in all but 8). A
            // bar that is on screen for under a second has no other frame to be found in: the first
            // of three kills within 0.7 s (5/12 battle 17: 38-43 % dark, found or not by where the
            // ten readings a second fell) and a kill in the last second of a battle (battle 24: 4.8 %
            // white, 44 % dark) were not counted. Such a frame is a bar when the text box is the
            // full-width bar (70 % dark) and holds a line of text centred in it. The prompt's pill
            // is narrower (under 55 % dark in 289 of 340 frames), has no white in its icon box, and
            // its text sits 83 px right of the centre.
            let ic = scr.crop(frame, l.feed_icons[i]);
            let (white, dark) = (hsv_frac(&ic, |_, s, v| s < 40 && v > 200), hsv_frac(&ic, |_, _, v| v < 60));
            let (text_dark, text_bright) = if c.is_empty() { (0.0, 0.0) } else { (dark_frac(&c, 60), bright_frac(&c, 200)) };
            if text_dark < 0.55 || text_bright < 0.03 {
                continue;
            }
            let sig = crate::feed::feed_sig(&c);
            if (white >= 0.05 && dark >= 0.45) || (white >= 0.04 && dark >= 0.30 && text_dark >= 0.70 && sig.is_some()) {
                feed_sigs[i] = sig;
                feed_bars[i] = true;
                push(if i == 0 { "feed0" } else { "feed1" }, Field::Feed, c, 2.0);
            }
        }
        // the death banner while splatted (white text with a dark outline on a dark ink splat)
        if ctx.dead {
            let l2 = scr.crop(frame, DEATH_LINE2);
            if bright_frac(&l2, 200) >= 0.02 {
                push("death1", Field::DeathLine1, white_text(&scr.crop(frame, DEATH_LINE1)), 1.5);
                push("death2", Field::DeathLine2, l2, 1.5);
            }
        }
        if with_clock && self.read_clock_overlay {
            push("clock_d", Field::ClockDate, scr.crop(frame, l.clock_date), 2.0);
            push("clock_t", Field::ClockTime, scr.crop(frame, l.clock_time), 2.0);
        }
        let t1 = crate::clock::Instant::now();
        let items: Vec<TextItem> = crops.iter().map(|(field, c, s)| TextItem::new(*field, c, *s)).collect();
        let lines = self.reader.read(&items);
        let t2 = crate::clock::Instant::now();
        let get = |key: &str| -> Option<&Line> { idx.get(key).map(|&i| &lines[i]) };

        let mut timer = get("timer").filter(|l| l.score >= 0.5).and_then(|l| parse_timer(&l.text));
        // overtime: the timer box shows 延長中! in orange; the battle goes on (counts, deaths, specials).
        // The label's shape decides where it is found (whatever the text reader makes of the box,
        // which a full box of team colour leaves unreadable); else the text or the orange letters.
        let overtime = self.overtime_label_shown(frame)
            || (timer.is_none()
                && (get("timer").map_or(false, |l| ["延長", "長中", "延長中"].iter().any(|k| l.text.contains(k))) || idx.get("timer").map_or(false, |&i| overtime_text(&crops[i].1))));
        if overtime {
            timer = Some(0);
        }
        // a filled box's reading that leaves a digit out covers little of the ink and scores low
        let count = |key: &str| {
            let min = if idx.get(key).map_or(false, |&i| crops[i].0 == Field::CountFilled) { FILLED_COUNT_MIN_SCORE } else { 0.5 };
            get(key).filter(|l| l.score >= min).and_then(|l| parse_count(&l.text))
        };
        let pen = |key: &str| -> Option<i32> {
            let l = get(key)?;
            if l.score < 0.5 {
                return None;
            }
            let t = normalize_digits(&l.text);
            let m = re!(r"\+?\s*(\d{1,3})").captures(&t)?;
            m[1].parse().ok()
        };
        let gauge = crate::gauge::read(frame);
        let (cl, cr) = (count("count_l"), count("count_r"));
        let mut hud = HudReading {
            t,
            timer,
            count_l: cl,
            count_r: cr,
            penalty_l: if pl_on { pen("pen_l") } else { None },
            penalty_r: if pr_on { pen("pen_r") } else { None },
            alive_l: [true; 4],
            alive_r: [true; 4],
            lead: None,
            special: if gauge.visible { gauge.pct() as f64 / 100.0 } else { 0.0 },
            special_ready: gauge.ready(),
            special_white: gauge.white as f64,
            clock: None,
            special_pct: if gauge.visible { Some(gauge.pct()) } else { None },
            count_l_raw: cl,
            count_r_raw: cr,
            death_text: None,
            overtime,
            ot_side: None,
            ot_fill: None,
            sp_ready_l: [0.0; 4],
            sp_ready_r: [0.0; 4],
            team_l: None,
            team_r: None,
            hurt: None,
            low_ink: Some(crate::effects::low_ink(frame)).filter(|v| *v >= 40),
            // (only while the player is splatted: the signal 「やられた！」 is sent then)
            ouch: if ctx.dead { Some(crate::effects::ouch_signal(frame)).filter(|v| *v >= 40) } else { None },
        };
        // (who is splatted and whose special is ready: the pipeline's icon pass, `crate::lamps`)
        let teams = crate::icon_state::team_colors(frame, &self.layout);
        hud.team_l = teams[0];
        hud.team_r = teams[1];
        // (the icons' glow is read by the pipeline's own, faster icon pass)
        let known = ctx.teams.or(match (teams[0], teams[1]) {
            (Some(a), Some(b)) => Some([a, b]),
            _ => None,
        });
        if overtime {
            let tc = known.map(|k| [Some(k[0]), Some(k[1])]).unwrap_or(teams);
            if let Some((side, fill)) = overtime_gauge(frame, tc) {
                hud.ot_side = Some(side);
                hud.ot_fill = Some(fill);
            }
        }
        // the damage overlay in the opponents' colour (the battle's colours: one frame's can be off)
        hud.hurt = crate::effects::hurt(frame, known.map(|k| k[1]));
        hud.lead = self.read_lead(frame);
        if with_clock && self.read_clock_overlay {
            hud.clock = parse_clock(get("clock_d").map(|l| l.text.as_str()).unwrap_or(""), get("clock_t").map(|l| l.text.as_str()).unwrap_or(""));
        }
        if let (Some(a), Some(b)) = (get("death1"), get("death2")) {
            let banner = DEAD_MARKERS.iter().chain(["pら", "ゃら"].iter()).any(|k| b.text.contains(k));
            if banner && a.score >= 0.4 && !a.text.trim().is_empty() {
                hud.death_text = Some(a.text.trim().to_string());
            }
        }
        let dead = if lab_on { get("label").and_then(|l| classify_death_label(&l.text)) } else { None };
        let mut feed = Vec::new();
        for (i, key) in ["feed0", "feed1"].iter().enumerate() {
            if !feed_bars[i] {
                continue;
            }
            // a bar is there (its splat icons): an entry whatever the reader made of its text
            let (text, score) = get(key).map(|l| (l.text.clone(), l.score)).unwrap_or_default();
            let kind = if ["たおし", "おした", "おしだ", "おしE", "倒し"].iter().any(|k| text.contains(k)) { FeedKind::Kill } else { FeedKind::Other };
            if text.is_empty() && feed_sigs[i].is_none() {
                continue;
            }
            feed.push(FeedEntry { row: i, kind, text, score, sig: feed_sigs[i].take() });
        }
        if prof {
            eprintln!("battle frame: crops {:.1} ms ({} regions), ocr {:.1} ms, rest {:.1} ms", (t1 - t0).as_secs_f64() * 1e3, idx.len(), (t2 - t1).as_secs_f64() * 1e3, t2.elapsed().as_secs_f64() * 1e3);
        }
        BattleFrame { hud, dead, feed, labels }
    }

    pub fn read_timer(&self, frame: &Frame) -> Option<u32> {
        let l = self.reader.read_one(Field::Timer, &self.crop(frame, self.layout.timer), 2.0);
        if l.score < 0.5 {
            return None;
        }
        parse_timer(&l.text)
    }

    /// The yellow "リード!" badge next to the leading team's icons.
    pub fn read_lead(&self, frame: &Frame) -> Option<Side> {
        let badge = |r: Rect| {
            let c = self.crop(frame, r);
            if c.is_empty() {
                0.0
            } else {
                hsv_frac(&c, |h, s, v| (20..=45).contains(&h) && s > 90 && v > 150)
            }
        };
        let (l, r) = (badge(self.layout.lead_l), badge(self.layout.lead_r));
        if l.max(r) < 0.25 {
            None
        } else if l >= r {
            Some(Side::Our)
        } else {
            Some(Side::Their)
        }
    }

    pub fn read_clock(&self, frame: &Frame) -> Option<NaiveDateTime> {
        if !self.read_clock_overlay {
            return None;
        }
        let d = self.crop(frame, self.layout.clock_date);
        let t = self.crop(frame, self.layout.clock_time);
        let lines = self.reader.read(&[TextItem::new(Field::ClockDate, &d, 2.0), TextItem::new(Field::ClockTime, &t, 2.0)]);
        parse_clock(&lines[0].text, &lines[1].text)
    }

    pub fn read_death_label(&self, frame: &Frame) -> Option<bool> {
        let c = self.crop(frame, self.layout.camon_label);
        if c.is_empty() || bright_frac(&c, 180) < 0.02 {
            return None;
        }
        classify_death_label(&self.reader.read_one(Field::CamonLabel, &c, 3.0).text)
    }

    // ------------------------------------------------------------------ non-battle scenes
    /// Classify a frame that is not showing the in-battle HUD. With `allow_ocr` false only the pixel
    /// checks run (the caller rate-limits OCR outside battles).
    pub fn scene_non_battle(&self, frame: &Frame, allow_ocr: bool) -> Scene {
        if self.dead_overlay(frame) {
            return Scene::DeadMap;
        }
        if !allow_ocr {
            return Scene::Other;
        }
        let l = &self.layout;
        // gather every candidate crop whose cheap pre-check passes, OCR them in one batch, then decide
        let mut crops: Vec<(Field, Frame)> = Vec::new();
        let mut keys: Vec<&'static str> = Vec::new();
        let mut push = |k: &'static str, field: Field, f: Frame| {
            keys.push(k);
            crops.push((field, f));
        };
        // a dark panel with WIN/LOSE on it is also the X-match series summary; a scoreboard has
        // player rows with white point totals
        let rows_on = self.bright_in(frame, l.rows_top[0].inked, 180) > 0.02 || self.bright_in(frame, l.rows_bottom[0].inked, 180) > 0.02;
        let panel_dark = rows_on && self.dark_in(frame, l.sb_panel, 70) > 0.6;
        if panel_dark {
            push("sb_top", Field::SbTopLabel, self.crop(frame, l.sb_top_label));
        }
        let banner_dark = self.dark_in(frame, l.result_banner, 40) > 0.5;
        if banner_dark {
            push("banner", Field::ResultBanner, self.crop(frame, l.result_banner));
        }
        let judge = self.judge_visible(frame);
        if judge {
            push("judge_our", Field::Judge, self.crop(frame, l.judge_our));
            push("judge_their", Field::Judge, self.crop(frame, l.judge_their));
        }
        let intro_dark = self.dark_in(frame, l.intro_rule, 40) > 0.35;
        if intro_dark {
            push("objective", Field::Objective, self.crop(frame, l.intro_objective));
            // the stage's name at the bottom right: the intro all the same when the objective line
            // is not read (the glyph reader lost it in most frames where its first two letters ran
            // together, and outside battles a frame is read once a second only)
            push("intro_stage", Field::IntroStage, self.crop(frame, l.intro_stage));
        }
        let mm = self.crop(frame, l.matchmaking);
        let mm_on = dark_frac(&mm, 60) > 0.5 && bright_frac(&mm, 180) > 0.03;
        if mm_on {
            push("mm", Field::Matchmaking, mm);
        }
        for (k, r, field) in [("xp", l.lobby_xpower, Field::XPower), ("xp2", l.result_xpower, Field::XPowerResult)] {
            let c = self.crop(frame, r);
            if dark_frac(&c, 80) > 0.25 && bright_frac(&c, 180) > 0.02 {
                push(k, field, c);
            }
        }
        if crops.is_empty() {
            return Scene::Other;
        }
        let items: Vec<TextItem> = crops.iter().map(|(field, c)| TextItem::new(*field, c, 2.0)).collect();
        // a reader that batches reads them all at once; any other reads a crop only when the
        // decision below gets to it (the intro's stage name, the slowest, is seldom needed): the
        // same lines, the same decision
        let lines: std::cell::RefCell<Vec<Option<Line>>> =
            std::cell::RefCell::new(if self.reader.batches() { self.reader.read(&items).into_iter().map(Some).collect() } else { vec![None; items.len()] });
        let line = |k: &str| -> Option<Line> {
            let i = keys.iter().position(|&x| x == k)?;
            let mut ls = lines.borrow_mut();
            if ls[i].is_none() {
                ls[i] = Some(self.reader.read(&items[i..i + 1]).into_iter().next().unwrap_or_default());
            }
            ls[i].clone()
        };
        let text = |k: &str| line(k).map(|l| l.text).unwrap_or_default();
        let conf = |k: &str| line(k).map_or(0.0, |l| l.score);
        // a confident WIN!/LOSE... team label: "LO" at 0.3 is the victory pose, not the scoreboard
        if panel_dark && conf("sb_top") >= 0.5 && result_from_text(&text("sb_top")).is_some() {
            return Scene::Scoreboard;
        }
        if banner_dark && result_from_text(&text("banner")).is_some() {
            return Scene::ResultBanner;
        }
        if judge && (looks_like_judge(&text("judge_our")) || looks_like_judge(&text("judge_their"))) {
            return Scene::Judge;
        }
        if intro_dark {
            let o = text("objective");
            if ["ガチ", "ナワバリ", "運", "確保", "トリカラ", "塗", "ゴール"].iter().any(|k| o.contains(k)) {
                return Scene::Intro;
            }
            if conf("intro_stage") >= 0.6 && refdata::fuzzy_key("stage", &text("intro_stage"), 0.8).is_some() {
                return Scene::Intro;
            }
        }
        if mm_on {
            let m = text("mm");
            if m.contains("マッチ") || m.contains("経過") {
                return Scene::Matchmaking;
            }
        }
        if parse_x_power(&text("xp")).is_some() || parse_x_power(&text("xp2")).is_some() {
            return Scene::Lobby;
        }
        Scene::Other
    }

    pub fn read_result_banner(&self, frame: &Frame) -> Option<Outcome> {
        result_from_text(&self.reader.read_one(Field::ResultBanner, &self.crop(frame, self.layout.result_banner), 2.0).text)
    }

    /// Final scores on the judge screen, each with its reading's score; the winner's box reads
    /// ノックアウト! on a knockout.
    pub fn read_judge(&self, frame: &Frame) -> (Option<(i32, f32)>, Option<(i32, f32)>, Option<Side>) {
        let our = self.crop(frame, self.layout.judge_our);
        let their = self.crop(frame, self.layout.judge_their);
        let lines = self.reader.read(&[TextItem::new(Field::Judge, &our, 2.0), TextItem::new(Field::Judge, &their, 2.0)]);
        let mut ko = None;
        let mut vals = [None, None];
        for (i, l) in lines.iter().enumerate() {
            if ["ノックアウト", "ノックア", "ックア", "クアウ", "クアゥ", "ノック"].iter().any(|k| l.text.contains(k)) {
                ko = Some(if i == 0 { Side::Our } else { Side::Their });
                continue;
            }
            // "0カウント" often reads as "Oカウント": digits normalised first
            let txt = normalize_digits(&l.text);
            let cap = re!(r"(\d{1,3})\s*[カ力][ウゥ]").captures(&txt).or_else(|| re!(r"(\d{1,3})\s*ウント").captures(&txt));
            if let Some(m) = cap {
                let v: i32 = m[1].parse().unwrap_or(999);
                if v <= 100 {
                    vals[i] = Some((v, l.score));
                }
            }
        }
        (vals[0], vals[1], ko)
    }

    /// Each team's share of the turf on Turf War's result screen, where other rules show the
    /// counts (the same two boxes).
    pub fn read_judge_pct(&self, frame: &Frame) -> [Option<f32>; 2] {
        let our = self.crop(frame, self.layout.judge_our);
        let their = self.crop(frame, self.layout.judge_their);
        let lines = self.reader.read(&[TextItem::new(Field::JudgePct, &our, 2.0), TextItem::new(Field::JudgePct, &their, 2.0)]);
        let v = |i: usize| lines.get(i).filter(|l| l.score >= 0.8).and_then(|l| parse_percent(&l.text));
        [v(0), v(1)]
    }

    /// Rule and stage keys from the pre-battle intro screen.
    pub fn read_intro(&self, frame: &Frame) -> (Option<String>, Option<String>) {
        let rule_c = self.crop(frame, self.layout.intro_rule);
        let obj_c = self.crop(frame, self.layout.intro_objective);
        let stage_c = self.crop(frame, self.layout.intro_stage);
        let lines = self.reader.read(&[
            TextItem::new(Field::IntroRule, &rule_c, 2.0),
            TextItem::new(Field::Objective, &obj_c, 2.0),
            TextItem::new(Field::IntroStage, &stage_c, 2.0),
        ]);
        let rule = rule_from_text(&format!("{} {}", lines[0].text, lines[1].text));
        let stage = refdata::fuzzy_key("stage", &lines[2].text, 0.45).map(|(k, _)| k.to_string());
        (rule, stage)
    }

    pub fn read_lobby(&self, frame: &Frame) -> LobbyInfo {
        let l = &self.layout;
        let crops = [
            self.crop(frame, l.lobby_xpower),
            self.crop(frame, l.result_xpower),
            self.crop(frame, l.result_xdelta),
            self.crop(frame, l.lobby_rule),
            self.crop(frame, l.lobby_stage1),
            self.crop(frame, l.lobby_stage2),
        ];
        let fields = [Field::XPower, Field::XPowerResult, Field::XDelta, Field::LobbyRule, Field::LobbyStage, Field::LobbyStage];
        let items: Vec<TextItem> = crops.iter().zip(fields).map(|(c, f)| TextItem::new(f, c, 2.0)).collect();
        let lines = self.reader.read(&items);
        let parse_xp = |s: &str| parse_x_power(s);
        let mut x_power = parse_xp(&lines[0].text);
        let mut x_delta = None;
        let mut from_result_panel = false;
        if x_power.is_none() {
            x_power = parse_xp(&lines[1].text);
            from_result_panel = x_power.is_some();
            if lines[2].score >= 0.5 {
                if let Some(m) = re!(r"([+-])\s*(\d{1,3})[.,](\d)").captures(&normalize_digits(&lines[2].text)) {
                    x_delta = format!("{}{}.{}", &m[1], &m[2], &m[3]).parse::<f64>().ok();
                }
            }
        }
        let rule = rule_from_text(&lines[3].text);
        let mut stages = Vec::new();
        for l in &lines[4..6] {
            if let Some((k, _)) = refdata::fuzzy_key("stage", &l.text, 0.45) {
                stages.push(k.to_string());
            }
        }
        LobbyInfo { x_power, from_result_panel, x_delta, rule, stages, lobby: if x_power.is_some() { Some("xmatch".into()) } else { None } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_from_intro_subtitles() {
        // the title font often OCRs as garbage ("天机"): the subtitle alone must give the rule
        assert_eq!(rule_from_text("天机 ガチホコを相手ゴールに運べ！").as_deref(), Some("hoko"));
        assert_eq!(rule_from_text("ガチヤグラ ヤグラに乗って相手ゴールに運べ！").as_deref(), Some("yagura"));
        assert_eq!(rule_from_text("ガチアサリを集めて相手ゴールに入れろ！").as_deref(), Some("asari"));
        assert_eq!(rule_from_text("エリアを確保せよ！").as_deref(), Some("area"));
        assert_eq!(rule_from_text("ナワバリバトル").as_deref(), Some("nawabari"));
    }

    #[test]
    fn text_helpers() {
        assert_eq!(result_from_text("Wil!"), Some(Outcome::Win));
        assert_eq!(result_from_text("LO5E"), Some(Outcome::Lose));
        assert_eq!(result_from_text("foo"), None);
        assert_eq!(rule_from_text("チャグラカジキ空港").as_deref(), Some("yagura"));
        assert_eq!(rule_from_text("ガチエリアを確保して守りぬけ!").as_deref(), Some("area"));
        assert_eq!(lobby_from_text("Xマッチ").as_deref(), Some("xmatch"));
        assert_eq!(classify_death_label("やられた"), Some(true));
        assert_eq!(classify_death_label("PShE"), Some(true));
        assert_eq!(classify_death_label("カモン"), Some(false));
        assert_eq!(classify_death_label("中"), None);
        assert!(looks_like_judge("ノックアゥト!"));
        let c = parse_clock("2026.07.04", "00:28:44").unwrap();
        assert_eq!(c.format("%Y-%m-%d %H:%M:%S").to_string(), "2026-07-04 00:28:44");
        assert!(parse_clock("Y2:1404", "00:208").is_none());
    }

    // every lobby's official name (what the glyph reader is taught for the scoreboard's header)
    // reads as that lobby: a Splatfest's two kinds are not Anarchy's
    #[test]
    fn every_lobby_name_reads_as_its_lobby() {
        let all = crate::refdata::list("lobby");
        assert_eq!(all.len(), 8);
        for n in all {
            assert_eq!(lobby_from_text(n.ja()).as_deref(), Some(n.key.as_str()), "{}", n.ja());
        }
        assert_eq!(lobby_from_text("フェスマッチ(オープン)").as_deref(), Some("splatfest_open"));
        assert_eq!(lobby_from_text("フェスマッチ(チャレンジ)").as_deref(), Some("splatfest_challenge"));
        assert_eq!(lobby_from_text("フェスマッチ").as_deref(), Some("splatfest_challenge"));
        assert_eq!(lobby_from_text("バンカラマッチ(オープン)").as_deref(), Some("bankara_open"));
        assert_eq!(lobby_from_text("バンカラマッチ(チャレンジ)").as_deref(), Some("bankara_challenge"));
        assert_eq!(lobby_from_text("マッチ"), None);
    }

    // the judge band's rule in whole numbers is the HSV rule, and "grey under / over a level"
    // without the division is the grey's, for every colour there is
    #[test]
    fn whole_number_rules_are_the_hsv_and_grey_rules_for_every_colour() {
        for b in 0..=255u8 {
            for g in 0..=255u8 {
                for r in 0..=255u8 {
                    let [_, s, v] = crate::frame::bgr_to_hsv([b, g, r]);
                    assert_eq!(dark_or_strong(b, g, r), v < 40 || (s > 120 && v > 120), "BGR {b} {g} {r}");
                    // (as `Frame::gray`)
                    let grey = ((r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000) as u8;
                    for th in [0u8, 40, 60, 70, 80, 180, 190, 200, 255] {
                        assert_eq!(luma1000(b, g, r) < th as u32 * 1000, grey < th, "BGR {b} {g} {r} under {th}");
                        assert_eq!(luma1000(b, g, r) >= (th as u32 + 1) * 1000, grey > th, "BGR {b} {g} {r} over {th}");
                    }
                }
            }
        }
    }

    struct NoText;
    impl TextReader for NoText {
        fn read(&self, items: &[TextItem<'_>]) -> Vec<Line> {
            vec![Line::default(); items.len()]
        }
    }

    fn plain_detectors() -> Detectors {
        Detectors { reader: Arc::new(NoText), layout: Layout::default(), read_clock_overlay: false, gear_model: None, overtime_label: None }
    }

    fn noise(w: usize, h: usize, seed: u64) -> Frame {
        let mut r = crate::mlp::Rng::new(seed);
        Frame::new(w, h, (0..w * h * 3).map(|_| (r.uniform() * 255.0) as u8).collect())
    }

    /// Mid greys: neither dark nor bright nor coloured, nothing any check looks for.
    fn grey(w: usize, h: usize, seed: u64) -> Frame {
        let mut r = crate::mlp::Rng::new(seed);
        let mut data = Vec::with_capacity(w * h * 3);
        for _ in 0..w * h {
            let v = 90 + (r.uniform() * 70.0) as u8;
            data.extend_from_slice(&[v, v, v]);
        }
        Frame::new(w, h, data)
    }

    /// Part of a layout rectangle filled: 0 black, 1 white, 2 grey, 3 and 4 strong colours, 5 white
    /// marks on black (a label, a button).
    fn fill(f: &mut Frame, rect: Rect, kind: u32, part: f64) {
        let q = rect.scaled(f.width as f64 / crate::hud::REF_W, f.height as f64 / crate::hud::REF_H);
        let x2 = (q.x1 as f64 + (q.x2 - q.x1) as f64 * part) as i32;
        for y in q.y1.max(0)..q.y2.min(f.height as i32) {
            for x in q.x1.max(0)..x2.min(q.x2).min(f.width as i32) {
                let c = match kind {
                    0 => [8u8, 8, 8],
                    1 => [250, 250, 250],
                    2 => [100, 100, 100],
                    3 => [30, 200, 240],
                    4 => [200, 60, 30],
                    _ => if (x * 7 + y * 13) % 5 == 0 { [250, 250, 250] } else { [8, 8, 8] },
                };
                f.set_px(x as usize, y as usize, c);
            }
        }
    }

    /// The screen checks as they were: on a copy of the rectangle, through its grey or HSV picture.
    fn checks_on_crops(det: &Detectors, f: &Frame) -> [bool; 4] {
        let l = &det.layout;
        let judge = {
            let c = det.crop(f, l.judge_band);
            !c.is_empty() && hsv_frac(&c, |_, s, v| v < 40 || (s > 120 && v > 120)) > 0.5
        };
        let x = det.crop(f, l.map_close);
        let map = bright_frac(&x, 200) > 0.10 && dark_frac(&x, 80) > 0.30;
        let lab = det.crop(f, l.respawn_label);
        let dead = bright_frac(&lab, 200) > 0.12 && dark_frac(&lab, 80) > 0.25 && map;
        let c = det.crop(f, l.timer);
        let timer = dark_frac(&c, 60) > 0.25 && (bright_frac(&c, 190) > 0.04 || hsv_frac(&c, |h, s, v| (12..=40).contains(&h) && s > 120 && v > 170) > 0.04);
        [judge, map, dead, timer]
    }

    fn checks_in_place(det: &Detectors, f: &Frame) -> [bool; 4] {
        [det.judge_visible(f), det.map_open(f), det.dead_overlay(f), det.timer_visible(f)]
    }

    // read where they are, the shares of a rectangle's pixels are the shares of its crop to the
    // last bit (inside the frame, over its edges, outside it), and the screen checks say the same
    #[test]
    fn screen_checks_in_place_are_the_crops_checks() {
        let det = plain_detectors();
        let l = det.layout.clone();
        // nothing on screen, and everything: both answers of every check
        let plain = grey(1280, 720, 1);
        assert_eq!(checks_in_place(&det, &plain), [false; 4]);
        assert_eq!(checks_on_crops(&det, &plain), [false; 4]);
        let mut all = plain.clone();
        fill(&mut all, l.judge_band, 0, 1.0);
        for rect in [l.map_close, l.respawn_label, l.timer] {
            fill(&mut all, rect, 5, 1.0);
        }
        assert_eq!(checks_in_place(&det, &all), [true; 4]);
        assert_eq!(checks_on_crops(&det, &all), [true; 4]);
        let rects = [l.timer, l.map_close, l.respawn_label, l.judge_band, l.sb_panel, l.result_banner, l.intro_rule, l.rows_top[0].inked, l.rows_bottom[0].inked];
        for (w, h, frames) in [(1280usize, 720usize, 12u64), (1920, 1080, 3), (640, 360, 8)] {
            for seed in 0..frames {
                let mut f = if seed % 2 == 0 { noise(w, h, seed * 31 + w as u64) } else { grey(w, h, seed * 31 + w as u64) };
                let mut r = crate::mlp::Rng::new(seed + 1000);
                for rect in rects {
                    let kind = (r.uniform() * 7.0) as u32;
                    if kind < 6 {
                        fill(&mut f, rect, kind, 0.2 + r.uniform() as f64 * 0.9);
                    }
                }
                for rect in [l.judge_band, l.sb_panel, l.result_banner, l.intro_rule, l.map_close, Rect::new(-20, -10, 300, 200), Rect::new(1200, 650, 1400, 800), Rect::new(1300, 0, 1400, 50), Rect::new(10, 10, 10, 40)] {
                    let c = det.crop(&f, rect);
                    for th in [0u8, 40, 70, 180, 200, 255] {
                        assert_eq!(det.dark_in(&f, rect, th).to_bits(), dark_frac(&c, th).to_bits(), "{w}x{h} {rect:?} dark {th}");
                        assert_eq!(det.bright_in(&f, rect, th).to_bits(), bright_frac(&c, th).to_bits(), "{w}x{h} {rect:?} bright {th}");
                    }
                }
                assert_eq!(checks_in_place(&det, &f), checks_on_crops(&det, &f), "{w}x{h} frame {seed}");
            }
        }
    }

    /// What the two largest screen checks cost on a 1280x720 frame, on a crop and in place:
    /// `cargo test --release --lib screen_checks_cost -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn screen_checks_cost() {
        let det = plain_detectors();
        let l = det.layout.clone();
        let f = noise(1280, 720, 7);
        let time = |run: &dyn Fn() -> bool| {
            let t = std::time::Instant::now();
            for _ in 0..200 {
                std::hint::black_box(run());
            }
            t.elapsed().as_secs_f64() * 1e3 / 200.0
        };
        let judge_crop = time(&|| {
            let c = det.crop(std::hint::black_box(&f), l.judge_band);
            !c.is_empty() && hsv_frac(&c, |_, s, v| v < 40 || (s > 120 && v > 120)) > 0.5
        });
        let judge_place = time(&|| det.judge_visible(std::hint::black_box(&f)));
        let panel_crop = time(&|| dark_frac(&det.crop(std::hint::black_box(&f), l.sb_panel), 70) > 0.6);
        let panel_place = time(&|| det.dark_in(std::hint::black_box(&f), l.sb_panel, 70) > 0.6);
        eprintln!("judge band (1280x110): on a crop through HSV {judge_crop:.3} ms, in place {judge_place:.3} ms");
        eprintln!("scoreboard panel dark (720x680): on a crop through grey {panel_crop:.3} ms, in place {panel_place:.3} ms");
    }
}

#[cfg(test)]
mod x_power_tests {
    use super::parse_x_power;

    #[test]
    fn x_power_with_or_without_its_point() {
        assert_eq!(parse_x_power("Xパワー:2381.4"), Some(2381.4));
        assert_eq!(parse_x_power("22014"), Some(2201.4));
        assert_eq!(parse_x_power("1234"), None);
        assert_eq!(parse_x_power("123456"), None);
    }
}
