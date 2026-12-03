//! A battle in lives: from the battle's start or a respawn to a death or the battle's end. What
//! each life was: how long it lasted, the player's kills and specials in it, how the numbers stood
//! (more, fewer or as many of the own team alive as of the enemy's), and the death that ended it
//! (the pages show its splatter and weapon from the battle's deaths).

use crate::battle::Battle;
use serde::Serialize;

// (a life after a death starts when the player was back: `crate::why::back_at`)

/// One life: video seconds of its start and end, the death that ended it (its index in the
/// battle's deaths; none: the battle ended), the player's kills and specials in it, and the shares
/// of its readings with the own team ahead, behind or even in players alive.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Life {
    pub start: f64,
    pub end: f64,
    pub death: Option<usize>,
    pub kills: usize,
    pub specials: usize,
    pub ahead: f32,
    pub behind: f32,
    pub even: f32,
    /// what the review shows under the life: what was notable in it (`crate::advice::life_notes`),
    /// then why the death that ended it happened and the advice for it
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub advice: Vec<crate::advice::Advice>,
}

/// The battle's lives, in order.
pub fn of(b: &Battle) -> Vec<Life> {
    let Some(t0) = b.t_start else { return Vec::new() };
    let t_end = b.t_end.or_else(|| b.readings.last().map(|r| r.t)).unwrap_or(t0).max(t0);
    let mut order: Vec<usize> = (0..b.deaths.len()).filter(|&i| b.deaths[i].t >= t0 && b.deaths[i].t <= t_end + 1.0).collect();
    order.sort_by(|&x, &y| b.deaths[x].t.total_cmp(&b.deaths[y].t));
    let mut out = Vec::new();
    let mut start = t0;
    for i in order {
        let d = &b.deaths[i];
        // (a death read before the respawn of the one before it: the same life cannot end twice)
        if d.t < start {
            continue;
        }
        out.push(life(b, start, d.t, Some(i)));
        start = crate::why::back_at(d);
    }
    // the last life: from the last respawn to the battle's end (none when the battle ended while
    // the player waited to respawn)
    if start < t_end - 1.0 {
        out.push(life(b, start, t_end, None));
    }
    out
}

fn life(b: &Battle, start: f64, end: f64, death: Option<usize>) -> Life {
    let within = |t: f64| t >= start && t <= end + 0.5;
    let kills = b.events.iter().filter(|e| e.kind == "kill" && within(e.t)).count();
    let specials = b.events.iter().filter(|e| e.kind == "special_used" && within(e.t)).count();
    let (mut ahead, mut behind, mut even) = (0usize, 0usize, 0usize);
    for r in b.readings.iter().filter(|r| r.t >= start && r.t <= end) {
        let (o, e) = (r.alive_count_l(), r.alive_count_r());
        if o > e {
            ahead += 1;
        } else if o < e {
            behind += 1;
        } else {
            even += 1;
        }
    }
    let n = (ahead + behind + even).max(1) as f32;
    let share = |k: usize| ((k as f32 / n) * 100.0).round() / 100.0;
    let mut advice = crate::advice::life_notes(b, start, end, kills, share(behind));
    if let Some(d) = death.and_then(|i| b.deaths.get(i)) {
        advice.extend(crate::advice::death_items(d));
    }
    Life { start: (start * 100.0).round() / 100.0, end: (end * 100.0).round() / 100.0, death, kills, specials, ahead: share(ahead), behind: share(behind), even: share(even), advice }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battle::BattleEvent;
    use crate::deaths::DeathRecord;
    use crate::detectors::HudReading;

    fn reading(t: f64, ours: usize, theirs: usize) -> HudReading {
        let alive = |n: usize| (0..4).map(|i| i < n).collect::<Vec<bool>>();
        serde_json::from_value(serde_json::json!({
            "t": t, "alive_l": alive(ours), "alive_r": alive(theirs),
            "icon_dark_l": [0.0, 0.0, 0.0, 0.0], "icon_dark_r": [0.0, 0.0, 0.0, 0.0],
            "special": 0.0, "special_ready": false, "special_white": 0.0, "overtime": false,
            "sp_ready_l": [0.0, 0.0, 0.0, 0.0], "sp_ready_r": [0.0, 0.0, 0.0, 0.0],
        }))
        .unwrap()
    }
    fn event(t: f64, kind: &str) -> BattleEvent {
        BattleEvent { t, kind: kind.into(), detail: String::new() }
    }

    #[test]
    fn a_battle_is_cut_at_its_deaths_and_respawns() {
        let mut b = Battle { t_start: Some(10.0), t_end: Some(310.0), ..Default::default() };
        // ahead until 60, behind from 60 to 100, even after
        for i in 0..300 {
            let t = 10.0 + i as f64;
            b.readings.push(if t < 60.0 { reading(t, 4, 3) } else if t < 100.0 { reading(t, 2, 4) } else { reading(t, 4, 4) });
        }
        b.deaths = vec![
            DeathRecord { t: 100.0, t_respawn: Some(108.5), ..Default::default() },
            // the respawn of the second death was not seen
            DeathRecord { t: 200.0, ..Default::default() },
        ];
        b.events = vec![event(30.0, "kill"), event(55.0, "kill"), event(70.0, "special_used"), event(150.0, "kill"), event(250.0, "special_used")];
        let l = of(&b);
        assert_eq!(l.len(), 3);
        assert_eq!((l[0].start, l[0].end, l[0].death, l[0].kills, l[0].specials), (10.0, 100.0, Some(0), 2, 1));
        assert!((l[0].ahead - 0.56).abs() < 0.02 && (l[0].behind - 0.44).abs() < 0.02, "{:?}", l[0]);
        assert_eq!((l[1].start, l[1].end, l[1].death, l[1].kills), (108.5, 200.0, Some(1), 1));
        assert_eq!(l[1].even, 1.0);
        // from the respawn the battle did not show (8 s later) to the end
        assert_eq!((l[2].start, l[2].end, l[2].death, l[2].specials), (208.0, 310.0, None, 1));
    }

    #[test]
    fn a_battle_that_ends_while_the_player_waits_has_no_last_life() {
        let b = Battle { t_start: Some(0.0), t_end: Some(100.0), deaths: vec![DeathRecord { t: 97.0, ..Default::default() }], ..Default::default() };
        let l = of(&b);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].death, Some(0));
        assert!(of(&Battle::default()).is_empty());
    }
}
