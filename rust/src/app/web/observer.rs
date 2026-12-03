//! The pipeline's observer that keeps the pages' state (`WebObserver`): every reading, event and
//! finished battle of the session as the dashboard, the stream page and the review show them.

use super::*;

/// Pipeline observer that mirrors everything into the shared state.
pub struct WebObserver {
    pub state: Shared,
    pub(super) maps: StageMaps,
    last_dead: bool,
    /// the banner readings of the current death, counted as they come (for the live cause), and
    /// what each banner text of the battle names (matched once per text)
    votes: crate::deaths::CauseVotes,
    causes: crate::deaths::CauseMemo,
    last_reading: Option<HudReading>,
    /// team colours (BGR) read in this battle
    colors: Vec<[[u8; 3]; 2]>,
    /// the in-battle evaluation (data/models/eval/live.json) and the battle's tracker
    pub(super) eval_model: Option<EvalModel>,
    tracker: Tracker,
    /// who decided a battle, from its scoreboard (data/models/eval/players.json)
    players: Option<PlayersModel>,
    /// the last finished battle's evaluation and review (shown again after a false start)
    last_eval: Option<EvalLive>,
    last_review: Option<BattleReview>,
    /// the battle and stage the live records and the drawing on show belong to (`s.battle` is
    /// written by the battle's events too, so it cannot tell when a battle or its stage is new)
    shown: Option<(usize, Option<String>)>,
}

impl WebObserver {
    pub fn new(state: Shared) -> Self {
        WebObserver {
            state,
            maps: StageMaps::load(),
            last_dead: false,
            votes: Default::default(),
            causes: Default::default(),
            last_reading: None,
            colors: Vec::new(),
            eval_model: EvalModel::load(),
            tracker: Tracker::default(),
            players: PlayersModel::load(),
            last_eval: None,
            last_review: None,
            shown: None,
        }
    }

    /// Session death summary with the current battle's live records.
    /// The summary and the advice under the splat log: the battle on show's own deaths (the live
    /// records during the battle, the final ones after it), never the whole session's.
    fn refresh_summary(&self, s: &mut State, current: Option<&Battle>) {
        let b = Battle { deaths: s.deaths.clone(), my_deaths: current.map_or(0, |b| b.my_deaths), t_start: current.and_then(|b| b.t_start).or(s.t_start), ..Default::default() };
        let (sum, advice) = battle_summary(&b);
        s.death_advice = advice;
        s.death_summary = sum;
    }
}

