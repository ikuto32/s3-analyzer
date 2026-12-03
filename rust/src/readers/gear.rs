//! Gear on the battle screens, read from the icons:
//!
//! - the in-battle map (X button): every player's weapon, sub, special and the main abilities of the
//!   three gear pieces. The player's own name tag is at the bottom left, the allies' tags at the
//!   d-pad places (up, left, right), the opponents in the panel at the top right (top to bottom).
//!   A splatted player's tag or panel row is crossed out in the team's colour.
//! - the screen after being splatted ("〇〇で やられた!"): the splatter's whole gear, main and sub
//!   abilities of each piece, at the bottom left. Sub abilities show only here.
//! - the panel after the battle (money, catalog level, rank, gear): the player's own gear.
//!
//! Icons are matched against the mean features of crops labelled by the player's stat.ink battles
//! (`tools/gear_gt.py` cuts them, `s3 gear train` learns `data/models/hud/gear_icons.json`), as the
//! scoreboard's icons are (`crate::sb_icons`): weapons, subs and specials without colour (they are
//! drawn in the team's ink colour), abilities with their own fixed colours. A weapon's score adds its
//! sub's and special's; a piece's main ability is one that piece can have. Readings of a battle are
//! voted per player.
//!
//! Coordinates are in the 1280x720 reference frame.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::frame::{Frame, Rect};
pub use crate::refdata::{ability_index, ABILITIES, ABILITY_NAMES, N_AB};
use crate::sb_icons::IconClass;

// ------------------------------------------------------------------------------ abilities

/// The gear piece (0 headgear, 1 clothing, 2 shoes) an ability can only be the main ability of;
/// None for the abilities any piece can have, as main or sub.
pub fn main_only_piece(key: &str) -> Option<usize> {
    match key {
        "opening_gambit" | "last_ditch_effort" | "tenacity" | "comeback" => Some(0),
        "ninja_squid" | "haunt" | "thermal_ink" | "respawn_punisher" | "ability_doubler" => Some(1),
        "stealth_jump" | "object_shredder" | "drop_roller" => Some(2),
        _ => None,
    }
}

/// An ability's name in the display language (`crate::lang`).
pub fn ability_name(key: &str) -> String {
    match ability_index(key) {
        Some(i) => {
            let (ja, en, _) = ABILITY_NAMES[i];
            match crate::lang::lang().as_str() {
                "ja" => ja.to_string(),
                "en" => en.to_string(),
                _ => crate::lang::template(&format!("name.ability.{key}")).unwrap_or_else(|| en.to_string()),
            }
        }
        None => key.to_string(),
    }
}

/// The icon of an ability, a sub or a special under the data folder's `assets/` (Leanny/splat3).
pub fn icon_file(kind: &str, key: &str) -> Option<String> {
    match kind {
        "ability" => ability_index(key).map(|i| format!("assets/skill/{}", ABILITY_NAMES[i].2)),
        "sub" => SUB_ICONS.iter().find(|(k, _)| *k == key).map(|(_, f)| format!("assets/subspe/Wsb_{f}00.png")),
        "special" => SPECIAL_ICONS.iter().find(|(k, _)| *k == key).map(|(_, f)| format!("assets/subspe/Wsp_{f}00.png")),
        "weapon" => crate::icons::weapon_icon_file(key),
        _ => None,
    }
}

/// stat.ink sub keys -> Leanny/splat3 icon names (`assets/subspe/Wsb_<name>00.png`).
pub const SUB_ICONS: [(&str, &str); 14] = [
    ("splashbomb", "Bomb_Splash"),
    ("kyubanbomb", "Bomb_Suction"),
    ("quickbomb", "Bomb_Quick"),
    ("curlingbomb", "Bomb_Curling"),
    ("robotbomb", "Bomb_Robot"),
    ("trap", "Trap"),
    ("sprinkler", "Sprinkler"),
    ("poisonmist", "PoisonMist"),
    ("pointsensor", "PointSensor"),
    ("splashshield", "Shield"),
    ("tansanbomb", "Bomb_Fizzy"),
    ("torpedo", "Bomb_Torpedo"),
    ("linemarker", "LineMarker"),
    ("jumpbeacon", "Beacon"),
];

/// stat.ink special keys -> Leanny/splat3 icon names (`assets/subspe/Wsp_<name>00.png`).
pub const SPECIAL_ICONS: [(&str, &str); 19] = [
    ("ultrashot", "SpUltraShot"),
    ("greatbarrier", "SpGreatBarrier"),
    ("shokuwander", "SpSuperHook"),
    ("missile", "SpMultiMissile"),
    ("amefurashi", "SpInkStorm"),
    ("nicedama", "SpNiceBall"),
    ("hopsonar", "SpShockSonar"),
    ("kyuinki", "SpBlower"),
    ("megaphone51", "SpMicroLaser"),
    ("jetpack", "SpJetpack"),
    ("ultrahanko", "SpUltraStamp"),
    ("kanitank", "SpChariot"),
    ("sameride", "SpSkewer"),
    ("tripletornado", "SpTripleTornado"),
    ("energystand", "SpEnergyStand"),
    ("decoy", "SpFirework"),
    ("ultra_chakuchi", "SpSuperLanding"),
    ("suminagasheet", "SpChimney"),
    ("teioika", "SpCastle"),
];

/// The sub and special of a weapon (stat.ink keys).
pub fn kit_of(weapon: &str) -> (Option<&'static str>, Option<&'static str>) {
    match crate::refdata::get("weapon", weapon) {
        Some(w) => (w.sub.as_ref().map(|s| s.key.as_str()), w.special.as_ref().map(|s| s.key.as_str())),
        None => (None, None),
    }
}

