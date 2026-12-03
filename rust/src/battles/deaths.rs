//! Deaths: where (the last position fix before the death, on the stage drawing), what killed the
//! player (the "〇〇で やられた!" banner of the death screen, shown about 2.5 s after the death until the
//! map is opened or the player respawns), and the situation (players alive, counts, special gauge,
//! remaining time). Aggregated over battles for the report and the dashboard.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::battle::Battle;
pub use crate::readers::death_cause::{match_cause, DeathCause};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct DeathRecord {
    pub t: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t_respawn: Option<f64>,
    /// remaining battle time in seconds
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timer: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<DeathCause>,
    /// OCR of the banner's first line (kept for causes that matched nothing)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause_text: Option<String>,
    /// last position fix before the death (drawing pixels) and its age in seconds
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pos_age: Option<f32>,
    /// 0 = own spawn, 1 = enemy spawn (projection on the spawn-to-spawn line)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<f32>,
    /// players alive just before (own team with the player, enemy team)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alive_ours: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alive_theirs: Option<u8>,
    /// counts just before (remaining; lower is ahead)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count_ours: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count_theirs: Option<i32>,
    /// special gauge just before the death and after the respawn (percent)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub special_before: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub special_after: Option<u8>,
    #[serde(default)]
    pub special_full: bool,
    /// seconds alive before this death (since the previous respawn or the start)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub life: Option<f64>,
    /// the splatter's gear from the death screen (per piece the main and the three sub abilities)
    /// and which opponent it was (0-3, the map panel's order) when that is clear
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub killer_gear: Option<[[Option<String>; 4]; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub killer: Option<u8>,
    /// why the player was splatted, beyond the weapon: the reasons the battle showed, the facts
    /// they rest on and the advice for it (`crate::why`, after the battle only)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<crate::why::DeathWhy>,
    /// what the pages show under the death: its reasons, its advice and knowledge, in the display
    /// language (`crate::advice::death_items`; none while the battle is on)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub advice: Vec<crate::advice::Advice>,
}

impl DeathRecord {
    pub fn zone(&self) -> Option<&'static str> {
        self.progress.map(zone_of)
    }
}

/// Own side / centre / enemy side by the spawn-axis projection.
pub fn zone_of(p: f32) -> &'static str {
    if p < 0.38 {
        "自陣"
    } else if p <= 0.62 {
        "中央"
    } else {
        "敵陣"
    }
}

/// What each banner text names (`match_cause`), kept: a banner is read ten times a second for as
/// long as it shows, mostly as the same text, and a text that is not a name to the letter is
/// compared with every weapon, sub and special. Looked up by text only: no order reaches a result.
#[derive(Clone, Debug, Default)]
pub struct CauseMemo(HashMap<String, Option<DeathCause>>);

