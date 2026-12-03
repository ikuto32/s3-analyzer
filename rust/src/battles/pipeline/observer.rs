//! What the pipeline tells about a battle as it goes (`Observer`): the page's state, logs.

use super::*;

/// Receives live events (the pages' state, progress UI).
pub trait Observer {
    fn on_event(&mut self, _b: &Battle, _ev: &BattleEvent) {}
    fn on_reading(&mut self, _b: &Battle, _r: &HudReading) {}
    fn on_battle(&mut self, _b: &Battle) {}
    /// A finished battle got its scoreboard (read after the battle had been closed at the result).
    fn on_scoreboard(&mut self, _b: &Battle) {}
    /// The battle's gear readings changed (`b.gear`): the map was open, a death screen or the gear
    /// panel after the battle was read (the battle may be finished already).
    fn on_gear(&mut self, _b: &Battle) {}
    /// A finished battle got what the lobby's panels after it showed: its awards, the challenge.
    fn on_post_battle(&mut self, _b: &Battle) {}
    /// A battle opened by an intro (or a scoreboard-like screen) turned out to be no battle.
    fn on_discard(&mut self, _b: &Battle) {}
    fn on_position(&mut self, _b: &Battle, _p: &crate::position::types::PosSample) {}
    /// Battles of the session analysed before this pipeline started (a page loaded again takes its
    /// session up where it was): they are the session's history now.
    fn on_restore(&mut self, _battles: &[Battle]) {}
    /// An open battle taken up again (the page that read it was loaded again): its readings and
    /// events once more, in time order, as they came.
    fn on_resume(&mut self, b: &Battle) {
        let mut ev = b.events.iter().peekable();
        for r in &b.readings {
            while let Some(e) = ev.next_if(|e| e.t <= r.t) {
                self.on_event(b, e);
            }
            self.on_reading(b, r);
        }
        for e in ev {
            self.on_event(b, e);
        }
    }
    fn log(&mut self, _msg: &str) {}
}

pub struct NoopObserver;

impl Observer for NoopObserver {}

/// Fans events out to several observers (dashboard + log).
pub struct MultiObserver<'a>(pub Vec<Box<dyn Observer + 'a>>);

impl<'a> Observer for MultiObserver<'a> {
    fn on_event(&mut self, b: &Battle, ev: &BattleEvent) {
        self.0.iter_mut().for_each(|o| o.on_event(b, ev));
    }
    fn on_reading(&mut self, b: &Battle, r: &HudReading) {
        self.0.iter_mut().for_each(|o| o.on_reading(b, r));
    }
    fn on_battle(&mut self, b: &Battle) {
        self.0.iter_mut().for_each(|o| o.on_battle(b));
    }
    fn on_scoreboard(&mut self, b: &Battle) {
        self.0.iter_mut().for_each(|o| o.on_scoreboard(b));
    }
    fn on_gear(&mut self, b: &Battle) {
        self.0.iter_mut().for_each(|o| o.on_gear(b));
    }
    fn on_post_battle(&mut self, b: &Battle) {
        self.0.iter_mut().for_each(|o| o.on_post_battle(b));
    }
    fn on_discard(&mut self, b: &Battle) {
        self.0.iter_mut().for_each(|o| o.on_discard(b));
    }
    fn on_position(&mut self, b: &Battle, p: &crate::position::types::PosSample) {
        self.0.iter_mut().for_each(|o| o.on_position(b, p));
    }
    fn on_restore(&mut self, battles: &[Battle]) {
        self.0.iter_mut().for_each(|o| o.on_restore(battles));
    }
    fn log(&mut self, msg: &str) {
        self.0.iter_mut().for_each(|o| o.log(msg));
    }
}