// ------------------------------------------------------------------------------ layout

/// The first ability disc's centre of each map row: the player's own tag, the allies' tags (d-pad
/// up, left, right), the opponents' panel rows (top to bottom).
pub const MAP_ROWS: [(f32, f32); 8] = [(212.0, 676.0), (710.0, 75.0), (260.0, 375.0), (1158.0, 375.0), (1152.0, 55.0), (1152.0, 99.0), (1152.0, 142.0), (1152.0, 186.0)];

/// Icon centres relative to a row's first ability disc: weapon, sub, special, abilities 1-3. The
/// name tags (rows 0-3) and the opponents' panel (rows 4-7) are spaced a little differently.
pub const TAG_ICONS: [(f32, f32); 6] = [(-105.0, 0.0), (-69.0, 0.0), (-42.0, 0.0), (0.0, 0.0), (32.0, 0.0), (64.0, 0.0)];
pub const PANEL_ICONS: [(f32, f32); 6] = [(-105.0, 0.0), (-70.0, 0.0), (-43.0, 0.0), (0.0, 0.0), (32.5, 0.0), (64.5, 0.0)];

pub fn map_icons(row: usize) -> &'static [(f32, f32); 6] {
    if row < 4 {
        &TAG_ICONS
    } else {
        &PANEL_ICONS
    }
}

/// The death screen's gear panel: main ability and three sub abilities of each piece
/// (headgear, clothing, shoes top to bottom).
pub const DEATH_ROWS_Y: [f32; 3] = [462.0, 523.0, 585.0];
pub const DEATH_MAIN_X: f32 = 340.0;
pub const DEATH_SUB_X: [f32; 3] = [383.0, 416.0, 449.0];

/// The gear panel after the battle: per card (headgear, clothing, shoes) the main ability and the
/// three sub abilities (centre x, y; the cards are drawn slightly tilted).
pub const POST_DISCS: [[(f32, f32); 4]; 3] = [
    [(700.0, 522.0), (739.0, 521.0), (771.0, 522.0), (802.0, 522.0)],
    [(886.0, 520.0), (925.0, 518.0), (956.0, 518.0), (988.0, 517.0)],
    [(1070.0, 517.0), (1108.0, 517.0), (1140.0, 517.0), (1172.0, 517.0)],
];

/// Where the icon `k` (0 weapon, 1 sub, 2 special, 3-5 abilities) of map row `row` is centred.
pub fn map_icon_centre(row: usize, k: usize) -> (f32, f32) {
    let (ax, ay) = MAP_ROWS[row];
    let (dx, dy) = map_icons(row)[k];
    (ax + dx, ay + dy)
}

/// Where piece `p`'s ability `k` (0 main, 1-3 subs) of the death panel is centred.
pub fn death_icon_centre(p: usize, k: usize) -> (f32, f32) {
    (if k == 0 { DEATH_MAIN_X } else { DEATH_SUB_X[k - 1] }, DEATH_ROWS_Y[p])
}

pub fn post_icon_centre(p: usize, k: usize) -> (f32, f32) {
    POST_DISCS[p][k]
}

// ------------------------------------------------------------------------------ features

/// How a crop is described.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feat {
    /// the brightest and the darkest channel: no colour (team-ink parts change colour per battle)
    MaxMin,
    /// the three colour channels (ability icons keep their own colours)
    Rgb,
}

impl Feat {
    pub fn parts(self) -> usize {
        match self {
            Feat::MaxMin => 2,
            Feat::Rgb => 3,
        }
    }
}

/// Features of a crop resized to `w` x `h` reference pixels, pooled `pool` x `pool`: each channel
/// (part) centred and scaled to unit length.
pub fn features(c: &Frame, w: usize, h: usize, feat: Feat, pool: usize) -> Vec<f32> {
    let c = if c.width == w && c.height == h { std::borrow::Cow::Borrowed(c) } else { std::borrow::Cow::Owned(c.resize(w, h)) };
    let pool = pool.max(1);
    let (pw, ph) = (w / pool, h / pool);
    let n = pw * ph;
    let parts = feat.parts();
    let mut v = vec![0f32; n * parts];
    for y in 0..ph * pool {
        for x in 0..pw * pool {
            let p = c.px(x, y);
            let i = (y / pool) * pw + x / pool;
            match feat {
                Feat::MaxMin => {
                    v[i] += p[0].max(p[1]).max(p[2]) as f32;
                    v[n + i] += p[0].min(p[1]).min(p[2]) as f32;
                }
                Feat::Rgb => {
                    v[i] += p[0] as f32;
                    v[n + i] += p[1] as f32;
                    v[2 * n + i] += p[2] as f32;
                }
            }
        }
    }
    for k in 0..parts {
        unit(&mut v[k * n..(k + 1) * n]);
    }
    v
}

fn unit(v: &mut [f32]) {
    let m = v.iter().sum::<f32>() / v.len().max(1) as f32;
    for x in v.iter_mut() {
        *x -= m;
    }
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
    for x in v.iter_mut() {
        *x /= n;
    }
}

/// Similarity of two feature vectors of `parts` unit parts (-1..1).
pub fn sim(a: &[f32], b: &[f32], parts: usize) -> f32 {
    let mut acc = [0f32; 8];
    let n8 = a.len().min(b.len()) / 8 * 8;
    for i in (0..n8).step_by(8) {
        for k in 0..8 {
            acc[k] += a[i + k] * b[i + k];
        }
    }
    let mut s: f32 = acc.iter().sum();
    for i in n8..a.len().min(b.len()) {
        s += a[i] * b[i];
    }
    s / parts.max(1) as f32
}

