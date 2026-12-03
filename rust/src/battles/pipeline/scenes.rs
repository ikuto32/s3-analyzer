//! What each screen means for the battle: the battle HUD, the respawn map, the judge, the banner,
//! the scoreboard, the intro, the lobby.

use super::*;

impl<'a> Pipeline<'a> {
    pub(super) fn on_battle_frame(&mut self, t: f64, bf: BattleFrame) {
        if self.current.as_ref().map_or(true, |b| b.finalized) {
            // (the rest of a battle the player ended by hand: no battle of its own)
            if self.hand_closed.map_or(false, |at| t - at < HAND_CLOSED_QUIET) {
                self.hand_closed = Some(t);
                return;
            }
            self.new_battle(t);
            if let Some(b) = self.current.as_mut() {
                b.warnings.push("試合開始(イントロ)を検出できず途中から記録".into());
            }
        }
        let mut r = bf.hud;
        self.note_clock(t, r.clock);
        let Some(timer) = r.timer else { return };
        if self.current.as_ref().unwrap().t_start.is_none() {
            // (the clock starts at 5:00, in Turf War and Tricolor at 3:00; a rule not read yet is put
            // right at the battle's end: `finalize`)
            let b = self.current.as_mut().unwrap();
            b.t_start = Some(crate::battle::start_by_clock(t, timer, b.clock_length()));
            self.emit(t, "start", format!("timer {timer}s"));
        }
        self.last_battle_t = t;
        self.current.as_mut().unwrap().t_end = Some(t);
        self.dead_overlay = false;
        self.end_dead = 0;
        if let Some(dead) = bf.dead {
            if dead && self.me_dead {
                self.me_dead_n += 1;
            }
            self.set_me_dead(t, dead);
        }
        // counts: the live estimate of the non-increasing timeline (smoothed again at the end)
        let (prev, has_counts) = {
            let b = self.current.as_ref().unwrap();
            (b.readings.last().cloned(), crate::counts::layout_for(b.rule.as_deref()).is_some())
        };
        let fl = self.track_l.update_at(t, r.count_l_raw);
        let fr = self.track_r.update_at(t, r.count_r_raw);
        let seen = self.track_l.readings + self.track_r.readings > 0;
        r.count_l = if has_counts || seen { Some(fl) } else { None };
        r.count_r = if has_counts || seen { Some(fr) } else { None };
        if let Some(txt) = r.death_text.clone() {
            self.banners.push((t, txt));
        }
        let raw_pen = (r.penalty_l, r.penalty_r);
        r.penalty_l = if r.penalty_l.is_some() && r.penalty_l == self.raw_pen.0 { r.penalty_l } else { None };
        r.penalty_r = if r.penalty_r.is_some() && r.penalty_r == self.raw_pen.1 { r.penalty_r } else { None };
        self.raw_pen = raw_pen;
        // every player's state from the icon pass (`read_icons`, several readings a second)
        use crate::lamps::LampState;
        for i in 0..4 {
            r.alive_l[i] = self.tracks[i].state != LampState::Splatted;
            r.alive_r[i] = self.tracks[4 + i].state != LampState::Splatted;
            r.sp_ready_l[i] = if self.tracks[i].state == LampState::Ready { 1.0 } else { 0.0 };
            r.sp_ready_r[i] = if self.tracks[4 + i].state == LampState::Ready { 1.0 } else { 0.0 };
        }
        // the teams' colours, read while the icons show them: a ready special makes an icon glow
        // pastel (pink/yellow/white), so a team whose alive icons glow reads as cream or grey (seen
        // live on 2026-11-11: purple until 40 s after GO, then cream). Sampled in the first 40 s
        // after GO (no gauge is full that early), or until a few samples exist when the start was
        // missed, and never while an icon glows.
        if let (Some(a), Some(c)) = (r.team_l, r.team_r) {
            let early = self.current.as_ref().and_then(|b| b.t_start).map_or(false, |s| t - s <= TEAM_COLOUR_WINDOW);
            let glowing = self.tracks.iter().any(|tr| tr.state == LampState::Ready);
            if (early || self.team_samples.len() < 30) && !glowing && self.team_samples.len() < 600 {
                self.team_samples.push([a, c]);
            }
        }
        {
            let b = self.current.as_mut().unwrap();
            if r.count_l.is_some() {
                b.our_count = r.count_l;
            }
            if r.count_r.is_some() {
                b.their_count = r.count_r;
            }
            b.readings.push(r.clone());
        }
        // events
        if let Some(p) = prev {
            if r.alive_count_r() == 0 && p.alive_count_r() > 0 {
                self.emit(t, "enemy_wipe", String::new());
            }
            if r.alive_count_l() == 0 && p.alive_count_l() > 0 {
                self.emit(t, "team_wipe", String::new());
            }
            if r.lead.is_some() && r.lead != self.last_lead {
                self.last_lead = r.lead;
                self.emit(t, "lead", if r.lead == Some(Side::Our) { "ours".into() } else { "theirs".into() });
            }
            if let (Some(a), Some(c)) = (p.count_l, r.count_l) {
                if c < a {
                    self.emit(t, "count", format!("ours {a}->{c}"));
                }
            }
            if let (Some(a), Some(c)) = (p.count_r, r.count_r) {
                if c < a {
                    self.emit(t, "count", format!("theirs {a}->{c}"));
                }
            }
            if r.penalty_l.unwrap_or(0) > 0 && p.penalty_l.unwrap_or(0) == 0 {
                self.emit(t, "penalty", format!("ours +{}", r.penalty_l.unwrap()));
            }
        }
        // special (live estimate with the rule used at the end): ready = the full white ring;
        // used = a drain after a high peak (SpecialTracker)
        if r.special_ready && self.ready_since.is_none() && !self.me_dead {
            self.ready_since = Some(t);
            self.emit(t, "special_ready", String::new());
        }
        if let Some(pct) = r.special_pct {
            if let Some((s0, _)) = self.special.feed(t, pct) {
                self.current.as_mut().unwrap().specials_used += 1;
                self.emit(t, "special_used", format!("held {:.0}s", (t - s0).max(0.0)));
                self.ready_since = None;
            }
        }
        self.track_feed(t, bf.feed);
        // the first battle frame after the battle was taken up again: the time nothing was read
        if let Some(from) = self.resumed_from.take() {
            self.emit(t, "gap", format!("{from:.2}"));
        }
        let b = self.current.as_ref().unwrap();
        self.observer.on_reading(b, &r);
    }

