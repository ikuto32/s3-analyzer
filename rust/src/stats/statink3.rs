//! stat.ink's Splatoon 3 battle data, for the win/loss models: the public CSV archive of everyone's
//! battles (https://stat.ink/downloads, one file per day; schema: the fetus-hina/stat.ink wiki page
//! "Spl3 - CSV Schema - Battle") and a user's own export (one battle JSON per line, gzip; what the
//! app reports, with each player's gear piece by piece). Both become one compact table of ranked
//! battles (`Battle`: the battle and its 8 players' weapons, kills, assists, deaths, specials, turf
//! inked and ability points), written to a file of fixed-size records.
//!
//! In the CSV, team A (alpha) player 1 is the user who posted the battle; statistics of "players
//! in general" leave that slot out (stat.ink's own advice), the user's export puts the user there.

use std::collections::HashMap;
use std::io::BufRead;
#[cfg(not(target_arch = "wasm32"))]
use std::io::{Read, Write};
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

#[cfg(not(target_arch = "wasm32"))]
use anyhow::{anyhow, bail, Context};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

// the gear abilities (keys, names, icons) live in the core, for the browser build's gear readers
pub use crate::refdata::{ability_index, ABILITIES, ABILITY_NAMES, N_AB};

/// Lobbies and rules kept: ranked battles (X Battle, Anarchy Series/Open) of the four ranked rules.
pub const LOBBIES: [&str; 3] = ["xmatch", "bankara_challenge", "bankara_open"];
pub const MODES: [&str; 4] = ["area", "yagura", "hoko", "asari"];

/// One player of a battle. 255 / 65535 = not known.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Player {
    /// index into `Keys::weapons`
    pub weapon: u16,
    pub kill: u8,
    pub assist: u8,
    pub death: u8,
    pub special: u8,
    pub inked: u16,
    /// ability points per `ABILITIES`
    pub ap: [u8; N_AB],
}

impl Default for Player {
    fn default() -> Self {
        Player { weapon: u16::MAX, kill: 255, assist: 255, death: 255, special: 255, inked: u16::MAX, ap: [0; N_AB] }
    }
}

/// One ranked battle. Players 0-3 are team A (the poster's team; in the user's export, the user
/// first), 4-7 team B.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battle {
    /// start of the battle's 2-hour schedule window, hours since 1970 (UTC)
    pub period: u32,
    /// index into `LOBBIES`
    pub lobby: u8,
    /// index into `MODES`
    pub mode: u8,
    /// index into `Keys::stages`
    pub stage: u8,
    pub flags: u8,
    /// length of the battle, seconds
    pub time: u16,
    /// the poster's X power / Anarchy power (NaN: not known)
    pub power: f32,
    /// counts of team A and B at the end (255: not known)
    pub count: [u8; 2],
    pub players: [Player; 8],
}

pub const F_A_WON: u8 = 1;
pub const F_KNOCKOUT: u8 = 2;
/// from the user's own export (else from the public archive)
pub const F_MINE: u8 = 4;

impl Battle {
    pub fn a_won(&self) -> bool {
        self.flags & F_A_WON != 0
    }
}

/// Size of one record in the table file (packed little-endian, see `write_record`).
pub const RECORD: usize = 16 + 8 * (8 + N_AB);

/// The key tables a table file's indices refer to.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Keys {
    pub weapons: Vec<String>,
    pub stages: Vec<String>,
    #[serde(skip)]
    weapon_ix: HashMap<String, u16>,
    #[serde(skip)]
    stage_ix: HashMap<String, u8>,
}

impl Keys {
    fn weapon(&mut self, key: &str) -> u16 {
        if key.is_empty() {
            return u16::MAX;
        }
        if let Some(&i) = self.weapon_ix.get(key) {
            return i;
        }
        let i = self.weapons.len() as u16;
        self.weapons.push(key.to_string());
        self.weapon_ix.insert(key.to_string(), i);
        i
    }

