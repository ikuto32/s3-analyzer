//! Every player of a battle, by their icon at the top of the screen: what the battle showed of them
//! while it was on, and their row of the result scoreboard when it was shown.
//!
//! During the battle the screen tells, for all eight players: their splats and their specials (the
//! icon's X and glow, `crate::lamps`). Kills are another matter: the kill feed ("〇〇をたおした!")
//! shows only the player's own kills, and nothing on screen tells who splatted a teammate's or an
//! opponent's victim. What can still be told:
//! - each team's kills: the other team's splats (falling or drowning included: the game counts
//!   them as splats, and nobody gets a kill for them);
//! - which opponent the player splatted: the feed's bar comes up with that opponent's X (and the
//!   feed names the victim);
//! - which opponent splatted the player: the death screen shows the splatter's weapon and gear
//!   (`crate::deaths`, `crate::gear::killer`), and while the player waits to respawn the map
//!   lights up that opponent's row.
//! After the battle the scoreboard has everyone's kills and assists (together, assists apart),
//! splats and specials. Its rows are sorted by rank, not in the icons' order: they are matched to
//! the icons by weapon (the map shows each icon's weapon, `crate::lamps::map_row_slot`).

use serde::{Deserialize, Serialize};

use crate::battle::Battle;
use crate::scoreboard::PlayerRow;

/// One player of a battle.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BattlePlayer {
    /// the icon at the top: 0-3 the player's team left to right, 4-7 the other team
    pub slot: u8,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub me: bool,
    /// the weapon (stat.ink key) the map showed for this player, else the one of the scoreboard
    /// row matched to the icon (the player's own row, a team's last row)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weapon: Option<String>,
    /// during the battle: splats, specials fired and specials lost to a splat. For the player: the
    /// splat label and the special gauge (surer than the icon); for the others: their icon.
    pub deaths: u32,
    pub specials: u32,
    #[serde(default)]
    pub specials_lost: u32,
    /// during the battle, the player only: kills (the kill feed)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kills: Option<u32>,
    /// during the battle, opponents only: how often the player splatted them, and they the player
    #[serde(default, skip_serializing_if = "is_zero")]
    pub splatted_by_me: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub splatted_me: u32,
    /// after the battle: this player's row of the result scoreboard (None: not shown, or not told
    /// apart from another row)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<PlayerRow>,
}

fn is_zero(v: &u32) -> bool {
    *v == 0
}

/// Seconds between an opponent's splat (their icon's X) and the player's kill bar for it.
const KILL_SPLAT: f64 = 1.5;

/// The battle's players (empty when no icon was read). While the battle is on: the counts so far,
/// and no icon is the player's until one went down with the player.
pub fn build(b: &Battle) -> Vec<BattlePlayer> {
    let has_icons = b.icons_read
        || b.dead_runs_l.iter().chain(b.dead_runs_r.iter()).any(|r| !r.is_empty())
        || b.sp_ready_runs_l.iter().chain(b.sp_ready_runs_r.iter()).any(|r| !r.is_empty())
        || b.slot_deaths_l.iter().chain(b.slot_deaths_r.iter()).any(|d| *d > 0);
    if !has_icons {
        return Vec::new();
    }
    let me = b.my_slot.map(|m| m.min(3));
    // each icon's weapon from the map's rows (the teammates' rows are placed by the player's icon)
    let mut weapons: [Option<String>; 8] = Default::default();
    if let Some(g) = &b.gear {
        for (row, p) in g.players.iter().enumerate().take(8) {
            if p.seen > 0 && (row >= 4 || me.is_some()) {
                weapons[crate::lamps::map_row_slot(row, me.unwrap_or(0))] = p.weapon.clone();
            }
        }
    }
    let by_me = kills_on_opponents(b);
    let mut out = Vec::with_capacity(8);
    for slot in 0..8 {
        let (i, ours) = (slot % 4, slot < 4);
        let (deaths, used, lost) = if ours {
            (b.slot_deaths_l[i], b.sp_used_l[i], b.sp_lost_l[i])
        } else {
            (b.slot_deaths_r[i], b.sp_used_r[i], b.sp_lost_r[i])
        };
        let is_me = ours && me == Some(i);
        let mut p = BattlePlayer {
            slot: slot as u8,
            me: is_me,
            weapon: weapons[slot].clone(),
            deaths: deaths as u32,
            specials: used as u32,
            specials_lost: lost as u32,
            ..Default::default()
        };
        if is_me {
            // (during the battle the splats so far are its "death" events; the count is final when
            // the battle closes)
            p.deaths = if b.finalized { b.my_deaths as u32 } else { b.events.iter().filter(|e| e.kind == "death").count() as u32 };
            p.specials = b.specials_used as u32;
            p.kills = Some(b.my_kills as u32);
        }
        if !ours {
            p.splatted_me = b.deaths.iter().filter(|d| d.killer == Some(i as u8)).count() as u32;
            p.splatted_by_me = by_me[i];
        }
        out.push(p);
    }
    attach_results(b, &mut out);
    out
}

