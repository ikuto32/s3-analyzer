//! In-battle evaluation (評価値): the chance that the player's team wins, at every moment of a
//! battle, from what the HUD shows: the counts (with penalties) and the time left, the players alive
//! on each side, the splats so far, the specials ready and overtime. It is shown like a shogi
//! engine's evaluation: points (+600 = 73 %, the usual shogi scale) that are the sum of the factors
//! the page lists (count, players alive, splats, specials).
//!
//! The model is a logistic regression per rule on the player's own recorded battles (`s3 evaluate
//! train`, from analyses that keep the HUD readings, see `tools/archives.py evaldata`). The inputs
//! are differences between the teams, so the evaluation of a battle seen from the other side is the
//! same number with the other sign, and 0 (50 %) when nothing has happened yet. Each input is
//! scaled by the time left the way the spread of a random walk shrinks: a lead of 10 means more with
//! 20 s left than with 3 minutes. The splats so far are a rate (per minute, shrunk toward 0 early in
//! the battle) that matters in proportion to the time still to play. Every weight may also change
//! linearly over the battle.
//!
//! [`Tracker`] turns the HUD readings into the model's inputs, and reads nothing else: a battle's
//! events reach the live page later than the moment they are stamped with (a special fired is told
//! two seconds after the glow ended), so anything taken from them was one number while the battle
//! was on and another when it was replayed. The review of a recording and the training replay the
//! saved readings (`replay_readings`) through the same tracker the live page uses, and every
//! moment gets the number it had live.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::battle::{Battle, BattleEvent};
use crate::detectors::HudReading;

/// The length of the model's clock (seconds): a ranked battle's 5:00. A 3:00 battle (Turf War,
/// Tricolor) runs on it from 2:00 on (`Snapshot::clock`).
pub const LENGTH: f64 = 300.0;
/// Evaluation points per unit of log-odds (shogi convention).
pub const SCALE: f64 = 600.0;
/// A splat run counts as a death once it has lasted this long, and a run that starts again within
/// this gap is the same one: `crate::battle::merge_runs(runs, 1.5, 1.5)` over an icon's dead runs,
/// done as the readings arrive. (The rule the model was fitted with; the pipeline itself takes each
/// player's splats from the icon tracks, `crate::lamps`.)
const DEAD_MIN: f64 = 1.5;
const DEAD_GAP: f64 = 1.5;
/// An icon's special is ready in a reading whose `sp_ready_*` says so: the icon's state as the
/// pipeline writes it (1 while it glows, 0 otherwise).
const READY: f32 = 0.5;
/// A penalty reading that is momentarily unstable (the pipeline drops changing values) keeps its
/// last value this long.
const PENALTY_HOLD: f64 = 1.5;
/// The timer reading is used when it agrees with the time since GO within this many seconds.
const TIMER_SLACK: f64 = 10.0;
/// Who is moving the count now: the counts' change over this many seconds.
const CONTROL_WINDOW: f64 = 10.0;
/// A count that drops by more than BIG_DROP at once counts only once it has held CONFIRM seconds
/// with the old number not read once in that time: a misread ("54" read as "4" while an effect
/// covers a digit, "41" as "4" in a filled box) can pass the reader's own filter for a second or two
/// at 10 readings a second, while the right number keeps being read in between. Real big drops (a
/// clam basket goal) show this much later.
const BIG_DROP: i32 = 15;
const CONFIRM: f64 = 1.5;

/// The model's inputs (see [`features`]); the TIMED ones also appear multiplied by the elapsed share
/// of the battle.
pub const BASE: [&str; 10] = ["count", "ko", "penalty", "alive", "wipe", "kd", "special", "ot_lead", "ot_alive", "control"];
const NB: usize = BASE.len();
/// Inputs whose weight may change over the battle (indices into BASE).
pub const TIMED: [usize; 8] = [0, 1, 2, 3, 4, 5, 6, 9];
pub const NF: usize = NB + TIMED.len();
/// The factors the page shows, and which factor each base input belongs to.
pub const FACTORS: [&str; 4] = ["count", "alive", "kd", "special"];
const FACTOR_OF: [usize; NB] = [0, 0, 0, 1, 1, 2, 3, 0, 1, 0];

/// What the HUD says at one moment, from the player's side (index 0 = own team, 1 = enemy team).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Snapshot {
    pub t: f64,
    /// seconds since GO (the clock's first second: 5:00, or 3:00 in Turf War and Tricolor)
    pub elapsed: f64,
    /// seconds on the model's clock where that is not `elapsed`: the weights were fitted on a clock
    /// that ends at 5:00 whatever the rule (every battle's start was taken as 5:00 minus the clock
    /// at its first HUD frame), so a 3:00 battle starts on it at 2:00 (None: the same as `elapsed`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock: Option<f64>,
    /// seconds left on the timer; in overtime, how long overtime goes on if the trailing team stays
    /// off the objective (the 延長中! gauge times the rule's grace: zones 10 s, tower 5 s, Rainmaker
    /// 15 s, clams 20 s)
    pub left: f64,
    pub overtime: bool,
    /// remaining counts (100 = nothing yet), None in Turf War
    pub count: Option<[i32; 2]>,
    /// penalty counts under the counts (to be worked off before the count moves again)
    pub penalty: [i32; 2],
    pub alive: [u8; 2],
    /// splats so far (each player's icon greyed for at least 1.5 s)
    pub deaths: [u16; 2],
    /// players whose special is ready (their icon glows), among those alive
    pub sp_ready: [u8; 2],
    /// how far the counts (with penalties) moved in the player's team's favour in the last 10 s:
    /// own progress minus enemy progress (who has the objective now)
    #[serde(default)]
    pub control: i32,
}

/// How the inputs are scaled by time: `c` seconds are added to the time left (the spread never
/// reaches 0: overtime, the last seconds), the spread grows as (time left)^`gamma` (a random walk:
/// 0.5), and the splat rate starts from `k` seconds of "no difference".
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    pub c: f64,
    pub k: f64,
    pub gamma: f64,
}

impl Snapshot {
    /// Seconds on the model's clock (`clock`, which is `elapsed` in a 5:00 battle).
    pub fn model_clock(&self) -> f64 {
        self.clock.unwrap_or(self.elapsed)
    }
}

/// The model's inputs for one moment.
pub fn features(s: &Snapshot, p: &Params) -> [f64; NF] {
    let (c, k) = (p.c, p.k);
    let left = s.left.max(0.0);
    let u = ((left + c) / LENGTH).powf(p.gamma);
    let tau = (s.model_clock() / LENGTH).clamp(0.0, 1.0);
    let mut b = [0.0; NB];
    if let Some([own, enemy]) = s.count {
        let (co, ce) = (own.clamp(0, 100) as f64, enemy.clamp(0, 100) as f64);
        // who leads is the counts alone (the penalty is progress still to be made, not score)
        let eff = (ce - co) / 100.0;
        b[0] = (ce - co) / 100.0 / u;
        // progress near 100 (a knockout close): the square of each team's progress
        let (go, ge) = ((100.0 - co) / 100.0, (100.0 - ce) / 100.0);
        b[1] = (go * go - ge * ge) / u;
        b[2] = (s.penalty[1] - s.penalty[0]) as f64 / 100.0 / u;
        if s.overtime {
            b[7] = if eff > 0.0 { 1.0 } else if eff < 0.0 { -1.0 } else { 0.0 };
        }
        // the team moving the count now gains as long as it keeps the objective
        b[9] = (s.control as f64 / 10.0).tanh() / u;
    }
    let da = s.alive[0] as f64 - s.alive[1] as f64;
    b[3] = da / u;
    b[4] = ((s.alive[1] == 0) as i32 - (s.alive[0] == 0) as i32) as f64 / u;
    // splats per minute (enemy minus own), shrunk early on, mattering with the time still to play
    let rate = (s.deaths[1] as f64 - s.deaths[0] as f64) / ((s.model_clock().max(0.0) + k) / 60.0);
    b[5] = rate * u;
    b[6] = (s.sp_ready[0] as f64 - s.sp_ready[1] as f64) / u;
    if s.overtime {
        b[8] = da;
    }
    let mut x = [0.0; NF];
    x[..NB].copy_from_slice(&b);
    for (j, &i) in TIMED.iter().enumerate() {
        x[NB + j] = b[i] * tau;
    }
    x
}

