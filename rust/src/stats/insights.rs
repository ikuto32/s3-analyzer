//! Win/loss analysis from stat.ink's battle data (`statink3`), as one JSON for the analysis page:
//!
//! - **What decides ranked battles at the player's level** (X Battles in the player's X power band):
//!   per rule, a logistic model of the result on the two teams' differences in deaths, specials, turf
//!   inked and assists per minute. Kills are left out: a team's kills are nearly the other team's
//!   deaths (the two differences correlate at -0.999).
//! - **Each weapon's typical player** at that level (per rule, from the players who did not post the
//!   battle, as stat.ink advises).
//! - **What the weapons and gear promise before a battle**: a second model on the teams' weapon
//!   types and ability points.
//! - **Who decided each of the player's battles**: every player's impact = the model's weights times
//!   how far their numbers were from their weapon's typical player (team B's counted against team A).
//!   The sum is the battle's log-odds as the model sees it; a player's impact shown as win chance is
//!   how far it alone would move an even battle.
//! - **The player's own tendencies**: by weapon, rule, stage, gear set, battle number in a session,
//!   after losing streaks and by hour, each with its uncertainty.
//! - **Gear at the player's level**: for the player's weapons, players with and without each ability.
//!
//! These are associations in what the app reports, not causes: a team that is winning also gets to
//! ink more, and so on. The page says what split the battle, not what would have happened.
//!
//! The analysis has two halves. What it needs from everyone's battles is a [`BandModel`]: the
//! models, the typical players and the gear tables of one band of X power. It holds no single
//! battle, so it can be made once from stat.ink's archive ([`build_global`], a set of bands) and
//! shipped with the browser app. The player's own battles are then explained against a band
//! ([`explain`]) wherever the export is: in the browser (the export never leaves it) or natively
//! ([`build`], with a band made for exactly the player's own range).

use std::collections::{BTreeMap, HashMap};
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::statink3::{self, Battle, Keys, MyBattle, Player, Table, ABILITIES, MODES, N_AB};

/// Per-minute numbers of a player, in this order.
pub const STATS: [&str; 5] = ["kill", "death", "special", "inked", "assist"];
/// The team model's terms: the teams' difference in deaths per minute and in turf inked per minute.
/// Kills add nothing (a team's kills are nearly the other team's deaths: the two differences
/// correlate at -0.999). Specials and assists are left out: once deaths and ink are known, more
/// specials go with losing in Splat Zones and with winning in Tower Control (a team behind uses its
/// specials to take the zone back), so as one player's merit they would mislead; the page shows
/// them next to the typical player's instead.
pub const TERMS: [&str; 2] = ["kill_death", "inked"];
const DEATH: usize = 1;
const KILL: usize = 0;
const INKED: usize = 3;
/// Weapon types (stat.ink keys) for the composition terms.
pub const TYPES: [&str; 12] = ["shooter", "blaster", "reelgun", "maneuver", "brella", "roller", "brush", "charger", "slosher", "spinner", "stringer", "wiper"];
/// A band with fewer battles than this has no models.
pub const MIN_POPULATION: usize = 2000;
/// First day of the population's battles when none is given: 2025-01-01 (hours since 1970).
pub const SINCE_DEFAULT: u32 = 482_136;

fn stat_raw(p: &Player, k: usize) -> Option<f64> {
    let v = match k {
        0 => p.kill as u32,
        1 => p.death as u32,
        2 => p.special as u32,
        3 => {
            if p.inked == u16::MAX {
                return None;
            }
            return Some(p.inked as f64);
        }
        _ => p.assist as u32,
    };
    (v != 255).then_some(v as f64)
}

fn minutes(b: &Battle) -> f64 {
    (b.time as f64 / 60.0).max(1.0)
}

fn finite(x: f64) -> f64 {
    if x.is_finite() {
        x
    } else {
        0.0
    }
}

// ------------------------------------------------------------------------------ the models

/// L2-penalised logistic regression with an unpenalised intercept (see [`crate::logit::fit`]).
/// Returns [intercept, w1..wp].
pub fn fit_logistic(x: &[f64], p: usize, y: &[f64], lam: f64) -> Vec<f64> {
    crate::logit::fit(x, p, y, None, lam, true)
}

fn predict(w: &[f64], row: &[f64]) -> f64 {
    crate::logit::linear(w, row, true)
}

/// Area under the ROC curve (ties share their rank).
pub fn auc(score: &[f64], y: &[f64]) -> f64 {
    crate::logit::auc(score, y)
}

/// Five-fold cross-validated AUC and accuracy of `fit_logistic`.
fn cross_validate(x: &[f64], p: usize, y: &[f64], lam: f64) -> (f64, f64) {
    let n = y.len();
    let mut score = vec![0.0; n];
    for fold in 0..5 {
        let (mut xt, mut yt) = (Vec::new(), Vec::new());
        for i in (0..n).filter(|i| i % 5 != fold) {
            xt.extend_from_slice(&x[i * p..(i + 1) * p]);
            yt.push(y[i]);
        }
        let w = fit_logistic(&xt, p, &yt, lam);
        for i in (0..n).filter(|i| i % 5 == fold) {
            score[i] = predict(&w, &x[i * p..(i + 1) * p]);
        }
    }
    let acc = score.iter().zip(y).filter(|(s, &v)| (**s > 0.0) == (v > 0.5)).count() as f64 / n.max(1) as f64;
    (auc(&score, y), acc)
}

