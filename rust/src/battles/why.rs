//! Why the player was splatted: what lay behind each death beyond the weapon that did it, from
//! what the finished battle showed — the eight icons at the top (who was alive, whose special was
//! ready, who fired it), the player's special gauge, the counts, overtime, the timer, the death
//! screen (what splatted the player and who) and the player's own icon lighting up again (the
//! respawn).
//!
//! The analysis is for the review after a battle and for streams. It runs on the finished record
//! (`analyse`, called when a battle is finalised and again when a stored battle is reviewed) and
//! never while a battle is on: telling the player during a battle what the screen does not show
//! plainly would be a tool assist.
//!
//! A death gets every reason the battle shows evidence for, each with the numbers it rests on, and
//! none it does not: a reason without a cue on screen is left out, and a death without any is
//! "unknown". A reason is given only when it was right in nine of ten deaths or more against deaths
//! labelled by watching the recordings (2026-11-14 and 2026-11-16: 280 deaths of the three test
//! recordings); one less sure is not given at all, rather than shown as a guess. The groups are the
//! player's own words for why a death happens:
//! - `ink` インク切れ: out of ink (the game's 「インク不足！」 on screen in the seconds before the
//!   splat, `crate::effects`)
//! - `stage` 水没・落下・ギミック: fell off the stage or drowned (the game shows no banner for
//!   those: told by how soon the player is back, an estimate), a stage or objective gimmick (the
//!   death banner names it)
//! - `judgement` 判断ミス: fought on while outnumbered, splatted right after respawning, took a
//!   risk in overtime while ahead
//! - `team` 味方の行動: the teammates were all splatted
//!
//! Not given (too seldom right, 2026-11-16): the teammates keeping their specials while the
//! opponents fired theirs (10 of 14), the player's special not joined by the teammates (never
//! measured), and dying with the special ready: no cause of death. A special kept for a push or to
//! join the teammates' is a plan, and one that could not have helped there is better kept: a splat
//! leaves half of the gauge for the next life. `crate::advice` tells, by the player's own special,
//! whether it could have saved the player (armour or invulnerability in time, while under fire
//! long enough to press it) or keeping it was fine.
//!
//! Each reason id has a label and a text with its numbers in the display language
//! (`refdata/advice.json`, see `crate::advice`).

use serde::{Deserialize, Serialize};

use crate::battle::Battle;
use crate::deaths::DeathRecord;
use crate::detectors::{HudReading, Side};

/// The groups, in the order the pages list them. (There is no 不意討ち, "caught off guard": no cue
/// on screen tells it. The damage overlay's first hit half a second before the splat, which it was
/// judged by, was a surprise in 11 of 41 deaths the labellers could judge (2026-11-16, 160 deaths
/// of the test recordings): mostly the player had seen the opponent and was fighting, and the
/// shots had not landed. The reticle's target mark and the opponents' health bars, which tell a
/// player engaged, leave too many fights out: with them read perfectly it would have been 11 of
/// 20.)
pub const GROUPS: [&str; 4] = ["ink", "stage", "judgement", "team"];

/// Every reason the analysis gives (each has a label `why.<id>` and a text `why.<id>.text`).
pub const REASON_IDS: [&str; 9] = [
    "ink_out",
    "fell",
    "drowned",
    "rainmaker_burst",
    "rainmaker_barrier",
    "outnumbered",
    "just_respawned",
    "overtime_lead",
    "alone",
];

/// Seconds from the splat until the own icon is lit again after a fall (4.5 s in the game data) and
/// after drowning (6.0 s): the icon lights at most about a second after control (7.5 s splats light
/// at 7.5-8.5 s).
pub const FELL_BACK: (f64, f64) = (4.3, 5.2);
pub const DROWNED_BACK: (f64, f64) = (5.8, 6.7);

/// The low-ink warning counts from this match on (`crate::effects::low_ink`, 0-100: the warning's
/// frames score 82-97, others 53 or less), when shown in the `INK_WINDOW` seconds before the splat.
pub const LOW_INK_ON: u8 = 70;
pub const INK_WINDOW: f64 = 4.0;

/// The 「やられた!」 signal the player sent counts from this match on (`crate::effects::ouch_signal`,
/// 0-100: the deaths that showed the text score 49-99, those without it 46 and less).
pub const OUCH_ON: u8 = 48;

