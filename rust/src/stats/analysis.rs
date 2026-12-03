//! Statistics and per-battle situation tags over stat.ink-shaped battle records.
//!
//! Records come from stat.ink's public-feed export (reference material) or from capture-derived
//! battles converted with [`crate::statink::to_feed_json`]; the same code serves both.

use std::collections::HashMap;

use chrono::{DateTime, Datelike, FixedOffset, TimeZone, Timelike, Utc};
use serde_json::Value;

use crate::battle::Metrics;
use crate::refdata::{self, weapon_type_ja};

pub const WEEKDAY_JA: [&str; 7] = ["月", "火", "水", "木", "金", "土", "日"];

pub fn jst() -> FixedOffset {
    FixedOffset::east_opt(9 * 3600).unwrap()
}

fn name_of(d: &Value, lang: &str) -> String {
    let n = &d["name"];
    n[lang].as_str().or_else(|| n["en_US"].as_str()).or_else(|| d["key"].as_str()).unwrap_or("?").to_string()
}

fn opt_i32(v: &Value) -> Option<i32> {
    v.as_i64().map(|x| x as i32).or_else(|| v.as_f64().map(|x| x as i32))
}

fn opt_f64(v: &Value) -> Option<f64> {
    v.as_f64()
}

fn opt_ts(v: &Value) -> Option<i64> {
    v["time"].as_i64().or_else(|| v.as_i64())
}

// ---------------------------------------------------------------------- records
#[derive(Clone, Debug, Default)]
pub struct Weapon {
    pub key: String,
    pub name: String,
    pub name_en: String,
    pub type_key: String,
    pub type_name: String,
    pub sub: String,
    pub special: String,
}

impl Weapon {
    pub fn unknown() -> Self {
        Weapon { key: "?".into(), name: "?".into(), name_en: "?".into(), type_key: "?".into(), type_name: "?".into(), sub: "?".into(), special: "?".into() }
    }

    pub fn from_json(d: &Value) -> Self {
        if !d.is_object() {
            return Weapon::unknown();
        }
        let key = d["key"].as_str().unwrap_or("?").to_string();
        let t = &d["type"];
        let mut w = Weapon {
            name: name_of(d, "ja_JP"),
            name_en: name_of(d, "en_US"),
            type_key: t["key"].as_str().unwrap_or("?").to_string(),
            type_name: if t.is_object() { name_of(t, "ja_JP") } else { "?".into() },
            sub: if d["sub"].is_object() { name_of(&d["sub"], "ja_JP") } else { "?".into() },
            special: if d["special"].is_object() { name_of(&d["special"], "ja_JP") } else { "?".into() },
            key: key.clone(),
        };
        if let Some(n) = refdata::get("weapon", &key) {
            if w.type_key == "?" {
                if let Some(k) = &n.kind {
                    w.type_key = k.key.clone();
                    w.type_name = k.ja().to_string();
                }
            }
            if w.sub == "?" {
                if let Some(s) = &n.sub {
                    w.sub = s.ja().to_string();
                }
            }
            if w.special == "?" {
                if let Some(s) = &n.special {
                    w.special = s.ja().to_string();
                }
            }
            if w.name == "?" || w.name == key {
                w.name = n.ja().to_string();
            }
        }
        if w.type_name == "?" && w.type_key != "?" {
            w.type_name = weapon_type_ja(&w.type_key);
        }
        w
    }
}

#[derive(Clone, Debug, Default)]
pub struct Player {
    pub me: bool,
    pub name: String,
    pub weapon: Weapon,
    pub kill: Option<i32>,
    pub assist: Option<i32>,
    pub kill_or_assist: Option<i32>,
    pub death: Option<i32>,
    pub special: Option<i32>,
    pub inked: Option<i32>,
    pub rank_in_team: Option<u32>,
    pub disconnected: bool,
    pub crown: bool,
}

impl Player {
    pub fn from_json(d: &Value) -> Self {
        let kill = opt_i32(&d["kill"]);
        let assist = opt_i32(&d["assist"]);
        let ka = opt_i32(&d["kill_or_assist"]).or_else(|| kill.map(|k| k + assist.unwrap_or(0)));
        Player {
            me: d["me"].as_bool().unwrap_or(false) || d["me"].as_str() == Some("yes"),
            name: d["name"].as_str().unwrap_or("?").to_string(),
            weapon: Weapon::from_json(&d["weapon"]),
            kill,
            assist,
            kill_or_assist: ka,
            death: opt_i32(&d["death"]),
            special: opt_i32(&d["special"]),
            inked: opt_i32(&d["inked"]),
            rank_in_team: d["rank_in_team"].as_u64().map(|x| x as u32),
            disconnected: d["disconnected"].as_bool().unwrap_or(false),
            crown: d["crown"].as_bool().unwrap_or(false),
        }
    }
}

