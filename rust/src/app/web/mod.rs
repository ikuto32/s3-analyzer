//! The dashboard's state: what the panels of the live page draw, as JSON. `s3 live --http` keeps
//! one from its own analysis and serves it through the app's local host (`app_server::serve_live`);
//! the browser build keeps one per page.

mod observer;
mod views;

pub use observer::WebObserver;
pub use views::*;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use serde::Serialize;

use crate::battle::{sp_slot, Battle, BattleEvent};
use crate::deaths::{DeathRecord, DeathSummary};
use crate::detectors::{HudReading, Outcome};
use crate::evaluate::{EvalModel, Evaluation, Swing, Tracker};
use crate::review::{BattleReview, PlayersModel};
use crate::pipeline::Observer;
use crate::position::model::{read_meta, Accuracy};
use crate::position::types::PosSample;
use crate::refdata::{self, overtime_grace};
use crate::stagemap::{StageMap, StageMaps};

/// The current battle's readings kept for the flow chart: every one of the battle, overtime too (a
/// battle has 3,000 to 4,500 at 10 a second); the limit only guards against one that never ends.
const MAX_TIMELINE: usize = 30_000;

/// The current battle's events (its specials are drawn in the flow chart).
const MAX_EVENTS: usize = 3_000;

#[derive(Clone, Debug, Default, Serialize)]
pub struct State {
    pub seq: u64,
    pub t: f64,
    pub battle: Option<BattleView>,
    pub hud: Option<HudReading>,
    pub alive: bool,
    /// battle so far: (t, count ours, count theirs, alive bits: bit i = own slot i, bit 4+i = enemy slot i)
    pub timeline: VecDeque<[f64; 4]>,
    /// the player's slot among the own team's icons (matched to the player's own deaths)
    pub my_slot: Option<usize>,
    /// the player's kills: (t, x, y) with the position at that moment when known (NaN otherwise)
    pub kills: Vec<[f64; 3]>,
    pub events: VecDeque<BattleEvent>,
    pub stage_map: Option<StageMap>,
    /// finished battles of this session (index, label, result, kills, deaths, score)
    pub history: Vec<BattleView>,
    /// capture status for the header ("入力: …", "入力待ち: …")
    pub input: String,
    pub input_ok: bool,
    /// whether the input shows the game at all (`look.rs`): the pages say so when it does not
    pub look: crate::look::LookState,
    /// latest position fix on the drawing, and the recent track
    pub position: Option<PosSample>,
    pub trail: VecDeque<[f32; 2]>,
    /// the player's team spawn among the drawing's spawns
    pub own_spawn: Option<u8>,
    /// stage model of the current stage (None: no model, no positions)
    pub position_model: Option<PositionModelInfo>,
    /// deaths of the current battle (live estimate, replaced by the final records at the end)
    pub deaths: Vec<DeathRecord>,
    /// deaths of this session (finished battles and the current one)
    pub death_summary: Option<DeathSummary>,
    pub death_advice: Vec<String>,
    /// the battle on show, once it is over: why the player was splatted and the advice for it
    /// (`crate::advice`; nothing while a battle is on), and what it is made from
    pub advice: Vec<crate::advice::Advice>,
    #[serde(skip)]
    pub why: Option<crate::advice::BattleWhy>,
    /// battle start (video seconds) for the count chart's time axis
    pub t_start: Option<f64>,
    /// the teams' ink colours ("#rrggbb", own team then enemy team) read on the HUD icons
    pub team_colors: Option<[String; 2]>,
    /// whose special is ready now (icon glow), own team slots 0-3 then enemy team 4-7: the icons'
    /// states at the last reading
    pub sp_ready: [bool; 8],
    /// specials fired in this battle: (t, slot 0-7)
    pub sp_uses: Vec<(f64, usize)>,
    /// how long the trailing team may lack the objective in overtime before it ends (seconds, by rule)
    pub ot_grace: Option<f64>,
    /// the evaluation (win chance and its factors) of the battle on show
    pub eval: Option<EvalLive>,
    /// after a battle with a scoreboard: who decided it
    pub review: Option<BattleReview>,
    /// every player's weapon and gear (the map, the death screens, the gear panel after the battle)
    pub gear: Option<GearView>,
    /// every player of the battle on show: splats and specials so far, the result's rows after it
    pub players: Option<PlayersView>,
}

/// The evaluation of the battle on show: now, the curve so far and the big moves.
#[derive(Clone, Debug, Default, Serialize)]
pub struct EvalLive {
    /// the battle's index
    pub index: usize,
    pub now: Evaluation,
    /// (seconds since GO, the own team's win chance in %) about once a second
    pub curve: Vec<[f32; 2]>,
    pub swings: Vec<Swing>,
    /// the battle is over (it stays on show until the next one)
    pub done: bool,
    pub result: Option<String>,
}

