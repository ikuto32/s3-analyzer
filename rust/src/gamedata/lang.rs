//! The language of the texts shown to the player: the dashboard and stream panels and the death
//! advice. Every text has an id (`ui.record`, `zone.enemy`, ...) and one
//! template per language in the message catalogs `web/app/locales/<lang>.json` (the page reads the
//! same files for its own texts); placeholders are `{name}`. Japanese and English are built in, a
//! page can hand over more (`add_catalog`), and a missing id falls back to English, then Japanese.
//! Names of modes, lobbies, stages, weapons, subs and specials come from the reference lists
//! (official Japanese/English names; other languages from `name.<kind>.<key>` in their catalog).
//! Reports, battle files and stat.ink payloads are not affected: the language is Japanese unless a
//! page asks for another (`set_lang`), and what a page's analysis writes into a battle's record is
//! written in Japanese all the same (`in_japanese`): a page makes those texts again in its own
//! language when it shows them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

static JA: &str = include_str!("../../web/app/locales/ja.json");
static EN: &str = include_str!("../../web/app/locales/en.json");

type Catalog = HashMap<String, String>;

fn parse(src: &str) -> Catalog {
    let v: serde_json::Value = serde_json::from_str(src).unwrap_or_default();
    v.as_object()
        .map(|m| m.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect())
        .unwrap_or_default()
}

fn builtin(lang: &str) -> Option<&'static Catalog> {
    static CATS: OnceLock<(Catalog, Catalog)> = OnceLock::new();
    let (ja, en) = CATS.get_or_init(|| (parse(JA), parse(EN)));
    match lang {
        "ja" => Some(ja),
        "en" => Some(en),
        _ => None,
    }
}

// per thread: the browser analysis runs on one worker thread; tests switch it without touching
// the other tests running at the same time
thread_local! {
    static LANG: RefCell<String> = RefCell::new("ja".to_string());
    static EXTRA: RefCell<HashMap<String, Catalog>> = RefCell::new(HashMap::new());
}

/// The display language ("ja", "en", or a language handed over with `add_catalog`).
pub fn set_lang(lang: &str) {
    LANG.with(|l| *l.borrow_mut() = lang.to_string());
}

pub fn lang() -> String {
    LANG.with(|l| l.borrow().clone())
}

/// A catalog for another language (or replacing a built-in one's texts), as JSON `{id: template}`.
pub fn add_catalog(lang: &str, json: &str) {
    let c = parse(json);
    EXTRA.with(|e| e.borrow_mut().insert(lang.to_string(), c));
}

/// `f` with the texts in Japanese, whatever the display language (which is put back after it).
/// What is written into a battle's record is in the language of the files; the pages make it
/// again in theirs.
pub fn in_japanese<R>(f: impl FnOnce() -> R) -> R {
    struct Back(String);
    impl Drop for Back {
        fn drop(&mut self) {
            set_lang(&self.0);
        }
    }
    let _back = Back(lang());
    set_lang("ja");
    f()
}

pub fn english() -> bool {
    LANG.with(|l| l.borrow().as_str() == "en")
}

/// The template of `id` in the display language (falling back to English, then Japanese).
pub fn template(id: &str) -> Option<String> {
    let lang = lang();
    let extra = EXTRA.with(|e| e.borrow().get(&lang).and_then(|c| c.get(id).cloned()));
    extra
        .or_else(|| builtin(&lang).and_then(|c| c.get(id).cloned()))
        .or_else(|| if lang == "ja" { None } else { builtin("en").and_then(|c| c.get(id).cloned()) })
        .or_else(|| builtin("ja").and_then(|c| c.get(id).cloned()))
}

/// The text of `id` with its `{name}` placeholders filled in (the id itself when no catalog has it).
pub fn t(id: &str, args: &[(&str, String)]) -> String {
    let mut s = template(id).unwrap_or_else(|| id.to_string());
    for (k, v) in args {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

/// `t!("ui.record", w = 4, l = 2)`: the text of an id in the display language.
#[macro_export]
macro_rules! t {
    ($id:expr $(,)?) => {
        $crate::lang::t($id, &[])
    };
    ($id:expr, $($k:ident = $v:expr),+ $(,)?) => {
        $crate::lang::t($id, &[$((stringify!($k), ($v).to_string())),+])
    };
}

/// The id of a Japanese word the summaries count by (zone, cause kind, a cause that is not a
/// weapon, a weapon class).
fn word_id(ja: &str) -> Option<String> {
    let fixed = match ja.trim() {
        "自陣" => "zone.own",
        "中央" => "zone.mid",
        "敵陣" => "zone.enemy",
        "メイン" => "kind.main",
        "サブ" => "kind.sub",
        "スペシャル" => "kind.special",
        "その他" => "kind.other",
        "不明" => "kind.unknown",
        "場外に落下" => "cause.fell",
        "水没" => "cause.drowned",
        "ガチホコショット" => "cause.rainmaker_shot",
        "ガチホコの爆発" => "cause.rainmaker_burst",
        "ガチホコのバリア" => "cause.rainmaker_barrier",
        _ => "",
    };
    if !fixed.is_empty() {
        return Some(fixed.to_string());
    }
    crate::refdata::WEAPON_TYPE_JA.iter().find(|(_, v)| *v == ja.trim()).map(|(k, _)| format!("type.{k}"))
}

/// A word or name kept in Japanese by the summaries (zone, weapon class, cause kind, a cause that
/// is not a weapon, a weapon / sub / special / stage name), in the display language.
pub fn word(ja: &str) -> String {
    if lang() == "ja" {
        return ja.to_string();
    }
    if let Some(id) = word_id(ja) {
        return t(&id, &[]);
    }
    crate::refdata::name_of_ja(ja).unwrap_or_else(|| ja.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_follow_the_language() {
        set_lang("ja");
        assert_eq!(word("敵陣"), "敵陣");
        assert_eq!(crate::t!("ui.record", w = 3, l = 2), "3勝 2敗");
        assert_eq!(crate::refdata::name("stage", "yunohana"), "ユノハナ大渓谷");
        set_lang("en");
        assert_eq!(word("敵陣"), "enemy side");
        assert_eq!(word("チャージャー"), "Charger");
        assert_eq!(word("場外に落下"), "fell off the stage");
        assert_eq!(crate::t!("zone.mid"), "middle");
        assert_eq!(crate::refdata::name("stage", "yunohana"), "Scorch Gorge");
        // another language: its own texts and names, English where it has none
        add_catalog("fr", r#"{"zone.mid": "centre", "name.stage.yunohana": "Canyon Calcinat"}"#);
        set_lang("fr");
        assert_eq!(crate::t!("zone.mid"), "centre");
        assert_eq!(crate::t!("zone.own"), "own side");
        assert_eq!(crate::refdata::name("stage", "yunohana"), "Canyon Calcinat");
        assert_eq!(crate::refdata::name("stage", "gonzui"), "Eeltail Alley");
        set_lang("ja");
        // every id in both built-in catalogs, the same placeholders in each
        let (ja, en) = (builtin("ja").unwrap(), builtin("en").unwrap());
        let holes = |s: &str| {
            let mut v: Vec<String> = s.split('{').skip(1).filter_map(|p| p.split('}').next().map(str::to_string)).collect();
            v.sort();
            v
        };
        for (k, v) in ja {
            let e = en.get(k).unwrap_or_else(|| panic!("{k} has no English"));
            assert_eq!(holes(v), holes(e), "{k}: placeholders differ");
        }
        assert_eq!(ja.len(), en.len());
    }
}
