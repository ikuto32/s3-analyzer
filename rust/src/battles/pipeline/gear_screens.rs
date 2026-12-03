//! The players' gear from the map, the death screen and the post-battle panel.

use super::*;

/// A finished battle's gear from its readings: every player's gear (`b.gear`), and on each death
/// record the splatter's gear and which opponent it was.
pub fn attach_gear(b: &mut Battle, votes: &crate::gear::GearVotes) {
    if votes.is_empty() {
        return;
    }
    let causes: Vec<(f64, Option<String>)> = b.deaths.iter().map(|d| (d.t, d.cause.as_ref().and_then(|c| c.key.clone()))).collect();
    let g = votes.result(&causes);
    for d in &mut b.deaths {
        if let Some(panel) = votes.death_gear(d.t) {
            let cause = d.cause.as_ref().and_then(|c| c.key.clone());
            d.killer = crate::gear::killer(g.enemies(), &panel, cause.as_deref()).map(|k| k as u8);
            d.killer_gear = Some(panel);
        }
    }
    b.gear = Some(g);
    // (the gear panel after a closed battle: the players get the weapons it showed and their
    // splatters, and the deaths' analysis its splatters)
    if !b.players.is_empty() {
        b.players = crate::players::build(b);
    }
    if b.finalized {
        crate::why::analyse(b);
    }
}

impl<'a> Pipeline<'a> {
    /// What splatted the player at each death so far (live: the banners' vote around each death).
    /// Asked with every gear reading (twice a second while a death screen or the map shows), for
    /// every death of the battle: each banner text is matched once (`causes`).
    pub(super) fn live_causes(&mut self) -> Vec<(f64, Option<String>)> {
        let Pipeline { current, banners, causes, .. } = self;
        let Some(b) = current.as_ref() else { return Vec::new() };
        b.events
            .iter()
            .filter(|e| e.kind == "death")
            .map(|e| {
                let texts = banners.iter().filter(|(t, _)| *t >= e.t && *t <= e.t + 9.0).map(|(_, x)| x.as_str());
                (e.t, crate::deaths::vote_with(causes, texts).0.and_then(|c| c.key))
            })
            .collect()
    }

    /// The current battle's gear from the readings so far.
    pub(super) fn refresh_gear(&mut self) {
        let causes = self.live_causes();
        let g = self.gear.result(&causes);
        if let Some(b) = self.current.as_mut() {
            b.gear = Some(g);
            let b_ref: &Battle = b;
            self.observer.on_gear(b_ref);
        }
    }

    /// The map (while a battle is on) and the gear panel after a battle: frames without the HUD.
    pub(super) fn read_gear_screens(&mut self, t: f64, frame: &Frame) {
        let Some(m) = self.det.gear_model.as_ref() else { return };
        let open = self.current.as_ref().map_or(false, |b| !b.finalized && b.t_start.is_some() && !b.result_shown());
        if open {
            if !m.map_shown(frame) {
                self.map_since = None;
                return;
            }
            let since = *self.map_since.get_or_insert(t);
            if t - since >= MAP_SETTLE - 1e-3 && t - self.last_gear_t >= GEAR_INTERVAL - 1e-3 {
                self.last_gear_t = t;
                let rows = m.read_map(frame);
                self.gear.add_map(m, &rows);
                self.refresh_gear();
            }
            return;
        }
        // the gear panel after the battle: the battle still open (its result read), or just closed
        if t - self.last_gear_t < POST_INTERVAL - 1e-3 {
            return;
        }
        let current_after = self.current.as_ref().map_or(false, |b| !b.finalized && b.result_shown());
        let recent = self.prev_gear.as_ref().map_or(false, |(i, _)| self.battles.get(*i).and_then(|b| b.t_end).map_or(false, |e| t - e < 120.0));
        if !(current_after || recent) || !m.post_shown(frame) {
            return;
        }
        self.last_gear_t = t;
        let Some(panel) = m.read_post(frame) else { return };
        if current_after {
            self.gear.add_post(m, &panel);
            self.refresh_gear();
        } else if let Some((i, votes)) = self.prev_gear.as_mut() {
            votes.add_post(m, &panel);
            if let Some(b) = self.battles.get_mut(*i) {
                let was = b.gear.clone();
                attach_gear(b, votes);
                // (the panel is read four times a second for as long as it shows: the battle
                // changed when its gear did, all that `attach_gear` writes follows from it)
                if b.gear != was {
                    self.battles_rev += 1;
                }
                let b_ref: &Battle = b;
                self.observer.on_gear(b_ref);
            }
        }
    }

    /// The splatter's gear on the death screen (a battle frame: the HUD stays on screen).
    pub(super) fn read_gear_death(&mut self, t: f64, frame: &Frame) {
        let Some(m) = self.det.gear_model.as_ref() else { return };
        let Some(since) = self.me_dead_since.filter(|_| self.me_dead) else { return };
        if t - since < DEATH_PANEL_AFTER || t - self.last_gear_t < GEAR_INTERVAL - 1e-3 || !m.death_shown(frame) {
            return;
        }
        self.last_gear_t = t;
        if let Some(panel) = m.read_death(frame) {
            self.gear.add_death(m, since, &panel);
            self.refresh_gear();
        }
    }
}