impl Observer for WebObserver {
    fn on_reading(&mut self, b: &Battle, r: &HudReading) {
        let Ok(mut s) = self.state.lock() else { return };
        s.t = r.t;
        let view = BattleView::from(b);
        // (a stage read later, or not at all, is no new battle: comparing the stage with the drawing
        // shown reset the battle's records at every reading while the stage was unknown)
        let new_battle = self.shown.as_ref().map(|k| k.0) != Some(view.index);
        let stage_changed = self.shown.as_ref().map(|k| &k.1) != Some(&view.stage);
        if new_battle || stage_changed {
            s.stage_map = view.stage.as_deref().and_then(|k| self.maps.get(k).cloned());
            s.position_model = view.stage.as_deref().and_then(read_meta).map(|m| PositionModelInfo { battles: m.battles, images: m.n_frames, accuracy: m.accuracy });
            self.shown = Some((view.index, view.stage.clone()));
        }
        if new_battle {
            s.timeline.clear();
            s.events.clear();
            s.trail.clear();
            s.position = None;
            s.own_spawn = b.own_spawn;
            s.deaths.clear();
            // (the last battle's advice goes with it: nothing is said during a battle)
            s.advice.clear();
            s.why = None;
            s.kills.clear();
            s.my_slot = None;
            s.players = None;
            self.votes = Default::default();
            self.causes.clear();
            self.colors.clear();
            s.team_colors = None;
            s.sp_ready = [false; 8];
            s.sp_uses.clear();
            s.eval = None;
            s.review = None;
            s.gear = None;
        }
        s.ot_grace = overtime_grace(b.rule.as_deref());
        if let (Some(a), Some(c)) = (r.team_l, r.team_r) {
            // as the pipeline: while the icons show the teams' colours (early, none glowing)
            let early = b.t_start.map_or(false, |s| r.t - s <= crate::pipeline::TEAM_COLOUR_WINDOW);
            let glowing = r.sp_ready_l.iter().chain(r.sp_ready_r.iter()).any(|p| *p >= 0.5);
            if (early || self.colors.len() < 30) && !glowing && self.colors.len() < 300 {
                self.colors.push([a, c]);
            }
            if self.colors.len() % 5 == 1 {
                let med = |side: usize, ch: usize| {
                    let mut v: Vec<u8> = self.colors.iter().map(|x| x[side][ch]).collect();
                    v.sort_unstable();
                    v[v.len() / 2]
                };
                s.team_colors = Some([hex([med(0, 2), med(0, 1), med(0, 0)]), hex([med(1, 2), med(1, 1), med(1, 0)])]);
            }
        }
        s.t_start = b.t_start;
        // the death banner names the cause while the player is splatted
        if let Some(txt) = &r.death_text {
            // (counted as they come: voting on the whole list again with every reading matched each
            // text of a death some fifty times over)
            self.votes.add(&mut self.causes, txt);
            let (cause, raw) = self.votes.result();
            if let Some(d) = s.deaths.last_mut() {
                if d.t_respawn.is_none() {
                    d.cause_text = if cause.is_none() { raw } else { None };
                    d.cause = cause;
                }
            }
            self.refresh_summary(&mut s, Some(b));
        }
        // the gauge after a respawn (special lost by the death)
        if let Some(d) = s.deaths.last_mut() {
            if let (Some(rt), None, Some(p)) = (d.t_respawn, d.special_after, r.special_pct) {
                if r.t >= rt + 1.0 && r.t <= rt + 5.0 {
                    d.special_after = Some(p);
                }
            }
        }
        s.battle = Some(view);
        s.alive = !self.last_dead;
        // whose special is ready now: the icons' states at this reading (not the events, which tell
        // a special fired two seconds after its glow ended)
        for i in 0..4 {
            s.sp_ready[i] = r.sp_ready_l[i] >= 0.5;
            s.sp_ready[4 + i] = r.sp_ready_r[i] >= 0.5;
        }
        s.timeline.push_back(flow_point(r));
        while s.timeline.len() > MAX_TIMELINE {
            s.timeline.pop_front();
        }
        // the player's own icon: the one that went down with the player (the battle's votes so far)
        if b.my_slot.is_some() {
            s.my_slot = b.my_slot;
        }
        // every player so far: the icons' splats and specials, the player's kills, and the
        // opponents who splatted the player (the death screens name them)
        let players = PlayersView::from(b, Some(r)).map(|mut v| {
            if !b.finalized {
                for p in v.players.iter_mut().filter(|p| p.team == 1) {
                    p.splatted_me = s.deaths.iter().filter(|d| d.killer == Some(p.slot - 4)).count() as u32;
                }
            }
            v
        });
        s.players = players;
        s.hud = Some(r.clone());
        if !self.last_dead {
            self.last_reading = Some(r.clone());
        }
        if let Some(m) = &self.eval_model {
            if let Some(e) = self.tracker.evaluate(m, b.index, b.t_start, b.rule.as_deref(), r).cloned() {
                s.eval = Some(EvalLive { index: b.index, now: e, curve: self.tracker.history.clone(), swings: self.tracker.swings.clone(), done: false, result: None });
            }
        }
        s.seq += 1;
    }