// ------------------------------------------------------------------------------ the population

/// What the archive says about X Battles in one band of X power: all the analysis of a player's
/// own battles needs from everyone else's. It holds no single battle.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BandModel {
    pub version: u32,
    /// X power from, to
    pub band: [f32; 2],
    /// first day of the battles (hours since 1970)
    pub since: u32,
    pub battles: usize,
    pub generated: String,
    /// per rule, in the order of `statink3::MODES`
    pub rules: Vec<RuleModel>,
    /// gear at this level, by weapon key (weapons with 200 players or more)
    pub gear: BTreeMap<String, GearTable>,
}

/// One rule of a band.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RuleModel {
    pub battles: usize,
    /// the rule's typical player: per-minute numbers in the order of `STATS`
    pub typical: [f64; 5],
    /// each weapon's typical player (shrunk toward the rule's) and how many players that is
    pub weapons: BTreeMap<String, ([f64; 5], usize)>,
    /// the team model: [intercept, deaths, turf inked]
    pub team: Vec<f64>,
    pub team_auc: f64,
    pub team_accuracy: f64,
    /// the model before the battle: [intercept, the weapon types, the abilities]
    pub pre: Vec<f64>,
    pub pre_auc: f64,
    pub pre_accuracy: f64,
}

/// A weapon's players at a level, with and without each ability.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GearTable {
    pub players: usize,
    /// per ability with enough players on both sides: [the ability's place in `ABILITIES`,
    /// players with it, of them on the winning team, players without, of them on the winning
    /// team, mean impact with, its 95 % half-width, mean impact without, its 95 % half-width]
    pub rows: Vec<[f64; 9]>,
}

impl GearTable {
    /// The rows as the page shows them.
    fn shown(&self) -> Vec<Value> {
        self.rows
            .iter()
            .filter_map(|r| {
                let ability = ABILITIES.get(r[0] as usize)?;
                Some(json!({
                    "ability": ability, "with": rate(r[2] as usize, r[1] as usize), "without": rate(r[4] as usize, r[3] as usize),
                    "share": r[1] / (self.players as f64).max(1.0),
                    "impact_with": r[5], "impact_with_ci95": r[6], "impact_without": r[7], "impact_without_ci95": r[8],
                }))
            })
            .collect()
    }
}

/// The bands a site ships (`data/models/statink/global.json`), each in a file of its own.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GlobalIndex {
    pub version: u32,
    pub generated: String,
    /// where the numbers come from (shown with the analysis)
    pub source: String,
    /// first day of the battles (hours since 1970)
    pub since: u32,
    pub bands: Vec<BandEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BandEntry {
    pub band: [f32; 2],
    pub battles: usize,
    /// the band's file, next to the index
    pub file: String,
}

impl GlobalIndex {
    /// The band nearest to a player's own range: the one sharing most of it (the overlap as a
    /// share of what the two ranges cover together), the one with more battles of two alike.
    pub fn pick(&self, want: (f32, f32)) -> Option<&BandEntry> {
        let share = |e: &BandEntry| {
            let inter = (e.band[1].min(want.1) - e.band[0].max(want.0)).max(0.0);
            let union = (e.band[1].max(want.1) - e.band[0].min(want.0)).max(1.0);
            inter / union
        };
        self.bands.iter().max_by(|a, b| share(a).partial_cmp(&share(b)).unwrap_or(std::cmp::Ordering::Equal).then(a.battles.cmp(&b.battles)))
    }
}

/// Per rule: each weapon's typical player (per-minute numbers) and how many players that is.
struct Baselines {
    /// [mode][weapon] -> (mean per STATS, players)
    by: Vec<HashMap<u16, ([f64; 5], usize)>>,
    overall: Vec<[f64; 5]>,
}

impl Baselines {
    fn of(&self, mode: usize, weapon: u16) -> [f64; 5] {
        self.by[mode].get(&weapon).map(|v| v.0).unwrap_or(self.overall[mode])
    }
}

fn complete(b: &Battle) -> bool {
    b.time >= 60 && b.players.iter().all(|p| p.weapon != u16::MAX && (0..5).all(|k| stat_raw(p, k).is_some()))
}

fn baselines(pop: &[&Battle]) -> Baselines {
    // shrink a weapon's mean toward the rule's mean by this many typical players
    const PRIOR: f64 = 20.0;
    let mut by = Vec::new();
    let mut overall = Vec::new();
    for m in 0..MODES.len() {
        let mut sums: HashMap<u16, ([f64; 5], usize)> = HashMap::new();
        let mut all = [0.0; 5];
        let mut n_all = 0usize;
        for b in pop.iter().filter(|b| b.mode as usize == m) {
            let mins = minutes(b);
            // players 2-8: not the poster
            for p in &b.players[1..] {
                let e = sums.entry(p.weapon).or_insert(([0.0; 5], 0));
                for k in 0..5 {
                    let v = stat_raw(p, k).unwrap_or(0.0) / mins;
                    e.0[k] += v;
                    all[k] += v;
                }
                e.1 += 1;
                n_all += 1;
            }
        }
        let mean: [f64; 5] = std::array::from_fn(|k| all[k] / n_all.max(1) as f64);
        let shrunk = sums.into_iter().map(|(w, (s, n))| (w, (std::array::from_fn(|k| (s[k] + PRIOR * mean[k]) / (n as f64 + PRIOR)), n))).collect();
        by.push(shrunk);
        overall.push(mean);
    }
    Baselines { by, overall }
}