/// How often the player splatted each opponent: each kill bar goes to the opponent whose X came up
/// nearest to it (from KILL_SPLAT before the bar to half a second after), each X to one kill at
/// most (an opponent splatted by a teammate in the same moment is not the player's).
fn kills_on_opponents(b: &Battle) -> [u32; 4] {
    let kills: Vec<f64> = b.events.iter().filter(|e| e.kind == "kill").map(|e| e.t).collect();
    // when each opponent's splats began: the icon's runs once the battle is closed, its splats so
    // far before
    let starts: Vec<Vec<f64>> = (0..4)
        .map(|i| {
            let runs = &b.dead_runs_r[i];
            if runs.is_empty() {
                let tag = format!("r{i}");
                b.events.iter().filter(|e| e.kind == "splat" && e.detail == tag).map(|e| e.t).collect()
            } else {
                runs.iter().map(|r| r.0).collect()
            }
        })
        .collect();
    let mut pairs: Vec<(f64, usize, usize, usize)> = Vec::new();
    for (ki, &k) in kills.iter().enumerate() {
        for (o, ss) in starts.iter().enumerate() {
            for (si, &s) in ss.iter().enumerate() {
                if s >= k - KILL_SPLAT && s <= k + 0.5 {
                    pairs.push(((s - k).abs(), ki, o, si));
                }
            }
        }
    }
    pairs.sort_by(|a, c| a.0.total_cmp(&c.0));
    let mut kill_used = vec![false; kills.len()];
    let mut splat_used: Vec<Vec<bool>> = starts.iter().map(|s| vec![false; s.len()]).collect();
    let mut by_me = [0u32; 4];
    for (_, ki, o, si) in pairs {
        if !kill_used[ki] && !splat_used[o][si] {
            kill_used[ki] = true;
            splat_used[o][si] = true;
            by_me[o] += 1;
        }
    }
    by_me
}

