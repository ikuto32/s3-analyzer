//! Which half of a symmetric stage the player is on. Most stages are point-symmetric (or mirror-
//! symmetric) and both halves look the same, so a model can put a frame from the far half onto its
//! twin on the near half: ユノハナ (2026-11-28 survey walk) put 26 of 48 test stops at the point
//! turned through the stage centre. A fix is then either right or its twin (position turned through
//! the centre, heading turned by 180 degrees), and the side is a state of its own:
//!
//! - at the battle start and after a respawn the player is on the own side;
//! - the player moves continuously, so the side can only change where the two candidates are close
//!   in position and heading. Crossing the centre and turning back at it give the same positions; the
//!   camera tells them apart, as a crossing turns the folded heading by 180 degrees from one frame to
//!   the next while a real turn is gradual;
//! - a super jump can land anywhere: the side is open again.
//!
//! `smooth` picks the side of every fix of a stretch at once (the cheapest path through the two
//! candidates); `SideTrack` does the same frame by frame, for live use.

use super::types::{Fix, PX_PER_LINE};

/// How a stage maps onto itself.
#[derive(Clone, Copy, Debug)]
pub enum Symmetry {
    /// turned by 180 degrees about a point (drawing pixels)
    Point([f64; 2]),
    /// mirrored about the line through `a` with unit direction `u`
    Mirror { a: [f64; 2], u: [f64; 2] },
}

impl Symmetry {
    /// From the stage's two spawns: point symmetry about their midpoint, or a mirror about the line
    /// between them (the stages data/position/mapscreen_overrides.json marks as mirrored).
    pub fn of(stage: &str, rule: Option<&str>) -> Option<Symmetry> {
        let maps = crate::stagemap::StageMaps::load();
        let sp = maps.get(stage)?.spawns_for(rule).to_vec();
        if sp.len() < 2 {
            return None;
        }
        let over: Option<serde_json::Value> = crate::config::read_data_json("position/mapscreen_overrides.json");
        let mirror = over.as_ref().and_then(|o| o.get(stage)).and_then(|s| s.get("mirror")).and_then(|m| m.as_bool()).unwrap_or(false);
        let m = [(sp[0][0] + sp[1][0]) / 2.0, (sp[0][1] + sp[1][1]) / 2.0];
        if mirror {
            let d = [sp[1][0] - sp[0][0], sp[1][1] - sp[0][1]];
            let n = (d[0] * d[0] + d[1] * d[1]).sqrt();
            return Some(Symmetry::Mirror { a: m, u: [d[0] / n, d[1] / n] });
        }
        Some(Symmetry::Point(m))
    }

    /// The twin of a position and heading (degrees, drawing: 0 = +x, clockwise with y down).
    pub fn twin(&self, x: f64, y: f64, heading: f64) -> (f64, f64, f64) {
        match *self {
            Symmetry::Point(m) => (2.0 * m[0] - x, 2.0 * m[1] - y, heading + 180.0),
            Symmetry::Mirror { a, u } => {
                // reflect the point and the direction about the line through a along u
                let (px, py) = (x - a[0], y - a[1]);
                let t = px * u[0] + py * u[1];
                let (rx, ry) = (2.0 * t * u[0] - px, 2.0 * t * u[1] - py);
                let h = heading.to_radians();
                let (dx, dy) = (h.cos(), h.sin());
                let td = dx * u[0] + dy * u[1];
                let (ex, ey) = (2.0 * td * u[0] - dx, 2.0 * td * u[1] - dy);
                (a[0] + rx, a[1] + ry, ey.atan2(ex).to_degrees())
            }
        }
    }
}

/// What a side change costs.
#[derive(Clone, Copy, Debug)]
pub struct SideCosts {
    /// one unit of cost per this many lines of position step
    pub lines: f64,
    /// one unit of cost per this many degrees of heading step
    pub degrees: f64,
    /// steps longer than this (seconds) count less: the player had time to move and turn
    pub gap: f64,
    /// cost of a sample on the side its shadow disagrees with, at full disagreement (shadow.rs);
    /// 0: the shadow is not used
    pub shadow: f64,
}

impl Default for SideCosts {
    fn default() -> Self {
        SideCosts { lines: 1.0, degrees: 45.0, gap: 0.4, shadow: 0.0 }
    }
}

fn wrap180(a: f64) -> f64 {
    (a + 180.0).rem_euclid(360.0) - 180.0
}