    fn stage(&mut self, key: &str) -> u8 {
        if let Some(&i) = self.stage_ix.get(key) {
            return i;
        }
        let i = self.stages.len() as u8;
        self.stages.push(key.to_string());
        self.stage_ix.insert(key.to_string(), i);
        i
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn reindex(&mut self) {
        self.weapon_ix = self.weapons.iter().enumerate().map(|(i, k)| (k.clone(), i as u16)).collect();
        self.stage_ix = self.stages.iter().enumerate().map(|(i, k)| (k.clone(), i as u8)).collect();
    }
}

/// A table: the battles and their key tables.
#[derive(Clone, Debug, Default)]
pub struct Table {
    pub keys: Keys,
    pub battles: Vec<Battle>,
}

// ------------------------------------------------------------------------------ the CSV archive

/// The fields of one CSV line (RFC 4180: quoted fields, "" inside quotes).
pub fn csv_fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' {
            quoted = true;
        } else if c == ',' {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    out.push(cur);
    out
}

/// Ability points of a player from the CSV's abilities JSON (`{"swim_speed_up":1.6,"comeback":true}`).
pub fn ap_of_json(s: &str) -> [u8; N_AB] {
    let mut ap = [0u8; N_AB];
    let Ok(Value::Object(m)) = serde_json::from_str::<Value>(s) else { return ap };
    for (k, v) in m {
        let Some(i) = ability_index(&k) else { continue };
        ap[i] = match v {
            Value::Bool(true) => 10,
            Value::Number(n) => (n.as_f64().unwrap_or(0.0) * 10.0).round().clamp(0.0, 255.0) as u8,
            _ => 0,
        };
    }
    ap
}

#[cfg(not(target_arch = "wasm32"))]
fn period_hours(iso: &str) -> Option<u32> {
    chrono::DateTime::parse_from_rfc3339(iso.trim()).ok().map(|t| (t.timestamp() / 3600) as u32)
}

#[cfg(not(target_arch = "wasm32"))]
fn u8_of(s: &str) -> u8 {
    s.trim().parse::<u32>().map(|v| v.min(254) as u8).unwrap_or(255)
}

#[cfg(not(target_arch = "wasm32"))]
fn u16_of(s: &str) -> u16 {
    s.trim().parse::<u32>().map(|v| v.min(65534) as u16).unwrap_or(u16::MAX)
}

/// Column positions taken from a file's header comment ("# season,period,...").
#[cfg(not(target_arch = "wasm32"))]
struct Columns {
    ix: HashMap<String, usize>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Columns {
    fn from_header(line: &str) -> Columns {
        let names = csv_fields(line.trim_start_matches('#').trim());
        Columns { ix: names.into_iter().enumerate().map(|(i, n)| (n.trim().to_string(), i)).collect() }
    }

    fn get<'a>(&self, f: &'a [String], name: &str) -> &'a str {
        self.ix.get(name).and_then(|&i| f.get(i)).map(|s| s.as_str()).unwrap_or("")
    }
}

/// Battles of one day's CSV text (ranked lobbies and rules only).
#[cfg(not(target_arch = "wasm32"))]
fn parse_csv_day(text: &str, keys: &mut Keys) -> Vec<Battle> {
    let mut cols: Option<Columns> = None;
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with('#') {
            if line.contains("season") && line.contains("A1-weapon") {
                cols = Some(Columns::from_header(line));
            }
            continue;
        }
        let Some(c) = &cols else { continue };
        if line.trim().is_empty() {
            continue;
        }
        let f = csv_fields(line);
        let Some(lobby) = LOBBIES.iter().position(|l| *l == c.get(&f, "lobby")) else { continue };
        let Some(mode) = MODES.iter().position(|m| *m == c.get(&f, "mode")) else { continue };
        let Some(period) = period_hours(c.get(&f, "period")) else { continue };
        let win = c.get(&f, "win");
        if win != "alpha" && win != "bravo" {
            continue;
        }
        let mut b = Battle {
            period,
            lobby: lobby as u8,
            mode: mode as u8,
            stage: keys.stage(c.get(&f, "stage")),
            flags: if win == "alpha" { F_A_WON } else { 0 } | if c.get(&f, "knockout").eq_ignore_ascii_case("true") { F_KNOCKOUT } else { 0 },
            time: u16_of(c.get(&f, "time")),
            power: c.get(&f, "power").trim().parse::<f32>().unwrap_or(f32::NAN),
            count: [u8_of(c.get(&f, "alpha-count")), u8_of(c.get(&f, "bravo-count"))],
            players: [Player::default(); 8],
        };
        for (pi, tag) in ["A1", "A2", "A3", "A4", "B1", "B2", "B3", "B4"].iter().enumerate() {
            let g = |k: &str| c.get(&f, &format!("{tag}-{k}")).to_string();
            b.players[pi] = Player {
                weapon: keys.weapon(g("weapon").trim()),
                kill: u8_of(&g("kill")),
                assist: u8_of(&g("assist")),
                death: u8_of(&g("death")),
                special: u8_of(&g("special")),
                inked: u16_of(&g("inked")),
                ap: ap_of_json(&g("abilities")),
            };
        }
        out.push(b);
    }
    out
}