impl CauseMemo {
    /// `match_cause(text)`, matched once per text.
    pub fn cause(&mut self, text: &str) -> Option<&DeathCause> {
        if !self.0.contains_key(text) {
            self.0.insert(text.to_string(), match_cause(text));
        }
        self.0.get(text).and_then(|c| c.as_ref())
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// The banner readings of one death, counted as they come: at any moment `result` is what `vote`
/// gives for the texts added so far.
#[derive(Clone, Debug, Default)]
pub struct CauseVotes {
    /// per cause: its readings (in key order: of causes read equally often with names equally
    /// long, the same one wins in every run)
    counts: std::collections::BTreeMap<String, (usize, DeathCause)>,
    /// the longest text so far (of two equally long the later one) and its length in characters
    raw: Option<(usize, String)>,
}

impl CauseVotes {
    pub fn add(&mut self, memo: &mut CauseMemo, text: &str) {
        if let Some(c) = memo.cause(text) {
            let k = format!("{}:{}", c.kind, c.name);
            self.counts.entry(k).or_insert_with(|| (0, c.clone())).0 += 1;
        }
        let n = text.chars().count();
        match &self.raw {
            Some((m, _)) if n < *m => {}
            Some((m, old)) if n == *m && old == text => {}
            _ => self.raw = Some((n, text.to_string())),
        }
    }

    /// The most frequent cause (and a raw text to keep).
    pub fn result(&self) -> (Option<DeathCause>, Option<String>) {
        let best = self.counts.values().max_by_key(|(n, c)| (*n, c.name.chars().count())).map(|(_, c)| c.clone());
        (best, self.raw.as_ref().map(|(_, t)| t.clone()))
    }
}

/// Most frequent matched cause among the banner readings of one death (and a raw text to keep).
pub fn vote(texts: &[String]) -> (Option<DeathCause>, Option<String>) {
    vote_with(&mut CauseMemo::default(), texts.iter().map(|t| t.as_str()))
}

/// `vote` with the causes of texts matched before taken from `memo`.
pub fn vote_with<'a>(memo: &mut CauseMemo, texts: impl IntoIterator<Item = &'a str>) -> (Option<DeathCause>, Option<String>) {
    let mut v = CauseVotes::default();
    for t in texts {
        v.add(memo, t);
    }
    v.result()
}

// ---------------------------------------------------------------------- per battle

/// Death records from the death segments, the HUD readings and the banner texts seen while dead.
pub fn build(b: &mut Battle, banners: &[(f64, String)]) {
    let mut out = Vec::new();
    let mut memo = CauseMemo::default();
    let mut prev_alive_from = b.t_start;
    for &(s, e) in &b.death_segments {
        let mut d = DeathRecord { t: s, t_respawn: Some(e), ..Default::default() };
        // the situation a moment before: the last reading in the 3 s before the death
        let before = b.readings.iter().filter(|r| r.timer.is_some() && r.t <= s - 0.2 && r.t >= s - 3.0).last();
        if let Some(r) = before {
            d.timer = r.timer;
            d.alive_ours = Some(r.alive_count_l() as u8);
            d.alive_theirs = Some(r.alive_count_r() as u8);
            d.count_ours = r.count_l;
            d.count_theirs = r.count_r;
            d.special_before = r.special_pct;
            d.special_full = r.special_ready;
        } else if let Some(r) = b.readings.iter().filter(|r| r.timer.is_some() && r.t <= s).last() {
            d.timer = r.timer;
        }
        // the gauge after the respawn (once the respawn animation is over)
        if let Some(r) = b.readings.iter().find(|r| r.t >= e + 1.0 && r.t <= e + 5.0 && r.special_pct.is_some()) {
            d.special_after = r.special_pct;
        }
        let (cause, raw) = vote_with(&mut memo, banners.iter().filter(|(t, _)| *t >= s && *t <= e + 0.5).map(|(_, x)| x.as_str()));
        if cause.is_none() {
            d.cause_text = raw;
        }
        d.cause = cause;
        d.life = prev_alive_from.map(|p| (s - p).max(0.0));
        prev_alive_from = Some(e);
        out.push(d);
    }
    // keep positions attached by an earlier pass (live: fixes arrive while the battle runs)
    b.deaths = out;
    attach_positions(b);
}

/// A death's place is the last position fix at most this many seconds before it (the player moves
/// a line or two a second, so an older fix says little about where the fight was).
pub const PLACE_WINDOW: f64 = 4.0;

/// Put the last position fix before each death (at most 4 s old) and its progress along the
/// spawn line on the death records.
pub fn attach_positions(b: &mut Battle) {
    let spawns = b.stage.as_deref().and_then(|s| crate::stagemap::StageMaps::load().get(s).map(|m| m.spawns_for(b.rule.as_deref()).to_vec()));
    for d in b.deaths.iter_mut() {
        // the positions may have been computed again (a newer stage model): no stale place survives
        d.x = None;
        d.y = None;
        d.pos_age = None;
        d.progress = None;
        let fix = b.positions.iter().filter(|p| p.t <= d.t + 0.3 && p.t >= d.t - PLACE_WINDOW).last();
        if let Some(p) = fix {
            d.x = Some(p.x);
            d.y = Some(p.y);
            d.pos_age = Some((d.t - p.t).max(0.0) as f32);
            if let (Some(sp), Some(own)) = (&spawns, b.own_spawn) {
                if sp.len() == 2 {
                    let a = sp[own as usize % 2];
                    let e = sp[(own as usize + 1) % 2];
                    let (vx, vy) = (e[0] - a[0], e[1] - a[1]);
                    let len2 = vx * vx + vy * vy;
                    if len2 > 1.0 {
                        let pr = ((p.x as f64 - a[0]) * vx + (p.y as f64 - a[1]) * vy) / len2;
                        d.progress = Some(pr.clamp(-0.2, 1.2) as f32);
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------- over battles

#[derive(Clone, Debug, Default, Serialize)]
pub struct DeathSummary {
    pub battles: usize,
    pub deaths: usize,
    /// deaths whose cause was read
    pub with_cause: usize,
    /// deaths with a position
    pub with_pos: usize,
    /// (label, count), most frequent first
    pub by_cause: Vec<(String, usize)>,
    pub by_kind: Vec<(String, usize)>,
    pub by_type: Vec<(String, usize)>,
    pub by_zone: Vec<(String, usize)>,
    /// own team had fewer players alive
    pub outnumbered: usize,
    /// died with the special ready
    pub special_full: usize,
    /// died within 20 s of respawning
    pub quick: usize,
    /// in the first 60 s of the battle
    pub early: usize,
    /// while the own team was ahead / behind on the count
    pub while_ahead: usize,
    pub while_behind: usize,
    /// mean special gauge lost per death (percentage points), when both readings exist
    pub special_loss: Option<f64>,
}

/// Death records as shown to the player: the causes in the display language, and the texts of
/// the analysis made again in it (a record holds them in Japanese, whatever page analysed it).
pub fn shown(v: &[DeathRecord]) -> Vec<DeathRecord> {
    let ja = crate::lang::lang() == "ja";
    let mut out: Vec<DeathRecord> = v
        .iter()
        .map(|d| {
            let mut d = d.clone();
            if !ja {
                d.cause = d.cause.as_ref().map(|c| c.shown());
            }
            d
        })
        .collect();
    crate::advice::rerender(&mut out);
    out
}

impl DeathSummary {
    /// The summary as shown to the player (its labels in the display language).
    pub fn shown(&self) -> DeathSummary {
        let mut s = self.clone();
        if crate::lang::lang() != "ja" {
            for v in [&mut s.by_cause, &mut s.by_kind, &mut s.by_type, &mut s.by_zone] {
                for (k, _) in v.iter_mut() {
                    *k = crate::lang::word(k);
                }
            }
        }
        s
    }
}

fn ranked(m: HashMap<String, usize>) -> Vec<(String, usize)> {
    let mut v: Vec<(String, usize)> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v
}

pub fn summarize<'a>(battles: impl IntoIterator<Item = &'a Battle>) -> DeathSummary {
    let mut s = DeathSummary::default();
    let (mut causes, mut kinds, mut types, mut zones) = (HashMap::new(), HashMap::new(), HashMap::new(), HashMap::new());
    let mut losses = Vec::new();
    for b in battles {
        if b.deaths.is_empty() && b.my_deaths == 0 {
            continue;
        }
        s.battles += 1;
        for d in &b.deaths {
            s.deaths += 1;
            match &d.cause {
                Some(c) => {
                    s.with_cause += 1;
                    *causes.entry(c.name.clone()).or_insert(0) += 1;
                    *kinds.entry(c.kind_ja().to_string()).or_insert(0) += 1;
                    if let Some(t) = &c.weapon_type {
                        *types.entry(crate::refdata::weapon_type_ja(t)).or_insert(0) += 1;
                    }
                }
                None => *kinds.entry("不明".to_string()).or_insert(0) += 1,
            }
            if let Some(z) = d.zone() {
                s.with_pos += 1;
                *zones.entry(z.to_string()).or_insert(0) += 1;
            }
            if let (Some(o), Some(t)) = (d.alive_ours, d.alive_theirs) {
                if o < t {
                    s.outnumbered += 1;
                }
            }
            if d.special_full {
                s.special_full += 1;
            }
            if d.life.map_or(false, |l| l < 20.0) && b.t_start.map_or(true, |st| d.t - st > 25.0) {
                s.quick += 1;
            }
            if b.t_start.map_or(false, |st| d.t - st <= 60.0) {
                s.early += 1;
            }
            if let (Some(o), Some(t)) = (d.count_ours, d.count_theirs) {
                if o < t {
                    s.while_ahead += 1;
                } else if o > t {
                    s.while_behind += 1;
                }
            }
            if let (Some(a), Some(c)) = (d.special_before, d.special_after) {
                if a >= c {
                    losses.push((a - c) as f64);
                }
            }
        }
    }
    s.by_cause = ranked(causes);
    s.by_kind = ranked(kinds);
    s.by_type = ranked(types);
    s.by_zone = ranked(zones);
    if losses.len() >= 3 {
        s.special_loss = Some(losses.iter().sum::<f64>() / losses.len() as f64);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn causes_from_banner_text() {
        let c = match_cause("ダイナモローラー で").unwrap();
        assert_eq!((c.kind.as_str(), c.name.as_str()), ("main", "ダイナモローラー"));
        assert_eq!(c.weapon_type.as_deref(), Some("roller"));
        let c = match_cause("スプラッシュボム で").unwrap();
        assert_eq!(c.kind, "sub");
        let c = match_cause("ウルトラショット で").unwrap();
        assert_eq!(c.kind, "special");
        // OCR noise
        let c = match_cause("ダイナモローラ一 で").unwrap();
        assert_eq!(c.name, "ダイナモローラー");
        assert!(match_cause("で").is_none());
        assert_eq!(match_cause("52ñOンで").unwrap().name, ".52ガロン");
        assert_eq!(match_cause(".96ñ0で").unwrap().name, ".96ガロン");
        assert_eq!(match_cause("ガチ市コショットで").unwrap().name, "ガチホコショット");
        for s in ["ガチホコの爆発で", "ガチホコウ爆発で", "子ホコの爆発で", "ガチホコの憬発で", "ガチホコ 燈 で"] {
            assert_eq!(match_cause(s).unwrap().name, "ガチホコの爆発", "{s}");
        }
        assert_eq!(match_cause("ガチホコの バリアで").unwrap().name, "ガチホコのバリア");
        let (best, _) = vote(&["ダイナモローラー で".into(), "ダイナモロ一ラー で".into(), "x".into()]);
        assert_eq!(best.unwrap().name, "ダイナモローラー");
    }

    /// The vote as it was before texts were kept: every text matched every time.
    fn plain_vote(texts: &[String]) -> (Option<DeathCause>, Option<String>) {
        let mut counts: std::collections::BTreeMap<String, (usize, DeathCause)> = std::collections::BTreeMap::new();
        for t in texts {
            if let Some(c) = match_cause(t) {
                let k = format!("{}:{}", c.kind, c.name);
                counts.entry(k).or_insert((0, c)).0 += 1;
            }
        }
        let best = counts.into_values().max_by_key(|(n, c)| (*n, c.name.chars().count())).map(|(_, c)| c);
        let raw = texts.iter().max_by_key(|t| t.chars().count()).cloned();
        (best, raw)
    }

    /// A death's banner as ten readings a second make it out: mostly one text, some letters off,
    /// some frames of something else.
    fn banner_readings() -> Vec<String> {
        let seen = ["ダイナモローラー で", "ダイナモロ一ラー で", "ダイナモローラー で", "タイナモローラー で", "x", "ダイナモローラー で", "スプラシューター で", "", "スプラシューター で", "スプラシュ一ター で", "ダイナモ口ーラー で", "スプラシューター で", "ダイナモローラー", "ガチホコ 燈 で", "スプラシューター で"];
        (0..55).map(|i| seen[i * 7 % seen.len()].to_string()).collect()
    }

    // counted as the readings come (each text matched once), the votes are at every reading what
    // voting on all the texts so far gives: ties, unmatched and empty texts included
    #[test]
    fn votes_counted_as_they_come_are_the_vote() {
        let texts = banner_readings();
        let mut memo = CauseMemo::default();
        let mut votes = CauseVotes::default();
        assert_eq!(votes.result(), (None, None));
        let mut tie = false;
        for i in 0..texts.len() {
            votes.add(&mut memo, &texts[i]);
            let want = plain_vote(&texts[..=i]);
            assert_eq!(votes.result(), want, "after {} readings", i + 1);
            assert_eq!(vote(&texts[..=i]), want, "{} readings at once", i + 1);
            // (two causes read equally often, their names equally long: the key decides)
            tie |= votes.counts.values().filter(|(n, c)| Some(*n) == votes.counts.values().map(|v| v.0).max() && c.name.chars().count() == 8).count() >= 2;
        }
        assert!(tie, "the readings never tied");
        assert_eq!(vote(&[]), (None, None));
        assert_eq!(vote(&["x".into(), "yz".into(), "ab".into()]), (None, Some("ab".into())));
    }

    /// What the votes of one death cost, voted again with every reading and counted as they come:
    /// `cargo test --release --lib votes_cost -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn votes_cost() {
        let texts = banner_readings();
        let t0 = std::time::Instant::now();
        for i in 0..texts.len() {
            std::hint::black_box(plain_vote(&texts[..=i]));
        }
        let plain = t0.elapsed();
        let t1 = std::time::Instant::now();
        let (mut memo, mut votes) = (CauseMemo::default(), CauseVotes::default());
        for t in &texts {
            votes.add(&mut memo, t);
            std::hint::black_box(votes.result());
        }
        let kept = t1.elapsed();
        eprintln!("one death, {} banner readings: every text matched again with every reading {:.2} ms, counted as they come {:.3} ms", texts.len(), plain.as_secs_f64() * 1e3, kept.as_secs_f64() * 1e3);
    }

    #[test]
    fn zones() {
        assert_eq!(zone_of(0.1), "自陣");
        assert_eq!(zone_of(0.5), "中央");
        assert_eq!(zone_of(0.9), "敵陣");
    }
}
