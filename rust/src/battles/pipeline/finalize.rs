//! Closing a battle: the final counts and judge, the runs of deaths and specials, the times, what
//! is attached after the battle.

use super::*;

impl<'a> Pipeline<'a> {
    /// Both teams' final counts from the readings of the result screen.
    ///
    /// The screen rolls both counters up together, to a number that has nothing to do with either
    /// team's count, and lets them stand there for a moment before each goes to its own count. What
    /// was read up to the last frame with the same sure number on both sides is therefore the roll
    /// (when the counters part afterwards: two equal final counts never part) and no count. A team
    /// whose number was read surely in the roll and never after it has its count covered (the
    /// losing team's bar shrinks under a splash of ink and its digits stay cut off by the bar's
    /// edge): no count is better than the number the roll stopped at, and with the roll out of
    /// the way a single sure reading of such a count is the count ("20" read once between frames
    /// that showed only one of its digits).
    pub(super) fn final_judges(pairs: &[JudgePair]) -> (Option<i32>, Option<i32>) {
        let sure = |v: &Option<(i32, f32)>| v.filter(|v| v.1 >= JUDGE_SURE).map(|v| v.0);
        let joint = pairs.iter().rposition(|p| matches!((sure(&p.0), sure(&p.1)), (Some(a), Some(b)) if a == b));
        let from = joint.map_or(0, |j| {
            let stood = sure(&pairs[j].0);
            let parted = pairs[j + 1..].iter().any(|p| [sure(&p.0), sure(&p.1)].iter().any(|v| v.is_some() && *v != stood));
            if parted {
                j + 1
            } else {
                0
            }
        });
        let side = |pick: fn(&JudgePair) -> Option<(i32, f32)>| {
            let after: Vec<(i32, f32)> = pairs[from..].iter().filter_map(pick).collect();
            let was_sure = |v: &[(i32, f32)]| v.iter().any(|v| v.1 >= JUDGE_SURE);
            if from > 0 && !was_sure(&after) && was_sure(&pairs[..from].iter().filter_map(pick).collect::<Vec<_>>()) {
                return None;
            }
            Self::final_judge(&after, if from > 0 { 1 } else { 2 })
        };
        (side(|p| p.0), side(|p| p.1))
    }

    /// One team's final count from its readings after the roll: the screen holds the final counts
    /// for three seconds while the WIN / LOSE banner and its artwork come in over them. So the
    /// final count is the number shown longest: the one read surely (`JUDGE_SURE`) most often, the
    /// later one of two read equally often. Neither the last readings (the artwork covers a digit:
    /// "66" read as 6 in the last frames) nor the largest (a roll not told apart passes the final
    /// count of a team that scored little) are it. Without a number read surely `times` times (a dim
    /// picture, a screen cut short): the last reading that repeats.
    pub(super) fn final_judge(values: &[(i32, f32)], times: usize) -> Option<i32> {
        // (value, times read surely, where it was last read)
        let mut seen: Vec<(i32, usize, usize)> = Vec::new();
        for (i, v) in values.iter().enumerate().filter(|(_, v)| v.1 >= JUDGE_SURE) {
            match seen.iter_mut().find(|s| s.0 == v.0) {
                Some(s) => {
                    s.1 += 1;
                    s.2 = i;
                }
                None => seen.push((v.0, 1, i)),
            }
        }
        if let Some(best) = seen.iter().filter(|s| s.1 >= times).max_by_key(|s| (s.1, s.2)) {
            return Some(best.0);
        }
        let n = values.len();
        if n == 0 {
            return None;
        }
        if n >= 2 && values[n - 1].0 == values[n - 2].0 {
            return Some(values[n - 1].0);
        }
        if n >= 3 && values[n - 2].0 == values[n - 3].0 {
            return Some(values[n - 2].0);
        }
        Some(values[n - 1].0)
    }

    pub(super) fn close_runs(&mut self) {
        // every player's splats and specials as the icons told them
        let mut events = Vec::new();
        for (k, tr) in self.tracks.iter_mut().enumerate() {
            tr.close(k, &mut events);
        }
        self.emit_lamp_events(events);
        let Some(b) = self.current.as_mut() else { return };
        for (k, tr) in self.tracks.iter().enumerate() {
            let (i, l) = (k % 4, k < 4);
            let round = |v: &Vec<(f64, f64)>| v.iter().map(|(s, e)| ((s * 100.0).round() / 100.0, (e * 100.0).round() / 100.0)).collect::<Vec<Run>>();
            if l {
                b.dead_runs_l[i] = round(&tr.splats);
                b.slot_deaths_l[i] = tr.deaths as usize;
                b.sp_ready_runs_l[i] = round(&tr.glows);
                b.sp_used_l[i] = tr.uses.len();
                b.sp_lost_l[i] = tr.lost.len();
            } else {
                b.dead_runs_r[i] = round(&tr.splats);
                b.slot_deaths_r[i] = tr.deaths as usize;
                b.sp_ready_runs_r[i] = round(&tr.glows);
                b.sp_used_r[i] = tr.uses.len();
                b.sp_lost_r[i] = tr.lost.len();
            }
        }
        // the colours most often read (per channel median)
        if !self.team_samples.is_empty() {
            let med = |side: usize, ch: usize| {
                let mut v: Vec<u8> = self.team_samples.iter().map(|c| c[side][ch]).collect();
                v.sort_unstable();
                v[v.len() / 2]
            };
            // stored as RGB
            b.team_colors = Some([[med(0, 2), med(0, 1), med(0, 0)], [med(1, 2), med(1, 1), med(1, 0)]]);
        }
    }