/// The team model's input for a battle: team A minus team B, per minute: deaths, turf inked.
fn team_terms(b: &Battle) -> [f64; 2] {
    let mins = minutes(b);
    let diff = |k: usize| {
        let side = |r: std::ops::Range<usize>| b.players[r].iter().map(|p| stat_raw(p, k).unwrap_or(0.0)).sum::<f64>();
        (side(0..4) - side(4..8)) / mins
    };
    [diff(DEATH), diff(INKED)]
}

fn weapon_type(keys: &Keys, w: u16) -> Option<usize> {
    let key = keys.weapons.get(w as usize)?;
    let t = crate::refdata::get("weapon", key)?.kind.as_ref()?.key.clone();
    TYPES.iter().position(|x| *x == t)
}

/// The weapon type of every weapon of a key table.
fn weapon_types(keys: &Keys) -> Vec<Option<usize>> {
    (0..keys.weapons.len() as u16).map(|w| weapon_type(keys, w)).collect()
}

/// The pre-battle model's input: team A minus team B, weapon types (count) and ability points (in
/// mains: AP / 10).
fn prebattle_terms(b: &Battle, wtype: &dyn Fn(u16) -> Option<usize>) -> Vec<f64> {
    let mut v = vec![0.0; TYPES.len() + N_AB];
    for (i, p) in b.players.iter().enumerate() {
        let s = if i < 4 { 1.0 } else { -1.0 };
        if let Some(t) = wtype(p.weapon) {
            v[t] += s;
        }
        for a in 0..N_AB {
            v[TYPES.len() + a] += s * p.ap[a] as f64 / 10.0;
        }
    }
    v
}

struct Models {
    /// per rule: [intercept, death, inked]
    team: Vec<Vec<f64>>,
    /// per rule: [intercept, types..., abilities...]
    pre: Vec<Vec<f64>>,
}

/// How well a rule's two models tell the winner (cross-validated).
struct Fit {
    battles: usize,
    team: (f64, f64),
    pre: (f64, f64),
}

fn fit_models(pop: &[&Battle], wtype: &dyn Fn(u16) -> Option<usize>) -> (Models, Vec<Fit>) {
    let mut team = Vec::new();
    let mut pre = Vec::new();
    let mut fits = Vec::new();
    for m in 0..MODES.len() {
        let bs: Vec<&&Battle> = pop.iter().filter(|b| b.mode as usize == m).collect();
        let y: Vec<f64> = bs.iter().map(|b| if b.a_won() { 1.0 } else { 0.0 }).collect();
        let xt: Vec<f64> = bs.iter().flat_map(|b| team_terms(b)).collect();
        let cv_t = cross_validate(&xt, 2, &y, 1.0);
        let wt = fit_logistic(&xt, 2, &y, 1.0);
        let np = TYPES.len() + N_AB;
        let xp: Vec<f64> = bs.iter().flat_map(|b| prebattle_terms(b, wtype)).collect();
        let cv_p = cross_validate(&xp, np, &y, 20.0);
        let wp = fit_logistic(&xp, np, &y, 20.0);
        fits.push(Fit { battles: bs.len(), team: cv_t, pre: cv_p });
        team.push(wt);
        pre.push(wp);
    }
    (Models { team, pre }, fits)
}

/// A player's impact on team A's log-odds, per term, from how far their per-minute numbers were from
/// their weapon's typical player (against A for team B's players; unknown numbers count as typical):
///
/// - kills and deaths: the deaths weight split between the two ends of every kill: half of it for
///   the player's deaths, half (with the other sign) for their kills. Summed over both teams this is
///   the deaths term again (a team's kills are the other team's deaths), but a player who kills more
///   than the typical player is credited for it, not only charged for dying.
/// - turf inked: the ink weight times the player's ink beyond the typical player's.
fn impact(b: &Battle, i: usize, models: &Models, base: &Baselines) -> [f64; 2] {
    let m = b.mode as usize;
    let p = &b.players[i];
    let typical = base.of(m, p.weapon);
    let mins = minutes(b);
    let sign = if i < 4 { 1.0 } else { -1.0 };
    let dev = |k: usize| stat_raw(p, k).map_or(0.0, |v| v / mins - typical[k]);
    [sign * models.team[m][1] * 0.5 * (dev(DEATH) - dev(KILL)), sign * models.team[m][2] * dev(INKED)]
}

fn rate(wins: usize, n: usize) -> Value {
    let p = wins as f64 / n.max(1) as f64;
    json!({"n": n, "wins": wins, "rate": p, "ci95": 1.96 * (p * (1.0 - p) / n.max(1) as f64).sqrt()})
}

/// Players counted for a gear table: how many, how many of them won, their impacts' sum and sum
/// of squares.
#[derive(Clone, Copy, Default)]
struct Tally {
    n: usize,
    wins: usize,
    sum: f64,
    squares: f64,
}

