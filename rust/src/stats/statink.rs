//! stat.ink API v3 `POST /api/v3/battle` payloads from extracted battles, upload, and conversion to
//! the public-feed JSON shape used by the analysis code.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};
use serde_json::{json, Map, Value};

use crate::battle::Battle;
#[cfg(not(target_arch = "wasm32"))]
use crate::config::{STATINK_BASE, USER_AGENT};
use crate::detectors::Outcome;
use crate::refdata;
use crate::gear::PlayerGear;
use crate::scoreboard::PlayerRow;

pub const AGENT: &str = "s3_analyzer";
const NAMESPACE: uuid::Uuid = uuid::uuid!("5f3c0e2a-6c3e-4d9a-9b1c-7a2d4e8f1b3c");

pub fn battle_uuid(b: &Battle) -> String {
    let stamp = match b.clock_start {
        Some(c) => c.format("%Y%m%dT%H%M%S").to_string(),
        None => format!("t{}", b.t_start.or(b.t_intro).unwrap_or(0.0) as i64),
    };
    let src = Path::new(&b.source).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    uuid::Uuid::new_v5(&NAMESPACE, format!("{src}|{}|{stamp}", b.index).as_bytes()).to_string()
}

fn yes_no(v: bool) -> Value {
    Value::String(if v { "yes".into() } else { "no".into() })
}

/// The longest player name stat.ink takes (the game's own limit): a longer reading is a misreading.
const NAME_MAX: usize = 10;

/// A player's gear as stat.ink's gears structure: per piece the main ability and the three sub
/// slots (null where a slot was not read or is not unlocked yet). Pieces with nothing read are
/// left out, and so is the whole structure when nothing is known.
fn gears_json(g: &PlayerGear) -> Option<Value> {
    let mut out = Map::new();
    for (name, piece) in ["headgear", "clothing", "shoes"].into_iter().zip(&g.gear) {
        let known = |a: &Option<String>| a.as_deref().filter(|a| *a != "unknown").map(|a| a.to_string());
        let main = known(&piece[0]);
        let subs: Vec<Option<String>> = piece[1..].iter().map(known).collect();
        if main.is_none() && subs.iter().all(|s| s.is_none()) {
            continue;
        }
        out.insert(name.into(), json!({ "primary_ability": main, "secondary_abilities": subs }));
    }
    (!out.is_empty()).then(|| Value::Object(out))
}

/// The gear read for each scoreboard row of a team: the player's own row takes the player's gear;
/// another row the gear of the one teammate (or opponent) whose weapon is the row's, when only one
/// row and one gear have that weapon (two players with the same weapon cannot be told apart).
fn gear_of_rows<'g>(rows: &[PlayerRow], me: Option<&'g PlayerGear>, others: &'g [PlayerGear]) -> Vec<Option<&'g PlayerGear>> {
    rows.iter()
        .map(|r| {
            if r.me {
                return me;
            }
            let w = r.weapon.as_deref()?;
            let same_rows = rows.iter().filter(|x| !x.me && x.weapon.as_deref() == Some(w)).count();
            let mut same_gear = others.iter().filter(|g| g.weapon.as_deref() == Some(w));
            let g = same_gear.next()?;
            (same_rows == 1 && same_gear.next().is_none()).then_some(g)
        })
        .collect()
}

/// Kills and assists of a row: both only when the assists fit in kills + assists (a misread digit
/// would give a kill count that does not add up).
fn kill_assist(ka: Option<i32>, a: Option<i32>) -> Option<(i32, i32)> {
    let (ka, a) = (ka?, a?);
    (a >= 0 && a <= ka).then_some((ka - a, a))
}

fn player(p: &PlayerRow, my_weapon: Option<&str>, gear: Option<&PlayerGear>) -> Value {
    let mut d = Map::new();
    d.insert("me".into(), yes_no(p.me));
    d.insert("rank_in_team".into(), json!(p.rank_in_team));
    let n = p.name.chars().count();
    if (1..=NAME_MAX).contains(&n) {
        d.insert("name".into(), json!(p.name));
    }
    let weapon = p.weapon.as_deref().or(if p.me { my_weapon } else { None });
    if let Some(w) = weapon {
        d.insert("weapon".into(), json!(w));
    }
    if let Some(v) = p.kill_or_assist { d.insert("kill_or_assist".into(), json!(v)); }
    if let Some(v) = p.death { d.insert("death".into(), json!(v)); }
    if let Some(v) = p.special { d.insert("special".into(), json!(v)); }
    if let Some(v) = p.inked { d.insert("inked".into(), json!(v)); }
    if let Some((k, a)) = kill_assist(p.kill_or_assist, p.assist) {
        d.insert("kill".into(), json!(k));
        d.insert("assist".into(), json!(a));
    }
    // ("disconnected" is not sent: the scoreboard's mark for it is not read)
    if let Some(g) = gear.and_then(gears_json) {
        d.insert("gears".into(), g);
    }
    Value::Object(d)
}

