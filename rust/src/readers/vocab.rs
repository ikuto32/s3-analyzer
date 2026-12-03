//! What each HUD text field can say, for learning its glyphs from OCR-labelled samples
//! (`glyphs::build_fonts`): the canonical form of a label (the OCR text cleaned up or snapped to a
//! known name; `None` = not a usable sample), and the whole words of a field that are learnt and
//! read as one glyph each.
//!
//! Most fields are a closed vocabulary drawn in a fixed font: the bottom-left label is カモン or
//! やられた, the result banner WIN! or LOSE..., the intro names one of the rules and stages. The
//! kill feed and the scoreboard show names, but with the game's name hiding on (as in these
//! recordings) a name is a headgear name, so the feed's characters are a small set too. OCR reads
//! these crops with errors; snapping its reading to the vocabulary gives clean labels, and a word
//! glyph per entry reads them back exactly.

use crate::detectors::{classify_death_label, lobby_from_text, result_from_text, rule_from_text, Outcome};
use crate::refdata;
use crate::text::Field;

/// The lobbies as the header of the lobby's own-result panel writes them (stat.ink key, text).
pub const PANEL_LOBBIES: &[(&str, &str)] = &[
    ("xmatch", "Xマッチ"),
    ("bankara_challenge", "バンカラマッチ(チャレンジ)"),
    ("bankara_open", "バンカラマッチ(オープン)"),
    ("splatfest_challenge", "フェスマッチ(チャレンジ)"),
    ("splatfest_open", "フェスマッチ(オープン)"),
    ("regular", "レギュラーマッチ"),
    ("event", "イベントマッチ"),
    ("private", "プライベートマッチ"),
];

/// Whole words of a field, learnt and read as one glyph each. In a label, the longest word at a
/// position is taken first.
pub fn field_words(field: Field) -> Vec<String> {
    let names = |kind: &str| refdata::list(kind).iter().map(|n| n.ja().to_string()).collect::<Vec<_>>();
    let v: Vec<String> = match field {
        Field::Timer => vec!["延長中！".into()],
        Field::Feed => vec!["をたおした！".into()],
        Field::Judge => vec!["カウント".into(), "ノックアウト".into()],
        Field::CamonLabel => vec!["カモン".into(), "やられた".into()],
        Field::DeathLine2 => vec!["やられた！".into()],
        Field::ResultBanner | Field::SbTopLabel | Field::SbBottomLabel => vec!["WIN!".into(), "LOSE...".into()],
        Field::IntroRule | Field::LobbyRule | Field::Objective => names("rule"),
        Field::Matchmaking => vec!["マッチメイク中...".into(), "秒経過".into()],
        Field::SbRuleStage => names("rule").into_iter().chain(names("stage")).collect(),
        Field::SbCountLine => vec!["カウント".into(), "ノックアウト".into()],
        Field::IntroStage | Field::LobbyStage => names("stage"),
        Field::SbLobby => names("lobby"),
        Field::PanelLobby => PANEL_LOBBIES.iter().map(|(_, n)| n.to_string()).collect(),
        Field::Award => names("award"),
        _ => Vec::new(),
    };
    let mut v = v;
    v.sort();
    v.dedup();
    v
}

/// The lowest correlation a glyph of the field is read at. Whole words correlate lower than single
/// glyphs on busy scenery, and a closed vocabulary leaves little to confuse them with.
pub fn accept(field: Field) -> f32 {
    match field {
        Field::CamonLabel | Field::DeathLine2 | Field::ResultBanner | Field::SbTopLabel | Field::SbBottomLabel | Field::IntroRule | Field::LobbyRule | Field::IntroStage | Field::LobbyStage | Field::SbLobby | Field::PanelLobby | Field::Objective | Field::SbRuleStage | Field::Award => 0.55,
        _ => 0.7,
    }
}