/// The damage overlay counts from this strength on (`crate::effects::hurt`, 0-100; calm frames of
/// the test recordings stay at 3 or under), and keeps counting down to half of it.
pub const HURT_ON: u8 = 8;

/// Seconds from a splat until the own icon is lit again in the usual case, the respawn when nothing
/// showed it (7.5 s to control in the game data; the icons of the test recordings light 7.5 to 8.5 s
/// after the splat in 672 of 832 deaths).
pub const RESPAWN_USUAL: f64 = 8.0;
/// Outnumbered at least this long before the death: time enough to see the icons and pull back.
pub const OUTNUMBERED_SECS: f64 = 3.0;
/// Splatted within this many seconds of being back in control after a respawn (the test recordings:
/// half of the lives after a respawn last 20 s or more, one in five 10 s or less).
pub const JUST_RESPAWNED_SECS: f64 = 10.0;
/// One reason behind a death: its id (`outnumbered`, ...), its group and the numbers it rests on
/// (by name, as the text's placeholders use them). `label` and `text` are filled in the display
/// language by `crate::advice::render_reason`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Reason {
    pub id: String,
    pub group: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub facts: Vec<(String, f64)>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
}

impl Reason {
    fn new(id: &str, group: &str, facts: &[(&str, f64)]) -> Reason {
        Reason { id: id.into(), group: group.into(), facts: facts.iter().map(|(k, v)| (k.to_string(), *v)).collect(), ..Default::default() }
    }

    pub fn fact(&self, name: &str) -> Option<f64> {
        self.facts.iter().find(|(k, _)| k == name).map(|(_, v)| *v)
    }
}

/// What the battle showed around one death: the facts the reasons are judged from (each None when
/// the battle did not show it).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Facts {
    /// seconds from the splat until the player was back in control (the own icon lit again)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub respawn: Option<f32>,
    /// seconds the player had been alive: since the respawn before, or since GO
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub life: Option<f32>,
    /// the life began at a respawn (not at GO)
    #[serde(default)]
    pub after_respawn: bool,
    /// teammates (0-3) and opponents (0-4) alive just before the splat
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allies: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enemies: Option<u8>,
    /// seconds the own team had had fewer players alive than the enemy, up to the splat
    #[serde(default)]
    pub outnumbered: f32,
    /// seconds the player's special had been ready, up to the splat (0: not ready)
    #[serde(default)]
    pub special_full: f32,
    /// the battle was in overtime; which team led on the count; seconds left on the clock
    #[serde(default)]
    pub overtime: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead: Option<Side>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timer: Option<u32>,
    /// the splatter (death screen) was still alive 1-4 s after the splat
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub killer_alive: Option<bool>,
    /// the player splatted an opponent from 1 s before to 2 s after the death (a trade)
    #[serde(default)]
    pub traded: bool,
    /// the player's kills in this life
    #[serde(default)]
    pub kills: u8,
    /// seconds the damage overlay had been on at the splat: how long the player was under fire (0:
    /// none before the splat itself; None: not measured). The overlay comes late on light damage,
    /// so this is at most the time under fire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit: Option<f32>,
    /// seconds before the splat that the low-ink warning was last on screen (within `INK_WINDOW`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ink_warned: Option<f32>,
    /// seconds after the splat that the player's 「やられた!」 signal first showed on the player's own
    /// screen (Up on the D-pad while splatted tells the teammates); None: not sent before the
    /// player was back
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<f32>,
    /// Quick Respawn could have shortened this respawn: an earlier death in the battle by an
    /// opponent (not a fall or drowning) and no kill of the player's since (game data)
    #[serde(default)]
    pub quick_respawn_possible: bool,
}

/// The analysis of one death (kept on the death record).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DeathWhy {
    pub reasons: Vec<Reason>,
    pub facts: Facts,
    /// pieces of advice and knowledge for this death (filled by `crate::advice`)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub advice: Vec<crate::advice::Advice>,
}

impl DeathWhy {
    /// Nothing the battle showed explains this death.
    pub fn unknown(&self) -> bool {
        self.reasons.is_empty()
    }

    pub fn has(&self, id: &str) -> bool {
        self.reasons.iter().any(|r| r.id == id)
    }