// ------------------------------------------------------------------------------ the model

/// One kind of icon on one screen: the crop size, the description, the classes.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IconSet {
    pub w: usize,
    pub h: usize,
    pub feat: Feat,
    pub pool: usize,
    pub classes: Vec<IconClass>,
    /// a reading counts when its score reaches `min_score` and leads the runner-up by `min_margin`
    pub min_score: f32,
    pub min_margin: f32,
}

impl IconSet {
    /// Features of the crop centred at reference (cx, cy) moved by (dx, dy) reference pixels.
    pub fn features_at(&self, frame: &Frame, sx: f64, sy: f64, cx: f32, cy: f32, dx: i32, dy: i32) -> Option<Vec<f32>> {
        let x1 = (cx - self.w as f32 / 2.0).round() as i32 + dx;
        let y1 = (cy - self.h as f32 / 2.0).round() as i32 + dy;
        let r = Rect::new(x1, y1, x1 + self.w as i32, y1 + self.h as i32);
        let c = frame.crop(r.scaled(sx, sy));
        if c.is_empty() || c.width * 2 < (self.w as f64 * sx) as usize || c.height * 2 < (self.h as f64 * sy) as usize {
            return None;
        }
        Some(features(&c, self.w, self.h, self.feat, self.pool))
    }

    /// Similarity to every class of the crop centred at (cx, cy), the best over shifts of up to
    /// `shift` reference pixels (the screens stop a pixel off now and then).
    pub fn sims_at(&self, frame: &Frame, sx: f64, sy: f64, cx: f32, cy: f32, shift: i32) -> Vec<f32> {
        let mut best = vec![f32::MIN; self.classes.len()];
        for dy in -shift..=shift {
            for dx in -shift..=shift {
                let Some(f) = self.features_at(frame, sx, sy, cx, cy, dx, dy) else { continue };
                for (k, c) in self.classes.iter().enumerate() {
                    best[k] = best[k].max(sim(&f, &c.f, self.feat.parts()));
                }
            }
        }
        best
    }

    pub fn index(&self, key: &str) -> Option<usize> {
        self.classes.iter().position(|c| c.key == key)
    }

    /// The features of the crop centred at (cx, cy) at the shift (up to `shift`) where class `k`
    /// scores best.
    pub fn best_features_at(&self, frame: &Frame, sx: f64, sy: f64, cx: f32, cy: f32, shift: i32, k: usize) -> Option<Vec<f32>> {
        let mut best: Option<(f32, Vec<f32>)> = None;
        for dy in -shift..=shift {
            for dx in -shift..=shift {
                let Some(f) = self.features_at(frame, sx, sy, cx, cy, dx, dy) else { continue };
                let v = sim(&f, &self.classes.get(k)?.f, self.feat.parts());
                if best.as_ref().map_or(true, |b| v > b.0) {
                    best = Some((v, f));
                }
            }
        }
        best.map(|b| b.1)
    }
}

/// The pair of a weapon pick: of the pairs with it (a kit can have three weapons), the one whose
/// other weapon's icon is the closest.
pub fn pair_for<'a>(pairs: &'a [KitPair], w: &IconSet, ws: &[f32], key: &str) -> Option<&'a KitPair> {
    pairs
        .iter()
        .filter(|p| p.a == key || p.b == key)
        .max_by(|x, y| {
            let o = |p: &KitPair| w.index(if p.a == key { &p.b } else { &p.a }).and_then(|i| ws.get(i).copied()).unwrap_or(f32::MIN);
            o(x).partial_cmp(&o(y)).unwrap_or(std::cmp::Ordering::Equal)
        })
}

/// A weapon reading of one of two same-kit weapons decided by their discriminant: the pick becomes
/// sure (a large margin) when P reaches `p_min`, else not sure (no margin).
pub fn decide_pair(pairs: &[KitPair], w: &IconSet, ws: &[f32], pick: &mut Pick, features: &dyn Fn(usize) -> Option<Vec<f32>>) {
    let Some(pair) = pair_for(pairs, w, ws, &pick.key) else { return };
    let Some(k) = w.index(&pick.key) else { return };
    let Some(f) = features(k) else { return };
    let pa = pair.p_a(&f);
    let (key, p) = if pa >= 0.5 { (&pair.a, pa) } else { (&pair.b, 1.0 - pa) };
    pick.key = key.clone();
    pick.second = if p >= pair.p_min { pick.score - 1.0 } else { pick.score };
}

/// Pixels of a screen part that are dark (or light) whenever it is shown, relative to an anchor:
/// a part counts as shown (not sliding in, not crossed out) when `min_frac` of them are.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Mask {
    pub points: Vec<(i16, i16)>,
    /// the points are dark (max channel < 70) or light (> 110)
    pub dark: bool,
    pub min_frac: f32,
}

impl Mask {
    pub fn frac(&self, frame: &Frame, sx: f64, sy: f64, ax: f32, ay: f32) -> f32 {
        if self.points.is_empty() {
            return 0.0;
        }
        let mut ok = 0usize;
        let mut n = 0usize;
        for &(dx, dy) in &self.points {
            let x = ((ax + dx as f32) as f64 * sx) as i64;
            let y = ((ay + dy as f32) as f64 * sy) as i64;
            if x < 0 || y < 0 || x as usize >= frame.width || y as usize >= frame.height {
                continue;
            }
            n += 1;
            let p = frame.px(x as usize, y as usize);
            let v = p[0].max(p[1]).max(p[2]);
            if (self.dark && v < 70) || (!self.dark && v > 110) {
                ok += 1;
            }
        }
        if n == 0 {
            0.0
        } else {
            ok as f32 / n as f32
        }
    }

