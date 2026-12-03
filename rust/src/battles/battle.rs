//! Battle record extracted from a capture, with per-battle situation metrics.

use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};

use crate::detectors::{HudReading, Outcome, Side};
use crate::refdata;
use crate::scoreboard::{PlayerRow, ScoreboardReading};

pub type Run = (f64, f64);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct BattleEvent {
    pub t: f64,
    pub kind: String,
    #[serde(default)]
    pub detail: String,
}

/// Slot 0-7 of an "l2" / "r1 held 3s" special event detail.
pub fn sp_slot(detail: &str) -> Option<usize> {
    let mut c = detail.chars();
    let side = c.next()?;
    let k = c.next()?.to_digit(10)? as usize;
    if k > 3 {
        return None;
    }
    match side {
        'l' => Some(k),
        'r' => Some(4 + k),
        _ => None,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Battle {
    pub index: usize,
    #[serde(default)]
    pub source: String,
    pub t_intro: Option<f64>,
    pub t_start: Option<f64>,
    pub t_end: Option<f64>,
    pub t_result: Option<f64>,
    pub t_scoreboard: Option<f64>,
    pub clock_start: Option<NaiveDateTime>,
    pub clock_end: Option<NaiveDateTime>,
    pub lobby: Option<String>,
    pub rule: Option<String>,
    pub stage: Option<String>,
    pub result: Option<Outcome>,
    pub knockout: Option<bool>,
    pub our_count: Option<i32>,
    pub their_count: Option<i32>,
    pub judge_our: Option<i32>,
    pub judge_their: Option<i32>,
    pub judge_ko: Option<Side>,
    pub x_power_before: Option<f64>,
    pub x_power_after: Option<f64>,
    pub scoreboard: Option<ScoreboardReading>,
    #[serde(default)]
    pub readings: Vec<HudReading>,
    #[serde(default)]
    pub events: Vec<BattleEvent>,
    #[serde(default)]
    pub my_deaths: usize,
    #[serde(default)]
    pub my_kills: usize,
    pub my_slot: Option<usize>,
    #[serde(default)]
    pub slot_deaths_l: [usize; 4],
    #[serde(default)]
    pub slot_deaths_r: [usize; 4],
    #[serde(default)]
    pub dead_runs_l: [Vec<Run>; 4],
    #[serde(default)]
    pub dead_runs_r: [Vec<Run>; 4],
    #[serde(default)]
    pub death_segments: Vec<Run>,
    #[serde(default)]
    pub specials_used: usize,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub finalized: bool,
    /// the player's position on the stage drawing while alive (see [`crate::position`])
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub positions: Vec<crate::position::types::PosSample>,
    /// index of the player's team spawn among the drawing's spawns (data/stage/stages.json)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_spawn: Option<u8>,
    /// every death with its place, cause and situation (see [`crate::deaths`])
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deaths: Vec<crate::deaths::DeathRecord>,
    /// count timeline (seconds from the start, ours, theirs), smoothed; kept when readings are dropped
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub count_timeline: Vec<(f32, i32, i32)>,
    /// every player's special from the HUD icons (the icon glows while the gauge is full): ready
    /// periods per slot, own team then enemy team, and how often each fired it / lost it to a splat
    #[serde(default, skip_serializing_if = "runs_empty")]
    pub sp_ready_runs_l: [Vec<Run>; 4],
    #[serde(default, skip_serializing_if = "runs_empty")]
    pub sp_ready_runs_r: [Vec<Run>; 4],
    #[serde(default)]
    pub sp_used_l: [usize; 4],
    #[serde(default)]
    pub sp_used_r: [usize; 4],
    #[serde(default)]
    pub sp_lost_l: [usize; 4],
    #[serde(default)]
    pub sp_lost_r: [usize; 4],
    /// the teams' ink colours (RGB), own team then enemy team, measured on the HUD icons
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_colors: Option<[[u8; 3]; 2]>,
    /// every player's weapon and gear read on the map, the death screens and the gear panel after
    /// the battle (see [`crate::gear`])
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gear: Option<crate::gear::BattleGear>,
    /// every player by their icon: splats and specials during the battle, the scoreboard's row
    /// after it (see [`crate::players`])
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub players: Vec<crate::players::BattlePlayer>,
    /// the awards the lobby's result panel showed after the battle, top to bottom (keys of
    /// `refdata/award.json`); empty when the panel was not read
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub awards: Vec<String>,
    /// the X Match or Anarchy (Series) challenge after this battle, from the lobby's challenge
    /// panel: the wins and losses so far, this battle's included
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenge: Option<crate::detectors::ChallengeMarks>,
    /// Turf War: each team's share of the turf on the result screen (own team, other team)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turf_percent: Option<[f32; 2]>,
    /// the money before and after the battle (the lobby's panel after it rolls from one to the other)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cash: Option<[u32; 2]>,
    /// the rank (ランク) before and after the battle, from the same panel
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<[u32; 2]>,
    /// while the battle is on: the icons at the top are being read (their references are made)
    #[serde(skip)]
    pub icons_read: bool,
}

fn runs_empty(r: &[Vec<Run>; 4]) -> bool {
    r.iter().all(|v| v.is_empty())
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Metrics {
    pub samples: usize,
    pub duration: Option<f64>,
    pub my_deaths: usize,
    pub my_kills: usize,
    pub specials_used: usize,
    pub lead_frac: Option<f64>,
    pub behind_frac: Option<f64>,
    pub alive_adv_frac: Option<f64>,
    pub alive_disadv_frac: Option<f64>,
    pub penalty_frac: Option<f64>,
    pub avg_alive_ours: Option<f64>,
    pub avg_alive_theirs: Option<f64>,
    pub special_ready_frac: Option<f64>,
    pub wipes_for: usize,
    pub wipes_against: usize,
    pub death_times: Vec<i64>,
    pub early_deaths: usize,
    pub late_deaths: usize,
    pub special_hold_times: Vec<f64>,
}

impl Battle {
    /// The battle without its HUD readings, as `clone()` and clearing them gives it, but without
    /// copying them first: they are most of a battle (3,000 and more readings). A field added to
    /// `Battle` has to be named here (the pattern lists them all).
    pub fn without_readings(&self) -> Battle {
        let Battle {
            index,
            source,
            t_intro,
            t_start,
            t_end,
            t_result,
            t_scoreboard,
            clock_start,
            clock_end,
            lobby,
            rule,
            stage,
            result,
            knockout,
            our_count,
            their_count,
            judge_our,
            judge_their,
            judge_ko,
            x_power_before,
            x_power_after,
            scoreboard,
            readings: _,
            events,
            my_deaths,
            my_kills,
            my_slot,
            slot_deaths_l,
            slot_deaths_r,
            dead_runs_l,
            dead_runs_r,
            death_segments,
            specials_used,
            warnings,
            finalized,
            positions,
            own_spawn,
            deaths,
            count_timeline,
            sp_ready_runs_l,
            sp_ready_runs_r,
            sp_used_l,
            sp_used_r,
            sp_lost_l,
            sp_lost_r,
            team_colors,
            gear,
            players,
            awards,
            challenge,
            turf_percent,
            cash,
            level,
            icons_read,
        } = self;
        Battle {
            index: *index,
            source: source.clone(),
            t_intro: *t_intro,
            t_start: *t_start,
            t_end: *t_end,
            t_result: *t_result,
            t_scoreboard: *t_scoreboard,
            clock_start: *clock_start,
            clock_end: *clock_end,
            lobby: lobby.clone(),
            rule: rule.clone(),
            stage: stage.clone(),
            result: *result,
            knockout: *knockout,
            our_count: *our_count,
            their_count: *their_count,
            judge_our: *judge_our,
            judge_their: *judge_their,
            judge_ko: *judge_ko,
            x_power_before: *x_power_before,
            x_power_after: *x_power_after,
            scoreboard: scoreboard.clone(),
            readings: Vec::new(),
            events: events.clone(),
            my_deaths: *my_deaths,
            my_kills: *my_kills,
            my_slot: *my_slot,
            slot_deaths_l: *slot_deaths_l,
            slot_deaths_r: *slot_deaths_r,
            dead_runs_l: dead_runs_l.clone(),
            dead_runs_r: dead_runs_r.clone(),
            death_segments: death_segments.clone(),
            specials_used: *specials_used,
            warnings: warnings.clone(),
            finalized: *finalized,
            positions: positions.clone(),
            own_spawn: *own_spawn,
            deaths: deaths.clone(),
            count_timeline: count_timeline.clone(),
            sp_ready_runs_l: sp_ready_runs_l.clone(),
            sp_ready_runs_r: sp_ready_runs_r.clone(),
            sp_used_l: *sp_used_l,
            sp_used_r: *sp_used_r,
            sp_lost_l: *sp_lost_l,
            sp_lost_r: *sp_lost_r,
            team_colors: *team_colors,
            gear: gear.clone(),
            players: players.clone(),
            awards: awards.clone(),
            challenge: *challenge,
            turf_percent: *turf_percent,
            cash: *cash,
            level: *level,
            icons_read: *icons_read,
        }
    }

    pub fn duration(&self) -> Option<f64> {
        match (self.t_start, self.t_end) {
            (Some(s), Some(e)) => Some((e - s).max(0.0)),
            _ => None,
        }
    }

    pub fn me(&self) -> Option<&PlayerRow> {
        self.scoreboard.as_ref().and_then(|s| s.me())
    }

    pub fn our_players(&self) -> &[PlayerRow] {
        self.scoreboard.as_ref().map(|s| s.our()).unwrap_or(&[])
    }

    pub fn their_players(&self) -> &[PlayerRow] {
        self.scoreboard.as_ref().map(|s| s.their()).unwrap_or(&[])
    }

    /// Scores reached (0..100) in stat.ink's convention; a knockout is 100 for the winner, 0 for the loser.
    pub fn final_scores(&self) -> (Option<i32>, Option<i32>) {
        match (self.knockout, self.result) {
            (Some(true), Some(Outcome::Win)) => return (Some(100), Some(0)),
            (Some(true), Some(Outcome::Lose)) => return (Some(0), Some(100)),
            _ => {}
        }
        let ours = self.judge_our.or_else(|| self.our_count.map(|c| (100 - c).clamp(0, 100)));
        let theirs = self.judge_their.or_else(|| self.their_count.map(|c| (100 - c).clamp(0, 100)));
        (ours, theirs)
    }

    /// The length of the battle's clock in seconds (`clock_length`), by its rule and lobby.
    pub fn clock_length(&self) -> u32 {
        clock_length(self.rule.as_deref(), self.lobby.as_deref())
    }

    /// The battle's start (`t_start`: the moment its clock shows its full length) from its first
    /// HUD reading, for a clock of `length` seconds: the clock showed `timer` then, so the battle
    /// had been on for `length - timer`. Taken at the first HUD frame with the rule known then,
    /// and again when the rule is final: a battle whose rule only its scoreboard names was timed
    /// as a 5:00 one.
    pub fn retime_start(&mut self, length: u32) {
        if let Some((t, timer)) = self.readings.first().and_then(|r| r.timer.map(|v| (r.t, v))) {
            self.t_start = Some(start_by_clock(t, timer, length));
        }
    }

    /// The result is on screen (of a battle still open): its WIN!/LOSE... banner was read and no
    /// battle frame has come since. A banner read by mistake in the middle of a battle is followed
    /// by the battle's HUD again; then the battle goes on, and nothing that ends with the result
    /// has ended.
    pub fn result_shown(&self) -> bool {
        self.t_result.is_some_and(|r| self.t_end.map_or(true, |e| e <= r))
    }

    /// Not an X battle for certain: its scoreboard named another lobby, or its rule is one X
    /// battles are not played in (Turf War, Tricolor).
    pub fn not_xmatch(&self) -> bool {
        self.lobby.as_deref().is_some_and(|l| l != "xmatch") || matches!(self.rule.as_deref(), Some("nawabari") | Some("tricolor"))
    }

    /// The battle's lobby once its own screens have been read: `scoreboard` is the lobby its
    /// scoreboard names (None: not read, or no scoreboard), `rule_read` whether its intro or its
    /// scoreboard named its rule. A battle starts with what the last X lobby showed (its X power,
    /// its rule, "xmatch"): right for the X battles that follow that lobby, wrong for whatever is
    /// played after them. The scoreboard's lobby is the battle's; and a battle that is not an X
    /// battle (`not_xmatch`) keeps nothing of the X lobby's: no X power, no "xmatch", and no rule
    /// that only that lobby gave it. Returns whether it was such a battle (the X lobby's state is
    /// then out of date).
    pub fn settle_lobby(&mut self, scoreboard: Option<&str>, rule_read: bool) -> bool {
        if let Some(l) = scoreboard {
            self.lobby = Some(l.to_string());
        }
        if !self.not_xmatch() {
            return false;
        }
        if self.lobby.as_deref() == Some("xmatch") {
            self.lobby = None;
        }
        self.x_power_before = None;
        self.x_power_after = None;
        if !rule_read {
            self.rule = None;
        }
        true
    }

    /// An X battle for all its screens say (its lobby, or its X power, and a rule X battles have).
    pub fn is_xmatch(&self) -> bool {
        self.lobby_guess().as_deref() == Some("xmatch") && !self.not_xmatch()
    }

    /// Lobby type, inferred from an X power reading when the lobby screen was not seen.
    pub fn lobby_guess(&self) -> Option<String> {
        if self.lobby.is_some() {
            return self.lobby.clone();
        }
        if self.x_power_before.is_some() || self.x_power_after.is_some() {
            return Some("xmatch".into());
        }
        None
    }

    pub fn label(&self) -> String {
        let rule = self.rule.as_deref().map(|r| refdata::name("rule", r)).unwrap_or_else(|| "?".into());
        let stage = self.stage.as_deref().map(|s| refdata::name("stage", s)).unwrap_or_else(|| "?".into());
        let res = match self.result {
            Some(Outcome::Win) => "WIN",
            Some(Outcome::Lose) => "LOSE",
            None => "?",
        };
        let (o, t) = self.final_scores();
        let score = if self.knockout == Some(true) {
            "KO".to_string()
        } else if let (Some(o), Some(t)) = (o, t) {
            format!("{o}-{t}")
        } else {
            String::new()
        };
        format!("{rule} {stage} {res} {score}").trim().to_string()
    }

    pub fn metrics(&self) -> Metrics {
        let rs: Vec<&HudReading> = self.readings.iter().filter(|r| r.timer.is_some()).collect();
        let n = rs.len();
        let mut m = Metrics {
            samples: n,
            duration: self.duration(),
            my_deaths: self.my_deaths,
            my_kills: self.my_kills,
            specials_used: self.specials_used,
            ..Default::default()
        };
        if n > 0 {
            let nf = n as f64;
            m.lead_frac = Some(rs.iter().filter(|r| r.lead == Some(Side::Our)).count() as f64 / nf);
            m.behind_frac = Some(rs.iter().filter(|r| r.lead == Some(Side::Their)).count() as f64 / nf);
            m.alive_adv_frac = Some(rs.iter().filter(|r| r.alive_count_l() > r.alive_count_r()).count() as f64 / nf);
            m.alive_disadv_frac = Some(rs.iter().filter(|r| r.alive_count_l() < r.alive_count_r()).count() as f64 / nf);
            m.penalty_frac = Some(rs.iter().filter(|r| r.penalty_l.unwrap_or(0) > 0).count() as f64 / nf);
            m.avg_alive_ours = Some(rs.iter().map(|r| r.alive_count_l() as f64).sum::<f64>() / nf);
            m.avg_alive_theirs = Some(rs.iter().map(|r| r.alive_count_r() as f64).sum::<f64>() / nf);
            m.special_ready_frac = Some(rs.iter().filter(|r| r.special_ready).count() as f64 / nf);
        }
        m.wipes_for = self.events.iter().filter(|e| e.kind == "enemy_wipe").count();
        m.wipes_against = self.events.iter().filter(|e| e.kind == "team_wipe").count();
        let deaths: Vec<f64> = self.events.iter().filter(|e| e.kind == "death").map(|e| e.t).collect();
        if let Some(s) = self.t_start {
            m.death_times = deaths.iter().map(|t| (t - s).round() as i64).collect();
            m.early_deaths = deaths.iter().filter(|t| *t - s <= 60.0).count();
            if let Some(e) = self.t_end {
                m.late_deaths = deaths.iter().filter(|t| e - *t <= 60.0).count();
            }
        }
        m.special_hold_times = self.events.iter().filter(|e| e.kind == "special_used").map(|e| held_seconds(&e.detail)).collect();
        m
    }
}

pub fn held_seconds(detail: &str) -> f64 {
    detail.split("held").nth(1).and_then(|s| s.trim().trim_end_matches('s').parse::<f64>().ok()).unwrap_or(0.0)
}

/// Merge runs separated by short gaps and drop very short ones.
pub fn merge_runs(runs: &[Run], gap: f64, min_len: f64) -> Vec<Run> {
    let mut sorted: Vec<Run> = runs.to_vec();
    sorted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut out: Vec<Run> = Vec::new();
    for (s, e) in sorted {
        if let Some(last) = out.last_mut() {
            if s - last.1 <= gap {
                last.1 = last.1.max(e);
                continue;
            }
        }
        out.push((s, e));
    }
    out.into_iter().filter(|(s, e)| e - s >= min_len).collect()
}

/// JSON document written by `analyze`/`live`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BattleFile {
    pub version: String,
    pub source: String,
    pub created: String,
    pub battles: Vec<Battle>,
}

impl BattleFile {
    pub fn new(source: &str, battles: Vec<Battle>) -> Self {
        BattleFile {
            version: env!("CARGO_PKG_VERSION").to_string(),
            source: source.to_string(),
            created: chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string(),
            battles,
        }
    }

    pub fn save(&self, path: &std::path::Path, include_readings: bool) -> anyhow::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let doc = if include_readings {
            serde_json::to_string_pretty(self)?
        } else {
            // (copies that never held the readings: `Battle::without_readings`)
            let slim: Vec<Battle> = self.battles.iter().map(Battle::without_readings).collect();
            serde_json::to_string_pretty(&BattleFileRef { version: &self.version, source: &self.source, created: self.created.clone(), battles: &slim })?
        };
        std::fs::write(path, doc)?;
        Ok(())
    }

    /// Drop every battle's per-frame HUD readings (large; only needed to build a review again).
    pub fn strip_readings(&mut self) {
        for b in &mut self.battles {
            b.readings.clear();
        }
    }

    pub fn load(path: &std::path::Path) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(path)?;
        Ok(serde_json::from_str(&text)?)
    }
}