    pub(super) fn set_me_dead(&mut self, t: f64, dead: bool) {
        if dead && !self.me_dead {
            // the player's own icon: the own-team icon splatted just before
            for k in 0..4 {
                if self.tracks[k].splat_since().is_some_and(|s| s >= t - 2.0 && s <= t + 0.5) {
                    self.me_votes[k] += 1;
                }
            }
            self.me_dead = true;
            self.me_dead_n = 1;
            self.me_dead_since = Some(t);
            self.ready_since = None;
            self.live_deaths += 1;
            let n = self.live_deaths;
            self.emit(t, "death", format!("#{n}"));
        } else if !dead && self.me_dead {
            self.me_dead = false;
            if let Some(s) = self.me_dead_since.take() {
                if let Some(b) = self.current.as_mut() {
                    b.death_segments.push((s, t));
                }
            }
            self.emit(t, "respawn", String::new());
        }
    }

    pub(super) fn count_kill(&mut self, t: f64, who: String) {
        let n = {
            let b = self.current.as_mut().unwrap();
            b.my_kills += 1;
            b.my_kills
        };
        self.emit(t, "kill", format!("#{n} {who}"));
    }

    /// The kill feed of a battle frame: every bar that is new is a kill of the player. The bars are
    /// followed by what their names look like (`feed::FeedTracker`); the text reader only gives the
    /// name for the record (it makes the ending out in some frames of a bar and not in others).
    pub(super) fn track_feed(&mut self, t: f64, seen: Vec<crate::detectors::FeedEntry>) {
        if crate::text::trace_enabled() && !seen.is_empty() {
            eprintln!("feed t={t:.1} {:?}", seen.iter().map(|e| (e.row, e.kind, e.text.as_str(), (e.score * 100.0).round() as i32, e.sig.is_some())).collect::<Vec<_>>());
        }
        let obs = |row: usize| {
            seen.iter().find(|e| e.row == row).and_then(|e| {
                let name = if e.kind == FeedKind::Kill { feed_name(&e.text) } else { String::new() };
                e.sig.clone().map(|sig| crate::feed::FeedObs { sig, name })
            })
        };
        for k in self.feed.update(t, obs(0), obs(1)) {
            self.count_kill(k.t, k.name);
        }
    }