/// A finished battle for the review view (flow chart, death records, map marks).
#[derive(Clone, Debug, Default, Serialize)]
pub struct BattleDetail {
    pub view: BattleView,
    pub t_start: Option<f64>,
    pub t_end: Option<f64>,
    /// (t, count ours, count theirs), smoothed
    pub counts: Vec<[f64; 3]>,
    /// splatted periods per icon slot, own team then enemy team
    pub dead: Vec<Vec<(f64, f64)>>,
    pub my_slot: Option<usize>,
    pub deaths: Vec<DeathRecord>,
    /// (t, x, y): the player's kills with the position at that moment (NaN when unknown)
    pub kills: Vec<[f64; 3]>,
    pub specials: Vec<f64>,
    pub own_spawn: Option<u8>,
    pub stage_map: Option<StageMap>,
    pub has_positions: bool,
    /// the player's track, one point every ~2 s
    pub trail: Vec<[f32; 2]>,
    /// special ready periods per icon slot (own team then enemy team) and the specials fired
    pub sp_ready: Vec<Vec<(f64, f64)>>,
    pub sp_uses: Vec<(f64, usize)>,
    pub team_colors: Option<[String; 2]>,
    /// the evaluation curve (seconds since GO, win %) and its big moves, and who decided the battle
    #[serde(default)]
    pub eval: Vec<[f32; 2]>,
    #[serde(default)]
    pub swings: Vec<Swing>,
    /// the last evaluation of the battle (its factors at the end)
    pub eval_now: Option<Evaluation>,
    pub review: Option<BattleReview>,
    pub gear: Option<GearView>,
    /// the splat log's summary and advice: this battle's deaths only
    pub death_summary: Option<DeathSummary>,
    #[serde(default)]
    pub death_advice: Vec<String>,
    /// why the player was splatted, over the battle: deaths per group and reason, and the advice
    /// (each death's own analysis is on its record, `deaths[i].why`; after the battle only)
    #[serde(default)]
    pub why: Option<crate::advice::BattleWhy>,
    /// the advice panel's items: why the player was splatted in short, then the battle's advice
    #[serde(default)]
    pub advice: Vec<crate::advice::Advice>,
    /// every player of the battle: splats and specials during it, the result's rows after it
    pub players: Option<PlayersView>,
    /// the battle in lives (start or respawn to death or end), each with its kills, specials and
    /// how the numbers stood
    #[serde(default)]
    pub lives: Vec<crate::lives::Life>,
    /// times nothing was read because the page was away (loaded again during the battle): from, to
    #[serde(default)]
    pub gaps: Vec<[f64; 2]>,
}

/// A battle's death summary (none without deaths) and the advice for its deaths: the analysis of
/// why the player was splatted, which a battle has once it is over (none while it goes on).
pub fn battle_summary(b: &Battle) -> (Option<DeathSummary>, Vec<String>) {
    let sum = crate::deaths::summarize(std::iter::once(b));
    let advice = crate::advice::battle(b).map(|w| w.advice.into_iter().map(|a| a.text).collect()).unwrap_or_default();
    ((sum.deaths > 0).then_some(sum), advice)
}

impl BattleDetail {
    pub fn from(b: &Battle, maps: &StageMaps) -> Self {
        // a finished battle kept from before the analysis of its deaths existed: analysed now (its
        // readings are needed)
        let analysed;
        let b: &Battle = if b.finalized && !b.readings.is_empty() && b.deaths.iter().any(|d| d.why.is_none()) {
            let mut c = b.clone();
            crate::why::analyse(&mut c);
            analysed = c;
            &analysed
        } else {
            b
        };
        let t0 = b.t_start.unwrap_or(0.0);
        let fix_at = |t: f64| b.positions.iter().filter(|p| p.t <= t + 0.3 && p.t >= t - 3.0).last().map(|p| (p.x as f64, p.y as f64));
        let mut trail = Vec::new();
        let mut last = -1e9;
        for p in &b.positions {
            if p.t - last >= 2.0 {
                trail.push([p.x, p.y]);
                last = p.t;
            }
        }
        let (death_summary, death_advice) = battle_summary(b);
        let why = crate::advice::battle(b);
        BattleDetail {
            view: BattleView::from(b),
            t_start: b.t_start,
            t_end: b.t_end,
            counts: b.count_timeline.iter().map(|&(t, l, r)| [t0 + t as f64, l as f64, r as f64]).collect(),
            dead: b.dead_runs_l.iter().chain(b.dead_runs_r.iter()).cloned().collect(),
            my_slot: b.my_slot,
            deaths: b.deaths.clone(),
            kills: b
                .events
                .iter()
                .filter(|e| e.kind == "kill")
                .map(|e| match fix_at(e.t) {
                    Some((x, y)) => [e.t, x, y],
                    None => [e.t, f64::NAN, f64::NAN],
                })
                .collect(),
            specials: b.events.iter().filter(|e| e.kind == "special_used").map(|e| e.t).collect(),
            own_spawn: b.own_spawn,
            stage_map: b.stage.as_deref().and_then(|k| maps.get(k).cloned()),
            has_positions: !b.positions.is_empty(),
            trail,
            sp_ready: b.sp_ready_runs_l.iter().chain(b.sp_ready_runs_r.iter()).cloned().collect(),
            sp_uses: b
                .events
                .iter()
                .filter(|e| e.kind == "sp_used")
                .filter_map(|e| sp_slot(&e.detail).map(|k| (e.t, k)))
                .collect(),
            team_colors: b.team_colors.map(|t| [hex(t[0]), hex(t[1])]),
            eval: Vec::new(),
            swings: Vec::new(),
            eval_now: None,
            review: None,
            gear: b.gear.as_ref().map(|g| GearView::from(b.index, g)),
            death_summary,
            death_advice,
            why: why.clone(),
            advice: why.map(|w| w.items()).unwrap_or_default(),
            players: PlayersView::from(b, None),
            lives: crate::lives::of(b),
            gaps: gaps_of(b),
        }
    }

