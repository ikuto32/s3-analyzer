//! From the text the readers read to what it means: X power, counts, the death label, the
//! judge, WIN/LOSE, the rule and lobby names, the clock overlay.

use super::*;

/// An X power ("2381.4"; "23814" when the decimal point was not read: X power always has one
/// decimal and four integer digits in practice).
pub fn parse_x_power(text: &str) -> Option<f64> {
    let t = normalize_digits(text);
    if let Some(m) = re!(r"(\d{3,4})[.,](\d)").captures(&t) {
        return format!("{}.{}", &m[1], &m[2]).parse::<f64>().ok();
    }
    let m = re!(r"(?:^|\D)(\d{5})(?:\D|$)").captures(&t)?;
    let d = &m[1];
    format!("{}.{}", &d[..4], &d[4..]).parse::<f64>().ok()
}

/// The number under a "のこり" label (0..=100); the label itself may leak into the crop.
pub fn parse_count(text: &str) -> Option<i32> {
    let t: String = normalize_digits(text).chars().map(|c| if c.is_ascii_digit() { c } else { ' ' }).collect();
    // the longest digit run (a leaked label glyph read as a digit is short)
    let best = t.split_whitespace().max_by_key(|d| d.len())?;
    if best.len() > 3 {
        return None;
    }
    let v: i32 = best.parse().ok()?;
    (0..=100).contains(&v).then_some(v)
}

pub(super) const DEAD_MARKERS: &[&str] = &["やら", "られ", "れた", "やられ", "やS", "やs", "や5", "らh", "Sh"];

pub(super) const ALIVE_MARKERS: &[&str] = &["カモ", "モン", "EJ", "Ed", "E3", "Ey", "nE", "カE", "力E", "fJ", "hty", "ntJ", "モJ", "tJ", "hE"];

/// OCR renderings observed for the bottom-left label (カモン while alive, やられた while splatted).
pub fn classify_death_label(txt: &str) -> Option<bool> {
    if txt.is_empty() {
        return None;
    }
    if DEAD_MARKERS.iter().any(|k| txt.contains(k)) {
        return Some(true);
    }
    if ALIVE_MARKERS.iter().any(|k| txt.contains(k)) {
        return Some(false);
    }
    None
}

/// A share of the turf as the result screen of Turf War writes it ("50.5%"): 0.0 to 100.0.
pub fn parse_percent(text: &str) -> Option<f32> {
    let t = crate::text::normalize_digits(text);
    let m = crate::text::re!(r"(\d{1,3})\s*[.,・]\s*(\d)\s*[%％]").captures(&t)?;
    let v: f32 = format!("{}.{}", &m[1], &m[2]).parse().ok()?;
    (0.0..=100.0).contains(&v).then_some(v)
}

pub fn looks_like_judge(text: &str) -> bool {
    !text.is_empty()
        && (["カウント", "ウント", "ノック", "クアウ", "ックア"].iter().any(|k| text.contains(k)) || text.chars().any(|c| c.is_ascii_digit()))
}

/// WIN! / LOSE... as OCR tends to render them (WIL!, W1N, LO5E ...).
pub fn result_from_text(text: &str) -> Option<Outcome> {
    let t: String = text.to_uppercase().chars().filter(|c| !c.is_whitespace()).collect();
    if t.is_empty() {
        return None;
    }
    if t.contains("WIN") || re!(r"W[I1L|]").is_match(&t) {
        return Some(Outcome::Win);
    }
    if t.contains("LOSE") || re!(r"L[O0][S5]").is_match(&t) || t.starts_with("LO") {
        return Some(Outcome::Lose);
    }
    None
}

/// Rule names as they appear in intro titles and subtitles, lobby and scoreboard texts.
pub(super) const RULE_NAMES: &[(&str, &[&str])] = &[
    ("area", &["エリア", "ェリア", "エリァ"]),
    ("yagura", &["ヤグラ", "ヤクラ", "ャグラ"]),
    ("hoko", &["ホコ"]),
    ("asari", &["アサリ"]),
    ("tricolor", &["トリカラ", "リカラ"]),
    ("nawabari", &["ナワバリ", "ワバリ"]),
];