    pub(super) fn infer_me(&mut self) {
        let last_t = self.last_battle_t;
        let open_n = self.me_dead_n;
        let Some(b) = self.current.as_mut() else { return };
        let end = b.t_end.unwrap_or(last_t);
        // the splat the battle ended in: the game counts it, however late it came
        let open = self.me_dead_since.take().is_some_and(|s| {
            b.death_segments.push((s, end.max(s)));
            true
        });
        // a splat under a second is a label misread once, except the one still open at the end
        // that two readings or more saw (it has no second left to last)
        b.death_segments = merge_runs(&b.death_segments, 2.0, 0.0).into_iter().filter(|(s, e)| e - s >= 1.0 || (open && open_n >= 2 && *e >= end - 1e-6)).collect();
        // the player's own icon is not always the leftmost (in the test recordings most often the
        // fourth): it is the own-team icon whose X starts when the player is splatted, whose glow
        // starts when the player's gauge fills and ends when the player fires (the gauge drain is
        // sure 0-2.5 s after the fire). One such moment is enough when no other icon has as many;
        // else the votes taken during the battle (`live_my_slot`), else the leftmost.
        let live = b.my_slot;
        let starts: Vec<f64> = b.death_segments.iter().map(|(s, _)| *s).collect();
        let uses: Vec<f64> = b.events.iter().filter(|e| e.kind == "special_used").map(|e| e.t).collect();
        let readies: Vec<f64> = b.events.iter().filter(|e| e.kind == "special_ready").map(|e| e.t).collect();
        let mut score = [0usize; 4];
        for i in 0..4 {
            let dead = &b.dead_runs_l[i];
            score[i] += starts.iter().filter(|t| dead.iter().any(|(s, _)| (s - **t).abs() <= 2.0)).count();
            let glow = &b.sp_ready_runs_l[i];
            score[i] += uses.iter().filter(|u| glow.iter().any(|(_, e)| *e >= **u - 2.5 && *e <= **u + 0.5)).count();
            score[i] += readies.iter().filter(|r| glow.iter().any(|(s, _)| (s - **r).abs() <= 1.5)).count();
        }
        let top = score.iter().copied().max().unwrap_or(0);
        let leaders: Vec<usize> = (0..4).filter(|&i| score[i] == top).collect();
        b.my_slot = Some(if top > 0 && leaders.len() == 1 { leaders[0] } else { live.unwrap_or(0) });
        Self::split_long_splats(b);
        Self::splat_events(b);
    }

    /// The splats as events (after the segments are final).
    pub(super) fn splat_events(b: &mut Battle) {
        b.my_deaths = b.death_segments.len();
        b.events.retain(|e| e.kind != "death" && e.kind != "respawn");
        for (k, (s, e)) in b.death_segments.iter().enumerate() {
            b.events.push(BattleEvent { t: *s, kind: "death".into(), detail: format!("#{}", k + 1) });
            b.events.push(BattleEvent { t: *e, kind: "respawn".into(), detail: String::new() });
        }
        b.events.sort_by(|a, c| a.t.total_cmp(&c.t));
    }

    /// Two splats read as one: back from a splat the player opened the map to jump at once (no
    /// battle frame, so the respawn went unseen), landed and was splatted again within two seconds
    /// of the HUD's return, and the two segments were joined. A segment longer than any splat
    /// lasts is told apart by the player's own icon: dark twice, two splats.
    pub(super) fn split_long_splats(b: &mut Battle) {
        let slot = b.my_slot.unwrap_or(0);
        let runs = b.dead_runs_l[slot].clone();
        let mut out: Vec<Run> = Vec::new();
        for &(s, e) in &b.death_segments {
            let inside: Vec<Run> = runs.iter().copied().filter(|(rs, re)| *re > s - 1.0 && *rs < e + 1.0).collect();
            if e - s > LONG_SPLAT && inside.len() >= 2 && inside.windows(2).all(|w| w[1].0 - w[0].1 >= 2.0) {
                for (k, (rs, re)) in inside.iter().enumerate() {
                    out.push((if k == 0 { s } else { *rs }, if k + 1 == inside.len() { e } else { *re }));
                }
            } else {
                out.push((s, e));
            }
        }
        b.death_segments = out;
    }

    /// The HUD stays ~15 s after a knockout with the timer frozen; the battle ended when it stopped.
    pub(super) fn battle_end(b: &mut Battle) {
        let rs: Vec<(f64, u32)> = b.readings.iter().filter_map(|r| r.timer.map(|t| (r.t, t))).collect();
        if rs.len() < 2 {
            return;
        }
        if let Some(t) = b.readings.iter().filter(|r| r.overtime).map(|r| r.t).last() {
            b.t_end = Some(t);
            return;
        }
        if let Some((t, _)) = rs.iter().find(|(_, v)| *v == 0) {
            b.t_end = Some(*t);
            return;
        }
        let last = rs[rs.len() - 1].1;
        let mut i = rs.len() - 1;
        while i > 0 && rs[i - 1].1 == last {
            i -= 1;
        }
        if rs[rs.len() - 1].0 - rs[i].0 >= 3.0 {
            b.t_end = Some(rs[i].0);
        }
    }

