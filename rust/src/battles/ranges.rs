//! Whole-recording analysis in time ranges, the part shared by the native workers (`parallel`) and
//! the browser's (`rust/wasm`, one WebAssembly instance per Web Worker): how the recording is split,
//! when a worker may stop, which of its battles it reports, and how the workers' battles become one
//! session.
//!
//! A worker analyses its range and keeps going past the end of it until the battle in progress (and
//! the lobby panel after it, which shows the X power change) has been seen; it reports only the
//! battles that started inside its range, so no battle is cut or counted twice.

use crate::battle::Battle;
use crate::pipeline::Pipeline;

/// One worker's share of a recording (seconds of video).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Range {
    pub start: f64,
    /// battles that start before this are the worker's
    pub end: f64,
    /// the worker never reads past this (`end` + the tail it may follow a battle for)
    pub hard_end: f64,
    /// the range begins where the analysis begins (nothing before it belongs to another worker)
    pub first: bool,
}

/// Ranges shorter than this hold a battle or two: more workers would not help.
pub const MIN_RANGE: f64 = 600.0;

/// Workers that make sense for `span` seconds of video when `jobs` are offered.
pub fn worker_count(span: f64, jobs: usize) -> usize {
    jobs.max(1).min(((span / MIN_RANGE).ceil() as usize).max(1))
}

/// `start..end` in `jobs` equal ranges (at most what `worker_count` allows); every range but the
/// last may run `tail` seconds over.
pub fn plan(start: f64, end: f64, jobs: usize, tail: f64) -> Vec<Range> {
    let start = start.max(0.0);
    let end = end.max(start);
    let span = end - start;
    let jobs = worker_count(span, jobs);
    let chunk = span / jobs as f64;
    (0..jobs)
        .map(|i| {
            let rs = start + chunk * i as f64;
            let re = if i + 1 == jobs { end } else { start + chunk * (i + 1) as f64 };
            let hard = if i + 1 == jobs { end } else { (re + tail).min(end) };
            Range { start: rs, end: re, hard_end: hard, first: i == 0 }
        })
        .collect()
}

/// Whether the worker of `range` has seen all it needs at `t`: its range is behind it and no battle
/// of its own is open (nor that battle's scoreboard or X-power panel still expected). A battle that
/// began after the range ended is the next worker's: it is not followed.
pub fn finished(pipe: &Pipeline, range: &Range, t: f64) -> bool {
    if t >= range.hard_end {
        return true;
    }
    if t < range.end {
        return false;
    }
    if !pipe.wants_more(t) {
        return true;
    }
    // (only a battle still open counts here: one already closed waits for its X-power panel)
    pipe.in_battle() && pipe.current().filter(|b| !b.finalized).map_or(false, |b| anchor(b).map_or(false, |a| a >= range.end))
}

fn anchor(b: &Battle) -> Option<f64> {
    b.t_intro.or(b.t_start)
}

/// The battles a worker reports: those that started inside its range. A battle joined midway at
/// the start of the range (no intro, its first reading within 15 s) belongs to the worker before.
pub fn keep(battles: Vec<Battle>, range: &Range) -> Vec<Battle> {
    let mut out: Vec<Battle> = battles
        .into_iter()
        .filter(|b| {
            let a = anchor(b).unwrap_or(range.start);
            let started_inside = a >= range.start - 0.01 && a < range.end;
            let partial_head = b.t_intro.is_none() && b.t_start.map_or(true, |s| s < range.start + 15.0);
            started_inside && !(!range.first && partial_head)
        })
        .collect();
    for b in &mut out {
        b.finalized = true;
    }
    out
}

/// Fill fields missing in `a` from a second record of the same battle.
fn merge_into(a: &mut Battle, b: Battle) {
    if a.readings.len() + 10 < b.readings.len() {
        let keep_xp = a.x_power_before;
        let keep_lobby = a.lobby.clone();
        let (keep_awards, keep_challenge, keep_cash, keep_level) = (std::mem::take(&mut a.awards), a.challenge, a.cash, a.level);
        *a = b;
        if a.awards.is_empty() {
            a.awards = keep_awards;
        }
        if a.challenge.is_none() {
            a.challenge = keep_challenge;
        }
        if a.cash.is_none() {
            a.cash = keep_cash;
        }
        if a.level.is_none() {
            a.level = keep_level;
        }
        if a.x_power_before.is_none() {
            a.x_power_before = keep_xp;
        }
        if a.lobby.is_none() {
            a.lobby = keep_lobby;
        }
        return;
    }
    macro_rules! fill {
        ($($f:ident),*) => { $( if a.$f.is_none() { a.$f = b.$f.clone(); } )* };
    }
    fill!(t_intro, t_start, t_end, t_result, t_scoreboard, clock_start, clock_end, lobby, rule, stage, result, knockout, judge_our, judge_their, judge_ko, x_power_before, x_power_after, scoreboard);
    if a.my_kills == 0 {
        a.my_kills = b.my_kills;
    }
    if a.awards.is_empty() {
        a.awards = b.awards;
    }
    if a.challenge.is_none() {
        a.challenge = b.challenge;
    }
    if a.cash.is_none() {
        a.cash = b.cash;
    }
    if a.level.is_none() {
        a.level = b.level;
    }
    if a.turf_percent.is_none() {
        a.turf_percent = b.turf_percent;
    }
}