/// The training label of a harvested sample: what the crop says, in the form the reader is to
/// output, or `None` when OCR's reading is not trustworthy enough to teach.
pub fn canonical_label(field: Field, text: &str, score: f32) -> Option<String> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    match field {
        Field::CamonLabel => {
            if score < 0.5 {
                return None;
            }
            classify_death_label(t).map(|dead| if dead { "やられた".to_string() } else { "カモン".to_string() })
        }
        Field::DeathLine2 => {
            let dead = ["やられ", "られた", "やら", "らh", "ゃら", "pら"].iter().any(|k| t.contains(k));
            (dead && score >= 0.5).then(|| "やられた！".to_string())
        }
        Field::ResultBanner | Field::SbTopLabel | Field::SbBottomLabel => {
            if score < 0.6 {
                return None;
            }
            Some(match result_from_text(t)? {
                Outcome::Win => "WIN!".into(),
                Outcome::Lose => "LOSE...".into(),
            })
        }
        // the intro's objective sentence is taught as its rule's name (what the pipeline reads from it)
        Field::IntroRule | Field::LobbyRule | Field::Objective => {
            if score < 0.6 {
                return None;
            }
            rule_from_text(t).map(|k| refdata::name_ja("rule", &k))
        }
        Field::Matchmaking => {
            if score < 0.7 || !(t.contains("マッチ") || t.contains("メイク")) {
                return None;
            }
            let digits: String = t.chars().filter(|c| c.is_ascii_digit()).collect();
            (!digits.is_empty() && digits.len() <= 3).then(|| format!("マッチメイク中...{digits}秒経過"))
        }
        Field::SbRuleStage => {
            if score < 0.7 {
                return None;
            }
            let rule = rule_from_text(t)?;
            let stage = refdata::fuzzy_key("stage", t, 0.5).map(|(k, _)| k)?;
            Some(format!("{}{}", refdata::name_ja("rule", &rule), refdata::name_ja("stage", stage)))
        }
        Field::IntroStage | Field::LobbyStage => {
            if score < 0.6 {
                return None;
            }
            refdata::fuzzy_key("stage", t, 0.6).map(|(k, _)| refdata::name_ja("stage", k))
        }
        Field::PanelLobby => {
            if score < 0.6 {
                return None;
            }
            let k = lobby_from_text(t)?;
            PANEL_LOBBIES.iter().find(|(key, _)| *key == k).map(|(_, n)| n.to_string())
        }
        Field::SbLobby => {
            if score < 0.6 {
                return None;
            }
            lobby_from_text(t).map(|k| refdata::lobby_ja(&k).to_string())
        }
        Field::Award => {
            // (OCR's poor readings snap to the wrong name: "7バトNo.1" at 0.66 was アシスト数 No.1)
            if score < 0.85 {
                return None;
            }
            award_key(t).map(|k| refdata::name_ja("award", k))
        }
        Field::JudgePct => {
            // (OCR reads "37.4%" as "ML7.4%" at 0.88: only near-certain readings teach)
            if score < 0.95 {
                return None;
            }
            crate::detectors::parse_percent(t).map(|v| format!("{v:.1}%"))
        }
        Field::Cash | Field::Level => {
            let d = crate::text::normalize_digits(t);
            let digits: String = d.chars().filter(|c| !c.is_whitespace() && *c != ',').collect();
            (score >= 0.6 && !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())).then_some(digits)
        }
        Field::Judge => {
            if score < 0.8 {
                return None;
            }
            if t.contains("ノック") || t.contains("クアウ") {
                return Some("ノックアウト".into());
            }
            // "NNカウント": the digits before the word
            let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
            let rest: String = t.chars().skip(digits.chars().count()).collect();
            let word = ["カウント", "ウント", "カウン"].iter().any(|k| rest.contains(k));
            (word && !digits.is_empty() && digits.len() <= 3 && digits.parse::<u32>().map_or(false, |v| v <= 100)).then(|| format!("{digits}カウント"))
        }
        Field::Feed => {
            if score < 0.8 {
                return None;
            }
            // a kill: "<name>をたおした！"; the name is what comes before を (hidden names are
            // headgear names: kana, long vowel marks)
            let markers = ["をたおした", "をたおしだ", "をたおし", "をおした"];
            let i = markers.iter().filter_map(|m| t.find(m)).min()?;
            // the splat icon left of the name reads as 卡 / 长 (rows recorded before it was cropped out)
            let name = norm_name(t[..i].trim_start_matches(|c: char| "卡长長".contains(c)));
            (name.chars().count() >= 2).then(|| format!("{name}をたおした！"))
        }
        Field::DeathLine1 => {
            if score < 0.8 {
                return None;
            }
            // "<weapon>で": snapped to the reference weapon / sub / special names
            let c = crate::readers::death_cause::match_cause(t)?;
            Some(if c.kind == "other" { c.name } else { format!("{}で", c.name) })
        }
        // the lobby shows "Xパワー:2512.2", the result panel the number alone
        Field::XPowerResult => {
            if score < 0.85 {
                return None;
            }
            crate::text::re!(r"(\d{4})[.,](\d)").captures(t).map(|m| format!("{}.{}", &m[1], &m[2]))
        }
        Field::XPower => {
            if score < 0.85 {
                return None;
            }
            let n = crate::text::re!(r"(\d{4})[.,](\d)").captures(t).map(|m| format!("{}.{}", &m[1], &m[2]))?;
            // the reader sees the number only (glyphs::text_part)
            Some(n)
        }
        // a scoreboard stat cell: "x" and two digits ("x08"); OCR reads the x as ?, 2, x or nothing
        Field::SbStat => {
            if score < 0.6 {
                return None;
            }
            let mut d: String = crate::text::normalize_digits(t).chars().filter(|c| c.is_ascii_digit()).collect();
            if d.len() == 3 && d.starts_with('2') {
                d.remove(0);
            }
            (d.len() == 2).then(|| format!("x{d}"))
        }
        Field::SbName => {
            // a name; the inked points beside it ("1181p") leak into some readings
            if score < 0.85 || t.ends_with('p') && t.chars().rev().nth(1).map_or(false, |c| c.is_ascii_digit()) {
                return None;
            }
            let n = norm_name(t);
            (n.chars().count() >= 2).then_some(n)
        }
        _ => label_ok(field, t, score).then(|| t.to_string()),
    }
}