/// One battle in stat.ink's feed shape.
#[derive(Clone, Debug, Default)]
pub struct Record {
    pub id: String,
    pub url: String,
    pub lobby: String,
    pub rule: String,
    pub stage_key: String,
    pub stage: String,
    pub weapon: Weapon,
    pub result: String,
    pub knockout: Option<bool>,
    pub kill: Option<i32>,
    pub assist: Option<i32>,
    pub kill_or_assist: Option<i32>,
    pub death: Option<i32>,
    pub special: Option<i32>,
    pub inked: Option<i32>,
    pub rank_in_team: Option<u32>,
    pub our_count: Option<i32>,
    pub their_count: Option<i32>,
    pub our_percent: Option<f64>,
    pub their_percent: Option<f64>,
    pub our_inked: Option<i32>,
    pub their_inked: Option<i32>,
    pub x_power_before: Option<f64>,
    pub x_power_after: Option<f64>,
    pub bankara_power_before: Option<f64>,
    pub bankara_power_after: Option<f64>,
    pub medals: Vec<String>,
    pub start_at: Option<i64>,
    pub end_at: Option<i64>,
    pub our_members: Vec<Player>,
    pub their_members: Vec<Player>,
    /// capture-only metrics (present for records converted from extracted battles)
    pub capture: Option<Metrics>,
}

impl Record {
    pub fn from_json(d: &Value) -> Self {
        let kill = opt_i32(&d["kill"]);
        let assist = opt_i32(&d["assist"]);
        let ka = opt_i32(&d["kill_or_assist"]).or_else(|| kill.map(|k| k + assist.unwrap_or(0)));
        let stage = &d["stage"];
        Record {
            id: d["id"].as_str().or_else(|| d["uuid"].as_str()).unwrap_or("").to_string(),
            url: d["url"].as_str().unwrap_or("").to_string(),
            lobby: d["lobby"]["key"].as_str().unwrap_or("?").to_string(),
            rule: d["rule"]["key"].as_str().unwrap_or("?").to_string(),
            stage_key: stage["key"].as_str().unwrap_or("?").to_string(),
            stage: if stage.is_object() { name_of(stage, "ja_JP") } else { "?".into() },
            weapon: Weapon::from_json(&d["weapon"]),
            result: d["result"].as_str().unwrap_or("unknown").to_string(),
            knockout: d["knockout"].as_bool().or_else(|| d["knockout"].as_str().map(|s| s == "yes")),
            kill,
            assist,
            kill_or_assist: ka,
            death: opt_i32(&d["death"]),
            special: opt_i32(&d["special"]),
            inked: opt_i32(&d["inked"]),
            rank_in_team: d["rank_in_team"].as_u64().map(|x| x as u32),
            our_count: opt_i32(&d["our_team_count"]),
            their_count: opt_i32(&d["their_team_count"]),
            our_percent: opt_f64(&d["our_team_percent"]),
            their_percent: opt_f64(&d["their_team_percent"]),
            our_inked: opt_i32(&d["our_team_inked"]),
            their_inked: opt_i32(&d["their_team_inked"]),
            x_power_before: opt_f64(&d["x_power_before"]),
            x_power_after: opt_f64(&d["x_power_after"]),
            bankara_power_before: opt_f64(&d["bankara_power_before"]),
            bankara_power_after: opt_f64(&d["bankara_power_after"]),
            medals: d["medals"].as_array().map(|a| a.iter().filter_map(|m| m.as_str().map(|s| s.to_string())).collect()).unwrap_or_default(),
            start_at: opt_ts(&d["start_at"]),
            end_at: opt_ts(&d["end_at"]),
            our_members: d["our_team_members"].as_array().map(|a| a.iter().map(Player::from_json).collect()).unwrap_or_default(),
            their_members: d["their_team_members"].as_array().map(|a| a.iter().map(Player::from_json).collect()).unwrap_or_default(),
            capture: serde_json::from_value(d["capture_metrics"].clone()).ok(),
        }
    }

    /// Load a feed export: a JSON list, or an object with a `battles` list.
    pub fn load_feed(path: &std::path::Path) -> anyhow::Result<Vec<Record>> {
        let text = std::fs::read_to_string(path)?;
        let doc: Value = serde_json::from_str(&text)?;
        let rows = match &doc {
            Value::Array(a) => a.clone(),
            Value::Object(o) => o.get("battles").and_then(|b| b.as_array()).cloned().unwrap_or_default(),
            _ => Vec::new(),
        };
        Ok(rows.iter().map(Record::from_json).collect())
    }

    pub fn is_win(&self) -> bool {
        self.result == "win"
    }
    pub fn is_lose(&self) -> bool {
        self.result == "lose" || self.result == "exempted_lose"
    }
    /// Counts toward the win rate (draws/unknown excluded).
    pub fn counted(&self) -> bool {
        self.is_win() || self.is_lose()
    }
    pub fn rule_ja(&self) -> String {
        refdata::rule_ja(&self.rule).to_string()
    }
    pub fn lobby_ja(&self) -> String {
        refdata::lobby_ja(&self.lobby).to_string()
    }
    pub fn start_jst(&self) -> Option<DateTime<FixedOffset>> {
        self.start_at.and_then(|t| Utc.timestamp_opt(t, 0).single()).map(|d| d.with_timezone(&jst()))
    }
    pub fn duration_sec(&self) -> Option<i64> {
        match (self.start_at, self.end_at) {
            (Some(s), Some(e)) => Some(e - s),
            _ => None,
        }
    }
    pub fn me(&self) -> Option<&Player> {
        self.our_members.iter().find(|p| p.me)
    }
    pub fn teammates(&self) -> Vec<&Player> {
        self.our_members.iter().filter(|p| !p.me).collect()
    }
    pub fn is_knockout_loss(&self) -> bool {
        self.is_lose() && self.knockout == Some(true)
    }
    pub fn is_knockout_win(&self) -> bool {
        self.is_win() && self.knockout == Some(true)
    }
    pub fn power_before(&self) -> Option<f64> {
        self.x_power_before.or(self.bankara_power_before)
    }
    pub fn power_after(&self) -> Option<f64> {
        self.x_power_after.or(self.bankara_power_after)
    }
    pub fn ts(&self) -> i64 {
        self.start_at.unwrap_or(0)
    }
}