/// The challenge read after a battle is one its lobby can have after it: X Match ends at 3 wins or
/// 3 losses, Anarchy (Series) at 5 wins or 3 losses, and the battle's own mark is among them (a
/// win leaves at least one win). Anything else was read off another panel, or the lobby is wrong.
fn challenge_possible(c: &crate::detectors::ChallengeMarks, lobby: Option<&str>, result: Option<Outcome>) -> bool {
    let (wmax, lmax) = match lobby {
        Some("xmatch") => (3, 3),
        Some("bankara_challenge") if !c.done => (5, 3),
        _ => return false,
    };
    let ends = c.wins == wmax || c.losses == lmax;
    let fits = c.wins <= wmax && c.losses <= lmax && !(c.wins == wmax && c.losses == lmax) && ends == c.done;
    let own = match result {
        Some(Outcome::Win) => c.wins > 0,
        Some(Outcome::Lose) => c.losses > 0,
        None => true,
    };
    fits && own
}

/// A record worth sending: rule, stage and result known, and either HUD data or a scoreboard.
pub fn is_uploadable(b: &Battle) -> bool {
    b.rule.is_some() && b.stage.is_some() && b.result.is_some() && (!b.readings.is_empty() || b.scoreboard.is_some())
}

pub fn build_payload(b: &Battle, my_weapon: Option<&str>, test: bool) -> Value {
    let mut p = Map::new();
    p.insert("uuid".into(), json!(battle_uuid(b)));
    p.insert("agent".into(), json!(AGENT));
    p.insert("agent_version".into(), json!(env!("CARGO_PKG_VERSION")));
    p.insert("automated".into(), json!("yes"));
    let lobby = b.lobby_guess();
    if let Some(l) = &lobby { p.insert("lobby".into(), json!(l)); }
    if let Some(r) = &b.rule { p.insert("rule".into(), json!(r)); }
    if let Some(s) = &b.stage { p.insert("stage".into(), json!(s)); }
    let me = b.me();
    // (no scoreboard: the weapon the map showed for the player)
    let weapon = me.and_then(|m| m.weapon.clone()).or_else(|| b.gear.as_ref().and_then(|g| g.me()).and_then(|g| g.weapon.clone())).or_else(|| my_weapon.map(|s| s.to_string()));
    if let Some(w) = &weapon { p.insert("weapon".into(), json!(w)); }
    if let Some(r) = b.result { p.insert("result".into(), json!(r.as_str())); }
    if let Some(k) = b.knockout { p.insert("knockout".into(), yes_no(k)); }
    if let Some(m) = me {
        p.insert("rank_in_team".into(), json!(m.rank_in_team));
        if let Some(v) = m.kill_or_assist { p.insert("kill_or_assist".into(), json!(v)); }
        if let Some(v) = m.death { p.insert("death".into(), json!(v)); }
        if let Some(v) = m.special { p.insert("special".into(), json!(v)); }
        if let Some(v) = m.inked { p.insert("inked".into(), json!(v)); }
        if let Some((k, a)) = kill_assist(m.kill_or_assist, m.assist) {
            p.insert("kill".into(), json!(k));
            p.insert("assist".into(), json!(a));
        }
    }
    // no scoreboard (skipped): fall back to the HUD timeline. The kill feed announces kills only.
    if !p.contains_key("death") && !b.death_segments.is_empty() {
        p.insert("death".into(), json!(b.my_deaths));
    }
    let has_readings = !b.readings.is_empty() || b.my_kills > 0 || b.specials_used > 0 || !b.death_segments.is_empty();
    if !p.contains_key("kill") && has_readings {
        if let Some(ka) = p.get("kill_or_assist").and_then(|v| v.as_i64()) {
            if (b.my_kills as i64) <= ka {
                p.insert("kill".into(), json!(b.my_kills));
                p.insert("assist".into(), json!(ka - b.my_kills as i64));
            }
        } else {
            p.insert("kill".into(), json!(b.my_kills));
        }
    }
    if !p.contains_key("special") && has_readings {
        p.insert("special".into(), json!(b.specials_used));
    }
    if b.rule.as_deref().map_or(false, |r| r != "nawabari") {
        let (o, t) = b.final_scores();
        if let Some(v) = o { p.insert("our_team_count".into(), json!(v)); }
        if let Some(v) = t { p.insert("their_team_count".into(), json!(v)); }
    }
    if let (Some([o, t]), Some("nawabari")) = (b.turf_percent, b.rule.as_deref()) {
        p.insert("our_team_percent".into(), json!(o));
        p.insert("their_team_percent".into(), json!(t));
    }
    let sum_inked = |rows: &[PlayerRow]| -> Option<i32> {
        let v: Vec<i32> = rows.iter().filter_map(|r| r.inked).collect();
        if v.len() == 4 { Some(v.iter().sum()) } else { None }
    };
    if let Some(v) = sum_inked(b.our_players()) { p.insert("our_team_inked".into(), json!(v)); }
    if let Some(v) = sum_inked(b.their_players()) { p.insert("their_team_inked".into(), json!(v)); }
    if lobby.as_deref() == Some("xmatch") {
        if let Some(x) = b.x_power_before { p.insert("x_power_before".into(), json!(x)); }
        if let Some(x) = b.x_power_after {
            if Some(x) != b.x_power_before { p.insert("x_power_after".into(), json!(x)); }
        }
    }
    // (the names as the game shows them; stat.ink takes the medals as text)
    if !b.awards.is_empty() {
        p.insert("medals".into(), json!(b.awards.iter().map(|k| crate::refdata::name_ja("award", k)).collect::<Vec<_>>()));
    }
    // (stat.ink takes ranks 1-99 only: a higher one is left out, or the whole battle is refused)
    if let Some([a, z]) = b.level.filter(|l| (1..=99).contains(&l[0]) && (1..=99).contains(&l[1])) {
        p.insert("level_before".into(), json!(a));
        p.insert("level_after".into(), json!(z));
    }
    if let Some([a, z]) = b.cash {
        p.insert("cash_before".into(), json!(a));
        p.insert("cash_after".into(), json!(z));
    }
    if let Some(c) = b.challenge.filter(|c| challenge_possible(c, lobby.as_deref(), b.result)) {
        p.insert("challenge_win".into(), json!(c.wins));
        p.insert("challenge_lose".into(), json!(c.losses));
    }
    if let Some(c) = b.clock_start.and_then(|c| c.and_local_timezone(chrono::Local).single()) {
        p.insert("start_at".into(), json!(c.timestamp()));
    }
    if let Some(c) = b.clock_end.and_then(|c| c.and_local_timezone(chrono::Local).single()) {
        p.insert("end_at".into(), json!(c.timestamp()));
    }
    let gear = b.gear.as_ref();
    let teams = [
        ("our_team_players", b.our_players(), gear.and_then(|g| g.me()), gear.map_or(&[][..], |g| g.allies())),
        ("their_team_players", b.their_players(), None, gear.map_or(&[][..], |g| g.enemies())),
    ];
    for (key, rows, me, others) in teams {
        if rows.is_empty() {
            continue;
        }
        let gears = gear_of_rows(rows, me, others);
        p.insert(key.into(), Value::Array(rows.iter().zip(gears).map(|(q, g)| player(q, my_weapon, g)).collect()));
    }
    if !b.warnings.is_empty() {
        let note = format!("extractor warnings: {}", b.warnings.join("; "));
        p.insert("private_note".into(), json!(note.chars().take(1000).collect::<String>()));
    }
    if test {
        p.insert("test".into(), json!("yes"));
    }
    Value::Object(p)
}

