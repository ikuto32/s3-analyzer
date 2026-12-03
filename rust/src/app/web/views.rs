//! What the pages show of a battle, as the state JSON carries it: the battle's header, the players
//! and their gear, the result (`BattleView`, `PlayersView`, `GearView`, ...).

use super::*;

#[derive(Clone, Debug, Default, Serialize)]
pub struct BattleView {
    pub index: usize,
    pub rule: Option<String>,
    pub rule_ja: String,
    pub stage: Option<String>,
    pub stage_ja: String,
    pub t_start: Option<f64>,
    /// the length of the battle's clock in seconds where it is not 5:00 (Turf War and Tricolor:
    /// 180), for the pages' clock labels and time axes
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clock_length: Option<u32>,
    pub result: Option<String>,
    pub kills: usize,
    pub deaths: usize,
    pub specials: usize,
    pub finalized: bool,
    /// final (or current) counts, remaining (lower = ahead)
    pub count_ours: Option<i32>,
    pub count_theirs: Option<i32>,
    pub knockout: Option<bool>,
    /// what splatted the player most often in this battle ("name ×n")
    pub top_cause: Option<String>,
    /// lobby ("Xマッチ", "バンカラマッチ (オープン)", ...)
    pub lobby_ja: Option<String>,
    /// X power before and after the battle (X matches)
    pub x_power_before: Option<f64>,
    pub x_power_after: Option<f64>,
    /// the player's own row of the result scoreboard
    pub me: Option<MeView>,
    /// specials fired by the own team and the enemy team (HUD icon glow; includes the player's)
    pub sp_used_ours: usize,
    pub sp_used_theirs: usize,
    /// the teams' ink colours ("#rrggbb"), own team then enemy team
    pub team_colors: Option<[String; 2]>,
    /// the lowest and highest win chance (%) the evaluation gave during the battle
    pub win_range: Option<[f32; 2]>,
    /// the awards shown after the battle, in the display language, top to bottom
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub awards: Vec<String>,
    /// the challenge after the battle: wins, losses, the losses it allows, whether it ended
    #[serde(skip_serializing_if = "Option::is_none")]
    pub challenge: Option<crate::detectors::ChallengeMarks>,
    /// Turf War: each team's share of the turf
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turf_percent: Option<[f32; 2]>,
    /// the money and the rank before and after the battle
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cash: Option<[u32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<[u32; 2]>,
}

/// A weapon, sub, special or ability as the page shows it: name in the display language, icon
/// under the data folder.
#[derive(Clone, Debug, Default, Serialize)]
pub struct GearItem {
    pub key: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

pub fn gear_item(kind: &str, key: &str) -> GearItem {
    let name = if kind == "ability" {
        if key == "unknown" {
            crate::lang::t("ui.gear.unknown", &[])
        } else {
            crate::gear::ability_name(key)
        }
    } else {
        crate::gear::kit_name(kind, key)
    };
    GearItem { key: key.to_string(), name, icon: crate::gear::icon_file(kind, key) }
}

/// One player's gear for the page.
#[derive(Clone, Debug, Default, Serialize)]
pub struct GearPlayer {
    /// 0: the player's team, 1: the other team
    pub team: u8,
    pub me: bool,
    /// map readings it rests on (0: not seen on the map)
    pub seen: u32,
    pub weapon: Option<GearItem>,
    pub sub: Option<GearItem>,
    pub special: Option<GearItem>,
    /// per piece (headgear, clothing, shoes): the main ability and the three sub abilities
    pub gear: Vec<Vec<Option<GearItem>>>,
    /// ability points (a main 10, a sub 3) of what is known, most first
    pub ap: Vec<(String, u32)>,
    /// the sub abilities come from a death screen (or, for the player, the panel after the battle)
    pub full: bool,
}

/// The gear of the battle on show: the player, the allies, the opponents; the splatters' gear.
#[derive(Clone, Debug, Default, Serialize)]
pub struct GearView {
    pub index: usize,
    pub players: Vec<GearPlayer>,
    /// the death screens: (death time, the splatter's gear [piece][main, subs], opponent 0-3)
    pub splatters: Vec<(f64, Vec<Vec<Option<String>>>, Option<u8>)>,
    /// every ability's name and icon (the death table shows the splatters' gear with them)
    pub abilities: Vec<GearItem>,
}

impl GearView {
    pub fn from(index: usize, g: &crate::gear::BattleGear) -> GearView {
        let players = g
            .players
            .iter()
            .enumerate()
            .map(|(i, p)| GearPlayer {
                team: if i < 4 { 0 } else { 1 },
                me: i == 0,
                seen: p.seen,
                weapon: p.weapon.as_deref().map(|k| gear_item("weapon", k)),
                sub: p.sub.as_deref().map(|k| gear_item("sub", k)),
                special: p.special.as_deref().map(|k| gear_item("special", k)),
                gear: p.gear.iter().map(|piece| piece.iter().map(|a| a.as_deref().map(|k| gear_item("ability", k))).collect()).collect(),
                ap: p.ap(),
                full: p.has_subs(),
            })
            .collect();
        let mut abilities: Vec<GearItem> = crate::gear::ABILITIES.iter().map(|k| gear_item("ability", k)).collect();
        abilities.push(gear_item("ability", "unknown"));
        GearView {
            index,
            players,
            splatters: g.splatters.iter().map(|x| (x.t, x.gear.iter().map(|p| p.to_vec()).collect(), x.enemy)).collect(),
            abilities,
        }
    }
}

/// "#rrggbb" of an RGB colour.
pub fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// The player's own row of the result scoreboard.
#[derive(Clone, Debug, Default, Serialize)]
pub struct MeView {
    pub weapon_ja: Option<String>,
    /// kills including assists (the scoreboard's first number) and the assists in it
    pub kill_or_assist: Option<i32>,
    pub assist: Option<i32>,
    pub death: Option<i32>,
    pub special: Option<i32>,
    pub inked: Option<i32>,
}

impl BattleView {
    pub(super) fn from(b: &Battle) -> Self {
        BattleView {
            index: b.index,
            rule: b.rule.clone(),
            // (the *_ja fields carry the display language's names: Japanese, or English for an English page)
            rule_ja: b.rule.as_deref().map(|r| refdata::name("rule", r)).unwrap_or_else(|| "?".into()),
            stage: b.stage.clone(),
            stage_ja: b.stage.as_deref().map(|s| refdata::name("stage", s)).unwrap_or_else(|| "?".into()),
            t_start: b.t_start,
            clock_length: Some(b.clock_length()).filter(|l| *l != 300),
            result: b.result.map(|r| match r {
                Outcome::Win => "win".to_string(),
                Outcome::Lose => "lose".to_string(),
            }),
            kills: b.my_kills,
            // during a battle the death count lives in the events (the record is totalled at the end)
            deaths: if b.finalized { b.my_deaths } else { b.events.iter().filter(|e| e.kind == "death").count() },
            specials: b.specials_used,
            finalized: b.finalized,
            count_ours: b.final_scores().0.map(|v| 100 - v).or(b.our_count),
            count_theirs: b.final_scores().1.map(|v| 100 - v).or(b.their_count),
            knockout: b.knockout,
            top_cause: crate::deaths::summarize(std::iter::once(b)).by_cause.first().map(|(k, n)| {
                let k = crate::lang::word(k);
                if *n > 1 { format!("{k} ×{n}") } else { k }
            }),
            lobby_ja: b.lobby_guess().map(|l| refdata::name("lobby", &l)),
            x_power_before: b.x_power_before,
            x_power_after: b.x_power_after,
            sp_used_ours: b.sp_used_l.iter().sum(),
            sp_used_theirs: b.sp_used_r.iter().sum(),
            team_colors: b.team_colors.map(|t| [hex(t[0]), hex(t[1])]),
            win_range: None,
            awards: b.awards.iter().map(|k| refdata::name("award", k)).collect(),
            challenge: b.challenge,
            turf_percent: b.turf_percent,
            cash: b.cash,
            level: b.level,
            me: b.me().map(|p| MeView {
                weapon_ja: p.weapon.as_deref().map(|w| refdata::name("weapon", w)),
                kill_or_assist: p.kill_or_assist,
                assist: p.assist,
                death: p.death,
                special: p.special,
                inked: p.inked,
            }),
        }
    }
}

/// One player for the players panel, in the order of the icons at the top.
#[derive(Clone, Debug, Default, Serialize)]
pub struct PlayerView {
    /// 0-3 the player's team left to right, 4-7 the other team
    pub slot: u8,
    /// 0: the player's team, 1: the other team
    pub team: u8,
    pub me: bool,
    /// the weapon the map showed for this player
    pub weapon: Option<GearItem>,
    /// now, while the battle is on: "alive", "ready" (special ready) or "splatted"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<&'static str>,
    /// during the battle (so far): splats and specials on the icon; the player's own kills; how
    /// often the player splatted this opponent and this opponent the player
    pub deaths: u32,
    pub specials: u32,
    pub kills: Option<u32>,
    pub splatted_by_me: u32,
    pub splatted_me: u32,
    /// after the battle: the result scoreboard's row (kills with assists, assists, splats, specials)
    pub result: Option<ResultView>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ResultView {
    pub kill_or_assist: Option<i32>,
    pub assist: Option<i32>,
    pub death: Option<i32>,
    pub special: Option<i32>,
}

/// The players panel of a battle: everyone by their icon, and each team's kills during the battle
/// (the other team's splats).
#[derive(Clone, Debug, Default, Serialize)]
pub struct PlayersView {
    pub index: usize,
    pub finished: bool,
    /// the result scoreboard was read (rows can be shown)
    pub scoreboard: bool,
    pub players: Vec<PlayerView>,
    pub kills: [u32; 2],
}

impl PlayersView {
    /// From the battle (its record when it is over; built from the battle so far while it is on),
    /// with the current HUD reading for the players' state now.
    pub fn from(b: &Battle, now: Option<&HudReading>) -> Option<PlayersView> {
        let list = if b.finalized && !b.players.is_empty() { b.players.clone() } else { crate::players::build(b) };
        if list.is_empty() {
            return None;
        }
        let (ko, kt) = crate::players::team_kills(&list);
        let players = list
            .into_iter()
            .map(|p| {
                let k = p.slot as usize;
                let state = now.filter(|_| !b.finalized).map(|r| {
                    let (alive, ready) = if k < 4 { (r.alive_l[k], r.sp_ready_l[k] >= 0.5) } else { (r.alive_r[k - 4], r.sp_ready_r[k - 4] >= 0.5) };
                    if !alive {
                        "splatted"
                    } else if ready {
                        "ready"
                    } else {
                        "alive"
                    }
                });
                PlayerView {
                    slot: p.slot,
                    team: (k >= 4) as u8,
                    me: p.me,
                    weapon: p.weapon.as_deref().map(|w| gear_item("weapon", w)),
                    state,
                    deaths: p.deaths,
                    specials: p.specials,
                    kills: p.kills,
                    splatted_by_me: p.splatted_by_me,
                    splatted_me: p.splatted_me,
                    result: p.result.map(|r| ResultView { kill_or_assist: r.kill_or_assist, assist: r.assist, death: r.death, special: r.special }),
                }
            })
            .collect();
        Some(PlayersView { index: b.index, finished: b.finalized, scoreboard: b.scoreboard.is_some(), players, kills: [ko, kt] })
    }
}