    pub(super) fn on_dead(&mut self, t: f64) {
        // no splat after the result: the WIN!/LOSE... screen shows the inked stage map behind the
        // player's character, which reads like the respawn map (seen live on 2026-11-11: a death
        // three seconds after a knockout win)
        // (a result read by mistake mid-battle stops nothing: battle frames after it keep deaths on,
        // `Battle::result_shown`)
        if self.current.as_ref().map_or(true, |b| b.finalized || b.result_shown()) {
            return;
        }
        // nor before the battle has shown its HUD, or in its first seconds: a map opened during the
        // countdown has "GO!" drawn across it, white on dark where the respawn map's label stands
        // (a player who opens the map at every start had a splat counted a second or two after GO
        // in 3 of 53 battles, 2026-11-27; nobody is splatted that early)
        if self.current.as_ref().and_then(|b| b.t_start).map_or(true, |s| t - s < START_NO_SPLAT) {
            return;
        }
        self.dead_overlay = true;
        if self.me_dead {
            self.me_dead_n += 1;
        }
        self.set_me_dead(t, true);
        self.last_battle_t = t;
    }

    /// A splat at the very moment the battle ends (the last carrier of the Rainmaker splatted in
    /// overtime, a trade as the clock runs out): the HUD goes with the "Finish!" tapes, so no
    /// battle frame shows it, but the signal labels at the left stay for half a second more and
    /// read やられた. The game counts that splat. Two such frames in a row right after the last
    /// battle frame open it at the battle's end.
    pub(super) fn watch_end_splat(&mut self, t: f64, frame: &Frame) {
        let open = self.current.as_ref().map_or(false, |b| !b.finalized && b.t_start.is_some() && !b.result_shown());
        if !open || self.me_dead || self.last_battle_t <= 0.0 || t - self.last_battle_t > END_SPLAT_WINDOW {
            return;
        }
        match self.det.read_death_label(frame) {
            Some(true) => {
                self.end_dead += 1;
                if self.end_dead >= 2 {
                    let end = self.last_battle_t;
                    self.set_me_dead(end, true);
                    self.me_dead_n = self.end_dead;
                }
            }
            Some(false) => self.end_dead = 0,
            None => {}
        }
    }

    pub(super) fn on_judge(&mut self, frame: &Frame) {
        if self.current.as_ref().map_or(true, |b| b.finalized) {
            return;
        }
        let (our, their, ko) = self.det.read_judge(frame);
        // both counters spin before settling; on a knockout the winner's box turns into ノックアウト!
        // and the numbers read before that were the spin: start the loser's readings over
        if ko.is_some() && self.current.as_ref().unwrap().judge_ko.is_none() {
            self.judge.clear();
        }
        if our.is_some() || their.is_some() {
            self.judge.push((our, their));
        }
        if ko.is_some() {
            self.current.as_mut().unwrap().judge_ko = ko;
        }
        // Turf War writes each team's share of the turf where the counts would be
        let turf = matches!(self.current.as_ref().unwrap().rule.as_deref(), Some("nawabari") | None);
        if turf && our.is_none() && their.is_none() && ko.is_none() {
            if let [Some(a), Some(b)] = self.det.read_judge_pct(frame) {
                self.judge_pct.push([a, b]);
            }
        }
    }

