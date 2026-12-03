//! Static reference lists (weapons, stages, rules, lobbies) snapshotted from stat.ink's public API,
//! embedded at compile time, plus fuzzy matching of OCR text to their Japanese names.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
pub struct Named {
    pub key: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub name: HashMap<String, String>,
    #[serde(default, rename = "type")]
    pub kind: Option<Box<Named>>,
    #[serde(default)]
    pub sub: Option<Box<Named>>,
    #[serde(default)]
    pub special: Option<Box<Named>>,
}

impl Named {
    pub fn ja(&self) -> &str {
        self.name.get("ja_JP").or_else(|| self.name.get("en_US")).map(|s| s.as_str()).unwrap_or(&self.key)
    }
    pub fn en(&self) -> &str {
        self.name.get("en_US").map(|s| s.as_str()).unwrap_or(&self.key)
    }
}

static WEAPONS: &str = include_str!("../../refdata/weapon.json");
static STAGES: &str = include_str!("../../refdata/stage.json");
static RULES: &str = include_str!("../../refdata/rule.json");
static LOBBIES: &str = include_str!("../../refdata/lobby.json");
/// the awards shown after a battle ("バトル No.1"): names as the game draws them, with stat.ink's
/// English names (its CSV) beside them
static AWARDS: &str = include_str!("../../refdata/award.json");

fn parse(kind: &str) -> Vec<Named> {
    let src = match kind {
        "weapon" => WEAPONS,
        "stage" => STAGES,
        "rule" => RULES,
        "lobby" => LOBBIES,
        "award" => AWARDS,
        _ => "[]",
    };
    serde_json::from_str(src).expect("embedded refdata is valid JSON")
}

pub fn list(kind: &str) -> &'static [Named] {
    static CACHE: OnceLock<HashMap<&'static str, Vec<Named>>> = OnceLock::new();
    let m = CACHE.get_or_init(|| {
        ["weapon", "stage", "rule", "lobby", "award"].into_iter().map(|k| (k, parse(k))).collect()
    });
    m.get(kind).map(|v| v.as_slice()).unwrap_or(&[])
}

pub fn get(kind: &str, key: &str) -> Option<&'static Named> {
    list(kind).iter().find(|n| n.key == key)
}

pub fn name_ja(kind: &str, key: &str) -> String {
    get(kind, key).map(|n| n.ja().to_string()).unwrap_or_else(|| key.to_string())
}

/// The name shown to the player, in the display language (`crate::lang`): the official Japanese or
/// English name, or `name.<kind>.<key>` from another language's catalog (English when it has none).
pub fn name(kind: &str, key: &str) -> String {
    let lang = crate::lang::lang();
    match lang.as_str() {
        "ja" => name_ja(kind, key),
        "en" => get(kind, key).map(|n| n.en().to_string()).unwrap_or_else(|| key.to_string()),
        _ => crate::lang::template(&format!("name.{kind}.{key}"))
            .unwrap_or_else(|| get(kind, key).map(|n| n.en().to_string()).unwrap_or_else(|| key.to_string())),
    }
}

/// The (kind, key) of a name given in Japanese (as read on screen): a weapon, sub, special, stage,
/// mode or lobby. Subs and specials have kind "sub" / "special".
pub fn key_of_ja(ja: &str) -> Option<(&'static str, &'static str)> {
    static CACHE: OnceLock<HashMap<String, (&'static str, &'static str)>> = OnceLock::new();
    let m = CACHE.get_or_init(|| {
        let mut m = HashMap::new();
        for w in list("weapon") {
            m.entry(w.ja().to_string()).or_insert(("weapon", w.key.as_str()));
            for (kind, n) in [("sub", &w.sub), ("special", &w.special)] {
                if let Some(n) = n {
                    m.entry(n.ja().to_string()).or_insert((kind, n.key.as_str()));
                }
            }
        }
        for kind in ["stage", "rule", "lobby"] {
            for n in list(kind) {
                m.entry(n.ja().to_string()).or_insert((kind, n.key.as_str()));
            }
        }
        m
    });
    m.get(ja.trim()).copied()
}

/// A name given in Japanese, in the display language (None when it is not a known name).
pub fn name_of_ja(ja: &str) -> Option<String> {
    let (kind, key) = key_of_ja(ja)?;
    let lang = crate::lang::lang();
    if lang == "ja" {
        return Some(ja.trim().to_string());
    }
    if let Some(n) = crate::lang::template(&format!("name.{kind}.{key}")).filter(|_| lang != "en") {
        return Some(n);
    }
    // subs and specials live inside the weapons' entries
    let en = match kind {
        "sub" | "special" => list("weapon").iter().find_map(|w| {
            let n = if kind == "sub" { w.sub.as_deref() } else { w.special.as_deref() }?;
            (n.key == key).then(|| n.en().to_string())
        }),
        _ => get(kind, key).map(|n| n.en().to_string()),
    };
    en
}