/// Factor of each model input.
pub fn factor_of(feature: usize) -> usize {
    FACTOR_OF[base_of(feature)]
}

/// The base input of each model input (itself, or the one a TIMED input multiplies).
pub fn base_of(feature: usize) -> usize {
    if feature < NB {
        feature
    } else {
        TIMED[feature - NB]
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RuleModel {
    /// one weight per input (no intercept: an even battle is 0)
    pub w: Vec<f64>,
    #[serde(default)]
    pub battles: usize,
    #[serde(default)]
    pub samples: usize,
}

/// The evaluation model (`data/models/eval/live.json`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EvalModel {
    pub version: u32,
    pub scale: f64,
    pub c: f64,
    pub k: f64,
    /// (older files: the square root)
    #[serde(default = "half")]
    pub gamma: f64,
    pub features: Vec<String>,
    /// by rule key (area, yagura, hoko, asari, nawabari) and "any" for a rule not read yet
    pub rules: BTreeMap<String, RuleModel>,
    #[serde(default)]
    pub trained: String,
}

/// One evaluation.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Evaluation {
    pub t: f64,
    /// points, + = the player's team ahead
    pub value: f64,
    /// the player's team's chance to win, 0..1
    pub win: f64,
    /// the points of each factor (FACTORS order); they add up to `value`
    pub factors: [f64; 4],
    pub state: Snapshot,
}

fn half() -> f64 {
    0.5
}

impl EvalModel {
    pub const PATH: &'static str = "models/eval/live.json";

    pub fn params(&self) -> Params {
        Params { c: self.c, k: self.k, gamma: self.gamma }
    }

    pub fn load() -> Option<Self> {
        let m: EvalModel = crate::config::read_data_json(Self::PATH)?;
        (m.features.len() == NF && m.rules.values().all(|r| r.w.len() == NF)).then_some(m)
    }

    pub fn rule(&self, rule: Option<&str>) -> Option<&RuleModel> {
        rule.and_then(|r| self.rules.get(r)).or_else(|| self.rules.get("any"))
    }

    pub fn evaluate(&self, rule: Option<&str>, s: &Snapshot) -> Option<Evaluation> {
        // no rule read and no counts on screen: Turf War (the intro that names the rule was not seen)
        let rule = rule.or_else(|| (s.count.is_none() && s.model_clock() > 20.0).then_some("nawabari"));
        let m = self.rule(rule)?;
        let x = features(s, &self.params());
        let mut factors = [0.0; 4];
        for (i, xi) in x.iter().enumerate() {
            factors[factor_of(i)] += m.w[i] * xi * self.scale;
        }
        let value: f64 = factors.iter().sum();
        Some(Evaluation { t: s.t, value, win: crate::logit::sigmoid(value / self.scale), factors, state: s.clone() })
    }
}

/// One player icon: splats counted as `merge_runs` merges and filters its dead runs (`DEAD_MIN`,
/// `DEAD_GAP`).
#[derive(Clone, Copy, Debug, Default)]
struct Slot {
    dead_since: Option<f64>,
    run_start: f64,
    run_counted: bool,
    /// when the last run ended (the icon turned normal again)
    alive_since: Option<f64>,
    deaths: u16,
}

impl Slot {
    fn update(&mut self, t: f64, dead: bool) {
        if dead {
            if self.dead_since.is_none() {
                let joins = self.alive_since.map_or(false, |a| t - a <= DEAD_GAP);
                if !joins {
                    self.run_start = t;
                    self.run_counted = false;
                }
                self.dead_since = Some(t);
            }
            if !self.run_counted && t - self.run_start >= DEAD_MIN {
                self.deaths += 1;
                self.run_counted = true;
            }
        } else if self.dead_since.take().is_some() {
            self.alive_since = Some(t);
        }
    }
}

/// Follows one battle's readings and events and makes the model's snapshot of each moment.
#[derive(Clone, Debug, Default)]
pub struct Tracker {
    battle: Option<usize>,
    slots: [Slot; 8],
    penalty: [(i32, f64); 2],
    /// (t, own count + penalty, enemy count + penalty) over the last CONTROL_WINDOW seconds
    counts: std::collections::VecDeque<(f64, i32, i32)>,
    /// the counts as used (after the big-drop check), and a big drop waiting: (value, since)
    held: [Option<i32>; 2],
    pending: [Option<(i32, f64)>; 2],
    /// where the model's clock starts in the battle followed, and the `t_start` it was taken
    /// under: (`t_start`, the first reading's time minus what a 5:00 clock had run by then)
    clock0: Option<(f64, f64)>,
    /// (seconds since GO, win %) about once a second
    pub history: Vec<[f32; 2]>,
    pub last: Option<Evaluation>,
    /// the big moves of the evaluation in this battle
    pub swings: Vec<Swing>,
    recent: std::collections::VecDeque<Evaluation>,
    open: Option<OpenSwing>,
    /// moves over, waiting to show they last
    waiting: Vec<(Swing, f64, f64)>,
}

/// A big move of the evaluation that lasted: when it started, how far it went (points and win
/// chance), which factor moved most and the HUD before and after.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Swing {
    /// seconds since GO when it started
    pub at: f32,
    /// points gained (+) or lost (-)
    pub delta: f32,
    /// the win chance (%) before and after
    pub win_from: f32,
    pub win_to: f32,
    /// the factor that moved most (index into FACTORS)
    pub factor: u8,
    pub from: Snapshot,
    pub to: Snapshot,
}

/// A move: the win chance moved at least SWING_MIN within SWING_WINDOW seconds. It is kept when,
/// SWING_LAST seconds after its peak (splatted players are back by then), the win chance is still
/// SWING_KEEP away from where the move started, the same way, and never came back within SWING_BACK
/// of it in between: a pick traded back within seconds is no turning point, even when another one
/// happens to fall on the moment it is judged.
const SWING_MIN: f64 = 0.20;
const SWING_WINDOW: f64 = 8.0;
const SWING_LAST: f64 = 15.0;
const SWING_KEEP: f64 = 0.12;
const SWING_BACK: f64 = 0.06;

#[derive(Clone, Debug)]
struct OpenSwing {
    base: Evaluation,
    peak: Evaluation,
}

impl OpenSwing {
    fn close(self) -> Option<Swing> {
        let (a, b) = (&self.base, &self.peak);
        // the HUD must have changed: the time running out alone is no event
        let (x, y) = (&a.state, &b.state);
        if x.count == y.count && x.penalty == y.penalty && x.alive == y.alive && x.deaths == y.deaths && x.sp_ready == y.sp_ready && x.overtime == y.overtime {
            return None;
        }
        // a count never goes up in the game: a move that needs one to is a misread put right
        if let (Some(c0), Some(c1)) = (x.count, y.count) {
            if c1[0] > c0[0] || c1[1] > c0[1] {
                return None;
            }
        }
        let factor = (0..4).max_by(|&i, &j| (b.factors[i] - a.factors[i]).abs().partial_cmp(&(b.factors[j] - a.factors[j]).abs()).unwrap_or(std::cmp::Ordering::Equal)).unwrap_or(0);
        Some(Swing {
            at: x.elapsed as f32,
            delta: (b.value - a.value) as f32,
            win_from: (a.win * 100.0) as f32,
            win_to: (b.win * 100.0) as f32,
            factor: factor as u8,
            from: x.clone(),
            to: y.clone(),
        })
    }
}

