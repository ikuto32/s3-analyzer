//! Screen layout of the Splatoon 3 HUD and result screens in a 1280x720 reference frame.
//! Every rectangle is scaled to the actual capture size by [`Screen`].

use crate::frame::{Frame, Rect};

pub const REF_W: f64 = 1280.0;
pub const REF_H: f64 = 720.0;

/// One player row on the result scoreboard.
#[derive(Clone, Copy, Debug)]
pub struct ScoreRow {
    pub y: i32,
    pub arrow: Rect,
    pub icon: Rect,
    pub name: Rect,
    pub inked: Rect,
    pub kill: Rect,
    pub death: Rect,
    pub special: Rect,
}

impl ScoreRow {
    pub const fn at(y: i32) -> Self {
        ScoreRow {
            y,
            arrow: Rect::new(618, y - 18, 668, y + 18),
            icon: Rect::new(696, y - 20, 744, y + 20),
            name: Rect::new(745, y - 17, 885, y + 17),
            inked: Rect::new(880, y - 17, 960, y + 17),
            kill: Rect::new(968, y - 19, 1014, y + 19),
            death: Rect::new(1016, y - 19, 1060, y + 19),
            special: Rect::new(1058, y - 19, 1104, y + 19),
        }
    }
}

/// All regions, in reference coordinates. Measured on a 1280x720 Japanese-UI capture.
#[derive(Clone, Debug)]
pub struct Layout {
    pub timer: Rect,
    pub count_l: Rect,
    pub count_r: Rect,
    pub penalty_l: Rect,
    pub penalty_r: Rect,
    pub lead_l: Rect,
    pub lead_r: Rect,
    pub icon_centers_l: [i32; 4],
    pub icon_centers_r: [i32; 4],
    pub icon_y: (i32, i32),
    pub icon_half_w: i32,
    pub gauge_center: (f64, f64),
    pub gauge_r_in: f64,
    pub gauge_r_out: f64,
    pub gauge_badge: (f64, f64, f64),
    pub clock_date: Rect,
    pub clock_time: Rect,
    pub camon_label: Rect,
    pub feed_rows: [Rect; 2],
    /// the splat icons at the left of each feed bar (a white icon on the dark bar)
    pub feed_icons: [Rect; 2],
    pub map_close: Rect,
    pub respawn_label: Rect,
    pub result_banner: Rect,
    pub judge_band: Rect,
    pub judge_our: Rect,
    pub judge_their: Rect,
    pub sb_lobby: Rect,
    pub sb_rule_stage: Rect,
    pub sb_count_line: Rect,
    pub sb_top_label: Rect,
    pub sb_bottom_label: Rect,
    pub sb_panel: Rect,
    pub rows_top: [ScoreRow; 4],
    pub rows_bottom: [ScoreRow; 4],
    pub intro_rule: Rect,
    pub intro_objective: Rect,
    pub intro_stage: Rect,
    pub lobby_xpower: Rect,
    pub result_xpower: Rect,
    pub result_xdelta: Rect,
    pub lobby_rule: Rect,
    pub lobby_stage1: Rect,
    pub lobby_stage2: Rect,
    pub matchmaking: Rect,
    /// the lobby's own-result panel after a battle: the "ゲットした表彰" heading (white on the dark
    /// panel) and the text of its award bars (dark letters on white bars, one below and right of
    /// the other), drawn larger the fewer they are: three, two or one
    pub awards_label: Rect,
    /// the panel's header: the lobby's full name ("バンカラマッチ(チャレンジ)" reaches x 677; the
    /// scoreboard's `sb_lobby` box ends at 612)
    pub own_lobby: Rect,
    pub award_bars: [Rect; 3],
    pub award_bars2: [Rect; 2],
    pub award_bar1: Rect,
    /// where the first bar of three, two or one ends on the right: white just inside its end,
    /// the dark panel just outside it (the larger bars of fewer awards end further right)
    pub award_ends: [(Rect, Rect); 3],
    /// the challenge panel shown in the lobby after a battle of an X Match or Anarchy (Series)
    /// challenge: the dark panel, its "WIN LOSE" labels, the row of win circles (a yellow WIN
    /// splat each won battle) and the row of loss marks (orange squids, grey with an X each lost
    /// battle)
    pub challenge_panel: Rect,
    pub challenge_labels: Rect,
    pub challenge_wins: Rect,
    pub challenge_losses: Rect,
    /// the panel that ends a challenge: its dark upper part (the final score) and the grid of the
    /// challenge's battles under it (cells of WIN / LOSE, three to a row, one or two rows)
    pub challenge_done_top: Rect,
    pub challenge_cells: Rect,
    /// the lobby's money and rank panel after a battle: the orange "おカネ" label and its dark box,
    /// the money (white digits, rolling from the old sum to the new one), the green "ランク" label
    /// and the rank (white digits)
    pub cash_label: Rect,
    pub cash_box: Rect,
    /// the yellow coin before the money
    pub cash_coin: Rect,
    pub cash: Rect,
    pub level_label: Rect,
    pub level: Rect,
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            timer: Rect::new(590, 32, 690, 72),
            count_l: Rect::new(540, 106, 602, 139),
            count_r: Rect::new(690, 106, 752, 139),
            // wide enough that the last digit of "+29" is not cut at the edge
            penalty_l: Rect::new(530, 145, 610, 172),
            penalty_r: Rect::new(660, 145, 750, 172),
            lead_l: Rect::new(250, 30, 340, 65),
            lead_r: Rect::new(940, 30, 1030, 65),
            icon_centers_l: [375, 435, 497, 557],
            icon_centers_r: [717, 780, 843, 903],
            icon_y: (30, 75),
            icon_half_w: 20,
            gauge_center: (1187.0, 78.0),
            gauge_r_in: 34.0,
            gauge_r_out: 50.0,
            gauge_badge: (1150.0, 35.0, 19.0),
            clock_date: Rect::new(1170, 672, 1275, 694),
            clock_time: Rect::new(1170, 694, 1275, 716),
            camon_label: Rect::new(28, 596, 112, 630),
            // the name and "をたおした!" (the splat icons at the row's left, x 467-508, are not text)
            feed_rows: [Rect::new(509, 617, 810, 653), Rect::new(509, 660, 810, 697)],
            feed_icons: [Rect::new(467, 617, 509, 653), Rect::new(467, 660, 509, 697)],
            map_close: Rect::new(40, 24, 110, 90),
            respawn_label: Rect::new(1020, 640, 1160, 685),
            result_banner: Rect::new(0, 30, 260, 110),
            judge_band: Rect::new(0, 570, 1280, 680),
            // "NNカウント" is centred on each half: "100カウント" needs ~360 px
            judge_our: Rect::new(60, 575, 470, 635),
            judge_their: Rect::new(860, 575, 1270, 635),
            sb_lobby: Rect::new(550, 25, 612, 52),
            sb_rule_stage: Rect::new(548, 58, 790, 88),
            sb_count_line: Rect::new(615, 160, 1145, 192),
            sb_top_label: Rect::new(625, 215, 760, 250),
            sb_bottom_label: Rect::new(625, 452, 760, 488),
            sb_panel: Rect::new(520, 10, 1240, 690),
            rows_top: [ScoreRow::at(278), ScoreRow::at(322), ScoreRow::at(365), ScoreRow::at(409)],
            rows_bottom: [ScoreRow::at(514), ScoreRow::at(557), ScoreRow::at(601), ScoreRow::at(645)],
            intro_rule: Rect::new(540, 250, 740, 420),
            intro_objective: Rect::new(440, 445, 840, 490),
            intro_stage: Rect::new(1000, 650, 1270, 705),
            // the number after "Xパワー:" reaches x 1268 (1260 cut its last digit)
            lobby_xpower: Rect::new(1040, 130, 1275, 170),
            result_xpower: Rect::new(480, 450, 800, 520),
            result_xdelta: Rect::new(825, 365, 915, 415),
            lobby_rule: Rect::new(905, 400, 1100, 440),
            lobby_stage1: Rect::new(1010, 505, 1200, 545),
            lobby_stage2: Rect::new(1010, 570, 1200, 610),
            matchmaking: Rect::new(30, 35, 330, 65),
            // measured on 720p recordings of 2026-01-12 (a won and a lost X Match battle)
            awards_label: Rect::new(574, 252, 682, 279),
            own_lobby: Rect::new(550, 26, 692, 54),
            award_bars: [Rect::new(662, 311, 880, 343), Rect::new(781, 356, 999, 388), Rect::new(900, 402, 1118, 434)],
            award_bars2: [Rect::new(696, 324, 955, 360), Rect::new(838, 381, 1097, 417)],
            award_bar1: Rect::new(765, 343, 1040, 382),
            award_ends: [
                (Rect::new(866, 318, 882, 334), Rect::new(900, 318, 916, 334)),
                (Rect::new(930, 346, 950, 358), Rect::new(978, 346, 994, 358)),
                (Rect::new(1022, 350, 1036, 366), Rect::new(1068, 350, 1084, 366)),
            ],
            challenge_panel: Rect::new(360, 165, 920, 545),
            challenge_labels: Rect::new(560, 232, 725, 258),
            challenge_wins: Rect::new(360, 340, 920, 428),
            challenge_losses: Rect::new(360, 430, 920, 490),
            challenge_done_top: Rect::new(360, 165, 920, 280),
            challenge_cells: Rect::new(435, 283, 845, 350),
            cash_label: Rect::new(728, 46, 812, 78),
            cash_box: Rect::new(700, 28, 1140, 96),
            cash_coin: Rect::new(893, 44, 935, 82),
            cash: Rect::new(935, 42, 1095, 82),
            level_label: Rect::new(562, 268, 636, 298),
            level: Rect::new(780, 285, 885, 332),
        }
    }
}