pub fn key_for_alias(kind: &str, alias: &str) -> Option<&'static str> {
    list(kind).iter().find(|n| n.key == alias || n.aliases.iter().any(|a| a == alias)).map(|n| n.key.as_str())
}

fn normalize(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, ' ' | '　' | '!' | '！' | '・')).collect()
}

/// Matching characters in the Ratcliff/Obershelp sense (longest common substring, then recurse on
/// both sides), i.e. what Python's `difflib.SequenceMatcher.ratio()` counts.
fn matching_chars(a: &[char], b: &[char]) -> usize {
    if a.is_empty() || b.is_empty() {
        return 0;
    }
    let (mut best_len, mut best_i, mut best_j) = (0usize, 0usize, 0usize);
    let mut prev = vec![0usize; b.len() + 1];
    for i in 0..a.len() {
        let mut cur = vec![0usize; b.len() + 1];
        for j in 0..b.len() {
            if a[i] == b[j] {
                cur[j + 1] = prev[j] + 1;
                if cur[j + 1] > best_len {
                    best_len = cur[j + 1];
                    best_i = i + 1 - best_len;
                    best_j = j + 1 - best_len;
                }
            }
        }
        prev = cur;
    }
    if best_len == 0 {
        return 0;
    }
    best_len + matching_chars(&a[..best_i], &b[..best_j]) + matching_chars(&a[best_i + best_len..], &b[best_j + best_len..])
}

/// `2 * matches / (len a + len b)`, 0..1 (difflib's ratio).
pub fn similarity(a: &str, b: &str) -> f64 {
    let (ca, cb): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if ca.is_empty() && cb.is_empty() {
        return 1.0;
    }
    2.0 * matching_chars(&ca, &cb) as f64 / (ca.len() + cb.len()) as f64
}

/// Map OCR text to the closest entry's Japanese (or English) name. Returns (key, similarity).
pub fn fuzzy_key(kind: &str, text: &str, cutoff: f64) -> Option<(&'static str, f64)> {
    if text.trim().is_empty() {
        return None;
    }
    let t = normalize(text);
    let mut best: Option<(&str, f64)> = None;
    for n in list(kind) {
        for cand in [n.name.get("ja_JP"), n.name.get("en_US")].into_iter().flatten() {
            let c = normalize(cand);
            if c.is_empty() {
                continue;
            }
            let mut r = strsim::normalized_levenshtein(&t, &c).max(similarity(&t, &c));
            if c.contains(&t) || t.contains(&c) {
                let (a, b) = (c.chars().count() as f64, t.chars().count() as f64);
                r = r.max(a.min(b) / a.max(b) * 0.95 + 0.05);
            }
            if best.map_or(true, |(_, br)| r > br) {
                best = Some((n.key.as_str(), r));
            }
        }
    }
    best.filter(|(_, r)| *r >= cutoff)
}

pub const RULE_JA: &[(&str, &str)] = &[
    ("nawabari", "ナワバリ"), ("area", "ガチエリア"), ("yagura", "ガチヤグラ"),
    ("hoko", "ガチホコ"), ("asari", "ガチアサリ"), ("tricolor", "トリカラ"),
];

pub const LOBBY_JA: &[(&str, &str)] = &[
    ("regular", "レギュラー"), ("bankara_challenge", "バンカラ(チャレンジ)"), ("bankara_open", "バンカラ(オープン)"),
    ("xmatch", "Xマッチ"), ("splatfest_challenge", "フェス(チャレンジ)"), ("splatfest_open", "フェス(オープン)"),
    ("event", "イベントマッチ"), ("private", "プライベート"),
];

pub fn rule_ja(key: &str) -> &str {
    RULE_JA.iter().find(|(k, _)| *k == key).map(|(_, v)| *v).unwrap_or(key)
}

pub fn lobby_ja(key: &str) -> &str {
    LOBBY_JA.iter().find(|(k, _)| *k == key).map(|(_, v)| *v).unwrap_or(key)
}

pub const WEAPON_TYPE_JA: &[(&str, &str)] = &[
    ("shooter", "シューター"),
    ("blaster", "ブラスター"),
    ("roller", "ローラー"),
    ("brush", "フデ"),
    ("charger", "チャージャー"),
    ("slosher", "スロッシャー"),
    ("spinner", "スピナー"),
    ("maneuver", "マニューバー"),
    ("brella", "シェルター"),
    ("stringer", "ストリンガー"),
    ("wiper", "ワイパー"),
    ("reelgun", "リールガン"),
];

