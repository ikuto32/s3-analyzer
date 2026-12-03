//! Special uses from the gauge's fill (`SpecialTracker`).

/// Special use from the gauge fill: a peak of at least 85 % followed by a drain (two decreases of
/// 1-20 points with no rise between them, 12 below the peak). A fall of more than 20 at once is a
/// death (the gauge then stays), charging only rises; after a use the tracker waits for the gauge to
/// rise again. Some specials drain fast enough that one step between two readings (2 per second)
/// reaches 17 points (100, 96, 91, 74, 0); deaths take 30 points or more. Measured on 186 battles
/// with the scoreboard (2026-11-09): 182 exact with steps up to 20, 180 with 15, none counted too
/// high. Treating every large fall while alive as a use was worse (128): a death often shows in the
/// gauge only at the respawn, and the ring is sometimes half covered for a second.
///
/// Read ten times a second, two things looked like a drain that were none (both seen in ガチホコ
/// battles of the test recordings, each counted as a special too many):
/// - Splatted with a full gauge, the part lost shows when the gauge is back after the replay and the
///   map, and the first frame of it can be on its way down: 100, four seconds without the gauge,
///   87, 70, 70... The fall across a time without readings is no step of a drain, and neither is
///   what the gauge does in the moment it comes back (`SETTLE`).
/// - One frame between two map screens read 91 over a gauge standing at 74, and the gauge then
///   flickered between 74 and 78: a step down from the false peak and, seconds later, another. A
///   gauge that rises is charging: the rise is the new peak and the steps before it are forgotten.
///
/// And one use showed only its first step: a special fired a moment before a splat. The full gauge
/// went to 96 and stood there through the replay (the picture of the gauge stops with the player),
/// and came back at 57 after the map: one step, no second one. A full gauge that falls a step,
/// stands for a second or more until it goes off the screen and is lower when it is back was fired
/// (a splat alone leaves the gauge full through the replay, or takes its part in one large fall).
/// That shape is in the 119 test battles once, in the one battle whose specials were still a use
/// short of the record.
#[derive(Clone, Debug, Default)]
pub struct SpecialTracker {
    peak: Option<(f64, u8)>,
    last: Option<u8>,
    /// when the last reading was fed
    last_t: Option<f64>,
    /// the gauge came back after a time without readings: until then its falls are no steps
    settle_until: Option<f64>,
    steps: u8,
    /// when the first of the steps counted now was taken
    step_t: Option<f64>,
    in_use: bool,
}

/// Largest fall between two readings that still counts as draining.
const DRAIN_STEP: u8 = 20;
/// Seconds without a gauge reading after which the gauge is taken to have been off the screen (more
/// than two readings missed at two a second).
const GAP: f64 = 1.2;
/// Seconds after the gauge is back in which its falls are not counted as steps of a drain (at two
/// readings a second: the first reading).
const SETTLE: f64 = 0.45;
/// Seconds a gauge one step below full stands before it goes off the screen, for that step to have
/// been a special fired a moment before a splat.
const FROZEN: f64 = 1.0;

impl SpecialTracker {
    /// Feed one reading; returns (time the peak was reached, time the use was confirmed) on a use.
    pub fn feed(&mut self, t: f64, pct: u8) -> Option<(f64, f64)> {
        let last = self.last.replace(pct);
        let last_t = self.last_t.replace(t);
        if last_t.map_or(false, |lt| t - lt > GAP) {
            // one step below full, standing until the gauge went off the screen, and lower now
            let fired = !self.in_use
                && self.steps == 1
                && self.peak.map_or(false, |(_, p)| p == 100)
                && self.step_t.zip(last_t).map_or(false, |(s, lt)| lt - s >= FROZEN)
                && last.map_or(false, |l| pct < l);
            self.settle_until = Some(t + SETTLE);
            self.steps = 0;
            if fired {
                self.in_use = true;
                return self.peak.zip(self.step_t).map(|((t0, _), s)| (t0, s));
            }
        }
        if self.in_use {
            if last.map_or(false, |l| pct > l + 4) {
                self.in_use = false;
                self.peak = Some((t, pct));
                self.steps = 0;
            }
            return None;
        }
        match self.peak {
            Some((_, p)) if pct < p => {}
            Some((_, p)) if pct == p => {
                self.steps = 0;
                return None;
            }
            _ => {
                self.peak = Some((t, pct));
                self.steps = 0;
                return None;
            }
        }
        let last = last.unwrap_or(pct);
        if pct > last {
            // charging again below the old peak
            self.peak = Some((t, pct));
            self.steps = 0;
            return None;
        }
        let d = last - pct;
        if d > DRAIN_STEP {
            // a death takes part of the gauge away at once
            self.steps = 0;
            self.peak = Some((t, pct));
            return None;
        }
        if self.settle_until.map_or(false, |s| t <= s) {
            return None;
        }
        if d >= 1 {
            if self.steps == 0 {
                self.step_t = Some(t);
            }
            self.steps += 1;
        }
        let (t0, p) = self.peak.unwrap();
        if self.steps >= 2 && p >= 85 && p.saturating_sub(pct) >= 12 {
            self.in_use = true;
            self.steps = 0;
            return Some((t0, t));
        }
        None
    }
}