    /// Specials from the gauge timeline. While a special is in use the gauge drains in small steps;
    /// a death takes part of it away at once and it then stays put, and charging only goes up. So a
    /// use is a high peak followed by small falls to well below it: the rule and its numbers are
    /// `SpecialTracker`'s (see its doc in `special.rs`). This does not need the full gauge to be
    /// sampled (players often fire within half a second of it filling) and still counts a special
    /// fired just before dying.
    ///
    /// A special fired in the moment the player is splatted shows no drain at all: the full gauge
    /// loses a step or two (100, 96, sometimes 91) and stops with the player. A splat alone leaves
    /// the full gauge as it is until the respawn. In the recordings of six other players (2026-11-27,
    /// 433 battles with the scoreboard's count) a full gauge fell a step or two around a splat 14
    /// times, 13 of them in battles counted a special short and one in a battle counted right; it
    /// stayed full through 327 splats of battles counted right. So that step is a use (`splat_uses`).
    pub fn special_uses(readings: &[HudReading], deaths: &[Run], end: f64) -> Vec<Run> {
        let mut st = SpecialTracker::default();
        let mut used = Vec::new();
        let gauge: Vec<(f64, u8)> = readings.iter().filter(|r| r.timer.is_some() && r.t <= end + 0.5).filter_map(|r| r.special_pct.map(|p| (r.t, p))).collect();
        for &(t, pct) in &gauge {
            if let Some(u) = st.feed(t, pct) {
                used.push(u);
            }
        }
        // (no special is fired by a splatted player: what the gauge does while the splat's part
        // is taken away can look like a drain)
        used.retain(|u| !Self::while_splatted(&gauge, deaths, u));
        // the battle's end stops the gauge as a splat does: a special fired in its last second
        // shows the same single step (in the six players' recordings four times, each in a battle
        // counted a special short; 23 battles counted right ended with the gauge standing full)
        let mut stops: Vec<Run> = deaths.to_vec();
        if end.is_finite() {
            stops.push((end, end));
        }
        let fired = Self::splat_uses(&gauge, &stops, &used);
        if !fired.is_empty() {
            used.extend(fired);
            used.sort_by(|a, b| a.1.total_cmp(&b.1));
        }
        used
    }

    /// A use counted from a gauge that reached its peak while the player was splatted (from half a
    /// second after the splat to a second after the respawn) and did not go on draining after it
    /// was counted. Two things did look like a use there in the six players' recordings, each in a
    /// battle counted a special too many (five in all): the respawn takes the splat's part of the
    /// gauge away in two or three frames (100, 96, 83, 39), a drain when read ten times a second;
    /// and a gauge one step short of full flickered to full during the replay (96, 100, 96 until
    /// the map, then 52), the shape of a special fired a moment before a splat. A special really
    /// fired goes on draining step by step (a player who kept the whole gauge through the splat,
    /// エナジースタンド, can fire it the moment they are back: its peak is read at the respawn too).
    fn while_splatted(gauge: &[(f64, u8)], deaths: &[Run], used: &Run) -> bool {
        let (peak_t, at) = *used;
        if !deaths.iter().any(|&(s, e)| peak_t > s + 0.5 && peak_t < e.max(s + 3.0) + 1.0) {
            return false;
        }
        let after: Vec<u8> = gauge.iter().filter(|g| g.0 >= at && g.0 <= at + 2.0).map(|g| g.1).collect();
        let Some(&first) = after.first() else { return true };
        let steps_on = after.windows(2).all(|w| w[1] <= w[0] && w[0] - w[1] <= 20) && after.last().map_or(false, |l| *l + 4 <= first);
        !steps_on
    }

    /// Specials fired in the moment of a splat (see `special_uses`): the gauge was full within the
    /// two seconds before the splat, and what it shows next, from then to a second after the splat,
    /// is a step or two lower (83 to 96; a larger fall is the part a splat takes away, which shows
    /// at the respawn). A splat with a use counted from its drain within three seconds is that use.
    /// Two things that look alike are none:
    /// - a gauge that goes on draining after the splat (a special that runs on without the player,
    ///   メガホンレーザー5.1ch: 100, 96, 91, 83, 78...): the drain is counted as it is, later;
    /// - a gauge that filled in the very frame of the splat and reads a step lower in the next (seen
    ///   once in the test recordings, 100 for a single reading): it must have stood full 0.3 s.
    fn splat_uses(gauge: &[(f64, u8)], deaths: &[Run], used: &[Run]) -> Vec<Run> {
        /// (a full gauge turning ready reads 35 for a frame: no value of the gauge)
        const FLASH: u8 = 35;
        let mut out = Vec::new();
        for &(splat, _) in deaths {
            if used.iter().chain(out.iter()).any(|u: &Run| (u.1 - splat).abs() < 3.0) {
                continue;
            }
            let near: Vec<(f64, u8)> = gauge.iter().copied().filter(|g| g.0 >= splat - 2.0 && g.0 <= splat + 3.0 && g.1 != FLASH).collect();
            let Some(full) = near.iter().rposition(|g| g.1 == 100 && g.0 <= splat + 1.0) else { continue };
            let Some(&(t, next)) = near[full + 1..].first() else { continue };
            if t > splat + 1.0 || !(83..=96).contains(&next) {
                continue;
            }
            let since = near[..=full].iter().rev().take_while(|g| g.1 == 100).last().map_or(t, |g| g.0);
            let drains_on = near[full + 1..].iter().any(|g| g.1 + 9 <= next);
            if t - since >= 0.3 && !drains_on {
                out.push((since, t));
            }
        }
        out
    }