    pub fn shown(&self, frame: &Frame, sx: f64, sy: f64, ax: f32, ay: f32) -> bool {
        !self.points.is_empty() && self.frac(frame, sx, sy, ax, ay) >= self.min_frac
    }
}

/// `data/models/hud/gear_icons.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GearIcons {
    pub version: u32,
    pub map_weapon: IconSet,
    pub map_sub: IconSet,
    pub map_special: IconSet,
    pub map_ability: IconSet,
    pub death_main: Option<IconSet>,
    pub death_sub: Option<IconSet>,
    pub post_main: Option<IconSet>,
    pub post_sub: Option<IconSet>,
    /// weight of the sub's and the special's similarity in a weapon's score
    pub kit_weight: f32,
    /// the dark bar of a name tag / of an opponents' panel row (anchor: the row's first ability disc)
    pub tag_mask: Mask,
    pub panel_mask: Mask,
    /// the death screen's gear panel (anchor: the headgear's main ability)
    pub death_mask: Mask,
    /// the light bars of the gear panel after the battle (anchor: the headgear's main ability)
    pub post_mask: Mask,
    /// the other half of each panel's check (a dark screen passes a dark mask, a bright one a light
    /// mask): the gear panel's dark ability discs, the death screen panel's light disc rims
    #[serde(default)]
    pub post_dark_mask: Mask,
    #[serde(default)]
    pub death_light_mask: Mask,
    /// icon centres learnt from the crops (each icon where its crops are the most distinct): per
    /// map row weapon, sub, special, abilities 1-3; per panel piece main and subs 1-3 (empty: the
    /// layout constants above)
    #[serde(default)]
    pub map_centres: Vec<[(f32, f32); 6]>,
    #[serde(default)]
    pub death_centres: Vec<[(f32, f32); 4]>,
    #[serde(default)]
    pub post_centres: Vec<[(f32, f32); 4]>,
    /// per map row: where the X crossing out a splatted player's tag or row runs (pixels off the
    /// icons, light when crossed out: the X's lines are in the team's colour with white edges)
    #[serde(default)]
    pub cross_masks: Vec<Mask>,
    /// weapons with the same sub and special whose icons differ only in a detail (a scope): a
    /// discriminant between the two, applied when the reading is one of them
    #[serde(default)]
    pub kit_pairs: Vec<KitPair>,
    #[serde(default)]
    pub report: serde_json::Value,
}

/// Two weapons with the same kit told apart by their icon: P(a) = sigmoid(bias + w . features).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KitPair {
    pub a: String,
    pub b: String,
    pub w: Vec<f32>,
    pub bias: f32,
    /// a decision counts when P(a) or P(b) reaches this
    pub p_min: f32,
}

impl KitPair {
    pub fn p_a(&self, f: &[f32]) -> f32 {
        let z = self.bias + self.w.iter().zip(f).map(|(a, b)| a * b).sum::<f32>();
        1.0 / (1.0 + (-z).exp())
    }
}

/// One icon read: the class and how sure (its score and the runner-up's).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pick {
    pub key: String,
    pub score: f32,
    pub second: f32,
}

impl Pick {
    pub fn confident(&self, set: &IconSet) -> bool {
        self.score >= set.min_score && self.score - self.second >= set.min_margin
    }
}

/// Best class among `allowed` (all when None).
fn pick(set: &IconSet, sims: &[f32], allowed: Option<&dyn Fn(&str) -> bool>) -> Option<Pick> {
    let mut best: Option<(usize, f32)> = None;
    let mut second = f32::MIN;
    for (k, &s) in sims.iter().enumerate() {
        if let Some(f) = allowed {
            if !f(&set.classes[k].key) {
                continue;
            }
        }
        match best {
            Some((_, b)) if s <= b => second = second.max(s),
            _ => {
                if let Some((_, b)) = best {
                    second = second.max(b);
                }
                best = Some((k, s));
            }
        }
    }
    best.map(|(k, s)| Pick { key: set.classes[k].key.clone(), score: s, second: if second == f32::MIN { 0.0 } else { second } })
}

/// Weapon, sub and special from their similarities (`ws`, `ss`, `ps` over the sets' classes): a
/// weapon scores (its icon + `lam` x (its sub's + its special's)) / (1 + 2 `lam`).
pub fn read_kit_with(w: &IconSet, s: &IconSet, p: &IconSet, lam: f32, ws: &[f32], ss: &[f32], ps: &[f32]) -> (Option<Pick>, Option<Pick>, Option<Pick>) {
    let mut joint = vec![f32::MIN; w.classes.len()];
    for (k, c) in w.classes.iter().enumerate() {
        let (sub, sp) = kit_of(&c.key);
        let a = sub.and_then(|x| s.index(x)).map(|i| ss[i]).unwrap_or(0.0);
        let b = sp.and_then(|x| p.index(x)).map(|i| ps[i]).unwrap_or(0.0);
        joint[k] = (ws[k] + lam * (a + b)) / (1.0 + 2.0 * lam);
    }
    (pick(w, &joint, None), pick(s, ss, None), pick(p, ps, None))
}

/// Whether ability `key` can be in slot `k` (0 main, 1-3 sub) of piece `piece`.
pub fn ability_allowed(key: &str, piece: usize, k: usize) -> bool {
    if key == "unknown" {
        return k > 0;
    }
    match main_only_piece(key) {
        Some(p) => k == 0 && p == piece,
        None => true,
    }
}