/// A localised sample: time, position (drawing px) and heading (degrees).
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub t: f64,
    pub x: f64,
    pub y: f64,
    pub heading: f64,
    /// the shadow's agreement with the side as localised (> 0) or the twin (< 0), in [-1, 1]
    /// (shadow.rs `ShadowModel::score`; 0 when unknown)
    pub shadow: f64,
}

impl Sample {
    pub fn of(t: f64, f: &Fix) -> Sample {
        Sample { t, x: f.x, y: f.y, heading: f.heading, shadow: 0.0 }
    }
}

/// What being on each side costs a sample by its shadow.
fn unary(s: &Sample, c: &SideCosts) -> [f64; 2] {
    [c.shadow * (-s.shadow).max(0.0), c.shadow * s.shadow.max(0.0)]
}

fn candidates(s: &Sample, sym: &Symmetry) -> [(f64, f64, f64); 2] {
    [(s.x, s.y, s.heading), sym.twin(s.x, s.y, s.heading)]
}

fn step_cost(a: (f64, f64, f64), b: (f64, f64, f64), dt: f64, c: &SideCosts) -> f64 {
    let d = ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt() / PX_PER_LINE;
    let h = wrap180(a.2 - b.2).abs();
    let w = 1.0 / (dt / c.gap).max(1.0);
    w * (d / c.lines + h / c.degrees)
}

/// The side of every sample (0 = as localised, 1 = its twin): the cheapest path through the two
/// candidates of each sample. `start`: the side of the first sample when known (own spawn).
pub fn smooth(samples: &[Sample], sym: &Symmetry, start: Option<u8>, c: &SideCosts) -> Vec<u8> {
    if samples.is_empty() {
        return Vec::new();
    }
    let mut tr = SideTrack::new(*sym, *c);
    tr.restart(samples[0].t, start);
    let mut back: Vec<[u8; 2]> = Vec::with_capacity(samples.len());
    for s in samples {
        back.push(tr.push_back(s));
    }
    let mut side = tr.best();
    let mut out = vec![0u8; samples.len()];
    for i in (0..samples.len()).rev() {
        out[i] = side;
        side = back[i][side as usize];
    }
    out
}

/// The side frame by frame: the cost of being on either side after the fixes so far.
pub struct SideTrack {
    sym: Symmetry,
    c: SideCosts,
    cost: [f64; 2],
    prev: Option<(f64, [(f64, f64, f64); 2])>,
}

const OPEN: f64 = 0.0;
const SHUT: f64 = 1e6;

impl SideTrack {
    pub fn new(sym: Symmetry, c: SideCosts) -> SideTrack {
        SideTrack { sym, c, cost: [OPEN, OPEN], prev: None }
    }

    /// From now on: on side `side` (0 = as localised: the own side after the battle start or a
    /// respawn), or open (`None`: after a super jump).
    pub fn restart(&mut self, _t: f64, side: Option<u8>) {
        self.cost = match side {
            Some(0) => [OPEN, SHUT],
            Some(_) => [SHUT, OPEN],
            None => [OPEN, OPEN],
        };
        self.prev = None;
    }

    /// Takes a sample; returns for each of its sides the side of the previous sample on the cheapest
    /// path to it.
    fn push_back(&mut self, s: &Sample) -> [u8; 2] {
        let cur = candidates(s, &self.sym);
        let u = unary(s, &self.c);
        let Some((pt, prev)) = self.prev else {
            self.cost = [self.cost[0] + u[0], self.cost[1] + u[1]];
            self.prev = Some((s.t, cur));
            return [0, 1];
        };
        let dt = (s.t - pt).max(0.0);
        let mut next = [0.0; 2];
        let mut back = [0u8; 2];
        for j in 0..2 {
            let (v, i) = (0..2)
                .map(|i| (self.cost[i] + step_cost(prev[i], cur[j], dt, &self.c), i as u8))
                .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
                .unwrap();
            next[j] = v + u[j];
            back[j] = i;
        }
        // keep the numbers small: only the difference matters
        let m = next[0].min(next[1]);
        self.cost = [next[0] - m, next[1] - m];
        self.prev = Some((s.t, cur));
        back
    }

    fn best(&self) -> u8 {
        if self.cost[0] <= self.cost[1] { 0 } else { 1 }
    }