    pub(super) fn recount_specials(b: &mut Battle) {
        let end = b.t_end.unwrap_or(f64::INFINITY);
        let used = Self::special_uses(&b.readings, &b.death_segments, end);
        b.specials_used = used.len();
        b.events.retain(|e| e.kind != "special_ready" && e.kind != "special_used");
        for (s, e) in used {
            b.events.push(BattleEvent { t: s, kind: "special_ready".into(), detail: String::new() });
            b.events.push(BattleEvent { t: e, kind: "special_used".into(), detail: format!("held {:.0}s", e - s) });
        }
        b.events.sort_by(|a, c| a.t.total_cmp(&c.t));
    }

    /// Smooth both count timelines over the whole battle (non-increasing, misreads out), write them
    /// back to the readings, keep a compact copy, and rebuild the count events from it.
    pub(super) fn smooth_counts(b: &mut Battle) {
        let raw_l: Vec<Option<i32>> = b.readings.iter().map(|r| r.count_l_raw).collect();
        let raw_r: Vec<Option<i32>> = b.readings.iter().map(|r| r.count_r_raw).collect();
        let n_l = raw_l.iter().filter(|v| v.is_some()).count();
        let n_r = raw_r.iter().filter(|v| v.is_some()).count();
        if n_l + n_r < 3 {
            return;
        }
        // readings weighed by time (the browser reads 10 a second, the native analysis 2)
        let times: Vec<f64> = b.readings.iter().map(|r| r.t).collect();
        let sl = crate::counts::smooth_at(&times, &raw_l);
        let sr = crate::counts::smooth_at(&times, &raw_r);
        for (i, r) in b.readings.iter_mut().enumerate() {
            r.count_l = Some(sl[i]);
            r.count_r = Some(sr[i]);
        }
        let end = b.t_end.unwrap_or(f64::INFINITY);
        let last = b.readings.iter().rposition(|r| r.t <= end + 0.5 && r.timer.is_some());
        if let Some(i) = last {
            b.our_count = Some(sl[i]);
            b.their_count = Some(sr[i]);
        }
        let t0 = b.t_start.unwrap_or(0.0);
        b.count_timeline.clear();
        b.events.retain(|e| e.kind != "count");
        let mut prev: Option<(i32, i32)> = None;
        let mut last_t = -1e9;
        for (i, r) in b.readings.iter().enumerate() {
            if r.timer.is_none() || r.t > end + 0.5 {
                continue;
            }
            let cur = (sl[i], sr[i]);
            if let Some((a, c)) = prev {
                if cur.0 < a {
                    b.events.push(BattleEvent { t: r.t, kind: "count".into(), detail: format!("ours {a}->{}", cur.0) });
                }
                if cur.1 < c {
                    b.events.push(BattleEvent { t: r.t, kind: "count".into(), detail: format!("theirs {c}->{}", cur.1) });
                }
            }
            if prev != Some(cur) || r.t - last_t >= 5.0 {
                let tt = (((r.t - t0) * 10.0).round() / 10.0) as f32;
                b.count_timeline.push((tt, cur.0, cur.1));
                last_t = r.t;
            }
            prev = Some(cur);
        }
        b.events.sort_by(|a, c| a.t.total_cmp(&c.t));
    }