impl Tracker {
    fn follow(&mut self, battle: usize) {
        if self.battle != Some(battle) {
            *self = Tracker { battle: Some(battle), ..Default::default() };
        }
    }

    /// The snapshot of a HUD reading of battle `battle` of `rule` (GO at `t_start`). Everything in
    /// it comes from the readings so far: who is alive and whose special is ready are the icons'
    /// states as this reading holds them, and the splats are counted from the alive flags.
    pub fn reading(&mut self, battle: usize, t_start: Option<f64>, rule: Option<&str>, r: &HudReading) -> Snapshot {
        self.follow(battle);
        let t = r.t;
        for i in 0..4 {
            self.slots[i].update(t, !r.alive_l[i]);
            self.slots[4 + i].update(t, !r.alive_r[i]);
        }
        // (a penalty never reaches 100: such a reading is a misread, as if nothing was read)
        for (side, v) in [r.penalty_l, r.penalty_r].into_iter().enumerate() {
            match v.filter(|p| (0..100).contains(p)) {
                Some(p) => self.penalty[side] = (p, t),
                None => {
                    if t - self.penalty[side].1 > PENALTY_HOLD {
                        self.penalty[side].0 = 0;
                    }
                }
            }
        }
        // The model's clock ends at 5:00 whatever the rule: the weights were fitted on battles whose
        // start was taken as "5:00 minus the clock at the first HUD frame", also where the clock
        // starts at 3:00 (Turf War, Tricolor). The clock is kept as it was fitted: it starts from
        // the battle's first reading, which gives `t_start` itself in a 5:00 battle and two minutes
        // before it in a 3:00 one. The elapsed time, which is shown and kept, is the time since GO.
        let (elapsed, clock) = match (t_start, r.timer) {
            (Some(s), timer) => {
                let start = match self.clock0 {
                    Some((under, start)) if under == s => start,
                    _ => {
                        let start = timer.map_or(s, |v| t - (LENGTH - v as f64));
                        self.clock0 = Some((s, start));
                        start
                    }
                };
                (t - s, t - start)
            }
            (None, Some(v)) => (LENGTH - v as f64, LENGTH - v as f64),
            _ => (0.0, 0.0),
        };
        let by_clock = (LENGTH - clock).max(0.0);
        let left = if r.overtime {
            crate::refdata::overtime_grace(rule).unwrap_or(10.0) * r.ot_fill.map_or(1.0, |f| f.clamp(0.0, 1.0) as f64)
        } else {
            match r.timer {
                Some(v) if t_start.is_none() || (v as f64 - by_clock).abs() <= TIMER_SLACK => v as f64,
                _ => by_clock,
            }
        };
        let alive = [r.alive_count_l() as u8, r.alive_count_r() as u8];
        for (side, (v, raw)) in [(r.count_l, r.count_l_raw), (r.count_r, r.count_r_raw)].into_iter().enumerate() {
            let Some(v) = v else { continue };
            match self.held[side] {
                // (the held number read again: the hold starts over)
                Some(h) if h - v > BIG_DROP => match self.pending[side] {
                    Some((pv, since)) if (pv - v).abs() <= 2 && !raw.map_or(false, |x| (x - h).abs() <= 2) => {
                        if t - since >= CONFIRM {
                            self.held[side] = Some(v);
                            self.pending[side] = None;
                        }
                    }
                    _ => self.pending[side] = Some((v, t)),
                },
                _ => {
                    self.held[side] = Some(v);
                    self.pending[side] = None;
                }
            }
        }
        let count = (r.count_l.is_some() || r.count_r.is_some()).then(|| [self.held[0].unwrap_or(100), self.held[1].unwrap_or(100)]);
        let mut control = 0;
        if let Some([o, e]) = count {
            let (o, e) = (o + self.penalty[0].0, e + self.penalty[1].0);
            while self.counts.front().map_or(false, |x| t - x.0 > CONTROL_WINDOW) {
                self.counts.pop_front();
            }
            if let Some(&(_, o0, e0)) = self.counts.front() {
                control = (o0 - o) - (e0 - e);
            }
            self.counts.push_back((t, o, e));
        }
        let ready = |flags: &[f32; 4], alive: &[bool; 4]| (0..4).filter(|&i| flags[i] >= READY && alive[i]).count() as u8;
        Snapshot {
            t,
            elapsed,
            clock: (clock != elapsed).then_some(clock),
            left,
            overtime: r.overtime,
            count,
            penalty: [self.penalty[0].0, self.penalty[1].0],
            alive,
            // (the alive flags' runs, as the model was fitted: a splat counts once its icon has been
            // down for DEAD_MIN. The icon pass's "splat" events are stamped a reading before they
            // are told, so counting them gave the live page a number one reading later than a replay)
            deaths: [(0..4).map(|i| self.slots[i].deaths).sum(), (4..8).map(|i| self.slots[i].deaths).sum()],
            sp_ready: [ready(&r.sp_ready_l, &r.alive_l), ready(&r.sp_ready_r, &r.alive_r)],
            control,
        }
    }

    /// Evaluate a reading and keep it (and a point of the curve about once a second).
    pub fn evaluate(&mut self, model: &EvalModel, battle: usize, t_start: Option<f64>, rule: Option<&str>, r: &HudReading) -> Option<&Evaluation> {
        let s = self.reading(battle, t_start, rule, r);
        let e = model.evaluate(rule, &s)?;
        let point = [e.state.elapsed as f32, (e.win * 100.0) as f32];
        if self.history.last().map_or(true, |p| point[0] - p[0] >= 1.0 || point[0] < p[0]) {
            self.history.push(point);
            if self.history.len() > 1200 {
                self.history.remove(0);
            }
        }
        self.track_swing(&e);
        self.last = Some(e);
        self.last.as_ref()
    }

    fn track_swing(&mut self, e: &Evaluation) {
        while self.recent.front().map_or(false, |x| e.t - x.t > SWING_WINDOW) {
            self.recent.pop_front();
        }
        if let Some(base) = self.recent.front() {
            let d = e.win - base.win;
            match &mut self.open {
                Some(o) => {
                    let dd = e.win - o.base.win;
                    let up = o.peak.win >= o.base.win;
                    if (dd > 0.0) == up && dd.abs() > (o.peak.win - o.base.win).abs() {
                        o.peak = e.clone();
                    }
                    // over once the evaluation stops moving that way
                    if d.abs() < SWING_MIN * 0.5 || (d > 0.0) != up {
                        self.end_move();
                    }
                }
                None => {
                    if d.abs() >= SWING_MIN {
                        self.open = Some(OpenSwing { base: base.clone(), peak: e.clone() });
                    }
                }
            }
        }
        self.recent.push_back(e.clone());
        self.confirm(e.t, e.win, false);
    }

    /// A move is over: it waits SWING_LAST seconds to show that it lasted.
    fn end_move(&mut self) {
        if let Some(o) = self.open.take() {
            // the next move starts from here, not from before this one
            let peak_t = o.peak.t;
            let base_win = o.base.win;
            self.recent.retain(|e| e.t >= peak_t);
            if let Some(s) = o.close() {
                self.waiting.push((s, base_win, peak_t));
            }
        }
    }