    pub fn in_group(&self, group: &str) -> bool {
        self.reasons.iter().any(|r| r.group == group)
    }
}

// ---------------------------------------------------------------------- reading the battle

/// The reading just before `t` with the battle HUD (at most `back` seconds before).
fn reading_before(b: &Battle, t: f64, back: f64) -> Option<&HudReading> {
    b.readings.iter().rev().find(|r| r.timer.is_some() && r.t <= t && r.t >= t - back)
}

/// The own icon's slot among the own team's icons.
fn my_slot(b: &Battle) -> Option<usize> {
    b.my_slot.filter(|s| *s < 4)
}

/// When the player was back in control after the splat at `t`: the first reading at least 2.5 s
/// later (no respawn is quicker: Quick Respawn's least is 3.5 s) that shows the own icon lit again,
/// once a reading after the splat showed it dark. None when the icons did not show it (the map was
/// open until then, or the own icon is not known).
pub fn respawn_at(b: &Battle, d: &DeathRecord) -> Option<f64> {
    let slot = my_slot(b)?;
    let mut seen_dark = false;
    for r in b.readings.iter().filter(|r| r.timer.is_some() && r.t > d.t + 0.3 && r.t <= d.t + 20.0) {
        if !r.alive_l[slot] {
            seen_dark = true;
        } else if seen_dark && r.t >= d.t + 2.5 {
            return Some(r.t);
        }
    }
    None
}

/// When the player was back after a death: the analysis' respawn (the own icon lit again), else the
/// end of the splat label when it lasted like a respawn (the label comes back with the kill camera's
/// end when the respawn is still seconds away: 2.5 s), else the usual respawn.
pub fn back_at(d: &DeathRecord) -> f64 {
    if let Some(r) = d.why.as_ref().and_then(|w| w.facts.respawn) {
        return d.t + r as f64;
    }
    match d.t_respawn {
        Some(e) if e - d.t >= 6.0 => e,
        _ => d.t + RESPAWN_USUAL,
    }
}

/// Seconds `pred` held on the readings up to `t` (walking back from the last reading before it,
/// not before `from`): 0 when it did not hold at the last reading.
fn held_for(b: &Battle, t: f64, from: f64, pred: impl Fn(&HudReading) -> bool) -> f64 {
    let mut since: Option<f64> = None;
    let mut last: Option<f64> = None;
    for r in b.readings.iter().rev().filter(|r| r.timer.is_some() && r.t <= t) {
        if r.t < from {
            break;
        }
        if last.is_none() {
            last = Some(r.t);
        }
        if !pred(r) {
            break;
        }
        since = Some(r.t);
    }
    match (since, last) {
        (Some(s), Some(_)) => (t - s).max(0.0),
        _ => 0.0,
    }
}