impl Layout {
    /// Every region with a name (calibration dumps / debug overlays).
    pub fn named_boxes(&self) -> Vec<(String, Rect)> {
        let mut v: Vec<(String, Rect)> = [
            ("timer", self.timer),
            ("count_l", self.count_l),
            ("count_r", self.count_r),
            ("penalty_l", self.penalty_l),
            ("penalty_r", self.penalty_r),
            ("lead_l", self.lead_l),
            ("lead_r", self.lead_r),
            ("clock_date", self.clock_date),
            ("clock_time", self.clock_time),
            ("camon_label", self.camon_label),
            ("feed_row0", self.feed_rows[0]),
            ("feed_row1", self.feed_rows[1]),
            ("feed_icon0", self.feed_icons[0]),
            ("feed_icon1", self.feed_icons[1]),
            ("map_close", self.map_close),
            ("respawn_label", self.respawn_label),
            ("result_banner", self.result_banner),
            ("judge_band", self.judge_band),
            ("judge_our", self.judge_our),
            ("judge_their", self.judge_their),
            ("sb_lobby", self.sb_lobby),
            ("sb_rule_stage", self.sb_rule_stage),
            ("sb_count_line", self.sb_count_line),
            ("sb_top_label", self.sb_top_label),
            ("sb_bottom_label", self.sb_bottom_label),
            ("sb_panel", self.sb_panel),
            ("intro_rule", self.intro_rule),
            ("intro_objective", self.intro_objective),
            ("intro_stage", self.intro_stage),
            ("lobby_xpower", self.lobby_xpower),
            ("result_xpower", self.result_xpower),
            ("result_xdelta", self.result_xdelta),
            ("lobby_rule", self.lobby_rule),
            ("lobby_stage1", self.lobby_stage1),
            ("lobby_stage2", self.lobby_stage2),
            ("matchmaking", self.matchmaking),
            ("awards_label", self.awards_label),
            ("own_lobby", self.own_lobby),
            ("award_bar0", self.award_bars[0]),
            ("award_bar1", self.award_bars[1]),
            ("award_bar2", self.award_bars[2]),
            ("award_bars2_0", self.award_bars2[0]),
            ("award_bars2_1", self.award_bars2[1]),
            ("award_bar1", self.award_bar1),
            ("challenge_panel", self.challenge_panel),
            ("challenge_labels", self.challenge_labels),
            ("challenge_wins", self.challenge_wins),
            ("challenge_losses", self.challenge_losses),
            ("challenge_done_top", self.challenge_done_top),
            ("challenge_cells", self.challenge_cells),
            ("cash_label", self.cash_label),
            ("cash_box", self.cash_box),
            ("cash", self.cash),
            ("level_label", self.level_label),
            ("level", self.level),
        ]
        .into_iter()
        .map(|(n, r)| (n.to_string(), r))
        .collect();
        let (l, r) = self.icon_boxes();
        for i in 0..4 {
            v.push((format!("icon_l{i}"), l[i]));
            v.push((format!("icon_r{i}"), r[i]));
        }
        let (cx, cy) = self.gauge_center;
        let ro = self.gauge_r_out as i32;
        v.push(("gauge".into(), Rect::new(cx as i32 - ro, cy as i32 - ro, cx as i32 + ro, cy as i32 + ro)));
        for (rows, tag) in [(&self.rows_top, "top"), (&self.rows_bottom, "bottom")] {
            for (i, row) in rows.iter().enumerate() {
                for (name, rect) in [("arrow", row.arrow), ("icon", row.icon), ("name", row.name), ("inked", row.inked), ("kill", row.kill), ("death", row.death), ("special", row.special)] {
                    v.push((format!("sb_{tag}{}_{name}", i + 1), rect));
                }
                // the two digit cells of each stat (see ScoreboardParser)
                for (name, rect) in [("kill", row.kill), ("death", row.death), ("special", row.special)] {
                    let mid = (rect.x1 + 12 + rect.x2) / 2;
                    v.push((format!("sb_{tag}{}_{name}_h0", i + 1), Rect::new(rect.x1 + 16, row.y + 1, mid + 1, rect.y2)));
                    v.push((format!("sb_{tag}{}_{name}_h1", i + 1), Rect::new(mid - 1, row.y + 1, rect.x2, rect.y2)));
                }
            }
        }
        v
    }