impl Tally {
    fn add(&mut self, won: bool, impact: f64) {
        self.n += 1;
        self.wins += won as usize;
        self.sum += impact;
        self.squares += impact * impact;
    }

    fn less(&self, o: &Tally) -> Tally {
        Tally { n: self.n - o.n, wins: self.wins - o.wins, sum: self.sum - o.sum, squares: self.squares - o.squares }
    }

    /// (mean impact, its 95 % half-width)
    fn stats(&self) -> (f64, f64) {
        let n = self.n as f64;
        let mean = self.sum / n.max(1.0);
        let var = ((self.squares - n * mean * mean) / (n - 1.0).max(1.0)).max(0.0);
        (mean, 1.96 * var.sqrt() / n.max(1.0).sqrt())
    }
}

/// Gear at the band's level: for every weapon with 200 players or more (players 2-8 of the
/// battles: not the posters), those with at least one main's worth of each ability against those
/// without.
fn gear_tables(pop: &[&Battle], keys: &Keys, models: &Models, base: &Baselines) -> BTreeMap<String, GearTable> {
    let mut seen: HashMap<u16, (Tally, [Tally; N_AB])> = HashMap::new();
    for b in pop {
        for i in 1..8 {
            let p = &b.players[i];
            let won = (i < 4) == b.a_won();
            // the player's own impact, for their own team
            let imp: f64 = impact(b, i, models, base).iter().sum::<f64>() * if i < 4 { 1.0 } else { -1.0 };
            let e = seen.entry(p.weapon).or_insert((Tally::default(), [Tally::default(); N_AB]));
            e.0.add(won, imp);
            for a in 0..N_AB {
                if p.ap[a] >= 10 {
                    e.1[a].add(won, imp);
                }
            }
        }
    }
    let r5 = |x: f64| (finite(x) * 1e5).round() / 1e5;
    let mut out = BTreeMap::new();
    for (w, (all, with)) in seen {
        let Some(key) = keys.weapons.get(w as usize) else { continue };
        if all.n < 200 {
            continue;
        }
        let mut rows = Vec::new();
        for a in 0..N_AB {
            let without = all.less(&with[a]);
            if with[a].n < 30 || without.n < 30 {
                continue;
            }
            let (iw, cw) = with[a].stats();
            let (io, co) = without.stats();
            rows.push([a as f64, with[a].n as f64, with[a].wins as f64, without.n as f64, without.wins as f64, r5(iw), r5(cw), r5(io), r5(co)]);
        }
        out.insert(key.clone(), GearTable { players: all.n, rows });
    }
    out
}

/// One band's models, typical players and gear tables from a table of the archive's battles.
pub fn band_model(table: &Table, band: (f32, f32), since: u32) -> Result<BandModel> {
    let keys = &table.keys;
    let wtypes = weapon_types(keys);
    let wtype = |w: u16| wtypes.get(w as usize).copied().flatten();
    let pop: Vec<&Battle> = table.battles.iter().filter(|b| b.lobby == 0 && b.power.is_finite() && b.power >= band.0 && b.power <= band.1 && b.period >= since && complete(b)).collect();
    if pop.len() < MIN_POPULATION {
        bail!("only {} battles at X power {:.0}-{:.0}: too few for the models", pop.len(), band.0, band.1);
    }
    let base = baselines(&pop);
    let (models, fits) = fit_models(&pop, &wtype);
    let gear = gear_tables(&pop, keys, &models, &base);
    let r6 = |x: f64| (finite(x) * 1e6).round() / 1e6;
    let rules = (0..MODES.len())
        .map(|m| RuleModel {
            battles: fits[m].battles,
            typical: base.overall[m].map(r6),
            weapons: base.by[m].iter().filter_map(|(w, v)| keys.weapons.get(*w as usize).map(|k| (k.clone(), (v.0.map(r6), v.1)))).collect(),
            team: models.team[m].iter().map(|x| finite(*x)).collect(),
            team_auc: finite(fits[m].team.0),
            team_accuracy: finite(fits[m].team.1),
            pre: models.pre[m].iter().map(|x| finite(*x)).collect(),
            pre_auc: finite(fits[m].pre.0),
            pre_accuracy: finite(fits[m].pre.1),
        })
        .collect();
    Ok(BandModel { version: 1, band: [band.0, band.1], since, battles: pop.len(), generated: chrono::Utc::now().to_rfc3339(), rules, gear })
}

impl BandModel {
    /// The typical players and the models with the weapons numbered as in `keys`.
    fn fitted(&self, keys: &Keys) -> (Baselines, Models) {
        let by = self.rules.iter().map(|r| keys.weapons.iter().enumerate().filter_map(|(i, k)| r.weapons.get(k).map(|v| (i as u16, *v))).collect()).collect();
        let base = Baselines { by, overall: self.rules.iter().map(|r| r.typical).collect() };
        (base, Models { team: self.rules.iter().map(|r| r.team.clone()).collect(), pre: self.rules.iter().map(|r| r.pre.clone()).collect() })
    }