/// One map row read: weapon, sub, special, the three main abilities.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RowRead {
    pub weapon: Option<Pick>,
    pub sub: Option<Pick>,
    pub special: Option<Pick>,
    pub mains: [Option<Pick>; 3],
}

/// One gear panel read (death screen, after the battle): per piece the main ability and the three
/// sub abilities.
pub type PanelRead = [[Option<Pick>; 4]; 3];

impl GearIcons {
    pub const PATH: &'static str = "models/hud/gear_icons.json";

    pub fn load() -> Option<Self> {
        crate::config::read_data_json(Self::PATH)
    }

    fn scale(frame: &Frame) -> (f64, f64) {
        (frame.width as f64 / crate::hud::REF_W, frame.height as f64 / crate::hud::REF_H)
    }

    /// Where icon `k` of map row `row` is centred (learnt, or the layout constant).
    pub fn map_centre(&self, row: usize, k: usize) -> (f32, f32) {
        self.map_centres.get(row).map(|c| c[k]).unwrap_or_else(|| map_icon_centre(row, k))
    }

    pub fn death_centre(&self, p: usize, k: usize) -> (f32, f32) {
        self.death_centres.get(p).map(|c| c[k]).unwrap_or_else(|| death_icon_centre(p, k))
    }

    pub fn post_centre(&self, p: usize, k: usize) -> (f32, f32) {
        self.post_centres.get(p).map(|c| c[k]).unwrap_or_else(|| post_icon_centre(p, k))
    }

    /// The in-battle map is on screen: the opponents' panel shows its four dark rows.
    pub fn map_shown(&self, frame: &Frame) -> bool {
        let (sx, sy) = Self::scale(frame);
        (4..8).filter(|&r| self.panel_mask.shown(frame, sx, sy, MAP_ROWS[r].0, MAP_ROWS[r].1)).count() >= 3
    }

    /// Map row `row` is drawn and not crossed out (the player is not splatted).
    pub fn row_shown(&self, frame: &Frame, row: usize) -> bool {
        let (sx, sy) = Self::scale(frame);
        let (ax, ay) = MAP_ROWS[row];
        let m = if row < 4 { &self.tag_mask } else { &self.panel_mask };
        m.shown(frame, sx, sy, ax, ay) && !self.cross_masks.get(row).map_or(false, |c| c.shown(frame, sx, sy, ax, ay))
    }

    /// Map row `row` is crossed out: that player is splatted.
    pub fn row_crossed(&self, frame: &Frame, row: usize) -> bool {
        let (sx, sy) = Self::scale(frame);
        let (ax, ay) = MAP_ROWS[row];
        self.cross_masks.get(row).map_or(false, |c| c.shown(frame, sx, sy, ax, ay))
    }

    /// Weapon, sub and special of a row from their similarities: the weapon's score adds its kit's
    /// sub and special (the kit decides between variants of one weapon).
    pub fn read_kit(&self, ws: &[f32], ss: &[f32], ps: &[f32]) -> (Option<Pick>, Option<Pick>, Option<Pick>) {
        read_kit_with(&self.map_weapon, &self.map_sub, &self.map_special, self.kit_weight, ws, ss, ps)
    }

    /// Every row of the map on screen (None for rows not drawn or crossed out).
    pub fn read_map(&self, frame: &Frame) -> [Option<RowRead>; 8] {
        let (sx, sy) = Self::scale(frame);
        let mut out: [Option<RowRead>; 8] = Default::default();
        for row in 0..8 {
            if !self.row_shown(frame, row) {
                continue;
            }
            let c = |k: usize| self.map_centre(row, k);
            let ws = self.map_weapon.sims_at(frame, sx, sy, c(0).0, c(0).1, 1);
            let ss = self.map_sub.sims_at(frame, sx, sy, c(1).0, c(1).1, 1);
            let ps = self.map_special.sims_at(frame, sx, sy, c(2).0, c(2).1, 1);
            let (mut weapon, sub, special) = self.read_kit(&ws, &ss, &ps);
            if let Some(w) = weapon.as_mut() {
                decide_pair(&self.kit_pairs, &self.map_weapon, &ws, w, &|k| self.map_weapon.best_features_at(frame, sx, sy, c(0).0, c(0).1, 1, k));
            }
            let mut mains: [Option<Pick>; 3] = Default::default();
            for p in 0..3 {
                let s = self.map_ability.sims_at(frame, sx, sy, c(3 + p).0, c(3 + p).1, 1);
                mains[p] = pick(&self.map_ability, &s, Some(&|k: &str| ability_allowed(k, p, 0)));
            }
            out[row] = Some(RowRead { weapon, sub, special, mains });
        }
        out
    }

    fn read_panel(&self, frame: &Frame, main: &IconSet, sub: &IconSet, centre: &dyn Fn(usize, usize) -> (f32, f32)) -> PanelRead {
        let (sx, sy) = Self::scale(frame);
        let mut out: PanelRead = Default::default();
        for p in 0..3 {
            for k in 0..4 {
                let (cx, cy) = centre(p, k);
                let set = if k == 0 { main } else { sub };
                let s = set.sims_at(frame, sx, sy, cx, cy, 1);
                out[p][k] = pick(set, &s, Some(&|key: &str| ability_allowed(key, p, k)));
            }
        }
        out
    }