    pub(super) fn finalize(&mut self, t: f64, reason: Option<&str>) {
        if self.current.as_ref().map_or(true, |b| b.finalized) {
            return;
        }
        let close_t = if self.last_battle_t > 0.0 { self.last_battle_t } else { t };
        self.close_runs();
        self.infer_me();
        let (judge_our, judge_their) = Self::final_judges(&self.judge);
        // the shares the turf counter stopped at: the last pair read twice that is no pair of equal
        // shares (the two counters count up side by side, showing the same numbers, before each
        // stops at its own; a draw to the tenth is no outcome Turf War has)
        let turf_percent = self.judge_pct.windows(2).rev().find(|w| w[0] == w[1] && w[1][0] != w[1][1]).map(|w| w[1]);
        // whether the result screen showed each team a count at all: one that could not be told
        // (covered) was still shown, which says the battle was no knockout and that it was a battle
        let judge_shown = (self.judge.iter().any(|p| p.0.is_some()), self.judge.iter().any(|p| p.1.is_some()));
        // readings without usable rows (a misdetected panel, or only the slide-in animation) are no
        // scoreboard, and neither is one without a single weapon where weapons can be read
        let weapons = self.icons.available();
        let sb = if self.sb_readings.is_empty() { None } else { merge_readings(std::mem::take(&mut self.sb_readings)).filter(|s| s.usable() && (!weapons || s.any_weapon())) };
        let mut b = self.current.take().unwrap();
        // nothing after the intro (or a scoreboard-like screen): under 10 s of in-battle HUD and no
        // result, judge or scoreboard. A match cancelled before it began, or a screen misread as
        // one of those; not a battle.
        let hud_secs = match (b.readings.first(), b.readings.last()) {
            (Some(f), Some(l)) => l.t - f.t,
            _ => 0.0,
        };
        if hud_secs < 10.0 && b.result.is_none() && b.t_result.is_none() && sb.is_none() && !judge_shown.0 && !judge_shown.1 && b.judge_ko.is_none() {
            self.banners.clear();
            let what = if b.t_intro.is_some() { "intro" } else { "screen" };
            self.observer.log(&format!("[discarded] {what} at {:.1}s: no battle followed ({:.0}s of HUD)", b.t_intro.or(b.t_end).unwrap_or(t), hud_secs));
            self.observer.on_discard(&b);
            return;
        }
        // The battle's start by the length of its clock, with the rule and the lobby it will have
        // once its scoreboard has been heard (they are settled on the battle itself further down;
        // here on a copy of the two fields), before anything is counted from the start: a battle
        // whose rule only its scoreboard names was timed as a 5:00 one at its first HUD frame.
        {
            let mut at_end = Battle { rule: b.rule.clone(), lobby: b.lobby.clone(), ..Default::default() };
            let mut rule_read = !self.rule_inherited;
            if let Some(rule) = sb.as_ref().and_then(|s| s.rule.clone()) {
                at_end.rule = Some(rule);
                rule_read = true;
            }
            at_end.settle_lobby(sb.as_ref().and_then(|s| s.lobby.as_deref()), rule_read);
            b.retime_start(at_end.clock_length());
        }
        Self::battle_end(&mut b);
        Self::smooth_counts(&mut b);
        Self::recount_specials(&mut b);
        let banners = std::mem::take(&mut self.banners);
        crate::deaths::build(&mut b, &banners);
        let gear = std::mem::take(&mut self.gear);
        attach_gear(&mut b, &gear);
        b.judge_our = judge_our;
        b.judge_their = judge_their;
        if b.rule.as_deref() == Some("nawabari") {
            b.turf_percent = turf_percent;
        }
        match b.judge_ko {
            Some(Side::Our) => b.judge_our = None,
            Some(Side::Their) => b.judge_their = None,
            None => {}
        }
        match sb {
            Some(sb) => {
                if sb.rule.is_some() {
                    b.rule = sb.rule.clone();
                    self.rule_inherited = false;
                }
                if b.settle_lobby(sb.lobby.as_deref(), !self.rule_inherited) {
                    self.lobby = LobbyState::default();
                }
                apply_scoreboard(&mut b, sb);
            }
            None => {
                b.warnings.push("スコアボードなし(スキップ?)：キル/塗りポイントは未取得".into());
                if b.settle_lobby(None, !self.rule_inherited) {
                    self.lobby = LobbyState::default();
                }
            }
        }
        if let Some(side) = b.judge_ko {
            b.knockout = Some(true);
            if b.result.is_none() {
                b.result = Some(if side == Side::Our { Outcome::Win } else { Outcome::Lose });
            }
        }
        if b.knockout.is_none() {
            if judge_shown.0 && judge_shown.1 {
                b.knockout = Some(false);
            } else if knockout_by_count(&b) {
                b.knockout = Some(true);
            }
        }
        knockout_counts(&mut b);
        // the X power the lobby showed is the power of the rule it showed: a battle of another
        // rule (the rotation changed while in the lobby) was not played at it
        if b.x_power_before.is_some() && b.rule.is_some() && self.start_lobby_rule.is_some() && self.start_lobby_rule != b.rule {
            b.x_power_before = None;
        }
        if b.t_end.is_none() {
            b.t_end = Some(close_t);
        }
        if b.t_start.is_none() {
            if let Some(i) = b.t_intro {
                b.t_start = Some(i + 12.0);
            }
        }
        // stat.ink/SplatNet "start" is the intro (~12 s before the 5:00 mark)
        let anchor = b.t_intro.or_else(|| b.t_start.map(|s| s - 12.0));
        if let Some(a) = anchor {
            b.clock_start = self.clock_at(a);
        }
        if let Some(e) = b.t_end {
            b.clock_end = self.clock_at(e);
        }
        if b.result.is_none() {
            b.warnings.push(NO_RESULT.into());
        }
        if let Some(r) = reason {
            b.warnings.push(format!("finalized: {r}"));
        }
        b.finalized = true;
        b.players = crate::players::build(&b);
        // why each death happened, now that the battle is over (never during it)
        crate::why::analyse(&mut b);
        let msg = format!("[battle {}] {}  deaths={} kills={} specials={} warnings={}", b.index, b.label(), b.my_deaths, b.my_kills, b.specials_used, b.warnings.len());
        self.observer.log(&msg);
        self.observer.on_battle(&b);
        self.battles.push(b);
        self.battles_rev += 1;
        self.pending_after = Some(self.battles.len() - 1);
        self.prev_gear = Some((self.battles.len() - 1, gear));
        self.xp_delta_seen = false;
        self.xp_panel_seen = false;
        self.xp_panel.clear();
    }
}

/// The warning of a battle closed without a result.
const NO_RESULT: &str = "勝敗を検出できませんでした";

/// What a scoreboard says of its battle, whether it is read at the battle's end or later (the
/// results opened again from the lobby): the stage where the intro gave none, the result where
/// the banner gave none, a knockout, and the warnings about what it contradicts or could not
/// tell. (The lobby and the rule are settled before it: `Battle::settle_lobby`.)
pub(super) fn apply_scoreboard(b: &mut Battle, sb: ScoreboardReading) {
    // the stage comes from the intro card; the scoreboard's small header line only fills a
    // gap (1 of 1446 native battles had them disagree; the browser's glyph reader once read
    // 「ガチホコバトル ユノハナ大渓谷」 as マテガイ放水路 and replaced the right stage)
    if b.stage.is_none() && sb.stage.is_some() {
        b.stage = sb.stage.clone();
    } else if let (Some(a), Some(s)) = (&b.stage, &sb.stage) {
        if a != s {
            b.warnings.push(format!("ステージがイントロ({a})とスコアボード({s})で不一致: イントロを採用"));
        }
    }
    // the WIN!/LOSE... banner is read directly; the scoreboard's result depends on finding
    // the player's row, so it only fills a gap
    if let Some(r) = sb.my_result() {
        match b.result {
            None => b.result = Some(r),
            Some(br) if br != r => b.warnings.push(format!("勝敗がリザルト表示({})とスコアボード({})で不一致: リザルト表示を採用", br.as_str(), r.as_str())),
            _ => {}
        }
    }
    if sb.knockout == Some(true) {
        b.knockout = Some(true);
    }
    if sb.me_team().is_none() {
        b.warnings.push("自分の行(矢印)をスコアボードで特定できませんでした".into());
    }
    b.scoreboard = Some(sb);
}

