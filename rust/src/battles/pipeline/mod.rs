//! State machine that turns a stream of frames into [`Battle`] records plus live events.
//!
//! Screen flow of a battle (as recorded): lobby -> matchmaking -> intro (rule/stage) -> battle HUD
//! (timer visible; map overlay while splatted if the player opens it) -> judge screen (final
//! scores, or ノックアウト!) -> WIN!/LOSE... banner -> [scoreboard, if not skipped] -> lobby (X power
//! rolls to the new value) ...

mod finalize;
mod gear_screens;
mod icon_pass;
mod live_state;
mod observer;
mod post_battle;
mod scenes;
mod special;
#[cfg(test)]
pub(crate) mod testkit;

pub use gear_screens::attach_gear;
pub use live_state::LiveState;
pub use observer::{MultiObserver, NoopObserver, Observer};
pub use special::SpecialTracker;

use std::collections::HashMap;

use chrono::NaiveDateTime;

use crate::battle::{merge_runs, Battle, BattleEvent, Run};
use crate::counts::CountTrack;
use crate::detectors::{BattleFrame, Detectors, FeedKind, FrameContext, HudReading, Outcome, Scene, Side};
use crate::frame::Frame;
use crate::icons::WeaponIconMatcher;
use crate::scoreboard::{merge_readings, merge_with_base, ScoreboardParser, ScoreboardReading};
use serde::{Deserialize, Serialize};

/// Score from which a reading of the result screen's count is taken as sure (a clean reading is
/// 0.9 or more; with the banner's artwork over a digit the glyph reader gave 0.80-0.81).
const JUDGE_SURE: f32 = 0.85;

/// How long after the last battle frame the signal labels are looked at for a splat the battle
/// ended in (they stay about half a second into the "Finish!" tapes).
const END_SPLAT_WINDOW: f64 = 1.2;

/// A splat lasts 8.5 s at most (a little more with a respawn penalty): a longer one is looked at
/// for two splats read as one.
const LONG_SPLAT: f64 = 12.0;

/// One frame of the result screen: each team's count as read, with the reading's score.
type JudgePair = (Option<(i32, f32)>, Option<(i32, f32)>);

const SB_GRACE: f64 = 3.0;

/// Seconds after the 5:00 mark from which the icons are taken for their references (the HUD is up
/// about 3 s before GO; GO's splash covers the bar for a second or so).
const OPENING_AFTER: f64 = 5.0;

/// A map row crossed out (`lamps::map_cross`: crossed rows 0.65-0.9, plain ones at most 0.4).
const MAP_CROSSED: f32 = 0.5;
/// Seconds after GO in which the respawn map's look is no splat (`on_dead`): players start apart,
/// and the quickest way down, off the stage, takes longer than this.
const START_NO_SPLAT: f64 = 3.0;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct LobbyState {
    x_power: Option<f64>,
    rule: Option<String>,
    stages: Vec<String>,
    lobby: Option<String>,
}

