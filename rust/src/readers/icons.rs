//! Weapon icon recognition on the result scoreboard. The reader learnt from real scoreboard crops
//! ([`SbIcons`], labelled by the player's stat.ink battles) is used when its model is there; the
//! older one matches silhouette and intensity against the flat weapon icons (Leanny/splat3), mapped
//! to stat.ink keys through the SplatNet id.


use serde::Deserialize;

use crate::frame::{decode_image, Frame, Rect};
use crate::refdata;
use crate::sb_icons::SbIcons;

const SIZE: usize = 40;

#[derive(Clone, Debug)]
pub struct IconMatch {
    pub key: Option<String>,
    pub score: f64,
    pub second: Option<String>,
    pub second_score: f64,
}

impl IconMatch {
    pub fn confident(&self) -> bool {
        self.key.is_some() && self.score >= 0.55 && (self.score - self.second_score) >= 0.03
    }
}

struct Template {
    key: String,
    mask: Vec<bool>,
    gray: Vec<f32>,
}

pub struct WeaponIconMatcher {
    templates: Vec<Template>,
    /// the reader learnt from real scoreboard crops (data/models/hud/sb_icons.json), used when present
    learned: Option<SbIcons>,
}

#[derive(Deserialize)]
struct WeaponInfo {
    #[serde(rename = "Id")]
    id: i64,
    #[serde(rename = "__RowId")]
    row_id: Option<String>,
    #[serde(rename = "Type")]
    kind: Option<String>,
}

fn normalize(v: &[f32]) -> Vec<f32> {
    let n = v.len() as f32;
    let mean = v.iter().sum::<f32>() / n;
    let var = v.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / n;
    let sd = var.sqrt() + 1e-6;
    v.iter().map(|x| (x - mean) / sd).collect()
}

fn tight(mask_src: &[u8], w: usize, h: usize, th: u8) -> Option<(usize, usize, usize, usize)> {
    let (mut x1, mut y1, mut x2, mut y2) = (usize::MAX, usize::MAX, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if mask_src[y * w + x] > th {
                x1 = x1.min(x);
                y1 = y1.min(y);
                x2 = x2.max(x + 1);
                y2 = y2.max(y + 1);
            }
        }
    }
    if x2 == 0 { None } else { Some((x1, y1, x2, y2)) }
}

fn resize_gray(src: &[f32], w: usize, h: usize, nw: usize, nh: usize) -> Vec<f32> {
    let mut out = vec![0f32; nw * nh];
    for oy in 0..nh {
        for ox in 0..nw {
            let x0 = ox * w / nw;
            let x1 = ((ox + 1) * w / nw).max(x0 + 1).min(w);
            let y0 = oy * h / nh;
            let y1 = ((oy + 1) * h / nh).max(y0 + 1).min(h);
            let mut acc = 0f32;
            let mut n = 0f32;
            for y in y0..y1 {
                for x in x0..x1 {
                    acc += src[y * w + x];
                    n += 1.0;
                }
            }
            out[oy * nw + ox] = acc / n.max(1.0);
        }
    }
    out
}

/// The flat icon of a weapon under the data folder (`assets/weapon_flat/Path_Wst_<RowId>.png`), by
/// its stat.ink key, through `assets/WeaponInfoMain.json` (the SplatNet id is among stat.ink's
/// aliases).
pub fn weapon_icon_file(key: &str) -> Option<String> {
    static MAP: std::sync::Mutex<Option<std::collections::HashMap<String, String>>> = std::sync::Mutex::new(None);
    let mut g = MAP.lock().ok()?;
    if g.is_none() {
        let mut m = std::collections::HashMap::new();
        for (row, k) in versus_weapons()? {
            m.entry(k.to_string()).or_insert(format!("assets/weapon_flat/Path_Wst_{row}.png"));
        }
        // (not kept while the file is missing: the browser hands it over after start)
        if m.is_empty() {
            return None;
        }
        *g = Some(m);
    }
    g.as_ref()?.get(key).cloned()
}

/// The versus weapons of `assets/WeaponInfoMain.json`, in the file's order: each one's `__RowId`
/// (its icon is `assets/weapon_flat/Path_Wst_<RowId>.png`) and stat.ink key. None without the file.
fn versus_weapons() -> Option<Vec<(String, &'static str)>> {
    let infos: Vec<WeaponInfo> = crate::config::read_data_json("assets/WeaponInfoMain.json")?;
    Some(
        infos
            .into_iter()
            .filter(|w| w.kind.as_deref() == Some("Versus"))
            .filter_map(|w| Some((w.row_id?, refdata::key_for_alias("weapon", &w.id.to_string())?)))
            .collect(),
    )
}

impl WeaponIconMatcher {
    /// A matcher that knows no icon (for tests that never show it a scoreboard).
    #[cfg(test)]
    pub fn empty() -> Self {
        WeaponIconMatcher { templates: Vec::new(), learned: None }
    }

    /// Load icons from `<data>/assets/weapon_flat/Path_Wst_<RowId>.png` using `WeaponInfoMain.json`.
    pub fn load() -> Self {
        let mut templates = Vec::new();
        for (row, key) in versus_weapons().unwrap_or_default() {
            let p = format!("assets/weapon_flat/Path_Wst_{row}.png");
            if let Some(t) = Self::template_from(&p, key) {
                templates.push(t);
            }
        }
        WeaponIconMatcher { templates, learned: SbIcons::load() }
    }