/// A knockout told by the counts alone: the winner's reached 0.
fn knockout_by_count(b: &Battle) -> bool {
    (b.result == Some(Outcome::Win) && b.our_count == Some(0)) || (b.result == Some(Outcome::Lose) && b.their_count == Some(0))
}

/// After a knockout the winner's count is 0, also where the last reading before the HUD went
/// showed a little more: the final count, and a last point of the count's timeline at the
/// battle's end (when it is known who won).
fn knockout_counts(b: &mut Battle) {
    if b.knockout != Some(true) {
        return;
    }
    let win = b.result == Some(Outcome::Win);
    if win {
        b.our_count = Some(0);
    } else if b.result == Some(Outcome::Lose) {
        b.their_count = Some(0);
    }
    if b.result.is_some() {
        if let (Some(&(t, l, r)), Some(t0), Some(te)) = (b.count_timeline.last(), b.t_start, b.t_end) {
            let tt = ((te - t0) as f32).max(t);
            b.count_timeline.push((tt, if win { 0 } else { l }, if win { r } else { 0 }));
        }
    }
}

/// A scoreboard read after its battle was closed says what one read at the battle's end says
/// (`apply_scoreboard`), in place of what the battle had from a scoreboard before: its warnings
/// are said anew, the warning that no result was found goes when it gives one, a knockout it
/// shows counts whatever the result screen's counts suggested, and a knockout (or its winner)
/// known only now sets the winner's count to 0 as at the battle's end. Read again (the late
/// frames come one by one), it changes nothing more.
pub(super) fn apply_late_scoreboard(b: &mut Battle, sb: ScoreboardReading) {
    let settled = |b: &Battle| b.knockout == Some(true) && b.result.is_some();
    let was = settled(b);
    b.warnings.retain(|w| !(w.starts_with("スコアボードなし") || w.contains("矢印") || w.starts_with("ステージがイントロ") || w.starts_with("勝敗がリザルト表示")));
    apply_scoreboard(b, sb);
    if b.result.is_some() {
        b.warnings.retain(|w| w != NO_RESULT);
    }
    if b.knockout.is_none() && knockout_by_count(b) {
        b.knockout = Some(true);
    }
    if !was && settled(b) {
        knockout_counts(b);
    }
}

#[cfg(test)]
mod tests {
    use super::testkit::{hud, hud_counts, play, readers, scoreboard};
    use super::*;

    // a scoreboard that comes after the battle was closed (the results skipped at first, opened
    // again from the lobby) leaves the battle as one read at its end does
    #[test]
    fn a_late_scoreboard_says_what_one_at_the_battles_end_says() {
        let (det, icons) = readers();
        // Splat Zones, no banner read; the scoreboard: the player's team won by knockout
        let mut sb = scoreboard(340.0, Some("xmatch"), Some("area"), Outcome::Win);
        sb.knockout = Some(true);
        sb.stage = Some("yunohana".into());
        let played = || {
            let mut p = Pipeline::new(&det, &icons, "test", None);
            p.lobby.rule = Some("area".into());
            for i in 0..=120 {
                let t = 100.0 + i as f64 * 0.5;
                p.on_battle_frame(t, hud_counts(t, 300 - i / 2, (100 - (i as i32 * 2) / 3).max(7), 100 - i as i32 / 4));
            }
            p
        };
        let mut early = played();
        early.sb_readings.push(sb.clone());
        early.finalize(350.0, None);
        let mut late = played();
        late.finalize(350.0, None);
        let was = late.battles[0].clone();
        assert_eq!((was.result, was.knockout, was.scoreboard.is_some()), (None, None, false));
        assert!(was.warnings.iter().any(|w| w == NO_RESULT) && was.warnings.iter().any(|w| w.starts_with("スコアボードなし")));
        {
            let b = &mut late.battles[0];
            b.rule = sb.rule.clone();
            b.settle_lobby(sb.lobby.as_deref(), true);
            apply_late_scoreboard(b, sb.clone());
        }
        let facts = |b: &Battle| {
            let mut w = b.warnings.clone();
            w.sort();
            serde_json::json!({
                "lobby": b.lobby, "rule": b.rule, "stage": b.stage, "result": b.result, "knockout": b.knockout,
                "counts": [b.our_count, b.their_count], "timeline": b.count_timeline, "scoreboard": b.scoreboard, "warnings": w,
            })
        };
        let (e, l) = (&early.battles[0], &late.battles[0]);
        assert_eq!(facts(l), facts(e));
        assert_eq!((e.result, e.knockout, e.our_count), (Some(Outcome::Win), Some(true), Some(0)));
        assert!(e.count_timeline.len() >= 2 && e.count_timeline.last().unwrap().1 == 0, "{:?}", e.count_timeline.last());
        assert_eq!(l.count_timeline.len(), was.count_timeline.len() + 1);
        // the next late frame of the same scoreboard changes nothing more
        let once = facts(l);
        apply_late_scoreboard(&mut late.battles[0], sb);
        assert_eq!(facts(&late.battles[0]), once);
    }