/// Room set aside for a day's text before it is read: the size the archive states for it, up to
/// 256 MiB. The size is the archive's own word (a damaged or made-up one can state anything);
/// a day that is larger still reads whole.
#[cfg(not(target_arch = "wasm32"))]
fn day_room(stated: u64) -> usize {
    stated.min(256 << 20) as usize
}

/// Every ranked battle of stat.ink's CSV archive (`battle-results-csv.zip`, one CSV per day).
#[cfg(not(target_arch = "wasm32"))]
pub fn read_archive(zip_path: &Path, keys: &mut Keys, progress: &mut dyn FnMut(&str)) -> Result<Vec<Battle>> {
    let file = std::fs::File::open(zip_path).with_context(|| format!("{}", zip_path.display()))?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))?;
    let mut names: Vec<String> = (0..zip.len()).filter_map(|i| zip.by_index(i).ok().map(|e| e.name().to_string())).filter(|n| n.ends_with(".csv")).collect();
    names.sort();
    // read a batch of days, parse them in parallel (each with its own key table, merged after)
    let mut out = Vec::new();
    let batch = 32;
    for (bi, chunk) in names.chunks(batch).enumerate() {
        let mut texts = Vec::with_capacity(chunk.len());
        for n in chunk {
            let mut e = zip.by_name(n)?;
            let mut s = String::with_capacity(day_room(e.size()));
            e.read_to_string(&mut s).with_context(|| n.clone())?;
            texts.push(s);
        }
        use rayon::prelude::*;
        let parts: Vec<(Keys, Vec<Battle>)> = texts
            .par_iter()
            .map(|t| {
                let mut k = Keys::default();
                let b = parse_csv_day(t, &mut k);
                (k, b)
            })
            .collect();
        for (k, mut bs) in parts {
            // map the day's indices to the shared tables
            let wmap: Vec<u16> = k.weapons.iter().map(|w| keys.weapon(w)).collect();
            let smap: Vec<u8> = k.stages.iter().map(|s| keys.stage(s)).collect();
            for b in &mut bs {
                b.stage = smap[b.stage as usize];
                for p in &mut b.players {
                    if p.weapon != u16::MAX {
                        p.weapon = wmap[p.weapon as usize];
                    }
                }
            }
            out.extend(bs);
        }
        progress(&format!("{} of {} days, {} battles", ((bi + 1) * batch).min(names.len()), names.len(), out.len()));
    }
    Ok(out)
}

// ------------------------------------------------------------------------------ the user's export

/// One of the user's battles from their stat.ink export, with what the CSV does not carry.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MyBattle {
    pub uuid: String,
    /// unix seconds
    pub start: i64,
    pub end: i64,
    pub lobby: String,
    pub rule: String,
    pub stage: String,
    /// "win" / "lose"
    pub result: String,
    pub knockout: bool,
    pub x_power_before: Option<f64>,
    pub x_power_after: Option<f64>,
    pub bankara_power_before: Option<f64>,
    pub our_count: Option<i64>,
    pub their_count: Option<i64>,
    pub rank_in_team: Option<i64>,
    pub medals: Vec<String>,
    /// the X Match or Anarchy (Series) challenge after the battle: wins and losses so far
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenge_win: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenge_lose: Option<i64>,
    /// Turf War: each team's share of the turf
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub our_team_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub their_team_percent: Option<f64>,
    /// the user's gear: [headgear, clothing, shoes], each [main, sub, sub, sub] ability keys
    pub gear: Vec<Vec<String>>,
    /// every player of the battle with weapon and gear, in the table's order (the user, the rest of
    /// the user's team, then the other team), for every battle with team members (any lobby)
    #[serde(default)]
    pub players: Vec<KitPlayer>,
    /// the battle's record in `mine.bin` (ranked battles of the four rules with all 8 players)
    #[serde(default)]
    pub row_index: Option<usize>,
    /// the battle as a table row (the user is player 0)
    #[serde(skip)]
    pub row: Option<Battle>,
}