// ---------------------------------------------------------------------- helpers
/// Wilson score interval for a binomial proportion.
pub fn wilson(wins: usize, n: usize) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    let z = 1.96f64;
    let (w, n) = (wins as f64, n as f64);
    let p = w / n;
    let denom = 1.0 + z * z / n;
    let centre = p + z * z / (2.0 * n);
    let margin = z * (p * (1.0 - p) / n + z * z / (4.0 * n * n)).sqrt();
    ((centre - margin) / denom, (centre + margin) / denom)
}

pub fn mean<I: IntoIterator<Item = Option<f64>>>(xs: I) -> Option<f64> {
    let vals: Vec<f64> = xs.into_iter().flatten().collect();
    if vals.is_empty() {
        None
    } else {
        Some(vals.iter().sum::<f64>() / vals.len() as f64)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stat {
    Kill,
    Assist,
    Death,
    Special,
    Inked,
}

fn stat_of(b: &Record, s: Stat) -> Option<f64> {
    match s {
        Stat::Kill => b.kill,
        Stat::Assist => b.assist,
        Stat::Death => b.death,
        Stat::Special => b.special,
        Stat::Inked => b.inked,
    }
    .map(|v| v as f64)
}

#[derive(Clone, Debug, Default)]
pub struct Filter {
    pub lobby: Option<String>,
    pub rule: Option<String>,
    pub weapon: Option<String>,
    pub stage: Option<String>,
    pub since: Option<i64>,
    pub until: Option<i64>,
    pub last: Option<usize>,
}

pub fn filter_battles<'a>(battles: &[&'a Record], f: &Filter) -> Vec<&'a Record> {
    let mut out: Vec<&Record> = battles
        .iter()
        .copied()
        .filter(|b| f.lobby.as_deref().map_or(true, |l| b.lobby == l))
        .filter(|b| f.rule.as_deref().map_or(true, |r| b.rule == r))
        .filter(|b| f.weapon.as_deref().map_or(true, |w| b.weapon.key == w))
        .filter(|b| f.stage.as_deref().map_or(true, |s| b.stage_key == s))
        .filter(|b| f.since.map_or(true, |s| b.start_at.map_or(false, |t| t >= s)))
        .filter(|b| f.until.map_or(true, |u| b.start_at.map_or(false, |t| t <= u)))
        .collect();
    if let Some(n) = f.last {
        out.sort_by_key(|b| std::cmp::Reverse(b.ts()));
        out.truncate(n);
    }
    out
}

// ---------------------------------------------------------------------- buckets
#[derive(Clone, Debug)]
pub struct Bucket<'a> {
    pub key: String,
    pub label: String,
    pub battles: Vec<&'a Record>,
}

impl<'a> Bucket<'a> {
    pub fn new(key: &str, label: &str, battles: Vec<&'a Record>) -> Self {
        Bucket { key: key.to_string(), label: label.to_string(), battles }
    }
    pub fn n(&self) -> usize {
        self.battles.iter().filter(|b| b.counted()).count()
    }
    pub fn wins(&self) -> usize {
        self.battles.iter().filter(|b| b.is_win()).count()
    }
    pub fn losses(&self) -> usize {
        self.battles.iter().filter(|b| b.is_lose()).count()
    }
    pub fn win_rate(&self) -> Option<f64> {
        let n = self.n();
        if n == 0 { None } else { Some(self.wins() as f64 / n as f64) }
    }
    pub fn ci(&self) -> (f64, f64) {
        wilson(self.wins(), self.n())
    }
    pub fn ko_wins(&self) -> usize {
        self.battles.iter().filter(|b| b.is_knockout_win()).count()
    }
    pub fn ko_losses(&self) -> usize {
        self.battles.iter().filter(|b| b.is_knockout_loss()).count()
    }
    pub fn avg(&self, s: Stat) -> Option<f64> {
        mean(self.battles.iter().map(|b| stat_of(b, s)))
    }
    pub fn kd(&self) -> Option<f64> {
        match (self.avg(Stat::Kill), self.avg(Stat::Death)) {
            (Some(k), Some(d)) if d > 0.0 => Some(k / d),
            _ => None,
        }
    }
}

/// Group battles by a key, keeping first-seen order for ties, largest groups first.
pub fn group<'a>(battles: &[&'a Record], key: impl Fn(&Record) -> Option<String>, label: impl Fn(&Record) -> String, min_n: usize) -> Vec<Bucket<'a>> {
    let mut order: Vec<Bucket<'a>> = Vec::new();
    let mut pos: HashMap<String, usize> = HashMap::new();
    for b in battles {
        let Some(k) = key(b) else { continue };
        let i = *pos.entry(k.clone()).or_insert_with(|| {
            order.push(Bucket::new(&k, &label(b), Vec::new()));
            order.len() - 1
        });
        order[i].battles.push(b);
    }
    let mut out: Vec<Bucket<'a>> = order.into_iter().filter(|bk| bk.n() >= min_n).collect();
    out.sort_by(|a, b| b.n().cmp(&a.n()));
    out
}