pub struct Pipeline<'a> {
    det: &'a Detectors,
    icons: &'a WeaponIconMatcher,
    pub source: String,
    pub clock_offset: Option<f64>,
    clock_samples: Vec<f64>,
    /// frames asked for the clock overlay before any showed one (see `CLOCK_TRIES`)
    clock_tries: usize,
    pub battles: Vec<Battle>,
    current: Option<Battle>,
    pending_after: Option<usize>,
    /// the X-power change splat of the last battle's result panel has been read
    xp_delta_seen: bool,
    /// the result panel of the last battle has been read once (its first reading is the power
    /// before the battle, shown before it rolls)
    xp_panel_seen: bool,
    /// the result panel's readings of the last battle (its big digits, in time order)
    xp_panel: Vec<f64>,
    /// the rule the X lobby showed when the battle began (the X power it showed is that rule's)
    start_lobby_rule: Option<String>,
    /// counts the changes of `battles`: a battle closed, or one of the closed ones was given
    /// something that came after it (its scoreboard, the gear panel, its X power). Whoever keeps
    /// the session (the browser's storage) writes it again when this moved, and not otherwise.
    battles_rev: u64,
    lobby: LobbyState,
    /// the battle's rule is still the one the X lobby showed before it: neither its intro nor its
    /// scoreboard has named one
    rule_inherited: bool,
    sb_readings: Vec<ScoreboardReading>,
    /// per closed battle: the scoreboard it had before any late frame, and the late frames
    late_sb: HashMap<usize, (Option<ScoreboardReading>, Vec<ScoreboardReading>)>,
    sb_last_t: f64,
    sb_last_parse_t: f64,
    /// the result screen's counts as read so far, frame by frame: (ours, theirs)
    judge: Vec<JudgePair>,
    /// Turf War: the result screen's shares of the turf read so far, frame by frame
    judge_pct: Vec<[f32; 2]>,
    last_battle_t: f64,
    last_scene: Scene,
    last_ocr_t: f64,
    last_lobby_t: f64,
    n: u64,
    battle_timeout: f64,
    // per-battle state
    dead_overlay: bool,
    /// readings that said "splatted" in the splat that is open (the label, the respawn map)
    me_dead_n: u32,
    /// frames in a row, right after the last battle frame, whose label reads やられた
    end_dead: u32,
    me_dead: bool,
    me_dead_since: Option<f64>,
    live_deaths: usize,
    /// the eight icons at the top: their references and sizes, and what each player is doing
    lamps: crate::lamps::Lamps,
    tracks: [crate::lamps::LampTrack; 8],
    /// when the last frame was taken for the icons' references
    last_opening_t: f64,
    /// which own-team icon is the player's, voted from the player's splats (the map's teammate
    /// rows are placed by it)
    me_votes: [u32; 4],
    /// since when the map has been on screen (the icon pass)
    lamp_map_since: Option<f64>,
    ready_since: Option<f64>,
    last_lead: Option<Side>,
    track_l: CountTrack,
    track_r: CountTrack,
    /// live special detection (the same rule as at the end)
    special: SpecialTracker,
    /// death banner texts seen in this battle (t, first line)
    banners: Vec<(f64, String)>,
    /// what each of those texts names, matched once per text (`deaths::CauseMemo`)
    causes: crate::deaths::CauseMemo,
    raw_pen: (Option<i32>, Option<i32>),
    /// the kill feed's bars, followed from frame to frame (`feed::FeedTracker`)
    feed: crate::feed::FeedTracker,
    pub observer: Box<dyn Observer + 'a>,
    position: Option<&'a dyn crate::position::types::PositionSource>,
    position_stages: Vec<String>,
    pos_last_submit: f64,
    pos_was_alive: bool,
    /// seconds between icon reads (a special fired the moment the gauge fills glows for a frame or
    /// two) and between the frames handed to the position estimate
    icon_interval: f64,
    last_icon_t: f64,
    camera_interval: f64,
    last_camera_t: f64,
    /// team colours (BGR) read in this battle
    team_samples: Vec<[[u8; 3]; 2]>,
    /// the battle's gear readings (map, death screens), and those of the battle that just ended
    /// (its index in `battles`: the gear panel after a battle can come after it was closed)
    gear: crate::gear::GearVotes,
    prev_gear: Option<(usize, crate::gear::GearVotes)>,
    /// the lobby's panels after a battle (its awards, the challenge)
    post: post_battle::PostBattle,
    last_gear_t: f64,
    /// since when the map has been on screen (its first moments fade in: not read)
    map_since: Option<f64>,
    /// an open battle taken up again (`resume_live`): the time of its last reading, told with the
    /// first battle frame after it as a "gap" event (the page was away in between)
    resumed_from: Option<f64>,
    /// the player ended the battle by hand (`end_by_hand`): the time of the last battle frame
    /// since, which opens no battle until an intro, or until no battle frame came for
    /// `HAND_CLOSED_QUIET` (the rest of a battle still on screen is not a battle of its own)
    hand_closed: Option<f64>,
}

/// After a battle ended by hand, how long without a battle frame before one opens a battle again
/// (without its intro: one whose intro was missed).
const HAND_CLOSED_QUIET: f64 = 30.0;

/// Seconds between gear readings of the map / death screen / gear panel (each screen stays up for
/// a second or more; a map reading costs a few HUD readings).
const GEAR_INTERVAL: f64 = 0.5;

const POST_INTERVAL: f64 = 0.25;

/// The splatter's gear panel shows about 2.4 s after the death.
const DEATH_PANEL_AFTER: f64 = 2.4;

/// The map fades in when opened: it is read from this long after it first shows.
const MAP_SETTLE: f64 = 0.35;

/// Seconds between frames handed to the localiser.
const POS_INTERVAL: f64 = 0.45;

/// Seconds after GO in which the HUD icons show the teams' colours (no special gauge is full yet).
pub const TEAM_COLOUR_WINDOW: f64 = 40.0;

impl<'a> Pipeline<'a> {
    pub fn new(det: &'a Detectors, icons: &'a WeaponIconMatcher, source: &str, clock_offset: Option<f64>) -> Self {
        Pipeline {
            det,
            icons,
            source: source.to_string(),
            clock_offset,
            clock_samples: Vec::new(),
            clock_tries: 0,
            battles: Vec::new(),
            current: None,
            pending_after: None,
            xp_delta_seen: false,
            xp_panel_seen: false,
            xp_panel: Vec::new(),
            start_lobby_rule: None,
            battles_rev: 0,
            lobby: LobbyState::default(),
            rule_inherited: false,
            sb_readings: Vec::new(),
            late_sb: HashMap::new(),
            sb_last_t: -1e9,
            sb_last_parse_t: -1e9,
            judge_pct: Vec::new(),
            judge: Vec::new(),
            last_battle_t: -1e9,
            last_scene: Scene::Other,
            last_ocr_t: -1e9,
            last_lobby_t: -1e9,
            n: 0,
            battle_timeout: 90.0,
            dead_overlay: false,
            me_dead_n: 0,
            end_dead: 0,
            me_dead: false,
            me_dead_since: None,
            live_deaths: 0,
            lamps: Default::default(),
            tracks: Default::default(),
            last_opening_t: f64::NEG_INFINITY,
            me_votes: [0; 4],
            lamp_map_since: None,
            ready_since: None,
            icon_interval: 1.0 / 10.0,
            last_icon_t: f64::NEG_INFINITY,
            camera_interval: 0.0,
            last_camera_t: f64::NEG_INFINITY,
            team_samples: Vec::new(),
            gear: Default::default(),
            prev_gear: None,
            post: Default::default(),
            last_gear_t: f64::NEG_INFINITY,
            map_since: None,
            resumed_from: None,
            hand_closed: None,
            last_lead: None,
            track_l: CountTrack::default(),
            track_r: CountTrack::default(),
            special: SpecialTracker::default(),
            banners: Vec::new(),
            causes: Default::default(),
            raw_pen: (None, None),
            feed: Default::default(),
            observer: Box::new(NoopObserver),
            position: None,
            position_stages: Vec::new(),
            pos_last_submit: -1e9,
            pos_was_alive: false,
        }
    }