    pub fn icon_boxes(&self) -> ([Rect; 4], [Rect; 4]) {
        let (y1, y2) = self.icon_y;
        let mk = |c: i32| Rect::new(c - self.icon_half_w, y1, c + self.icon_half_w, y2);
        (
            [mk(self.icon_centers_l[0]), mk(self.icon_centers_l[1]), mk(self.icon_centers_l[2]), mk(self.icon_centers_l[3])],
            [mk(self.icon_centers_r[0]), mk(self.icon_centers_r[1]), mk(self.icon_centers_r[2]), mk(self.icon_centers_r[3])],
        )
    }
}

/// A frame's size against the layout's (1280x720): scales the layout's rectangles to the frame.
#[derive(Clone, Debug)]
pub struct Screen {
    pub sx: f64,
    pub sy: f64,
}

impl Screen {
    pub fn new(width: usize, height: usize) -> Self {
        Screen { sx: width as f64 / REF_W, sy: height as f64 / REF_H }
    }

    pub fn rect(&self, r: Rect) -> Rect {
        r.scaled(self.sx, self.sy)
    }

    pub fn crop(&self, frame: &Frame, r: Rect) -> Frame {
        frame.crop(self.rect(r))
    }

    /// Crop with an x offset applied in reference coordinates (used to skip the "x" of "x05").
    pub fn crop_offset(&self, frame: &Frame, r: Rect, dx: i32) -> Frame {
        frame.crop(Rect::new(r.x1 + dx, r.y1, r.x2, r.y2).scaled(self.sx, self.sy))
    }
}