    pub(super) fn on_banner(&mut self, t: f64, frame: &Frame) {
        if self.current.as_ref().map_or(true, |b| b.finalized) {
            return;
        }
        if let Some(res) = self.det.read_result_banner(frame) {
            self.take_result(t, res);
        }
        if self.det.judge_visible(frame) {
            self.on_judge(frame);
        }
    }

    /// The WIN!/LOSE... banner read at `t`. The first reading is the battle's result, and the
    /// readings that follow are the same banner still on screen. But a banner read after battle
    /// frames that followed an earlier one is the real result: the earlier one was read by mistake
    /// in the middle of the battle (the real banner is never followed by the battle's HUD), and
    /// goes.
    pub(super) fn take_result(&mut self, t: f64, res: Outcome) {
        let Some(b) = self.current.as_mut().filter(|b| !b.finalized) else { return };
        if b.result.is_some() && b.result_shown() {
            return;
        }
        b.events.retain(|e| e.kind != "result");
        b.result = Some(res);
        b.t_result = Some(t);
        self.emit(t, "result", res.as_str().into());
    }

    pub(super) fn on_scoreboard(&mut self, t: f64, frame: &Frame) {
        if self.current.as_ref().map_or(true, |b| b.finalized) {
            if let Some(last) = self.battles.last() {
                // within two minutes of the battle, or a scoreboard that has stayed on screen since
                // (a player idling on the results must not spawn empty "scoreboard only" battles)
                let recent = last.t_end.map_or(false, |e| t - e < 120.0);
                let continuous = t - self.sb_last_t < 10.0;
                if recent || continuous || self.same_scoreboard(frame, t) {
                    self.attach_scoreboard(t, frame);
                    return;
                }
            }
            self.new_battle(t);
            self.current.as_mut().unwrap().warnings.push("試合本編を検出できずスコアボードのみ記録".into());
        }
        self.sb_last_t = t;
        // the panel slides in over ~2 s: spread the (at most 6) readings over several seconds
        if self.sb_readings.len() >= 6 || t - self.sb_last_parse_t < 0.9 {
            return;
        }
        self.sb_last_parse_t = t;
        let parser = ScoreboardParser::new(self.det, self.icons);
        let reading = parser.parse(frame, t);
        if crate::text::trace_enabled() {
            eprintln!("scoreboard t={t:.1} quality={:.2}", reading.quality());
        }
        self.sb_readings.push(reading);
        if self.current.as_ref().unwrap().t_scoreboard.is_none() {
            self.current.as_mut().unwrap().t_scoreboard = Some(t);
            self.emit(t, "scoreboard", String::new());
        }
    }

    /// The scoreboard on screen lists the same players as the last battle's (results re-opened later).
    pub(super) fn same_scoreboard(&mut self, frame: &Frame, t: f64) -> bool {
        let Some(prev) = self.battles.last().and_then(|b| b.scoreboard.clone()) else { return false };
        if t - self.sb_last_parse_t < 0.9 {
            return false;
        }
        self.sb_last_parse_t = t;
        let reading = ScoreboardParser::new(self.det, self.icons).parse(frame, t);
        let names = |r: &ScoreboardReading| -> Vec<String> { r.top.iter().chain(r.bottom.iter()).map(|p| p.name.clone()).filter(|n| n.chars().count() >= 2).collect() };
        let (a, b) = (names(&prev), names(&reading));
        let same = b.iter().filter(|n| a.iter().any(|m| strsim::normalized_levenshtein(m, n) >= 0.7)).count();
        same >= 4
    }