    /// The weapon of scoreboard row `y` (reference coordinates; `sx`, `sy` scale them to the
    /// frame): the learnt reader (weapon icon and special icon together) when it is there, the
    /// flat-icon matcher otherwise.
    pub fn read_row(&self, frame: &Frame, sx: f64, sy: f64, y: i32) -> IconMatch {
        if let Some(m) = &self.learned {
            return m.read_row(frame, sx, sy, y);
        }
        self.matches(&frame.crop(Rect::new(696, y - 20, 744, y + 20).scaled(sx, sy)))
    }

    fn template_from(rel: &str, key: &str) -> Option<Template> {
        let (img, alpha) = decode_image(&crate::config::read_data(rel).ok()?).ok()?;
        let (w, h) = (img.width, img.height);
        let alpha = alpha.unwrap_or_else(|| vec![255; w * h]);
        let (x1, y1, x2, y2) = tight(&alpha, w, h, 32)?;
        let (cw, ch) = (x2 - x1, y2 - y1);
        let mut a = vec![0f32; cw * ch];
        let mut g = vec![0f32; cw * ch];
        let gray = img.gray();
        for y in 0..ch {
            for x in 0..cw {
                a[y * cw + x] = alpha[(y + y1) * w + x + x1] as f32;
                g[y * cw + x] = gray[(y + y1) * w + x + x1] as f32;
            }
        }
        let a = resize_gray(&a, cw, ch, SIZE, SIZE);
        let mut gs = resize_gray(&g, cw, ch, SIZE, SIZE);
        let mask: Vec<bool> = a.iter().map(|&v| v > 96.0).collect();
        for (i, m) in mask.iter().enumerate() {
            if !m {
                gs[i] = 0.0;
            }
        }
        Some(Template { key: key.to_string(), mask, gray: normalize(&gs) })
    }

    pub fn available(&self) -> bool {
        !self.templates.is_empty() || self.learned.is_some()
    }

    pub fn len(&self) -> usize {
        self.templates.len()
    }

    pub fn is_empty(&self) -> bool {
        self.templates.is_empty()
    }

    /// Match a scoreboard icon crop (bright icon on a dark row background).
    pub fn matches(&self, crop: &Frame) -> IconMatch {
        let none = IconMatch { key: None, score: 0.0, second: None, second_score: 0.0 };
        if !self.available() || crop.is_empty() {
            return none;
        }
        let (w, h) = (crop.width, crop.height);
        let gray = crop.gray();
        // Otsu threshold
        let th = otsu(&gray);
        let bin: Vec<u8> = gray.iter().map(|&v| if v > th { 255 } else { 0 }).collect();
        let Some((x1, y1, x2, y2)) = tight(&bin, w, h, 0) else { return none };
        let (cw, ch) = (x2 - x1, y2 - y1);
        if cw * ch < 20 {
            return none;
        }
        let mut sub = vec![0f32; cw * ch];
        let mut subb = vec![0f32; cw * ch];
        for y in 0..ch {
            for x in 0..cw {
                sub[y * cw + x] = gray[(y + y1) * w + x + x1] as f32;
                subb[y * cw + x] = bin[(y + y1) * w + x + x1] as f32;
            }
        }
        let m = resize_gray(&subb, cw, ch, SIZE, SIZE);
        let mask: Vec<bool> = m.iter().map(|&v| v > 127.0).collect();
        let mut g = resize_gray(&sub, cw, ch, SIZE, SIZE);
        for (i, mk) in mask.iter().enumerate() {
            if !mk {
                g[i] = 0.0;
            }
        }
        let g = normalize(&g);
        let mut scored: Vec<(f64, &str)> = self
            .templates
            .iter()
            .map(|t| {
                let (mut inter, mut union) = (0usize, 0usize);
                for i in 0..SIZE * SIZE {
                    inter += (mask[i] && t.mask[i]) as usize;
                    union += (mask[i] || t.mask[i]) as usize;
                }
                let iou = inter as f64 / union.max(1) as f64;
                let ncc = g.iter().zip(&t.gray).map(|(a, b)| a * b).sum::<f32>() as f64 / (SIZE * SIZE) as f64;
                (0.6 * iou + 0.4 * ncc.max(0.0), t.key.as_str())
            })
            .collect();
        scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let best = scored[0];
        let second = scored.get(1).copied().unwrap_or((0.0, ""));
        IconMatch { key: Some(best.1.to_string()), score: best.0, second: Some(second.1.to_string()), second_score: second.0 }
    }
}

/// Otsu's threshold on 8-bit values.
pub fn otsu(gray: &[u8]) -> u8 {
    let mut hist = [0u64; 256];
    for &v in gray {
        hist[v as usize] += 1;
    }
    let total = gray.len() as f64;
    let mut sum = 0f64;
    for (i, &c) in hist.iter().enumerate() {
        sum += i as f64 * c as f64;
    }
    let (mut sum_b, mut w_b, mut best, mut best_t) = (0f64, 0f64, 0f64, 0u8);
    for t in 0..256 {
        w_b += hist[t] as f64;
        if w_b == 0.0 {
            continue;
        }
        let w_f = total - w_b;
        if w_f == 0.0 {
            break;
        }
        sum_b += t as f64 * hist[t] as f64;
        let m_b = sum_b / w_b;
        let m_f = (sum - sum_b) / w_f;
        let between = w_b * w_f * (m_b - m_f).powi(2);
        if between > best {
            best = between;
            best_t = t as u8;
        }
    }
    best_t
}