    // the three things the late path did not do, each on its own
    #[test]
    fn a_late_scoreboard_gives_the_result_and_the_knockout_their_due() {
        let closed = || Battle {
            t_start: Some(100.0),
            t_end: Some(350.0),
            our_count: Some(3),
            their_count: Some(40),
            count_timeline: vec![(0.0, 100, 100), (240.0, 3, 40)],
            finalized: true,
            ..Default::default()
        };
        let win = scoreboard(360.0, None, None, Outcome::Win);
        // no result at the battle's end: the scoreboard gives it, and the warning goes
        let mut b = closed();
        b.warnings = vec!["スコアボードなし(スキップ?)：キル/塗りポイントは未取得".into(), NO_RESULT.into(), "finalized: new battle started".into()];
        apply_late_scoreboard(&mut b, win.clone());
        assert_eq!((b.result, b.knockout), (Some(Outcome::Win), None));
        assert_eq!(b.warnings, ["finalized: new battle started"]);
        assert_eq!((b.our_count, b.count_timeline.len()), (Some(3), 2));
        // the result screen showed both counts (no knockout, it seemed): a knockout on the
        // scoreboard counts all the same, and the winner's count goes to 0 at the battle's end
        let mut b = closed();
        b.result = Some(Outcome::Win);
        b.knockout = Some(false);
        let mut ko = win.clone();
        ko.knockout = Some(true);
        apply_late_scoreboard(&mut b, ko.clone());
        assert_eq!((b.knockout, b.our_count, b.their_count), (Some(true), Some(0), Some(40)));
        assert_eq!(b.count_timeline, [(0.0, 100, 100), (240.0, 3, 40), (250.0, 0, 40)]);
        apply_late_scoreboard(&mut b, ko);
        assert_eq!(b.count_timeline.len(), 3);
        // a knockout known at the battle's end, but not who won: the scoreboard tells, and the
        // loser's side of it is the other count
        let mut b = closed();
        b.knockout = Some(true);
        b.warnings = vec![NO_RESULT.into()];
        apply_late_scoreboard(&mut b, scoreboard(360.0, None, None, Outcome::Lose));
        assert_eq!((b.result, b.our_count, b.their_count), (Some(Outcome::Lose), Some(3), Some(0)));
        assert_eq!(b.count_timeline.last(), Some(&(250.0, 3, 0)));
        assert!(b.warnings.is_empty());
        // a result the scoreboard contradicts is said once, however many late frames come
        let mut b = closed();
        b.result = Some(Outcome::Lose);
        apply_late_scoreboard(&mut b, win.clone());
        apply_late_scoreboard(&mut b, win);
        assert_eq!(b.result, Some(Outcome::Lose));
        assert_eq!(b.warnings.iter().filter(|w| w.starts_with("勝敗がリザルト表示")).count(), 1);
    }

    fn x_lobby() -> LobbyState {
        LobbyState { x_power: Some(2100.0), rule: Some("area".into()), stages: Vec::new(), lobby: Some("xmatch".into()) }
    }

    // X battles, then a Turf War battle in the same capture: the X power, the "xmatch" and the
    // rule the X lobby showed stay with the X battles
    #[test]
    fn the_x_lobbys_state_does_not_follow_the_player_out_of_x_battles() {
        let (det, icons) = readers();
        let mut p = Pipeline::new(&det, &icons, "test", None);
        p.lobby = x_lobby();
        // an X battle, and its scoreboard says so
        play(&mut p, 100.0, 130.0, 300);
        p.sb_readings.push(scoreboard(140.0, Some("xmatch"), Some("area"), Outcome::Win));
        p.finalize(150.0, None);
        let b = &p.battles[0];
        assert_eq!((b.lobby.as_deref(), b.rule.as_deref(), b.x_power_before), (Some("xmatch"), Some("area"), Some(2100.0)));
        assert_eq!((p.lobby.x_power, p.lobby.lobby.as_deref()), (Some(2100.0), Some("xmatch")));
        // a Turf War battle from the regular lobby: nothing says so until its scoreboard...
        play(&mut p, 400.0, 430.0, 180);
        assert_eq!(p.current.as_ref().unwrap().lobby.as_deref(), Some("xmatch"));
        p.sb_readings.push(scoreboard(440.0, Some("regular"), Some("nawabari"), Outcome::Lose));
        p.finalize(450.0, None);
        let b = &p.battles[1];
        assert_eq!((b.lobby.as_deref(), b.rule.as_deref(), b.x_power_before, b.x_power_after), (Some("regular"), Some("nawabari"), None, None));
        assert_eq!(b.lobby_guess().as_deref(), Some("regular"));
        // ...and the battle after it starts with nothing of the X lobby's
        play(&mut p, 700.0, 730.0, 300);
        let c = p.current.as_ref().unwrap();
        assert_eq!((c.lobby.as_deref(), c.rule.as_deref(), c.x_power_before), (None, None, None));
    }

    // an Anarchy battle after X battles whose scoreboard names its lobby but not its rule: the
    // rule the X lobby showed is not this battle's
    #[test]
    fn a_rule_only_the_x_lobby_showed_goes_with_it() {
        let (det, icons) = readers();
        let mut p = Pipeline::new(&det, &icons, "test", None);
        p.lobby = x_lobby();
        play(&mut p, 100.0, 130.0, 300);
        assert_eq!(p.current.as_ref().unwrap().rule.as_deref(), Some("area"));
        p.sb_readings.push(scoreboard(140.0, Some("bankara_open"), None, Outcome::Win));
        p.finalize(150.0, None);
        let b = &p.battles[0];
        assert_eq!((b.lobby.as_deref(), b.rule.as_deref(), b.x_power_before), (Some("bankara_open"), None, None));
        // (a rule the battle's own scoreboard names stays)
        let mut p = Pipeline::new(&det, &icons, "test", None);
        p.lobby = x_lobby();
        play(&mut p, 100.0, 130.0, 300);
        p.sb_readings.push(scoreboard(140.0, Some("bankara_open"), Some("hoko"), Outcome::Win));
        p.finalize(150.0, None);
        assert_eq!(p.battles[0].rule.as_deref(), Some("hoko"));
    }