/// Every battle of a session as the page that sends them shows them: `[{index, label, sendable,
/// uuid, payload, errors, warnings}]`. `epoch` (seconds since 1970) is the wall-clock time of the
/// recording's start, for battles whose time the recording does not tell (no clock on screen):
/// their start and end are its time plus theirs. The uuid is the battle's own either way (a time
/// put in again differently sends the same battle, not another).
pub fn session_payloads(battles: &[Battle], epoch: Option<f64>) -> Value {
    // the X powers settled rule by rule (an analysis made before they were is settled here), on
    // copies without the HUD readings
    let mut light: Vec<Battle> = battles.iter().map(|b| b.without_readings()).collect();
    crate::battle::settle_x_power(&mut light);
    let at = |t: Option<f64>| -> Option<chrono::NaiveDateTime> {
        let s = epoch? + t?;
        chrono::DateTime::from_timestamp(s.floor() as i64, (s.fract() * 1e9) as u32).map(|d| d.with_timezone(&chrono::Local).naive_local())
    };
    let rows: Vec<Value> = battles
        .iter()
        .zip(&light)
        .map(|(b, l)| {
            let uuid = battle_uuid(b);
            // (one battle at a time with its readings: what the payload says of the HUD needs them)
            let mut c = b.clone();
            c.x_power_before = l.x_power_before;
            c.x_power_after = l.x_power_after;
            if c.clock_start.is_none() && epoch.is_some() {
                c.clock_start = at(b.t_intro.or(b.t_start.map(|s| s - 12.0)));
                c.clock_end = at(b.t_end);
            }
            let mut p = build_payload(&c, None, false);
            p["uuid"] = json!(uuid);
            let check = check_payload(&p);
            json!({
                "index": b.index,
                "label": b.label(),
                "sendable": is_uploadable(b),
                "timed": p.get("start_at").is_some(),
                "uuid": uuid,
                "payload": p,
                "errors": check.errors,
                "warnings": check.warnings,
            })
        })
        .collect();
    Value::Array(rows)
}