/// All workers' battles as one session: in order, the same battle seen by two workers (its intro
/// straddled a boundary) merged, the lobby's state carried over the boundaries, numbered from 1.
pub fn merge(mut battles: Vec<Battle>) -> Vec<Battle> {
    // (a battle without an intro or a start, a scoreboard alone, is placed where it was seen: at
    // time 0 it sorted first and was taken for a second record of a battle that began the recording)
    let at = |b: &Battle| anchor(b).or(b.t_scoreboard).or(b.t_end).unwrap_or(0.0);
    battles.sort_by(|a, b| at(a).partial_cmp(&at(b)).unwrap_or(std::cmp::Ordering::Equal));
    let mut merged: Vec<Battle> = Vec::new();
    for b in battles {
        if let Some(last) = merged.last_mut() {
            if (at(&b) - at(last)).abs() < 20.0 {
                merge_into(last, b);
                continue;
            }
        }
        merged.push(b);
    }
    for i in 1..merged.len() {
        // (a battle that is not an X battle for certain takes nothing of an X battle before it,
        // and an X battle only the power of the last X battle of its rule: each rule has its own)
        let other = merged[i].not_xmatch();
        if merged[i].x_power_before.is_none() && !other {
            // (a battle whose rule is not known takes the battle before it)
            let rule = merged[i].rule.clone();
            let from = match &rule {
                Some(_) => merged[..i].iter().rev().find(|p| p.is_xmatch() && p.rule == rule),
                None => Some(&merged[i - 1]),
            };
            merged[i].x_power_before = from.and_then(|p| p.x_power_after.or(p.x_power_before));
        }
        if merged[i].lobby.is_none() {
            let before = merged[i - 1].lobby_guess();
            if !(other && before.as_deref() == Some("xmatch")) {
                merged[i].lobby = before;
            }
        }
    }
    crate::battle::settle_x_power(&mut merged);
    for (i, b) in merged.iter_mut().enumerate() {
        b.index = i + 1;
    }
    merged
}

/// Which decoded frames a worker reads: the first frame of every slot of `1 / fps` seconds, and of
/// those every `every`-th for the HUD (the rest feed the icon reader only). Frames
/// carry their own times, so the grid only thins them out.
#[derive(Clone, Debug)]
pub struct FrameGrid {
    fps: f64,
    every: u64,
    last_slot: i64,
}

impl FrameGrid {
    /// `hud_fps` HUD readings a second, `between` more frames between two of them.
    pub fn new(hud_fps: f64, between: usize) -> Self {
        let every = between as u64 + 1;
        FrameGrid { fps: hud_fps.max(0.1) * every as f64, every, last_slot: i64::MIN }
    }

    /// Frames a second the grid lets through.
    pub fn fps(&self) -> f64 {
        self.fps
    }

    fn slot(&self, t: f64) -> i64 {
        (t * self.fps + 1e-6).floor() as i64
    }

    /// Whether the frame at `t` opens a new slot (frames come in order of time). A time that is
    /// not a number, or endless, is no frame's: it opens none (as a slot it would be number 0, or
    /// the last one there is, and the frames after it would be dropped).
    pub fn wants(&self, t: f64) -> bool {
        t.is_finite() && self.slot(t) != self.last_slot
    }

    /// Take the frame at `t`: `Some(hud)` when it opens a slot (`hud`: it is a HUD frame).
    pub fn take(&mut self, t: f64) -> Option<bool> {
        if !t.is_finite() {
            return None;
        }
        let s = self.slot(t);
        if s == self.last_slot {
            return None;
        }
        self.last_slot = s;
        Some(s.rem_euclid(self.every as i64) == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn battle(intro: Option<f64>, start: Option<f64>) -> Battle {
        Battle { t_intro: intro, t_start: start, t_end: start.map(|s| s + 300.0), ..Default::default() }
    }

    #[test]
    fn ranges_cover_the_recording() {
        let r = plan(0.0, 3600.0, 4, 600.0);
        assert_eq!(r.len(), 4);
        assert_eq!(r[0], Range { start: 0.0, end: 900.0, hard_end: 1500.0, first: true });
        assert_eq!(r[3], Range { start: 2700.0, end: 3600.0, hard_end: 3600.0, first: false });
        // a short recording gets one worker however many are offered
        assert_eq!(plan(0.0, 500.0, 8, 600.0).len(), 1);
        assert_eq!(plan(100.0, 1400.0, 8, 600.0).len(), 3);
        assert_eq!(worker_count(1201.0, 8), 3);
    }

    #[test]
    fn a_worker_keeps_what_started_in_its_range() {
        let r = Range { start: 900.0, end: 1800.0, hard_end: 2400.0, first: false };
        let kept = keep(
            vec![
                battle(None, Some(905.0)),         // joined midway: the worker before has it
                battle(Some(1000.0), Some(1012.0)), // its own
                battle(None, Some(1500.0)),        // no intro seen, but well inside
                battle(Some(1810.0), Some(1822.0)), // began after the range: the next worker's
            ],
            &r,
        );
        assert_eq!(kept.iter().map(|b| b.t_start.unwrap()).collect::<Vec<_>>(), vec![1012.0, 1500.0]);
        assert!(kept.iter().all(|b| b.finalized));
        // the first range keeps a battle already running when the recording starts
        let first = Range { start: 0.0, end: 900.0, hard_end: 1500.0, first: true };
        assert_eq!(keep(vec![battle(None, Some(3.0))], &first).len(), 1);
    }

    #[test]
    fn workers_battles_become_one_session() {
        let mut a = battle(Some(880.0), Some(892.0));
        a.x_power_after = Some(2100.5);
        a.lobby = Some("xmatch".into());
        let mut dup = battle(Some(881.0), None);
        dup.stage = Some("yunohana".into());
        let c = battle(Some(1300.0), Some(1312.0));
        let m = merge(vec![c, dup, a]);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].index, 1);
        assert_eq!(m[0].stage.as_deref(), Some("yunohana"));
        assert_eq!(m[0].t_start, Some(892.0));
        assert_eq!(m[1].index, 2);
        assert_eq!(m[1].x_power_before, Some(2100.5));
        assert_eq!(m[1].lobby.as_deref(), Some("xmatch"));
    }