    /// Results re-opened from the lobby (or detection that flickered back) belong to the battle that
    /// just ended: merge into that record.
    pub(super) fn attach_scoreboard(&mut self, t: f64, frame: &Frame) {
        self.sb_last_t = t;
        if t - self.sb_last_parse_t < 0.9 {
            return;
        }
        let idx = self.battles.len() - 1;
        if self.late_sb.get(&idx).map_or(false, |l| l.1.len() >= 6) {
            return;
        }
        self.sb_last_parse_t = t;
        let parser = ScoreboardParser::new(self.det, self.icons);
        let reading = parser.parse(frame, t);
        if crate::text::trace_enabled() {
            eprintln!("scoreboard(late) t={t:.1} quality={:.2}", reading.quality());
        }
        if !self.late_sb.contains_key(&idx) {
            let before = self.battles[idx].scoreboard.clone();
            self.late_sb.insert(idx, (before, Vec::new()));
        }
        let entry = self.late_sb.get_mut(&idx).unwrap();
        entry.1.push(reading);
        let (before, late) = (entry.0.clone(), entry.1.clone());
        self.battles_rev += 1;
        let b = &mut self.battles[idx];
        if b.t_scoreboard.is_none() {
            b.t_scoreboard = Some(t);
        }
        // a scoreboard read right after the battle is the reference: late frames only fill its gaps.
        // Without one every late frame votes (the scoreboard written from the first late frame is
        // no reference: that frame, still fading in, read "17" as "11", and the five after it that
        // read "17" only filled gaps)
        let merged = match before {
            Some(existing) if existing.quality() >= 0.6 => merge_with_base(existing, late),
            Some(existing) => merge_readings(late.into_iter().chain(std::iter::once(existing)).collect()),
            None => merge_readings(late),
        };
        let weapons = self.icons.available();
        let Some(merged) = merged.filter(|m| m.usable() && (!weapons || m.any_weapon())) else { return };
        if merged.rule.is_some() {
            b.rule = merged.rule.clone();
            self.rule_inherited = false;
        }
        if b.settle_lobby(merged.lobby.as_deref(), !self.rule_inherited) {
            self.lobby = LobbyState::default();
        }
        // (what a scoreboard at the battle's end says, said the same way)
        super::finalize::apply_late_scoreboard(b, merged);
        let mut players = std::mem::take(&mut b.players);
        crate::players::attach_results(b, &mut players);
        b.players = players;
        let b = self.battles[idx].clone();
        self.observer.on_scoreboard(&b);
    }

    pub(super) fn on_intro(&mut self, t: f64, frame: &Frame) {
        if let Some(cur) = self.current.as_ref() {
            if !cur.finalized {
                if let Some(ti) = cur.t_intro {
                    if t - ti < 30.0 {
                        if cur.stage.is_none() || cur.rule.is_none() {
                            let (rule, stage) = self.det.read_intro(frame);
                            let c = self.current.as_mut().unwrap();
                            if c.rule.is_none() {
                                c.rule = rule;
                            }
                            if c.stage.is_none() {
                                c.stage = stage;
                            }
                        }
                        return;
                    }
                }
            }
        }
        self.new_battle(t);
        let (rule, stage) = self.det.read_intro(frame);
        {
            let b = self.current.as_mut().unwrap();
            b.t_intro = Some(t);
            if rule.is_some() {
                b.rule = rule.clone();
                self.rule_inherited = false;
            }
            b.stage = stage.clone();
        }
        self.emit(t, "intro", format!("{} {}", rule.unwrap_or_default(), stage.unwrap_or_default()));
    }