    /// The splatter's gear on the death screen (None when the panel is not on screen).
    pub fn read_death(&self, frame: &Frame) -> Option<PanelRead> {
        let (main, sub) = (self.death_main.as_ref()?, self.death_sub.as_ref()?);
        if !self.death_shown(frame) {
            return None;
        }
        Some(self.read_panel(frame, main, sub, &|p, k| self.death_centre(p, k)))
    }

    /// The death screen's gear panel is on screen.
    pub fn death_shown(&self, frame: &Frame) -> bool {
        let (sx, sy) = Self::scale(frame);
        let (ax, ay) = death_icon_centre(0, 0);
        self.death_main.is_some() && self.death_mask.shown(frame, sx, sy, ax, ay) && (self.death_light_mask.points.is_empty() || self.death_light_mask.shown(frame, sx, sy, ax, ay))
    }

    /// The player's own gear on the panel after the battle (None when it is not on screen).
    pub fn read_post(&self, frame: &Frame) -> Option<PanelRead> {
        let (main, sub) = (self.post_main.as_ref()?, self.post_sub.as_ref()?);
        if !self.post_shown(frame) {
            return None;
        }
        Some(self.read_panel(frame, main, sub, &|p, k| self.post_centre(p, k)))
    }

    pub fn post_shown(&self, frame: &Frame) -> bool {
        let (sx, sy) = Self::scale(frame);
        let (ax, ay) = post_icon_centre(0, 0);
        self.post_main.is_some() && self.post_mask.shown(frame, sx, sy, ax, ay) && (self.post_dark_mask.points.is_empty() || self.post_dark_mask.shown(frame, sx, sy, ax, ay))
    }
}

// ------------------------------------------------------------------------------ the battle's gear

/// One player's gear as read: weapon, sub, special, and per piece (headgear, clothing, shoes) the
/// main ability and the three sub abilities (subs only from the death screen and, for the player,
/// the panel after the battle). stat.ink keys; "unknown" for a sub slot not unlocked yet.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlayerGear {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weapon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub special: Option<String>,
    pub gear: [[Option<String>; 4]; 3],
    /// map readings of the row (0: never seen on the map)
    #[serde(default)]
    pub seen: u32,
}

impl PlayerGear {
    pub fn mains(&self) -> [Option<&str>; 3] {
        [self.gear[0][0].as_deref(), self.gear[1][0].as_deref(), self.gear[2][0].as_deref()]
    }

    pub fn has_subs(&self) -> bool {
        self.gear.iter().any(|p| p[1..].iter().any(|s| s.is_some()))
    }

    /// Ability points per ability (a main 10, a sub 3) of what is known.
    pub fn ap(&self) -> Vec<(String, u32)> {
        let mut m: Vec<(String, u32)> = Vec::new();
        for p in &self.gear {
            for (k, a) in p.iter().enumerate() {
                let Some(a) = a.as_deref().filter(|a| *a != "unknown") else { continue };
                let pts = if k == 0 { 10 } else { 3 };
                match m.iter_mut().find(|x| x.0 == a) {
                    Some(x) => x.1 += pts,
                    None => m.push((a.to_string(), pts)),
                }
            }
        }
        m.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        m
    }
}

/// The gear of a battle's players: the player, the allies (map tags d-pad up, left, right), the
/// opponents (the map's panel, top to bottom).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BattleGear {
    pub players: Vec<PlayerGear>,
    /// the death screens: the splatter's gear at each of the player's deaths (and which opponent)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub splatters: Vec<Splatter>,
}

/// The splatter's gear read on the death screen of the death at `t`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Splatter {
    pub t: f64,
    pub gear: [[Option<String>; 4]; 3],
    /// the opponent (0-3 in the map panel's order) when that is clear
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enemy: Option<u8>,
}

/// The name of a weapon, sub or special in the display language.
pub fn kit_name(kind: &str, key: &str) -> String {
    if kind == "weapon" {
        return crate::refdata::name("weapon", key);
    }
    let lang = crate::lang::lang();
    if lang != "ja" && lang != "en" {
        if let Some(n) = crate::lang::template(&format!("name.{kind}.{key}")) {
            return n;
        }
    }
    for w in crate::refdata::list("weapon") {
        let n = if kind == "sub" { w.sub.as_deref() } else { w.special.as_deref() };
        if let Some(n) = n.filter(|n| n.key == key) {
            return if lang == "ja" { n.ja().to_string() } else { n.en().to_string() };
        }
    }
    key.to_string()
}

impl BattleGear {
    pub fn me(&self) -> Option<&PlayerGear> {
        self.players.first()
    }
    pub fn allies(&self) -> &[PlayerGear] {
        self.players.get(1..4).unwrap_or(&[])
    }
    pub fn enemies(&self) -> &[PlayerGear] {
        self.players.get(4..8).unwrap_or(&[])
    }
}

/// Votes of a field: per key the confident readings and their summed score (in key order: of keys
/// tied on both, the same one wins in every run).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Field {
    votes: BTreeMap<String, (u32, f32)>,
}

impl Field {
    fn add(&mut self, p: &Pick) {
        let e = self.votes.entry(p.key.clone()).or_insert((0, 0.0));
        e.0 += 1;
        e.1 += p.score;
    }

    fn best(&self) -> Option<String> {
        self.votes
            .iter()
            .max_by(|a, b| a.1 .0.cmp(&b.1 .0).then(a.1 .1.partial_cmp(&b.1 .1).unwrap_or(std::cmp::Ordering::Equal)))
            .map(|(k, _)| k.clone())
    }
}

/// A panel's 12 fields.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PanelVotes {
    f: [[Field; 4]; 3],
    n: u32,
}