    fn on_event(&mut self, b: &Battle, ev: &BattleEvent) {
        // (the evaluation takes nothing from the events: `evaluate::Tracker`)
        match ev.kind.as_str() {
            "death" => self.last_dead = true,
            "respawn" | "start" | "intro" => self.last_dead = false,
            _ => {}
        }
        let Ok(mut s) = self.state.lock() else { return };
        if ev.kind == "death" {
            // a live death record: place = the latest fix (if at most 4 s old), situation = the last
            // reading while alive
            let mut d = DeathRecord { t: ev.t, ..Default::default() };
            if let Some(p) = s.position.filter(|p| ev.t - p.t <= crate::deaths::PLACE_WINDOW && ev.t >= p.t - 0.3) {
                d.x = Some(p.x);
                d.y = Some(p.y);
                d.pos_age = Some((ev.t - p.t).max(0.0) as f32);
            }
            if let Some(r) = self.last_reading.as_ref().filter(|r| ev.t - r.t <= 3.0) {
                d.timer = r.timer;
                d.alive_ours = Some(r.alive_count_l() as u8);
                d.alive_theirs = Some(r.alive_count_r() as u8);
                d.count_ours = r.count_l;
                d.count_theirs = r.count_r;
                d.special_before = r.special_pct;
                d.special_full = r.special_ready;
            }
            let prev = s.deaths.last().and_then(|x| x.t_respawn).or(b.t_start);
            d.life = prev.map(|p| (ev.t - p).max(0.0));
            let mut tmp = b.clone();
            tmp.deaths = vec![d];
            crate::deaths::attach_positions(&mut tmp);
            let mut d = tmp.deaths.pop().unwrap_or_default();
            if d.x.is_none() {
                if let Some(p) = s.position.filter(|p| ev.t - p.t <= crate::deaths::PLACE_WINDOW) {
                    d.x = Some(p.x);
                    d.y = Some(p.y);
                }
            }
            s.deaths.push(d);
            self.votes = Default::default();
            self.refresh_summary(&mut s, Some(b));
            // the track shows the current life only (after a respawn the player starts on the spawn)
            s.trail.clear();
        }
        // (whose special is ready now is the last reading's: `on_reading`)
        if ev.kind == "sp_used" {
            if let Some(k) = sp_slot(&ev.detail) {
                s.sp_uses.push((ev.t, k));
            }
        }
        if ev.kind == "kill" {
            let (x, y) = match s.position.filter(|p| ev.t - p.t <= 3.0 && ev.t >= p.t - 0.3) {
                Some(p) => (p.x as f64, p.y as f64),
                None => (f64::NAN, f64::NAN),
            };
            s.kills.push([ev.t, x, y]);
        }
        if ev.kind == "respawn" {
            if let Some(d) = s.deaths.last_mut() {
                if d.t_respawn.is_none() {
                    d.t_respawn = Some(ev.t);
                }
            }
        }
        s.battle = Some(BattleView::from(b));
        s.events.push_back(ev.clone());
        while s.events.len() > MAX_EVENTS {
            s.events.pop_front();
        }
        s.seq += 1;
    }

    fn on_discard(&mut self, b: &Battle) {
        // the screen that looked like a battle start was not one: show the last real battle again
        let Ok(mut s) = self.state.lock() else { return };
        s.battle = s.history.last().cloned();
        if s.eval.as_ref().map_or(false, |e| e.index == b.index) {
            s.eval = self.last_eval.clone();
            s.review = self.last_review.clone();
        }
        // (the players of the last real battle; the battle files of a session have the same numbers)
        if s.players.as_ref().map_or(false, |p| p.index == b.index) {
            let last = s.battle.as_ref().map(|v| v.index);
            s.players = details().lock().ok().and_then(|d| d.iter().find(|x| Some(x.view.index) == last).and_then(|x| x.players.clone()));
        }
        // (and its advice)
        if s.advice.is_empty() {
            let last = s.battle.as_ref().map(|v| v.index);
            if let Some((w, a)) = details().lock().ok().and_then(|d| d.iter().find(|x| Some(x.view.index) == last).map(|x| (x.why.clone(), x.advice.clone()))) {
                s.why = w;
                s.advice = a;
            }
        }
        // the next battle gets the same number: start its evaluation and its records from nothing
        self.tracker = Tracker::default();
        self.shown = None;
        s.seq += 1;
    }