// ---------------------------------------------------------------------- sessions
#[derive(Clone, Debug)]
pub struct Session<'a> {
    pub battles: Vec<&'a Record>, // chronological
}

impl<'a> Session<'a> {
    pub fn n(&self) -> usize {
        self.battles.len()
    }
    pub fn wins(&self) -> usize {
        self.battles.iter().filter(|b| b.is_win()).count()
    }
    pub fn win_rate(&self) -> f64 {
        let c = self.battles.iter().filter(|b| b.counted()).count();
        if c == 0 { 0.0 } else { self.wins() as f64 / c as f64 }
    }
}

pub fn split_sessions<'a>(battles: &[&'a Record], gap_minutes: i64) -> Vec<Session<'a>> {
    let mut chron: Vec<&Record> = battles.iter().copied().filter(|b| b.start_at.is_some()).collect();
    chron.sort_by_key(|b| b.ts());
    let mut sessions = Vec::new();
    let mut cur: Vec<&Record> = Vec::new();
    for b in chron {
        if let Some(last) = cur.last() {
            if b.ts() - last.ts() > gap_minutes * 60 {
                sessions.push(Session { battles: std::mem::take(&mut cur) });
            }
        }
        cur.push(b);
    }
    if !cur.is_empty() {
        sessions.push(Session { battles: cur });
    }
    sessions
}

/// Battles played right after `streak` consecutive losses inside the same session.
pub fn after_loss_streak<'a>(sessions: &[Session<'a>], streak: usize) -> Bucket<'a> {
    let mut bk = Bucket::new(&format!("after{streak}L"), &format!("{streak}連敗直後"), Vec::new());
    for s in sessions {
        let mut run = 0usize;
        for b in &s.battles {
            if run >= streak && b.counted() {
                bk.battles.push(b);
            }
            if b.is_lose() {
                run += 1;
            } else if b.counted() {
                run = 0;
            }
        }
    }
    bk
}

pub fn by_session_index<'a>(sessions: &[Session<'a>]) -> Vec<Bucket<'a>> {
    let bins: [(usize, usize); 4] = [(1, 5), (6, 10), (11, 20), (21, 999)];
    bins.iter()
        .map(|&(lo, hi)| {
            let label = if hi < 999 { format!("{lo}〜{hi}試合目") } else { format!("{lo}試合目以降") };
            let mut bk = Bucket::new(&format!("{lo}-{hi}"), &label, Vec::new());
            for s in sessions {
                for (i, b) in s.battles.iter().enumerate() {
                    let k = i + 1;
                    if lo <= k && k <= hi {
                        bk.battles.push(b);
                    }
                }
            }
            bk
        })
        .collect()
}

// ---------------------------------------------------------------------- streaks / trends
#[derive(Clone, Debug, Default)]
pub struct Streaks {
    pub current: usize,
    pub current_kind: Option<&'static str>,
    pub max_win: usize,
    pub max_lose: usize,
}

pub fn streaks(battles: &[&Record]) -> Streaks {
    let mut chron: Vec<&Record> = battles.iter().copied().filter(|b| b.counted()).collect();
    chron.sort_by_key(|b| b.ts());
    let (mut max_w, mut max_l, mut run_w, mut run_l) = (0, 0, 0, 0);
    for b in &chron {
        if b.is_win() {
            run_w += 1;
            run_l = 0;
        } else {
            run_l += 1;
            run_w = 0;
        }
        max_w = max_w.max(run_w);
        max_l = max_l.max(run_l);
    }
    let mut st = Streaks { max_win: max_w, max_lose: max_l, ..Default::default() };
    if let Some(last) = chron.last() {
        let kind_win = last.is_win();
        st.current_kind = Some(if kind_win { "win" } else { "lose" });
        st.current = chron.iter().rev().take_while(|b| b.is_win() == kind_win).count();
    }
    st
}

pub fn rolling_win_rate(battles: &[&Record], window: usize) -> Vec<(DateTime<FixedOffset>, f64)> {
    let mut chron: Vec<&Record> = battles.iter().copied().filter(|b| b.counted()).collect();
    chron.sort_by_key(|b| b.ts());
    let mut out = Vec::new();
    if chron.len() < window {
        return out;
    }
    for i in (window - 1)..chron.len() {
        let seg = &chron[i + 1 - window..=i];
        if let Some(d) = chron[i].start_jst() {
            out.push((d, seg.iter().filter(|b| b.is_win()).count() as f64 / window as f64));
        }
    }
    out
}

pub fn power_history(battles: &[&Record], rule: &str) -> Vec<(DateTime<FixedOffset>, f64)> {
    let mut chron: Vec<&Record> = battles.to_vec();
    chron.sort_by_key(|b| b.ts());
    chron
        .iter()
        .filter(|b| b.rule == rule)
        .filter_map(|b| {
            let p = b.power_after().or(b.power_before())?;
            Some((b.start_jst()?, p))
        })
        .collect()
}