/// A `BattleFile` of battles that stay where they are: written, it is the file a `BattleFile`
/// holding a copy of them gives, byte for byte (the same fields in the same order), without the
/// copy. A session's battles with their readings are tens of megabytes.
#[derive(Serialize)]
pub struct BattleFileRef<'a> {
    pub version: &'a str,
    pub source: &'a str,
    pub created: String,
    pub battles: &'a [Battle],
}

impl<'a> BattleFileRef<'a> {
    /// As `BattleFile::new`: this build's version, made now.
    pub fn new(source: &'a str, battles: &'a [Battle]) -> Self {
        BattleFileRef { version: env!("CARGO_PKG_VERSION"), source, created: chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string(), battles }
    }
}

/// The length of a battle's clock in seconds: 3:00 in Turf War and Tricolor, 5:00 in the ranked
/// rules. Without a rule the lobby tells where it can (a Regular or Splatfest battle is one of the
/// two 3:00 rules); otherwise the clock is taken for a 5:00 one.
pub fn clock_length(rule: Option<&str>, lobby: Option<&str>) -> u32 {
    match rule {
        Some("nawabari") | Some("tricolor") => 180,
        Some(_) => 300,
        None if matches!(lobby, Some("regular") | Some("splatfest_open") | Some("splatfest_challenge")) => 180,
        None => 300,
    }
}