/// The facts of one death. `prev_back`: when the player was back in control after the death
/// before (None: this is the first life, from GO).
pub fn facts(b: &Battle, d: &DeathRecord, prev_back: Option<f64>) -> Facts {
    let t = d.t;
    let mut f = Facts::default();
    let life_from = prev_back.or(b.t_start);
    f.after_respawn = prev_back.is_some();
    f.life = life_from.map(|s| (t - s).max(0.0) as f32);
    f.respawn = respawn_at(b, d).map(|r| (r - t) as f32);
    let me = my_slot(b);
    let just_before = t - 0.3;
    if let Some(r) = reading_before(b, just_before, 3.0) {
        let allies = (0..4).filter(|&i| Some(i) != me && r.alive_l[i]).count() as u8;
        f.allies = Some(if me.is_some() { allies } else { allies.saturating_sub(1) });
        f.enemies = Some(r.alive_count_r() as u8);
        f.overtime = r.overtime;
        f.lead = r.lead;
        f.timer = r.timer;
    }
    // how long the own team had been short of players (counting the player, alive until the splat)
    let from = life_from.unwrap_or(t - 60.0).max(t - 60.0);
    f.outnumbered = held_for(b, just_before, from, |r| {
        let ours = 1 + (0..4).filter(|&i| Some(i) != me && r.alive_l[i]).count();
        let ours = if me.is_some() { ours } else { r.alive_count_l() };
        ours < r.alive_count_r()
    }) as f32;
    f.special_full = held_for(b, t - 0.2, from, |r| r.special_ready || r.special_pct == Some(100)) as f32;
    // the splatter afterwards: alive in most readings 1-4 s after the splat
    if let Some(k) = d.killer.map(|k| k as usize).filter(|k| *k < 4) {
        let rs: Vec<bool> = b.readings.iter().filter(|r| r.timer.is_some() && r.t >= t + 1.0 && r.t <= t + 4.0).map(|r| r.alive_r[k]).collect();
        if !rs.is_empty() {
            f.killer_alive = Some(rs.iter().filter(|a| **a).count() * 2 > rs.len());
        }
    }
    f.traded = b.events.iter().any(|e| e.kind == "kill" && e.t >= t - 1.0 && e.t <= t + 2.0);
    if let Some(s) = life_from {
        f.kills = b.events.iter().filter(|e| e.kind == "kill" && e.t >= s && e.t <= t + 0.5).count().min(255) as u8;
    }
    f.hit = hit_time(b, t, life_from.unwrap_or(t - 60.0)).map(|h| h as f32);
    // the signal, from the splat until the player was back (or the usual respawn)
    let back = f.respawn.map_or(t + RESPAWN_USUAL + 1.0, |r| t + r as f64);
    f.signal = b
        .readings
        .iter()
        .filter(|r| r.t > t && r.t <= back)
        .find(|r| r.ouch.map_or(false, |v| v >= OUCH_ON))
        .map(|r| ((r.t - t) * 10.0).round() as f32 / 10.0);
    f.ink_warned = b
        .readings
        .iter()
        .filter(|r| r.t <= t + 0.05 && r.t >= t - INK_WINDOW && r.t >= life_from.unwrap_or(f64::NEG_INFINITY))
        .filter(|r| r.low_ink.map_or(false, |v| v >= LOW_INK_ON))
        .map(|r| ((t - r.t).max(0.0) * 10.0).round() as f32 / 10.0)
        .last();
    f
}

/// How long the damage overlay was on before the splat at `t`, in seconds. The overlay is on from
/// `HURT_ON`, stays on down to half of it, and a reading or two without it (0.3 s) does not end it.
/// None when the readings just before the splat do not have the measure.
fn hit_time(b: &Battle, t: f64, life_from: f64) -> Option<f64> {
    let rs: Vec<(f64, u8)> = b.readings.iter().filter(|r| r.timer.is_some() && r.t <= t + 0.05 && r.t >= life_from).filter_map(|r| r.hurt.map(|h| (r.t, h))).collect();
    // measured right before the splat (the last reading at most 0.6 s before it)
    rs.last().filter(|(rt, _)| t - rt <= 0.6)?;
    let on = |h: u8| h >= HURT_ON;
    // the overlay just before the splat: the latest reading with it in the last 0.6 s
    let Some(end) = rs.iter().rposition(|(rt, h)| on(*h) && t - rt <= 0.6) else {
        return Some(0.0);
    };
    let mut start = end;
    let mut i = end;
    while i > 0 {
        i -= 1;
        let (rt, h) = rs[i];
        if h >= HURT_ON / 2 {
            start = i;
        } else if rs[start].0 - rt > 0.3 {
            break;
        }
    }
    Some((t - rs[start].0).max(0.0))
}