/// Slope in power units per battle.
pub fn linear_slope(points: &[(DateTime<FixedOffset>, f64)]) -> Option<f64> {
    let n = points.len();
    if n < 5 {
        return None;
    }
    let nf = n as f64;
    let mx = (0..n).map(|x| x as f64).sum::<f64>() / nf;
    let my = points.iter().map(|p| p.1).sum::<f64>() / nf;
    let sxx: f64 = (0..n).map(|x| (x as f64 - mx).powi(2)).sum();
    let sxy: f64 = points.iter().enumerate().map(|(x, p)| (x as f64 - mx) * (p.1 - my)).sum();
    if sxx == 0.0 { None } else { Some(sxy / sxx) }
}

// ---------------------------------------------------------------------- team / benchmarks
#[derive(Clone, Debug, Default)]
pub struct Contribution {
    pub n: usize,
    pub my_kill_share: Option<f64>,
    pub my_death_share: Option<f64>,
    pub my_inked_share: Option<f64>,
    /// index = rank_in_team (1..=4)
    pub rank_dist_win: [usize; 5],
    pub rank_dist_lose: [usize; 5],
    pub my_death_minus_team_win: Option<f64>,
    pub my_death_minus_team_lose: Option<f64>,
}

pub fn contribution(battles: &[&Record]) -> Contribution {
    let (mut ks, mut ds, mut ins) = (Vec::new(), Vec::new(), Vec::new());
    let (mut dw, mut dl) = (Vec::new(), Vec::new());
    let mut c = Contribution::default();
    for b in battles {
        let mates = b.teammates();
        let Some(kill) = b.kill else { continue };
        if mates.is_empty() {
            continue;
        }
        c.n += 1;
        let tk = kill + mates.iter().map(|p| p.kill.unwrap_or(0)).sum::<i32>();
        let td = b.death.unwrap_or(0) + mates.iter().map(|p| p.death.unwrap_or(0)).sum::<i32>();
        let ti = b.inked.unwrap_or(0) + mates.iter().map(|p| p.inked.unwrap_or(0)).sum::<i32>();
        if tk > 0 {
            ks.push(kill as f64 / tk as f64);
        }
        if td > 0 {
            ds.push(b.death.unwrap_or(0) as f64 / td as f64);
        }
        if ti > 0 {
            ins.push(b.inked.unwrap_or(0) as f64 / ti as f64);
        }
        if let Some(r) = b.rank_in_team.filter(|r| (1..=4).contains(r)) {
            if b.is_win() {
                c.rank_dist_win[r as usize] += 1;
            } else {
                c.rank_dist_lose[r as usize] += 1;
            }
        }
        let mate_d = mean(mates.iter().map(|p| p.death.map(|d| d as f64)));
        if let (Some(md), Some(d)) = (mate_d, b.death) {
            if b.is_win() { dw.push(d as f64 - md) } else { dl.push(d as f64 - md) }
        }
    }
    c.my_kill_share = mean(ks.into_iter().map(Some));
    c.my_death_share = mean(ds.into_iter().map(Some));
    c.my_inked_share = mean(ins.into_iter().map(Some));
    c.my_death_minus_team_win = mean(dw.into_iter().map(Some));
    c.my_death_minus_team_lose = mean(dl.into_iter().map(Some));
    c
}

#[derive(Clone, Debug, Default)]
pub struct WeaponBenchmark {
    pub weapon_key: String,
    pub weapon_name: String,
    pub my_n: usize,
    pub my_kill: Option<f64>,
    pub my_death: Option<f64>,
    pub my_special: Option<f64>,
    pub my_inked: Option<f64>,
    pub others_n: usize,
    pub others_kill: Option<f64>,
    pub others_death: Option<f64>,
    pub others_special: Option<f64>,
    pub others_inked: Option<f64>,
}

/// Compare my per-battle numbers with other players using the same weapon seen in my matches.
pub fn weapon_benchmark(battles: &[&Record], weapon_key: &str) -> WeaponBenchmark {
    let mine: Vec<&Record> = battles.iter().copied().filter(|b| b.weapon.key == weapon_key).collect();
    let mut others: Vec<&Player> = Vec::new();
    for b in battles {
        for p in b.our_members.iter().chain(b.their_members.iter()) {
            if !p.me && p.weapon.key == weapon_key && p.kill.is_some() && !p.disconnected {
                others.push(p);
            }
        }
    }
    WeaponBenchmark {
        weapon_key: weapon_key.to_string(),
        weapon_name: mine.first().map(|b| b.weapon.name.clone()).unwrap_or_else(|| weapon_key.to_string()),
        my_n: mine.len(),
        my_kill: mean(mine.iter().map(|b| b.kill.map(|v| v as f64))),
        my_death: mean(mine.iter().map(|b| b.death.map(|v| v as f64))),
        my_special: mean(mine.iter().map(|b| b.special.map(|v| v as f64))),
        my_inked: mean(mine.iter().map(|b| b.inked.map(|v| v as f64))),
        others_n: others.len(),
        others_kill: mean(others.iter().map(|p| p.kill.map(|v| v as f64))),
        others_death: mean(others.iter().map(|p| p.death.map(|v| v as f64))),
        others_special: mean(others.iter().map(|p| p.special.map(|v| v as f64))),
        others_inked: mean(others.iter().map(|p| p.inked.map(|v| v as f64))),
    }
}