    /// Icon reads per second (0: none) and frames per second for the position estimate (0: every
    /// frame handed to `feed_camera`; nothing is done with them without a position source).
    pub fn with_rates(mut self, icon_fps: f64, camera_fps: f64) -> Self {
        self.icon_interval = if icon_fps > 0.0 { 1.0 / icon_fps } else { f64::INFINITY };
        self.camera_interval = if camera_fps > 0.0 { 1.0 / camera_fps } else { 0.0 };
        self
    }

    pub fn with_observer(mut self, obs: Box<dyn Observer + 'a>) -> Self {
        self.observer = obs;
        self
    }

    /// Localise gameplay frames against the stage models while the player is alive.
    pub fn with_position(mut self, svc: Option<&'a dyn crate::position::types::PositionSource>) -> Self {
        self.position_stages = svc.map(|s| s.stages()).unwrap_or_default();
        self.position = svc;
        self
    }

    fn take_fixes(&mut self, fixes: Vec<(f64, String, Option<crate::position::types::Fix>)>) {
        use crate::position::types::PosSample;
        for (t, stage, fix) in fixes {
            let Some(fix) = fix else { continue };
            let Some(b) = self.current.as_mut() else { continue };
            if b.finalized || b.stage.as_deref() != Some(stage.as_str()) {
                continue;
            }
            let p = PosSample::from_fix(t, &fix);
            // the first fixes of a battle are on the player's own spawn pad
            if let (None, Some(s)) = (b.own_spawn, b.t_start) {
                b.own_spawn = crate::position_pass::own_spawn_at(&stage, b.rule.as_deref(), s, t, [fix.x, fix.y]);
            }
            b.positions.push(p);
            // (the battle where it is: a copy would take every reading so far with it)
            let b_ref: &Battle = b;
            self.observer.on_position(b_ref, &p);
        }
    }

    /// The teams' ink colours (BGR) of this battle so far: the per-channel median of the readings.
    fn battle_teams(&self) -> Option<[[u8; 3]; 2]> {
        if self.team_samples.len() < 3 {
            return None;
        }
        let med = |side: usize, ch: usize| {
            let mut v: Vec<u8> = self.team_samples.iter().map(|c| c[side][ch]).collect();
            v.sort_unstable();
            v[v.len() / 2]
        };
        Some([[med(0, 0), med(0, 1), med(0, 2)], [med(1, 0), med(1, 1), med(1, 2)]])
    }

    fn reset_battle_state(&mut self) {
        self.dead_overlay = false;
        self.me_dead = false;
        self.me_dead_since = None;
        self.live_deaths = 0;
        self.me_dead_n = 0;
        self.end_dead = 0;
        self.lamps.reset();
        self.tracks = Default::default();
        self.last_opening_t = f64::NEG_INFINITY;
        self.me_votes = [0; 4];
        self.lamp_map_since = None;
        self.ready_since = None;
        self.team_samples.clear();
        self.gear = Default::default();
        self.last_gear_t = f64::NEG_INFINITY;
        self.last_lead = None;
        self.track_l = CountTrack::default();
        self.track_r = CountTrack::default();
        self.special = SpecialTracker::default();
        self.banners.clear();
        self.causes.clear();
        self.raw_pen = (None, None);
        self.feed.reset();
    }

    fn emit(&mut self, t: f64, kind: &str, detail: String) {
        let ev = BattleEvent { t: (t * 100.0).round() / 100.0, kind: kind.to_string(), detail };
        if let Some(b) = self.current.as_mut() {
            b.events.push(ev.clone());
            let b_ref: &Battle = b;
            self.observer.on_event(b_ref, &ev);
        }
    }

    fn clock_at(&self, t: f64) -> Option<NaiveDateTime> {
        let off = if let Some(o) = self.clock_offset {
            o
        } else if self.clock_samples.is_empty() {
            return None;
        } else {
            let mut s = self.clock_samples.clone();
            s.sort_by(|a, b| a.partial_cmp(b).unwrap());
            s[s.len() / 2]
        };
        let secs = off + t;
        chrono::DateTime::from_timestamp(secs.floor() as i64, ((secs.fract()) * 1e9) as u32)
            .map(|d| d.with_timezone(&chrono::Local).naive_local())
    }

