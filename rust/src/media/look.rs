//! Whether the input shows the game at all. A virtual camera whose program is not running or not
//! sending (OBS Virtual Camera before 仮想カメラ開始: a still picture), a capture card without a
//! signal (black, or a still "no signal" picture), a webcam: the analysis then reads nothing,
//! battle after battle, with nothing on the pages to say why. What is wrong goes into the pages'
//! state (`State.look`), so they can say it and how to change the input.

use crate::frame::Frame;
use serde::Serialize;

/// What the pages are told: what is wrong with the picture, if anything ("dark": black; "still":
/// it does not move and no screen of the game came; "no_game": no screen of the game for minutes),
/// and for how many seconds of the input it has been so.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LookState {
    pub problem: Option<&'static str>,
    pub secs: f32,
}

/// a black picture this long
pub const DARK_SECS: f64 = 8.0;
/// a picture that does not change this long, and no screen of the game in that time
pub const STILL_SECS: f64 = 20.0;
/// no screen of the game this long (the game shows its lobby, matchmaking or a battle well within it)
pub const NO_GAME_SECS: f64 = 180.0;

const GW: usize = 16;
const GH: usize = 9;

/// The input's picture once a second: 16 x 9 block averages of its brightness.
#[derive(Default)]
pub struct Look {
    first: Option<f64>,
    last_sample: f64,
    grid: Option<[f32; GW * GH]>,
    dark_since: Option<f64>,
    still_since: Option<f64>,
    last_game: Option<f64>,
}

impl Look {
    /// A frame of the input read at `t` seconds; `game`: a screen of the game was recognised in it.
    pub fn feed(&mut self, t: f64, frame: &Frame, game: bool) -> LookState {
        // (a new input, or its clock went back: start over)
        if self.first.map_or(true, |_| t < self.last_sample - 5.0) {
            *self = Look { first: Some(t), last_sample: f64::NEG_INFINITY, ..Default::default() };
        }
        if game {
            self.last_game = Some(t);
        }
        if t - self.last_sample >= 1.0 && frame.width >= GW && frame.height >= GH {
            self.last_sample = t;
            let g = grid(frame);
            let (lo, hi, sum) = g.iter().fold((f32::MAX, f32::MIN, 0.0f32), |(lo, hi, s), &v| (lo.min(v), hi.max(v), s + v));
            let mean = sum / g.len() as f32;
            if mean < 16.0 && hi - lo < 12.0 {
                self.dark_since.get_or_insert(t);
            } else {
                self.dark_since = None;
            }
            // (a picture straight from a program does not change at all; the game, even in a menu, does)
            let moved = self.grid.map(|p| p.iter().zip(g.iter()).map(|(a, b)| (a - b).abs()).sum::<f32>() / g.len() as f32);
            match moved {
                Some(d) if d < 0.6 => {
                    self.still_since.get_or_insert(t - 1.0);
                }
                _ => self.still_since = None,
            }
            self.grid = Some(g);
        }
        self.state(t)
    }

    /// What is wrong at `t`, if anything.
    pub fn state(&self, t: f64) -> LookState {
        let first = match self.first {
            Some(f) => f,
            None => return LookState::default(),
        };
        let since_game = t - self.last_game.unwrap_or(first);
        if let Some(d) = self.dark_since.filter(|d| t - d >= DARK_SECS) {
            return LookState { problem: Some("dark"), secs: (t - d) as f32 };
        }
        if let Some(s) = self.still_since.filter(|s| t - s >= STILL_SECS && since_game >= STILL_SECS) {
            return LookState { problem: Some("still"), secs: (t - s) as f32 };
        }
        if since_game >= NO_GAME_SECS {
            return LookState { problem: Some("no_game"), secs: since_game as f32 };
        }
        LookState::default()
    }
}

/// Brightness (0-255) of 16 x 9 blocks of a BGR frame (every fourth pixel and row of each block).
fn grid(f: &Frame) -> [f32; GW * GH] {
    let mut out = [0.0f32; GW * GH];
    let (bw, bh) = (f.width / GW, f.height / GH);
    for gy in 0..GH {
        for gx in 0..GW {
            let (mut s, mut n) = (0u64, 0u64);
            for y in (gy * bh..(gy + 1) * bh).step_by(4) {
                let row = y * f.width * 3;
                for x in (gx * bw..(gx + 1) * bw).step_by(4) {
                    let i = row + x * 3;
                    let (b, g, r) = (f.data[i] as u64, f.data[i + 1] as u64, f.data[i + 2] as u64);
                    s += (r * 299 + g * 587 + b * 114) / 1000;
                    n += 1;
                }
            }
            out[gy * GW + gx] = if n > 0 { s as f32 / n as f32 } else { 0.0 };
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(v: u8) -> Frame {
        Frame::new(320, 180, vec![v; 320 * 180 * 3])
    }
    fn noisy(seed: u32) -> Frame {
        let mut x = seed.wrapping_mul(2654435761).max(1);
        let data = (0..320 * 180 * 3)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x % 256) as u8
            })
            .collect();
        Frame::new(320, 180, data)
    }

    #[test]
    fn a_black_picture_is_told_after_a_few_seconds() {
        let mut l = Look::default();
        for i in 0..7 {
            assert_eq!(l.feed(i as f64, &plain(3), false).problem, None);
        }
        assert_eq!(l.feed(9.0, &plain(3), false).problem, Some("dark"));
        // the picture comes
        assert_eq!(l.feed(10.0, &noisy(1), false).problem, None);
    }

    #[test]
    fn a_still_picture_without_the_game_is_told_a_moving_one_is_not() {
        let mut l = Look::default();
        let still = noisy(7);
        let mut last = None;
        for i in 0..=22 {
            last = l.feed(i as f64, &still, false).problem;
        }
        assert_eq!(last, Some("still"));
        let mut m = Look::default();
        for i in 0..=22 {
            last = m.feed(i as f64, &noisy(i + 1), false).problem;
        }
        assert_eq!(last, None);
        // a still menu of the game: a screen of the game was seen, so it is not "still"
        let mut g = Look::default();
        for i in 0..=22 {
            last = g.feed(i as f64, &still, i % 10 == 0).problem;
        }
        assert_eq!(last, None);
    }

    #[test]
    fn minutes_without_a_screen_of_the_game_are_told() {
        let mut l = Look::default();
        let mut last = None;
        for i in 0..=181 {
            last = l.feed(i as f64, &noisy(i + 1), false).problem;
        }
        assert_eq!(last, Some("no_game"));
        assert_eq!(l.feed(182.0, &noisy(500), true).problem, None);
    }
}