/// The scoreboard's rows on the icons: the player's row on the player's icon, the others by
/// weapon. Two rows with one weapon go to the two icons with that weapon in the order of the
/// splats the icons counted (the nearest pairing); a row whose weapon no icon shows stays apart.
pub fn attach_results(b: &Battle, players: &mut [BattlePlayer]) {
    for p in players.iter_mut() {
        p.result = None;
    }
    let Some(sb) = b.scoreboard.as_ref().filter(|s| s.me_team().is_some()) else { return };
    for (team, rows) in [(0usize, sb.our()), (1, sb.their())] {
        let slots: Vec<usize> = (4 * team..4 * team + 4).filter(|&s| s < players.len()).collect();
        let mut free_rows: Vec<&PlayerRow> = rows.iter().collect();
        let mut free_slots: Vec<usize> = slots.clone();
        // the player's own row
        if team == 0 {
            if let Some(k) = free_rows.iter().position(|r| r.me) {
                if let Some(s) = free_slots.iter().position(|&s| players[s].me) {
                    players[free_slots[s]].result = Some(free_rows[k].clone());
                    free_rows.remove(k);
                    free_slots.remove(s);
                }
            }
        }
        // by weapon, the rows with a weapon one icon alone shows first
        loop {
            let mut best: Option<(usize, usize, i64)> = None;
            for (ri, r) in free_rows.iter().enumerate() {
                let Some(w) = r.weapon.as_deref() else { continue };
                let same: Vec<usize> = free_slots.iter().copied().enumerate().filter(|(_, s)| players[*s].weapon.as_deref() == Some(w)).map(|(k, _)| k).collect();
                if same.is_empty() {
                    continue;
                }
                // among icons with the weapon, the one whose splats are nearest the row's
                for &k in &same {
                    let d = r.death.map_or(0, |d| (d as i64 - players[free_slots[k]].deaths as i64).abs());
                    let key = (same.len() as i64) * 1000 + d;
                    if best.map_or(true, |b| key < b.2) {
                        best = Some((ri, k, key));
                    }
                }
            }
            let Some((ri, k, _)) = best else { break };
            players[free_slots[k]].result = Some(free_rows[ri].clone());
            free_rows.remove(ri);
            free_slots.remove(k);
        }
        // the last row and the last icon of a team belong together, unless their weapons differ
        // (one of them not read: the map never showed the icon's, the row's icon was not told)
        if free_rows.len() == 1 && free_slots.len() == 1 && (players[free_slots[0]].weapon.is_none() || free_rows[0].weapon.is_none()) {
            players[free_slots[0]].result = Some(free_rows[0].clone());
        }
    }
    // an icon whose weapon the map never showed (the player's own, often: its map tag is not read)
    // has the weapon of its row
    for p in players.iter_mut() {
        if p.weapon.is_none() {
            p.weapon = p.result.as_ref().and_then(|r| r.weapon.clone());
        }
    }
}