    fn note_clock(&mut self, t: f64, clock: Option<NaiveDateTime>) {
        let (Some(c), None) = (clock, self.clock_offset) else { return };
        let Some(local) = c.and_local_timezone(chrono::Local).single() else { return };
        let off = local.timestamp() as f64 - t;
        if self.clock_samples.len() >= 5 {
            let mut s = self.clock_samples.clone();
            s.sort_by(|a, b| a.partial_cmp(b).unwrap());
            if (off - s[s.len() / 2]).abs() > 120.0 {
                return;
            }
        }
        self.clock_samples.push(off);
        if self.clock_samples.len() > 100 {
            self.clock_samples.remove(0);
        }
    }

    fn new_battle(&mut self, t: f64) {
        if self.current.as_ref().map_or(false, |b| !b.finalized) {
            self.finalize(t, Some("new battle started"));
        }
        self.hand_closed = None;
        let mut b = Battle { index: self.battles.len() + 1, source: self.source.clone(), ..Default::default() };
        // what the X lobby showed last, for the X battles that follow it; a battle whose own
        // screens say it is not one gives it back when it is closed (`Battle::settle_lobby`)
        b.x_power_before = self.lobby.x_power;
        b.rule = self.lobby.rule.clone();
        b.lobby = self.lobby.lobby.clone();
        self.rule_inherited = b.rule.is_some();
        self.start_lobby_rule = self.lobby.rule.clone();
        self.current = Some(b);
        self.pending_after = None;
        self.xp_delta_seen = false;
        self.xp_panel_seen = false;
        self.xp_panel.clear();
        self.sb_readings.clear();
        self.sb_last_parse_t = -1e9;
        self.judge.clear();
        self.judge_pct.clear();
        self.last_battle_t = t;
        self.reset_battle_state();
    }

    pub fn feed(&mut self, t: f64, frame: &Frame) -> Scene {
        self.n += 1;
        let in_battle = self.current.as_ref().map_or(false, |b| !b.finalized);
        // outside battles OCR runs once a second, except while the result panel with the X-power
        // change (a splat shown for about a second) is still expected
        let allow_ocr = (t - self.last_ocr_t) >= 1.0 || in_battle || self.watching_xpower(t);
        let mut scene = Scene::Other;
        let mut handled = false;
        if self.det.timer_visible(frame) {
            let want_clock = self.clock_offset.is_none() && want_clock(self.clock_samples.len(), self.clock_tries, self.n);
            if want_clock && self.clock_samples.is_empty() {
                self.clock_tries += 1;
            }
            let rule =self.current.as_ref().filter(|b| !b.finalized).and_then(|b| b.rule.clone());
            let ctx = FrameContext { rule: rule.as_deref(), dead: self.me_dead, teams: self.battle_teams() };
            let bf = self.det.read_battle_frame(frame, t, want_clock, ctx);
            let ot_ok = !bf.hud.overtime || {
                let b = self.current.as_ref().filter(|b| !b.finalized);
                let last_clock = b.and_then(|b| b.readings.iter().rev().find(|r| !r.overtime).and_then(|r| r.timer));
                overtime_continues(b.is_some(), b.and_then(|b| b.t_end), last_clock, t)
            };
            if bf.hud.timer.is_some() && ot_ok {
                self.on_battle_frame(t, bf);
                scene = Scene::Battle;
                handled = true;
                self.map_since = None;
                self.read_gear_death(t, frame);
            }
        }
        if !handled {
            scene = self.det.scene_non_battle(frame, allow_ocr);
            self.read_gear_screens(t, frame);
            self.read_post_battle(t, frame);
            self.watch_end_splat(t, frame);
        }
        if allow_ocr {
            self.last_ocr_t = t;
        }
        if crate::text::trace_enabled() {
            eprintln!("scene t={t:.1} {scene:?} ocr={allow_ocr} in_battle={in_battle}");
        }
        match scene {
            Scene::Battle => {}
            Scene::DeadMap => self.on_dead(t),
            Scene::Judge => self.on_judge(frame),
            Scene::ResultBanner => self.on_banner(t, frame),
            Scene::Scoreboard => self.on_scoreboard(t, frame),
            Scene::Intro => self.on_intro(t, frame),
            Scene::Lobby | Scene::Matchmaking => {
                let done = self.current.as_ref().map_or(false, |b| !b.finalized && (b.result.is_some() || b.t_result.is_some())) || !self.sb_readings.is_empty();
                if done {
                    self.finalize(t, None);
                }
                if scene == Scene::Lobby {
                    self.on_lobby(t, frame);
                }
            }
            Scene::Other => {}
        }
        if !self.sb_readings.is_empty() && scene != Scene::Scoreboard && (t - self.sb_last_t) >= SB_GRACE {
            self.finalize(t, None);
        } else if self.current.as_ref().map_or(false, |b| !b.finalized)
            && !matches!(scene, Scene::Battle | Scene::DeadMap)
            && self.last_battle_t > 0.0
            && (t - self.last_battle_t) > self.battle_timeout
        {
            self.finalize(t, Some("timeout without result screen"));
        }
        self.last_scene = scene;
        scene
    }

