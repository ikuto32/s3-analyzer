//! After a battle: who decided it, from the result scoreboard (all eight players' kills with assists,
//! splats, specials and turf inked) and what decides battles at the player's level on stat.ink
//! (`s3 stats insights` writes the model as `data/models/eval/players.json`).
//!
//! The team model there is a logistic regression of the result on the two teams' differences in
//! splats and turf inked per minute (X Battles in the player's X power band). A player's part:
//! their numbers against their weapon's typical player at that level, times the model's weights;
//! the splat weight is split between the two ends of every splat (half for dying more than the
//! typical player, half for splatting more), the turf weight goes to inking more. The parts are in
//! the same points as the in-battle evaluation (`crate::evaluate::SCALE` per unit of log-odds).
//! The scoreboard shows kills and assists as one number: the kills in it are estimated with the
//! typical player's share of kills.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::battle::Battle;
use crate::evaluate::SCALE;

/// Per-minute numbers in this order (as `insights::STATS`).
pub const KILL: usize = 0;
pub const DEATH: usize = 1;
pub const SPECIAL: usize = 2;
pub const INKED: usize = 3;
pub const ASSIST: usize = 4;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PlayersRule {
    /// the team model: log-odds of team A winning = intercept + death x (A - B splats per minute)
    /// + inked x (A - B turf inked per minute)
    pub intercept: f64,
    pub death: f64,
    pub inked: f64,
    /// how often the model is right on battles it was not fitted on
    #[serde(default)]
    pub accuracy: f64,
    /// a typical player per minute (kill, death, special, inked, assist): overall and by weapon
    pub typical: [f64; 5],
    pub weapons: BTreeMap<String, [f64; 5]>,
}

/// `data/models/eval/players.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PlayersModel {
    pub version: u32,
    /// the X power band and the number of battles the model is made from
    pub band: [f32; 2],
    pub battles: usize,
    #[serde(default)]
    pub generated: String,
    pub rules: BTreeMap<String, PlayersRule>,
}

impl PlayersModel {
    pub const PATH: &'static str = "models/eval/players.json";