    /// The detail in the display language (death causes and the summary's labels, the analysis of
    /// the deaths, the advice and the lives' notes).
    pub fn shown(&self) -> BattleDetail {
        let mut x = self.clone();
        x.show();
        x
    }

    /// The detail's texts made again in the display language, in place: whichever language the
    /// detail (and the battle's record) were made in.
    pub fn show(&mut self) {
        self.deaths = crate::deaths::shown(&self.deaths);
        self.death_summary = self.death_summary.as_ref().map(|d| d.shown());
        if let Some(w) = self.why.as_mut() {
            w.rerender();
            self.death_advice = w.advice.iter().map(|a| a.text.clone()).collect();
            self.advice = w.items();
        }
        for l in self.lives.iter_mut() {
            for n in l.advice.iter_mut() {
                n.rerender();
            }
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct PositionModelInfo {
    pub battles: usize,
    pub images: usize,
    pub accuracy: Option<Accuracy>,
}

pub type Shared = Arc<Mutex<State>>;

/// The times a battle was not read because the page was away ("gap" events: from its detail to the
/// event).
pub fn gaps_of(b: &Battle) -> Vec<[f64; 2]> {
    b.events.iter().filter(|e| e.kind == "gap").filter_map(|e| e.detail.parse::<f64>().ok().map(|from| [from, e.t])).collect()
}

/// The flow chart's point of a reading: time, both counts, and who is alive (bits 0-7) and whose
/// special is ready (bits 8-15), the icons' states as the reading holds them. The live page adds
/// one with every reading and a page loaded again makes them from the battle's readings
/// (`timeline_of`): the same reading gives the same point. (The ready bits used to follow the
/// events, which tell a special fired two seconds after its glow ended: live they stayed on that
/// long, and went off at the glow's end once the page was loaded again.)
fn flow_point(r: &HudReading) -> [f64; 4] {
    let mut bits = 0u32;
    for i in 0..4 {
        if r.alive_l[i] {
            bits |= 1 << i;
        }
        if r.alive_r[i] {
            bits |= 1 << (4 + i);
        }
        if r.sp_ready_l[i] >= 0.5 {
            bits |= 1 << (8 + i);
        }
        if r.sp_ready_r[i] >= 0.5 {
            bits |= 1 << (12 + i);
        }
    }
    [(r.t * 100.0).round() / 100.0, r.count_l.map(|v| v as f64).unwrap_or(f64::NAN), r.count_r.map(|v| v as f64).unwrap_or(f64::NAN), bits as f64]
}

/// The flow chart's points of a battle, as `on_reading` added them while it went on.
fn timeline_of(b: &Battle) -> VecDeque<[f64; 4]> {
    let mut out: VecDeque<[f64; 4]> = b.readings.iter().map(flow_point).collect();
    while out.len() > MAX_TIMELINE {
        out.pop_front();
    }
    out
}

/// Finished battles of this session for the review view.
pub type Details = Arc<Mutex<Vec<BattleDetail>>>;

fn details() -> &'static Details {
    static D: std::sync::OnceLock<Details> = std::sync::OnceLock::new();
    D.get_or_init(|| Arc::new(Mutex::new(Vec::new())))
}

/// A finished battle's review data as JSON (what the pages ask the local host for: `api/detail/<index>`).
pub fn battle_detail_json(index: usize) -> Option<String> {
    details().lock().ok().and_then(|d| {
        // (in the language of the page that asks: the detail was made in the language of the moment)
        d.iter().find(|x| x.view.index == index).map(|x| serde_json::to_string(&x.shown()).unwrap_or_default())
    })
}

impl State {
    /// The state as JSON for the page: the death causes and the summary's labels in the display
    /// language (the state itself keeps the Japanese names the summaries count by).
    pub fn shown_json(&self) -> String {
        let analysed = !self.advice.is_empty() || self.deaths.iter().any(|d| d.why.is_some());
        if !crate::lang::english() && !analysed {
            return serde_json::to_string(self).unwrap_or_else(|_| "{}".into());
        }
        let mut s = self.clone();
        // (the analysis' texts follow the page's language, whichever it was made in)
        if let Some(w) = s.why.as_mut() {
            w.rerender();
            s.advice = w.items();
        }
        if crate::lang::english() {
            s.deaths = crate::deaths::shown(&s.deaths);
            s.death_summary = s.death_summary.as_ref().map(|d| d.shown());
        } else {
            crate::advice::rerender(&mut s.deaths);
        }
        serde_json::to_string(&s).unwrap_or_else(|_| "{}".into())
    }
}

pub fn new_state() -> Shared {
    Arc::new(Mutex::new(State::default()))
}

/// Set the capture status shown in the page header.
pub fn set_input(state: &Shared, ok: bool, msg: &str) {
    if let Ok(mut s) = state.lock() {
        s.input = msg.to_string();
        s.input_ok = ok;
        s.seq += 1;
    }
}

/// What is wrong with the input's picture now, if anything (`look.rs`).
pub fn set_look(state: &Shared, l: crate::look::LookState) {
    if let Ok(mut s) = state.lock() {
        if s.look != l {
            s.look = l;
            s.seq += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(t: f64) -> HudReading {
        serde_json::from_value(serde_json::json!({
            "t": t, "alive_l": [true, true, true, true], "alive_r": [true, true, true, true],
            "icon_dark_l": [0.0, 0.0, 0.0, 0.0], "icon_dark_r": [0.0, 0.0, 0.0, 0.0],
            "special": 0.0, "special_ready": false, "special_white": 0.0, "overtime": false,
            "sp_ready_l": [0.0, 0.0, 0.0, 0.0], "sp_ready_r": [0.0, 0.0, 0.0, 0.0],
            "count_l": 100, "count_r": 100,
        }))
        .unwrap()
    }

    fn event(t: f64, kind: &str) -> BattleEvent {
        BattleEvent { t, kind: kind.into(), detail: String::new() }
    }

    fn observer() -> (Shared, WebObserver) {
        let st = new_state();
        let mut o = WebObserver::new(st.clone());
        o.maps = serde_json::from_value(serde_json::json!({"stages": [
            {"key": "amabi", "name": "A", "file": "a.jpg", "width": 10, "height": 10, "spawns": []},
            {"key": "zatou", "name": "Z", "file": "z.jpg", "width": 10, "height": 10, "spawns": []},
        ]}))
        .unwrap();
        (st, o)
    }

    // the battle's events reach the observer before its first reading: the drawing of the first
    // battle came all the same, and the next battle started without the last one's records
    #[test]
    fn a_new_battle_and_its_stage_are_seen_when_its_events_come_first() {
        let (st, mut o) = observer();
        let mut b = Battle { index: 1, stage: Some("amabi".into()), ..Default::default() };
        o.on_event(&b, &event(1.0, "intro"));
        o.on_reading(&b, &reading(2.0));
        assert_eq!(st.lock().unwrap().stage_map.as_ref().map(|m| m.key.as_str()), Some("amabi"));
        st.lock().unwrap().deaths.push(DeathRecord::default());
        o.on_event(&b, &event(3.0, "special_used"));
        o.on_reading(&b, &reading(3.1));
        assert_eq!(st.lock().unwrap().deaths.len(), 1);
        o.on_battle(&b);
        b = Battle { index: 2, stage: Some("zatou".into()), ..Default::default() };
        o.on_event(&b, &event(300.0, "intro"));
        o.on_event(&b, &event(301.0, "start"));
        o.on_reading(&b, &reading(302.0));
        let s = st.lock().unwrap();
        assert_eq!(s.stage_map.as_ref().map(|m| m.key.as_str()), Some("zatou"));
        assert!(s.deaths.is_empty(), "the last battle's deaths were kept");
        assert!(s.events.iter().all(|e| e.t >= 300.0), "the last battle's events were kept");
        assert_eq!(s.timeline.len(), 1);
    }

    // a stage read only after the battle started: its drawing comes then, nothing is reset
    #[test]
    fn a_stage_read_later_brings_its_drawing_without_a_reset() {
        let (st, mut o) = observer();
        let mut b = Battle { index: 1, stage: None, ..Default::default() };
        o.on_reading(&b, &reading(1.0));
        assert!(st.lock().unwrap().stage_map.is_none());
        b.stage = Some("amabi".into());
        o.on_reading(&b, &reading(2.0));
        let s = st.lock().unwrap();
        assert!(s.stage_map.is_some());
        assert_eq!(s.timeline.len(), 2);
    }

    // every player's numbers on show: so far while the battle is on (with each icon now, and the
    // opponent the death screen named as the player's splatter), the battle's own once it is over
    #[test]
    fn the_players_panel_follows_the_battle() {
        let (st, mut o) = observer();
        let mut b = Battle { index: 1, stage: Some("amabi".into()), t_start: Some(10.0), icons_read: true, my_slot: Some(1), my_kills: 2, ..Default::default() };
        b.slot_deaths_r = [1, 0, 0, 0];
        o.on_reading(&b, &reading(20.0));
        b.events.push(event(40.0, "death"));
        o.on_event(&b, &event(40.0, "death"));
        st.lock().unwrap().deaths[0].killer = Some(2);
        let mut r = reading(41.0);
        r.alive_l[1] = false;
        r.sp_ready_r[3] = 0.9;
        o.on_reading(&b, &r);
        {
            let s = st.lock().unwrap();
            let v = s.players.as_ref().expect("the players so far");
            assert!(!v.finished && v.players.len() == 8);
            assert_eq!(s.my_slot, Some(1));
            let me = &v.players[1];
            assert!(me.me && me.state == Some("splatted") && me.deaths == 1 && me.kills == Some(2));
            assert_eq!(v.players[7].state, Some("ready"));
            assert_eq!(v.players[6].splatted_me, 1);
            assert_eq!(v.kills, [1, 1]);
        }
        b.finalized = true;
        b.my_deaths = 1;
        b.players = crate::players::build(&b);
        o.on_battle(&b);
        let s = st.lock().unwrap();
        let v = s.players.as_ref().unwrap();
        assert!(v.finished && v.players.iter().all(|p| p.state.is_none()));
        assert_eq!(v.players[1].deaths, 1);
    }

    // the whole battle stays in the flow chart (10 readings a second, overtime too)
    #[test]
    fn the_flow_keeps_every_reading_of_a_long_battle() {
        let (st, mut o) = observer();
        let b = Battle { index: 1, stage: Some("amabi".into()), ..Default::default() };
        for i in 0..4500 {
            o.on_reading(&b, &reading(10.0 + i as f64 * 0.1));
        }
        let s = st.lock().unwrap();
        assert_eq!(s.timeline.len(), 4500);
        assert_eq!(s.timeline.front().unwrap()[0], 10.0);
    }

    // the splat log's summary is the battle on show's own deaths, not the session's
    #[test]
    fn the_splat_summary_is_the_battles_own() {
        let (st, mut o) = observer();
        let death = |t: f64| DeathRecord { t, ..Default::default() };
        let mut b = Battle { index: 1, stage: Some("amabi".into()), t_start: Some(10.0), my_deaths: 4, ..Default::default() };
        o.on_event(&b, &event(5.0, "intro"));
        b.deaths = (0..4).map(|i| death(40.0 + i as f64 * 30.0)).collect();
        o.on_battle(&b);
        assert_eq!(st.lock().unwrap().death_summary.as_ref().map(|d| d.deaths), Some(4));
        let mut b2 = Battle { index: 2, stage: Some("zatou".into()), t_start: Some(400.0), ..Default::default() };
        o.on_event(&b2, &event(395.0, "intro"));
        o.on_reading(&b2, &reading(401.0));
        b2.my_deaths = 1;
        o.on_event(&b2, &event(450.0, "death"));
        let s = st.lock().unwrap();
        assert_eq!(s.death_summary.as_ref().map(|d| (d.deaths, d.battles)), Some((1, 1)), "the summary counted the session");
        // a finished battle's detail has its own summary
        let d = BattleDetail::from(&b, &o.maps);
        assert_eq!(d.death_summary.map(|x| x.deaths), Some(4));
    }

    // the pages are told the length of a clock that is not 5:00, and nothing more of a 5:00 one
    #[test]
    fn a_three_minute_battles_view_says_so() {
        let turf = Battle { index: 1, rule: Some("nawabari".into()), t_start: Some(1000.0), ..Default::default() };
        let ranked = Battle { index: 2, rule: Some("area".into()), t_start: Some(1000.0), ..Default::default() };
        assert_eq!(BattleView::from(&turf).clock_length, Some(180));
        assert_eq!(serde_json::to_value(BattleView::from(&turf)).unwrap()["clock_length"], 180);
        assert_eq!(BattleView::from(&ranked).clock_length, None);
        assert!(serde_json::to_value(BattleView::from(&ranked)).unwrap().get("clock_length").is_none());
    }

    // a finished battle's detail made while the page was in English reads in Japanese for a
    // Japanese page (the local host keeps the details it made and hands them to every page)
    #[test]
    fn a_detail_is_shown_in_the_language_of_the_page_that_asks() {
        let (_st, o) = observer();
        let mut b = Battle { index: 1, t_start: Some(0.0), t_end: Some(300.0), finalized: true, ..Default::default() };
        let w = crate::why::DeathWhy {
            reasons: vec![crate::why::Reason { id: "outnumbered".into(), group: "judgement".into(), facts: vec![("ours".into(), 1.0), ("theirs".into(), 3.0), ("secs".into(), 6.2)], ..Default::default() }],
            ..Default::default()
        };
        b.deaths.push(DeathRecord { t: 120.0, why: Some(w), ..Default::default() });
        crate::lang::set_lang("en");
        crate::advice::attach(&mut b);
        let made = BattleDetail::from(&b, &o.maps);
        let english = made.shown();
        assert_eq!(english.deaths[0].advice[0].text, "Decisions · Outnumbered: 1 against 3 for 6.2 s");
        crate::lang::set_lang("ja");
        let shown = made.shown();
        assert_eq!(shown.deaths[0].advice[0].text, "判断ミス・人数不利：1 対 3 が 6.2 秒続いていた");
        assert!(shown.advice[0].text.contains("デス 1"), "{:?}", shown.advice);
        assert_ne!(shown.advice[0].text, english.advice[0].text);
        assert_eq!(shown.why.as_ref().unwrap().groups[0].1, crate::advice::group_label("judgement"));
        // and the detail a Japanese page makes is the same without being shown again
        let plain = BattleDetail::from(&b, &o.maps);
        assert_eq!(serde_json::to_value(&plain.shown()).unwrap(), serde_json::to_value(&plain).unwrap());
    }

    // ---- a battle through the pipeline and this observer, as the live page runs it, against the
    // same battle replayed from what the analysis keeps of it

    use crate::lamps::Look;
    use crate::pipeline::testkit::{hud_counts, live_frame, open, readers};
    use crate::pipeline::Pipeline;

    /// What the icon reader makes of icon `k` (0-3 the own team, 4-7 the enemy) at `t` in the
    /// scripted battle: specials ready, fired, lost and flickering, splats, a reader unsure.
    fn look(k: usize, t: f64) -> Look {
        use Look::*;
        let within = |a: f64, b: f64| t >= a - 1e-9 && t < b - 1e-9;
        match k {
            // ready for 8 s, then fired: the glow ends with the player alive, and the fire is
            // told two seconds later with the time of the glow's end
            0 if within(110.0, 118.0) => Glow,
            // ready, then splatted with the special (lost), back after 7 s
            1 if within(112.0, 115.0) => Glow,
            1 if within(115.0, 122.0) => Splat,
            // fired the moment the gauge filled: one clear glow
            2 if within(130.0, 130.1) => SureGlow,
            // the glow flickers off for half a second and is back (the same special), fired later
            3 if within(140.0, 143.0) || within(143.5, 147.0) => Glow,
            // splatted twice
            4 if within(105.0, 112.5) || within(150.0, 158.0) => Splat,
            // ready for long, then splatted
            5 if within(120.0, 131.0) => Glow,
            5 if within(131.0, 139.0) => Splat,
            // a splat the reader is unsure of for a second: told a second after its time
            6 if within(160.0, 160.1) || within(161.0, 168.0) => Splat,
            6 if within(160.1, 161.0) => Unsure,
            // fired, and splatted half a second later; carries the Rainmaker later on
            7 if within(170.0, 172.0) => Glow,
            7 if within(172.6, 180.0) => Splat,
            7 if within(190.0, 195.0) => Carrying,
            _ => Normal,
        }
    }

    /// The HUD of the scripted battle at `t`: the clock from 5:00 at t = 100, both counts going
    /// down, a count misread for half a second, a penalty for a while.
    fn scripted_hud(t: f64) -> crate::detectors::BattleFrame {
        let e = t - 100.0;
        let l = if (150.0..150.55).contains(&t) { 4 } else { (100 - (e / 2.0) as i32).max(20) };
        let mut f = hud_counts(t, 300 - e as u32, l, (100 - (e / 3.0) as i32).max(30));
        if (165.0..170.0).contains(&t) {
            f.hud.penalty_r = Some(7);
        }
        f
    }

    /// Frames `frames` of the scripted battle (ten a second from t = 100; none from 182 to 186,
    /// the map open) through the pipeline, and the evaluation the page shows after each.
    fn run_frames(p: &mut Pipeline<'_>, st: &Shared, frames: std::ops::Range<usize>) -> Vec<Evaluation> {
        let mut out = Vec::new();
        for i in frames {
            let t = 100.0 + i as f64 * 0.1;
            if (182.0..186.0).contains(&t) {
                continue;
            }
            live_frame(p, t, std::array::from_fn(|k| look(k, t)), scripted_hud(t));
            let s = st.lock().unwrap();
            let e = s.eval.as_ref().expect("an evaluation with every reading");
            assert_eq!(e.now.t, t);
            out.push(e.now.clone());
        }
        out
    }

    /// A model with a weight of its own on every input: a snapshot that differs anywhere gives
    /// another value and other factors.
    fn every_input_model() -> EvalModel {
        let w: Vec<f64> = (0..crate::evaluate::NF).map(|i| 0.35 + 0.11 * i as f64).collect();
        let rule = crate::evaluate::RuleModel { w, battles: 100, samples: 10_000 };
        EvalModel { version: 1, scale: crate::evaluate::SCALE, c: 30.0, k: 480.0, gamma: 0.75, features: Vec::new(), rules: [("any".to_string(), rule)].into_iter().collect(), trained: String::new() }
    }

    /// The same number: value, win chance and factors bit for bit, the snapshot field for field.
    fn same(a: &Evaluation, b: &Evaluation) -> bool {
        let bits = |e: &Evaluation| (e.t.to_bits(), e.value.to_bits(), e.win.to_bits(), e.factors.map(f64::to_bits));
        bits(a) == bits(b) && a.state == b.state
    }

    /// The page's observer with the test's model, and its state.
    fn live_observer(model: &EvalModel) -> (Shared, WebObserver) {
        let (st, mut o) = observer();
        o.eval_model = Some(model.clone());
        (st, o)
    }

    const FRAMES: usize = 1200;

    // the evaluation of a moment is one number: the live page's, the review's of the recording and
    // the training's. (The tracker took the specials ready and the splats from the events, which
    // the live page hears later than the time they carry: a special fired counted as ready for two
    // more seconds live, a splat one reading later live than replayed.)
    #[test]
    fn the_evaluation_replayed_is_the_evaluation_as_it_came() {
        let (det, icons) = readers();
        let model = every_input_model();
        let (st, o) = live_observer(&model);
        let mut p = Pipeline::new(&det, &icons, "test", None).with_observer(Box::new(o));
        open(&mut p, 99.0, "area");
        let live = run_frames(&mut p, &st, 0..FRAMES);
        p.finish(220.0);
        let b = p.battles[0].clone();
        assert_eq!(live.len(), b.readings.len());
        // the events are what makes the difference: told later than their time
        let told = |kind: &str| b.events.iter().filter(|e| e.kind == kind).count();
        assert_eq!((told("sp_ready"), told("sp_used"), told("sp_lost"), told("splat")), (6, 4, 2, 6), "{:?}", b.events.iter().map(|e| (e.t, e.kind.as_str())).collect::<Vec<_>>());
        // replayed from the battle as the analysis keeps it (its counts smoothed afterwards)
        let mut tr = Tracker::default();
        let replayed: Vec<Evaluation> = crate::evaluate::replay_readings(&b, b.rule.as_deref()).iter().filter_map(|r| tr.evaluate(&model, b.index, b.t_start, b.rule.as_deref(), r).cloned()).collect();
        assert_eq!(replayed.len(), live.len());
        for (l, r) in live.iter().zip(&replayed) {
            assert!(same(l, r), "t={}: live {:?} {:?}, replayed {:?} {:?}", l.t, l.factors, l.state, r.factors, r.state);
        }
        // the battle had something to tell: specials ready on both sides, splats, a factor for each
        let at = |t: f64| live.iter().find(|e| (e.t - t).abs() < 1e-6).unwrap();
        assert_eq!(at(117.0).state.sp_ready, [1, 0]);
        // (the special fired at 118.0 is not ready at 118.5; the event that says so comes at 120.1)
        assert_eq!(at(118.5).state.sp_ready, [0, 0]);
        assert_eq!(at(125.0).state.sp_ready, [0, 1]);
        assert_eq!(at(219.0).state.deaths, [1, 5]);
        assert!(live.iter().any(|e| e.factors.iter().all(|f| *f != 0.0)));
        // the review of the recording: its moments are the live page's, its curve and big moves too
        let maps: StageMaps = serde_json::from_value(serde_json::json!({"stages": []})).unwrap();
        let rv = crate::session_review::battle(&b, &maps, Some(&model), None);
        assert!(rv.moments.len() > 100);
        for m in &rv.moments {
            assert!(same(m, at(m.t)), "t={}", m.t);
        }
        let s = st.lock().unwrap();
        let shown = s.eval.as_ref().unwrap();
        assert!(shown.done && shown.curve.len() > 100 && !shown.swings.is_empty(), "{} points, {} swings", shown.curve.len(), shown.swings.len());
        let json = |v: serde_json::Value| v.to_string();
        assert_eq!(json(serde_json::to_value(&rv.detail.eval).unwrap()), json(serde_json::to_value(&shown.curve).unwrap()));
        assert_eq!(json(serde_json::to_value(&rv.detail.swings).unwrap()), json(serde_json::to_value(&shown.swings).unwrap()));
    }

    // a page loaded again in the middle of a battle goes on with the numbers, the curve and the
    // flow chart of the page that stayed
    #[test]
    fn a_page_loaded_again_shows_the_evaluation_and_the_flow_of_the_page_that_stayed() {
        let (det, icons) = readers();
        let model = every_input_model();
        // the page that stays
        let (st, o) = live_observer(&model);
        let mut p = Pipeline::new(&det, &icons, "test", None).with_observer(Box::new(o));
        open(&mut p, 99.0, "area");
        let stayed = run_frames(&mut p, &st, 0..FRAMES);
        // the page loaded again at 150 s: its battle so far as the storage keeps it, then the rest
        let mut first = Pipeline::new(&det, &icons, "test", None);
        open(&mut first, 99.0, "area");
        let silent = new_state();
        let mut none = WebObserver::new(silent.clone());
        none.eval_model = Some(model.clone());
        let mut first = first.with_observer(Box::new(none));
        run_frames(&mut first, &silent, 0..500);
        let kept = serde_json::to_string(&first.live_state().unwrap()).unwrap();
        let readings = first.live_readings(0).to_vec();
        let (st2, o2) = live_observer(&model);
        let mut again = Pipeline::new(&det, &icons, "test", None).with_observer(Box::new(o2));
        assert!(again.resume_live(serde_json::from_str(&kept).unwrap(), readings));
        let rest = run_frames(&mut again, &st2, 500..FRAMES);
        for (a, b) in rest.iter().zip(&stayed[500..]) {
            assert!(same(a, b), "t={}", a.t);
        }
        assert_eq!(rest.len(), stayed.len() - 500);
        let (a, b) = (st.lock().unwrap(), st2.lock().unwrap());
        let (ea, eb) = (a.eval.as_ref().unwrap(), b.eval.as_ref().unwrap());
        assert_eq!(serde_json::to_string(&eb.curve).unwrap(), serde_json::to_string(&ea.curve).unwrap());
        assert_eq!(serde_json::to_string(&eb.swings).unwrap(), serde_json::to_string(&ea.swings).unwrap());
        assert_eq!(serde_json::to_string(&b.timeline).unwrap(), serde_json::to_string(&a.timeline).unwrap());
        assert_eq!(b.sp_ready, a.sp_ready);
    }

    // the flow chart's points (who is alive, whose special is ready) are the same while the battle
    // goes on and when the finished battle is shown again from the session's file
    #[test]
    fn the_flow_charts_points_are_the_readings_own_live_and_from_the_file() {
        let (det, icons) = readers();
        let model = every_input_model();
        let (st, o) = live_observer(&model);
        let mut p = Pipeline::new(&det, &icons, "test", None).with_observer(Box::new(o));
        open(&mut p, 99.0, "area");
        run_frames(&mut p, &st, 0..FRAMES);
        // (time and bits; the counts of a finished battle are the smoothed ones in both)
        let points = |tl: &VecDeque<[f64; 4]>| tl.iter().map(|e| (e[0], e[3] as u32)).collect::<Vec<_>>();
        let live = points(&st.lock().unwrap().timeline);
        p.finish(220.0);
        let b = p.battles[0].clone();
        assert_eq!(points(&timeline_of(&b)), live);
        // a page that takes up the stored session shows that flow
        let (st2, mut restored) = observer();
        restored.on_restore(std::slice::from_ref(&b));
        assert_eq!(points(&st2.lock().unwrap().timeline), live);
        // what the bits say: own icon 0 ready from 110.1 (its second glowing reading) to 118.0, and
        // not for the two seconds after, in which the event that tells the fire has not come yet
        let ready = |t: f64, k: usize| live.iter().find(|e| (e.0 - t).abs() < 1e-6).map(|e| e.1 >> (8 + k) & 1 == 1).unwrap();
        assert!(!ready(110.0, 0) && ready(110.1, 0) && ready(118.0, 0));
        assert!(!ready(118.1, 0) && !ready(119.0, 0) && !ready(120.0, 0));
        // the enemy's icon 1 (bit 13) ready until its splat; the flicker of own icon 3 shows
        assert!(ready(130.9, 5) && !ready(131.1, 5));
        assert!(ready(142.9, 3) && !ready(143.3, 3) && ready(143.7, 3));
        // and who is alive: enemy icon 0 down from 105.1 to 112.5
        let alive = |t: f64, k: usize| live.iter().find(|e| (e.0 - t).abs() < 1e-6).map(|e| e.1 >> k & 1 == 1).unwrap();
        assert!(alive(105.0, 4) && !alive(105.1, 4) && !alive(112.5, 4) && alive(112.6, 4));
    }
}