    pub fn finish(&mut self, t: f64) {
        if self.current.as_ref().map_or(false, |b| !b.finalized) {
            self.finalize(t, Some("end of stream"));
        }
    }

    /// The player ended the open battle by hand (the live page's 「試合終了」, at `t`, the time of
    /// the last frame read): it is closed as an automatic end closes it (`finalize`; a battle of a
    /// few seconds with nothing after it goes as no battle). The rest of a battle still on screen
    /// opens none (`hand_closed`); its scoreboard, when it comes, is the closed battle's. False when
    /// no battle was open.
    pub fn end_by_hand(&mut self, t: f64) -> bool {
        if self.current.as_ref().map_or(true, |b| b.finalized) {
            return false;
        }
        self.finalize(t, Some("ended by hand"));
        self.hand_closed = Some(t);
        true
    }

    /// True while a battle is open (including the scoreboard grace period after it).
    pub fn in_battle(&self) -> bool {
        self.current.as_ref().map_or(false, |b| !b.finalized) || !self.sb_readings.is_empty()
    }

    pub fn current(&self) -> Option<&Battle> {
        self.current.as_ref()
    }

    /// A number that moves whenever `battles` changed: a battle was closed, or a closed one was
    /// given its scoreboard, its gear or its X power (the session is worth keeping again).
    pub fn battles_rev(&self) -> u64 {
        self.battles_rev
    }

    /// Whether a chunk worker should keep feeding frames past its range: a battle is open, its
    /// scoreboard may still show, or the lobby panel revealing the last battle's X-power change
    /// has not been seen yet (it appears within about a minute of the result).
    pub fn wants_more(&self, t: f64) -> bool {
        self.in_battle() || self.watching_xpower(t) || self.awaiting_post(t)
    }

    /// The last battle's lobby panels (its awards, the challenge of a challenge lobby) can still
    /// come: they show within about half a minute of the result.
    fn awaiting_post(&self, t: f64) -> bool {
        let Some(b) = self.battles.last() else { return false };
        let Some(r) = b.t_result else { return false };
        let challenge_lobby = matches!(b.lobby_guess().as_deref(), Some("xmatch" | "bankara_challenge"));
        t - r < 40.0 && (b.awards.is_empty() || challenge_lobby && b.challenge.is_none())
    }

    /// The result panel after a battle shows the X power rolling to its new value with a "+N.N"
    /// splat; until that has been read (or a minute has passed) every frame is worth an OCR pass.
    fn watching_xpower(&self, t: f64) -> bool {
        let Some(idx) = self.pending_after else { return false };
        if self.xp_delta_seen {
            return false;
        }
        let b = &self.battles[idx];
        t - b.t_end.unwrap_or(t) < 75.0
    }

    /// Feed every decoded frame (several per second): the HUD icons (`read_icons`) and, with a
    /// position source, the position estimate; the HUD path (`feed`) needs fewer frames.
    pub fn feed_frame(&mut self, t: f64, frame: &Frame) {
        self.read_icons(t, frame);
        self.feed_camera(t, frame);
    }

    /// The eight icons of a frame only: the live page reads them with every HUD reading, as the
    /// recording reader does.
    pub fn feed_icons(&mut self, t: f64, frame: &Frame) {
        self.read_icons(t, frame);
    }

    /// A frame for the position estimate only (nothing without a position source).
    pub fn feed_camera(&mut self, t: f64, frame: &Frame) {
        if self.position.is_none() || t - self.last_camera_t < self.camera_interval - 1e-3 {
            return;
        }
        self.last_camera_t = t;
        let in_battle = self.current.as_ref().map_or(false, |b| !b.finalized && b.t_start.is_some());
        let alive = in_battle && !self.me_dead && !self.dead_overlay && self.last_scene == Scene::Battle;
        self.feed_position(t, frame, alive);
    }

    fn feed_position(&mut self, t: f64, frame: &Frame, alive: bool) {
        let Some(svc) = self.position else { return };
        let fixes = svc.poll();
        if !fixes.is_empty() {
            self.take_fixes(fixes);
        }
        if alive {
            if !self.pos_was_alive {
                // respawned or (super) jumped in: the previous fix says nothing about here
                svc.reset();
            }
            let stage = self.current.as_ref().and_then(|b| b.stage.clone());
            if let Some(stage) = stage {
                if t - self.pos_last_submit >= POS_INTERVAL && self.position_stages.iter().any(|s| *s == stage) && svc.submit(t, &stage, frame) {
                    self.pos_last_submit = t;
                }
            }
        }
        self.pos_was_alive = alive;
    }
}

/// 延長中! alone in the timer box (no clock digits) is a battle frame only while a battle is open
/// whose clock ran out (its last clock reading at most 30 s) and whose last battle frame is at most
/// 15 s old (a splat in overtime is about 8.5 s). It never opens a battle: the lobby's practice range
/// shows orange-on-black stripes where the timer sits (seen live on 2026-11-11: a battle "started"
/// at 0:00 while waiting for a match), and a capture started during overtime only misses that
/// battle's last seconds.
fn overtime_continues(open: bool, last_t: Option<f64>, last_clock: Option<u32>, t: f64) -> bool {
    open && last_t.map_or(false, |l| t - l <= 15.0) && last_clock.map_or(false, |c| c <= 30)
}

