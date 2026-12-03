//! Advice and knowledge for the review after a battle: why each death happened (`crate::why`), what
//! to do about it, and facts about the game worth knowing around it (the splatter's weapon or
//! special, an ability on its gear), for beginners and intermediate players. Per death, per life
//! and for the whole battle, as the pages show them: a list of items, each a text with its kind
//! ("why": a reason, "advice": what to do, "knowledge": how the game works, "note": what a life
//! was) and the moment of the video it is about (`t`, the pages play from a little before it).
//!
//! Everything said is data (`refdata/advice.json`): each text by id in Japanese and English, the
//! situation each piece of advice is given in (`when`), its kind, its level and where each fact was
//! checked (`sources`). A catalog handed over for another language (`crate::lang::add_catalog`) can
//! carry the same ids; a text missing there is English.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::battle::Battle;
use crate::deaths::DeathRecord;
use crate::why::{DeathWhy, Reason};

static DATA: &str = include_str!("../../refdata/advice.json");

#[derive(Deserialize)]
struct Data {
    texts: HashMap<String, Text>,
    advice: Vec<Item>,
}

#[derive(Deserialize)]
struct Text {
    ja: String,
    en: String,
}

/// One piece of advice or knowledge: when it is given, its kind and level, and its texts.
#[derive(Deserialize)]
struct Item {
    id: String,
    /// "advice" (what to do) or "knowledge" (how the game works)
    kind: String,
    /// "beginner" or "intermediate"
    level: String,
    #[serde(default)]
    when: When,
    ja: String,
    en: String,
    #[serde(default)]
    sources: Vec<String>,
}

/// The situation a piece of advice is for. Every condition given must hold.
#[derive(Deserialize, Default)]
struct When {
    /// "death" (default) or "battle"
    #[serde(default)]
    scope: Option<String>,
    /// a reason the death had (`crate::why`), or for the battle: of at least `min` deaths
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    min: Option<usize>,
    /// what splatted the player: its kind (main / sub / special / other), its stat.ink key (the
    /// weapon's, or the sub's or special's) or the weapon's class (charger, ...)
    #[serde(default)]
    cause_kind: Option<String>,
    #[serde(default)]
    cause_key: Vec<String>,
    #[serde(default)]
    weapon_type: Vec<String>,
    /// a main ability on the splatter's gear (death screen)
    #[serde(default)]
    killer_ability: Option<String>,
    /// the splatter was still alive after the splat
    #[serde(default)]
    killer_alive: Option<bool>,
    /// the rule (area, yagura, hoko, asari, nawabari)
    #[serde(default)]
    rule: Option<String>,
    /// whether the player sent the 「やられた！」 signal at a death of this battle (`why::Facts::signal`)
    #[serde(default)]
    signal_sent: Option<bool>,
    /// "battle": given at most once in a battle, at the first death it fits (knowledge always is)
    #[serde(default)]
    once: Option<String>,
    /// the player's special had been ready at least this many seconds at the splat
    #[serde(default)]
    special_ready: Option<f64>,
    /// the player's own special (`own_special`) is one of these (stat.ink keys)
    #[serde(default)]
    own_special: Vec<String>,
    /// the player had been under fire (the damage overlay on) at least this many seconds at the
    /// splat
    #[serde(default)]
    under_fire: Option<f64>,
    /// not given to a death that already has one of these items (an id, or the start of ids
    /// followed by `*`): the items are tried in the data's order
    #[serde(default)]
    unless: Vec<String>,
}

impl When {
    /// The conditions on the player's own situation at the death (not on what splatted the player).
    fn about_situation(&self) -> bool {
        self.killer_alive.is_some() || self.signal_sent.is_some() || self.special_ready.is_some() || !self.own_special.is_empty() || self.under_fire.is_some()
    }
}

/// The player's own special in a battle: the special of the player's weapon (the one the map or
/// the scoreboard showed for the player: `crate::players`, else the scoreboard's own row), as
/// stat.ink keys it.
pub fn own_special(b: &Battle) -> Option<String> {
    let weapon = b.players.iter().find(|p| p.me).and_then(|p| p.weapon.clone()).or_else(|| b.me().and_then(|r| r.weapon.clone()))?;
    crate::refdata::get("weapon", &weapon)?.special.as_ref().map(|s| s.key.clone())
}