fn type_buckets<'a>(battles: &[&'a Record], side: impl Fn(&'a Record) -> Vec<&'a Player>, prefix: &str) -> Vec<Bucket<'a>> {
    let mut order: Vec<Bucket<'a>> = Vec::new();
    let mut pos: HashMap<String, usize> = HashMap::new();
    for b in battles {
        let mut types: Vec<String> = side(b).iter().map(|p| p.weapon.type_key.clone()).collect();
        types.sort();
        types.dedup();
        for t in types {
            let i = *pos.entry(t.clone()).or_insert_with(|| {
                order.push(Bucket::new(&t, &format!("{prefix}{}あり", weapon_type_ja(&t)), Vec::new()));
                order.len() - 1
            });
            order[i].battles.push(b);
        }
    }
    order.sort_by(|a, b| b.n().cmp(&a.n()));
    order
}

/// Win rate depending on which weapon types the enemy team had.
pub fn enemy_type_buckets<'a>(battles: &[&'a Record]) -> Vec<Bucket<'a>> {
    type_buckets(battles, |b| b.their_members.iter().collect(), "敵に")
}

pub fn ally_type_buckets<'a>(battles: &[&'a Record]) -> Vec<Bucket<'a>> {
    type_buckets(battles, |b| b.teammates(), "味方に")
}

pub fn enemy_special_buckets<'a>(battles: &[&'a Record]) -> Vec<Bucket<'a>> {
    let mut order: Vec<Bucket<'a>> = Vec::new();
    let mut pos: HashMap<String, usize> = HashMap::new();
    for b in battles {
        let mut sps: Vec<String> = b.their_members.iter().map(|p| p.weapon.special.clone()).collect();
        sps.sort();
        sps.dedup();
        for sp in sps {
            let i = *pos.entry(sp.clone()).or_insert_with(|| {
                order.push(Bucket::new(&sp, &format!("敵に{sp}あり"), Vec::new()));
                order.len() - 1
            });
            order[i].battles.push(b);
        }
    }
    order.sort_by(|a, b| b.n().cmp(&a.n()));
    order
}

// ---------------------------------------------------------------------- summary
pub fn is_close(b: &Record) -> bool {
    if b.knockout == Some(true) {
        return false;
    }
    if let (Some(o), Some(t)) = (b.our_count, b.their_count) {
        return (o - t).abs() <= 10;
    }
    if let (Some(o), Some(t)) = (b.our_percent, b.their_percent) {
        return (o - t).abs() <= 5.0;
    }
    false
}

pub struct Summary<'a> {
    pub battles: Vec<&'a Record>,
    pub overall: Bucket<'a>,
    pub by_rule: Vec<Bucket<'a>>,
    pub by_lobby: Vec<Bucket<'a>>,
    pub by_weapon: Vec<Bucket<'a>>,
    pub by_stage: Vec<Bucket<'a>>,
    pub by_rule_stage: Vec<(String, Vec<Bucket<'a>>)>,
    pub by_hour: Vec<Bucket<'a>>,
    pub by_weekday: Vec<Bucket<'a>>,
    pub win_split: Bucket<'a>,
    pub lose_split: Bucket<'a>,
    pub streaks: Streaks,
    pub rolling: Vec<(DateTime<FixedOffset>, f64)>,
    pub sessions: Vec<Session<'a>>,
    pub after_2l: Bucket<'a>,
    pub after_3l: Bucket<'a>,
    pub by_session_index: Vec<Bucket<'a>>,
    pub contribution: Contribution,
    pub benchmarks: Vec<WeaponBenchmark>,
    pub enemy_types: Vec<Bucket<'a>>,
    pub ally_types: Vec<Bucket<'a>>,
    pub enemy_specials: Vec<Bucket<'a>>,
    pub power: Vec<(String, Vec<(DateTime<FixedOffset>, f64)>)>,
    pub power_slope_last50: Vec<(String, Option<f64>)>,
    pub medals: Vec<(String, usize)>,
    pub close_losses: usize,
    pub ko_losses: usize,
    pub close_wins: usize,
    pub ko_wins: usize,
}

impl<'a> Summary<'a> {
    pub fn period(&self) -> Option<(DateTime<FixedOffset>, DateTime<FixedOffset>)> {
        let ts: Vec<DateTime<FixedOffset>> = self.battles.iter().filter_map(|b| b.start_jst()).collect();
        let lo = ts.iter().min()?;
        let hi = ts.iter().max()?;
        Some((*lo, *hi))
    }
}