/// "3=hydra_atsu,4=jetsweeper" -> {3: "hydra_atsu", 4: "jetsweeper"}
pub fn parse_weapon_map(spec: Option<&str>) -> HashMap<usize, String> {
    let mut out = HashMap::new();
    for part in spec.unwrap_or("").split(',') {
        if let Some((k, v)) = part.split_once('=') {
            if let Ok(i) = k.trim().parse::<usize>() {
                out.insert(i, v.trim().to_string());
            }
        }
    }
    out
}

pub fn write_payloads(battles: &[Battle], out_dir: &Path, my_weapon: Option<&str>, test: bool, weapon_map: &HashMap<usize, String>, include_incomplete: bool) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(out_dir)?;
    let mut paths = Vec::new();
    for b in battles {
        if !include_incomplete && !is_uploadable(b) {
            continue;
        }
        let w = weapon_map.get(&b.index).map(|s| s.as_str()).or(my_weapon);
        let pl = build_payload(b, w, test);
        let path = out_dir.join(format!("{:03}_{}.json", b.index, pl["uuid"].as_str().unwrap_or("x")));
        std::fs::write(&path, serde_json::to_string_pretty(&pl)?)?;
        paths.push(path);
    }
    Ok(paths)
}

#[derive(Debug)]
pub struct UploadResult {
    pub status: u16,
    pub ok: bool,
    pub created: bool,
    pub body: Value,
}

/// POST one battle. 201 = created, 200 = already existed (same uuid). (The browser sends with
/// the page's own fetch.)
#[cfg(not(target_arch = "wasm32"))]
pub fn upload_payload(payload: &Value, api_key: &str, base: Option<&str>) -> Result<UploadResult> {
    use anyhow::Context;
    let url = format!("{}/api/v3/battle", base.unwrap_or(STATINK_BASE).trim_end_matches('/'));
    let client = reqwest::blocking::Client::builder().user_agent(USER_AGENT).timeout(std::time::Duration::from_secs(60)).build()?;
    let resp = client.post(url).bearer_auth(api_key).json(payload).send().context("stat.ink request failed")?;
    let status = resp.status().as_u16();
    let text = resp.text().unwrap_or_default();
    let body = serde_json::from_str(&text).unwrap_or_else(|_| json!({"raw": text.chars().take(500).collect::<String>()}));
    Ok(UploadResult { status, ok: status == 200 || status == 201, created: status == 201, body })
}

// ---------------------------------------------------------------------- feed-shaped JSON (analysis input)
fn reference(kind: &str, key: Option<&str>) -> Value {
    let Some(k) = key else { return Value::Null };
    match refdata::get(kind, k) {
        Some(n) => {
            let mut m = Map::new();
            m.insert("key".into(), json!(n.key));
            m.insert("name".into(), json!(n.name));
            if let Some(t) = &n.kind {
                m.insert("type".into(), json!({"key": t.key, "name": t.name}));
            }
            if let Some(s) = &n.sub {
                m.insert("sub".into(), json!({"key": s.key, "name": s.name}));
            }
            if let Some(s) = &n.special {
                m.insert("special".into(), json!({"key": s.key, "name": s.name}));
            }
            Value::Object(m)
        }
        None => json!({"key": k, "name": {"ja_JP": k, "en_US": k}}),
    }
}

