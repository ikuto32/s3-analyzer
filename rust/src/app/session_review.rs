//! The review of an analysed recording for the review page (`rust/web/app/review.html`): every
//! battle as the dashboard's review view shows it (`web::BattleDetail`: counts, splatted periods,
//! deaths and their places, kills, specials, gear, the scoreboard review), plus the evaluation once
//! a second, so the page can show the win chance and its factors at the moment the video is at.
//!
//! The evaluation is rebuilt from the analysis' HUD readings exactly as the live page makes it: the
//! readings as the page had them (`evaluate::replay_readings`: the raw count reads through the live
//! count track) through the same `Tracker`, which reads nothing but the readings. Every moment gets
//! the value, the win chance and the factors the live page showed at it.

use serde::Serialize;

use crate::battle::{Battle, BattleFile};
use crate::detectors::Outcome;
use crate::evaluate::{self, EvalModel, Evaluation, Tracker};
use crate::review::{self, PlayersModel};
use crate::stagemap::StageMaps;
use crate::web::{BattleDetail, BattleView};

#[derive(Clone, Debug, Serialize)]
pub struct ReviewBattle {
    #[serde(flatten)]
    pub detail: BattleDetail,
    /// the intro, the result screen and the scoreboard (video seconds)
    pub t_intro: Option<f64>,
    pub t_result: Option<f64>,
    pub t_scoreboard: Option<f64>,
    /// the evaluation once a second (`state.elapsed`: seconds since GO), the curve's points
    pub moments: Vec<Evaluation>,
    /// the player's position on the stage drawing: (video seconds, x, y, heading in degrees), at
    /// most two a second
    pub track: Vec<[f32; 4]>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SessionReview {
    pub battles: Vec<ReviewBattle>,
    /// the battles as the session table lists them (with the win chance's range)
    pub history: Vec<BattleView>,
    /// the analysis kept the HUD readings: the evaluation is known at every moment
    pub has_eval: bool,
}

/// One battle's review: the detail, the evaluation curve, its big moves and the moments.
pub fn battle(b: &Battle, maps: &StageMaps, model: Option<&EvalModel>, players: Option<&PlayersModel>) -> ReviewBattle {
    let mut d = BattleDetail::from(b, maps);
    let mut moments = Vec::new();
    if let (Some(m), Some(_)) = (model, b.t_start.filter(|_| !b.readings.is_empty())) {
        let mut tr = Tracker::default();
        let rule = b.rule.as_deref();
        let end = b.t_end.unwrap_or(f64::INFINITY) + 0.5;
        let mut last: Option<Evaluation> = None;
        for r in &evaluate::replay_readings(b, rule) {
            if r.t > end {
                break;
            }
            let n = tr.history.len();
            if let Some(e) = tr.evaluate(m, b.index, b.t_start, rule, r).cloned() {
                // one a second, as the curve
                if tr.history.len() > n {
                    moments.push(e.clone());
                }
                last = Some(e);
            }
        }
        if !tr.history.is_empty() {
            let lo = tr.history.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
            let hi = tr.history.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max);
            d.view.win_range = Some([lo, hi]);
            tr.finish(b.result.map(|r| r == Outcome::Win));
            d.eval = tr.history.clone();
            d.swings = tr.swings.clone();
            if let (Some(e), Some(l)) = (last.as_ref(), moments.last()) {
                if e.t > l.t {
                    moments.push(e.clone());
                }
            }
            d.eval_now = last;
        }
    }
    d.review = players.and_then(|p| review::review(b, p));
    // (the texts in the page's language, whichever the battle's record was written in)
    d.show();
    let mut track: Vec<[f32; 4]> = Vec::new();
    for p in &b.positions {
        if track.last().map_or(true, |l| p.t as f32 - l[0] >= 0.5) {
            track.push([p.t as f32, p.x, p.y, p.heading]);
        }
    }
    ReviewBattle { detail: d, t_intro: b.t_intro, t_result: b.t_result, t_scoreboard: b.t_scoreboard, moments, track }
}

/// The whole recording's review (in the current display language, `crate::lang`).
pub fn build(bf: &BattleFile, maps: &StageMaps, model: Option<&EvalModel>, players: Option<&PlayersModel>) -> SessionReview {
    let battles: Vec<ReviewBattle> = bf.battles.iter().filter(|b| b.t_start.is_some()).map(|b| battle(b, maps, model, players)).collect();
    let history = battles.iter().map(|x| x.detail.view.clone()).collect();
    // (the splat log's summary is each battle's own: `detail.death_summary`)
    let has_eval = model.is_some() && bf.battles.iter().any(|b| !b.readings.is_empty());
    SessionReview { battles, history, has_eval }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_battle_without_readings_still_has_its_detail() {
        let mut b = Battle { index: 3, rule: Some("area".into()), stage: Some("yunohana".into()), t_start: Some(100.0), t_end: Some(400.0), result: Some(Outcome::Win), ..Default::default() };
        b.events.push(crate::battle::BattleEvent { t: 150.0, kind: "kill".into(), detail: String::new() });
        let r = battle(&b, &StageMaps::default(), None, None);
        assert_eq!(r.detail.view.index, 3);
        assert_eq!(r.detail.kills.len(), 1);
        assert!(r.moments.is_empty() && r.detail.eval.is_empty());
    }
}