/// When a battle whose clock of `length` seconds shows `timer` at `t` started: `length - timer`
/// seconds before. A clock that shows more than `length` is not one of that length (a 3:00 rule
/// read for a battle whose clock shows 4:10): it is taken for a 5:00 one, as every clock was.
pub fn start_by_clock(t: f64, timer: u32, length: u32) -> f64 {
    let length = if timer > length { 300 } else { length };
    t - (length as i64 - timer as i64) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_merge_and_filter() {
        let r = merge_runs(&[(1.0, 3.0), (3.5, 6.0), (10.0, 10.5), (12.0, 15.0)], 1.0, 1.5);
        assert_eq!(r, vec![(1.0, 6.0), (12.0, 15.0)]);
    }

    #[test]
    fn knockout_scores() {
        let mut b = Battle { knockout: Some(true), result: Some(Outcome::Lose), ..Default::default() };
        assert_eq!(b.final_scores(), (Some(0), Some(100)));
        b.knockout = Some(false);
        b.judge_our = Some(81);
        b.judge_their = Some(98);
        assert_eq!(b.final_scores(), (Some(81), Some(98)));
        assert_eq!(held_seconds("held 37s"), 37.0);
    }

    /// A battle with something in every field (fields of one type hold different values) and two
    /// HUD readings.
    fn full_battle() -> Battle {
        let reading: HudReading = serde_json::from_value(serde_json::json!({
            "t": 20.0, "timer": 293, "alive_l": [true, true, false, true], "alive_r": [true, true, true, true],
            "special": 0.5, "special_ready": false, "special_white": 0.0, "count_l": 100, "count_r": 96,
            "special_pct": 50, "count_l_raw": 100, "count_r_raw": 96, "team_l": [200, 60, 30], "team_r": [30, 200, 240], "hurt": 0,
        }))
        .unwrap();
        let clock = |s: i64| chrono::DateTime::from_timestamp(s, 0).map(|d| d.naive_utc());
        let mut b = Battle {
            index: 3,
            source: "clip.mp4".into(),
            t_intro: Some(1.0),
            t_start: Some(13.0),
            t_end: Some(313.0),
            t_result: Some(320.0),
            t_scoreboard: Some(330.0),
            clock_start: clock(1_700_000_000),
            clock_end: clock(1_700_000_312),
            lobby: Some("xmatch".into()),
            rule: Some("area".into()),
            stage: Some("yunohana".into()),
            result: Some(Outcome::Win),
            knockout: Some(false),
            our_count: Some(12),
            their_count: Some(40),
            judge_our: Some(88),
            judge_their: Some(60),
            judge_ko: Some(Side::Our),
            x_power_before: Some(2100.5),
            x_power_after: Some(2112.0),
            scoreboard: Some(ScoreboardReading { t: 331.0, count_text: "88".into(), ..Default::default() }),
            readings: vec![reading.clone(), reading],
            events: vec![BattleEvent { t: 20.0, kind: "kill".into(), detail: "#1 x".into() }],
            my_deaths: 4,
            my_kills: 7,
            my_slot: Some(2),
            slot_deaths_l: [1, 2, 4, 0],
            slot_deaths_r: [3, 3, 1, 2],
            death_segments: vec![(30.0, 37.5)],
            specials_used: 3,
            warnings: vec!["w".into()],
            finalized: true,
            positions: vec![crate::position::types::PosSample { t: 25.0, x: 100.0, y: 200.0, heading: 90.0, inliers: 40 }],
            own_spawn: Some(1),
            deaths: vec![crate::deaths::DeathRecord { t: 30.0, ..Default::default() }],
            count_timeline: vec![(1.0, 100, 98)],
            sp_used_l: [1, 0, 3, 2],
            sp_used_r: [0, 1, 1, 1],
            sp_lost_l: [0, 1, 0, 0],
            sp_lost_r: [1, 0, 0, 0],
            team_colors: Some([[1, 2, 3], [4, 5, 6]]),
            gear: Some(Default::default()),
            players: vec![crate::players::BattlePlayer { slot: 1, deaths: 2, ..Default::default() }],
            icons_read: true,
            ..Default::default()
        };
        b.dead_runs_l[2] = vec![(30.0, 37.5)];
        b.dead_runs_r[0] = vec![(40.0, 47.0)];
        b.sp_ready_runs_l[1] = vec![(50.0, 60.0)];
        b.sp_ready_runs_r[3] = vec![(55.0, 58.0)];
        b
    }

    // the copy without readings is the clone with its readings cleared, every field in its place
    #[test]
    fn the_copy_without_readings_is_the_clone_without_them() {
        let b = full_battle();
        let mut plain = b.clone();
        plain.readings.clear();
        let c = b.without_readings();
        assert_eq!(serde_json::to_string(&c).unwrap(), serde_json::to_string(&plain).unwrap());
        // (not in the file: `icons_read`)
        assert!(c.icons_read && c.readings.is_empty() && b.readings.len() == 2);
    }

    // written from where they are, battles give the file that a file holding a copy of them gives,
    // byte for byte: with their readings, and without them (as `save` writes it)
    #[test]
    fn a_file_of_borrowed_battles_is_the_file_of_their_copy() {
        let f = BattleFile { version: "1.2.3".into(), source: "clip.mp4".into(), created: "2026-11-15T12:00:00".into(), battles: vec![full_battle(), Battle { index: 2, ..Default::default() }] };
        let borrowed = |battles: &[Battle]| (serde_json::to_vec(&BattleFileRef { version: &f.version, source: &f.source, created: f.created.clone(), battles }).unwrap(), serde_json::to_string_pretty(&BattleFileRef { version: &f.version, source: &f.source, created: f.created.clone(), battles }).unwrap());
        let owned = |f: &BattleFile| (serde_json::to_vec(f).unwrap(), serde_json::to_string_pretty(f).unwrap());
        assert_eq!(borrowed(&f.battles), owned(&f));
        let mut stripped = f.clone();
        stripped.strip_readings();
        let slim: Vec<Battle> = f.battles.iter().map(Battle::without_readings).collect();
        assert_eq!(borrowed(&slim), owned(&stripped));
        assert!(owned(&f).0.len() > owned(&stripped).0.len());
        let made = BattleFileRef::new("live", &f.battles);
        assert_eq!((made.version, made.created.len()), (env!("CARGO_PKG_VERSION"), 19));
    }

    /// What keeping a live session costs, the way it was and the way it is: 30 battles of 3,000
    /// readings. `cargo test --release --lib session_save_cost -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn session_save_cost() {
        let one = full_battle();
        let battles: Vec<Battle> = (0..30)
            .map(|i| {
                let mut b = one.clone();
                b.index = i + 1;
                b.readings = (0..3000).map(|k| HudReading { t: k as f64 * 0.1, ..one.readings[0].clone() }).collect();
                b
            })
            .collect();
        let wins = |bs: &[Battle]| bs.iter().filter(|b| b.result == Some(Outcome::Win)).count();
        // a copy of the session, its JSON, and the JSON parsed again for the summary's numbers
        let t0 = std::time::Instant::now();
        let bytes = serde_json::to_vec(&BattleFile::new("live", battles.clone())).unwrap();
        let back: BattleFile = serde_json::from_slice(&bytes).unwrap();
        let was = (t0.elapsed().as_secs_f64() * 1e3, wins(&back.battles));
        // the JSON written from the battles where they are, the numbers taken from them
        let t1 = std::time::Instant::now();
        let bytes2 = serde_json::to_vec(&BattleFileRef::new("live", &battles)).unwrap();
        let is = (t1.elapsed().as_secs_f64() * 1e3, wins(&battles));
        assert_eq!((bytes.len(), was.1), (bytes2.len(), is.1));
        eprintln!("a session of 30 battles, {:.1} MB of JSON: copied, written and parsed again {:.0} ms; written where it is {:.0} ms", bytes.len() as f64 / 1e6, was.0, is.0);
    }

    #[test]
    fn the_clock_is_three_minutes_in_turf_war_and_tricolor() {
        for (rule, lobby, length) in [
            (Some("nawabari"), None, 180),
            (Some("tricolor"), Some("splatfest_open"), 180),
            (Some("area"), None, 300),
            (Some("hoko"), Some("xmatch"), 300),
            // (the rule wins over a lobby that would say otherwise)
            (Some("asari"), Some("regular"), 300),
            // no rule read: the lobby tells where it settles it
            (None, Some("regular"), 180),
            (None, Some("splatfest_challenge"), 180),
            (None, Some("bankara_open"), 300),
            (None, Some("event"), 300),
            (None, Some("private"), 300),
            (None, None, 300),
        ] {
            assert_eq!(clock_length(rule, lobby), length, "{rule:?} {lobby:?}");
        }
        // the start from the first reading: 80 seconds into a 3:00 clock that shows 1:40
        let mut b = full_battle();
        b.readings[0].t = 1000.0;
        b.readings[0].timer = Some(100);
        b.retime_start(180);
        assert_eq!(b.t_start, Some(920.0));
        b.retime_start(300);
        assert_eq!(b.t_start, Some(800.0));
        // a clock that shows more than three minutes is no 3:00 clock, whatever rule was read
        assert_eq!(start_by_clock(1000.0, 250, 180), 950.0);
        assert_eq!(start_by_clock(1000.0, 180, 180), 1000.0);
        assert_eq!(start_by_clock(1000.0, 300, 300), 1000.0);
    }

    // what the X lobby gave a battle goes when the battle's own screens say it is not an X battle
    #[test]
    fn a_battle_keeps_the_x_lobbys_state_only_as_an_x_battle() {
        let from_x = || Battle { lobby: Some("xmatch".into()), rule: Some("area".into()), x_power_before: Some(2100.0), ..Default::default() };
        let state = |b: &Battle| (b.lobby.clone(), b.rule.clone(), b.x_power_before, b.x_power_after);
        let (x, area) = (Some("xmatch".to_string()), Some("area".to_string()));
        // an X battle: as it was
        let mut b = from_x();
        assert!(!b.settle_lobby(Some("xmatch"), true));
        assert_eq!(state(&b), (x.clone(), area.clone(), Some(2100.0), None));
        // the scoreboard's header not read: still taken for an X battle
        let mut b = from_x();
        assert!(!b.settle_lobby(None, false));
        assert_eq!(state(&b), (x.clone(), area.clone(), Some(2100.0), None));
        // the scoreboard names another lobby; the rule was read from the battle's own screens
        let mut b = from_x();
        b.rule = Some("hoko".into());
        b.x_power_after = Some(2110.0);
        assert!(b.settle_lobby(Some("bankara_open"), true));
        assert_eq!(state(&b), (Some("bankara_open".into()), Some("hoko".into()), None, None));
        // ... or the rule was only what the X lobby showed
        let mut b = from_x();
        assert!(b.settle_lobby(Some("bankara_open"), false));
        assert_eq!(state(&b), (Some("bankara_open".into()), None, None, None));
        // Turf War is never an X battle, whatever lobby it is (its header not read here)
        let mut b = from_x();
        b.rule = Some("nawabari".into());
        assert!(b.settle_lobby(None, true));
        assert_eq!(state(&b), (None, Some("nawabari".into()), None, None));
        assert_eq!(b.lobby_guess(), None);
        // a battle that carried nothing takes its scoreboard's lobby, as before
        let mut b = Battle::default();
        assert!(!b.settle_lobby(Some("xmatch"), true));
        assert_eq!(b.lobby, x);
    }
}