/// Partial names and objective phrases, used only when no rule name was read. "ゴールに運" is in both
/// the ヤグラ and the ホコ subtitle, so it must not decide (it once turned every ホコ intro into ヤグラ:
/// the big title font often OCRs as garbage and the subtitle decides).
pub(super) const RULE_HINTS: &[(&str, &[&str])] = &[("area", &["確保"]), ("yagura", &["グラ"]), ("asari", &["サリ", "ゴールに入"])];

pub fn rule_from_text(text: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    for table in [RULE_NAMES, RULE_HINTS] {
        for (key, needles) in table {
            if needles.iter().any(|n| text.contains(n)) {
                return Some((*key).to_string());
            }
        }
    }
    refdata::fuzzy_key("rule", text, 0.6).map(|(k, _)| k.to_string())
}

/// Lobby names as the scoreboard's header shows them, but for a Splatfest's (told first, in
/// `lobby_from_text`: its two kinds carry the words that tell the two Anarchy kinds apart).
pub(super) const LOBBY_PATTERNS: &[(&str, &[&str])] = &[
    ("xmatch", &["X"]),
    // (the readings of the lobby's panel header lose letters: "バゴカラマッチ(チャレゴダ)")
    ("bankara_challenge", &["チャレンジ", "チャレ"]),
    ("bankara_open", &["オープン", "オープ", "-プン", "ープン"]),
    ("regular", &["レギュラー", "ナワバリ"]),
    ("event", &["イベント"]),
    ("private", &["プライベート"]),
];

pub fn lobby_from_text(text: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    let t = text.to_uppercase();
    // フェスマッチ（オープン） and フェスマッチ（チャレンジ）; the name without its kind is Pro, as it was
    if t.contains("フェス") {
        return Some(if t.contains("オープ") || t.contains("プン") { "splatfest_open" } else { "splatfest_challenge" }.to_string());
    }
    for (key, needles) in LOBBY_PATTERNS {
        if needles.iter().any(|n| t.contains(&n.to_uppercase())) {
            return Some((*key).to_string());
        }
    }
    None
}

/// "2026.07.04" + "00:28:44" overlay -> local date-time (seconds optional).
pub fn parse_clock(date: &str, time: &str) -> Option<NaiveDateTime> {
    let dd: String = normalize_digits(date).chars().filter(|c| c.is_ascii_digit()).collect();
    let tt: String = normalize_digits(time).chars().filter(|c| c.is_ascii_digit()).collect();
    if dd.len() < 8 || tt.len() < 4 {
        return None;
    }
    let y: i32 = dd[0..4].parse().ok()?;
    let mo: u32 = dd[4..6].parse().ok()?;
    let da: u32 = dd[6..8].parse().ok()?;
    let hh: u32 = tt[0..2].parse().ok()?;
    let mm: u32 = tt[2..4].parse().ok()?;
    let ss: u32 = if tt.len() >= 6 { tt[4..6].parse().ok()? } else { 0 };
    if !(2015..=2100).contains(&y) || hh > 23 || mm > 59 {
        return None;
    }
    let d = chrono::NaiveDate::from_ymd_opt(y, mo, da)?;
    d.and_hms_opt(hh, mm, ss.min(59))
}

#[cfg(test)]
mod percent_tests {
    use super::parse_percent;

    #[test]
    fn turf_shares_as_the_result_screen_writes_them() {
        assert_eq!(parse_percent("50.5%"), Some(50.5));
        assert_eq!(parse_percent("ML7.4%"), Some(7.4));
        assert_eq!(parse_percent("34.99"), None);
        assert_eq!(parse_percent("314.9%"), None);
    }
}