    pub fn load() -> Option<Self> {
        crate::config::read_data_json(Self::PATH)
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ReviewPlayer {
    /// 0 = the player's team, 1 = the enemy team
    pub team: u8,
    pub me: bool,
    /// place in the team on the scoreboard (1-4)
    pub rank: u32,
    pub weapon: Option<String>,
    /// the weapon's name in the display language
    pub weapon_name: Option<String>,
    pub kill_or_assist: Option<i32>,
    pub death: Option<i32>,
    pub special: Option<i32>,
    pub inked: Option<i32>,
    /// the typical player of the weapon at this level (of the rule when the weapon was not read)
    /// over the same time: kills with assists, splats, specials, turf inked
    pub typical: [f32; 4],
    /// points for the player's team: from splatting and being splatted, and from turf
    pub kd: f32,
    pub ink: f32,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct BattleReview {
    pub minutes: f32,
    pub players: Vec<ReviewPlayer>,
    /// the player's team's chance from the final numbers alone (splats and turf per minute)
    pub numbers_win: Option<f32>,
    /// the teams' splats and turf inked (own team first), from the scoreboard
    pub deaths: [i32; 2],
    pub inked: [i32; 2],
    /// the level the typical players are from
    pub band: [f32; 2],
    pub accuracy: f32,
}

/// The review of a finished battle with a scoreboard (None without one, or for a rule the model
/// does not have, such as Turf War).
pub fn review(b: &Battle, m: &PlayersModel) -> Option<BattleReview> {
    let sb = b.scoreboard.as_ref()?;
    let rule = m.rules.get(b.rule.as_deref()?)?;
    let (ours, theirs) = (sb.our(), sb.their());
    if ours.len() != 4 || theirs.len() != 4 || sb.me_team().is_none() {
        return None;
    }
    let minutes = (b.duration()? / 60.0).max(1.0);
    let mut players = Vec::new();
    let (mut deaths, mut inked) = ([0i32; 2], [0i32; 2]);
    for (team, rows) in [ours, theirs].into_iter().enumerate() {
        let sign = if team == 0 { 1.0 } else { -1.0 };
        for p in rows {
            let typ = p.weapon.as_deref().and_then(|w| rule.weapons.get(w)).copied().unwrap_or(rule.typical);
            let dev = |v: Option<i32>, k: usize| v.map_or(0.0, |v| v as f64 / minutes - typ[k]);
            // the kills in "kills with assists", at the typical player's share
            let ka_typ = typ[KILL] + typ[ASSIST];
            let kills = p.kill_or_assist.map(|v| (v as f64 * if ka_typ > 0.0 { typ[KILL] / ka_typ } else { 1.0 }).round() as i32);
            let kd = sign * rule.death * 0.5 * (dev(p.death, DEATH) - dev(kills, KILL)) * SCALE;
            let ink = sign * rule.inked * dev(p.inked, INKED) * SCALE;
            deaths[team] += p.death.unwrap_or(0);
            inked[team] += p.inked.unwrap_or(0);
            players.push(ReviewPlayer {
                team: team as u8,
                me: p.me,
                rank: p.rank_in_team,
                weapon: p.weapon.clone(),
                weapon_name: p.weapon.as_deref().map(|w| crate::refdata::name("weapon", w)),
                kill_or_assist: p.kill_or_assist,
                death: p.death,
                special: p.special,
                inked: p.inked,
                typical: [(ka_typ * minutes) as f32, (typ[DEATH] * minutes) as f32, (typ[SPECIAL] * minutes) as f32, (typ[INKED] * minutes) as f32],
                kd: kd as f32,
                ink: ink as f32,
            });
        }
    }
    let complete = ours.iter().chain(theirs.iter()).all(|p| p.death.is_some() && p.inked.is_some());
    let numbers_win = complete.then(|| {
        let z = rule.intercept + rule.death * (deaths[0] - deaths[1]) as f64 / minutes + rule.inked * (inked[0] - inked[1]) as f64 / minutes;
        crate::logit::sigmoid(z) as f32
    });
    Some(BattleReview { minutes: minutes as f32, players, numbers_win, deaths, inked, band: m.band, accuracy: rule.accuracy as f32 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scoreboard::{PlayerRow, ScoreboardReading};

    fn row(team: &str, rank: u32, me: bool, ka: i32, d: i32, ink: i32) -> PlayerRow {
        PlayerRow { team: team.into(), rank_in_team: rank, name: String::new(), weapon: None, weapon_score: 0.0, kill_or_assist: Some(ka), assist: None, death: Some(d), special: Some(3), inked: Some(ink), me }
    }

    #[test]
    fn more_splats_and_ink_help_their_team() {
        let mut rules = BTreeMap::new();
        // more own deaths than theirs loses, more own ink wins; typical: 1 kill, 0.25 assists, 1 death, 200 p a minute
        rules.insert("area".to_string(), PlayersRule { intercept: 0.0, death: -0.8, inked: 0.004, accuracy: 0.88, typical: [1.0, 1.0, 0.5, 200.0, 0.25], weapons: BTreeMap::new() });
        let m = PlayersModel { version: 1, band: [2000.0, 2600.0], battles: 1000, generated: String::new(), rules };
        let top = vec![row("top", 1, true, 10, 2, 1400), row("top", 2, false, 5, 5, 1000), row("top", 3, false, 5, 5, 1000), row("top", 4, false, 5, 5, 1000)];
        let bottom = vec![row("bottom", 1, false, 5, 8, 1000), row("bottom", 2, false, 5, 5, 1000), row("bottom", 3, false, 5, 5, 1000), row("bottom", 4, false, 5, 5, 1000)];
        let sb = ScoreboardReading { top, bottom, ..Default::default() };
        let b = Battle { rule: Some("area".into()), t_start: Some(0.0), t_end: Some(300.0), scoreboard: Some(sb), ..Default::default() };
        let r = review(&b, &m).unwrap();
        assert_eq!(r.players.len(), 8);
        let me = &r.players[0];
        assert!(me.me && me.team == 0);
        // 10 kills with assists and 2 deaths in 5 minutes against 6.25 and 5: credited; 1400 p against 1000
        assert!(me.kd > 0.0 && me.ink > 0.0, "{} {}", me.kd, me.ink);
        // an enemy who died 8 times helps the player's team
        let e = &r.players[4];
        assert!(e.team == 1 && e.kd > 0.0, "{}", e.kd);
        // typical player over the battle: (1 + 0.25) x 5 kills with assists
        assert!((me.typical[0] - 6.25).abs() < 1e-4);
        assert_eq!(r.deaths, [17, 23]);
        assert!(r.numbers_win.unwrap() > 0.5);
    }
}