    #[test]
    fn the_grid_thins_frames_by_time() {
        // 30 frames a second in, 2 HUD readings a second with 3 frames between them (8 a second)
        let mut g = FrameGrid::new(2.0, 3);
        assert_eq!(g.fps(), 8.0);
        let mut taken = Vec::new();
        for k in 0..60 {
            let t = k as f64 / 30.0;
            let w = g.wants(t);
            let got = g.take(t);
            assert_eq!(w, got.is_some());
            if let Some(h) = got {
                taken.push((k, h));
            }
        }
        assert_eq!(taken.len(), 16);
        assert_eq!(taken.iter().filter(|x| x.1).count(), 4);
        assert_eq!(taken[0], (0, true));
        assert_eq!(taken[4], (15, true));
    }

    // a frame whose time is not a number is not read and leaves the grid as it was (it used to
    // take slot 0 as a HUD frame: a recording's first real frame was then dropped)
    #[test]
    fn a_frame_without_a_time_is_not_read() {
        let mut g = FrameGrid::new(2.0, 3);
        for t in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(!g.wants(t));
            assert_eq!(g.take(t), None);
        }
        assert_eq!(g.take(0.0), Some(true));
        assert_eq!(g.take(f64::NAN), None);
        assert_eq!(g.take(0.125), Some(false));
        assert_eq!(g.take(f64::INFINITY), None);
        assert_eq!(g.take(0.5), Some(true));
    }

    // an X battle's power and lobby are not handed on to a battle that is not an X battle for
    // certain (another lobby on its scoreboard, or Turf War)
    #[test]
    fn a_battle_of_another_lobby_takes_nothing_of_the_x_battle_before_it() {
        let mut x = battle(Some(100.0), Some(112.0));
        x.x_power_after = Some(2100.5);
        x.lobby = Some("xmatch".into());
        let mut turf = battle(Some(600.0), Some(612.0));
        turf.rule = Some("nawabari".into());
        let mut open = battle(Some(1100.0), Some(1112.0));
        open.lobby = Some("bankara_open".into());
        let unknown = battle(Some(1600.0), Some(1612.0));
        let m = merge(vec![x.clone(), turf, open, unknown]);
        assert_eq!(m.iter().map(|b| b.x_power_before).collect::<Vec<_>>(), [None, None, None, None]);
        assert_eq!(m.iter().map(|b| b.lobby.as_deref()).collect::<Vec<_>>(), [Some("xmatch"), None, Some("bankara_open"), Some("bankara_open")]);
        // (a battle that may be an X battle still gets both)
        let m = merge(vec![x, battle(Some(600.0), Some(612.0))]);
        assert_eq!((m[1].x_power_before, m[1].lobby.as_deref()), (Some(2100.5), Some("xmatch")));
    }

    // a scoreboard alone (no battle frame before it) is a battle of its own where it was seen, not
    // a part of the battle the recording begins with
    #[test]
    fn a_scoreboard_alone_is_placed_where_it_was_seen() {
        let first = battle(Some(5.0), Some(17.0));
        let alone = Battle { t_scoreboard: Some(700.0), t_end: Some(700.0), result: Some(crate::detectors::Outcome::Win), ..Default::default() };
        let later = battle(Some(900.0), Some(912.0));
        let m = merge(vec![later, alone, first]);
        assert_eq!(m.iter().map(|b| (b.index, b.t_start, b.t_scoreboard)).collect::<Vec<_>>(), [(1, Some(17.0), None), (2, None, Some(700.0)), (3, Some(912.0), None)]);
        assert_eq!(m[0].result, None);
    }
}