/// The reasons the facts and the death screen give for one death.
pub fn reasons(d: &DeathRecord, f: &Facts) -> Vec<Reason> {
    let mut out = Vec::new();
    // out of ink: the game said so (「インク不足！」) in the seconds before the splat
    if let Some(s) = f.ink_warned {
        out.push(Reason::new("ink_out", "ink", &[("secs", s as f64)]));
    }
    // a fall or drowning: the game shows no splatter's banner for them (no such text exists in the
    // game's data) and brings the player back sooner, 4.5 s after a fall and 6 s after drowning
    // (7.5 s after a splat), unless Quick Respawn shortened a splat's respawn
    if d.cause.is_none() && d.cause_text.is_none() && !f.quick_respawn_possible {
        if let Some(r) = f.respawn.map(|r| r as f64) {
            if (FELL_BACK.0..=FELL_BACK.1).contains(&r) {
                out.push(Reason::new("fell", "stage", &[("secs", (r * 10.0).round() / 10.0)]));
            } else if (DROWNED_BACK.0..=DROWNED_BACK.1).contains(&r) {
                out.push(Reason::new("drowned", "stage", &[("secs", (r * 10.0).round() / 10.0)]));
            }
        }
    }
    // the banner names a gimmick
    if let Some(c) = &d.cause {
        match c.name.as_str() {
            "ガチホコの爆発" => out.push(Reason::new("rainmaker_burst", "stage", &[])),
            "ガチホコのバリア" => out.push(Reason::new("rainmaker_barrier", "stage", &[])),
            _ => {}
        }
    }
    // judgement
    if f.outnumbered as f64 >= OUTNUMBERED_SECS {
        if let (Some(a), Some(e)) = (f.allies, f.enemies) {
            out.push(Reason::new("outnumbered", "judgement", &[("ours", a as f64 + 1.0), ("theirs", e as f64), ("secs", f.outnumbered as f64)]));
        }
    }
    if f.after_respawn {
        if let Some(l) = f.life.filter(|l| (*l as f64) <= JUST_RESPAWNED_SECS) {
            out.push(Reason::new("just_respawned", "judgement", &[("secs", l as f64)]));
        }
    }
    if f.overtime && f.lead == Some(Side::Our) {
        out.push(Reason::new("overtime_lead", "judgement", &[]));
    }
    // the team
    if f.allies == Some(0) {
        out.push(Reason::new("alone", "team", &[("theirs", f.enemies.unwrap_or(0) as f64)]));
    }
    out
}