    pub(super) fn on_lobby(&mut self, t: f64, frame: &Frame) {
        if t - self.last_lobby_t < 0.4 {
            return;
        }
        self.last_lobby_t = t;
        let info = self.det.read_lobby(frame);
        if crate::text::trace_enabled() {
            eprintln!("lobby t={t:.1} pending_after={:?} {:?}", self.pending_after, info);
        }
        if let Some(idx) = self.pending_after.filter(|i| !self.battles[*i].not_xmatch()) {
            let (xp, xd) = (info.x_power, info.x_delta);
            let delta_seen = self.xp_delta_seen;
            let first_panel = info.from_result_panel && xp.is_some() && !self.xp_panel_seen;
            if first_panel {
                self.xp_panel_seen = true;
            }
            if let (Some(v), true) = (xp, info.from_result_panel) {
                self.xp_panel.push(v);
            }
            // the number the panel's big digits settle on after rolling: read the same twice in a
            // row, and not the first one (the power before). Surer than before + the splat's
            // "+NN.N", whose small digits were misread by 0.4-9 points in 4 of 28 battles.
            let settled = self.xp_panel.windows(2).rev().find(|w| w[0] == w[1]).map(|w| w[1]).filter(|v| Some(*v) != self.xp_panel.first().copied() && self.xp_panel.len() >= 3);
            let pa = &mut self.battles[idx];
            let was = (pa.x_power_before, pa.x_power_after);
            if let (Some(xp), None, true) = (xp, xd, first_panel) {
                // the result panel opens showing the pre-battle power before it rolls to the new
                // value: that is the power the battle was played at (surer than the lobby's
                // number it was given at its start, which is read in a smaller font)
                if pa.x_power_after.is_none() || pa.x_power_before.is_none() {
                    pa.x_power_before = Some(xp);
                }
            }
            let mut new_power = xp;
            if let (Some(s), Some(before)) = (settled, pa.x_power_before) {
                if (s - before).abs() <= 400.0 {
                    pa.x_power_after = Some(s);
                    new_power = Some(s);
                    self.xp_delta_seen = true;
                }
            } else if let (Some(d), Some(before)) = (xd, pa.x_power_before) {
                let after = ((before + d) * 10.0).round() / 10.0;
                pa.x_power_after = Some(after);
                new_power = Some(after);
                self.xp_delta_seen = true;
            } else if let (Some(xp), false) = (xp, delta_seen) {
                // provisional: the pre-battle value (or the number mid-roll) until the splat is read.
                // A plain lobby number is accepted only when it plausibly belongs to this battle: the
                // lobby may already show the next rotation's rule, whose power is unrelated.
                let plausible = info.from_result_panel || pa.x_power_before.map_or(false, |b| (xp - b).abs() <= 200.0);
                let same_rule = info.rule.is_none() || info.rule == pa.rule;
                if plausible && same_rule {
                    pa.x_power_after = Some(xp);
                }
            }
            if (pa.x_power_before, pa.x_power_after) != was {
                self.battles_rev += 1;
                self.settle_x();
            }
            if let Some(p) = new_power {
                self.lobby.x_power = Some(p);
            }
        } else if let Some(xp) = info.x_power {
            self.lobby.x_power = Some(xp);
        }
        if info.rule.is_some() {
            self.lobby.rule = info.rule;
        }
        if !info.stages.is_empty() {
            self.lobby.stages = info.stages;
        }
        if info.lobby.is_some() {
            self.lobby.lobby = info.lobby;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testkit::{play, readers};
    use super::*;

    // Turf War's clock starts at 3:00: the HUD frame that shows 3:00 is the battle's start. (Every
    // clock was taken for a 5:00 one, which put the start of a Turf War battle two minutes before
    // GO: its first life two minutes too long, no death "early", a length of 300 s.)
    #[test]
    fn a_turf_war_battle_starts_when_its_clock_shows_three_minutes() {
        let (det, icons) = readers();
        let mut p = Pipeline::new(&det, &icons, "test", None);
        // the intro named the rule
        p.new_battle(988.0);
        {
            let b = p.current.as_mut().unwrap();
            b.t_intro = Some(988.0);
            b.rule = Some("nawabari".into());
        }
        play(&mut p, 1000.0, 1030.0, 180);
        assert_eq!(p.current.as_ref().unwrap().t_start, Some(1000.0));
        // splatted half a minute in
        p.on_dead(1030.2);
        play(&mut p, 1038.0, 1180.0, 142);
        p.take_result(1190.0, Outcome::Win);
        p.finalize(1200.0, None);
        let b = &p.battles[0];
        assert_eq!((b.t_start, b.t_end, b.duration()), (Some(1000.0), Some(1180.0), Some(180.0)));
        let m = b.metrics();
        assert_eq!((m.death_times, m.early_deaths), (vec![30], 1));
        // joined in the middle, 1:40 on the clock: 80 seconds in
        let mut p = Pipeline::new(&det, &icons, "test", None);
        p.new_battle(1000.0);
        p.current.as_mut().unwrap().rule = Some("tricolor".into());
        play(&mut p, 1000.0, 1020.0, 100);
        assert_eq!(p.current.as_ref().unwrap().t_start, Some(920.0));
        // a ranked battle is timed as it was, while it is played and at its end
        let mut p = Pipeline::new(&det, &icons, "test", None);
        p.new_battle(1000.0);
        p.current.as_mut().unwrap().rule = Some("area".into());
        play(&mut p, 1000.5, 1100.0, 297);
        assert_eq!(p.current.as_ref().unwrap().t_start, Some(997.5));
        p.finalize(1110.0, None);
        assert_eq!(p.battles[0].t_start, Some(997.5));
    }

    // a Turf War battle whose rule is only known from its scoreboard (the intro was not seen):
    // taken for a 5:00 battle while it is played, and timed by its own clock when it is closed,
    // before anything is counted from its start
    #[test]
    fn a_rule_known_only_from_the_scoreboard_times_the_battle_at_its_end() {
        let (det, icons) = readers();
        let closed = |lobby: Option<&str>, rule: Option<&str>| {
            let mut p = Pipeline::new(&det, &icons, "test", None);
            play(&mut p, 1000.0, 1030.0, 180);
            assert_eq!(p.current.as_ref().unwrap().t_start, Some(880.0));
            p.on_dead(1030.2);
            play(&mut p, 1038.0, 1180.0, 142);
            p.sb_readings.push(super::testkit::scoreboard(1200.0, lobby, rule, Outcome::Win));
            p.finalize(1210.0, None);
            let b = p.battles.remove(0);
            let m = b.metrics();
            (b.t_start, b.duration(), m.death_times, m.early_deaths)
        };
        let timed = (Some(1000.0), Some(180.0), vec![30], 1);
        assert_eq!(closed(Some("regular"), Some("nawabari")), timed);
        // the lobby alone settles it: a Regular Battle is Turf War
        assert_eq!(closed(Some("regular"), None), timed);
        assert_eq!(closed(Some("splatfest_open"), Some("tricolor")), timed);
        // a scoreboard that names a ranked rule, or nothing: a 5:00 clock, as it was
        let ranked = (Some(880.0), Some(300.0), vec![150], 0);
        assert_eq!(closed(Some("bankara_open"), Some("area")), ranked);
        assert_eq!(closed(None, None), ranked);
    }

    // a result banner read by mistake in the middle of a battle: the battle's HUD comes back, so
    // the battle goes on (its splats are splats), and the banner at its end is its result
    #[test]
    fn a_result_read_mid_battle_stops_nothing_and_the_real_one_replaces_it() {
        let (det, icons) = readers();
        let mut p = Pipeline::new(&det, &icons, "test", None);
        play(&mut p, 100.0, 160.0, 300);
        assert!(!p.current.as_ref().unwrap().result_shown());
        // the mistaken reading
        p.take_result(160.2, Outcome::Lose);
        {
            let b = p.current.as_ref().unwrap();
            assert!(b.result_shown());
            assert_eq!((b.result, b.t_result), (Some(Outcome::Lose), Some(160.2)));
        }
        // with a result on screen the respawn map is no splat (the result screen looks like it)
        p.on_dead(160.3);
        assert!(!p.me_dead);
        // the HUD again: the battle goes on, and a splat is a splat
        play(&mut p, 160.5, 200.0, 240);
        assert!(!p.current.as_ref().unwrap().result_shown());
        p.on_dead(200.2);
        assert!(p.me_dead);
        // the banner at the battle's end is the result; the mistaken one leaves the record
        play(&mut p, 208.0, 395.0, 192);
        p.take_result(400.0, Outcome::Win);
        let results = |p: &Pipeline<'_>| {
            let b = p.current.as_ref().unwrap();
            (b.result, b.t_result, b.events.iter().filter(|e| e.kind == "result").map(|e| e.t).collect::<Vec<_>>())
        };
        assert_eq!(results(&p), (Some(Outcome::Win), Some(400.0), vec![400.0]));
        // the same banner in the frames after it (read otherwise for once) changes nothing
        p.take_result(400.5, Outcome::Lose);
        assert_eq!(results(&p), (Some(Outcome::Win), Some(400.0), vec![400.0]));
        // and without a mistake before it the first banner is the result, as it was
        let mut q = Pipeline::new(&det, &icons, "test", None);
        play(&mut q, 100.0, 160.0, 300);
        q.take_result(170.0, Outcome::Win);
        q.take_result(171.0, Outcome::Lose);
        assert_eq!(results(&q), (Some(Outcome::Win), Some(170.0), vec![170.0]));
    }

    // 「試合終了」: the open battle is closed as an automatic end closes it, the rest of the battle
    // still on screen opens none, and the next battle opens again (its intro, or battle frames
    // after a quiet half minute)
    #[test]
    fn a_battle_ended_by_hand_is_closed_and_its_rest_opens_none() {
        let (det, icons) = readers();
        let mut p = Pipeline::new(&det, &icons, "test", None);
        assert!(!p.end_by_hand(10.0));
        p.new_battle(988.0);
        p.current.as_mut().unwrap().rule = Some("area".into());
        play(&mut p, 1000.0, 1060.0, 300);
        assert!(p.end_by_hand(1060.0));
        assert_eq!(p.battles.len(), 1);
        let b = &p.battles[0];
        assert!(b.finalized && b.warnings.iter().any(|w| w == "finalized: ended by hand"));
        assert!(!p.in_battle());
        // the battle goes on on screen: no battle of its own
        play(&mut p, 1060.5, 1100.0, 240);
        assert!(!p.in_battle());
        assert!(!p.end_by_hand(1100.0));
        // half a minute without a battle frame: the next battle frame opens one (its intro missed)
        play(&mut p, 1140.0, 1150.0, 290);
        assert_eq!(p.current.as_ref().map(|b| (b.index, b.finalized)), Some((2, false)));
        // a battle of a few seconds with nothing after it ends as no battle
        let mut q = Pipeline::new(&det, &icons, "test", None);
        q.new_battle(988.0);
        play(&mut q, 1000.0, 1004.0, 300);
        assert!(q.end_by_hand(1004.0));
        assert!(q.battles.is_empty() && !q.in_battle());
        // an intro after a hand-closed battle opens the next at once
        play(&mut q, 1005.0, 1006.0, 296);
        assert!(!q.in_battle());
        q.new_battle(1010.0);
        play(&mut q, 1020.0, 1021.0, 300);
        assert_eq!(q.current.as_ref().map(|b| b.finalized), Some(false));
    }

    // a map opened during the countdown has "GO!" drawn across it, which looks like the respawn
    // map's label: no splat before the battle has shown its HUD, nor in its first seconds
    #[test]
    fn the_respawn_maps_look_at_the_start_is_no_splat() {
        let (det, icons) = readers();
        let mut p = Pipeline::new(&det, &icons, "test", None);
        super::testkit::open(&mut p, 100.0, "yagura");
        p.on_dead(112.0);
        assert!(!p.me_dead, "before any HUD frame");
        play(&mut p, 113.0, 113.5, 299);
        p.on_dead(114.0);
        assert!(!p.me_dead, "two seconds after GO");
        play(&mut p, 114.5, 130.0, 297);
        p.on_dead(130.2);
        assert!(p.me_dead);
        assert_eq!(p.current.as_ref().unwrap().events.iter().filter(|e| e.kind == "death").count(), 1);
    }
}