    /// Per rule, what the page shows of the models.
    fn report(&self) -> Value {
        let mut per_mode = serde_json::Map::new();
        for (m, r) in self.rules.iter().enumerate() {
            per_mode.insert(
                MODES[m].to_string(),
                json!({
                    "battles": r.battles,
                    "team": {
                        "intercept": r.team[0],
                        "coef": {"death": r.team[1], "inked": r.team[2]},
                        "auc": r.team_auc, "accuracy": r.team_accuracy,
                    },
                    "prebattle": {
                        "intercept": r.pre[0],
                        "types": TYPES.iter().enumerate().map(|(i, t)| (t.to_string(), json!(r.pre[1 + i]))).collect::<serde_json::Map<_, _>>(),
                        "abilities": ABILITIES.iter().enumerate().map(|(i, a)| (a.to_string(), json!(r.pre[1 + TYPES.len() + i]))).collect::<serde_json::Map<_, _>>(),
                        "auc": r.pre_auc, "accuracy": r.pre_accuracy,
                    },
                }),
            );
        }
        Value::Object(per_mode)
    }
}

// ------------------------------------------------------------------------------ the player's battles

/// The player's X powers in X Battles, sorted.
fn x_powers(mine: &Table) -> Vec<f32> {
    let mut powers: Vec<f32> = mine.battles.iter().filter(|b| b.lobby == 0 && b.power.is_finite()).map(|b| b.power).collect();
    powers.sort_by(|a, b| a.partial_cmp(b).unwrap());
    powers
}

/// The band a player is compared in: their own X powers from the 10th to the 90th percentile,
/// 100 wider each way (everyone, for a player without an X power).
pub fn player_band(mine: &Table) -> (f32, f32) {
    let powers = x_powers(mine);
    if powers.is_empty() {
        return (1500.0, 3500.0);
    }
    let q = |f: f64| powers[((powers.len() - 1) as f64 * f).round() as usize];
    (q(0.1) - 100.0, q(0.9) + 100.0)
}

/// Sessions: a gap of 30 minutes or more starts a new one. For each battle (in time order) its number
/// in the session and the losses in a row just before it.
fn session_positions(my: &[&MyBattle]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let (mut idx, mut streak, mut prev_end) = (0usize, 0usize, None::<i64>);
    for b in my {
        if prev_end.map_or(true, |end| b.start.saturating_sub(end) > 1800) {
            idx = 0;
            streak = 0;
        }
        idx += 1;
        out.push((idx, streak));
        streak = if b.result == "lose" { streak + 1 } else { 0 };
        prev_end = Some(b.end);
    }
    out
}