/// The X power of a session's X battles, rule by rule. A rule's X power changes only when a
/// challenge of that rule ends, and the battle that ends one shows the result panel: the power
/// before it, rolling to the power after it (`Battle::x_power_before` / `x_power_after` of that
/// battle, read there). Every other X battle of the rule between two such battles was played at
/// the power the later one started from (or, after the last one, at the power the earlier one
/// ended with), and has no power after it (stat.ink: only the battle that ends a challenge has
/// one). Battles with no such battle of their rule in the session keep what the lobby showed.
/// Returns the indices of the battles changed.
pub fn settle_x_power(battles: &mut [Battle]) -> Vec<usize> {
    let ends: Vec<usize> = (0..battles.len())
        .filter(|&i| {
            let b = &battles[i];
            b.is_xmatch() && b.rule.is_some() && b.challenge.is_some_and(|c| c.done) && b.x_power_before.is_some()
        })
        .collect();
    let mut changed = Vec::new();
    for i in 0..battles.len() {
        let b = &battles[i];
        if !b.is_xmatch() || ends.contains(&i) {
            continue;
        }
        let Some(rule) = b.rule.clone() else { continue };
        let of_rule = |j: &usize| battles[*j].rule.as_deref() == Some(rule.as_str());
        let next = ends.iter().copied().filter(of_rule).find(|&j| j > i);
        let prev = ends.iter().copied().filter(of_rule).rev().find(|&j| j < i);
        let power = match (next, prev) {
            (Some(n), _) => battles[n].x_power_before,
            (None, Some(p)) => battles[p].x_power_after,
            (None, None) => continue,
        };
        let Some(power) = power else { continue };
        let b = &mut battles[i];
        if b.x_power_before != Some(power) || b.x_power_after.is_some() {
            b.x_power_before = Some(power);
            b.x_power_after = None;
            changed.push(i);
        }
    }
    changed
}

