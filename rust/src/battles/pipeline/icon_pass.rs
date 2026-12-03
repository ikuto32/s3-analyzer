//! The eight squid icons of the top bar (and the map's crosses): who is splatted, whose special is
//! ready.

use super::*;

impl<'a> Pipeline<'a> {
    /// The eight icons at the top of a battle frame (`crate::lamps`), read between the HUD readings:
    /// who is splatted, whose special is ready, who fired it and who lost it. A player who fires
    /// the moment the gauge fills glows for a frame or two, so this runs several times a second.
    pub(super) fn read_icons(&mut self, t: f64, frame: &Frame) {
        let t_start = self.current.as_ref().filter(|b| !b.finalized && !b.result_shown()).and_then(|b| b.t_start);
        let Some(t_start) = t_start else { return };
        if t - self.last_icon_t < self.icon_interval - 1e-3 {
            return;
        }
        // the map screen hides the top bar but crosses out the splatted players
        if self.det.map_open(frame) {
            let since = *self.lamp_map_since.get_or_insert(t);
            if self.lamps.ready() && t - since >= MAP_SETTLE - 1e-3 {
                self.last_icon_t = t;
                self.read_map_lamps(t, frame);
            }
            return;
        }
        self.lamp_map_since = None;
        if self.last_scene != Scene::Battle || self.dead_overlay {
            return;
        }
        // the top bar is drawn only with the battle HUD (not on a menu; the map and the respawn map,
        // which shows the map's close button too, were ruled out above)
        if !self.det.timer_visible(frame) {
            return;
        }
        self.last_icon_t = t;
        if !self.lamps.ready() {
            // the references, from the seconds after GO (every player alive and no special ready; the
            // median over the frames drops the GO splash and the scene behind the icons). Joined in
            // the middle of a battle, the frames are spread over 20 s so that a player splatted for
            // a few of them does not make the reference.
            let late = t - t_start > OPENING_AFTER + 10.0;
            if t - t_start >= OPENING_AFTER && (!late || t - self.last_opening_t >= 0.5) {
                self.last_opening_t = t;
                self.lamps.add_opening(frame);
            }
            return;
        }
        let Some(reads) = self.lamps.read(t, frame) else { return };
        // nearly every icon unlike itself at once: something covers the bar, nobody was splatted
        if reads.iter().filter(|r| r.fit < 0.5).count() >= 6 {
            return;
        }
        let mut events = Vec::new();
        for (k, r) in reads.iter().enumerate() {
            self.tracks[k].feed(k, t, r.look(), &mut events);
        }
        // the player's own icon: the one splatted when the player is
        for ev in &events {
            if let crate::lamps::LampEvent::Splat { slot, t } = ev {
                if *slot < 4 && self.me_dead_since.is_some_and(|d| (d - t).abs() <= 2.0) {
                    self.me_votes[*slot] += 1;
                }
            }
        }
        self.emit_lamp_events(events);
        self.sync_lamp_counts();
    }

    /// The map screen: the rows crossed out (splatted). The teammates' rows are placed by the
    /// player's own icon, so they wait until that is known (the opponents' rows never move); the
    /// player's own row is left to the splat label.
    pub(super) fn read_map_lamps(&mut self, t: f64, frame: &Frame) {
        let me = self.live_my_slot();
        let mut events = Vec::new();
        for row in 1..8 {
            if row < 4 && me.is_none() {
                continue;
            }
            if crate::lamps::map_cross(frame, row) >= MAP_CROSSED {
                let slot = crate::lamps::map_row_slot(row, me.unwrap_or(0));
                self.tracks[slot].feed(slot, t, crate::lamps::Look::MapSplat, &mut events);
            }
        }
        self.emit_lamp_events(events);
        self.sync_lamp_counts();
    }

    /// The player's own icon as voted so far in this battle (splats at the player's splats).
    pub(super) fn live_my_slot(&self) -> Option<usize> {
        let best = (0..4).max_by_key(|&k| self.me_votes[k])?;
        (self.me_votes[best] > 0 && (0..4).filter(|&k| self.me_votes[k] == self.me_votes[best]).count() == 1).then_some(best)
    }

    pub(super) fn sync_lamp_counts(&mut self) {
        let me = self.live_my_slot();
        // the counts so far (a splat counts from its start; close_runs writes the final ones), and
        // the player's own icon as voted so far (infer_me decides it at the end)
        if let Some(b) = self.current.as_mut() {
            use crate::lamps::LampState;
            b.icons_read = true;
            if me.is_some() {
                b.my_slot = me;
            }
            for (k, tr) in self.tracks.iter().enumerate() {
                let deaths = tr.deaths as usize + (tr.state == LampState::Splatted) as usize;
                let (d, u, l) = if k < 4 { (&mut b.slot_deaths_l, &mut b.sp_used_l, &mut b.sp_lost_l) } else { (&mut b.slot_deaths_r, &mut b.sp_used_r, &mut b.sp_lost_r) };
                d[k % 4] = deaths;
                u[k % 4] = tr.uses.len();
                l[k % 4] = tr.lost.len();
            }
        }
    }

    /// The icon pass's events as battle events, with the icon ("l2", "r0"): "splat" (a splat
    /// counted), "sp_ready", "sp_used" ("r0 held 3s"), "sp_lost". Respawns are kept as the icon's
    /// runs.
    pub(super) fn emit_lamp_events(&mut self, events: Vec<crate::lamps::LampEvent>) {
        use crate::lamps::LampEvent;
        let tag = |slot: usize| format!("{}{}", if slot < 4 { "l" } else { "r" }, slot % 4);
        for ev in events {
            match ev {
                LampEvent::Splat { slot, t } => self.emit(t, "splat", tag(slot)),
                LampEvent::Ready { slot, t } => self.emit(t, "sp_ready", tag(slot)),
                LampEvent::Used { slot, t, held } => self.emit(t, "sp_used", format!("{} held {:.0}s", tag(slot), held)),
                LampEvent::Lost { slot, t } => self.emit(t, "sp_lost", tag(slot)),
                LampEvent::Respawn { .. } => {}
            }
        }
    }
}