    /// Takes a fix and returns it on the side that is cheapest so far (live: no look-ahead).
    /// `shadow`: the frame's shadow score (shadow.rs), 0 when unknown.
    pub fn push(&mut self, t: f64, f: &Fix, shadow: f64) -> (u8, Fix) {
        let s = Sample { shadow, ..Sample::of(t, f) };
        self.push_back(&s);
        let side = self.best();
        let mut out = f.clone();
        if side == 1 {
            let (x, y, h) = self.sym.twin(f.x, f.y, f.heading);
            out.x = x;
            out.y = y;
            out.heading = wrap180(h);
        }
        (side, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A walk from the own half through the centre into the far half and back, localised by a model
    /// that folds the far half onto the near one.
    fn folded_walk(sym: &Symmetry) -> (Vec<Sample>, Vec<u8>) {
        let mut out = Vec::new();
        let mut truth = Vec::new();
        let m = match sym { Symmetry::Point(m) => *m, _ => unreachable!() };
        let mut t = 0.0;
        // along +x at 2 lines/s, through the centre, then turn round slowly and come back
        let mut path = Vec::new();
        for k in 0..60 {
            path.push((m[0] - 10.0 * PX_PER_LINE + k as f64 * 0.4 * PX_PER_LINE, m[1] + 30.0, 0.0));
        }
        for k in 0..18 {
            let last = path.last().unwrap().clone();
            path.push((last.0, last.1, k as f64 * 10.0)); // turning on the spot
        }
        for k in 0..60 {
            path.push((m[0] + 13.6 * PX_PER_LINE - k as f64 * 0.4 * PX_PER_LINE, m[1] + 30.0, 180.0));
        }
        for (x, y, h) in path {
            let far = x > m[0];
            let (fx, fy, fh) = if far { sym.twin(x, y, h) } else { (x, y, h) };
            out.push(Sample { t, x: fx, y: fy, heading: wrap180(fh), shadow: 0.0 });
            truth.push(far as u8);
            t += 0.2;
        }
        (out, truth)
    }

    #[test]
    fn the_side_follows_a_walk_through_the_centre() {
        let sym = Symmetry::Point([1754.0, 1241.0]);
        let (s, truth) = folded_walk(&sym);
        let got = smooth(&s, &sym, Some(0), &SideCosts::default());
        let wrong = got.iter().zip(&truth).filter(|(a, b)| a != b).count();
        assert!(wrong <= 2, "{wrong} wrong of {}", truth.len());
        // live: the same, frame by frame (a frame or two late at the crossing at most)
        let mut tr = SideTrack::new(sym, SideCosts::default());
        tr.restart(0.0, Some(0));
        let live: Vec<u8> = s.iter().map(|x| tr.push(x.t, &Fix { x: x.x, y: x.y, heading: x.heading, inliers: 50, matches: 80, height: 0.0 }, 0.0).0).collect();
        let wrong = live.iter().zip(&truth).filter(|(a, b)| a != b).count();
        assert!(wrong <= 3, "live: {wrong} wrong");
    }

    #[test]
    fn the_shadow_puts_a_missed_crossing_right() {
        // the crossing falls in a gap without fixes: continuity alone keeps the own side
        let sym = Symmetry::Point([1754.0, 1241.0]);
        let (s, truth) = folded_walk(&sym);
        let s: Vec<Sample> = s.into_iter().enumerate().filter(|(i, _)| !(20..40).contains(i)).map(|(_, x)| x).collect();
        let truth: Vec<u8> = truth.into_iter().enumerate().filter(|(i, _)| !(20..40).contains(i)).map(|(_, x)| x).collect();
        // a shadow cue right at 80 % of the samples
        let shadowed: Vec<Sample> = s.iter().zip(&truth).enumerate().map(|(i, (x, &t))| {
            let agree = if i % 5 == 0 { -0.5 } else { 0.5 };
            Sample { shadow: if t == 0 { agree } else { -agree }, ..*x }
        }).collect();
        let c = SideCosts { shadow: 1.0, ..SideCosts::default() };
        let got = smooth(&shadowed, &sym, Some(0), &c);
        let wrong = got.iter().zip(&truth).filter(|(a, b)| a != b).count();
        assert!(wrong <= 3, "{wrong} wrong of {}", truth.len());
    }

    #[test]
    fn twins_are_their_own_inverse() {
        for sym in [Symmetry::Point([100.0, 50.0]), Symmetry::Mirror { a: [100.0, 50.0], u: [0.6, 0.8] }] {
            let (x, y, h) = sym.twin(130.0, 20.0, 37.0);
            let (x2, y2, h2) = sym.twin(x, y, h);
            assert!((x2 - 130.0).abs() < 1e-9 && (y2 - 20.0).abs() < 1e-9 && wrap180(h2 - 37.0).abs() < 1e-9);
        }
    }
}