    // a session taken up again goes on with the X power of its last battle only when that was an
    // X battle
    #[test]
    fn a_session_taken_up_again_carries_an_x_battles_state_only() {
        let (det, icons) = readers();
        let x = Battle { finalized: true, lobby: Some("xmatch".into()), x_power_after: Some(2100.5), ..Default::default() };
        let open = Battle { finalized: true, lobby: Some("bankara_open".into()), ..Default::default() };
        let mut p = Pipeline::new(&det, &icons, "test", None);
        p.restore(vec![x.clone()]);
        assert_eq!((p.lobby.x_power, p.lobby.lobby.as_deref()), (Some(2100.5), Some("xmatch")));
        let mut p = Pipeline::new(&det, &icons, "test", None);
        p.restore(vec![x, open]);
        assert_eq!((p.lobby.x_power, p.lobby.lobby.as_deref()), (None, None));
    }

    /// The gauge read ten times a second.
    fn gauge(vals: &[u8]) -> Vec<HudReading> {
        vals.iter()
            .enumerate()
            .map(|(i, &p)| {
                let mut r = hud(i as f64 * 0.1, 200).hud;
                r.special_pct = Some(p);
                r
            })
            .collect()
    }

    fn uses(vals: &[u8], splats: &[Run], end: f64) -> usize {
        Pipeline::special_uses(&gauge(vals), splats, end).len()
    }

    // a special fired in the moment of a splat: the full gauge loses a step or two and stops with
    // the player (the drain is never seen); a splat alone leaves it full until the respawn
    #[test]
    fn a_special_fired_in_the_moment_of_a_splat_is_a_use() {
        let seq = |parts: &[(u8, usize)]| parts.iter().flat_map(|&(p, n)| std::iter::repeat(p).take(n)).collect::<Vec<u8>>();
        let splat = [(2.4, 8.4)];
        // full for two seconds, two steps, splatted at 2.4 s; the half that is left after the respawn
        assert_eq!(uses(&seq(&[(100, 20), (96, 3), (91, 61), (43, 30)]), &splat, 60.0), 1);
        // one step
        assert_eq!(uses(&seq(&[(100, 23), (96, 61), (48, 30)]), &splat, 60.0), 1);
        // splatted with the gauge full: it stands full through the replay
        assert_eq!(uses(&seq(&[(100, 84), (48, 30)]), &splat, 60.0), 0);
        // a gauge that filled in the frame of the splat and reads a step lower in the next
        assert_eq!(uses(&seq(&[(87, 10), (91, 6), (96, 7), (100, 1), (96, 60), (57, 30)]), &splat, 60.0), 0);
        // a special that runs on after its user was splatted drains on: one use, counted from the drain
        let mut on: Vec<u8> = seq(&[(100, 23)]);
        for p in [96u8, 91, 87, 83, 78, 74, 70, 65, 61, 57, 52, 48, 43, 39, 35, 30, 26, 22, 17, 13, 9, 4, 0] {
            on.extend(std::iter::repeat(p).take(8));
        }
        assert_eq!(uses(&on, &splat, 60.0), 1);
        // the same step with no splat near it is the gauge's flicker
        assert_eq!(uses(&seq(&[(100, 23), (96, 61), (100, 30)]), &[], 60.0), 0);
    }

    // the battle's end stops the gauge as a splat does
    #[test]
    fn a_special_fired_in_the_last_second_is_a_use() {
        let mut v = vec![100u8; 30];
        v.extend([96, 96, 96]);
        assert_eq!(uses(&v, &[], 3.2), 1);
        // (full to the end: none)
        assert_eq!(uses(&vec![100u8; 33], &[], 3.2), 0);
        // (splatted in the last second with the special fired: one use, not one for the splat and one for the end)
        assert_eq!(uses(&v, &[(3.0, 3.2)], 3.2), 1);
    }

    // what the gauge does while the player is splatted is no use: the part taken away at the
    // respawn in a few frames, and a gauge a step short of full that flickers to full in the replay
    #[test]
    fn the_gauge_of_a_splatted_player_fires_nothing() {
        let seq = |parts: &[(u8, usize)]| parts.iter().flat_map(|&(p, n)| std::iter::repeat(p).take(n)).collect::<Vec<u8>>();
        let splat = [(2.0, 8.0)];
        // 83 before the splat; at the respawn a frame of 100, then 96, 83 and the half
        assert_eq!(uses(&seq(&[(83, 20), (83, 58), (100, 1), (96, 1), (83, 1), (39, 30)]), &splat, 60.0), 0);
        // the same fall of a player who was not splatted (the gauge was full, then drains on) is a use
        assert_eq!(uses(&seq(&[(83, 20), (91, 20), (100, 20), (96, 3), (91, 3), (87, 3), (83, 3), (78, 3), (74, 3), (70, 3)]), &[], 60.0), 1);
        // kept whole through the splat and fired right after the respawn: a use
        let mut kept = seq(&[(96, 20), (96, 58), (100, 30)]);
        for p in [96u8, 91, 87, 83, 78, 74, 70, 65, 61] {
            kept.extend(std::iter::repeat(p).take(3));
        }
        assert_eq!(uses(&kept, &splat, 60.0), 1);
    }
}