    fn on_battle(&mut self, b: &Battle) {
        self.last_dead = false;
        let Ok(mut s) = self.state.lock() else { return };
        s.history.push(BattleView::from(b));
        s.battle = Some(BattleView::from(b));
        // the final records (cause vote over the whole death, positions of the whole battle), why
        // each death happened and the battle's advice
        s.deaths = b.deaths.clone();
        s.why = crate::advice::battle(b);
        s.advice = s.why.as_ref().map(|w| w.items()).unwrap_or_default();
        if let Some(g) = &b.gear {
            s.gear = Some(GearView::from(b.index, g));
        }
        if !b.count_timeline.is_empty() {
            if let Some(t0) = b.t_start {
                let ct = &b.count_timeline;
                let mut j = 0usize;
                for e in s.timeline.iter_mut() {
                    while j + 1 < ct.len() && t0 + ct[j + 1].0 as f64 <= e[0] {
                        j += 1;
                    }
                    if t0 + ct[j].0 as f64 <= e[0] + 0.5 {
                        e[1] = ct[j].1 as f64;
                        e[2] = ct[j].2 as f64;
                    }
                }
            }
        }
        // (the player's icon as decided at the end, from every splat and special of the battle)
        if b.my_slot.is_some() {
            s.my_slot = b.my_slot;
        }
        s.players = PlayersView::from(b, None);
        self.refresh_summary(&mut s, None);
        // the evaluation stays on show with the result; the scoreboard says who decided the battle
        let result = b.result.map(|r| if r == Outcome::Win { "win".to_string() } else { "lose".to_string() });
        // the win chance's range during the battle (comebacks, leads lost), before the result point
        if s.eval.as_ref().map_or(false, |e| e.index == b.index) && !self.tracker.history.is_empty() {
            let lo = self.tracker.history.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
            let hi = self.tracker.history.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max);
            if let Some(h) = s.history.last_mut().filter(|h| h.index == b.index) {
                h.win_range = Some([lo, hi]);
            }
            if let Some(v) = s.battle.as_mut().filter(|v| v.index == b.index) {
                v.win_range = Some([lo, hi]);
            }
        }
        if let Some(e) = s.eval.as_mut().filter(|e| e.index == b.index) {
            self.tracker.finish(b.result.map(|r| r == Outcome::Win));
            e.done = true;
            e.result = result;
            e.swings = self.tracker.swings.clone();
            e.curve = self.tracker.history.clone();
        }
        s.review = self.players.as_ref().and_then(|m| crate::review::review(b, m));
        let mut det = BattleDetail::from(b, &self.maps);
        if self.tracker.history.first().is_some() && s.eval.as_ref().map_or(false, |e| e.index == b.index) {
            det.eval = self.tracker.history.clone();
            det.swings = self.tracker.swings.clone();
            det.eval_now = s.eval.as_ref().map(|e| e.now.clone());
        }
        det.review = s.review.clone();
        self.last_eval = s.eval.clone();
        self.last_review = s.review.clone();
        // the live record knows the kill positions and the player's slot when the battle file does not
        if det.kills.iter().all(|k| k[1].is_nan()) && !s.kills.is_empty() {
            det.kills = s.kills.clone();
        }
        if det.my_slot.is_none() {
            det.my_slot = s.my_slot;
        }
        if let Ok(mut d) = details().lock() {
            d.retain(|x| x.view.index != b.index);
            d.push(det);
        }
        s.seq += 1;
    }

    fn on_scoreboard(&mut self, b: &Battle) {
        // the scoreboard came after the battle was closed: the player's row, and who decided it
        let Ok(mut s) = self.state.lock() else { return };
        let mut view = BattleView::from(b);
        if let Some(h) = s.history.iter_mut().rev().find(|h| h.index == b.index) {
            view.win_range = h.win_range;
            *h = view.clone();
        }
        if s.battle.as_ref().map_or(false, |v| v.index == b.index) {
            s.battle = Some(view);
            // the result's rows beside the numbers seen during the battle
            s.players = PlayersView::from(b, None);
        }
        let review = self.players.as_ref().and_then(|m| crate::review::review(b, m));
        if s.eval.as_ref().map_or(true, |e| e.index == b.index) {
            s.review = review.clone();
        }
        if self.last_eval.as_ref().map_or(false, |e| e.index == b.index) {
            self.last_review = review.clone();
        }
        if let Ok(mut d) = details().lock() {
            if let Some(x) = d.iter_mut().find(|x| x.view.index == b.index) {
                x.view = BattleView::from(b);
                x.review = review;
                x.players = PlayersView::from(b, None);
            }
        }
        s.seq += 1;
    }

    fn on_post_battle(&mut self, b: &Battle) {
        // the lobby's panels after the battle: its awards and the challenge
        let Ok(mut s) = self.state.lock() else { return };
        let mut view = BattleView::from(b);
        if let Some(h) = s.history.iter_mut().rev().find(|h| h.index == b.index) {
            view.win_range = h.win_range;
            *h = view.clone();
        }
        if s.battle.as_ref().map_or(false, |v| v.index == b.index) {
            s.battle = Some(view);
        }
        if let Ok(mut d) = details().lock() {
            if let Some(x) = d.iter_mut().find(|x| x.view.index == b.index) {
                x.view = BattleView::from(b);
            }
        }
        s.seq += 1;
    }

    fn on_gear(&mut self, b: &Battle) {
        let Some(g) = &b.gear else { return };
        let view = GearView::from(b.index, g);
        let Ok(mut s) = self.state.lock() else { return };
        // the battle on show (a finished one stays on show until the next starts)
        if s.battle.as_ref().map_or(true, |v| v.index == b.index) {
            // the live death records get the splatter's gear of their death screen
            for d in s.deaths.iter_mut() {
                if let Some(x) = g.splatters.iter().filter(|x| (x.t - d.t).abs() <= 3.0).min_by(|a, c| (a.t - d.t).abs().total_cmp(&(c.t - d.t).abs())) {
                    d.killer_gear = Some(x.gear.clone());
                    d.killer = x.enemy;
                }
            }
            s.gear = Some(view.clone());
            // (a closed battle: the weapons of the gear panel after it, and the deaths' analysis with
            // the splatters it named; one under way gets them with its next reading)
            if b.finalized {
                s.players = PlayersView::from(b, None);
                s.deaths = b.deaths.clone();
                s.why = crate::advice::battle(b);
                s.advice = s.why.as_ref().map(|w| w.items()).unwrap_or_default();
            }
        }
        if let Ok(mut d) = details().lock() {
            if let Some(x) = d.iter_mut().find(|x| x.view.index == b.index) {
                x.gear = Some(view);
                if b.finalized {
                    x.deaths = b.deaths.clone();
                    x.players = PlayersView::from(b, None);
                    x.why = crate::advice::battle(b);
                    x.advice = x.why.as_ref().map(|w| w.items()).unwrap_or_default();
                    x.lives = crate::lives::of(b);
                }
            }
        }
        s.seq += 1;
    }

    fn on_restore(&mut self, battles: &[Battle]) {
        // the session so far, as if every battle had just been seen to its end: the history, the
        // death summary, each battle's review data (with its evaluation, made again from the
        // readings), and the last battle on show
        let Ok(mut s) = self.state.lock() else { return };
        let mut restored: Vec<BattleDetail> = Vec::new();
        s.history.clear();
        for b in battles {
            let r = crate::session_review::battle(b, &self.maps, self.eval_model.as_ref(), self.players.as_ref());
            s.history.push(r.detail.view.clone());
            restored.push(r.detail);
        }
        if let (Some(b), Some(d)) = (battles.last(), restored.last()) {
            self.shown = Some((d.view.index, d.view.stage.clone()));
            s.battle = Some(d.view.clone());
            // (the deaths as kept, in the names the state counts by; analysed now when the battle
            // was kept from before the analysis existed)
            s.deaths = if b.finalized && !b.readings.is_empty() && b.deaths.iter().any(|d| d.why.is_none()) {
                let mut c = b.clone();
                crate::why::analyse(&mut c);
                c.deaths
            } else {
                b.deaths.clone()
            };
            s.why = d.why.clone();
            s.advice = d.advice.clone();
            s.kills = d.kills.clone();
            s.my_slot = b.my_slot;
            s.own_spawn = b.own_spawn;
            s.t_start = b.t_start;
            s.t = b.t_end.unwrap_or(s.t);
            s.team_colors = d.team_colors.clone();
            s.stage_map = d.stage_map.clone();
            s.gear = d.gear.clone();
            s.players = d.players.clone();
            s.review = d.review.clone();
            s.eval = d.eval_now.clone().map(|now| EvalLive { index: b.index, now, curve: d.eval.clone(), swings: d.swings.clone(), done: true, result: d.view.result.clone() });
            // the flow as it was shown before the page was loaded again
            s.timeline = timeline_of(b);
            s.events = b.events.iter().rev().take(MAX_EVENTS).rev().cloned().collect();
            s.sp_uses = d.sp_uses.clone();
            self.last_eval = s.eval.clone();
            self.last_review = s.review.clone();
        }
        self.refresh_summary(&mut s, None);
        if let Ok(mut d) = details().lock() {
            *d = restored;
        }
        s.seq += 1;
    }

    fn on_position(&mut self, b: &Battle, p: &PosSample) {
        let Ok(mut s) = self.state.lock() else { return };
        s.position = Some(*p);
        s.trail.push_back([p.x, p.y]);
        while s.trail.len() > 80 {
            s.trail.pop_front();
        }
        s.own_spawn = b.own_spawn;
        s.seq += 1;
    }
}