#[cfg(test)]
mod x_power_tests {
    use super::*;
    use crate::detectors::ChallengeMarks;

    fn x(rule: &str, before: Option<f64>, after: Option<f64>, done: Option<(u8, u8)>) -> Battle {
        Battle {
            lobby: Some("xmatch".into()),
            rule: Some(rule.into()),
            x_power_before: before,
            x_power_after: after,
            challenge: done.map(|(wins, losses)| ChallengeMarks { wins, losses, loss_slots: 0, done: true }),
            ..Default::default()
        }
    }

    // the battles of a challenge were played at the power its last battle started from; the
    // battles after a challenge's end at the power it ended with; another rule keeps its own
    #[test]
    fn a_rules_power_comes_from_its_challenges_end() {
        let mut bs = vec![
            x("area", Some(2549.8), Some(2549.8), None), // the lobby's number, misread
            x("area", Some(2548.8), None, None),
            x("area", Some(2548.8), Some(2563.8), Some((3, 1))),
            x("area", Some(2570.0), None, None),
            x("hoko", Some(2400.0), None, None),
        ];
        let changed = settle_x_power(&mut bs);
        assert_eq!(changed, vec![0, 3]);
        let got: Vec<(Option<f64>, Option<f64>)> = bs.iter().map(|b| (b.x_power_before, b.x_power_after)).collect();
        assert_eq!(got, vec![(Some(2548.8), None), (Some(2548.8), None), (Some(2548.8), Some(2563.8)), (Some(2563.8), None), (Some(2400.0), None)]);
    }
}