/// What a death's items are chosen by besides its reasons and what splatted the player.
struct Situation<'a> {
    /// the player sent the 「やられた！」 signal at a death of this battle
    signal_sent: bool,
    /// the player's own special
    own_special: Option<&'a str>,
}

/// Whether an item is given at most once in a battle (at the first death it fits): knowledge (how
/// the game works does not change from one death to the next) and the items marked so.
fn once_a_battle(i: &Item) -> bool {
    i.kind == "knowledge" || i.when.once.as_deref() == Some("battle")
}

/// Whether `id` is one of the ids or id starts (`know.special.*`) of `list`.
fn listed(list: &[String], id: &str) -> bool {
    list.iter().any(|x| match x.strip_suffix('*') {
        Some(start) => id.starts_with(start),
        None => x == id,
    })
}

/// Whether an item's conditions on the player's own situation hold for this death.
fn situation_matches(when: &When, w: &DeathWhy, s: &Situation) -> bool {
    if let Some(alive) = when.killer_alive {
        if w.facts.killer_alive != Some(alive) || w.facts.traded {
            return false;
        }
    }
    if let Some(sent) = when.signal_sent {
        if s.signal_sent != sent {
            return false;
        }
    }
    if let Some(secs) = when.special_ready {
        if (w.facts.special_full as f64) < secs {
            return false;
        }
    }
    if !when.own_special.is_empty() && !s.own_special.map_or(false, |o| when.own_special.iter().any(|x| x == o)) {
        return false;
    }
    if let Some(secs) = when.under_fire {
        if w.facts.hit.map_or(true, |h| (h as f64) < secs) {
            return false;
        }
    }
    true
}

fn data() -> &'static Data {
    static D: OnceLock<Data> = OnceLock::new();
    D.get_or_init(|| serde_json::from_str(DATA).expect("refdata/advice.json is valid"))
}

/// The template of a text id in the display language: a handed-over catalog's first, else the
/// data's Japanese or English (other languages: English).
pub fn template(id: &str) -> Option<String> {
    let lang = crate::lang::lang();
    if let Some(s) = crate::lang::template(id) {
        return Some(s);
    }
    let d = data();
    let pick = |ja: &str, en: &str| if lang == "ja" { ja.to_string() } else { en.to_string() };
    if let Some(t) = d.texts.get(id) {
        return Some(pick(&t.ja, &t.en));
    }
    d.advice.iter().find(|a| a.id == id).map(|a| pick(&a.ja, &a.en))
}

/// A number as the texts show it: whole numbers plain, else one decimal.
pub fn num(v: f64) -> String {
    if (v - v.round()).abs() < 0.05 {
        format!("{:.0}", v)
    } else {
        format!("{:.1}", v)
    }
}

/// The text of `id` with `{name}` filled from `facts` (the id itself when nothing has it).
pub fn text(id: &str, facts: &[(String, f64)]) -> String {
    let mut s = template(id).unwrap_or_else(|| id.to_string());
    for (k, v) in facts {
        s = s.replace(&format!("{{{k}}}"), &num(*v));
    }
    s
}