/// A name as one spelling: no spaces, the long vowel mark for the dashes OCR puts in its place.
fn norm_name(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if "-一—−～~".contains(c) { 'ー' } else { c })
        .collect()
}

/// What a reading of the field means to the pipeline, for comparing two readings.
fn meaning(field: Field, text: &str) -> Option<String> {
    let t = text.trim();
    let flat = || t.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    match field {
        Field::CamonLabel => classify_death_label(t).map(|d| d.to_string()),
        Field::DeathLine2 => canonical_label(field, t, 1.0),
        Field::ResultBanner | Field::SbTopLabel | Field::SbBottomLabel => result_from_text(t).map(|o| o.as_str().to_string()),
        Field::IntroRule | Field::LobbyRule | Field::Objective => rule_from_text(t),
        Field::SbRuleStage => rule_from_text(t).zip(refdata::fuzzy_key("stage", t, 0.45).map(|(k, _)| k.to_string())).map(|(r, st)| format!("{r}:{st}")),
        Field::Matchmaking => (t.contains("マッチ") || t.contains("経過")).then(|| t.chars().filter(|c| c.is_ascii_digit()).collect::<String>()),
        Field::IntroStage | Field::LobbyStage => refdata::fuzzy_key("stage", t, 0.45).map(|(k, _)| k.to_string()),
        Field::SbLobby | Field::PanelLobby => lobby_from_text(t),
        Field::Award => award_key(t).map(|k| k.to_string()),
        Field::DeathLine1 => crate::readers::death_cause::match_cause(t).map(|c| format!("{}:{}", c.kind, c.name)),
        Field::Count | Field::CountFilled => crate::detectors::parse_count(t).map(|v| v.to_string()),
        Field::Timer => crate::text::parse_timer(t).map(|v| v.to_string()).or_else(|| t.contains("延長").then(|| "overtime".to_string())),
        _ => {
            let f = flat();
            (!f.is_empty()).then_some(f)
        }
    }
}

/// Two readings of a field mean the same to the pipeline: the same weapon, stage, rule, count or
/// label; for the kill feed, both kills of similar names (names are only compared, never looked
/// up) or both not kills.
pub fn same_meaning(field: Field, got: &str, want: &str) -> bool {
    if field == Field::Feed {
        let kill = |s: &str| ["たおし", "おした"].iter().any(|k| s.contains(k));
        let name = |s: &str| -> String {
            let i = ["をたおし", "をおした", "たおし"].iter().filter_map(|m| s.find(m)).min().unwrap_or(s.len());
            s[..i].chars().filter(|c| !c.is_whitespace()).collect()
        };
        return match (kill(got), kill(want)) {
            (true, true) => refdata::similarity(&name(got), &name(want)) >= 0.6,
            (false, false) => true,
            _ => false,
        };
    }
    match (meaning(field, got), meaning(field, want)) {
        (Some(a), Some(b)) => a == b,
        (None, None) => true,
        _ => false,
    }
}

/// A label as the glyph sequence learning aligns: whole words become one private-use character
/// each (`U+E000` + their index in `words`).
pub fn tokenize(text: &str, words: &[String]) -> Vec<char> {
    let chars: Vec<char> = text.chars().collect();
    let wchars: Vec<Vec<char>> = words.iter().map(|w| w.chars().collect()).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let best = wchars
            .iter()
            .enumerate()
            .filter(|(_, w)| !w.is_empty() && chars[i..].starts_with(w))
            .max_by_key(|(_, w)| w.len());
        match best {
            Some((wi, w)) => {
                out.push(token(wi));
                i += w.len();
            }
            None => {
                out.push(chars[i]);
                i += 1;
            }
        }
    }
    out
}

