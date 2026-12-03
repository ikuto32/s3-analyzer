//! A battle in progress kept across a reload of the page that reads it (`LiveState`), and the
//! session's earlier battles taken up again.

use super::*;

/// What an open battle needs to go on after the page that read it was loaded again
/// (`Pipeline::live_state`, `Pipeline::resume_live`): the battle so far without its readings, and
/// the state of the readers that follow it. Times that start at minus infinity are None until set.
#[derive(Serialize, Deserialize)]
pub struct LiveState {
    pub battle: Battle,
    lobby: LobbyState,
    #[serde(default)]
    rule_inherited: bool,
    sb_readings: Vec<ScoreboardReading>,
    sb_last_t: f64,
    judge: Vec<JudgePair>,
    #[serde(default)]
    judge_pct: Vec<[f32; 2]>,
    last_battle_t: f64,
    dead_overlay: bool,
    me_dead_n: u32,
    end_dead: u32,
    me_dead: bool,
    me_dead_since: Option<f64>,
    live_deaths: usize,
    lamps: crate::lamps::Lamps,
    tracks: [crate::lamps::LampTrack; 8],
    last_opening_t: Option<f64>,
    me_votes: [u32; 4],
    lamp_map_since: Option<f64>,
    ready_since: Option<f64>,
    last_lead: Option<Side>,
    banners: Vec<(f64, String)>,
    raw_pen: (Option<i32>, Option<i32>),
    feed: crate::feed::FeedTracker,
    team_samples: Vec<[[u8; 3]; 2]>,
    gear: crate::gear::GearVotes,
    last_gear_t: Option<f64>,
    map_since: Option<f64>,
}

impl<'a> Pipeline<'a> {
    /// Take up a session analysed before (its finished battles, as an analysis file keeps them):
    /// the next battle is numbered after them, the lobby's state (X power, lobby) goes on from the
    /// last one, and the observer shows them as the session's history. For a pipeline that has
    /// not seen a battle yet.
    pub fn restore(&mut self, mut battles: Vec<Battle>) {
        if !self.battles.is_empty() || self.current.is_some() {
            return;
        }
        battles.retain(|b| b.finalized);
        for (i, b) in battles.iter_mut().enumerate() {
            b.index = i + 1;
        }
        // (as the X lobby left it: a battle of another lobby leaves the next one nothing)
        if let Some(last) = battles.last().filter(|b| !b.not_xmatch()) {
            self.lobby.x_power = last.x_power_after.or(last.x_power_before);
            self.lobby.lobby = last.lobby_guess().filter(|l| l == "xmatch");
        }
        self.observer.on_restore(&battles);
        self.battles = battles;
        self.battles_rev += 1;
    }

    /// The open battle and the state of the readers that follow it, for the browser's storage while
    /// the battle goes on (None: no battle open). The battle's readings are left out: they grow, and
    /// `live_readings` hands them over a piece at a time.
    pub fn live_state(&self) -> Option<LiveState> {
        let b = self.current.as_ref().filter(|b| !b.finalized)?;
        let fin = |t: f64| t.is_finite().then_some(t);
        Some(LiveState {
            // (a copy that never holds the readings: this is asked every few seconds of a battle)
            battle: b.without_readings(),
            lobby: self.lobby.clone(),
            rule_inherited: self.rule_inherited,
            sb_readings: self.sb_readings.clone(),
            sb_last_t: self.sb_last_t,
            judge: self.judge.clone(),
            judge_pct: self.judge_pct.clone(),
            last_battle_t: self.last_battle_t,
            dead_overlay: self.dead_overlay,
            me_dead_n: self.me_dead_n,
            end_dead: self.end_dead,
            me_dead: self.me_dead,
            me_dead_since: self.me_dead_since,
            live_deaths: self.live_deaths,
            lamps: self.lamps.clone(),
            tracks: self.tracks.clone(),
            last_opening_t: fin(self.last_opening_t),
            me_votes: self.me_votes,
            lamp_map_since: self.lamp_map_since,
            ready_since: self.ready_since,
            last_lead: self.last_lead,
            banners: self.banners.clone(),
            raw_pen: self.raw_pen,
            feed: self.feed.clone(),
            team_samples: self.team_samples.clone(),
            gear: self.gear.clone(),
            last_gear_t: fin(self.last_gear_t),
            map_since: self.map_since,
        })
    }

    /// The open battle's readings from the `from`-th on (none open: none).
    pub fn live_readings(&self, from: usize) -> &[HudReading] {
        match self.current.as_ref().filter(|b| !b.finalized) {
            Some(b) => &b.readings[from.min(b.readings.len())..],
            None => &[],
        }
    }

    /// Take up an open battle an earlier page kept (`live_state` and all its readings): after
    /// `restore`, before any frame. The battle goes on with the next frames: its splats, kills,
    /// specials, the eight icons and the kill feed where they were; the count filters and the
    /// special gauge are fed its readings again. The observers hear its readings and events once
    /// more (the page's flow, splat log, players and evaluation as they were). False when a
    /// battle is open already.
    pub fn resume_live(&mut self, st: LiveState, readings: Vec<HudReading>) -> bool {
        if self.current.as_ref().map_or(false, |b| !b.finalized) {
            return false;
        }
        let mut b = st.battle;
        b.readings = readings;
        b.index = self.battles.len() + 1;
        self.reset_battle_state();
        for r in &b.readings {
            self.track_l.update_at(r.t, r.count_l_raw);
            self.track_r.update_at(r.t, r.count_r_raw);
            if let Some(p) = r.special_pct {
                self.special.feed(r.t, p);
            }
        }
        // (no closed battle waits for its X power while a battle is open: `new_battle`)
        self.pending_after = None;
        self.xp_delta_seen = false;
        self.lobby = st.lobby;
        self.rule_inherited = st.rule_inherited;
        self.sb_readings = st.sb_readings;
        self.sb_last_t = st.sb_last_t;
        self.judge = st.judge;
        self.judge_pct = st.judge_pct;
        self.last_battle_t = st.last_battle_t;
        self.dead_overlay = st.dead_overlay;
        self.me_dead_n = st.me_dead_n;
        self.end_dead = st.end_dead;
        self.me_dead = st.me_dead;
        self.me_dead_since = st.me_dead_since;
        self.live_deaths = st.live_deaths;
        self.lamps = st.lamps;
        self.tracks = st.tracks;
        self.last_opening_t = st.last_opening_t.unwrap_or(f64::NEG_INFINITY);
        self.me_votes = st.me_votes;
        self.lamp_map_since = st.lamp_map_since;
        self.ready_since = st.ready_since;
        self.last_lead = st.last_lead;
        self.banners = st.banners;
        self.raw_pen = st.raw_pen;
        self.feed = st.feed;
        self.team_samples = st.team_samples;
        self.gear = st.gear;
        self.last_gear_t = st.last_gear_t.unwrap_or(f64::NEG_INFINITY);
        self.map_since = st.map_since;
        self.resumed_from = b.readings.last().map(|r| r.t).or(b.t_end);
        self.current = Some(b);
        let b = self.current.clone().unwrap_or_default();
        self.observer.on_resume(&b);
        true
    }
}