fn player_feed(p: &PlayerRow, my_weapon: Option<&str>) -> Value {
    let weapon = p.weapon.as_deref().or(if p.me { my_weapon } else { None });
    json!({
        "me": p.me,
        "rank_in_team": p.rank_in_team,
        "name": if p.name.is_empty() { Value::Null } else { json!(p.name) },
        "weapon": reference("weapon", weapon),
        "kill": Value::Null,
        "assist": p.assist,
        "kill_or_assist": p.kill_or_assist,
        "death": p.death,
        "special": p.special,
        "inked": p.inked,
        "disconnected": false,
        "crown": false,
    })
}

/// Shape compatible with stat.ink's public user feed, so the analysis works on capture-derived data.
pub fn to_feed_json(b: &Battle, my_weapon: Option<&str>) -> Value {
    let pl = build_payload(b, my_weapon, false);
    let ts = |c: Option<chrono::NaiveDateTime>| -> Value {
        match c.and_then(|c| c.and_local_timezone(chrono::Local).single()) {
            Some(d) => json!({"time": d.timestamp(), "iso8601": d.to_rfc3339()}),
            None => Value::Null,
        }
    };
    let result = match b.result {
        Some(Outcome::Win) => "win",
        Some(Outcome::Lose) => "lose",
        None => "unknown",
    };
    json!({
        "id": pl["uuid"],
        "uuid": pl["uuid"],
        "url": "",
        "lobby": reference("lobby", b.lobby_guess().as_deref()),
        "rule": reference("rule", b.rule.as_deref()),
        "stage": reference("stage", b.stage.as_deref()),
        "weapon": reference("weapon", pl.get("weapon").and_then(|v| v.as_str())),
        "result": result,
        "knockout": b.knockout,
        "rank_in_team": b.me().map(|m| m.rank_in_team),
        "kill": pl.get("kill"),
        "assist": pl.get("assist"),
        "kill_or_assist": pl.get("kill_or_assist").or(pl.get("kill")),
        "death": pl.get("death"),
        "special": pl.get("special"),
        "inked": pl.get("inked"),
        "medals": pl.get("medals").cloned().unwrap_or_else(|| json!([])),
        "our_team_count": pl.get("our_team_count"),
        "their_team_count": pl.get("their_team_count"),
        "our_team_percent": Value::Null,
        "their_team_percent": Value::Null,
        "our_team_inked": pl.get("our_team_inked"),
        "their_team_inked": pl.get("their_team_inked"),
        "x_power_before": pl.get("x_power_before"),
        "x_power_after": pl.get("x_power_after"),
        "start_at": ts(b.clock_start),
        "end_at": ts(b.clock_end),
        "our_team_members": b.our_players().iter().map(|q| player_feed(q, my_weapon)).collect::<Vec<_>>(),
        "their_team_members": b.their_players().iter().map(|q| player_feed(q, my_weapon)).collect::<Vec<_>>(),
        "capture_metrics": serde_json::to_value(b.metrics()).unwrap_or(Value::Null),
    })
}

pub fn uploaded_log_path() -> PathBuf {
    crate::config::data_dir().join("uploaded.json")
}

