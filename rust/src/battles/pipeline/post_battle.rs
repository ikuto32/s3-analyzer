//! The lobby's panels after a battle, read into that battle: the awards of the player's result
//! panel and the challenge panel's wins and losses (`detectors::post_battle`).
//!
//! Both panels come after the result screen, often after the battle was closed (the lobby closes
//! it), so they go to the battle whose result was shown last, for two minutes after it. Each award
//! bar is voted over the frames it shows in; the challenge is the last reading that held for two
//! frames in a row (the panel opens with the state before the battle, then the battle's mark pops
//! in).

use super::*;
use crate::detectors::ChallengeMarks;

/// How long after a battle's result its lobby panels are taken for it.
const POST_WINDOW: f64 = 120.0;

/// Seconds between readings of the award bars (the panel shows for about a second and a half).
const AWARD_INTERVAL: f64 = 0.2;

#[derive(Clone, Debug, Default)]
pub(super) struct PostBattle {
    /// the battle the readings are for (`Battle::index`)
    target: Option<usize>,
    /// how many bars the panel showed (it shows the same awards every frame)
    bars: usize,
    /// every bar's readings: (award key, reading score)
    awards: [Vec<(String, f32)>; 3],
    last_award_t: f64,
    /// the challenge panel's readings in time order
    challenge: Vec<(f64, ChallengeMarks)>,
    /// the money and rank panel's readings in time order
    cash: Vec<(f64, u32)>,
    level: Vec<(f64, u32)>,
    last_cash_t: f64,
    /// the lobbies the own-result panel's header was read as
    lobby: Vec<String>,
    /// the lobby given to the battle from them
    lobby_set: Option<String>,
}

impl PostBattle {
    /// The bars' awards: per bar the award read most often, from two readings, or one very sure
    /// one (a panel caught in a single frame). (Every reading is a sure one: `detectors::AWARD_SURE`.)
    fn awards(&self) -> Vec<String> {
        let mut out = Vec::new();
        for bar in &self.awards {
            let mut votes: Vec<(&str, usize, f32)> = Vec::new();
            for (k, s) in bar {
                match votes.iter_mut().find(|v| v.0 == k) {
                    Some(v) => {
                        v.1 += 1;
                        v.2 = v.2.max(*s);
                    }
                    None => votes.push((k, 1, *s)),
                }
            }
            votes.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.total_cmp(&a.2)));
            if let Some((k, n, s)) = votes.first() {
                if (*n >= 2 || *s >= 0.95) && !out.iter().any(|o: &String| o == k) {
                    out.push(k.to_string());
                }
            }
        }
        out
    }

    /// The lobby the panel's header names: read the same in two frames, and in most of them.
    fn lobby(&self) -> Option<String> {
        let mut n: Vec<(&str, usize)> = Vec::new();
        for l in &self.lobby {
            match n.iter_mut().find(|x| x.0 == l) {
                Some(x) => x.1 += 1,
                None => n.push((l, 1)),
            }
        }
        n.sort_by(|a, b| b.1.cmp(&a.1));
        n.first().filter(|x| x.1 >= 2 && 2 * x.1 > self.lobby.len()).map(|x| x.0.to_string())
    }

    /// A number that rolls from its value before the battle to the one after it: the first reading
    /// (the panel shows the old value for a moment only, then rolls) and the last value two
    /// readings in a row agree on.
    fn before_after(v: &[(f64, u32)]) -> Option<[u32; 2]> {
        let after = v.windows(2).rev().find(|w| w[0].1 == w[1].1 && w[1].0 - w[0].0 < 1.0).map(|w| w[1].1)?;
        Some([v.first()?.1, after])
    }

    /// The challenge after the battle: the last reading that two frames in a row agree on.
    fn challenge(&self) -> Option<ChallengeMarks> {
        self.challenge.windows(2).rev().find(|w| w[0].1 == w[1].1 && w[1].0 - w[0].0 < 0.6).map(|w| w[1].1)
    }
}