/// Each team's kills during the battle (the other team's splats): (own team, other team).
pub fn team_kills(players: &[BattlePlayer]) -> (u32, u32) {
    let ours = players.iter().filter(|p| p.slot >= 4).map(|p| p.deaths).sum();
    let theirs = players.iter().filter(|p| p.slot < 4).map(|p| p.deaths).sum();
    (ours, theirs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battle::BattleEvent;

    fn row(me: bool, weapon: &str, death: i32) -> PlayerRow {
        PlayerRow { team: "top".into(), rank_in_team: 1, name: String::new(), weapon: Some(weapon.into()), weapon_score: 1.0, kill_or_assist: Some(3), assist: Some(1), death: Some(death), special: Some(2), inked: Some(900), me }
    }

    #[test]
    fn rows_go_to_icons_by_weapon() {
        let mut b = Battle { my_slot: Some(3), my_deaths: 5, my_kills: 4, specials_used: 2, finalized: true, ..Default::default() };
        b.slot_deaths_l = [6, 7, 8, 5];
        b.slot_deaths_r = [3, 4, 9, 2];
        b.dead_runs_r[2] = vec![(100.0, 107.5)];
        b.events.push(BattleEvent { t: 100.8, kind: "kill".into(), detail: String::new() });
        // map rows: 0 me, 1 up, 2 left, 3 right, 4-7 opponents; with the player on icon 3 the
        // teammates are icons 0 (left), 1 (up), 2 (right)
        let mut g = crate::gear::BattleGear::default();
        for (row, w) in ["rapid", "prime", "sshooter", "dynamo", "hokusai", "hokusai", "splatcharger", "wakaba"].iter().enumerate() {
            // (the player's own tag on the map not read: the weapon comes from the player's row)
            let weapon = (row > 0).then(|| w.to_string());
            g.players.push(crate::gear::PlayerGear { weapon, seen: 3, ..Default::default() });
        }
        b.gear = Some(g);
        let mut sb = crate::scoreboard::ScoreboardReading::default();
        sb.top = vec![row(false, "dynamo", 8), row(true, "rapid", 5), row(false, "sshooter", 6), row(false, "prime", 7)];
        let mut theirs: Vec<PlayerRow> = vec![row(false, "wakaba", 2), row(false, "hokusai", 4), row(false, "splatcharger", 9), row(false, "hokusai", 3)];
        for r in &mut theirs {
            r.team = "bottom".into();
        }
        sb.bottom = theirs;
        b.scoreboard = Some(sb);
        let p = build(&b);
        assert_eq!(p.len(), 8);
        assert_eq!(p.iter().map(|x| x.weapon.as_deref().unwrap()).collect::<Vec<_>>(), ["sshooter", "prime", "dynamo", "rapid", "hokusai", "hokusai", "splatcharger", "wakaba"]);
        assert!(p[3].me && p[3].kills == Some(4) && p[3].deaths == 5);
        for x in &p {
            let r = x.result.as_ref().expect("every icon has its row");
            assert_eq!(r.weapon, x.weapon);
        }
        // the two hokusai rows go by splats: 3 to the icon with 3, 4 to the icon with 4
        assert_eq!(p[4].result.as_ref().unwrap().death, Some(3));
        assert_eq!(p[5].result.as_ref().unwrap().death, Some(4));
        // the kill at 100.8 s is the splat of icon 6 at 100.0 s
        assert_eq!(p[6].splatted_by_me, 1);
        assert_eq!(team_kills(&p), (3 + 4 + 9 + 2, 6 + 7 + 8 + 5));
        // a row whose weapon was not read goes to the one icon left in its team
        b.scoreboard.as_mut().unwrap().bottom[0].weapon = None;
        let p = build(&b);
        assert_eq!(p[7].result.as_ref().map(|r| (r.weapon.clone(), r.death)), Some((None, Some(2))));
        assert_eq!(p[7].weapon.as_deref(), Some("wakaba"));
    }

    // two opponents splatted in the same moment and one kill bar: the kill is one of them, the
    // nearer; two kill bars for two splats: one each
    #[test]
    fn a_kill_goes_to_one_opponent() {
        let mut b = Battle { finalized: true, my_slot: Some(0), my_kills: 1, ..Default::default() };
        b.slot_deaths_r = [1, 0, 1, 0];
        b.dead_runs_r[0] = vec![(100.0, 107.5)];
        b.dead_runs_r[2] = vec![(100.3, 108.0)];
        b.events.push(BattleEvent { t: 100.5, kind: "kill".into(), detail: String::new() });
        let p = build(&b);
        assert_eq!((p[4].splatted_by_me, p[6].splatted_by_me), (0, 1));
        b.events.push(BattleEvent { t: 100.6, kind: "kill".into(), detail: String::new() });
        let p = build(&b);
        assert_eq!((p[4].splatted_by_me, p[6].splatted_by_me), (1, 1));
    }

    // while the battle is on: the counts so far, the splats so far for the kills, and no icon is
    // the player's (nor a teammate's weapon placed) until the player's icon is known
    #[test]
    fn a_battle_under_way_has_its_counts_so_far() {
        let mut b = Battle { my_kills: 1, icons_read: true, ..Default::default() };
        b.slot_deaths_r = [0, 1, 0, 0];
        b.events.push(BattleEvent { t: 50.0, kind: "splat".into(), detail: "r1".into() });
        b.events.push(BattleEvent { t: 50.6, kind: "kill".into(), detail: String::new() });
        let mut g = crate::gear::BattleGear::default();
        for w in ["rapid", "prime", "sshooter", "dynamo", "hokusai", "hokusai", "splatcharger", "wakaba"] {
            g.players.push(crate::gear::PlayerGear { weapon: Some(w.to_string()), seen: 1, ..Default::default() });
        }
        b.gear = Some(g);
        let p = build(&b);
        assert_eq!(p.len(), 8);
        assert!(p.iter().all(|x| !x.me));
        assert!(p[..4].iter().all(|x| x.weapon.is_none()));
        assert_eq!(p[7].weapon.as_deref(), Some("wakaba"));
        assert_eq!((p[5].deaths, p[5].splatted_by_me), (1, 1));
        b.my_slot = Some(2);
        let p = build(&b);
        assert!(p[2].me && p[2].kills == Some(1) && p[2].weapon.as_deref() == Some("rapid"));
        // nothing read yet: no players
        assert!(build(&Battle::default()).is_empty());
    }
}
