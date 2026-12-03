//! What the readers find on a frame: the screen (`Scene`), the HUD's reading of a battle frame
//! (`HudReading`, `BattleFrame`), the kill feed's lines, the lobby's numbers.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scene {
    Battle,
    DeadMap,
    ResultBanner,
    Judge,
    Scoreboard,
    Intro,
    Lobby,
    Matchmaking,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Our,
    Their,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Win,
    Lose,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Win => "win",
            Outcome::Lose => "lose",
        }
    }
}

/// Everything read from one in-battle frame.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HudReading {
    pub t: f64,
    pub timer: Option<u32>,
    pub count_l: Option<i32>,
    pub count_r: Option<i32>,
    pub penalty_l: Option<i32>,
    pub penalty_r: Option<i32>,
    /// alive per player icon (own team, other team), from the pipeline's icon pass
    pub alive_l: [bool; 4],
    pub alive_r: [bool; 4],
    pub lead: Option<Side>,
    pub special: f64,
    pub special_ready: bool,
    pub special_white: f64,
    pub clock: Option<NaiveDateTime>,
    /// special gauge fill in percent (None: the gauge is not on screen)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub special_pct: Option<u8>,
    /// count values as read, before the timeline filter (count_l/count_r are filtered)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count_l_raw: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count_r_raw: Option<i32>,
    /// first line of the death banner ("〇〇で") while it is on screen
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub death_text: Option<String>,
    /// overtime: the timer box reads 延長中! (the timer is then reported as 0)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub overtime: bool,
    /// overtime gauge: the 延長中! box is filled with the colour of the team keeping overtime alive
    /// (the trailing team while it holds the objective) and drains from the top while it does not:
    /// which team, and how full (0-1)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ot_side: Option<Side>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ot_fill: Option<f32>,
    /// per player icon 1 while the player's special is ready (the icon glows) and 0 otherwise, own
    /// team then enemy team (all 0 without the icon reader)
    #[serde(default, skip_serializing_if = "all_zero")]
    pub sp_ready_l: [f32; 4],
    #[serde(default, skip_serializing_if = "all_zero")]
    pub sp_ready_r: [f32; 4],
    /// the teams' ink colours (BGR) measured on the icons
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_l: Option<[u8; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_r: Option<[u8; 3]>,
    /// the damage overlay at the screen's edges (0-100, `crate::effects::hurt`): the player is hit
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hurt: Option<u8>,
    /// the low-ink warning 「インク不足！」 (0-100, `crate::effects::low_ink`), kept from 40 on
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low_ink: Option<u8>,
    /// the 「やられた!」 signal the player sent, on the player's own screen while splatted (0-100,
    /// `crate::effects::ouch_signal`), read only while the player is splatted and kept from 40 on
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ouch: Option<u8>,
}

pub(super) fn all_zero(v: &[f32; 4]) -> bool {
    v.iter().all(|x| *x == 0.0)
}

impl HudReading {
    pub fn alive_count_l(&self) -> usize {
        self.alive_l.iter().filter(|&&a| a).count()
    }
    pub fn alive_count_r(&self) -> usize {
        self.alive_r.iter().filter(|&&a| a).count()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeedKind {
    Kill,
    Other,
}

#[derive(Clone, Debug)]
pub struct FeedEntry {
    pub row: usize,
    /// whether the text was read as a kill line ("...をたおした！"); every bar of the feed is one,
    /// this only says the reader made its ending out (and so the name before it)
    pub kind: FeedKind,
    /// the text as read ("" when nothing came out)
    pub text: String,
    /// the reader's confidence in `text`
    pub score: f32,
    /// what the bar's name looks like (`feed::FeedSig`): the bar is followed by this
    pub sig: Option<crate::feed::FeedSig>,
}

/// Result of reading one battle frame in a single OCR batch.
#[derive(Clone, Debug)]
pub struct BattleFrame {
    pub hud: HudReading,
    pub dead: Option<bool>,
    pub feed: Vec<FeedEntry>,
    /// the "のこり" labels found (debugging / calibration)
    pub labels: Vec<crate::counts::LabelHit>,
}

/// What the pipeline knows about the battle when a frame is read.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameContext<'a> {
    /// rule key (decides where the counts are drawn)
    pub rule: Option<&'a str>,
    /// the player is splatted: look for the death banner
    pub dead: bool,
    /// the teams' ink colours (BGR) read so far in this battle (steadier than one frame's)
    pub teams: Option<[[u8; 3]; 2]>,
}

#[derive(Clone, Debug, Default)]
pub struct LobbyInfo {
    pub x_power: Option<f64>,
    /// the number came from the post-battle result panel (not the lobby's own display)
    pub from_result_panel: bool,
    pub x_delta: Option<f64>,
    pub rule: Option<String>,
    pub stages: Vec<String>,
    pub lobby: Option<String>,
}