impl<'a> Pipeline<'a> {
    /// The session's X powers settled rule by rule (`battle::settle_x_power`) once a battle that
    /// ends a challenge was read: the battles it changed are told to the observer.
    pub(super) fn settle_x(&mut self) {
        let changed = crate::battle::settle_x_power(&mut self.battles);
        if !changed.is_empty() {
            self.battles_rev += 1;
        }
        for i in changed {
            let b: &Battle = &self.battles[i];
            self.observer.on_post_battle(b);
        }
    }

    /// The battle the lobby's panels now on screen belong to: the open battle once its result was
    /// shown, or the closed one whose result was shown within `POST_WINDOW`.
    fn post_target(&self, t: f64) -> Option<usize> {
        if let Some(b) = self.current.as_ref().filter(|b| !b.finalized) {
            return b.result_shown().then_some(b.index);
        }
        let b = self.battles.last()?;
        let shown = b.t_result.or(b.t_end)?;
        (t - shown < POST_WINDOW).then_some(b.index)
    }

    /// The lobby of the battle `target` is `lobby` (its own-result panel says so).
    fn settle_panel_lobby(&mut self, target: usize, lobby: &str) {
        let rule_read = !self.rule_inherited;
        let open = self.current.as_mut().filter(|b| !b.finalized && b.index == target);
        let (b, closed) = match open {
            Some(b) => (b, false),
            None => match self.battles.iter_mut().rev().find(|b| b.index == target) {
                Some(b) => (b, true),
                None => return,
            },
        };
        if b.lobby.as_deref() == Some(lobby) {
            return;
        }
        // (a closed battle's rule came from its own screens: its intro was read, or its scoreboard)
        let rule_read = if closed { b.stage.is_some() || rule_read } else { rule_read };
        let other = b.settle_lobby(Some(lobby), rule_read);
        if other {
            self.lobby = LobbyState::default();
        }
        if closed {
            self.battles_rev += 1;
            let b_ref: &Battle = self.battles.iter().rev().find(|b| b.index == target).expect("the battle");
            self.observer.on_post_battle(b_ref);
        }
    }