/// One player of a battle in the user's export: what the battle screens show of them (the in-battle
/// map: weapon, sub, special and the three main abilities; the screen after being splatted: the
/// splatter's whole gear).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct KitPlayer {
    /// 0: the user's team, 1: the other team
    pub team: u8,
    #[serde(default)]
    pub me: bool,
    /// stat.ink weapon key ("" when not known)
    pub weapon: String,
    /// [headgear, clothing, shoes], each [main, sub, sub, sub] ability keys ("" when not known)
    pub gear: Vec<Vec<String>>,
}

fn kit_player(m: &Value, team: u8) -> KitPlayer {
    KitPlayer { team, me: m["me"].as_bool() == Some(true), weapon: s(m, &["weapon", "key"]), gear: gear_keys(m).0 }
}

fn s(v: &Value, path: &[&str]) -> String {
    let mut x = v;
    for p in path {
        x = &x[*p];
    }
    x.as_str().unwrap_or_default().to_string()
}

fn gear_keys(m: &Value) -> (Vec<Vec<String>>, [u8; N_AB]) {
    let mut pieces = Vec::new();
    let mut ap = [0u8; N_AB];
    for part in ["headgear", "clothing", "shoes"] {
        let g = &m["gears"][part];
        let mut keys = vec![s(g, &["primary_ability", "key"])];
        if let Some(i) = ability_index(&keys[0]) {
            ap[i] = ap[i].saturating_add(10);
        }
        for sub in g["secondary_abilities"].as_array().into_iter().flatten() {
            let k = s(sub, &["key"]);
            if let Some(i) = ability_index(&k) {
                ap[i] = ap[i].saturating_add(3);
            }
            keys.push(k);
        }
        pieces.push(keys);
    }
    (pieces, ap)
}

fn player_of(m: &Value, keys: &mut Keys) -> Player {
    let n = |k: &str| m[k].as_u64().map(|v| v.min(254) as u8).unwrap_or(255);
    Player {
        weapon: keys.weapon(&s(m, &["weapon", "key"])),
        kill: n("kill"),
        assist: n("assist"),
        death: n("death"),
        special: n("special"),
        inked: m["inked"].as_u64().map(|v| v.min(65534) as u16).unwrap_or(u16::MAX),
        ap: gear_keys(m).1,
    }
}

/// The user's battles from their stat.ink export (`statink-<name>.json.gz` or the plain JSON
/// lines). Ranked battles of the four rules get a table row.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_my_export(path: &Path, keys: &mut Keys) -> Result<Vec<MyBattle>> {
    let bytes = std::fs::read(path).with_context(|| format!("{}", path.display()))?;
    parse_my_export(&bytes, keys)
}