    /// Drop the waiting moves the win chance came back from; keep those still SWING_KEEP away from
    /// where they started SWING_LAST seconds after the peak (`last`: the battle is over, judge them
    /// by the last evaluation).
    fn confirm(&mut self, t: f64, win: f64, last: bool) {
        let mut i = 0;
        while i < self.waiting.len() {
            let (s, base, peak_t) = &self.waiting[i];
            // how far the win chance still is from where the move started, the way it moved
            let away = if s.delta > 0.0 { win - base } else { base - win };
            if t > *peak_t && away < SWING_BACK {
                self.waiting.remove(i);
                continue;
            }
            if !last && t < peak_t + SWING_LAST {
                i += 1;
                continue;
            }
            let (s, _, _) = self.waiting.remove(i);
            if away >= SWING_KEEP {
                self.swings.push(s);
                if self.swings.len() > 40 {
                    self.swings.remove(0);
                }
            }
        }
    }

    /// Close a move still under way and judge the waiting ones (the battle is over).
    pub fn finish_swing(&mut self) {
        self.end_move();
        if let Some(e) = self.last.clone() {
            self.confirm(e.t, e.win, true);
        }
    }

    /// The battle is over: the curve ends at the result (100 % won, 0 % lost) one second after the
    /// last evaluation.
    pub fn finish(&mut self, won: Option<bool>) {
        self.finish_swing();
        if let (Some(w), Some(last)) = (won, self.history.last().copied()) {
            self.history.push([last[0] + 1.0, if w { 100.0 } else { 0.0 }]);
        }
    }
}

/// A finished battle's readings with the counts the page had at each moment: the raw reads through
/// a live count track, as the pipeline runs it on each battle frame. An analysis file's
/// count_l/count_r were smoothed over the whole battle afterwards, with the later readings known,
/// so replaying them would show the evaluation counts it never had during the battle.
pub fn live_counts(readings: &[HudReading], rule: Option<&str>) -> Vec<HudReading> {
    let has_counts = crate::counts::layout_for(rule).is_some();
    let (mut l, mut r) = (crate::counts::CountTrack::default(), crate::counts::CountTrack::default());
    readings
        .iter()
        .map(|x| {
            let mut x = x.clone();
            let (fl, fr) = (l.update_at(x.t, x.count_l_raw), r.update_at(x.t, x.count_r_raw));
            let shown = has_counts || l.readings + r.readings > 0;
            x.count_l = shown.then_some(fl);
            x.count_r = shown.then_some(fr);
            x
        })
        .collect()
}

/// The icons' ready state in the readings of an analysis made before the lamps reader
/// (2026-11-14). Those readings hold, in `sp_ready_*`, the old glow reader's probability at each
/// moment, which pulses with the glow: it is under 0.5 in nearly half of the readings of a ready
/// special. The state the pipeline writes there now (1 while the icon glows) is in such an
/// analysis' events: ready from "sp_ready" to "sp_used" or "sp_lost", at the events' own times
/// (the glow's start and end). It is written into the readings, so the tracker reads one thing
/// from every analysis; it is also what the model was fitted on. Readings that hold the state
/// already (nothing between 0 and 1) are left alone.
fn ready_state(readings: &mut [HudReading], events: &[BattleEvent]) {
    let probabilities = readings.iter().any(|r| r.sp_ready_l.iter().chain(&r.sp_ready_r).any(|p| *p > 0.0 && *p < 1.0));
    if !probabilities {
        return;
    }
    let mut ready = [false; 8];
    let mut ev = events.iter().filter(|e| matches!(e.kind.as_str(), "sp_ready" | "sp_used" | "sp_lost")).peekable();
    for r in readings.iter_mut() {
        while let Some(e) = ev.next_if(|e| e.t <= r.t) {
            if let Some(k) = crate::battle::sp_slot(&e.detail) {
                ready[k] = e.kind == "sp_ready";
            }
        }
        for i in 0..4 {
            r.sp_ready_l[i] = if ready[i] { 1.0 } else { 0.0 };
            r.sp_ready_r[i] = if ready[4 + i] { 1.0 } else { 0.0 };
        }
    }
}

/// A finished battle's readings as the live page had them, for replaying its evaluation (the
/// review of a recording, the training, `s3 evaluate show`): the counts of each moment
/// (`live_counts`, for a battle of `rule`) and, in an analysis from before the lamps reader, the
/// icons' ready state (`ready_state`). Fed to a `Tracker` one by one they give what the live page
/// showed at each of them.
pub fn replay_readings(b: &Battle, rule: Option<&str>) -> Vec<HudReading> {
    let mut readings = live_counts(&b.readings, rule);
    ready_state(&mut readings, &b.events);
    readings
}

// ------------------------------------------------------------------------------ training

/// Fitting the model from analysed battles with their readings (native only).
#[cfg(not(target_arch = "wasm32"))]
pub mod train {
    use std::path::Path;

    use anyhow::{bail, Result};
    use rayon::prelude::*;
    use serde_json::{json, Value};

    use super::*;
    use crate::battle::BattleFile;
    use crate::detectors::Outcome;
    use crate::logit;

    /// One moment of one battle.
    #[derive(Clone, Debug)]
    pub struct Sample {
        pub session: usize,
        pub battle: usize,
        pub rule: String,
        pub snap: Snapshot,
        pub y: f64,
    }

    /// Rules with a model of their own.
    pub const RULES: [&str; 5] = ["area", "yagura", "hoko", "asari", "nawabari"];
    /// A rule needs this many battles for a model of its own (otherwise "any" is used).
    pub const MIN_BATTLES: usize = 100;

    /// Replay a battle's readings through the tracker: one snapshot every `every` seconds of
    /// battle time. Battles without a result, a start, a rule or readings give none.
    pub fn battle_samples(b: &crate::battle::Battle, session: usize, every: f64) -> Vec<Sample> {
        // counts not read (a raw count in under a tenth of the readings): Turf War, whatever rule
        // was read (the intro reader before 2026-11-12 read no Turf War and took the Splatfest
        // battles of 2025-10-26 for ガチホコ, their counts a flat 100); a ranked rule's model learns
        // only from battles whose counts were read
        let raw = b.readings.iter().filter(|r| r.count_l_raw.is_some() || r.count_r_raw.is_some()).count();
        let no_counts = raw < 3.max(b.readings.len() / 10);
        let rule = if no_counts { Some("nawabari".to_string()) } else { b.rule.clone() };
        let (Some(res), Some(t0), Some(t1), Some(rule)) = (b.result, b.t_start, b.t_end, rule) else { return Vec::new() };
        if b.readings.len() < 20 || (t1 - t0 < 60.0 && b.knockout != Some(true)) {
            return Vec::new();
        }
        let y = if res == Outcome::Win { 1.0 } else { 0.0 };
        let mut tr = Tracker::default();
        let mut out = Vec::new();
        let mut next = 0.0;
        for r in &replay_readings(b, Some(&rule)) {
            let s = tr.reading(b.index, Some(t0), Some(&rule), r);
            if r.t < t0 || r.t > t1 {
                continue;
            }
            // (sampled by the model's clock, as the samples the weights were fitted on were)
            if s.model_clock() >= next {
                next = s.model_clock() + every;
                out.push(Sample { session, battle: b.index, rule: rule.clone(), snap: s, y });
            }
        }
        out
    }