/// The analysis of a player's battles (`mine`: their ranked battles as table rows, `my`: all of
/// them, as `statink3::my_table` gives them) against a band of everyone's. `tz_minutes`: the
/// reader's time zone (minutes east of UTC), for the win rate by time of day.
pub fn explain(model: &BandModel, mine: &Table, my: &[MyBattle], tz_minutes: i32) -> Value {
    let keys = &mine.keys;
    let (base, models) = model.fitted(keys);
    let powers = x_powers(mine);

    let rows: Vec<(&MyBattle, &Battle)> = my.iter().filter_map(|b| b.row_index.and_then(|i| mine.battles.get(i)).map(|r| (b, r))).collect();
    let decided: Vec<&MyBattle> = my.iter().filter(|b| b.result == "win" || b.result == "lose").collect();
    let positions = session_positions(&decided);
    let pos_of: HashMap<&str, (usize, usize)> = decided.iter().zip(&positions).map(|(b, p)| (b.uuid.as_str(), *p)).collect();
    let mut battles = Vec::new();
    // per weapon: (n, wins, impact sums per term, the player's per-minute sums, typical sums)
    // (in weapon order: weapons played equally often are listed alike in every run)
    let mut per_weapon: BTreeMap<u16, (usize, usize, [f64; 2], [f64; 5], [f64; 5])> = BTreeMap::new();
    let mut overall_parts = [0.0; 2];
    let mut n_parts = 0usize;
    for (mb, r) in &rows {
        let m = r.mode as usize;
        let parts: Vec<[f64; 2]> = (0..8).map(|i| impact(r, i, &models, &base)).collect();
        // the model's log-odds for the battle; the players' impacts are its part beyond what their
        // weapons' typical players would have done (the rest: "the weapons")
        let logit = predict(&models.team[m], &team_terms(r));
        let by_players: f64 = parts.iter().map(|p| p.iter().sum::<f64>()).sum();
        let mins = minutes(r);
        let me = &r.players[0];
        let typical = base.of(m, me.weapon);
        let won = r.a_won();
        let e = per_weapon.entry(me.weapon).or_insert((0, 0, [0.0; 2], [0.0; 5], [0.0; 5]));
        e.0 += 1;
        e.1 += won as usize;
        for t in 0..2 {
            e.2[t] += parts[0][t];
            overall_parts[t] += parts[0][t];
        }
        for k in 0..5 {
            e.3[k] += stat_raw(me, k).unwrap_or(typical[k] * mins) / mins;
            e.4[k] += typical[k];
        }
        n_parts += 1;
        let (in_session, losses_before) = pos_of.get(mb.uuid.as_str()).copied().unwrap_or((0, 0));
        battles.push(json!({
            "uuid": mb.uuid, "start": mb.start, "lobby": mb.lobby, "rule": mb.rule, "stage": mb.stage,
            "result": mb.result, "knockout": mb.knockout, "x_power": mb.x_power_before,
            "in_session": in_session, "losses_before": losses_before,
            "logit": logit, "by_weapons": logit - models.team[m][0] - by_players,
            "players": (0..8).map(|i| {
                let p = &r.players[i];
                json!({
                    "team": if i < 4 { "ours" } else { "theirs" },
                    "me": i == 0,
                    "weapon": keys.weapons.get(p.weapon as usize).cloned().unwrap_or_default(),
                    "stats": STATS.iter().enumerate().map(|(k, s)| (s.to_string(), stat_raw(p, k).map_or(Value::Null, |v| json!(v)))).collect::<serde_json::Map<_, _>>(),
                    "typical": STATS.iter().enumerate().map(|(k, s)| (s.to_string(), json!(base.of(m, p.weapon)[k] * mins))).collect::<serde_json::Map<_, _>>(),
                    "impact": parts[i].iter().sum::<f64>(),
                    "parts": TERMS.iter().enumerate().map(|(t, k)| (k.to_string(), json!(parts[i][t]))).collect::<serde_json::Map<_, _>>(),
                })
            }).collect::<Vec<_>>(),
        }));
    }
    battles.sort_by_key(|b| std::cmp::Reverse(b["start"].as_i64().unwrap_or(0)));

    let mut weapons: Vec<Value> = per_weapon
        .iter()
        .filter(|(_, v)| v.0 >= 5)
        .map(|(w, v)| {
            let n = v.0 as f64;
            json!({
                "weapon": keys.weapons.get(*w as usize).cloned().unwrap_or_default(),
                "result": rate(v.1, v.0),
                "impact": v.2.iter().sum::<f64>() / n,
                "parts": TERMS.iter().enumerate().map(|(t, k)| (k.to_string(), json!(v.2[t] / n))).collect::<serde_json::Map<_, _>>(),
                "per_min": STATS.iter().enumerate().map(|(k, s)| (s.to_string(), json!(v.3[k] / n))).collect::<serde_json::Map<_, _>>(),
                "typical_per_min": STATS.iter().enumerate().map(|(k, s)| (s.to_string(), json!(v.4[k] / n))).collect::<serde_json::Map<_, _>>(),
            })
        })
        .collect();
    weapons.sort_by_key(|w| std::cmp::Reverse(w["result"]["n"].as_u64().unwrap_or(0)));

    // tendencies over all decided battles (any lobby)
    let group = |key: &dyn Fn(&MyBattle, (usize, usize)) -> Option<String>| -> Vec<Value> {
        let mut g: HashMap<String, (usize, usize)> = HashMap::new();
        for (b, p) in decided.iter().zip(&positions) {
            if let Some(k) = key(b, *p) {
                let e = g.entry(k).or_insert((0, 0));
                e.0 += 1;
                e.1 += (b.result == "win") as usize;
            }
        }
        let mut v: Vec<(String, (usize, usize))> = g.into_iter().collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v.into_iter().map(|(k, (n, w))| json!({"key": k, "result": rate(w, n)})).collect()
    };
    let session_bucket = |i: usize| -> &'static str {
        match i {
            1 => "01",
            2..=3 => "02-03",
            4..=6 => "04-06",
            7..=10 => "07-10",
            11..=15 => "11-15",
            16..=25 => "16-25",
            _ => "26+",
        }
    };
    let local_hour = |t: i64| ((t + tz_minutes as i64 * 60).div_euclid(3600).rem_euclid(24) / 3 * 3) as u32;
    let tendencies = json!({
        "by_rule": group(&|b, _| (b.lobby == "xmatch").then(|| b.rule.clone())),
        "by_stage": group(&|b, _| (b.lobby == "xmatch").then(|| b.stage.clone())),
        "by_lobby": group(&|b, _| Some(b.lobby.clone())),
        "in_session": group(&|_, p| Some(session_bucket(p.0).to_string())),
        "losses_before": group(&|_, p| Some(format!("{}", p.1.min(4)))),
        "hour": group(&|b, _| Some(format!("{:02}", local_hour(b.start)))),
        "gear_mains": group(&|b, _| (b.gear.len() == 3).then(|| b.gear.iter().map(|g| g.first().cloned().unwrap_or_default()).collect::<Vec<_>>().join("/"))),
    });

    // gear at the player's level, for the player's most played weapons
    let mut top: Vec<(u16, usize)> = per_weapon.iter().map(|(w, v)| (*w, v.0)).collect();
    top.sort_by_key(|t| (std::cmp::Reverse(t.1), t.0));
    let gear: Vec<Value> = top
        .iter()
        .take(6)
        .filter_map(|(w, _)| {
            let key = keys.weapons.get(*w as usize)?;
            let t = model.gear.get(key)?;
            Some(json!({"weapon": key, "players": t.players, "abilities": t.shown()}))
        })
        .collect();

    // display names of every key the page shows (Japanese and English)
    let named = |kind: &str, ks: &mut dyn Iterator<Item = String>| -> serde_json::Map<String, Value> {
        ks.map(|k| {
            let v = crate::refdata::get(kind, &k).map(|n| json!({"ja": n.ja(), "en": n.en()})).unwrap_or_else(|| json!({"ja": k, "en": k}));
            (k, v)
        })
        .collect()
    };
    let mut type_names = serde_json::Map::new();
    for w in crate::refdata::list("weapon") {
        if let Some(t) = &w.kind {
            type_names.entry(t.key.clone()).or_insert_with(|| json!({"ja": t.ja(), "en": t.en()}));
        }
    }
    let names = json!({
        "weapon": named("weapon", &mut keys.weapons.iter().cloned()),
        "stage": named("stage", &mut keys.stages.iter().cloned()),
        "rule": named("rule", &mut MODES.iter().map(|m| m.to_string())),
        "lobby": named("lobby", &mut ["xmatch", "bankara_challenge", "bankara_open", "splatfest_challenge", "splatfest_open", "event", "regular", "private"].iter().map(|m| m.to_string())),
        "type": type_names,
        "ability": ABILITIES.iter().zip(statink3::ABILITY_NAMES.iter()).map(|(k, (ja, en, icon))| (k.to_string(), json!({"ja": ja, "en": en, "icon": format!("assets/skill/{icon}")}))).collect::<serde_json::Map<_, _>>(),
    });

    let n = n_parts.max(1) as f64;
    json!({
        "version": 1,
        "generated": chrono::Utc::now().to_rfc3339(),
        "names": names,
        "population": {
            "battles": model.battles, "band": model.band,
            "since": chrono::DateTime::from_timestamp(model.since as i64 * 3600, 0).map(|d| d.to_rfc3339()),
            "modes": model.report(),
        },
        "mine": {
            "battles": my.len(), "decided": decided.len(), "explained": battles.len(),
            "result": rate(decided.iter().filter(|b| b.result == "win").count(), decided.len()),
            "x_power": {"p10": powers.get(powers.len() / 10), "median": powers.get(powers.len() / 2), "p90": powers.get(powers.len() * 9 / 10)},
            "impact_parts": TERMS.iter().enumerate().map(|(t, k)| (k.to_string(), json!(overall_parts[t] / n))).collect::<serde_json::Map<_, _>>(),
            "weapons": weapons,
            "tendencies": tendencies,
        },
        "gear": gear,
        "battles": battles,
    })
}