pub fn summarize<'a>(battles: &[&'a Record], benchmark_weapons: usize) -> Summary<'a> {
    let counted: Vec<&Record> = battles.iter().copied().filter(|b| b.counted()).collect();
    let by_rule = group(&counted, |b| Some(b.rule.clone()), |b| b.rule_ja(), 1);
    let by_weapon = group(&counted, |b| Some(b.weapon.key.clone()), |b| b.weapon.name.clone(), 1);
    let by_rule_stage: Vec<(String, Vec<Bucket<'a>>)> = by_rule.iter().map(|bk| (bk.key.clone(), group(&bk.battles, |b| Some(b.stage_key.clone()), |b| b.stage.clone(), 1))).collect();
    let mut by_hour = group(&counted, |b| b.start_jst().map(|d| format!("{:02}", d.hour())), |b| format!("{:02}時台", b.start_jst().map(|d| d.hour()).unwrap_or(0)), 1);
    by_hour.sort_by(|a, b| a.key.cmp(&b.key));
    let mut by_weekday = group(
        &counted,
        |b| b.start_jst().map(|d| format!("{}", d.weekday().num_days_from_monday())),
        |b| WEEKDAY_JA[b.start_jst().map(|d| d.weekday().num_days_from_monday() as usize).unwrap_or(0)].to_string(),
        1,
    );
    by_weekday.sort_by(|a, b| a.key.cmp(&b.key));
    let sessions = split_sessions(&counted, 30);
    let power: Vec<(String, Vec<(DateTime<FixedOffset>, f64)>)> = ["area", "yagura", "hoko", "asari"]
        .iter()
        .map(|r| (r.to_string(), power_history(battles, r)))
        .filter(|(_, pts)| !pts.is_empty())
        .collect();
    let power_slope_last50 = power.iter().map(|(r, pts)| (r.clone(), linear_slope(&pts[pts.len().saturating_sub(50)..]))).collect();
    let main_weapons: Vec<String> = by_weapon.iter().take(benchmark_weapons).map(|bk| bk.key.clone()).collect();
    let mut medal_counts: HashMap<String, usize> = HashMap::new();
    for b in &counted {
        for m in &b.medals {
            *medal_counts.entry(m.clone()).or_insert(0) += 1;
        }
    }
    let mut medals: Vec<(String, usize)> = medal_counts.into_iter().collect();
    medals.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Summary {
        battles: battles.to_vec(),
        overall: Bucket::new("all", "全体", counted.clone()),
        by_lobby: group(&counted, |b| Some(b.lobby.clone()), |b| b.lobby_ja(), 1),
        by_stage: group(&counted, |b| Some(b.stage_key.clone()), |b| b.stage.clone(), 1),
        by_rule_stage,
        by_hour,
        by_weekday,
        win_split: Bucket::new("win", "勝ち試合", counted.iter().copied().filter(|b| b.is_win()).collect()),
        lose_split: Bucket::new("lose", "負け試合", counted.iter().copied().filter(|b| b.is_lose()).collect()),
        streaks: streaks(&counted),
        rolling: rolling_win_rate(&counted, 20),
        after_2l: after_loss_streak(&sessions, 2),
        after_3l: after_loss_streak(&sessions, 3),
        by_session_index: by_session_index(&sessions),
        contribution: contribution(&counted),
        benchmarks: main_weapons.iter().map(|w| weapon_benchmark(battles, w)).collect(),
        enemy_types: enemy_type_buckets(&counted),
        ally_types: ally_type_buckets(&counted),
        enemy_specials: enemy_special_buckets(&counted),
        power,
        power_slope_last50,
        medals,
        close_losses: counted.iter().filter(|b| b.is_lose() && is_close(b)).count(),
        ko_losses: counted.iter().filter(|b| b.is_knockout_loss()).count(),
        close_wins: counted.iter().filter(|b| b.is_win() && is_close(b)).count(),
        ko_wins: counted.iter().filter(|b| b.is_knockout_win()).count(),
        sessions,
        by_rule,
        by_weapon,
    }
}

// ---------------------------------------------------------------------- situation (戦況分析)
#[derive(Clone, Debug, Default)]
pub struct Situation {
    pub tags: Vec<String>,
    pub notes: Vec<String>,
    pub score: String,
    pub headline: String,
}

pub fn score_text(b: &Record) -> String {
    if b.knockout == Some(true) {
        return "KO".into();
    }
    if let (Some(o), Some(t)) = (b.our_count, b.their_count) {
        return format!("{o}-{t}");
    }
    if let (Some(o), Some(t)) = (b.our_percent, b.their_percent) {
        return format!("{o:.1}%-{t:.1}%");
    }
    String::new()
}