/// Frames asked for the clock overlay before a recording is taken to have none.
const CLOCK_TRIES: usize = 60;

/// Whether this battle frame (the `n`th frame fed) is also read for the clock overlay, with
/// `samples` clock readings so far and `tries` frames asked before the first: every frame until
/// five readings agree on the time, then every 60th to follow it. A recording that showed no clock
/// in its first `CLOCK_TRIES` frames is asked every 60th only: the two clock fields have no glyph
/// font, so with the other text read by glyph matching each try is an OCR call of its own (a
/// recording without the overlay read ten times a second kept the graphics card busy with them).
fn want_clock(samples: usize, tries: usize, n: u64) -> bool {
    (samples < 5 && (samples > 0 || tries < CLOCK_TRIES)) || n % 60 == 0
}

/// Player-name part of a kill-feed line ("スマイル をたおした!" -> "スマイル").
pub fn feed_name(text: &str) -> String {
    let mut t: String = text.chars().filter(|c| *c != ' ').collect();
    for marker in ["をたおした", "をたおし", "たおした", "おした", "倒した"] {
        if let Some(pos) = t.find(marker) {
            t.truncate(pos);
            break;
        }
    }
    while let Some(c) = t.chars().last() {
        if matches!(c, '!' | '！' | 'を' | '8' | '&' | '＆') {
            t.pop();
        } else {
            break;
        }
    }
    t.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overtime_needs_a_battle_whose_clock_ran_out() {
        // the lobby's practice range (orange-on-black stripes in the timer box): no battle open
        assert!(!overtime_continues(false, None, None, 100.0));
        // the clock at 0:01 a moment ago: overtime goes on, frame after frame, for minutes
        assert!(overtime_continues(true, Some(99.5), Some(1), 100.0));
        assert!(overtime_continues(true, Some(219.8), Some(1), 220.0));
        // splatted in overtime (about 8.5 s without a battle frame)
        assert!(overtime_continues(true, Some(91.0), Some(0), 100.0));
        // the clock at 2:13: not overtime
        assert!(!overtime_continues(true, Some(99.5), Some(133), 100.0));
        // a battle whose result was missed, a minute later in the lobby: not overtime
        assert!(!overtime_continues(true, Some(40.0), Some(0), 100.0));
        // an intro without any clock reading yet
        assert!(!overtime_continues(true, None, None, 100.0));
    }

    #[test]
    fn a_recording_without_the_clock_is_asked_for_it_rarely() {
        // every frame while the first readings come in
        assert!(want_clock(0, 0, 7));
        assert!(want_clock(3, 0, 7));
        // five readings: every 60th frame
        assert!(!want_clock(5, 0, 7));
        assert!(want_clock(5, 0, 120));
        // none in the first frames asked: every 60th frame, until one shows
        assert!(want_clock(0, CLOCK_TRIES - 1, 7));
        assert!(!want_clock(0, CLOCK_TRIES, 7));
        assert!(want_clock(0, CLOCK_TRIES, 180));
        assert!(want_clock(1, CLOCK_TRIES, 7));
    }

    #[test]
    fn feed_name_strips_suffix() {
        assert_eq!(feed_name("スマイル をたおした!"), "スマイル");
        assert_eq!(feed_name("ぐースポール8たおした!"), "ぐースポール");
        assert_eq!(feed_name("カカ&たおした!"), "カカ");
        assert_eq!(feed_name("たおした！"), "");
    }

    #[test]
    fn special_drain_counts_uses_not_deaths() {
        let mut st = SpecialTracker::default();
        let mut uses = 0;
        // charge, full, fire at once, drain; charge again, die (one big fall, then down), charge, full,
        // fire, drain
        let seq = [0u8, 30, 61, 87, 100, 91, 83, 70, 52, 30, 9, 0, 13, 48, 74, 91, 43, 43, 52, 87, 96, 100, 100, 96, 87, 78, 61, 9];
        for (i, &p) in seq.iter().enumerate() {
            if st.feed(i as f64 * 0.5, p).is_some() {
                uses += 1;
            }
        }
        assert_eq!(uses, 2);
    }

    fn count_uses(seq: &[u8]) -> usize {
        let mut st = SpecialTracker::default();
        seq.iter().enumerate().filter(|&(i, &p)| st.feed(i as f64 * 0.5, p).is_some()).count()
    }

    #[test]
    fn special_fast_drain_and_deaths() {
        // a drain that speeds up: one step of 17 points between two readings (seen on 2026-01-13)
        assert_eq!(count_uses(&[87, 100, 100, 96, 91, 74, 0, 0, 4, 9]), 1);
        // splatted with a full gauge: a third of it is lost at once
        assert_eq!(count_uses(&[100, 100, 70, 70, 70, 74, 78]), 0);
        // a low misread between full readings is no use
        assert_eq!(count_uses(&[100, 100, 35, 100, 100, 100]), 0);
    }

    /// Uses counted over readings at their own times: (seconds, percent), and `None` for a time
    /// without readings of that many seconds.
    fn count_uses_timed(rate: f64, seq: &[Option<u8>], gap: f64) -> usize {
        let mut st = SpecialTracker::default();
        let (mut t, mut n) = (100.0, 0);
        for s in seq {
            match s {
                Some(p) => {
                    n += st.feed(t, *p).is_some() as usize;
                    t += 1.0 / rate;
                }
                None => t += gap,
            }
        }
        n
    }

    /// Ten readings a second: what the gauge does while it is off the screen, and a single false
    /// reading, are no use (each was counted as one in a ガチホコ battle of the test recordings).
    #[test]
    fn special_read_ten_times_a_second() {
        let s = |v: &[u8]| v.iter().map(|&p| Some(p)).collect::<Vec<_>>();
        // splatted with a full gauge: after the replay and the map the gauge comes back on its way
        // down (87, then 70 where it stays), charges, and is then used once
        let mut seq = s(&[96, 96, 100, 100, 100, 100]);
        seq.push(None);
        seq.extend(s(&[87, 70, 70, 70, 70, 70, 70, 70, 74, 74, 78, 83, 87, 91, 96, 100, 100, 100, 96, 96, 91, 91, 87, 83, 83, 78, 74, 70, 65]));
        assert_eq!(count_uses_timed(10.0, &seq, 4.2), 1);
        // one frame between two map screens reads 91 over a gauge standing at 74, which then flickers
        let mut seq = s(&[74, 74, 74, 74]);
        seq.push(None);
        seq.extend(s(&[91, 74, 74, 74, 74, 74]));
        seq.push(None);
        seq.extend(s(&[74, 74, 74, 74, 74, 78, 78, 78, 78, 74, 74, 78, 78, 78, 78]));
        assert_eq!(count_uses_timed(10.0, &seq, 1.5), 0);
        // a drain read ten times a second has equal readings between its steps
        assert_eq!(count_uses_timed(10.0, &s(&[96, 100, 100, 100, 96, 96, 96, 91, 91, 87, 87, 83, 83, 78]), 0.0), 1);
        // the map opened while the special runs: the drain goes on when the gauge is back
        let mut seq = s(&[100, 100, 100]);
        seq.push(None);
        seq.extend(s(&[83, 83, 83, 83, 83, 78, 78, 74, 70, 65]));
        assert_eq!(count_uses_timed(10.0, &seq, 2.0), 1);
        // the same things read twice a second
        let mut seq = s(&[100, 100]);
        seq.push(None);
        seq.extend(s(&[87, 70, 70, 74, 83, 91, 100, 100, 91, 83, 70, 52]));
        assert_eq!(count_uses_timed(2.0, &seq, 4.0), 1);
        let mut seq = s(&[100, 100]);
        seq.push(None);
        seq.extend(s(&[83, 74, 65, 52]));
        assert_eq!(count_uses_timed(2.0, &seq, 2.0), 1);
    }

    /// A special fired a moment before a splat shows one step: the full gauge at 96 through the
    /// replay, lower when it is back.
    #[test]
    fn special_fired_a_moment_before_a_splat() {
        let s = |v: &[u8]| v.iter().map(|&p| Some(p)).collect::<Vec<_>>();
        for rate in [10.0, 2.0] {
            let n = (4.4 * rate) as usize;
            // fired, splatted: 96 for the 4.4 s of the replay, 57 after the map
            let mut seq = s(&[91, 96, 100, 100, 100, 100]);
            seq.extend(vec![Some(96); n]);
            seq.push(None);
            seq.extend(s(&[57, 57, 57, 61, 65]));
            assert_eq!(count_uses_timed(rate, &seq, 4.0), 1, "{rate} readings a second");
            // splatted with a full gauge that was not fired: full through the replay
            let mut seq = s(&[91, 96, 100, 100, 100, 100]);
            seq.extend(vec![Some(100); n]);
            seq.push(None);
            seq.extend(s(&[57, 57, 57, 61, 65]));
            assert_eq!(count_uses_timed(rate, &seq, 4.0), 0, "{rate} readings a second");
            // a step that the gauge takes back, or one seen for a moment only, is no use
            let mut seq = s(&[100, 100, 100, 96, 100, 100, 100]);
            seq.push(None);
            seq.extend(s(&[57, 57]));
            assert_eq!(count_uses_timed(rate, &seq, 4.0), 0, "{rate} readings a second");
            let mut seq = s(&[100, 100, 100, 96]);
            seq.push(None);
            seq.extend(s(&[57, 57]));
            assert_eq!(count_uses_timed(rate, &seq, 4.0), 0, "{rate} readings a second");
            // a gauge that was not full cannot have been fired
            let mut seq = s(&[83, 87, 91, 91, 91]);
            seq.extend(vec![Some(87); n]);
            seq.push(None);
            seq.extend(s(&[52, 52]));
            assert_eq!(count_uses_timed(rate, &seq, 4.0), 0, "{rate} readings a second");
        }
    }

    #[test]
    fn two_splats_read_as_one_are_told_apart_by_the_icon() {
        let mut b = Battle { my_slot: Some(3), ..Default::default() };
        // the second segment is longer than any splat lasts, and the player's icon was dark twice
        b.death_segments = vec![(100.0, 107.5), (200.0, 217.8)];
        b.dead_runs_l[3] = vec![(99.9, 107.4), (199.0, 206.1), (210.5, 217.8)];
        Pipeline::split_long_splats(&mut b);
        assert_eq!(b.death_segments, vec![(100.0, 107.5), (200.0, 206.1), (210.5, 217.8)]);
        // a long segment with the icon dark once (the respawn was read late) stays one splat
        b.death_segments = vec![(300.0, 314.0)];
        b.dead_runs_l[3] = vec![(299.8, 307.6)];
        Pipeline::split_long_splats(&mut b);
        assert_eq!(b.death_segments, vec![(300.0, 314.0)]);
        // two dark runs a moment apart are one splat (the icon flickered)
        b.death_segments = vec![(400.0, 413.0)];
        b.dead_runs_l[3] = vec![(399.8, 404.0), (404.9, 408.0)];
        Pipeline::split_long_splats(&mut b);
        assert_eq!(b.death_segments, vec![(400.0, 413.0)]);
    }

    #[test]
    fn judge_and_count_helpers() {
        let unsure = |v: &[i32]| v.iter().map(|&x| (x, 0.7f32)).collect::<Vec<_>>();
        let sure = |v: &[i32]| v.iter().map(|&x| (x, 0.99f32)).collect::<Vec<_>>();
        // readings no one is sure of: the last one that repeats
        assert_eq!(Pipeline::final_judge(&unsure(&[0, 8, 30, 54, 81, 81]), 2), Some(81));
        assert_eq!(Pipeline::final_judge(&unsure(&[0, 8, 30, 54, 81, 81, 7]), 2), Some(81));
        assert_eq!(Pipeline::final_judge(&[], 2), None);
        // the count held to the end, the banner's artwork over its first digit in the last frames
        let mut v = sure(&[0, 0, 1, 4, 14, 20, 27, 33, 47, 48, 48, 66, 66, 66, 66]);
        v.extend([(6, 0.80), (6, 0.81), (6, 0.86), (6, 0.86)]);
        assert_eq!(Pipeline::final_judge(&v, 2), Some(66));
        // the roll went past the final count of a team that scored little, and stood there a moment
        assert_eq!(Pipeline::final_judge(&sure(&[0, 5, 20, 38, 38, 38, 24, 24, 24, 24, 24, 24, 24, 24]), 2), Some(24));
        // a team that scored nothing
        assert_eq!(Pipeline::final_judge(&sure(&[0, 0, 0, 0]), 2), Some(0));
        // one sure reading of the final count among unsure ones: the old rule decides
        assert_eq!(Pipeline::final_judge(&[(0, 0.99), (40, 0.6), (86, 0.99), (86, 0.7), (86, 0.7)], 2), Some(86));

        // both sides together: the roll (the same number on both sides) is no count
        let pair = |a: Option<(i32, f32)>, b: Option<(i32, f32)>| (a, b);
        let both = |v: &[i32]| v.iter().map(|&x| pair(Some((x, 0.97)), Some((x, 0.97)))).collect::<Vec<JudgePair>>();
        // the roll stood at 25 longer than the loser's count could be read: 62 to 20, the 20 cut off
        let mut v = both(&[0, 0, 1, 4, 7, 10, 14, 17, 20, 22, 24, 25, 25, 25, 25, 25, 25, 25, 25, 25]);
        v.extend((0..4).map(|_| pair(Some((62, 0.98)), None)));
        v.extend((0..5).map(|_| pair(Some((62, 0.98)), Some((0, 0.70)))));
        v.extend((0..5).map(|_| pair(Some((62, 0.95)), Some((2, 0.68)))));
        assert_eq!(Pipeline::final_judges(&v), (Some(62), None));
        // one frame showed both digits
        v.push(pair(Some((62, 0.98)), Some((20, 0.90))));
        v.push(pair(Some((62, 0.98)), Some((2, 0.69))));
        assert_eq!(Pipeline::final_judges(&v), (Some(62), Some(20)));
        // the same with the loser's count in sight
        let mut v = both(&[0, 5, 20, 38, 38, 38, 38, 38, 38, 38, 38]);
        v.extend((0..6).map(|_| pair(Some((71, 0.98)), Some((24, 0.95)))));
        assert_eq!(Pipeline::final_judges(&v), (Some(71), Some(24)));
        // the loser's count is the number the roll stopped at
        let mut v = both(&[0, 9, 25, 25, 25]);
        v.extend((0..6).map(|_| pair(Some((62, 0.98)), Some((25, 0.95)))));
        assert_eq!(Pipeline::final_judges(&v), (Some(62), Some(25)));
        // a screen cut short in the roll, and one read without a sure number: as each side alone
        assert_eq!(Pipeline::final_judges(&both(&[0, 9, 25, 25, 25])), (Some(25), Some(25)));
        let v: Vec<JudgePair> = [0, 8, 30, 54, 81, 81].iter().map(|&x| pair(Some((x, 0.7)), Some((x / 2, 0.7)))).collect();
        assert_eq!(Pipeline::final_judges(&v), (Some(81), Some(40)));
        assert_eq!(Pipeline::final_judges(&[]), (None, None));
    }
}