// ------------------------------------------------------------------------------ native: files

/// What the native analysis is made from.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug)]
pub struct Options {
    /// X power band of the population (default: the player's own 10-90 % range, 100 wider each way)
    pub band: Option<(f32, f32)>,
    /// first day of the population's battles (hours since 1970; default 2025-01-01)
    pub since: u32,
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for Options {
    fn default() -> Self {
        Options { band: None, since: SINCE_DEFAULT }
    }
}

/// The team model and the typical players for the live page's battle review
/// (`crate::review::PlayersModel`, `data/models/eval/players.json`).
#[cfg(not(target_arch = "wasm32"))]
fn write_players_model(model: &BandModel) -> Result<()> {
    let mut rules = std::collections::BTreeMap::new();
    for (m, mode) in MODES.iter().enumerate() {
        let r = &model.rules[m];
        rules.insert(
            mode.to_string(),
            crate::review::PlayersRule { intercept: r.team[0], death: r.team[1], inked: r.team[2], accuracy: r.team_accuracy, typical: r.typical, weapons: r.weapons.iter().map(|(k, v)| (k.clone(), v.0)).collect() },
        );
    }
    let pm = crate::review::PlayersModel { version: 1, band: model.band, battles: model.battles, generated: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(), rules };
    let path = crate::config::data_dir().join(crate::review::PlayersModel::PATH);
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&path, serde_json::to_vec(&pm)?)?;
    Ok(())
}

/// Build the analysis from `<dir>/global.bin`, `mine.bin`, `mine.json` with a band made for the
/// player's own range; written to `<dir>/insights.json`.
#[cfg(not(target_arch = "wasm32"))]
pub fn build(dir: &Path, opt: &Options, progress: &mut dyn FnMut(&str)) -> Result<Value> {
    let global = statink3::read_table(&dir.join("global.bin"))?;
    let mine = statink3::read_table(&dir.join("mine.bin"))?;
    let my: Vec<MyBattle> = serde_json::from_slice(&std::fs::read(dir.join("mine.json"))?)?;
    let band = opt.band.unwrap_or_else(|| player_band(&mine));
    let model = band_model(&global, band, opt.since)?;
    progress(&format!("population: {} X Battles at X power {:.0}-{:.0}; models fitted", model.battles, band.0, band.1));
    write_players_model(&model)?;
    let doc = explain(&model, &mine, &my, chrono::Local::now().offset().local_minus_utc() / 60);
    progress(&format!("{} of your battles explained", doc["mine"]["explained"]));
    std::fs::write(dir.join("insights.json"), serde_json::to_vec(&doc)?)?;
    Ok(doc)
}

/// The bands a site ships: every range of X power from a hundred to a hundred that is 300 to 1000
/// wide, and everyone (1500-3500) for players without an X power. A player's own range (the
/// middle 80 % of their X powers and 100 more each way) is compared with the nearest: measured on
/// 3,320 battles of one player (own range 1982-2678, nearest band 2000-2700), the weights of the
/// models moved by 2 % at most and a player's impact by 1 % of its usual size
/// (`examples/insights_check.rs`).
pub fn band_grid() -> Vec<(f32, f32)> {
    let mut v = Vec::new();
    for lo in (1100..=3300).step_by(100) {
        for w in (300..=1000).step_by(100) {
            v.push((lo as f32, (lo + w) as f32));
        }
    }
    v.push((1500.0, 3500.0));
    v
}

