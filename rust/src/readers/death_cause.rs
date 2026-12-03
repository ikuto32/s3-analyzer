//! What splatted the player, from the death banner's first line ("ダイナモローラー で" -> the main
//! weapon ダイナモローラー): its kind (main, sub, special or another cause such as a fall), its stat.ink
//! key and its name. Every weapon, sub and special name is matched, tolerating what the readers make
//! of the banner's font.

use serde::{Deserialize, Serialize};

use crate::refdata;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct DeathCause {
    /// main | sub | special | other
    pub kind: String,
    /// stat.ink key of the weapon / sub / special (None for other causes)
    pub key: Option<String>,
    /// Japanese name as shown on screen
    pub name: String,
    /// class of a main weapon (shooter, charger, ...)
    pub weapon_type: Option<String>,
}

impl DeathCause {
    /// The cause as shown to the player (its name in the display language, `crate::lang`).
    pub fn shown(&self) -> DeathCause {
        let mut c = self.clone();
        c.name = crate::lang::word(&self.name);
        c
    }

    pub fn kind_ja(&self) -> &'static str {
        match self.kind.as_str() {
            "main" => "メイン",
            "sub" => "サブ",
            "special" => "スペシャル",
            _ => "その他",
        }
    }
}

struct Name {
    kind: &'static str,
    key: String,
    name: String,
    norm: String,
    weapon_type: Option<String>,
}

/// Causes that are not weapons, as a death banner would word them. (The game draws no banner for
/// a fall or drowning: `crate::why::reasons` tells those by how soon the player is back.)
const OTHER_CAUSES: &[(&str, &str)] = &[("場外", "場外に落下"), ("落下", "場外に落下"), ("水没", "水没"), ("ガチホコショット", "ガチホコショット"), ("ホコショット", "ガチホコショット")];

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '!' | '！' | '.' | '・' | '_' | '"' | '\''))
        .map(|c| match c {
            // OCR renders the long vowel mark as a dash or a kanji one
            'ー' | '一' | '—' | '−' | '-' | '~' | '～' => 'ー',
            c => c,
        })
        .collect()
}

fn names() -> &'static [Name] {
    static CACHE: std::sync::OnceLock<Vec<Name>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let mut out: Vec<Name> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for w in refdata::list("weapon") {
            let ja = w.ja().to_string();
            if seen.insert(("main", ja.clone())) {
                out.push(Name { kind: "main", key: w.key.clone(), norm: norm(&ja), name: ja, weapon_type: w.kind.as_ref().map(|k| k.key.clone()) });
            }
            for (kind, n) in [("sub", &w.sub), ("special", &w.special)] {
                if let Some(n) = n {
                    let ja = n.ja().to_string();
                    if seen.insert((kind, ja.clone())) {
                        out.push(Name { kind, key: n.key.clone(), norm: norm(&ja), name: ja, weapon_type: None });
                    }
                }
            }
        }
        out
    })
}

/// The cause named by the banner's first line ("ダイナモローラー で" -> main weapon ダイナモローラー).
pub fn match_cause(text: &str) -> Option<DeathCause> {
    let mut t = norm(text);
    for suffix in ["にやられた", "でやられた", "やられた", "で"] {
        if let Some(s) = t.strip_suffix(suffix) {
            t = s.to_string();
        }
    }
    if t.chars().count() < 2 {
        return None;
    }
    // ".52ガロン" / ".96ガロン": the small katakana after the digits OCRs as garbage ("52ñOン", ".520")
    for (digits, base) in [("52", ".52ガロン"), ("96", ".96ガロン")] {
        let lead: String = t.trim_start_matches('.').chars().take(2).collect();
        if lead == digits && !t.contains("ガロンデコ") {
            if let Some(n) = names().iter().find(|n| n.name == base) {
                return Some(cause_of(n));
            }
        }
    }
    if t.contains("コショット") || t.contains("ホコショ") {
        return Some(DeathCause { kind: "other".into(), key: None, name: "ガチホコショット".into(), weapon_type: None });
    }
    // the Rainmaker's shield: hit by it ("ガチホコの バリアで"), or caught when the opponents burst it
    // ("ガチホコの爆発で", seen in the 2025-09-02 recording; read as "ガチホコウ爆発で", "子ホコの爆発で",
    // "ガチホコの憬発で", and by the glyph reader as "ガチホコ 燈 で")
    if t.contains("ホコ") || t.contains("市コ") {
        if t.contains("バリア") {
            return Some(DeathCause { kind: "other".into(), key: None, name: "ガチホコのバリア".into(), weapon_type: None });
        }
        if t.contains('爆') || t.contains('発') || t.contains('燈') {
            return Some(DeathCause { kind: "other".into(), key: None, name: "ガチホコの爆発".into(), weapon_type: None });
        }
    }
    for (needle, name) in OTHER_CAUSES {
        if t.contains(needle) {
            return Some(DeathCause { kind: "other".into(), key: None, name: (*name).into(), weapon_type: None });
        }
    }
    let all = names();
    // exact name first (longest wins: ".96ガロンデコ" over ".96ガロン")
    if let Some(n) = all.iter().filter(|n| n.norm == t).max_by_key(|n| n.norm.chars().count()) {
        return Some(cause_of(n));
    }
    let best = all
        .iter()
        .map(|n| (n, refdata::similarity(&n.norm, &t)))
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))?;
    if best.1 >= 0.62 {
        Some(cause_of(best.0))
    } else {
        None
    }
}

fn cause_of(n: &Name) -> DeathCause {
    DeathCause { kind: n.kind.into(), key: Some(n.key.clone()), name: n.name.clone(), weapon_type: n.weapon_type.clone() }
}