impl PanelVotes {
    fn add(&mut self, r: &PanelRead, main: &IconSet, sub: &IconSet) {
        self.n += 1;
        for p in 0..3 {
            for k in 0..4 {
                let set = if k == 0 { main } else { sub };
                if let Some(x) = r[p][k].as_ref().filter(|x| x.confident(set)) {
                    self.f[p][k].add(x);
                }
            }
        }
    }

    fn result(&self) -> [[Option<String>; 4]; 3] {
        let mut out: [[Option<String>; 4]; 3] = Default::default();
        for p in 0..3 {
            for k in 0..4 {
                out[p][k] = self.f[p][k].best();
            }
        }
        out
    }
}

/// Readings of one battle's gear screens, voted (kept with an open battle: `pipeline::LiveState`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GearVotes {
    rows: [[Field; 6]; 8],
    seen: [u32; 8],
    /// per death of the player (its time): the splatter's panel
    deaths: Vec<(f64, PanelVotes)>,
    post: PanelVotes,
    /// map readings taken
    pub maps: u32,
}

impl GearVotes {
    pub fn is_empty(&self) -> bool {
        self.maps == 0 && self.deaths.is_empty() && self.post.n == 0
    }

    pub fn add_map(&mut self, m: &GearIcons, rows: &[Option<RowRead>; 8]) {
        self.maps += 1;
        for (i, r) in rows.iter().enumerate() {
            let Some(r) = r else { continue };
            self.seen[i] += 1;
            // the weapon decides the sub and special when it is sure (they are its kit)
            let w = r.weapon.as_ref().filter(|w| w.confident(&m.map_weapon));
            if let Some(w) = w {
                self.rows[i][0].add(w);
            }
            if let Some(s) = r.sub.as_ref().filter(|s| s.confident(&m.map_sub)) {
                self.rows[i][1].add(s);
            }
            if let Some(s) = r.special.as_ref().filter(|s| s.confident(&m.map_special)) {
                self.rows[i][2].add(s);
            }
            for p in 0..3 {
                if let Some(a) = r.mains[p].as_ref().filter(|a| a.confident(&m.map_ability)) {
                    self.rows[i][3 + p].add(a);
                }
            }
        }
    }

    /// The splatter's gear panel read during the death at `t_death`.
    pub fn add_death(&mut self, m: &GearIcons, t_death: f64, r: &PanelRead) {
        let (Some(main), Some(sub)) = (m.death_main.as_ref(), m.death_sub.as_ref()) else { return };
        let i = match self.deaths.iter().position(|(t, _)| (t - t_death).abs() < 0.5) {
            Some(i) => i,
            None => {
                self.deaths.push((t_death, PanelVotes::default()));
                self.deaths.len() - 1
            }
        };
        self.deaths[i].1.add(r, main, sub);
    }

    pub fn add_post(&mut self, m: &GearIcons, r: &PanelRead) {
        let (Some(main), Some(sub)) = (m.post_main.as_ref(), m.post_sub.as_ref()) else { return };
        self.post.add(r, main, sub);
    }

    /// The splatter's gear read during the death at `t` (within 3 s).
    pub fn death_gear(&self, t: f64) -> Option<[[Option<String>; 4]; 3]> {
        self.deaths.iter().filter(|(td, v)| (td - t).abs() <= 3.0 && v.n > 0).min_by(|a, b| (a.0 - t).abs().total_cmp(&(b.0 - t).abs())).map(|(_, v)| v.result())
    }

    /// The players' gear as voted so far. `causes`: the death times and what splatted the player
    /// (weapon / sub / special key), to tell which opponent's gear a death screen showed.
    pub fn result(&self, causes: &[(f64, Option<String>)]) -> BattleGear {
        let mut players: Vec<PlayerGear> = (0..8)
            .map(|i| {
                let f = &self.rows[i];
                let mut g = PlayerGear { weapon: f[0].best(), seen: self.seen[i], ..Default::default() };
                // the sub and special are the weapon's kit when the weapon was read
                let (ks, kp) = g.weapon.as_deref().map(kit_of).unwrap_or((None, None));
                g.sub = ks.map(str::to_string).or_else(|| f[1].best());
                g.special = kp.map(str::to_string).or_else(|| f[2].best());
                for p in 0..3 {
                    g.gear[p][0] = f[3 + p].best();
                }
                g
            })
            .collect();
        // the player's own gear after the battle
        if self.post.n > 0 {
            let r = self.post.result();
            for p in 0..3 {
                for k in 0..4 {
                    if r[p][k].is_some() && (k > 0 || players[0].gear[p][0].is_none()) {
                        players[0].gear[p][k] = r[p][k].clone();
                    }
                }
            }
        }
        // each death screen: the opponent whose mains and kit fit it gets the sub abilities
        let mut splatters = Vec::new();
        for (t, v) in &self.deaths {
            if v.n == 0 {
                continue;
            }
            let r = v.result();
            let cause = causes.iter().filter(|(td, _)| (td - t).abs() <= 3.0).find_map(|(_, c)| c.clone());
            let who = killer(&players[4..8], &r, cause.as_deref());
            splatters.push(Splatter { t: *t, gear: r.clone(), enemy: who.map(|k| k as u8) });
            if let Some(k) = who {
                let e = &mut players[4 + k];
                for p in 0..3 {
                    if e.gear[p][0].is_none() {
                        e.gear[p][0] = r[p][0].clone();
                    }
                    for s in 1..4 {
                        if r[p][s].is_some() {
                            e.gear[p][s] = r[p][s].clone();
                        }
                    }
                }
            }
        }
        BattleGear { players, splatters }
    }
}

