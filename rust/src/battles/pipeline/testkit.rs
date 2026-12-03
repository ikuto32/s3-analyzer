//! What the pipeline's tests share: readers that read nothing (a test tells the pipeline what the
//! screen shows by calling the scene's handler itself), HUD frames and scoreboards made by hand.

use super::*;
use crate::scoreboard::PlayerRow;
use crate::text::{Line, TextItem, TextReader};

struct NoText;
impl TextReader for NoText {
    fn read(&self, items: &[TextItem<'_>]) -> Vec<Line> {
        vec![Line::default(); items.len()]
    }
}

/// The readers of a pipeline under test: `let (det, icons) = readers(); Pipeline::new(&det, &icons, "test", None)`.
pub(crate) fn readers() -> (Detectors, WeaponIconMatcher) {
    (Detectors::new(std::sync::Arc::new(NoText), false), WeaponIconMatcher::empty())
}

/// A battle frame at `t` whose clock shows `timer` seconds: everyone alive, no counts.
pub(crate) fn hud(t: f64, timer: u32) -> BattleFrame {
    let hud: HudReading = serde_json::from_value(serde_json::json!({
        "t": t, "timer": timer, "alive_l": [true, true, true, true], "alive_r": [true, true, true, true],
        "special": 0.0, "special_ready": false, "special_white": 0.0,
    }))
    .unwrap();
    BattleFrame { hud, dead: None, feed: Vec::new(), labels: Vec::new() }
}

/// A battle frame as `hud`, the two counts read as `l` (own team) and `r`.
pub(crate) fn hud_counts(t: f64, timer: u32, l: i32, r: i32) -> BattleFrame {
    let mut f = hud(t, timer);
    f.hud.count_l_raw = Some(l);
    f.hud.count_r_raw = Some(r);
    f
}

/// A battle of `rule` opened at `t`, as its intro opens it.
pub(crate) fn open(p: &mut Pipeline<'_>, t: f64, rule: &str) {
    p.new_battle(t);
    let b = p.current.as_mut().unwrap();
    b.t_intro = Some(t);
    b.rule = Some(rule.to_string());
}

/// One frame as the live page and the recording reader feed it: the eight icons first (`looks`:
/// what the icon reader made of each; the tracks tell their events, `read_icons`), then the HUD
/// reading, which takes the icons' states.
pub(crate) fn live_frame(p: &mut Pipeline<'_>, t: f64, looks: [crate::lamps::Look; 8], hud: BattleFrame) {
    let mut events = Vec::new();
    for (k, look) in looks.into_iter().enumerate() {
        p.tracks[k].feed(k, t, look, &mut events);
    }
    p.emit_lamp_events(events);
    p.sync_lamp_counts();
    p.on_battle_frame(t, hud);
}

/// Battle frames twice a second from `from` to `to`, the clock running down from `timer`.
pub(super) fn play(p: &mut Pipeline<'_>, from: f64, to: f64, timer: u32) {
    let mut t = from;
    while t <= to + 1e-9 {
        p.on_battle_frame(t, hud(t, timer.saturating_sub((t - from) as u32)));
        t += 0.5;
    }
}

/// A scoreboard read whole at `t`: eight rows, the player first in the top team, which `top` says
/// won or lost; the header's lobby and rule as given.
pub(super) fn scoreboard(t: f64, lobby: Option<&str>, rule: Option<&str>, top: Outcome) -> ScoreboardReading {
    let row = |team: &str, i: u32| PlayerRow {
        team: team.into(),
        rank_in_team: i + 1,
        name: format!("{team}{i}"),
        weapon: None,
        weapon_score: 0.0,
        kill_or_assist: Some(5),
        assist: Some(1),
        death: Some(4),
        special: Some(2),
        inked: Some(900),
        me: team == "top" && i == 0,
    };
    ScoreboardReading {
        t,
        lobby: lobby.map(str::to_string),
        rule: rule.map(str::to_string),
        top_result: Some(top),
        top: (0..4).map(|i| row("top", i)).collect(),
        bottom: (0..4).map(|i| row("bottom", i)).collect(),
        ..Default::default()
    }
}