/// The text of `id` with `{name}` filled from words.
fn words(id: &str, args: &[(&str, &str)]) -> String {
    let mut s = template(id).unwrap_or_else(|| id.to_string());
    for (k, v) in args {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

/// One item as the pages show it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Advice {
    /// the text's id (a reason: `why.<id>`)
    pub id: String,
    /// "why", "advice", "knowledge" or "note"
    pub kind: String,
    /// advice and knowledge: "beginner" or "intermediate"
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub level: String,
    #[serde(default)]
    pub text: String,
    /// the moment of the video it is about (seconds): a death, the start of a life
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t: Option<f64>,
    /// the numbers its text shows
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub facts: Vec<(String, f64)>,
    /// a reason: its group (`crate::why::GROUPS`)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    /// where the facts in it were checked (web pages, game data, recordings)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

impl Advice {
    fn of(item: &Item, t: Option<f64>) -> Advice {
        let mut a = Advice { id: item.id.clone(), kind: item.kind.clone(), level: item.level.clone(), t, sources: item.sources.clone(), ..Default::default() };
        a.rerender();
        a
    }

    fn note(id: &str, facts: &[(&str, f64)], t: f64) -> Advice {
        let facts: Vec<(String, f64)> = facts.iter().map(|(k, v)| (k.to_string(), *v)).collect();
        let mut a = Advice { id: id.into(), kind: "note".into(), facts, t: Some(t), ..Default::default() };
        a.rerender();
        a
    }

    /// A reason as an item: "判断ミス・人数不利：1 対 3 が 6 秒続いていた".
    fn reason(r: &Reason, t: f64) -> Advice {
        let mut a = Advice { id: format!("why.{}", r.id), kind: "why".into(), facts: r.facts.clone(), group: r.group.clone(), t: Some(t), ..Default::default() };
        a.rerender();
        a
    }

    /// "Nothing on screen explains it".
    fn unknown(t: f64) -> Advice {
        let mut a = Advice { id: "why.unknown".into(), kind: "why".into(), t: Some(t), ..Default::default() };
        a.rerender();
        a
    }

    /// The text again in the display language (the battle's summary is made again from the
    /// battle: `BattleWhy::items`).
    pub fn rerender(&mut self) {
        if self.id == "coach.why" {
            return;
        }
        if self.kind != "why" {
            self.text = text(&self.id, &self.facts);
            return;
        }
        let id = self.id.trim_start_matches("why.");
        let label = text(&self.id, &[]);
        let zero = format!("why.{id}.text0");
        let body = if self.facts.iter().any(|(k, v)| k == "secs" && *v == 0.0) && template(&zero).is_some() { text(&zero, &self.facts) } else { text(&format!("why.{id}.text"), &self.facts) };
        let group = if self.group.is_empty() { String::new() } else { group_label(&self.group) };
        let form = if self.group.is_empty() { "why.item.plain" } else { "why.item" };
        self.text = words(form, &[("group", &group), ("label", &label), ("text", &body)]);
    }
}

/// The group's label (`why.group.<group>`).
pub fn group_label(group: &str) -> String {
    text(&format!("why.group.{group}"), &[])
}

/// Fill a reason's label and text in the display language (a reason whose seconds are 0 has its own
/// text when the data has one: `why.<id>.text0`).
pub fn render_reason(r: &mut Reason) {
    r.label = text(&format!("why.{}", r.id), &[]);
    let zero = format!("why.{}.text0", r.id);
    r.text = if r.fact("secs") == Some(0.0) && template(&zero).is_some() { text(&zero, &r.facts) } else { text(&format!("why.{}.text", r.id), &r.facts) };
}

/// Whether an item's conditions on what splatted the player hold for this death.
fn cause_matches(when: &When, b: &Battle, d: &DeathRecord) -> bool {
    let c = d.cause.as_ref();
    if let Some(k) = &when.cause_kind {
        if c.map(|c| &c.kind) != Some(k) {
            return false;
        }
    }
    if !when.cause_key.is_empty() && !c.and_then(|c| c.key.as_ref()).map_or(false, |k| when.cause_key.iter().any(|x| x == k)) {
        return false;
    }
    if !when.weapon_type.is_empty() && !c.and_then(|c| c.weapon_type.as_ref()).map_or(false, |k| when.weapon_type.iter().any(|x| x == k)) {
        return false;
    }
    if let Some(ab) = &when.killer_ability {
        let has = d.killer_gear.as_ref().map_or(false, |g| g.iter().any(|p| p[0].as_deref() == Some(ab.as_str())));
        if !has {
            return false;
        }
    }
    if let Some(r) = &when.rule {
        if b.rule.as_ref() != Some(r) {
            return false;
        }
    }
    true
}

/// The most advice one death gets.
pub const PER_DEATH: usize = 6;

/// The advice for one death: for each of its reasons the items made for it (beginner and
/// intermediate: the pages choose), then what is worth knowing about the player's situation and
/// about what splatted the player, at most `PER_DEATH` in all. `given`: the items given once a
/// battle so far (in the order of time). The items carry the death's numbers their texts may show:
/// `hit` (seconds under fire) and `ready` (seconds the special had been ready).
fn for_death(b: &Battle, d: &DeathRecord, w: &DeathWhy, s: &Situation, given: &mut HashSet<String>) -> Vec<Advice> {
    let items = &data().advice;
    let death_scope = |i: &&Item| i.when.scope.as_deref().unwrap_or("death") == "death";
    let mut facts: Vec<(String, f64)> = vec![("ready".to_string(), (w.facts.special_full as f64 * 10.0).round() / 10.0)];
    if let Some(h) = w.facts.hit {
        facts.push(("hit".to_string(), (h as f64 * 10.0).round() / 10.0));
    }
    let mut out: Vec<Advice> = Vec::new();
    let mut push = |out: &mut Vec<Advice>, i: &Item| {
        if out.len() >= PER_DEATH || out.iter().any(|a| a.id == i.id || listed(&i.when.unless, &a.id)) {
            return;
        }
        if once_a_battle(i) && !given.insert(i.id.clone()) {
            return;
        }
        let mut a = Advice::of(i, Some(d.t));
        a.facts = facts.clone();
        a.rerender();
        out.push(a);
    };
    for r in &w.reasons {
        for i in items.iter().filter(death_scope).filter(|i| i.when.reason.as_deref() == Some(r.id.as_str()) && cause_matches(&i.when, b, d) && situation_matches(&i.when, w, s)) {
            push(&mut out, i);
        }
    }
    // about the player's situation and about what splatted the player (no reason condition)
    for i in items.iter().filter(death_scope).filter(|i| i.when.reason.is_none()) {
        let about_cause = i.when.cause_kind.is_some() || !i.when.cause_key.is_empty() || !i.when.weapon_type.is_empty() || i.when.killer_ability.is_some();
        if (about_cause || i.when.about_situation()) && cause_matches(&i.when, b, d) && situation_matches(&i.when, w, s) {
            push(&mut out, i);
        }
    }
    out
}

/// A death's items as the pages show them: its reasons (or that nothing explains it), then its
/// advice and knowledge, all at the moment of the death.
pub fn death_items(d: &DeathRecord) -> Vec<Advice> {
    let Some(w) = d.why.as_ref() else { return Vec::new() };
    let mut out: Vec<Advice> = w.reasons.iter().map(|r| Advice::reason(r, d.t)).collect();
    if out.is_empty() {
        out.push(Advice::unknown(d.t));
    }
    out.extend(w.advice.iter().cloned());
    out
}

/// The battle as a whole: how many deaths each group and reason had, and the advice for the
/// reasons that came back (`min` deaths or more).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BattleWhy {
    /// (group, label, deaths), groups with at least one death, in `why::GROUPS` order
    pub groups: Vec<(String, String, usize)>,
    /// (reason id, label, deaths), most frequent first
    pub reasons: Vec<(String, String, usize)>,
    /// deaths nothing explained
    pub unknown: usize,
    pub deaths: usize,
    pub advice: Vec<Advice>,
}

/// Advice items for the battle, at most this many.
pub const PER_BATTLE: usize = 4;

pub fn battle(b: &Battle) -> Option<BattleWhy> {
    let analysed: Vec<&DeathRecord> = b.deaths.iter().filter(|d| d.why.is_some()).collect();
    if analysed.is_empty() {
        return None;
    }
    let whys: Vec<&DeathWhy> = analysed.iter().filter_map(|d| d.why.as_ref()).collect();
    let mut s = BattleWhy { deaths: whys.len(), unknown: whys.iter().filter(|w| w.unknown()).count(), ..Default::default() };
    for g in crate::why::GROUPS {
        let n = whys.iter().filter(|w| w.in_group(g)).count();
        if n > 0 {
            s.groups.push((g.to_string(), group_label(g), n));
        }
    }
    // (reason, deaths, the first death with it)
    let mut counts: Vec<(String, usize, f64)> = Vec::new();
    for d in &analysed {
        for r in &d.why.as_ref().unwrap().reasons {
            match counts.iter_mut().find(|c| c.0 == r.id) {
                Some(c) => {
                    c.1 += 1;
                    c.2 = c.2.min(d.t);
                }
                None => counts.push((r.id.clone(), 1, d.t)),
            }
        }
    }
    counts.sort_by(|a, c| c.1.cmp(&a.1).then(a.2.total_cmp(&c.2)));
    s.reasons = counts.iter().map(|(id, n, _)| (id.clone(), text(&format!("why.{id}"), &[]), *n)).collect();
    let items = &data().advice;
    for (id, n, t) in &counts {
        if let Some(i) = items.iter().find(|i| i.when.scope.as_deref() == Some("battle") && i.when.reason.as_deref() == Some(id.as_str()) && *n >= i.when.min.unwrap_or(2)) {
            if s.advice.len() < PER_BATTLE {
                let mut a = Advice::of(i, Some(*t));
                a.facts = vec![("n".to_string(), *n as f64)];
                a.rerender();
                s.advice.push(a);
            }
        }
    }
    Some(s)
}

impl BattleWhy {
    /// The labels and texts again in the display language.
    pub fn rerender(&mut self) {
        for g in self.groups.iter_mut() {
            g.1 = group_label(&g.0);
        }
        for r in self.reasons.iter_mut() {
            r.1 = text(&format!("why.{}", r.0), &[]);
        }
        for a in self.advice.iter_mut() {
            a.rerender();
        }
    }

    /// One line on why the player was splatted in this battle: the deaths per reason, the ones
    /// nothing explained.
    pub fn summary(&self) -> String {
        let n = [("n".to_string(), self.deaths as f64)];
        if self.reasons.is_empty() {
            return text("coach.why.none", &n);
        }
        let sep = crate::t!("ui.list.sep");
        let list: Vec<String> = self.reasons.iter().map(|(_, label, k)| format!("{label} {k}")).collect();
        let mut l = text("coach.why", &n).replace("{list}", &list.join(&sep));
        if self.unknown > 0 {
            l.push_str(&text("coach.why.unknown", &[("n".to_string(), self.unknown as f64)]));
        }
        l
    }

    /// The battle's items as the pages show them: the summary, then the advice.
    pub fn items(&self) -> Vec<Advice> {
        let mut out = Vec::new();
        if self.deaths > 0 {
            out.push(Advice { id: "coach.why".into(), kind: "why".into(), text: self.summary(), ..Default::default() });
        }
        out.extend(self.advice.iter().cloned());
        out
    }
}

/// A life's special held this long without firing it is worth a note.
pub const LIFE_HELD_SECS: f64 = 10.0;

/// Notes on one life (start or respawn to death or the end): the special kept long, most of it
/// outnumbered, a long life with kills.
pub fn life_notes(b: &Battle, start: f64, end: f64, kills: usize, behind: f32) -> Vec<Advice> {
    let mut out = Vec::new();
    // the longest stretch with the special ready, fired or not
    let mut best = 0.0f64;
    let mut since: Option<f64> = None;
    for r in b.readings.iter().filter(|r| r.timer.is_some() && r.t >= start && r.t <= end) {
        if r.special_ready || r.special_pct == Some(100) {
            let s = *since.get_or_insert(r.t);
            best = best.max(r.t - s);
        } else {
            since = None;
        }
    }
    if best >= LIFE_HELD_SECS {
        out.push(Advice::note("life.special_held", &[("secs", best.round())], start));
    }
    let secs = end - start;
    if secs >= 15.0 && behind >= 0.5 {
        out.push(Advice::note("life.outnumbered", &[("pct", (behind as f64 * 100.0).round())], start));
    }
    if secs >= 45.0 && kills >= 2 {
        out.push(Advice::note("life.good", &[("secs", secs.round()), ("kills", kills as f64)], start));
    }
    out
}

/// Pick the advice for every analysed death of the battle and fill the texts. They are part of
/// the battle's record and written in Japanese whatever the page's language (a battle file does
/// not depend on the page that made it); what the player sees is made again in the page's
/// language (`rerender`, `crate::deaths::shown`).
pub fn attach(b: &mut Battle) {
    crate::lang::in_japanese(|| {
        let own = own_special(b);
        let s = Situation { signal_sent: b.deaths.iter().any(|d| d.why.as_ref().map_or(false, |w| w.facts.signal.is_some())), own_special: own.as_deref() };
        // (in the order of time: an item given once a battle goes to the first death it fits)
        let mut order: Vec<usize> = (0..b.deaths.len()).collect();
        order.sort_by(|&x, &y| b.deaths[x].t.total_cmp(&b.deaths[y].t));
        let mut given = HashSet::new();
        let mut advice: Vec<Option<Vec<Advice>>> = vec![None; b.deaths.len()];
        for i in order {
            let d = &b.deaths[i];
            advice[i] = d.why.as_ref().map(|w| for_death(b, d, w, &s, &mut given));
        }
        for (d, a) in b.deaths.iter_mut().zip(advice) {
            if let (Some(w), Some(a)) = (d.why.as_mut(), a) {
                w.advice = a;
            }
        }
        rerender(&mut b.deaths);
    })
}

/// The deaths' texts again in the display language.
pub fn rerender(deaths: &mut [DeathRecord]) {
    for d in deaths.iter_mut() {
        if let Some(w) = d.why.as_mut() {
            for r in w.reasons.iter_mut() {
                render_reason(r);
            }
            for a in w.advice.iter_mut() {
                a.rerender();
            }
        }
        d.advice = death_items(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_in_both_languages_with_the_same_placeholders() {
        let d = data();
        let holes = |s: &str| {
            let mut v: Vec<String> = s.split('{').skip(1).filter_map(|p| p.split('}').next().map(str::to_string)).collect();
            v.sort();
            v
        };
        for (k, t) in &d.texts {
            assert!(!t.ja.is_empty() && !t.en.is_empty(), "{k}");
            assert_eq!(holes(&t.ja), holes(&t.en), "{k}: placeholders differ");
        }
        let mut ids = std::collections::HashSet::new();
        for i in &d.advice {
            assert!(ids.insert(i.id.clone()), "{} twice", i.id);
            assert!(!i.ja.is_empty() && !i.en.is_empty(), "{}", i.id);
            assert_eq!(holes(&i.ja), holes(&i.en), "{}: placeholders differ", i.id);
            assert!(matches!(i.kind.as_str(), "advice" | "knowledge"), "{}: kind", i.id);
            assert!(matches!(i.level.as_str(), "beginner" | "intermediate"), "{}: level", i.id);
            assert!(!i.sources.is_empty(), "{}: no source", i.id);
            if let Some(r) = &i.when.reason {
                assert!(d.texts.contains_key(&format!("why.{r}")), "{}: unknown reason {r}", i.id);
            }
        }
        // every reason the analysis gives has a label and a text, every group a label
        for g in crate::why::GROUPS {
            assert!(d.texts.contains_key(&format!("why.group.{g}")), "group {g}");
        }
        for id in crate::why::REASON_IDS {
            assert!(d.texts.contains_key(&format!("why.{id}")), "label of {id}");
            assert!(d.texts.contains_key(&format!("why.{id}.text")), "text of {id}");
        }
    }

    #[test]
    fn a_death_shows_its_reasons_then_its_advice_in_the_page_language() {
        let w = DeathWhy {
            reasons: vec![Reason { id: "outnumbered".into(), group: "judgement".into(), facts: vec![("ours".into(), 1.0), ("theirs".into(), 3.0), ("secs".into(), 6.2)], ..Default::default() }],
            ..Default::default()
        };
        let mut b = Battle::default();
        b.deaths.push(DeathRecord { t: 120.0, why: Some(w), ..Default::default() });
        crate::lang::set_lang("ja");
        attach(&mut b);
        let a = &b.deaths[0].advice;
        assert_eq!(a[0].kind, "why");
        assert_eq!(a[0].text, "判断ミス・人数不利：1 対 3 が 6.2 秒続いていた");
        assert_eq!(a[0].t, Some(120.0));
        assert!(a.iter().any(|x| x.id == "know.outnumbered.retreat" && x.kind == "advice" && x.level == "beginner"), "{a:?}");
        crate::lang::set_lang("en");
        rerender(&mut b.deaths);
        assert_eq!(b.deaths[0].advice[0].text, "Decisions · Outnumbered: 1 against 3 for 6.2 s");
        crate::lang::set_lang("ja");
        // a death nothing explains says so
        b.deaths[0].why.as_mut().unwrap().reasons.clear();
        attach(&mut b);
        assert_eq!(b.deaths[0].advice[0].id, "why.unknown");
        let s = battle(&b).unwrap();
        assert_eq!((s.deaths, s.unknown), (1, 1));
        assert!(s.items()[0].text.contains("デス 1"), "{:?}", s.items());
    }

    /// A battle whose player used `weapon`, with deaths at the given times, each with its special
    /// ready for `ready` seconds and under fire for `hit` seconds at the splat.
    fn special_battle(weapon: &str, deaths: &[(f64, f32, Option<f32>)]) -> Battle {
        let mut b = Battle::default();
        b.players.push(crate::players::BattlePlayer { slot: 1, me: true, weapon: Some(weapon.into()), ..Default::default() });
        for &(t, ready, hit) in deaths {
            let w = DeathWhy { facts: crate::why::Facts { special_full: ready, hit, ..Default::default() }, ..Default::default() };
            b.deaths.push(DeathRecord { t, why: Some(w), ..Default::default() });
        }
        b
    }

    fn ids(b: &Battle, i: usize) -> Vec<String> {
        b.deaths[i].why.as_ref().unwrap().advice.iter().map(|a| a.id.clone()).collect()
    }

    // dying with the special ready is no fault: the advice goes by the player's own special. One
    // that protects its user in time, with time under fire to press it: it could have saved the
    // player. Any other: keeping it was fine (half of the gauge goes to the next life).
    #[test]
    fn a_ready_special_is_advised_by_what_the_players_special_could_have_done() {
        crate::lang::set_lang("ja");
        // Booyah Bomb (armour from 0.5 s after the press), under fire for 1.5 s: it could have saved
        let mut b = special_battle("prime_collabo", &[(100.0, 6.0, Some(1.5))]);
        assert_eq!(own_special(&b).as_deref(), Some("nicedama"));
        attach(&mut b);
        let a = ids(&b, 0);
        assert!(a.contains(&"know.special.pinch.nicedama".to_string()) && !a.contains(&"know.special.keep_half".to_string()), "{a:?}");
        let pinch = b.deaths[0].why.as_ref().unwrap().advice.iter().find(|x| x.id == "know.special.pinch.nicedama").unwrap();
        assert!(pinch.text.contains("1.5 秒撃たれ続けていた"), "{}", pinch.text);
        // the same special, splatted at the first hit: no time to press it, keeping it was fine
        let mut b = special_battle("prime_collabo", &[(100.0, 6.0, Some(0.3))]);
        attach(&mut b);
        let a = ids(&b, 0);
        assert!(!a.iter().any(|x| x.starts_with("know.special.pinch")) && a.contains(&"know.special.keep_half".to_string()), "{a:?}");
        // a special that protects no one (Triple Inkstrike): keeping it was fine, whatever the fire
        let mut b = special_battle("sharp_neo", &[(100.0, 6.0, Some(4.0))]);
        attach(&mut b);
        let a = ids(&b, 0);
        assert!(!a.iter().any(|x| x.starts_with("know.special.pinch")) && a.contains(&"know.special.keep_half".to_string()), "{a:?}");
        assert!(!a.contains(&"know.special.lock".to_string()));
        // a special that locks the gauge (Wave Breaker): used at the last moment it leaves nothing
        let mut b = special_battle("momiji", &[(100.0, 6.0, Some(4.0))]);
        attach(&mut b);
        assert!(ids(&b, 0).contains(&"know.special.lock".to_string()), "{:?}", ids(&b, 0));
        // not ready long: nothing about the special
        let mut b = special_battle("prime_collabo", &[(100.0, 0.5, Some(4.0))]);
        attach(&mut b);
        assert!(!ids(&b, 0).iter().any(|x| x.starts_with("know.special")), "{:?}", ids(&b, 0));
        // the player's weapon unknown: no special advice that needs it, the rest as for any special
        let mut b = special_battle("prime_collabo", &[(100.0, 6.0, Some(1.5))]);
        b.players.clear();
        attach(&mut b);
        let a = ids(&b, 0);
        assert!(!a.iter().any(|x| x.starts_with("know.special.pinch")) && a.contains(&"know.special.keep_half".to_string()), "{a:?}");
    }

    // an item given once a battle goes to the first death it fits (in time), not to the later ones
    #[test]
    fn an_item_once_a_battle_goes_to_its_first_death() {
        crate::lang::set_lang("ja");
        let mut b = special_battle("sharp_neo", &[(200.0, 15.0, None), (100.0, 12.0, None), (300.0, 1.0, None)]);
        attach(&mut b);
        let with = |id: &str| (0..3).filter(|&i| ids(&b, i).iter().any(|x| x == id)).map(|i| b.deaths[i].t).collect::<Vec<_>>();
        assert_eq!(with("know.special.use"), [100.0]);
        assert_eq!(with("know.special.plan"), [100.0]);
        // knowledge: once a battle too, unmarked
        assert_eq!(with("know.special.keep_half"), [100.0]);
        // `unless` and the ids it names
        assert!(listed(&["know.special.pinch.*".to_string()], "know.special.pinch.teioika"));
        assert!(!listed(&["know.special.pinch.*".to_string()], "know.special.keep_half"));
        assert!(listed(&["know.special.lock".to_string()], "know.special.lock"));
    }

    // the 「やられた！」 tip: for a splatter still alive, never in a battle in which the player sent the
    // signal, and once a battle
    #[test]
    fn the_signal_tip_is_for_a_player_who_does_not_send_it_once_a_battle() {
        crate::lang::set_lang("ja");
        let death = |t: f64, signal: Option<f32>| {
            let w = DeathWhy { facts: crate::why::Facts { killer_alive: Some(true), signal, ..Default::default() }, ..Default::default() };
            DeathRecord { t, why: Some(w), ..Default::default() }
        };
        let tip = |b: &Battle| b.deaths.iter().filter(|d| d.why.as_ref().unwrap().advice.iter().any(|a| a.id == "know.signal.ouch")).map(|d| d.t).collect::<Vec<_>>();
        // two deaths without the signal: the first gets the tip, the second does not
        let mut b = Battle { deaths: vec![death(150.0, None), death(100.0, None)], ..Default::default() };
        attach(&mut b);
        assert_eq!(tip(&b), [100.0]);
        // the player sent it at one death: no tip in the battle
        let mut b = Battle { deaths: vec![death(150.0, Some(2.1)), death(100.0, None)], ..Default::default() };
        attach(&mut b);
        assert!(tip(&b).is_empty());
        // a splatter splatted in turn (traded): no tip there
        let mut b = Battle { deaths: vec![death(100.0, None)], ..Default::default() };
        b.deaths[0].why.as_mut().unwrap().facts.traded = true;
        attach(&mut b);
        assert!(tip(&b).is_empty());
    }

    // the record's texts are Japanese whatever language the page was in when the battle was
    // analysed, and the player gets them in the language of the page that shows them
    #[test]
    fn the_record_is_written_in_japanese_and_shown_in_the_page_language() {
        let analysed = |lang: &str| {
            let w = DeathWhy {
                reasons: vec![Reason { id: "outnumbered".into(), group: "judgement".into(), facts: vec![("ours".into(), 1.0), ("theirs".into(), 3.0), ("secs".into(), 6.2)], ..Default::default() }],
                ..Default::default()
            };
            let mut b = Battle::default();
            b.deaths.push(DeathRecord { t: 120.0, why: Some(w), ..Default::default() });
            crate::lang::set_lang(lang);
            attach(&mut b);
            assert_eq!(crate::lang::lang(), lang, "the page's language is as it was");
            b
        };
        let json = |d: &[DeathRecord]| serde_json::to_value(d).unwrap();
        let (ja, en) = (analysed("ja"), analysed("en"));
        assert_eq!(json(&en.deaths), json(&ja.deaths));
        assert_eq!(en.deaths[0].advice[0].text, "判断ミス・人数不利：1 対 3 が 6.2 秒続いていた");
        assert!(!en.deaths[0].why.as_ref().unwrap().reasons[0].label.is_ascii());
        // shown on an English page, then on a Japanese one
        crate::lang::set_lang("en");
        let shown = crate::deaths::shown(&en.deaths);
        assert_eq!(shown[0].advice[0].text, "Decisions · Outnumbered: 1 against 3 for 6.2 s");
        crate::lang::set_lang("ja");
        assert_eq!(json(&crate::deaths::shown(&en.deaths)), json(&ja.deaths));
        // (texts kept in English, as an English page wrote them before, read in Japanese too)
        assert_eq!(json(&crate::deaths::shown(&shown)), json(&ja.deaths));
    }
}