/// Which opponent (0-3) a death screen's gear belongs to: the one whose main abilities (read on the
/// map) and kit (the cause of the death: weapon, sub or special key) fit it best, if only one does.
pub fn killer(enemies: &[PlayerGear], panel: &[[Option<String>; 4]; 3], cause: Option<&str>) -> Option<usize> {
    let mut scores: Vec<(usize, i32)> = Vec::new();
    for (i, e) in enemies.iter().enumerate() {
        let mut s = 0i32;
        let mut known = 0;
        for p in 0..3 {
            if let (Some(a), Some(b)) = (e.gear[p][0].as_deref(), panel[p][0].as_deref()) {
                known += 1;
                s += if a == b { 2 } else { -3 };
            }
        }
        if let Some(c) = cause {
            let kit = [e.weapon.as_deref(), e.sub.as_deref(), e.special.as_deref()];
            if kit.iter().any(|k| *k == Some(c)) {
                s += 3;
            } else if e.weapon.is_some() {
                s -= 4;
            }
        }
        if known > 0 || cause.is_some() {
            scores.push((i, s));
        }
    }
    scores.sort_by(|a, b| b.1.cmp(&a.1));
    match scores.as_slice() {
        [(i, s), rest @ ..] if *s >= 3 && rest.first().map_or(true, |(_, s2)| s - s2 >= 2) => Some(*i),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abilities_and_pieces() {
        assert_eq!(ability_index("swim_speed_up"), Some(4));
        assert!(ability_allowed("comeback", 0, 0));
        assert!(!ability_allowed("comeback", 1, 0));
        assert!(!ability_allowed("comeback", 0, 1));
        assert!(ability_allowed("swim_speed_up", 2, 3));
        assert!(!ability_allowed("unknown", 0, 0) && ability_allowed("unknown", 0, 2));
        assert_eq!(icon_file("ability", "stealth_jump").as_deref(), Some("assets/skill/SuperJumpSign_Hide.png"));
        assert_eq!(icon_file("special", "kanitank").as_deref(), Some("assets/subspe/Wsp_SpChariot00.png"));
        assert_eq!(kit_of("rapid"), (Some("trap"), Some("tripletornado")));
    }

    #[test]
    fn features_are_unit_and_colour_free() {
        let mut f = Frame::zeros(20, 20);
        for y in 0..20 {
            for x in 0..20 {
                f.set_px(x, y, if x < 10 { [200, 30, 30] } else { [10, 10, 10] });
            }
        }
        let mut g = f.clone();
        for y in 0..20 {
            for x in 0..10 {
                g.set_px(x, y, [30, 30, 200]);
            }
        }
        let a = features(&f, 20, 20, Feat::MaxMin, 2);
        let b = features(&g, 20, 20, Feat::MaxMin, 2);
        assert!((sim(&a, &b, 2) - 1.0).abs() < 1e-4, "the colour of the team-ink part does not matter");
        // abilities keep their colours: red beside green is not green beside red
        let mut r = Frame::zeros(20, 20);
        let mut q = Frame::zeros(20, 20);
        for y in 0..20 {
            for x in 0..20 {
                r.set_px(x, y, if x < 10 { [0, 0, 200] } else { [0, 200, 0] });
                q.set_px(x, y, if x < 10 { [0, 200, 0] } else { [0, 0, 200] });
            }
        }
        let a = features(&r, 20, 20, Feat::Rgb, 2);
        let b = features(&q, 20, 20, Feat::Rgb, 2);
        assert!(sim(&a, &b, 3) < 0.0, "abilities keep their colours");
    }

    #[test]
    fn votes_and_killer() {
        let set = IconSet { w: 4, h: 4, feat: Feat::MaxMin, pool: 1, classes: vec![], min_score: 0.5, min_margin: 0.05 };
        let mut f = Field::default();
        f.add(&Pick { key: "a".into(), score: 0.9, second: 0.1 });
        f.add(&Pick { key: "b".into(), score: 0.95, second: 0.1 });
        f.add(&Pick { key: "a".into(), score: 0.7, second: 0.1 });
        assert_eq!(f.best().as_deref(), Some("a"));
        assert_eq!(f.votes.values().map(|v| v.0).sum::<u32>(), 3);
        assert!(Pick { key: "x".into(), score: 0.6, second: 0.56 }.confident(&set) == false);
        let mk = |w: &str, mains: [&str; 3]| {
            let mut g = PlayerGear { weapon: Some(w.into()), ..Default::default() };
            let (s, p) = kit_of(w);
            g.sub = s.map(String::from);
            g.special = p.map(String::from);
            for i in 0..3 {
                g.gear[i][0] = Some(mains[i].into());
            }
            g
        };
        let enemies = vec![mk("rapid", ["comeback", "ninja_squid", "stealth_jump"]), mk("dynamo", ["swim_speed_up", "swim_speed_up", "stealth_jump"]), mk("wakaba", ["ink_saver_main", "quick_respawn", "drop_roller"]), mk("prime", ["comeback", "ink_saver_main", "stealth_jump"])];
        let mut panel: [[Option<String>; 4]; 3] = Default::default();
        panel[0][0] = Some("comeback".into());
        panel[1][0] = Some("ninja_squid".into());
        panel[2][0] = Some("stealth_jump".into());
        assert_eq!(killer(&enemies, &panel, None), Some(0));
        assert_eq!(killer(&enemies, &panel, Some("trap")), Some(0));
        panel[1][0] = Some("ink_saver_main".into());
        assert_eq!(killer(&enemies, &panel, Some("prime")), Some(3));
    }
}