    /// Every battle of every analysis in `dir` (files from `s3 analyze --readings`).
    pub fn load_samples(dir: &Path, every: f64, progress: &mut dyn FnMut(&str)) -> Result<(Vec<Sample>, usize)> {
        let mut files: Vec<_> = std::fs::read_dir(dir)?.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().map_or(false, |x| x == "json")).collect();
        files.sort();
        let per: Vec<(Vec<Sample>, usize)> = files
            .par_iter()
            .enumerate()
            .map(|(i, f)| match BattleFile::load(f) {
                Ok(bf) => {
                    let mut n = 0;
                    let mut v = Vec::new();
                    for b in &bf.battles {
                        let s = battle_samples(b, i, every);
                        n += !s.is_empty() as usize;
                        v.extend(s);
                    }
                    (v, n)
                }
                Err(_) => (Vec::new(), 0),
            })
            .collect();
        let battles = per.iter().map(|p| p.1).sum();
        let samples: Vec<Sample> = per.into_iter().flat_map(|p| p.0).collect();
        progress(&format!("{} sessions, {battles} battles, {} moments", files.len(), samples.len()));
        Ok((samples, battles))
    }

    /// Which inputs a variant of the model uses (the others are held at 0).
    fn mask(variant: &str) -> [bool; NF] {
        let mut m = [true; NF];
        if variant == "count_only" {
            for i in 0..NF {
                m[i] = matches!(base_of(i), 0 | 1 | 2 | 7 | 9);
            }
        }
        m
    }

    /// The inputs as the fit sees them: each TIMED pair (input, input x elapsed share) becomes
    /// (input x (1 - share), input x share), whose weights are the input's weight at the start and
    /// at the end of the battle. Keeping both at 0 or above keeps the input's sign all battle: a
    /// bigger lead, more players alive, more splats or specials ready never cost points (left
    /// free, correlated inputs took opposite signs: a small late count lead, or specials ready in
    /// ガチホコ, gave minus points).
    pub(super) fn to_ends(f: &mut [f64; NF]) {
        for (j, &i) in TIMED.iter().enumerate() {
            f[i] -= f[NB + j];
        }
    }

    /// The model's weights from the weights at the ends (the inverse of `to_ends`).
    pub(super) fn from_ends(mut w: Vec<f64>) -> Vec<f64> {
        for (j, &i) in TIMED.iter().enumerate() {
            w[NB + j] -= w[i];
        }
        w
    }

    fn design(samples: &[&Sample], p: &Params, m: &[bool; NF]) -> Vec<f64> {
        let mut x = Vec::with_capacity(samples.len() * NF);
        for s in samples {
            let mut f = features(&s.snap, p);
            to_ends(&mut f);
            for i in 0..NF {
                x.push(if m[i] { f[i] } else { 0.0 });
            }
        }
        x
    }

    /// The model's weights (for `features`) from a design made by `design`.
    fn fit_masked(x: &[f64], y: &[f64], lam: f64, m: &[bool; NF]) -> Vec<f64> {
        // inputs held at 0 make the Hessian singular without the penalty: keep a tiny one
        let fixed: Vec<bool> = m.iter().map(|on| !on).collect();
        from_ends(logit::fit_nonneg(x, NF, y, None, lam.max(1e-6), &[true; NF], &fixed))
    }

    /// Battle-grouped cross-validation: folds by session, so battles of one sitting never train
    /// the model that is measured on them. Returns the held-out probability of every sample.
    fn cross_val(samples: &[&Sample], p: &Params, lam: f64, m: &[bool; NF]) -> Vec<f64> {
        let folds: Vec<Vec<usize>> = (0..5).map(|f| (0..samples.len()).filter(|&i| samples[i].session % 5 == f).collect()).collect();
        let preds: Vec<Vec<(usize, f64)>> = folds
            .par_iter()
            .map(|test| {
                let is_test: std::collections::HashSet<usize> = test.iter().copied().collect();
                let train: Vec<&Sample> = (0..samples.len()).filter(|i| !is_test.contains(i)).map(|i| samples[i]).collect();
                if train.is_empty() || test.is_empty() {
                    return Vec::new();
                }
                let x = design(&train, p, m);
                let y: Vec<f64> = train.iter().map(|s| s.y).collect();
                let w = fit_masked(&x, &y, lam, m);
                test.iter().map(|&i| (i, logit::sigmoid(logit::linear(&w, &features(&samples[i].snap, p), false)))).collect()
            })
            .collect();
        let mut p = vec![0.5; samples.len()];
        for v in preds {
            for (i, q) in v {
                p[i] = q;
            }
        }
        p
    }

    fn measures(p: &[f64], y: &[f64]) -> Value {
        let acc = p.iter().zip(y).filter(|(p, y)| (**p > 0.5) == (**y > 0.5)).count() as f64 / p.len().max(1) as f64;
        json!({"n": p.len(), "log_loss": logit::log_loss(p, y), "brier": logit::brier(p, y), "accuracy": acc, "auc": logit::auc(p, y)})
    }

    /// Held-out quality by stage of the battle, and the calibration (predicted vs observed).
    fn report(samples: &[&Sample], p: &[f64]) -> Value {
        let y: Vec<f64> = samples.iter().map(|s| s.y).collect();
        let bucket = |s: &Sample| -> &'static str {
            if s.snap.overtime {
                return "overtime";
            }
            match s.snap.model_clock() {
                e if e < 60.0 => "0-1",
                e if e < 120.0 => "1-2",
                e if e < 180.0 => "2-3",
                e if e < 240.0 => "3-4",
                _ => "4-5",
            }
        };
        let mut by = serde_json::Map::new();
        for b in ["0-1", "1-2", "2-3", "3-4", "4-5", "overtime"] {
            let ix: Vec<usize> = (0..samples.len()).filter(|&i| bucket(samples[i]) == b).collect();
            if ix.is_empty() {
                continue;
            }
            let (pp, yy): (Vec<f64>, Vec<f64>) = ix.iter().map(|&i| (p[i], y[i])).unzip();
            by.insert(b.to_string(), measures(&pp, &yy));
        }
        let mut cal = Vec::new();
        for d in 0..10 {
            let (lo, hi) = (d as f64 / 10.0, (d + 1) as f64 / 10.0);
            let ix: Vec<usize> = (0..p.len()).filter(|&i| p[i] >= lo && (p[i] < hi || d == 9)).collect();
            if ix.is_empty() {
                continue;
            }
            let n = ix.len() as f64;
            cal.push(json!({"bin": [lo, hi], "n": ix.len(), "predicted": ix.iter().map(|&i| p[i]).sum::<f64>() / n, "observed": ix.iter().map(|&i| y[i]).sum::<f64>() / n}));
        }
        json!({"all": measures(p, &y), "by_minute": by, "calibration": cal})
    }

    #[derive(Clone, Debug)]
    pub struct Options {
        pub every: f64,
        /// candidates for c, k and the penalty (chosen by held-out log loss over all rules)
        pub cs: Vec<f64>,
        pub gammas: Vec<f64>,
        pub ks: Vec<f64>,
        pub lams: Vec<f64>,
    }

    impl Default for Options {
        fn default() -> Self {
            // (on 1,900 battles the best of a narrower grid sat on its edge: gamma 1, c 30, k 240)
            Options { every: 2.0, cs: vec![15.0, 30.0, 60.0], gammas: vec![0.5, 0.75, 1.0, 1.25, 1.5], ks: vec![120.0, 240.0, 480.0], lams: vec![30.0, 100.0, 300.0] }
        }
    }

    /// Fit the model on every battle in `dir`; returns the model and the report.
    pub fn train(dir: &Path, opt: &Options, progress: &mut dyn FnMut(&str)) -> Result<(EvalModel, Value)> {
        let (samples, n_battles) = load_samples(dir, opt.every, progress)?;
        if n_battles < 50 {
            bail!("only {n_battles} battles with readings in {}: analyse more sessions (tools/archives.py evaldata)", dir.display());
        }
        let full = mask("full");
        // hyper-parameters: one choice for all rules (held-out log loss of the ranked rules together)
        let ranked: Vec<&Sample> = samples.iter().filter(|s| s.rule != "nawabari").collect();
        let y_ranked: Vec<f64> = ranked.iter().map(|s| s.y).collect();
        let mut best = (f64::INFINITY, Params { c: opt.cs[0], k: opt.ks[0], gamma: opt.gammas[0] }, opt.lams[0]);
        for &gamma in &opt.gammas {
        for &c in &opt.cs {
            for &k in &opt.ks {
                for &lam in &opt.lams {
                    // per rule, as the model is used
                    let mut p = vec![0.5; ranked.len()];
                    for rule in RULES.iter().filter(|r| **r != "nawabari") {
                        let ix: Vec<usize> = (0..ranked.len()).filter(|&i| ranked[i].rule == *rule).collect();
                        let sub: Vec<&Sample> = ix.iter().map(|&i| ranked[i]).collect();
                        let q = cross_val(&sub, &Params { c, k, gamma }, lam, &full);
                        for (j, &i) in ix.iter().enumerate() {
                            p[i] = q[j];
                        }
                    }
                    let ll = logit::log_loss(&p, &y_ranked);
                    progress(&format!("gamma {gamma:>4} c {c:>4} k {k:>4} penalty {lam:>5}: held-out log loss {ll:.4}"));
                    if ll < best.0 {
                        best = (ll, Params { c, k, gamma }, lam);
                    }
                }
            }
        }
        }
        let (_, par, lam) = best;
        let (c, k, gamma) = (par.c, par.k, par.gamma);
        progress(&format!("chosen: gamma {gamma}, c {c}, k {k}, penalty {lam}"));
        let mut rules = BTreeMap::new();
        let mut rep = serde_json::Map::new();
        let mut groups: Vec<(String, Vec<&Sample>)> = RULES.iter().map(|r| (r.to_string(), samples.iter().filter(|s| s.rule == *r).collect())).collect();
        groups.push(("any".to_string(), ranked.clone()));
        for (rule, sub) in groups {
            let battles: std::collections::HashSet<(usize, usize)> = sub.iter().map(|s| (s.session, s.battle)).collect();
            // fewer battles say too little (Turf War: 33 battles gave even odds): the pooled model then
            if battles.len() < MIN_BATTLES {
                progress(&format!("{rule}: only {} battles, no model", battles.len()));
                continue;
            }
            let y: Vec<f64> = sub.iter().map(|s| s.y).collect();
            let x = design(&sub, &par, &full);
            let w = fit_masked(&x, &y, lam, &full);
            let p = cross_val(&sub, &par, lam, &full);
            let p0 = cross_val(&sub, &par, lam, &mask("count_only"));
            let r = report(&sub, &p);
            let r0 = if rule == "nawabari" { Value::Null } else { report(&sub, &p0)["all"].clone() };
            progress(&format!(
                "{rule}: {} battles, held-out log loss {:.3} (counts and time only {:.3}, even 0.693), accuracy {:.1} %",
                battles.len(),
                r["all"]["log_loss"].as_f64().unwrap_or(0.0),
                r0["log_loss"].as_f64().unwrap_or(f64::NAN),
                100.0 * r["all"]["accuracy"].as_f64().unwrap_or(0.0)
            ));
            // each input's weight at the start and at the end of the battle (both >= 0)
            let ends: serde_json::Map<String, Value> = BASE
                .iter()
                .enumerate()
                .map(|(i, s)| match TIMED.iter().position(|&t| t == i) {
                    Some(j) => (s.to_string(), json!([w[i], w[i] + w[NB + j]])),
                    None => (s.to_string(), json!([w[i], w[i]])),
                })
                .collect();
            rep.insert(rule.clone(), json!({"battles": battles.len(), "samples": sub.len(), "held_out": r, "counts_only": r0, "start_end": ends, "weights": BASE.iter().map(|s| s.to_string()).chain(TIMED.iter().map(|&i| format!("{}*elapsed", BASE[i]))).zip(w.iter()).map(|(k, v)| (k, json!(v))).collect::<serde_json::Map<_, _>>()}));
            rules.insert(rule, RuleModel { w, battles: battles.len(), samples: sub.len() });
        }
        let model = EvalModel {
            version: 1,
            scale: SCALE,
            c,
            k,
            gamma,
            features: BASE.iter().map(|s| s.to_string()).chain(TIMED.iter().map(|&i| format!("{}*elapsed", BASE[i]))).collect(),
            rules,
            trained: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
        };
        let report = json!({"battles": n_battles, "moments": samples.len(), "every_s": opt.every, "c": c, "k": k, "gamma": gamma, "penalty": lam, "rules": rep});
        Ok((model, report))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(t: f64, alive_l: [bool; 4], alive_r: [bool; 4]) -> HudReading {
        serde_json::from_value(serde_json::json!({
            "t": t, "timer": (LENGTH - t).max(0.0) as u32, "count_l": 100, "count_r": 100,
            "alive_l": alive_l, "alive_r": alive_r,
            "special": 0.0, "special_ready": false, "special_white": 0.0,
        }))
        .unwrap()
    }

    #[test]
    fn splats_count_like_the_merged_dead_runs() {
        // slot 0: dead 1.0 s (too short), alive 1.0 s, dead 2.0 s -> one death (merged run 4 s);
        // slot 1: dead 3 s, alive 3 s, dead 2 s -> two deaths
        let mut tr = Tracker::default();
        let mut last = Snapshot::default();
        for i in 0..200 {
            let t = i as f64 * 0.1;
            let d0 = (1.0..2.0).contains(&t) || (3.0..5.0).contains(&t);
            let d1 = (1.0..4.0).contains(&t) || (7.0..9.0).contains(&t);
            last = tr.reading(1, Some(0.0), None, &reading(t, [!d0, !d1, true, true], [true; 4]));
        }
        let runs0 = crate::battle::merge_runs(&[(1.0, 2.0), (3.0, 5.0)], 1.5, 1.5);
        let runs1 = crate::battle::merge_runs(&[(1.0, 4.0), (7.0, 9.0)], 1.5, 1.5);
        assert_eq!((runs0.len(), runs1.len()), (1, 2));
        assert_eq!(last.deaths, [3, 0]);
        // a new battle starts from nothing
        let s = tr.reading(2, Some(100.0), None, &reading(100.0, [true; 4], [true; 4]));
        assert_eq!(s.deaths, [0, 0]);
        // an icon that goes down counts once it has been down for DEAD_MIN, whatever reader made
        // the alive flags (nothing is read from the icon pass's "splat" events)
        let down = [true, true, false, true];
        assert_eq!(tr.reading(2, Some(100.0), None, &reading(110.0, down, [true; 4])).deaths, [0, 0]);
        assert_eq!(tr.reading(2, Some(100.0), None, &reading(111.0, down, [true; 4])).deaths, [0, 0]);
        assert_eq!(tr.reading(2, Some(100.0), None, &reading(111.6, down, [true; 4])).deaths, [1, 0]);
        assert_eq!(tr.reading(2, Some(100.0), None, &reading(118.0, down, [true; 4])).deaths, [1, 0]);
    }

    // whose special is ready is what the reading says of each icon, among the players alive; the
    // next reading alone decides the next snapshot
    #[test]
    fn the_specials_ready_are_the_readings_own() {
        let mut tr = Tracker::default();
        let mut r = reading(10.0, [true, true, false, true], [true; 4]);
        // (slot 2 is down: a glow read on it does not count)
        r.sp_ready_l = [1.0, 0.0, 1.0, 1.0];
        r.sp_ready_r = [0.0, 1.0, 0.0, 0.0];
        assert_eq!(tr.reading(1, Some(0.0), None, &r).sp_ready, [2, 1]);
        assert_eq!(tr.reading(1, Some(0.0), None, &reading(10.1, [true; 4], [true; 4])).sp_ready, [0, 0]);
    }

    // an analysis from before the lamps reader holds the glow's probability in its readings and
    // the icons' state in its events: replayed, its readings hold the state, and the tracker makes
    // of them what it made of the events (what the model was fitted on)
    #[test]
    fn an_older_analysis_gets_the_ready_state_from_its_events() {
        let ev = |t: f64, kind: &str, detail: &str| BattleEvent { t, kind: kind.into(), detail: detail.into() };
        let mut b = Battle { index: 1, t_start: Some(0.0), ..Default::default() };
        let mut rng = crate::mlp::Rng::new(7);
        for i in 0..240 {
            let t = i as f64 * 0.5;
            // everyone down now and then; the glow's probability pulses and is 0 on an icon that is down
            let alive: Vec<bool> = (0..8).map(|k| !((t + 13.0 * k as f64) % 41.0 < 7.5)).collect();
            let mut r = reading(t, [alive[0], alive[1], alive[2], alive[3]], [alive[4], alive[5], alive[6], alive[7]]);
            for k in 0..8 {
                let p = if alive[k] { rng.uniform() as f32 } else { 0.0 };
                if k < 4 { r.sp_ready_l[k] = p } else { r.sp_ready_r[k - 4] = p }
            }
            b.readings.push(r);
        }
        // specials ready, fired and lost, at times between the readings and on them
        for k in 0..8usize {
            let tag = format!("{}{}", if k < 4 { "l" } else { "r" }, k % 4);
            let mut t = 2.0 + 1.7 * k as f64;
            while t < 118.0 {
                b.events.push(ev(t, "sp_ready", &tag));
                t += 3.0 + (k as f64 * 0.75) % 4.0;
                b.events.push(if (t as usize + k) % 3 == 0 { ev(t, "sp_lost", &tag) } else { ev(t, "sp_used", &format!("{tag} held 4s")) });
                t += 6.5;
            }
        }
        b.events.sort_by(|a, c| a.t.total_cmp(&c.t));
        let replayed = replay_readings(&b, Some("area"));
        assert!(replayed.iter().all(|r| r.sp_ready_l.iter().chain(&r.sp_ready_r).all(|p| *p == 0.0 || *p == 1.0)));
        // the tracker as it was: the events applied at their times, a ready special counted while its player is alive
        let mut sp = [false; 8];
        let mut evs = b.events.iter().peekable();
        let mut tr = Tracker::default();
        let mut seen = [0usize; 5];
        for (r, x) in b.readings.iter().zip(&replayed) {
            while let Some(e) = evs.next_if(|e| e.t <= r.t) {
                sp[crate::battle::sp_slot(&e.detail).unwrap()] = e.kind == "sp_ready";
            }
            let was = [(0..4).filter(|&i| sp[i] && r.alive_l[i]).count() as u8, (0..4).filter(|&i| sp[4 + i] && r.alive_r[i]).count() as u8];
            let s = tr.reading(1, Some(0.0), Some("area"), x);
            assert_eq!(s.sp_ready, was, "t={}", r.t);
            seen[was[0] as usize] += 1;
        }
        assert!(seen[0] > 20 && seen[1] > 20 && seen[2] > 5, "{seen:?}");
        // an analysis of the lamps reader holds the state already: its readings are left as they are
        let mut now = b.clone();
        for r in now.readings.iter_mut() {
            r.sp_ready_l = [0.0, 1.0, 0.0, 0.0];
            r.sp_ready_r = [0.0; 4];
        }
        assert!(replay_readings(&now, Some("area")).iter().all(|r| r.sp_ready_l == [0.0, 1.0, 0.0, 0.0] && r.sp_ready_r == [0.0; 4]));
    }

    #[test]
    fn a_big_count_drop_counts_once_it_holds() {
        let mut tr = Tracker::default();
        let at = |t: f64, l: i32| {
            let mut r = reading(t, [true; 4], [true; 4]);
            r.count_l = Some(l);
            r
        };
        assert_eq!(tr.reading(1, Some(0.0), None, &at(1.0, 54)).count, Some([54, 100]));
        // "4" for a second: not taken
        for k in 0..10 {
            assert_eq!(tr.reading(1, Some(0.0), None, &at(1.1 + k as f64 * 0.1, 4)).count, Some([54, 100]));
        }
        assert_eq!(tr.reading(1, Some(0.0), None, &at(2.2, 54)).count, Some([54, 100]));
        // a real goal 54 -> 30 shows once it has held 1.5 s; small steps show at once
        assert_eq!(tr.reading(1, Some(0.0), None, &at(3.0, 30)).count, Some([54, 100]));
        assert_eq!(tr.reading(1, Some(0.0), None, &at(4.6, 30)).count, Some([30, 100]));
        assert_eq!(tr.reading(1, Some(0.0), None, &at(4.8, 27)).count, Some([27, 100]));
        // the reader's filter shows "4" for 3 s while "41" is still read in between (a digit lost in
        // a filled box): not taken; once only "4" is read for 1.5 s, it is
        let mut tr = Tracker::default();
        let raw = |t: f64, shown: i32, read: i32| {
            let mut r = at(t, shown);
            r.count_l_raw = Some(read);
            r
        };
        assert_eq!(tr.reading(1, Some(0.0), None, &raw(1.0, 41, 41)).count, Some([41, 100]));
        for k in 0..30 {
            let t = 1.1 + k as f64 * 0.1;
            let read = if k % 6 == 5 { 41 } else { 4 };
            assert_eq!(tr.reading(1, Some(0.0), None, &raw(t, 4, read)).count, Some([41, 100]), "{t}");
        }
        for k in 0..14 {
            assert_eq!(tr.reading(1, Some(0.0), None, &raw(4.1 + k as f64 * 0.1, 4, 4)).count, Some([41, 100]));
        }
        assert_eq!(tr.reading(1, Some(0.0), None, &raw(5.7, 4, 4)).count, Some([4, 100]));
    }

    #[test]
    fn a_move_that_needs_a_count_to_rise_is_no_swing() {
        // the count shown as 4 (a misread) and then 41 again: the win chance comes back, but the
        // game cannot have moved that way
        let mut tr = Tracker::default();
        let mut e = |t: f64, win: f64, c: [i32; 2]| {
            let mut x = at(t, win, [4, 4]);
            x.state.count = Some(c);
            tr.track_swing(&x);
        };
        for k in 0..3 {
            e(k as f64, 0.07, [80, 4]);
        }
        for k in 3..30 {
            e(k as f64, 0.38, [80, 41]);
        }
        tr.finish_swing();
        assert!(tr.swings.is_empty());
    }

    const P: Params = Params { c: 15.0, k: 60.0, gamma: 0.5 };

    #[test]
    fn features_flip_sign_with_the_sides() {
        let s = Snapshot { t: 10.0, elapsed: 130.0, clock: None, left: 170.0, overtime: false, count: Some([40, 70]), penalty: [0, 12], alive: [3, 1], deaths: [4, 7], sp_ready: [2, 0], control: 6 };
        let m = Snapshot { count: Some([70, 40]), penalty: [12, 0], alive: [1, 3], deaths: [7, 4], sp_ready: [0, 2], control: -6, ..s.clone() };
        let (a, b) = (features(&s, &P), features(&m, &P));
        for i in 0..NF {
            assert!((a[i] + b[i]).abs() < 1e-12, "{i}: {} {}", a[i], b[i]);
        }
        // nothing happened yet: all inputs 0
        let z = Snapshot { elapsed: 0.0, left: 300.0, count: Some([100, 100]), alive: [4, 4], ..Default::default() };
        assert!(features(&z, &P).iter().all(|v| *v == 0.0));
    }

    fn at(t: f64, win: f64, alive: [u8; 2]) -> Evaluation {
        let value = SCALE * (win / (1.0 - win)).ln();
        Evaluation { t, value, win, factors: [0.0, value, 0.0, 0.0], state: Snapshot { t, elapsed: t, alive, ..Default::default() } }
    }

    #[test]
    fn a_swing_won_back_in_between_is_no_turning_point() {
        // 94 % -> 70 % within 6 s, back to 92 % at 12 s, and another dip on the moment the first
        // move is judged (15 s after its peak)
        let path = [
            (0.0, 0.94, [4, 2]), (2.0, 0.94, [4, 2]), (4.0, 0.80, [4, 4]), (6.0, 0.70, [3, 4]), (8.0, 0.70, [3, 4]),
            (10.0, 0.80, [4, 3]), (12.0, 0.92, [4, 3]), (14.0, 0.92, [4, 3]), (16.0, 0.92, [4, 3]), (18.0, 0.80, [3, 4]),
            (20.0, 0.74, [3, 4]), (22.0, 0.74, [3, 4]), (24.0, 0.74, [3, 4]),
        ];
        let mut tr = Tracker::default();
        for (t, w, a) in path {
            tr.track_swing(&at(t, w, a));
        }
        tr.finish_swing();
        assert!(tr.swings.is_empty(), "{:?}", tr.swings.iter().map(|s| (s.at, s.win_from, s.win_to)).collect::<Vec<_>>());
        // a lead that lasts is one
        let mut tr = Tracker::default();
        for k in 0..20 {
            let t = k as f64 * 2.0;
            let (w, a) = if t < 4.0 { (0.40, [4, 4]) } else { (0.75, [4, 1]) };
            tr.track_swing(&at(t, w, a));
        }
        tr.finish_swing();
        assert_eq!(tr.swings.len(), 1);
        assert_eq!((tr.swings[0].win_from.round(), tr.swings[0].win_to.round()), (40.0, 75.0));
    }

    #[test]
    fn live_counts_use_no_later_reading() {
        let raws = [Some(100), Some(99), Some(97), None, Some(40), Some(95), Some(94), Some(60), Some(60), Some(60), Some(59)];
        let rs: Vec<HudReading> = raws
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let mut r = reading(i as f64 * 0.5, [true; 4], [true; 4]);
                r.count_l_raw = *v;
                r.count_r_raw = Some(100);
                r
            })
            .collect();
        let all = live_counts(&rs, Some("area"));
        for i in 1..rs.len() {
            let part = live_counts(&rs[..i], Some("area"));
            assert!(part.iter().zip(&all).all(|(a, b)| a.count_l == b.count_l && a.count_r == b.count_r), "{i}");
        }
        // one misread far below does not move the count
        assert!(all[4].count_l.unwrap() >= 94, "{:?}", all.iter().map(|r| r.count_l).collect::<Vec<_>>());
        // nothing read: no counts without a rule that has them, 100 with one (as the pipeline)
        let none: Vec<HudReading> = rs
            .iter()
            .cloned()
            .map(|mut r| {
                r.count_l_raw = None;
                r.count_r_raw = None;
                r
            })
            .collect();
        assert!(live_counts(&none, None).iter().all(|r| r.count_l.is_none() && r.count_r.is_none()));
        assert!(live_counts(&none, Some("hoko")).iter().all(|r| r.count_l == Some(100) && r.count_r == Some(100)));
    }

    #[test]
    fn weights_at_the_ends_give_the_same_value() {
        let s = Snapshot { t: 1.0, elapsed: 200.0, clock: None, left: 100.0, overtime: false, count: Some([30, 55]), penalty: [5, 0], alive: [4, 2], deaths: [6, 9], sp_ready: [1, 3], control: 3 };
        let f = features(&s, &P);
        let mut e = f;
        train::to_ends(&mut e);
        let ends: Vec<f64> = (0..NF).map(|i| 0.05 * (i as f64 + 1.0)).collect();
        let w = train::from_ends(ends.clone());
        let a: f64 = ends.iter().zip(&e).map(|(w, x)| w * x).sum();
        let b: f64 = w.iter().zip(&f).map(|(w, x)| w * x).sum();
        assert!((a - b).abs() < 1e-12, "{a} {b}");
        // the weight at the end of the battle is the start weight plus the elapsed one
        assert!((w[0] + w[NB] - ends[NB]).abs() < 1e-12);
    }

    #[test]
    fn factors_add_up_to_the_value() {
        let w: Vec<f64> = (0..NF).map(|i| 0.1 * (i as f64 + 1.0) * if i % 2 == 0 { 1.0 } else { -0.5 }).collect();
        let mut rules = BTreeMap::new();
        rules.insert("any".to_string(), RuleModel { w, battles: 100, samples: 1000 });
        let m = EvalModel { version: 1, scale: SCALE, c: 15.0, k: 60.0, gamma: 0.5, features: vec![String::new(); NF], rules, trained: String::new() };
        let s = Snapshot { t: 1.0, elapsed: 200.0, clock: None, left: 100.0, overtime: false, count: Some([30, 55]), penalty: [5, 0], alive: [4, 2], deaths: [6, 9], sp_ready: [1, 3], control: 3 };
        let e = m.evaluate(Some("tricolor"), &s).unwrap();
        assert!((e.factors.iter().sum::<f64>() - e.value).abs() < 1e-9);
        assert!((e.win - crate::logit::sigmoid(e.value / SCALE)).abs() < 1e-12);
    }

    // a Turf War battle starts at GO now (its start was taken two minutes early, as if its clock
    // ran from 5:00): the model gets the inputs it was fitted on, to the last bit, and the elapsed
    // time that is shown and kept is the time since GO
    #[test]
    fn a_three_minute_battle_runs_on_the_models_clock_from_two_minutes() {
        // GO at 1000 with 3:00 on the clock; two of the own team down from 1060
        let turf = |t: f64| {
            let mut r = reading(t, [true, t < 1060.0, t < 1060.0, true], [true; 4]);
            r.timer = Some((1180.0 - t).max(0.0) as u32);
            r.count_l = None;
            r.count_r = None;
            r
        };
        let (mut was, mut is) = (Tracker::default(), Tracker::default());
        for i in 0..=360 {
            let t = 1000.0 + i as f64 * 0.5;
            // (the start as it was taken: 5:00 minus the clock at the first frame; and GO)
            let old = was.reading(1, Some(880.0), Some("nawabari"), &turf(t));
            let new = is.reading(1, Some(1000.0), Some("nawabari"), &turf(t));
            assert_eq!((old.elapsed, old.clock), (t - 880.0, None));
            assert_eq!((new.elapsed, new.clock), (t - 1000.0, Some(old.elapsed)));
            assert_eq!(new.left.to_bits(), old.left.to_bits());
            assert_eq!(features(&new, &P).map(f64::to_bits), features(&old, &P).map(f64::to_bits), "t={t}");
            assert_eq!((new.deaths, new.alive), (old.deaths, old.alive));
        }
        // a 5:00 battle has one clock: nothing is added to what is kept of it
        let mut tr = Tracker::default();
        for i in 0..=100 {
            let t = 39.0 + i as f64 * 0.1;
            let mut r = reading(t, [true; 4], [true; 4]);
            r.timer = Some((339.0 - t).max(0.0) as u32);
            let s = tr.reading(3, Some(39.0), Some("asari"), &r);
            assert_eq!((s.elapsed, s.clock), (t - 39.0, None));
            assert!(!serde_json::to_string(&s).unwrap().contains("clock"));
        }
        // a battle joined in the middle (4:12 on the clock at its first frame, so 48 s in)
        let mut tr = Tracker::default();
        let mut r = reading(500.25, [true; 4], [true; 4]);
        r.timer = Some(252);
        let s = tr.reading(4, Some(500.25 - 48.0), Some("area"), &r);
        assert_eq!((s.elapsed, s.clock, s.left), (48.0, None, 252.0));
    }
}