pub fn classify(b: &Record) -> Situation {
    let mut s = Situation::default();
    let mates = b.teammates();
    let res = match b.result.as_str() {
        "win" => "WIN",
        "lose" => "LOSE",
        "exempted_lose" => "LOSE(免除)",
        "draw" => "DRAW",
        other => other,
    };
    s.score = score_text(b);
    s.headline = format!("{res} {}", s.score).trim().to_string();
    if b.knockout == Some(true) {
        s.tags.push(if b.is_win() { "KO勝ち" } else { "KO負け" }.into());
    } else if is_close(b) {
        s.tags.push("僅差".into());
    } else if let (true, Some(o), Some(t)) = (b.counted(), b.our_count, b.their_count) {
        if (o - t).abs() >= 40 {
            s.tags.push("大差".into());
        }
    }
    if let Some(d) = b.death {
        if !mates.is_empty() {
            let mate_deaths: Vec<i32> = mates.iter().filter_map(|p| p.death).collect();
            if let Some(mx) = mate_deaths.iter().max() {
                if d >= *mx && d >= 7 {
                    s.tags.push("デス過多".into());
                    s.notes.push(format!("自分のデス{d}がチーム最多"));
                }
            }
            if d <= 2 && b.kill.unwrap_or(0) >= 5 {
                s.tags.push("生存◎".into());
            }
        }
    }
    if b.kill == Some(0) && b.assist == Some(0) && b.counted() {
        s.tags.push("ノーキル".into());
    }
    if b.special == Some(0) && b.duration_sec().unwrap_or(0) >= 150 {
        s.tags.push("スペシャル0回".into());
        s.notes.push("試合時間に対してスペシャルが一度も使えていない".into());
    }
    if b.rank_in_team == Some(4) && b.is_lose() {
        s.tags.push("貢献度最下位".into());
    }
    if b.rank_in_team == Some(1) {
        s.tags.push("チームMVP".into());
    }
    if mates.iter().any(|p| p.disconnected) {
        s.tags.push("味方切断".into());
    }
    if b.their_members.iter().any(|p| p.disconnected) {
        s.tags.push("敵切断".into());
    }
    if let (Some(ti), Some(oi)) = (b.their_inked.filter(|v| *v > 0), b.our_inked.filter(|v| *v > 0)) {
        if b.counted() {
            if (oi as f64) < ti as f64 * 0.8 {
                s.tags.push("塗り負け".into());
            } else if oi as f64 > ti as f64 * 1.2 {
                s.tags.push("塗り勝ち".into());
            }
        }
    }
    if let Some(k) = b.kill {
        if !mates.is_empty() && !b.their_members.is_empty() {
            let team_k = k + mates.iter().map(|p| p.kill.unwrap_or(0)).sum::<i32>();
            let their_k: i32 = b.their_members.iter().map(|p| p.kill.unwrap_or(0)).sum();
            if b.is_lose() && their_k > 0 && team_k >= their_k {
                s.tags.push("キル勝ち負け".into());
                s.notes.push(format!("キル数は上回った({team_k} vs {their_k})がカウント負け。オブジェクト関与が課題"));
            }
            if b.is_win() && team_k < their_k {
                s.tags.push("キル負け勝ち".into());
            }
        }
    }
    if b.duration_sec().unwrap_or(0) >= 310 && b.knockout != Some(true) {
        s.tags.push("延長戦".into());
    }
    if let Some(m) = &b.capture {
        if m.alive_disadv_frac.unwrap_or(0.0) >= 0.35 {
            s.tags.push("人数不利長".into());
        }
        if m.wipes_against >= 2 {
            s.tags.push(format!("被全滅{}", m.wipes_against));
        }
        if m.early_deaths >= 1 {
            s.tags.push("開幕デス".into());
        }
        if b.is_lose() && m.lead_frac.unwrap_or(0.0) >= 0.5 {
            s.tags.push("逆転負け".into());
        }
        if b.is_win() && m.behind_frac.unwrap_or(0.0) >= 0.5 {
            s.tags.push("逆転勝ち".into());
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rec(result: &str, rule: &str, stage: &str, death: i32, t: i64) -> Record {
        Record::from_json(&json!({
            "id": format!("{t}"), "lobby": {"key": "xmatch"}, "rule": {"key": rule}, "stage": {"key": stage, "name": {"ja_JP": stage}},
            "weapon": {"key": "rapid"}, "result": result, "knockout": false, "kill": 5, "assist": 1, "death": death, "special": 3, "inked": 1000,
            "rank_in_team": 2, "our_team_count": 80, "their_team_count": 75, "start_at": {"time": t}, "end_at": {"time": t + 200},
            "our_team_members": [{"me": true, "kill": 5, "death": death, "weapon": {"key": "rapid"}}, {"me": false, "kill": 4, "death": 3, "weapon": {"key": "sshooter", "type": {"key": "shooter"}}}],
            "their_team_members": [{"me": false, "kill": 9, "death": 5, "weapon": {"key": "hydra", "type": {"key": "spinner"}}}]
        }))
    }

    #[test]
    fn wilson_and_buckets() {
        let (lo, hi) = wilson(50, 100);
        assert!(lo > 0.40 && lo < 0.41 && hi > 0.59 && hi < 0.60);
        let recs: Vec<Record> = (0..10i64).map(|i| rec(if i % 2 == 0 { "win" } else { "lose" }, "area", "gonzui", i as i32, 1_700_000_000 + i * 600)).collect();
        let refs: Vec<&Record> = recs.iter().collect();
        let s = summarize(&refs, 3);
        assert_eq!(s.overall.n(), 10);
        assert_eq!(s.overall.wins(), 5);
        assert_eq!(s.by_rule.len(), 1);
        assert_eq!(s.sessions.len(), 1);
        assert_eq!(s.streaks.max_lose, 1);
        assert!(s.enemy_types.iter().any(|b| b.key == "spinner"));
        let sit = classify(&recs[9]);
        assert!(sit.tags.contains(&"デス過多".to_string()));
        assert!(sit.tags.contains(&"僅差".to_string()));
        assert_eq!(sit.headline, "LOSE 80-75");
    }

    #[test]
    fn weapon_fills_from_refdata() {
        let w = Weapon::from_json(&json!({"key": "rapid"}));
        assert_eq!(w.type_key, "blaster");
        assert!(w.name != "?");
    }
}