pub fn load_uploaded() -> HashMap<String, String> {
    std::fs::read_to_string(uploaded_log_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save_uploaded(m: &HashMap<String, String>) -> Result<()> {
    std::fs::write(uploaded_log_path(), serde_json::to_string_pretty(m)?)?;
    Ok(())
}

pub fn api_key_from(arg: Option<&str>) -> Result<String> {
    arg.map(|s| s.to_string()).or_else(|| std::env::var("STATINK_API_KEY").ok()).ok_or_else(|| anyhow!("API key required (--api-key or STATINK_API_KEY)"))
}

/// What stat.ink would say of a payload: `errors` it rejects the battle for (its form's rules, as
/// of 2026-11: actions/api/v3/PostBattleAction.php and models/api/v3/PostBattleForm.php), and
/// `warnings` where the payload disagrees with itself (it would be stored as sent).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PayloadCheck {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

/// A number field of `obj` within `lo..=hi`, when it is there.
fn check_range(c: &mut PayloadCheck, obj: &Value, k: &str, lo: f64, hi: f64, at: &str) {
    if let Some(v) = obj.get(k).filter(|v| !v.is_null()) {
        match v.as_f64() {
            Some(x) if x >= lo && x <= hi => {}
            _ => c.errors.push(format!("{at}{k} = {v} (allowed {lo}..{hi})")),
        }
    }
}

/// kill + assist = kill_or_assist where all three are there.
fn sum_ok(o: &Value) -> bool {
    match (o.get("kill").and_then(|v| v.as_i64()), o.get("assist").and_then(|v| v.as_i64()), o.get("kill_or_assist").and_then(|v| v.as_i64())) {
        (Some(k), Some(a), Some(ka)) => k + a == ka,
        _ => true,
    }
}

pub fn check_payload(p: &Value) -> PayloadCheck {
    let mut c = PayloadCheck::default();
    let int = |k: &str| p.get(k).and_then(|v| v.as_i64());
    let num = |k: &str| p.get(k).and_then(|v| v.as_f64());
    let s = |k: &str| p.get(k).and_then(|v| v.as_str());
    match s("uuid") {
        Some(u) => {
            let ok = uuid::Uuid::parse_str(u).is_ok_and(|x| matches!(x.get_version_num(), 1 | 3 | 4 | 5) && x.get_variant() == uuid::Variant::RFC4122);
            if !ok {
                c.errors.push(format!("uuid {u} is not an RFC 4122 v1/3/4/5 uuid"));
            }
        }
        None => c.warnings.push("no uuid: every upload would make a new battle".into()),
    }
    for (k, kind) in [("lobby", "lobby"), ("rule", "rule"), ("stage", "stage"), ("weapon", "weapon")] {
        if let Some(v) = s(k) {
            if refdata::get(kind, v).is_none() {
                c.errors.push(format!("{k} {v} is not a stat.ink key"));
            }
        }
    }
    if let Some(r) = s("result") {
        if !["win", "lose", "draw", "exempted_lose"].contains(&r) {
            c.errors.push(format!("result {r}"));
        }
    }
    for k in ["test", "knockout", "automated", "rank_up_battle"] {
        if let Some(v) = p.get(k).filter(|v| !v.is_null()) {
            if !matches!(v.as_str(), Some("yes" | "no")) && !v.is_boolean() {
                c.errors.push(format!("{k} = {v} (yes / no)"));
            }
        }
    }
    check_range(&mut c, p, "rank_in_team", 1.0, 4.0, "");
    for k in ["kill", "assist", "kill_or_assist", "death", "special", "signal"] {
        check_range(&mut c, p, k, 0.0, 99.0, "");
    }
    for k in ["inked", "our_team_inked", "their_team_inked"] {
        check_range(&mut c, p, k, 0.0, f64::MAX, "");
    }
    for k in ["our_team_count", "their_team_count", "our_team_percent", "their_team_percent"] {
        check_range(&mut c, p, k, 0.0, 100.0, "");
    }
    for k in ["x_power_before", "x_power_after"] {
        check_range(&mut c, p, k, 0.0, 99999.9, "");
    }
    for k in ["level_before", "level_after"] {
        check_range(&mut c, p, k, 1.0, 99.0, "");
    }
    for k in ["cash_before", "cash_after"] {
        check_range(&mut c, p, k, 0.0, 9_999_999.0, "");
    }
    let xmatch = s("lobby") == Some("xmatch");
    check_range(&mut c, p, "challenge_win", 0.0, 5.0, "");
    check_range(&mut c, p, "challenge_lose", 0.0, if xmatch { 5.0 } else { 3.0 }, "");
    let now = chrono::Utc::now().timestamp() as f64;
    for k in ["start_at", "end_at"] {
        check_range(&mut c, p, k, 1_640_995_200.0, now + 3600.0, "");
    }
    if let (Some(a), Some(b)) = (int("start_at"), int("end_at")) {
        if b < a {
            c.warnings.push(format!("end_at {b} before start_at {a}"));
        }
    }
    match (s("agent"), s("agent_version")) {
        (Some(a), Some(v)) if !a.is_empty() && a.chars().count() <= 64 && !v.is_empty() && v.chars().count() <= 255 => {}
        (None, None) => {}
        _ => c.errors.push("agent and agent_version: both or neither, 1-64 and 1-255 letters".into()),
    }
    if let Some(m) = p.get("medals") {
        match m.as_array() {
            Some(list) => {
                if list.len() > 3 {
                    c.warnings.push(format!("{} medals (the game gives 3 at most)", list.len()));
                }
                for x in list {
                    match x.as_str() {
                        Some(t) if (1..=64).contains(&t.chars().count()) => {
                            if !refdata::list("award").iter().any(|a| a.ja() == t) {
                                c.warnings.push(format!("medal {t} is no award name"));
                            }
                        }
                        _ => c.errors.push(format!("medal {x} (a string of 1-64 letters)")),
                    }
                }
            }
            None => c.errors.push("medals is not an array".into()),
        }
    }
    if !sum_ok(p) {
        c.warnings.push("kill + assist != kill_or_assist".into());
    }
    let mut mes = 0;
    for (key, ours) in [("our_team_players", true), ("their_team_players", false)] {
        let Some(team) = p.get(key) else { continue };
        let Some(rows) = team.as_array() else {
            c.errors.push(format!("{key} is not an array"));
            continue;
        };
        if rows.is_empty() || rows.len() > 4 {
            c.errors.push(format!("{key}: {} players (1-4)", rows.len()));
        }
        let mut ranks = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            let at = format!("{key}[{i}].");
            match r.get("me").and_then(|v| v.as_str()) {
                Some("yes") => {
                    mes += 1;
                    if !ours {
                        c.errors.push(format!("{at}me on the other team"));
                    }
                    // the player's row and the battle's own numbers are sent twice: the same
                    for k in ["kill", "assist", "kill_or_assist", "death", "special", "inked", "rank_in_team", "weapon"] {
                        if let (Some(a), Some(b)) = (r.get(k), p.get(k)) {
                            if a != b {
                                c.warnings.push(format!("{at}{k} {a} but the battle's {k} {b}"));
                            }
                        }
                    }
                }
                Some("no") => {}
                _ => c.errors.push(format!("{at}me missing (required, yes / no)")),
            }
            if let Some(n) = r.get("name").and_then(|v| v.as_str()) {
                if !(1..=NAME_MAX).contains(&n.chars().count()) {
                    c.errors.push(format!("{at}name {n:?} (1-10 letters)"));
                }
            }
            if let Some(w) = r.get("weapon").and_then(|v| v.as_str()) {
                if refdata::get("weapon", w).is_none() {
                    c.errors.push(format!("{at}weapon {w} is not a stat.ink key"));
                }
            }
            check_range(&mut c, r, "rank_in_team", 1.0, 4.0, &at);
            for k in ["kill", "assist", "kill_or_assist", "death", "special"] {
                check_range(&mut c, r, k, 0.0, 99.0, &at);
            }
            check_range(&mut c, r, "inked", 0.0, f64::MAX, &at);
            if !sum_ok(r) {
                c.warnings.push(format!("{at}kill + assist != kill_or_assist"));
            }
            if let Some(k) = r.get("rank_in_team").and_then(|v| v.as_i64()) {
                if ranks.contains(&k) {
                    c.warnings.push(format!("{at}rank_in_team {k} twice in the team"));
                }
                ranks.push(k);
            }
            if let Some(g) = r.get("gears") {
                for piece in ["headgear", "clothing", "shoes"] {
                    let Some(x) = g.get(piece) else { continue };
                    let subs = x.get("secondary_abilities").and_then(|v| v.as_array()).map_or(0, |v| v.len());
                    if subs > 3 {
                        c.errors.push(format!("{at}gears.{piece}: {subs} secondary abilities (0-3)"));
                    }
                }
            }
        }
    }
    if p.get("our_team_players").is_some() && mes != 1 {
        c.warnings.push(format!("{mes} players marked as the player"));
    }
    // the result and the counts (stat.ink's convention: counts reached, a knockout 100 to 0)
    if let (Some(r), Some(o), Some(t)) = (s("result"), int("our_team_count"), int("their_team_count")) {
        let agrees = match r {
            "win" => o > t || (o == t && s("knockout") != Some("yes")),
            "lose" => o < t || (o == t && s("knockout") != Some("yes")),
            _ => true,
        };
        if !agrees {
            c.warnings.push(format!("result {r} with counts {o}-{t}"));
        }
        if s("knockout") == Some("yes") && o.max(t) != 100 {
            c.warnings.push(format!("knockout with counts {o}-{t}"));
        }
    }
    if s("rule") == Some("nawabari") && (int("our_team_count").is_some() || s("knockout") == Some("yes")) {
        c.warnings.push("Turf War with counts or a knockout".into());
    }
    if let (Some(w), Some(l)) = (int("challenge_win"), int("challenge_lose")) {
        let (wmax, lmax) = if xmatch { (3, 3) } else { (5, 3) };
        if w > wmax || l > lmax || (w == wmax && l == lmax) {
            c.warnings.push(format!("challenge {w}-{l} cannot happen in {}", s("lobby").unwrap_or("?")));
        }
        match s("result") {
            Some("win") if w == 0 => c.warnings.push(format!("a win with challenge {w}-{l}")),
            Some("lose") if l == 0 => c.warnings.push(format!("a loss with challenge {w}-{l}")),
            _ => {}
        }
    }
    if let (Some(b), Some(a)) = (num("x_power_before"), num("x_power_after")) {
        if (a - b).abs() > 400.0 {
            c.warnings.push(format!("X power {b} -> {a}"));
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::ChallengeMarks;

    #[test]
    fn awards_and_the_challenge_go_into_the_payload() {
        let mut b = Battle { index: 1, lobby: Some("xmatch".into()), rule: Some("area".into()), result: Some(Outcome::Win), ..Default::default() };
        b.awards = vec!["overall_splatter_1".into(), "special_nicedama_1".into()];
        b.challenge = Some(ChallengeMarks { wins: 2, losses: 1, loss_slots: 3, done: false });
        let p = build_payload(&b, None, false);
        assert_eq!(p["medals"], json!(["バトル No.1", "ナイスダマ No.1"]));
        assert_eq!((p["challenge_win"].clone(), p["challenge_lose"].clone()), (json!(2), json!(1)));
        // a lobby with no challenge sends none, and no awards read sends no medals
        b.lobby = Some("bankara_open".into());
        b.awards.clear();
        let p = build_payload(&b, None, false);
        assert!(p.get("challenge_win").is_none() && p.get("medals").is_none());
    }

    // what stat.ink refuses a battle for, and what only disagrees with itself
    #[test]
    fn the_check_finds_what_stat_ink_refuses() {
        let ok = json!({"uuid": "b40eada9-1e6a-5c98-933f-0002207dd77d", "agent": "s3_analyzer", "agent_version": "1", "lobby": "xmatch", "rule": "area", "result": "win",
            "our_team_count": 100, "their_team_count": 0, "knockout": "yes", "kill": 3, "assist": 2, "kill_or_assist": 5,
            "our_team_players": [{"me": "yes", "name": "フリッパー", "kill": 3, "assist": 2, "kill_or_assist": 5}]});
        assert_eq!(check_payload(&ok), PayloadCheck::default());
        let mut bad = ok.clone();
        bad["our_team_players"][0]["name"] = json!("あいうえおかきくけこさ");
        bad["level_before"] = json!(152);
        bad["rule"] = json!("not_a_rule");
        let c = check_payload(&bad);
        assert_eq!(c.errors.len(), 3, "{:?}", c.errors);
        let mut odd = ok.clone();
        odd["kill"] = json!(4);
        odd["result"] = json!("lose");
        let c = check_payload(&odd);
        assert!(c.errors.is_empty() && c.warnings.len() >= 3, "{:?}", c.warnings);
    }

    #[test]
    fn only_a_challenge_the_lobby_can_have_is_sent() {
        let m = |wins, losses, done| ChallengeMarks { wins, losses, loss_slots: 3, done };
        assert!(challenge_possible(&m(2, 1, false), Some("xmatch"), Some(Outcome::Win)));
        assert!(challenge_possible(&m(3, 2, true), Some("xmatch"), Some(Outcome::Win)));
        assert!(!challenge_possible(&m(4, 1, false), Some("xmatch"), Some(Outcome::Win)));
        assert!(!challenge_possible(&m(0, 1, false), Some("xmatch"), Some(Outcome::Win)));
        assert!(challenge_possible(&m(4, 2, false), Some("bankara_challenge"), Some(Outcome::Lose)));
        assert!(!challenge_possible(&m(1, 0, false), Some("bankara_open"), Some(Outcome::Win)));
    }
}