/// Analyse every death of a finished battle: the facts, the reasons, and the advice for each
/// (stored on the death records, `DeathRecord::why`). Battles without HUD readings (a file saved
/// without them) keep what an earlier analysis found.
pub fn analyse(b: &mut Battle) {
    if b.readings.is_empty() {
        return;
    }
    let mut order: Vec<usize> = (0..b.deaths.len()).collect();
    order.sort_by(|&x, &y| b.deaths[x].t.total_cmp(&b.deaths[y].t));
    let mut prev_back: Option<f64> = None;
    // the death before: when, and whether an opponent did it (not a fall or drowning)
    let mut prev: Option<(f64, bool)> = None;
    let mut out: Vec<(usize, DeathWhy)> = Vec::new();
    for i in order {
        let d = &b.deaths[i];
        let mut f = facts(b, d, prev_back);
        f.quick_respawn_possible = prev.map_or(false, |(pt, by_enemy)| by_enemy && !b.events.iter().any(|e| e.kind == "kill" && e.t > pt + 0.5 && e.t < d.t));
        let reasons = reasons(d, &f);
        prev = Some((d.t, !reasons.iter().any(|r| r.id == "fell" || r.id == "drowned")));
        let w = DeathWhy { reasons, facts: f, advice: Vec::new() };
        prev_back = Some(back_at(&DeathRecord { t: d.t, t_respawn: d.t_respawn, why: Some(w.clone()), ..Default::default() }));
        out.push((i, w));
    }
    for (i, w) in out {
        b.deaths[i].why = Some(w);
    }
    crate::advice::attach(b);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battle::BattleEvent;

    /// A reading at `t`: own team `l` and enemy `r` alive flags, the special gauge.
    fn reading(t: f64, l: [bool; 4], r: [bool; 4], sp: u8) -> HudReading {
        serde_json::from_value(serde_json::json!({
            "t": t, "timer": 200, "alive_l": l, "alive_r": r,
            "special": sp as f64 / 100.0, "special_ready": sp >= 100, "special_white": 0.0,
            "special_pct": sp, "lead": "Our",
        }))
        .unwrap()
    }

    fn event(t: f64, kind: &str, detail: &str) -> BattleEvent {
        BattleEvent { t, kind: kind.into(), detail: detail.into() }
    }

    /// A battle from 0 to 300 s, the player in slot 1, readings 10 a second from `f(t)`.
    fn battle(f: impl Fn(f64) -> HudReading) -> Battle {
        let mut b = Battle { t_start: Some(0.0), t_end: Some(300.0), my_slot: Some(1), ..Default::default() };
        for i in 0..3000 {
            b.readings.push(f(i as f64 * 0.1));
        }
        b
    }

    const ALL: [bool; 4] = [true; 4];

    #[test]
    fn outnumbered_with_the_special_ready_and_alone() {
        // the player splatted at 100: from 94 the three teammates were down (1 against 4) and the
        // gauge full from 90; back at 107.6 (own icon lit again)
        let mut b = battle(|t| {
            let me_dark = (100.0..107.6).contains(&t);
            let l = if (94.0..110.0).contains(&t) { [false, !me_dark, false, false] } else { [true, !me_dark, true, true] };
            reading(t, l, ALL, if (90.0..100.0).contains(&t) { 100 } else { 40 })
        });
        b.deaths = vec![DeathRecord { t: 100.0, t_respawn: Some(102.5), ..Default::default() }];
        analyse(&mut b);
        let w = b.deaths[0].why.as_ref().unwrap();
        assert!((w.facts.respawn.unwrap() - 7.6).abs() < 0.11, "{:?}", w.facts);
        assert_eq!((w.facts.allies, w.facts.enemies), (Some(0), Some(4)));
        let out = w.reasons.iter().find(|r| r.id == "outnumbered").unwrap();
        assert!((out.fact("secs").unwrap() - 5.7).abs() < 0.11, "{out:?}");
        // (the special ready for 9.8 s is a fact, no reason)
        assert!((w.facts.special_full - 9.8).abs() < 0.11, "{:?}", w.facts);
        assert_eq!(w.reasons.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["outnumbered", "alone"]);
        assert!(w.has("alone"));
        assert!(!w.has("just_respawned"), "the first life began at GO");
    }

    #[test]
    fn splatted_soon_after_a_respawn() {
        // first death at 50 (back at 58.0), second at 66: 8 s after the respawn. The player fired
        // the special at 62; teammate 0 had theirs ready from 55 to 70 and never fired: no reason
        // is given for that (the teammates' specials are not)
        let mut b = battle(|t| {
            let me = !((50.0..58.0).contains(&t) || t >= 66.0 && t < 74.0);
            reading(t, [true, me, true, true], ALL, 30)
        });
        b.deaths = vec![DeathRecord { t: 50.0, ..Default::default() }, DeathRecord { t: 66.0, ..Default::default() }];
        b.events.push(event(62.0, "special_used", "held 1s"));
        b.sp_ready_runs_l[0] = vec![(55.0, 70.0)];
        analyse(&mut b);
        let w = b.deaths[1].why.as_ref().unwrap();
        assert!((w.facts.life.unwrap() - 8.0).abs() < 0.11, "{:?}", w.facts);
        assert_eq!(w.reasons.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["just_respawned"]);
        assert!(!b.deaths[0].why.as_ref().unwrap().has("just_respawned"));
    }

    #[test]
    fn a_fall_is_a_quick_respawn_without_a_splatter_unless_quick_respawn_explains_it() {
        // deaths at 100 (back at 104.6: a fall's 4.5 s, no banner) and at 150 (back at 154.6 too,
        // but an opponent splatted the player at 120 with no kill since: Quick Respawn could do it)
        let dark = |t: f64| (100.0..104.6).contains(&t) || (120.0..128.0).contains(&t) || (150.0..154.6).contains(&t);
        let mut b = battle(|t| reading(t, [true, !dark(t), true, true], ALL, 30));
        b.deaths = vec![
            DeathRecord { t: 100.0, ..Default::default() },
            DeathRecord { t: 120.0, cause_text: Some("スプラシューター で".into()), ..Default::default() },
            DeathRecord { t: 150.0, ..Default::default() },
        ];
        analyse(&mut b);
        let w = |i: usize| b.deaths[i].why.clone().unwrap();
        assert!(w(0).has("fell"), "{:?}", w(0));
        assert!(w(2).facts.quick_respawn_possible && !w(2).has("fell"), "{:?}", w(2));
        // a kill after the splat at 120: Quick Respawn is off again
        b.events.push(BattleEvent { t: 135.0, kind: "kill".into(), detail: "#1".into() });
        analyse(&mut b);
        assert!(b.deaths[2].why.as_ref().unwrap().has("fell"));
    }

    #[test]
    fn nothing_on_screen_means_unknown() {
        let mut b = battle(|t| reading(t, [true, !(100.0..107.5).contains(&t), true, true], ALL, 30));
        b.deaths = vec![DeathRecord { t: 100.0, ..Default::default() }];
        analyse(&mut b);
        assert!(b.deaths[0].why.as_ref().unwrap().unknown());
    }
}