    pub(super) fn read_post_battle(&mut self, t: f64, frame: &Frame) {
        let Some(target) = self.post_target(t) else { return };
        if self.post.target != Some(target) {
            self.post = PostBattle { target: Some(target), ..Default::default() };
        }
        let mut changed = false;
        if t - self.post.last_award_t >= AWARD_INTERVAL - 1e-3 && self.det.own_result_panel(frame) {
            self.post.last_award_t = t;
            if let Some(l) = self.det.read_panel_lobby(frame) {
                self.post.lobby.push(l);
                changed = true;
            }
            if let Some(bars) = self.det.award_layout(frame) {
                // (a count seen once is the panel sliding in: the votes of the most bars seen count)
                if bars.len() > self.post.bars {
                    self.post.bars = bars.len();
                    self.post.awards = Default::default();
                }
                if bars.len() == self.post.bars {
                    for (i, r) in self.det.read_awards(frame, &bars).into_iter().enumerate() {
                        if let Some(r) = r {
                            self.post.awards[i].push(r);
                        }
                    }
                    changed = true;
                }
            }
        }
        // (the panel that ends a challenge is the X Match one: Anarchy (Series) ends with a panel
        // of its own, not read)
        let other_lobby = {
            let b = self.current.as_ref().filter(|b| !b.finalized && b.index == target).or_else(|| self.battles.iter().rev().find(|b| b.index == target));
            b.and_then(|b| b.lobby_guess()).is_some_and(|l| l != "xmatch")
        };
        if t - self.post.last_cash_t >= AWARD_INTERVAL - 1e-3 {
            if let Some(r) = self.det.read_cash_level(frame) {
                self.post.last_cash_t = t;
                if let Some(c) = r.cash {
                    self.post.cash.push((t, c));
                }
                if let Some(l) = r.level {
                    self.post.level.push((t, l));
                }
                changed = true;
            }
        }
        if let Some(c) = self.det.read_challenge(frame).filter(|c| !(c.done && other_lobby)) {
            if crate::text::trace_enabled() {
                eprintln!("challenge t={t:.2} battle {target} {c:?}");
            }
            self.post.challenge.push((t, c));
            changed = true;
        }
        if !changed {
            return;
        }
        let (awards, challenge) = (self.post.awards(), self.post.challenge());
        // (money only grows after a battle, a rank only goes up)
        let cash = PostBattle::before_after(&self.post.cash).filter(|c| c[1] >= c[0]);
        let level = PostBattle::before_after(&self.post.level).filter(|c| c[1] >= c[0] && c[1] - c[0] <= 1);
        // the lobby the panel names is the battle's (an Anarchy battle played after X battles
        // had the X lobby's until its own screens said otherwise)
        if let Some(l) = self.post.lobby().filter(|l| self.post.lobby_set.as_ref() != Some(l)) {
            self.post.lobby_set = Some(l.clone());
            self.settle_panel_lobby(target, &l);
        }
        if let Some(b) = self.current.as_mut().filter(|b| !b.finalized && b.index == target) {
            b.awards = awards;
            if challenge.is_some() {
                b.challenge = challenge;
            }
            b.cash = cash.or(b.cash);
            b.level = level.or(b.level);
            return;
        }
        let Some(b) = self.battles.iter_mut().rev().find(|b| b.index == target) else { return };
        let was = (b.awards.clone(), b.challenge, b.cash, b.level);
        b.awards = awards;
        if challenge.is_some() {
            b.challenge = challenge;
        }
        b.cash = cash.or(b.cash);
        b.level = level.or(b.level);
        if (b.awards.clone(), b.challenge, b.cash, b.level) != was {
            self.battles_rev += 1;
            let ends = b.challenge.is_some_and(|c| c.done) != was.1.is_some_and(|c| c.done);
            let b_ref: &Battle = b;
            self.observer.on_post_battle(b_ref);
            if ends {
                self.settle_x();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks(wins: u8, losses: u8) -> ChallengeMarks {
        ChallengeMarks { wins, losses, loss_slots: 3, done: false }
    }

    #[test]
    fn the_challenge_is_the_last_steady_reading() {
        let mut p = PostBattle::default();
        // the state before the battle, the mark popping in (one odd frame), the state after it
        for (i, m) in [marks(0, 0), marks(0, 0), marks(0, 0), marks(1, 1), marks(0, 1), marks(0, 1), marks(0, 1)].into_iter().enumerate() {
            p.challenge.push((i as f64 * 0.1, m));
        }
        assert_eq!(p.challenge(), Some(marks(0, 1)));
        // a single reading is no steady one
        let mut q = PostBattle::default();
        q.challenge.push((0.0, marks(2, 0)));
        assert_eq!(q.challenge(), None);
    }

    #[test]
    fn money_rolls_from_before_to_after() {
        let v = [(0.0, 1285069), (0.2, 1285394), (0.4, 1287000), (0.6, 1288969), (0.8, 1288969), (1.0, 1288969)];
        assert_eq!(PostBattle::before_after(&v), Some([1285069, 1288969]));
        assert_eq!(PostBattle::before_after(&[(0.0, 5)]), None);
    }

    #[test]
    fn awards_need_two_readings_or_one_sure_one() {
        let mut p = PostBattle::default();
        p.awards[0] = vec![("overall_splatter_1".into(), 0.7), ("overall_splatter_1".into(), 0.72), ("overall_splatter_2".into(), 0.6)];
        p.awards[1] = vec![("turf_inker_1".into(), 0.85)];
        p.awards[2] = vec![("popular_target_1".into(), 0.97)];
        assert_eq!(p.awards(), vec!["overall_splatter_1".to_string(), "popular_target_1".to_string()]);
    }
}