/// The file of a band next to the index.
pub fn band_file(band: (f32, f32)) -> String {
    format!("bands/x{:.0}-{:.0}.json", band.0, band.1)
}

/// Every band of [`band_grid`] with enough battles, from `<dir>/global.bin`, written to
/// `<out>/global.json` (the index) and `<out>/bands/`. `threads` bands are fitted at a time.
#[cfg(not(target_arch = "wasm32"))]
pub fn build_global(dir: &Path, out: &Path, since: u32, threads: usize, progress: &(dyn Fn(&str) + Sync)) -> Result<GlobalIndex> {
    use rayon::prelude::*;
    let global = statink3::read_table(&dir.join("global.bin"))?;
    progress(&format!("{} ranked battles in the archive", global.battles.len()));
    std::fs::create_dir_all(out.join("bands"))?;
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads.max(1)).build()?;
    let grid = band_grid();
    let done: Vec<Result<Option<BandEntry>>> = pool.install(|| {
        grid.par_iter()
            .map(|&band| {
                let Ok(model) = band_model(&global, band, since) else { return Ok(None) };
                let file = band_file(band);
                std::fs::write(out.join(&file), serde_json::to_vec(&model)?)?;
                progress(&format!("X power {:.0}-{:.0}: {} battles", band.0, band.1, model.battles));
                Ok(Some(BandEntry { band: [band.0, band.1], battles: model.battles, file }))
            })
            .collect()
    });
    let mut bands = Vec::new();
    for d in done {
        bands.extend(d?);
    }
    if bands.is_empty() {
        bail!("no band has {MIN_POPULATION} battles: is global.bin the whole archive?");
    }
    let index = GlobalIndex { version: 1, generated: chrono::Utc::now().to_rfc3339(), source: "stat.ink battle results (https://stat.ink/downloads), CC BY 4.0".to_string(), since, bands };
    std::fs::write(out.join("global.json"), serde_json::to_vec_pretty(&index)?)?;
    Ok(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logistic_recovers_weights() {
        // y ~ Bernoulli(sigmoid(0.5 + 2 x1 - 1 x2)), deterministic pseudo-random inputs
        let mut x = Vec::new();
        let mut y = Vec::new();
        let mut s = 12345u64;
        let mut rnd = || {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((s >> 11) as f64) / ((1u64 << 53) as f64)
        };
        for _ in 0..20000 {
            let (a, b) = (rnd() * 2.0 - 1.0, rnd() * 2.0 - 1.0);
            let p = crate::logit::sigmoid(0.5 + 2.0 * a - b);
            x.extend([a, b]);
            y.push(if rnd() < p { 1.0 } else { 0.0 });
        }
        let w = fit_logistic(&x, 2, &y, 0.0);
        assert!((w[0] - 0.5).abs() < 0.1 && (w[1] - 2.0).abs() < 0.15 && (w[2] + 1.0).abs() < 0.15, "{w:?}");
        let (a, _) = cross_validate(&x, 2, &y, 1.0);
        assert!(a > 0.7 && a < 0.85, "{a}");
    }

    #[test]
    fn auc_of_perfect_and_tied_scores() {
        assert_eq!(auc(&[0.1, 0.2, 0.8, 0.9], &[0.0, 0.0, 1.0, 1.0]), 1.0);
        assert_eq!(auc(&[0.5, 0.5, 0.5, 0.5], &[0.0, 1.0, 0.0, 1.0]), 0.5);
    }

    #[test]
    fn since_default_is_2025() {
        let h = chrono::NaiveDate::from_ymd_opt(2025, 1, 1).unwrap().and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp() / 3600;
        assert_eq!(h as u32, SINCE_DEFAULT);
    }

    #[test]
    fn the_nearest_band_is_picked() {
        let entry = |lo: f32, hi: f32, n: usize| BandEntry { band: [lo, hi], battles: n, file: band_file((lo, hi)) };
        let index = GlobalIndex { version: 1, generated: String::new(), source: String::new(), since: SINCE_DEFAULT, bands: vec![entry(1800.0, 2200.0, 9000), entry(1900.0, 2500.0, 20000), entry(2000.0, 2400.0, 8000), entry(1500.0, 3500.0, 90000)] };
        assert_eq!(index.pick((1950.0, 2450.0)).unwrap().band, [1900.0, 2500.0]);
        assert_eq!(index.pick((2010.0, 2390.0)).unwrap().band, [2000.0, 2400.0]);
        // a player without an X power: everyone
        assert_eq!(index.pick((1500.0, 3500.0)).unwrap().band, [1500.0, 3500.0]);
        assert_eq!(band_file((1900.0, 2500.0)), "bands/x1900-2500.json");
    }

    #[test]
    fn gear_tallies_split_with_and_without() {
        let mut all = Tally::default();
        let mut with = Tally::default();
        for (won, imp, has) in [(true, 0.2, true), (false, -0.1, true), (true, 0.4, false), (true, 0.0, false)] {
            all.add(won, imp);
            if has {
                with.add(won, imp);
            }
        }
        let without = all.less(&with);
        assert_eq!((without.n, without.wins), (2, 2));
        let (mean, half) = without.stats();
        assert!((mean - 0.2).abs() < 1e-9 && half > 0.0);
    }
}