pub fn weapon_type_ja(key: &str) -> String {
    WEAPON_TYPE_JA.iter().find(|(k, _)| *k == key).map(|(_, v)| v.to_string()).unwrap_or_else(|| key.to_string())
}

/// Seconds the trailing team may lack the objective before overtime ends (game data 11.x).
pub fn overtime_grace(rule: Option<&str>) -> Option<f64> {
    match rule? {
        "area" => Some(10.0),
        "yagura" => Some(5.0),
        "hoko" => Some(15.0),
        "asari" => Some(20.0),
        _ => None,
    }
}

/// Gear abilities in stat.ink's keys. A main counts 10 ability points, a sub 3; a main-only ability
/// counts 10.
pub const ABILITIES: [&str; 26] = [
    "ink_saver_main",
    "ink_saver_sub",
    "ink_recovery_up",
    "run_speed_up",
    "swim_speed_up",
    "special_charge_up",
    "special_saver",
    "special_power_up",
    "quick_respawn",
    "quick_super_jump",
    "sub_power_up",
    "ink_resistance_up",
    "sub_resistance_up",
    "intensify_action",
    "opening_gambit",
    "last_ditch_effort",
    "tenacity",
    "comeback",
    "ninja_squid",
    "haunt",
    "thermal_ink",
    "respawn_punisher",
    "ability_doubler",
    "stealth_jump",
    "object_shredder",
    "drop_roller",
];
pub const N_AB: usize = ABILITIES.len();

/// Japanese and English names of `ABILITIES` (as the game writes them) and their icon in
/// `<data>/assets/skill/` (Leanny/splat3's internal names).
pub const ABILITY_NAMES: [(&str, &str, &str); N_AB] = [
    ("インク効率アップ(メイン)", "Ink Saver (Main)", "MainInk_Save.png"),
    ("インク効率アップ(サブ)", "Ink Saver (Sub)", "SubInk_Save.png"),
    ("インク回復力アップ", "Ink Recovery Up", "InkRecovery_Up.png"),
    ("ヒト移動速度アップ", "Run Speed Up", "HumanMove_Up.png"),
    ("イカダッシュ速度アップ", "Swim Speed Up", "SquidMove_Up.png"),
    ("スペシャル増加量アップ", "Special Charge Up", "SpecialIncrease_Up.png"),
    ("スペシャル減少量ダウン", "Special Saver", "RespawnSpecialGauge_Save.png"),
    ("スペシャル性能アップ", "Special Power Up", "SpecialSpec_Up.png"),
    ("復活時間短縮", "Quick Respawn", "RespawnTime_Save.png"),
    ("スーパージャンプ時間短縮", "Quick Super Jump", "JumpTime_Save.png"),
    ("サブ性能アップ", "Sub Power Up", "SubSpec_Up.png"),
    ("相手インク影響軽減", "Ink Resistance Up", "OpInkEffect_Reduction.png"),
    ("サブ影響軽減", "Sub Resistance Up", "SubEffect_Reduction.png"),
    ("アクション強化", "Intensify Action", "Action_Up.png"),
    ("スタートダッシュ", "Opening Gambit", "StartAllUp.png"),
    ("ラストスパート", "Last-Ditch Effort", "EndAllUp.png"),
    ("逆境強化", "Tenacity", "MinorityUp.png"),
    ("カムバック", "Comeback", "ComeBack.png"),
    ("イカニンジャ", "Ninja Squid", "SquidMoveSpatter_Reduction.png"),
    ("リベンジ", "Haunt", "DeathMarking.png"),
    ("サーマルインク", "Thermal Ink", "ThermalInk.png"),
    ("復活ペナルティアップ", "Respawn Punisher", "Exorcist.png"),
    ("追加ギアパワー倍化", "Ability Doubler", "ExSkillDouble.png"),
    ("ステルスジャンプ", "Stealth Jump", "SuperJumpSign_Hide.png"),
    ("対物攻撃力アップ", "Object Shredder", "ObjectEffect_Up.png"),
    ("受け身術", "Drop Roller", "SomersaultLanding.png"),
];

pub fn ability_index(key: &str) -> Option<usize> {
    ABILITIES.iter().position(|a| *a == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookups() {
        assert_eq!(name_ja("rule", "area"), "ガチエリア");
        assert_eq!(key_for_alias("weapon", "240"), Some("rapid"));
        assert_eq!(fuzzy_key("stage", "カジキ空港", 0.45).map(|(k, _)| k), Some("kajiki"));
        assert_eq!(fuzzy_key("stage", "テライ高架", 0.45).map(|(k, _)| k), Some("decaline"));
        assert!(fuzzy_key("stage", "", 0.45).is_none());
    }
}