/// The user's battles from the bytes of their stat.ink export: one battle's JSON per line,
/// gzip-compressed (many gzip members one after another: a plain gzip reader stops after the
/// first) or plain. Read line by line: the text is hundreds of megabytes for a few thousand
/// battles.
pub fn parse_my_export(bytes: &[u8], keys: &mut Keys) -> Result<Vec<MyBattle>> {
    let reader: Box<dyn BufRead + '_> = if bytes.starts_with(&[0x1f, 0x8b]) {
        Box::new(std::io::BufReader::with_capacity(1 << 20, flate2::read::MultiGzDecoder::new(bytes)))
    } else {
        Box::new(bytes)
    };
    let mut out = Vec::new();
    for line in reader.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(&line)?;
        let result = v["result"].as_str().unwrap_or_default().to_string();
        let ours: Vec<&Value> = v["our_team_members"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
        let theirs: Vec<&Value> = v["their_team_members"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
        let me = ours.iter().find(|m| m["me"].as_bool() == Some(true)).copied();
        let gear = me.map(|m| gear_keys(m).0).unwrap_or_default();
        // the table's player order: the user, the user's team, the other team
        let mut players: Vec<KitPlayer> = me.map(|m| kit_player(m, 0)).into_iter().collect();
        players.extend(ours.iter().filter(|m| m["me"].as_bool() != Some(true)).map(|m| kit_player(m, 0)));
        players.extend(theirs.iter().map(|m| kit_player(m, 1)));
        let lobby = s(&v, &["lobby", "key"]);
        let rule = s(&v, &["rule", "key"]);
        let mut mb = MyBattle {
            uuid: v["uuid"].as_str().unwrap_or_default().to_string(),
            start: v["start_at"]["time"].as_i64().unwrap_or(0),
            end: v["end_at"]["time"].as_i64().unwrap_or(0),
            lobby: lobby.clone(),
            rule: rule.clone(),
            stage: s(&v, &["stage", "key"]),
            result: result.clone(),
            knockout: v["knockout"].as_bool().unwrap_or(false),
            x_power_before: v["x_power_before"].as_f64(),
            x_power_after: v["x_power_after"].as_f64(),
            bankara_power_before: v["bankara_power_before"].as_f64(),
            our_count: v["our_team_count"].as_i64(),
            their_count: v["their_team_count"].as_i64(),
            rank_in_team: v["rank_in_team"].as_i64(),
            medals: v["medals"].as_array().into_iter().flatten().filter_map(|m| m.as_str().map(|s| s.to_string())).collect(),
            challenge_win: v["challenge_win"].as_i64(),
            challenge_lose: v["challenge_lose"].as_i64(),
            // (the export writes the shares as text: "50.5")
            our_team_percent: v["our_team_percent"].as_f64().or_else(|| v["our_team_percent"].as_str().and_then(|x| x.parse().ok())),
            their_team_percent: v["their_team_percent"].as_f64().or_else(|| v["their_team_percent"].as_str().and_then(|x| x.parse().ok())),
            gear,
            players,
            row_index: None,
            row: None,
        };
        let li = LOBBIES.iter().position(|l| *l == lobby);
        let mi = MODES.iter().position(|m| *m == rule);
        if let (Some(li), Some(mi), Some(me), true, 4, 4) = (li, mi, me, result == "win" || result == "lose", ours.len(), theirs.len()) {
            let mut players = [Player::default(); 8];
            players[0] = player_of(me, keys);
            let mut k = 1;
            for m in ours.iter().filter(|m| m["me"].as_bool() != Some(true)) {
                if k < 4 {
                    players[k] = player_of(m, keys);
                    k += 1;
                }
            }
            for (j, m) in theirs.iter().enumerate() {
                players[4 + j] = player_of(m, keys);
            }
            let power = mb.x_power_before.or(mb.bankara_power_before).map(|p| p as f32).unwrap_or(f32::NAN);
            mb.row = Some(Battle {
                period: (v["period"]["time"].as_i64().unwrap_or(mb.start) / 3600) as u32,
                lobby: li as u8,
                mode: mi as u8,
                stage: keys.stage(&mb.stage),
                flags: F_MINE | if result == "win" { F_A_WON } else { 0 } | if mb.knockout { F_KNOCKOUT } else { 0 },
                time: (mb.end - mb.start).clamp(0, 65534) as u16,
                power,
                count: [mb.our_count.map_or(255, |c| c.clamp(0, 254) as u8), mb.their_count.map_or(255, |c| c.clamp(0, 254) as u8)],
                players,
            });
        }
        out.push(mb);
    }
    out.sort_by_key(|b| b.start);
    Ok(out)
}

/// The user's ranked battles as a table (each battle is told its row: `row_index`).
pub fn my_table(my: &mut [MyBattle], keys: &Keys) -> Table {
    let mut rows: Vec<Battle> = Vec::new();
    for b in my.iter_mut() {
        if let Some(r) = b.row {
            b.row_index = Some(rows.len());
            rows.push(r);
        }
    }
    Table { keys: keys.clone(), battles: rows }
}

// ------------------------------------------------------------------------------ the table file