/// The private-use character standing in for word `i`.
pub fn token(i: usize) -> char {
    char::from_u32(0xE000 + i as u32).unwrap_or('\u{E000}')
}

/// The word a private-use character stands for.
pub fn token_word(c: char, words: &[String]) -> Option<&str> {
    let i = (c as u32).checked_sub(0xE000)? as usize;
    if (0xE000..=0xF8FF).contains(&(c as u32)) {
        words.get(i).map(|s| s.as_str())
    } else {
        None
    }
}

/// Whether an OCR label of a field is a plausible reading to learn from (the recorder also keeps
/// what OCR made of frames where the field is not on screen).
pub fn label_ok(field: Field, text: &str, score: f32) -> bool {
    let t = text.trim();
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    match field {
        // m:ss, or 延長中！ in overtime (the detectors look for 延長 in the timer box)
        Field::Timer => {
            score >= 0.9 && ((t.len() == 4 && t.chars().all(|c| c.is_ascii_digit() || c == ':') && crate::text::parse_timer(t).is_some()) || t == "延長中！")
        }
        Field::Count | Field::CountFilled => score >= 0.9 && digits(t) && t.len() <= 3 && t.parse::<u32>().map_or(false, |v| v <= 100),
        Field::Penalty => score >= 0.9 && t.starts_with('+') && digits(&t[1..]) && t.len() <= 4,
        Field::XPower => score >= 0.9 && t.len() >= 6 && t.chars().all(|c| c.is_ascii_digit() || c == '.'),
        Field::DeathLine1 => score >= 0.85 && t.chars().count() >= 2,
        Field::DeathLine2 | Field::CamonLabel => score >= 0.85 && t.chars().count() >= 2,
        Field::Feed | Field::SbName => score >= 0.85 && t.chars().count() >= 2,
        Field::ClockDate | Field::ClockTime => false,
        _ => score >= 0.9 && t.chars().count() >= 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_snap_to_the_vocabulary() {
        assert_eq!(canonical_label(Field::CamonLabel, "カモン", 0.7).as_deref(), Some("カモン"));
        assert_eq!(canonical_label(Field::CamonLabel, "やられた", 0.7).as_deref(), Some("やられた"));
        assert_eq!(canonical_label(Field::Feed, "ベースボール をたおした！", 0.9).as_deref(), Some("ベースボールをたおした！"));
        assert_eq!(canonical_label(Field::Feed, "ナイス!", 0.9), None);
        assert_eq!(canonical_label(Field::Judge, "44カウント", 0.95).as_deref(), Some("44カウント"));
        assert_eq!(canonical_label(Field::Timer, "2:31", 0.95).as_deref(), Some("2:31"));
        assert_eq!(canonical_label(Field::Timer, "延長中！", 0.95).as_deref(), Some("延長中！"));
    }

    #[test]
    fn turf_war_objective_is_its_rule() {
        // "確保" alone would be ガチエリア's hint: the rule's name decides first
        assert_eq!(canonical_label(Field::Objective, "たくさんナワバリを確保しろ!", 0.9).as_deref(), Some("ナワバリバトル"));
        assert!(same_meaning(Field::Objective, "ナワバリバトル", "ナワバリバトル"));
        assert!(!same_meaning(Field::Objective, "ガチエリア", "ナワバリバトル"));
        assert!(field_words(Field::Objective).iter().any(|w| w == "ナワバリバトル"));
        assert!(field_words(Field::SbRuleStage).iter().any(|w| w == "ナワバリバトル"));
    }

    #[test]
    fn words_become_one_token() {
        let words = field_words(Field::Judge);
        let t = tokenize("44カウント", &words);
        assert_eq!(t.len(), 3);
        assert_eq!(token_word(t[2], &words), Some("カウント"));
        let f = field_words(Field::Feed);
        let t = tokenize("ゴーグルをたおした！", &f);
        assert_eq!(t.len(), 5);
    }
}

/// The award a reading of an award bar names: the closest name in the list, close enough that only
/// the grade (No.1 / No.2) and a letter or two may differ in the reading, and the grade must agree.
pub fn award_key(text: &str) -> Option<&'static str> {
    let flat: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if flat.chars().count() < 3 {
        return None;
    }
    let (key, _) = refdata::fuzzy_key("award", &flat, 0.75)?;
    let name: String = refdata::name_ja("award", key).chars().filter(|c| !c.is_whitespace()).collect();
    let grade = |s: &str| s.rfind("No.").map(|i| s[i + 3..].chars().next());
    (grade(&flat) == grade(&name) || grade(&flat).is_none() && grade(&name).is_none()).then_some(key)
}