#[cfg(not(target_arch = "wasm32"))]
fn write_record(w: &mut impl Write, b: &Battle) -> std::io::Result<()> {
    w.write_all(&b.period.to_le_bytes())?;
    w.write_all(&[b.lobby, b.mode, b.stage, b.flags])?;
    w.write_all(&b.time.to_le_bytes())?;
    w.write_all(&b.power.to_le_bytes())?;
    w.write_all(&b.count)?;
    for p in &b.players {
        w.write_all(&p.weapon.to_le_bytes())?;
        w.write_all(&[p.kill, p.assist, p.death, p.special])?;
        w.write_all(&p.inked.to_le_bytes())?;
        w.write_all(&p.ap)?;
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn read_record(r: &[u8]) -> Battle {
    let u16_at = |i: usize| u16::from_le_bytes([r[i], r[i + 1]]);
    let mut b = Battle {
        period: u32::from_le_bytes([r[0], r[1], r[2], r[3]]),
        lobby: r[4],
        mode: r[5],
        stage: r[6],
        flags: r[7],
        time: u16_at(8),
        power: f32::from_le_bytes([r[10], r[11], r[12], r[13]]),
        count: [r[14], r[15]],
        players: [Player::default(); 8],
    };
    for (pi, p) in b.players.iter_mut().enumerate() {
        let o = 16 + pi * (8 + N_AB);
        p.weapon = u16_at(o);
        p.kill = r[o + 2];
        p.assist = r[o + 3];
        p.death = r[o + 4];
        p.special = r[o + 5];
        p.inked = u16_at(o + 6);
        p.ap.copy_from_slice(&r[o + 8..o + 8 + N_AB]);
    }
    b
}

#[cfg(not(target_arch = "wasm32"))]
const MAGIC: &[u8; 8] = b"S3STINK1";

/// Write a table: magic, the key tables as JSON (length-prefixed), then `RECORD`-byte records.
/// (numpy: `np.fromfile(path, dtype, offset=...)` with the dtype in `numpy_dtype()`)
#[cfg(not(target_arch = "wasm32"))]
pub fn write_table(path: &Path, t: &Table) -> Result<()> {
    let tmp = path.with_extension("tmp");
    {
        let mut w = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
        let keys = serde_json::to_vec(&t.keys)?;
        w.write_all(MAGIC)?;
        w.write_all(&(keys.len() as u64).to_le_bytes())?;
        w.write_all(&keys)?;
        w.write_all(&(t.battles.len() as u64).to_le_bytes())?;
        for b in &t.battles {
            write_record(&mut w, b)?;
        }
        w.flush()?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn read_table(path: &Path) -> Result<Table> {
    let data = std::fs::read(path).with_context(|| format!("{}", path.display()))?;
    table_from(&data, &path.display().to_string())
}

/// The table in a table file's bytes (`name`: the file, for the error). The two lengths in the
/// file are the file's own word: nothing is taken from it before it is seen to be there, so a
/// file cut short or damaged is an error and not a panic.
#[cfg(not(target_arch = "wasm32"))]
fn table_from(data: &[u8], name: &str) -> Result<Table> {
    if data.len() < 24 || &data[..8] != MAGIC {
        bail!("{name} is not a battle table");
    }
    let cut = || anyhow!("{name}: cut short");
    let length_at = |at: usize| -> Option<usize> {
        let bytes: [u8; 8] = data.get(at..at.checked_add(8)?)?.try_into().ok()?;
        usize::try_from(u64::from_le_bytes(bytes)).ok()
    };
    let kl = length_at(8).ok_or_else(cut)?;
    let o = 16usize.checked_add(kl).ok_or_else(cut)?;
    let mut keys: Keys = serde_json::from_slice(data.get(16..o).ok_or_else(cut)?)?;
    keys.reindex();
    let n = length_at(o).ok_or_else(cut)?;
    let body = &data[o + 8..];
    if n.checked_mul(RECORD).map_or(true, |need| body.len() < need) {
        return Err(anyhow!("{name}: cut short ({} of {} records)", body.len() / RECORD, n));
    }
    Ok(Table { keys, battles: body.chunks_exact(RECORD).take(n).map(read_record).collect() })
}

/// The record layout as a numpy dtype, for looking at a table from Python.
pub fn numpy_dtype() -> String {
    format!(
        "[('period','<u4'),('lobby','u1'),('mode','u1'),('stage','u1'),('flags','u1'),('time','<u2'),('power','<f4'),('count','u1',(2,)),('players',[('weapon','<u2'),('kill','u1'),('assist','u1'),('death','u1'),('special','u1'),('inked','<u2'),('ap','u1',({N_AB},))],(8,))]"
    )
}

/// Import both sources into `<out>/global.bin` (the archive) and `<out>/mine.bin` +
/// `<out>/mine.json` (the user's export); the two tables share their key tables.
#[cfg(not(target_arch = "wasm32"))]
pub fn import(archive: Option<&Path>, mine: Option<&Path>, out: &Path, progress: &mut dyn FnMut(&str)) -> Result<()> {
    std::fs::create_dir_all(out)?;
    let mut keys = Keys::default();
    // keep the indices of an earlier import, so both files stay comparable
    if let Ok(t) = read_table(&out.join("global.bin")) {
        keys = t.keys;
    }
    if let Some(zip) = archive {
        let battles = read_archive(zip, &mut keys, progress)?;
        progress(&format!("{} ranked battles from the archive", battles.len()));
        write_table(&out.join("global.bin"), &Table { keys: keys.clone(), battles })?;
    }
    if let Some(m) = mine {
        let mut my = read_my_export(m, &mut keys)?;
        let table = my_table(&mut my, &keys);
        progress(&format!("{} of your battles ({} ranked with all 8 players)", my.len(), table.battles.len()));
        write_table(&out.join("mine.bin"), &table)?;
        std::fs::write(out.join("mine.json"), serde_json::to_vec(&my)?)?;
        // the archive's key table may have grown with the user's weapons and stages: rewrite it
        if let Ok(mut t) = read_table(&out.join("global.bin")) {
            if t.keys.weapons.len() < keys.weapons.len() || t.keys.stages.len() < keys.stages.len() {
                t.keys = keys.clone();
                write_table(&out.join("global.bin"), &t)?;
            }
        }
    }
    std::fs::write(out.join("dtype.txt"), numpy_dtype())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_fields_with_json() {
        let f = csv_fields(r#"a,"{""swim_speed_up"":1.6,""comeback"":true}",,c"#);
        assert_eq!(f, vec!["a", r#"{"swim_speed_up":1.6,"comeback":true}"#, "", "c"]);
        let ap = ap_of_json(&f[1]);
        assert_eq!(ap[ability_index("swim_speed_up").unwrap()], 16);
        assert_eq!(ap[ability_index("comeback").unwrap()], 10);
    }

    #[test]
    fn the_room_for_a_day_is_what_the_archive_states_up_to_a_bound() {
        assert_eq!(day_room(0), 0);
        assert_eq!(day_room(48_000_000), 48_000_000);
        assert_eq!(day_room(256 << 20), 256 << 20);
        // a size no day has (a damaged archive, or one made up): no more is set aside
        assert_eq!(day_room(4_026_531_840), 256 << 20);
        assert_eq!(day_room(u64::MAX), 256 << 20);
    }

    #[test]
    fn day_and_table_round_trip() {
        let header = "# season,period,game-ver,lobby,mode,stage,time,win,knockout,rank,power,alpha-inked,alpha-ink-percent,alpha-count,alpha-color,alpha-theme,bravo-inked,bravo-ink-percent,bravo-count,bravo-color,bravo-theme,A1-weapon,A1-kill-assist,A1-kill,A1-assist,A1-death,A1-special,A1-inked,A1-abilities,A2-weapon,A2-kill-assist,A2-kill,A2-assist,A2-death,A2-special,A2-inked,A2-abilities,A3-weapon,A3-kill-assist,A3-kill,A3-assist,A3-death,A3-special,A3-inked,A3-abilities,A4-weapon,A4-kill-assist,A4-kill,A4-assist,A4-death,A4-special,A4-inked,A4-abilities,B1-weapon,B1-kill-assist,B1-kill,B1-assist,B1-death,B1-special,B1-inked,B1-abilities,B2-weapon,B2-kill-assist,B2-kill,B2-assist,B2-death,B2-special,B2-inked,B2-abilities,B3-weapon,B3-kill-assist,B3-kill,B3-assist,B3-death,B3-special,B3-inked,B3-abilities,B4-weapon,B4-kill-assist,B4-kill,B4-assist,B4-death,B4-special,B4-inked,B4-abilities,medal1-grade,medal1-name,medal2-grade,medal2-name,medal3-grade,medal3-name,event";
        let p = |w: &str| format!("{w},5,4,1,6,1,644,\"{{\"\"quick_respawn\"\":1,\"\"stealth_jump\"\":true}}\"");
        let players: Vec<String> = ["sshooter", "wakaba", "nzap85", "dualsweeper", "furo", "prime", "dynamo", "momiji"].iter().map(|w| p(w)).collect();
        let line = format!("Drizzle Season 2026,2026-11-04T12:00:00+00:00,11.3.0,xmatch,asari,masaba,167,bravo,TRUE,,2512.3,,,0,1ec0adff,,,,100,d74b31ff,,{},,,,,,,", players.join(","));
        let other = line.replace(",xmatch,", ",regular,");
        let mut keys = Keys::default();
        let bs = parse_csv_day(&format!("{header}\n{line}\n{other}\n"), &mut keys);
        assert_eq!(bs.len(), 1, "the regular battle is left out");
        let b = bs[0];
        assert!(!b.a_won() && b.flags & F_KNOCKOUT != 0);
        assert_eq!((b.time, b.count, b.power), (167, [0, 100], 2512.3));
        assert_eq!(keys.weapons[b.players[4].weapon as usize], "furo");
        assert_eq!((b.players[0].kill, b.players[0].death, b.players[0].inked), (4, 6, 644));
        assert_eq!(b.players[7].ap[ability_index("quick_respawn").unwrap()], 10);
        let dir = std::env::temp_dir().join(format!("s3_statink_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.bin");
        write_table(&path, &Table { keys: keys.clone(), battles: bs.clone() }).unwrap();
        let t = read_table(&path).unwrap();
        assert_eq!(t.battles, bs);
        assert_eq!(t.keys.weapons, keys.weapons);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_table_cut_short_or_damaged_is_an_error() {
        let mut keys = Keys::default();
        let mut battle = Battle { period: 489_612, lobby: 0, mode: 3, stage: keys.stage("masaba"), flags: F_A_WON, time: 300, power: 2512.5, count: [0, 37], players: [Player::default(); 8] };
        battle.players[0].weapon = keys.weapon("sshooter");
        let table = Table { keys, battles: vec![battle, battle] };
        let dir = std::env::temp_dir().join(format!("s3_statink_table_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.bin");
        write_table(&path, &table).unwrap();
        let data = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        // whole: the table that was written
        let whole = table_from(&data, "t.bin").unwrap();
        assert_eq!((whole.battles, whole.keys.stages), (table.battles.clone(), table.keys.stages.clone()));
        // cut anywhere: an error that names the file, never a panic
        for cut in 0..data.len() {
            let e = table_from(&data[..cut], "t.bin").expect_err("a table cut short");
            assert!(e.to_string().contains("t.bin"), "{cut}: {e}");
        }
        // a length that is not the file's: of the key tables, then of the records
        let kl = u64::from_le_bytes(data[8..16].try_into().unwrap()) as usize;
        for wrong in [u64::MAX, u64::MAX - 15, data.len() as u64, (kl + 1) as u64 + data.len() as u64] {
            let mut d = data.clone();
            d[8..16].copy_from_slice(&wrong.to_le_bytes());
            assert!(table_from(&d, "t.bin").is_err(), "{wrong}");
        }
        for wrong in [u64::MAX, 3, u64::MAX / RECORD as u64 + 2] {
            let mut d = data.clone();
            d[16 + kl..24 + kl].copy_from_slice(&wrong.to_le_bytes());
            assert!(table_from(&d, "t.bin").unwrap_err().to_string().contains("cut short"), "{wrong}");
        }
        // another file altogether
        assert!(table_from(b"{\"version\": \"0.2.0\", \"battles\": []}", "x.json").unwrap_err().to_string().contains("is not a battle table"));
    }
}
