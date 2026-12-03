//! Learning the gear readers ([`crate::gear`]) from the crops of `tools/gear_gt.py`, labelled by the
//! player's stat.ink battles, and measuring them on sessions they did not learn from (5 folds by
//! session).
//!
//! The labels need one step of their own: stat.ink lists a battle's allies and opponents in its own
//! order, not in the map's. Within each battle, the map's ally tags are paired with the three allies
//! and the opponents' panel rows with the four opponents by the icons themselves: the pairing whose
//! icons (sub, special, main abilities, later also the weapon) fit best over all of the battle's map
//! frames. The first pairing uses the reference icons (`data/assets`), then the icons learnt from it,
//! twice. A death screen is paired with the opponent whose gear fits it best (and whose kit has the
//! weapon, sub or special that splatted the player). The player's own tag and gear panel need no
//! pairing.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use anyhow::{bail, Result};
use rayon::prelude::*;
use serde_json::{json, Value};

use crate::frame::{load_image, Frame};
use crate::gear::*;
use crate::sb_icons::IconClass;

/// What gear_gt.py stored: the map strips (8 rows of 40 px, the first ability disc at x 132), the
/// death screen's panel (frame region from (300, 430)), the gear panel after the battle (from (655, 480)).
const STRIP_L: f32 = 132.0;
const STRIP_H: f32 = 40.0;
const DEATH_ORIGIN: (f32, f32) = (300.0, 430.0);
const POST_ORIGIN: (f32, f32) = (655.0, 480.0);

/// A player from the index ("" = not known; a sub slot not unlocked is "unknown").
#[derive(Clone, Debug, Default)]
struct Kit {
    weapon: String,
    sub: String,
    special: String,
    gear: [[String; 4]; 3],
}

fn kit(v: &Value) -> Kit {
    let s = |x: &Value| x.as_str().unwrap_or_default().to_string();
    let mut k = Kit { weapon: s(&v["weapon"]), sub: s(&v["sub"]), special: s(&v["special"]), ..Default::default() };
    if let Some(g) = v["gear"].as_array() {
        for (p, piece) in g.iter().take(3).enumerate() {
            let a: Vec<String> = piece.as_array().map(|a| a.iter().map(s).collect()).unwrap_or_default();
            // (the screens show three sub abilities; the export lists up to five for some pieces)
            for i in 0..4 {
                let v = a.get(i).cloned().unwrap_or_default();
                k.gear[p][i] = if i > 0 && v.is_empty() && !a.is_empty() && !a[0].is_empty() { "unknown".into() } else { v };
            }
        }
    }
    k
}

impl Kit {
    /// The label of map field `f` (0 weapon, 1 sub, 2 special, 3-5 main of piece f - 3).
    fn map_label(&self, f: usize) -> &str {
        match f {
            0 => &self.weapon,
            1 => &self.sub,
            2 => &self.special,
            _ => &self.gear[f - 3][0],
        }
    }
}

struct MapItem {
    session: String,
    battle: usize,
    img: Frame,
    me: Kit,
    allies: Vec<Kit>,
    enemies: Vec<Kit>,
    shown: [bool; 8],
}

struct DeathItem {
    session: String,
    death: usize,
    img: Frame,
    enemies: Vec<Kit>,
    cause: Option<String>,
    shown: bool,
}

struct PostItem {
    session: String,
    battle: usize,
    img: Frame,
    me: Kit,
    shown: bool,
}

fn map_centre(row: usize, f: usize) -> (f32, f32) {
    let (dx, dy) = map_icons(row)[f];
    (STRIP_L + dx, STRIP_H / 2.0 + STRIP_H * row as f32 + dy)
}

fn map_anchor(row: usize) -> (f32, f32) {
    (STRIP_L, STRIP_H / 2.0 + STRIP_H * row as f32)
}

fn death_centre(p: usize, k: usize) -> (f32, f32) {
    let (x, y) = death_icon_centre(p, k);
    (x - DEATH_ORIGIN.0, y - DEATH_ORIGIN.1)
}

fn post_centre(p: usize, k: usize) -> (f32, f32) {
    let (x, y) = post_icon_centre(p, k);
    (x - POST_ORIGIN.0, y - POST_ORIGIN.1)
}

/// A crop description to learn: size, features, pooling.
#[derive(Clone, Copy, Debug)]
struct Spec {
    w: usize,
    h: usize,
    feat: Feat,
    pool: usize,
}

impl Spec {
    fn set(&self, classes: Vec<IconClass>) -> IconSet {
        IconSet { w: self.w, h: self.h, feat: self.feat, pool: self.pool, classes, min_score: 0.0, min_margin: 0.0 }
    }
}

/// One labelled crop: where it is (item image, centre), its label, its session, its group (the
/// battle's row / the death / the battle) for voting.
#[derive(Clone)]
struct Sample<'a> {
    img: &'a Frame,
    c: (f32, f32),
    label: String,
    session: &'a str,
    group: String,
    /// which slot it fills (ability: the piece and slot; restricts the classes read)
    piece: usize,
    slot: usize,
}

fn feats(spec: &Spec, s: &Sample) -> Option<Vec<f32>> {
    spec.set(Vec::new()).features_at(s.img, 1.0, 1.0, s.c.0, s.c.1, 0, 0)
}

/// Features of a `cw` x `ch` crop around `c`, resized to the spec's size (another screen's icons
/// drawn larger or smaller).
fn feats_crop(spec: &Spec, img: &Frame, c: (f32, f32), cw: usize, ch: usize) -> Option<Vec<f32>> {
    let x1 = (c.0 - cw as f32 / 2.0).round() as i32;
    let y1 = (c.1 - ch as f32 / 2.0).round() as i32;
    let crop = img.crop(crate::frame::Rect::new(x1, y1, x1 + cw as i32, y1 + ch as i32));
    if crop.width < cw || crop.height < ch {
        return None;
    }
    Some(features(&crop, spec.w, spec.h, spec.feat, spec.pool))
}

/// One map row with its player: what the weapon reading (joint with the kit) is measured on.
struct RowRec<'a> {
    img: &'a Frame,
    row: usize,
    kit: &'a Kit,
    session: &'a str,
    group: String,
}

/// Weapons whose kits are the same (same sub, same special) and that are both common enough to
/// learn a discriminant from: (a, b) with a < b.
fn same_kit_pairs(samples: &[Sample]) -> Vec<(String, String)> {
    let mut n: HashMap<&str, usize> = HashMap::new();
    for s in samples {
        *n.entry(s.label.as_str()).or_insert(0) += 1;
    }
    let mut keys: Vec<&str> = n.iter().filter(|(_, c)| **c >= 30).map(|(k, _)| *k).collect();
    keys.sort();
    let mut out = Vec::new();
    for i in 0..keys.len() {
        for j in i + 1..keys.len() {
            let (a, b) = (keys[i], keys[j]);
            let (ka, kb) = (kit_of(a), kit_of(b));
            if ka.0.is_some() && ka == kb {
                out.push((a.to_string(), b.to_string()));
            }
        }
    }
    out
}

/// A logistic discriminant of weapon `a` against `b` from their crops (`fx`: features of `samples`).
fn fit_pair(samples: &[Sample], fx: &[Option<Vec<f32>>], a: &str, b: &str, skip_fold: Option<(usize, &HashMap<String, usize>)>) -> Option<(Vec<f32>, f32)> {
    let mut x: Vec<f64> = Vec::new();
    let mut y: Vec<f64> = Vec::new();
    let mut p = 0usize;
    for (s, f) in samples.iter().zip(fx) {
        if s.label != a && s.label != b {
            continue;
        }
        if let Some((fold, fo)) = skip_fold {
            if fo.get(s.session) == Some(&fold) {
                continue;
            }
        }
        let Some(f) = f else { continue };
        p = f.len();
        x.extend(f.iter().map(|v| *v as f64));
        y.push((s.label == a) as u8 as f64);
    }
    let na = y.iter().filter(|v| **v > 0.5).count();
    if na < 10 || y.len() - na < 10 {
        return None;
    }
    // balanced classes (the common variant would otherwise win every close call)
    let wa = y.len() as f64 / (2.0 * na as f64);
    let wb = y.len() as f64 / (2.0 * (y.len() - na) as f64);
    let wts: Vec<f64> = y.iter().map(|v| if *v > 0.5 { wa } else { wb }).collect();
    let w = crate::logit::fit(&x, p, &y, Some(&wts), 1.0, true);
    Some((w[1..].iter().map(|v| *v as f32).collect(), w[0] as f32))
}

/// Held-out weapons read as the reader reads them: the weapon icon together with its kit's sub and
/// special icons (classes learnt on the other folds), with same-kit `pairs` decided by
/// discriminants learnt on the other folds. Also returns per pair the held-out P of the decided
/// variant and whether it was right.
#[allow(clippy::type_complexity)]
fn held_out_kit_pairs(specs: &[Spec; 4], recs: &[RowRec], samples: &[Vec<Sample>; 4], centres: &[[(f32, f32); 6]], fold_of: &HashMap<String, usize>, lam: f32, pairs: &[(String, String)]) -> (Vec<(String, f32, f32, bool)>, Vec<Option<(usize, f32)>>) {
    let fx: Vec<Vec<Option<Vec<f32>>>> = (0..3).map(|j| samples[j].par_iter().map(|s| feats(&specs[j], s)).collect()).collect();
    let recs: Vec<&RowRec> = recs.iter().filter(|r| !r.kit.weapon.is_empty()).collect();
    let mut out = vec![(String::new(), 0f32, 0f32, false); recs.len()];
    let mut pair_of: Vec<Option<(usize, f32)>> = vec![None; recs.len()];
    for fold in 0..5 {
        let sets: Vec<IconSet> = (0..3)
            .map(|j| {
                let train = samples[j].iter().zip(&fx[j]).filter(|(s, _)| fold_of.get(s.session) != Some(&fold)).filter_map(|(s, f)| Some((s.label.as_str(), f.as_deref()?)));
                specs[j].set(means(train, specs[j].feat.parts()))
            })
            .collect();
        let fitted: Vec<KitPair> = pairs
            .par_iter()
            .filter_map(|(a, b)| fit_pair(&samples[0], &fx[0], a, b, Some((fold, fold_of))).map(|(w, bias)| KitPair { a: a.clone(), b: b.clone(), w, bias, p_min: 0.0 }))
            .collect();
        let res: Vec<(usize, (String, f32, f32, bool), Option<(usize, f32)>)> = (0..recs.len())
            .into_par_iter()
            .filter(|&i| fold_of.get(recs[i].session) == Some(&fold))
            .filter_map(|i| {
                let r = recs[i];
                let c = |f: usize| centres[r.row][f];
                let ws = sets[0].sims_at(r.img, 1.0, 1.0, c(0).0, c(0).1, 1);
                let ss = sets[1].sims_at(r.img, 1.0, 1.0, c(1).0, c(1).1, 1);
                let ps = sets[2].sims_at(r.img, 1.0, 1.0, c(2).0, c(2).1, 1);
                let (w, _, _) = read_kit_with(&sets[0], &sets[1], &sets[2], lam, &ws, &ss, &ps);
                let mut w = w?;
                let mut pp = None;
                if let Some(pair) = pair_for(&fitted, &sets[0], &ws, &w.key) {
                    let k = sets[0].index(&w.key)?;
                    if let Some(f) = sets[0].best_features_at(r.img, 1.0, 1.0, c(0).0, c(0).1, 1, k) {
                        let pa = pair.p_a(&f);
                        w.key = if pa >= 0.5 { pair.a.clone() } else { pair.b.clone() };
                        let conf = if pa >= 0.5 { pa } else { 1.0 - pa };
                        // (sure when the discriminant is: the threshold is set below from these)
                        w.second = w.score - conf;
                        pp = pairs.iter().position(|x| x.0 == pair.a && x.1 == pair.b).map(|j| (j, conf));
                    }
                }
                let right = w.key == r.kit.weapon;
                Some((i, (w.key, w.score, w.second, right), pp))
            })
            .collect();
        for (i, x, pp) in res {
            out[i] = x;
            pair_of[i] = pp;
        }
    }
    (out, pair_of)
}

/// Mean features per key (each part renormalised to unit length, as a single crop's).
fn means<'a>(items: impl Iterator<Item = (&'a str, &'a [f32])>, parts: usize) -> Vec<IconClass> {
    let mut acc: BTreeMap<&str, (Vec<f32>, usize)> = BTreeMap::new();
    for (k, f) in items {
        if k.is_empty() {
            continue;
        }
        let e = acc.entry(k).or_insert_with(|| (vec![0.0; f.len()], 0));
        for (a, b) in e.0.iter_mut().zip(f.iter()) {
            *a += b;
        }
        e.1 += 1;
    }
    acc.into_iter()
        .map(|(k, (mut v, n))| {
            let len = v.len() / parts.max(1);
            for part in v.chunks_mut(len.max(1)) {
                let nrm = part.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
                for x in part.iter_mut() {
                    *x = ((*x / nrm) * 1e4).round() / 1e4;
                }
            }
            IconClass { key: k.to_string(), n, f: v }
        })
        .collect()
}

/// A reference icon (`data/assets`, RGBA) drawn on a dark background as the screens show it: the
/// icon's canvas covers `canvas` reference pixels around the crop's centre.
fn reference(spec: &Spec, rel: &str, canvas: f32, bg: [u8; 3]) -> Option<Vec<f32>> {
    let bytes = crate::config::read_data(rel).ok()?;
    let (f, alpha) = crate::frame::decode_image(&bytes).ok()?;
    let mut c = f.clone();
    if let Some(a) = alpha {
        for (i, p) in c.data.chunks_exact_mut(3).enumerate() {
            let al = a[i] as f32 / 255.0;
            for ch in 0..3 {
                p[ch] = (p[ch] as f32 * al + bg[ch] as f32 * (1.0 - al)).round() as u8;
            }
        }
    }
    let side = canvas.round().max(1.0) as usize;
    let big = c.resize(side, side);
    let x0 = (side as i32 - spec.w as i32) / 2;
    let y0 = (side as i32 - spec.h as i32) / 2;
    let crop = big.crop(crate::frame::Rect::new(x0, y0, x0 + spec.w as i32, y0 + spec.h as i32));
    if crop.is_empty() {
        return None;
    }
    Some(features(&crop, spec.w, spec.h, spec.feat, spec.pool))
}

fn reference_classes(spec: &Spec, kind: &str, canvas: f32) -> Vec<IconClass> {
    let keys: Vec<String> = match kind {
        "sub" => SUB_ICONS.iter().map(|(k, _)| k.to_string()).collect(),
        "special" => SPECIAL_ICONS.iter().map(|(k, _)| k.to_string()).collect(),
        _ => ABILITIES.iter().map(|k| k.to_string()).collect(),
    };
    keys.into_iter()
        .filter_map(|k| {
            let rel = icon_file(if kind == "ability" { "ability" } else { kind }, &k)?;
            let f = reference(spec, &rel, canvas, [28, 28, 28])?;
            Some(IconClass { key: k, n: 0, f })
        })
        .collect()
}

/// Score of a crop's features against the class `key` (0 when the class is not known).
fn score_of(set: &IconSet, f: &[f32], key: &str) -> f32 {
    set.index(key).map(|i| sim(f, &set.classes[i].f, set.feat.parts())).unwrap_or(0.0)
}

fn permutations(n: usize) -> Vec<Vec<usize>> {
    fn rec(n: usize, cur: &mut Vec<usize>, used: &mut Vec<bool>, out: &mut Vec<Vec<usize>>) {
        if cur.len() == n {
            out.push(cur.clone());
            return;
        }
        for i in 0..n {
            if !used[i] {
                used[i] = true;
                cur.push(i);
                rec(n, cur, used, out);
                cur.pop();
                used[i] = false;
            }
        }
    }
    let mut out = Vec::new();
    rec(n, &mut Vec::new(), &mut vec![false; n], &mut out);
    out
}

/// The map's sets: weapon, sub, special, ability.
struct MapSets {
    w: IconSet,
    s: IconSet,
    p: IconSet,
    a: IconSet,
}

impl MapSets {
    fn set(&self, f: usize) -> &IconSet {
        match f {
            0 => &self.w,
            1 => &self.s,
            2 => &self.p,
            _ => &self.a,
        }
    }
}

/// Features of every map row's fields, nominal position (None: row not shown).
type RowFeats = Vec<[Option<Vec<f32>>; 6]>;

fn map_row_feats(items: &[MapItem], specs: &[Spec; 4]) -> Vec<RowFeats> {
    items
        .par_iter()
        .map(|it| {
            (0..8)
                .map(|row| {
                    let mut out: [Option<Vec<f32>>; 6] = Default::default();
                    if it.shown[row] {
                        for f in 0..6 {
                            let spec = &specs[f.min(3)];
                            let (cx, cy) = map_centre(row, f);
                            out[f] = spec.set(Vec::new()).features_at(&it.img, 1.0, 1.0, cx, cy, 0, 0);
                        }
                    }
                    out
                })
                .collect()
        })
        .collect()
}

/// Pair each battle's ally rows (1-3) and opponent rows (4-7) with its players: per battle and team,
/// the permutation whose icons fit best over all frames. Returns per item and row the player's kit
/// index in its team (row 0: 0) and per battle-team the margin of the best permutation per frame.
fn assign_rows(items: &[MapItem], rf: &[RowFeats], sets: &MapSets, use_weapon: bool) -> (Vec<[Option<usize>; 8]>, HashMap<(String, usize, usize), f32>) {
    let mut by_battle: BTreeMap<(String, usize), Vec<usize>> = BTreeMap::new();
    for (i, it) in items.iter().enumerate() {
        by_battle.entry((it.session.clone(), it.battle)).or_default().push(i);
    }
    let results: Vec<((String, usize), [Option<Vec<usize>>; 2], [f32; 2])> = by_battle
        .into_par_iter()
        .map(|(key, idx)| {
            let mut perms_out: [Option<Vec<usize>>; 2] = [None, None];
            let mut margins = [0f32; 2];
            for (t, rows) in [(0usize, 1..4usize), (1, 4..8)] {
                let kits = if t == 0 { &items[idx[0]].allies } else { &items[idx[0]].enemies };
                let n = rows.len();
                if kits.len() != n {
                    continue;
                }
                // score[r][p]: how well player p's icons fit row r over the battle's frames
                let mut score = vec![vec![0f32; n]; n];
                let mut frames = 0usize;
                for &i in &idx {
                    let mut any = false;
                    for (ri, row) in rows.clone().enumerate() {
                        let Some(fs) = rf[i].get(row) else { continue };
                        for p in 0..n {
                            for f in 0..6 {
                                if f == 0 && !use_weapon {
                                    continue;
                                }
                                let Some(x) = &fs[f] else { continue };
                                any = true;
                                let lab = kits[p].map_label(f);
                                if !lab.is_empty() {
                                    score[ri][p] += score_of(sets.set(f), x, lab);
                                }
                            }
                        }
                    }
                    frames += any as usize;
                }
                if frames == 0 {
                    continue;
                }
                let mut totals: Vec<(f32, Vec<usize>)> = permutations(n).into_iter().map(|pm| ((0..n).map(|r| score[r][pm[r]]).sum::<f32>(), pm)).collect();
                totals.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
                margins[t] = (totals[0].0 - totals.get(1).map_or(0.0, |x| x.0)) / frames as f32;
                perms_out[t] = Some(totals[0].1.clone());
            }
            (key, perms_out, margins)
        })
        .collect();
    let mut perm_of: HashMap<(String, usize), [Option<Vec<usize>>; 2]> = HashMap::new();
    let mut margin: HashMap<(String, usize, usize), f32> = HashMap::new();
    for (k, p, m) in results {
        margin.insert((k.0.clone(), k.1, 0), m[0]);
        margin.insert((k.0.clone(), k.1, 1), m[1]);
        perm_of.insert(k, p);
    }
    let out = items
        .iter()
        .map(|it| {
            let mut a: [Option<usize>; 8] = [None; 8];
            a[0] = Some(0);
            if let Some(p) = perm_of.get(&(it.session.clone(), it.battle)) {
                if let Some(pm) = &p[0] {
                    for r in 0..3 {
                        a[1 + r] = Some(pm[r]);
                    }
                }
                if let Some(pm) = &p[1] {
                    for r in 0..4 {
                        a[4 + r] = Some(pm[r]);
                    }
                }
            }
            a
        })
        .collect();
    (out, margin)
}

/// The kit of item `it`'s row `row` under assignment `a`.
fn row_kit<'a>(it: &'a MapItem, row: usize, a: &[Option<usize>; 8]) -> Option<&'a Kit> {
    let p = a[row]?;
    match row {
        0 => Some(&it.me),
        1..=3 => it.allies.get(p),
        _ => it.enemies.get(p),
    }
}

/// Learn the map's four sets from assigned rows (only battles whose pairing margin reaches `min_margin`).
fn learn_map(items: &[MapItem], rf: &[RowFeats], asg: &[[Option<usize>; 8]], margin: &HashMap<(String, usize, usize), f32>, min_margin: f32, specs: &[Spec; 4], skip_fold: Option<(usize, &HashMap<String, usize>)>) -> MapSets {
    let mut per: [Vec<(&str, &[f32])>; 4] = Default::default();
    for (i, it) in items.iter().enumerate() {
        if let Some((f, fold)) = skip_fold {
            if fold.get(&it.session) == Some(&f) {
                continue;
            }
        }
        for row in 0..8 {
            if row > 0 {
                let t = if row < 4 { 0 } else { 1 };
                if margin.get(&(it.session.clone(), it.battle, t)).map_or(true, |m| *m < min_margin) {
                    continue;
                }
            }
            let Some(k) = row_kit(it, row, &asg[i]) else { continue };
            for f in 0..6 {
                if let Some(x) = &rf[i][row][f] {
                    per[f.min(3)].push((k.map_label(f), x.as_slice()));
                }
            }
        }
    }
    let mk = |j: usize| specs[j].set(means(per[j].iter().map(|(k, f)| (*k, *f)), specs[j].feat.parts()));
    MapSets { w: mk(0), s: mk(1), p: mk(2), a: mk(3) }
}

/// Mask points of `imgs` relative to `anchor`: pixels dark (or light) in at least `share` of them.
fn mask_from(imgs: &[(&Frame, (f32, f32))], region: (i32, i32, i32, i32), dark: bool, share: f32, max_points: usize) -> Vec<(i16, i16)> {
    let (x0, y0, x1, y1) = region;
    let mut pts = Vec::new();
    for dy in y0..=y1 {
        for dx in x0..=x1 {
            let mut ok = 0usize;
            let mut n = 0usize;
            for (img, (ax, ay)) in imgs {
                let (x, y) = ((ax + dx as f32) as i64, (ay + dy as f32) as i64);
                if x < 0 || y < 0 || x as usize >= img.width || y as usize >= img.height {
                    continue;
                }
                n += 1;
                let p = img.px(x as usize, y as usize);
                let v = p[0].max(p[1]).max(p[2]);
                ok += ((dark && v < 70) || (!dark && v > 110)) as usize;
            }
            if n > 0 && ok as f32 >= share * n as f32 {
                pts.push((dx as i16, dy as i16));
            }
        }
    }
    if pts.len() > max_points {
        let step = pts.len() as f32 / max_points as f32;
        pts = (0..max_points).map(|i| pts[(i as f32 * step) as usize]).collect();
    }
    pts
}

/// Held-out reading of samples: per sample (best class, its score, the runner-up's, right?) with
/// the classes learnt on the other folds. `allowed` restricts the classes (a piece's abilities).
fn held_out(spec: &Spec, samples: &[Sample], fold_of: &HashMap<String, usize>, shift: i32) -> Vec<(String, f32, f32, bool)> {
    let fx: Vec<Option<Vec<f32>>> = samples.par_iter().map(|s| feats(spec, s)).collect();
    let mut out = vec![(String::new(), 0f32, 0f32, false); samples.len()];
    for fold in 0..5 {
        let train: Vec<(&str, &[f32])> = samples.iter().zip(&fx).filter(|(s, _)| fold_of.get(s.session) != Some(&fold)).filter_map(|(s, f)| Some((s.label.as_str(), f.as_deref()?))).collect();
        let set = spec.set(means(train.into_iter(), spec.feat.parts()));
        let test: Vec<usize> = (0..samples.len()).filter(|&i| fold_of.get(samples[i].session) == Some(&fold)).collect();
        let res: Vec<(usize, (String, f32, f32, bool))> = test
            .par_iter()
            .filter_map(|&i| {
                let s = &samples[i];
                let sims = set.sims_at(s.img, 1.0, 1.0, s.c.0, s.c.1, shift);
                let allowed = |k: &str| s.slot >= 9 || ability_allowed(k, s.piece, s.slot);
                let mut best: Option<(usize, f32)> = None;
                let mut second = 0f32;
                for (k, &v) in sims.iter().enumerate() {
                    if !allowed(&set.classes[k].key) {
                        continue;
                    }
                    match best {
                        Some((_, b)) if v <= b => second = second.max(v),
                        _ => {
                            if let Some((_, b)) = best {
                                second = second.max(b);
                            }
                            best = Some((k, v));
                        }
                    }
                }
                let (k, v) = best?;
                let key = set.classes[k].key.clone();
                let right = key == s.label;
                Some((i, (key, v, second, right)))
            })
            .collect();
        for (i, r) in res {
            out[i] = r;
        }
    }
    out
}

/// The offset (dx, dy), within `range` reference pixels, that brings the crops of one icon place
/// closest to the classes shared by all places of that kind (`classes`: their mean features). Every
/// place is brought onto the same templates, so the crops of all places line up with each other
/// (a margin within one place alone let a place dominated by one class drift off).
fn align_to(spec: &Spec, samples: &[Sample], classes: &[IconClass], range: i32) -> (f32, f32) {
    let ix: HashMap<&str, usize> = classes.iter().enumerate().map(|(i, c)| (c.key.as_str(), i)).collect();
    let parts = spec.feat.parts();
    let mut best = ((0f32, 0f32), f32::MIN);
    for dy in -range..=range {
        for dx in -range..=range {
            let v: Vec<f32> = samples
                .par_iter()
                .filter_map(|s| {
                    let own = *ix.get(s.label.as_str())?;
                    let f = spec.set(Vec::new()).features_at(s.img, 1.0, 1.0, s.c.0 + dx as f32, s.c.1 + dy as f32, 0, 0)?;
                    Some(sim(&f, &classes[own].f, parts))
                })
                .collect();
            let mean = v.iter().sum::<f32>() / v.len().max(1) as f32;
            // (a tie keeps the place nearest to where it was)
            let mean = mean - 1e-4 * (dx.abs() + dy.abs()) as f32;
            if mean > best.1 {
                best = ((dx as f32, dy as f32), mean);
            }
        }
    }
    best.0
}

/// Align icon places: `places` (one list of samples per place, each with its set index) are moved
/// twice onto the classes their sets share. Returns the offset of every place.
fn align_places(specs: &[Spec], places: &[(usize, Vec<Sample>)], range: i32) -> Vec<(f32, f32)> {
    let mut off = vec![(0f32, 0f32); places.len()];
    for _ in 0..2 {
        let mut per: Vec<Vec<(String, Vec<f32>)>> = vec![Vec::new(); specs.len()];
        for (k, (set, ss)) in places.iter().enumerate() {
            let sp = &specs[*set];
            let fx: Vec<(String, Vec<f32>)> = ss
                .par_iter()
                .filter_map(|s| Some((s.label.clone(), sp.set(Vec::new()).features_at(s.img, 1.0, 1.0, s.c.0 + off[k].0, s.c.1 + off[k].1, 0, 0)?)))
                .collect();
            per[*set].extend(fx);
        }
        let classes: Vec<Vec<IconClass>> = (0..specs.len()).map(|j| means(per[j].iter().map(|(k, f)| (k.as_str(), f.as_slice())), specs[j].feat.parts())).collect();
        for (k, (set, ss)) in places.iter().enumerate() {
            if ss.len() < 30 {
                continue;
            }
            let moved: Vec<Sample> = ss.iter().map(|s| Sample { c: (s.c.0 + off[k].0, s.c.1 + off[k].1), ..s.clone() }).collect();
            let (dx, dy) = align_to(&specs[*set], &moved, &classes[*set], range);
            off[k] = (off[k].0 + dx, off[k].1 + dy);
        }
    }
    off
}

/// Debugging: `S3_GEAR_DUMP=<dir>` saves the misread crops of each set (enlarged 4x, with a margin)
/// as `<dir>/<set>/<label>__<read>__<n>.png`.
fn dump_misread(name: &str, held: &[(String, f32, f32, bool)], samples: &[Sample], spec: &Spec) {
    let Ok(dir) = std::env::var("S3_GEAR_DUMP") else { return };
    let d = std::path::Path::new(&dir).join(name);
    let _ = std::fs::create_dir_all(&d);
    let mut n: HashMap<(String, String), usize> = HashMap::new();
    for (h, s) in held.iter().zip(samples) {
        if h.3 || h.0.is_empty() {
            continue;
        }
        let k = n.entry((s.label.clone(), h.0.clone())).or_insert(0);
        *k += 1;
        if *k > 6 {
            continue;
        }
        let (w, hh) = (spec.w as i32 + 12, spec.h as i32 + 12);
        let x1 = (s.c.0 - w as f32 / 2.0).round() as i32;
        let y1 = (s.c.1 - hh as f32 / 2.0).round() as i32;
        let c = s.img.crop(crate::frame::Rect::new(x1, y1, x1 + w, y1 + hh));
        if c.is_empty() {
            continue;
        }
        let big = c.resize(c.width * 4, c.height * 4);
        let _ = crate::frame::save_png(&big, &d.join(format!("{}__{}__{}_{}.png", s.label, h.0, s.group.replace('#', "_"), k)));
    }
}

/// Confusions of held-out readings: the most frequent (label -> read) pairs.
fn confusions(held: &[(String, f32, f32, bool)], samples: &[Sample], n: usize) -> String {
    let mut c: HashMap<(&str, &str), usize> = HashMap::new();
    for (h, s) in held.iter().zip(samples) {
        if !h.3 && !h.0.is_empty() {
            *c.entry((s.label.as_str(), h.0.as_str())).or_insert(0) += 1;
        }
    }
    let mut v: Vec<_> = c.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    v.iter().take(n).map(|((a, b), k)| format!("{a}->{b} {k}")).collect::<Vec<_>>().join(", ")
}

/// As `held_out`, with classes the training folds lack taken from `fallback` crops of the other
/// folds (another screen showing the same icons at about the same size: the player's own gear
/// panel has only the abilities the player wears; the death screens show everyone's).
fn held_out_with(spec: &Spec, samples: &[Sample], fallback: &[Sample], fold_of: &HashMap<String, usize>, shift: i32) -> Vec<(String, f32, f32, bool)> {
    let fx: Vec<Option<Vec<f32>>> = samples.par_iter().map(|s| feats(spec, s)).collect();
    let fb: Vec<Option<Vec<f32>>> = fallback.par_iter().map(|s| feats(spec, s)).collect();
    let mut out = vec![(String::new(), 0f32, 0f32, false); samples.len()];
    for fold in 0..5 {
        let train: Vec<(&str, &[f32])> = samples.iter().zip(&fx).filter(|(s, _)| fold_of.get(s.session) != Some(&fold)).filter_map(|(s, f)| Some((s.label.as_str(), f.as_deref()?))).collect();
        let extra: Vec<(&str, &[f32])> = fallback.iter().zip(&fb).filter(|(s, _)| fold_of.get(s.session) != Some(&fold)).filter_map(|(s, f)| Some((s.label.as_str(), f.as_deref()?))).collect();
        let set = spec.set(with_fallback(means(train.into_iter(), spec.feat.parts()), means(extra.into_iter(), spec.feat.parts())));
        let test: Vec<usize> = (0..samples.len()).filter(|&i| fold_of.get(samples[i].session) == Some(&fold)).collect();
        let res: Vec<(usize, (String, f32, f32, bool))> = test
            .par_iter()
            .filter_map(|&i| {
                let s = &samples[i];
                let sims = set.sims_at(s.img, 1.0, 1.0, s.c.0, s.c.1, shift);
                let mut best: Option<(usize, f32)> = None;
                let mut second = 0f32;
                for (k, &v) in sims.iter().enumerate() {
                    if s.slot < 9 && !ability_allowed(&set.classes[k].key, s.piece, s.slot) {
                        continue;
                    }
                    match best {
                        Some((_, b)) if v <= b => second = second.max(v),
                        _ => {
                            if let Some((_, b)) = best {
                                second = second.max(b);
                            }
                            best = Some((k, v));
                        }
                    }
                }
                let (k, v) = best?;
                let key = set.classes[k].key.clone();
                let right = key == s.label;
                Some((i, (key, v, second, right)))
            })
            .collect();
        for (i, r) in res {
            out[i] = r;
        }
    }
    out
}

/// `own` classes, plus those of `extra` that `own` lacks.
fn with_fallback(own: Vec<IconClass>, extra: Vec<IconClass>) -> Vec<IconClass> {
    let mut out = own;
    for c in extra {
        if !out.iter().any(|o| o.key == c.key) {
            out.push(IconClass { n: 0, ..c });
        }
    }
    out
}

/// Thresholds (min score, min margin) keeping held-out readings `precision` right, reading the most.
fn thresholds(held: &[(String, f32, f32, bool)], precision: f64) -> (f32, f32, usize, usize) {
    let mut pick = (1.0f32, 1.0f32, 0usize, 0usize);
    for ms in [0.50f32, 0.55, 0.60, 0.65, 0.70, 0.75, 0.80, 0.85] {
        for mm in [0.0f32, 0.005, 0.01, 0.02, 0.03, 0.05, 0.08, 0.12, 0.16] {
            let kept: Vec<_> = held.iter().filter(|h| !h.0.is_empty() && h.1 >= ms && h.1 - h.2 >= mm).collect();
            let right = kept.iter().filter(|h| h.3).count();
            if !kept.is_empty() && right as f64 >= precision * kept.len() as f64 && kept.len() > pick.2 {
                pick = (ms, mm, kept.len(), right);
            }
        }
    }
    pick
}

fn pct(a: usize, b: usize) -> f64 {
    (1000.0 * a as f64 / b.max(1) as f64).round() / 10.0
}

/// Held-out accuracy of the readings and the voted result per group (a battle's row, a death):
/// (single readings right %, read %, right % of read, groups: right, wrong, unread).
fn report_set(name: &str, held: &[(String, f32, f32, bool)], samples: &[Sample], th: (f32, f32, usize, usize), progress: &mut dyn FnMut(&str)) -> Value {
    let n = held.iter().filter(|h| !h.0.is_empty()).count();
    let ok = held.iter().filter(|h| h.3).count();
    // votes per group of the confident readings
    let mut groups: HashMap<&str, (HashMap<&str, (u32, f32)>, &str)> = HashMap::new();
    for (h, s) in held.iter().zip(samples) {
        let e = groups.entry(s.group.as_str()).or_insert_with(|| (HashMap::new(), s.label.as_str()));
        if !h.0.is_empty() && h.1 >= th.0 && h.1 - h.2 >= th.1 {
            let v = e.0.entry(h.0.as_str()).or_insert((0, 0.0));
            v.0 += 1;
            v.1 += h.1;
        }
    }
    let (mut g_ok, mut g_bad, mut g_none) = (0usize, 0usize, 0usize);
    for (votes, label) in groups.values() {
        match votes.iter().max_by(|a, b| a.1 .0.cmp(&b.1 .0).then(a.1 .1.partial_cmp(&b.1 .1).unwrap())) {
            Some((k, _)) if k == label => g_ok += 1,
            Some(_) => g_bad += 1,
            None => g_none += 1,
        }
    }
    // the groups without a confident reading, decided by the most frequent reading of all
    let mut all: HashMap<&str, (HashMap<&str, u32>, &str, bool)> = HashMap::new();
    for (h, s) in held.iter().zip(samples) {
        let e = all.entry(s.group.as_str()).or_insert_with(|| (HashMap::new(), s.label.as_str(), false));
        if !h.0.is_empty() {
            *e.0.entry(h.0.as_str()).or_insert(0) += 1;
            if h.1 >= th.0 && h.1 - h.2 >= th.1 {
                e.2 = true;
            }
        }
    }
    let (mut f_ok, mut f_bad) = (0usize, 0usize);
    for (votes, label, confident) in all.values() {
        if *confident {
            continue;
        }
        if let Some((k, _)) = votes.iter().max_by_key(|x| x.1) {
            if k == label { f_ok += 1 } else { f_bad += 1 }
        }
    }
    if f_ok + f_bad > 0 {
        progress(&format!("    unread groups by the most frequent reading: {f_ok} right, {f_bad} wrong"));
    }
    progress(&format!(
        "  {name}: {} crops, right {:.1} %; read {:.1} % (score >= {}, margin >= {}), {:.2} % of those right; per {}: {} right, {} wrong, {} unread",
        n, pct(ok, n), pct(th.2, n), th.0, th.1, 100.0 * th.3 as f64 / th.2.max(1) as f64, if name.starts_with("map") { "battle and player" } else if name.starts_with("death") { "death" } else { "battle" }, g_ok, g_bad, g_none
    ));
    json!({"crops": n, "right": pct(ok, n), "read": pct(th.2, n), "read_right": (10000.0 * th.3 as f64 / th.2.max(1) as f64).round() / 100.0,
           "min_score": th.0, "min_margin": th.1, "groups": {"right": g_ok, "wrong": g_bad, "unread": g_none}})
}

/// Learn the gear readers from `dir` (index.jsonl and the crops of tools/gear_gt.py), leaving out the
/// sessions in `exclude` (to measure a whole session through the live pipeline afterwards).
pub fn train(dir: &Path, exclude: &[String], progress: &mut dyn FnMut(&str)) -> Result<GearIcons> {
    let index = std::fs::read_to_string(dir.join("index.jsonl"))?;
    let rows: Vec<Value> = index.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|r| !exclude.iter().any(|e| r["session"].as_str() == Some(e.as_str()))).collect();
    let load = |r: &Value| -> Option<Frame> { load_image(&dir.join(r["file"].as_str()?)).ok().map(|x| x.0) };
    let sess = |r: &Value| r["session"].as_str().unwrap_or_default().to_string();
    let battle = |r: &Value| r["battle"].as_u64().unwrap_or(0) as usize;
    let kits = |v: &Value| -> Vec<Kit> { v.as_array().map(|a| a.iter().map(kit).collect()).unwrap_or_default() };
    let mut maps: Vec<MapItem> = rows
        .par_iter()
        .filter(|r| r["kind"] == "map")
        .filter_map(|r| Some(MapItem { session: sess(r), battle: battle(r), img: load(r)?, me: kit(&r["me"]), allies: kits(&r["allies"]), enemies: kits(&r["enemies"]), shown: [false; 8] }))
        .collect();
    // deaths: frames of one death share its number (session, battle, time)
    let mut death_ids: HashMap<String, usize> = HashMap::new();
    let mut deaths: Vec<DeathItem> = Vec::new();
    {
        let loaded: Vec<(String, DeathItem)> = rows
            .par_iter()
            .filter(|r| r["kind"] == "death")
            .filter_map(|r| {
                let key = format!("{}#{}#{}", sess(r), battle(r), r["death_t"].as_f64().unwrap_or(0.0));
                let cause = r["cause"]["key"].as_str().map(str::to_string);
                Some((key, DeathItem { session: sess(r), death: 0, img: load(r)?, enemies: kits(&r["enemies"]), cause, shown: false }))
            })
            .collect();
        for (k, mut d) in loaded {
            let n = death_ids.len();
            d.death = *death_ids.entry(k).or_insert(n);
            deaths.push(d);
        }
    }
    let mut posts: Vec<PostItem> = rows
        .par_iter()
        .filter(|r| r["kind"] == "post")
        .filter_map(|r| Some(PostItem { session: sess(r), battle: battle(r), img: load(r)?, me: kit(&r["me"]), shown: false }))
        .collect();
    progress(&format!("{} map frames, {} death screen frames ({} deaths), {} gear panels", maps.len(), deaths.len(), death_ids.len(), posts.len()));
    if maps.len() < 100 {
        bail!("too few map frames in {}", dir.display());
    }
    let mut sessions: Vec<String> = maps.iter().map(|m| m.session.clone()).collect();
    sessions.sort();
    sessions.dedup();
    let fold_of: HashMap<String, usize> = sessions.iter().enumerate().map(|(i, s)| (s.clone(), i % 5)).collect();

    // ---------------------------------------------------------------- masks: when a part is shown
    let tag_imgs: Vec<(&Frame, (f32, f32))> = maps.iter().flat_map(|m| (0..4).map(move |r| (&m.img, map_anchor(r)))).collect();
    let panel_imgs: Vec<(&Frame, (f32, f32))> = maps.iter().flat_map(|m| (4..8).map(move |r| (&m.img, map_anchor(r)))).collect();
    let tag_mask = Mask { points: mask_from(&tag_imgs, (-128, -18, 80, 18), true, 0.90, 400), dark: true, min_frac: 0.9 };
    let panel_mask = Mask { points: mask_from(&panel_imgs, (-128, -18, 80, 18), true, 0.90, 400), dark: true, min_frac: 0.9 };
    let d_anchor = death_centre(0, 0);
    let death_imgs: Vec<(&Frame, (f32, f32))> = deaths.iter().map(|d| (&d.img, d_anchor)).collect();
    let death_mask = Mask { points: mask_from(&death_imgs, (-38, -30, 140, 155), true, 0.80, 400), dark: true, min_frac: 0.9 };
    let p_anchor = post_centre(0, 0);
    let post_imgs: Vec<(&Frame, (f32, f32))> = posts.iter().map(|d| (&d.img, p_anchor)).collect();
    let post_mask = Mask { points: mask_from(&post_imgs, (-44, -40, 512, 20), false, 0.90, 400), dark: false, min_frac: 0.9 };
    // the other half of each panel's check: the gear panel's dark discs, the death panel's light rims
    let post_dark_mask = Mask { points: mask_from(&post_imgs, (-44, -40, 512, 20), true, 0.90, 400), dark: true, min_frac: 0.85 };
    let death_light_mask = Mask { points: mask_from(&death_imgs, (-38, -30, 140, 155), false, 0.90, 300), dark: false, min_frac: 0.7 };
    let hist = |v: &[f32]| -> String {
        let mut h = [0usize; 11];
        for x in v {
            h[(x * 10.0).floor().clamp(0.0, 10.0) as usize] += 1;
        }
        format!("{h:?}")
    };
    let tag_fr: Vec<f32> = tag_imgs.iter().map(|(im, (x, y))| tag_mask.frac(im, 1.0, 1.0, *x, *y)).collect();
    let panel_fr: Vec<f32> = panel_imgs.iter().map(|(im, (x, y))| panel_mask.frac(im, 1.0, 1.0, *x, *y)).collect();
    let death_fr: Vec<f32> = death_imgs.iter().map(|(im, (x, y))| death_mask.frac(im, 1.0, 1.0, *x, *y)).collect();
    let post_fr: Vec<f32> = post_imgs.iter().map(|(im, (x, y))| if post_dark_mask.frac(im, 1.0, 1.0, *x, *y) >= post_dark_mask.min_frac { post_mask.frac(im, 1.0, 1.0, *x, *y) } else { 0.0 }).collect();
    let death_fr: Vec<f32> = death_imgs.iter().enumerate().map(|(i, (im, (x, y)))| if death_light_mask.points.is_empty() || death_light_mask.frac(im, 1.0, 1.0, *x, *y) >= death_light_mask.min_frac { death_fr[i] } else { 0.0 }).collect();
    progress(&format!("second masks: gear panel dark discs {} points, death panel light rims {} points", post_dark_mask.points.len(), death_light_mask.points.len()));
    progress(&format!(
        "masks: tag {} points {}, panel {} points {}, death {} points {}, post {} points {} (share of samples per tenth of the mask seen)",
        tag_mask.points.len(), hist(&tag_fr), panel_mask.points.len(), hist(&panel_fr), death_mask.points.len(), hist(&death_fr), post_mask.points.len(), hist(&post_fr)
    ));
    // the X over a splatted player's row: pixels off the icons that are light in some frames and
    // dark in others (the bar is always dark; the X is drawn over it in the team's colour)
    let mut cross_masks: Vec<Mask> = Vec::new();
    let mut cross_fr: Vec<Vec<f32>> = Vec::new();
    for row in 0..8 {
        let (ax, ay) = map_anchor(row);
        let icon = |dx: i32, dy: i32| -> bool {
            (0..6).any(|f| {
                let (cx, cy) = map_icons(row)[f];
                let (hw, hh) = match f {
                    0 => (21.0, 15.0),
                    1 | 2 => (14.0, 14.0),
                    _ => (18.0, 18.0),
                };
                (dx as f32 - cx).abs() <= hw && (dy as f32 - cy).abs() <= hh
            })
        };
        // per pixel off the icons: is it light (frame by frame)
        // (inside the bar: the opponents' strips also take in the panel's team-tinted gaps and
        // the bars' rounded ends)
        let (yr, x0, x1) = if row < 4 { (19, -131, 83) } else { (16, -118, 72) };
        let cand: Vec<(i16, i16)> = (-yr..=yr).flat_map(|dy| (x0..=x1).map(move |dx| (dx as i16, dy as i16))).filter(|&(dx, dy)| !icon(dx as i32, dy as i32)).collect();
        let light: Vec<Vec<bool>> = cand
            .par_iter()
            .map(|&(dx, dy)| {
                let (x, y) = ((ax + dx as f32) as usize, (ay + dy as f32) as usize);
                maps.iter().map(|m| {
                    let p = m.img.px(x, y);
                    p[0].max(p[1]).max(p[2]) > 110
                }).collect()
            })
            .collect();
        let share: Vec<f32> = light.iter().map(|l| l.iter().filter(|b| **b).count() as f32 / l.len().max(1) as f32).collect();
        // first guess: the pixels light most often (the X; a splatted player's bar is sometimes
        // drawn lighter, at a lower rate), then the frames crossed out by them, then the pixels light
        // in those frames and dark in the others
        let mut sorted = share.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let p95 = sorted.get(sorted.len() * 95 / 100).copied().unwrap_or(0.0);
        let mut sel: Vec<usize> = (0..cand.len()).filter(|&j| share[j] >= (0.5 * p95).max(0.04) && share[j] <= 0.97).collect();
        let mut crossed: Vec<bool> = vec![false; maps.len()];
        for _ in 0..3 {
            if sel.is_empty() {
                break;
            }
            for i in 0..maps.len() {
                crossed[i] = sel.iter().filter(|&&j| light[j][i]).count() as f32 >= 0.5 * sel.len() as f32;
            }
            let nc = crossed.iter().filter(|c| **c).count().max(1) as f32;
            let nu = crossed.iter().filter(|c| !**c).count().max(1) as f32;
            let next: Vec<usize> = (0..cand.len())
                .filter(|&j| {
                    let pc = (0..maps.len()).filter(|&i| crossed[i] && light[j][i]).count() as f32 / nc;
                    let pu = (0..maps.len()).filter(|&i| !crossed[i] && light[j][i]).count() as f32 / nu;
                    pc >= 0.8 && pu <= 0.2
                })
                .collect();
            if next.is_empty() {
                break;
            }
            sel = next;
        }
        let mut pts: Vec<(i16, i16)> = sel.iter().map(|&j| cand[j]).collect();
        if pts.len() > 400 {
            let step = pts.len() as f32 / 400.0;
            pts = (0..400).map(|i| pts[(i as f32 * step) as usize]).collect();
        }
        let m = Mask { points: pts, dark: false, min_frac: 0.5 };
        cross_fr.push(maps.iter().map(|it| m.frac(&it.img, 1.0, 1.0, ax, ay)).collect());
        cross_masks.push(m);
    }
    progress(&format!(
        "crossed out (share of frames per tenth of the X seen light): {}",
        (0..8).map(|r| format!("row {r} ({} px) {}", cross_masks[r].points.len(), hist(&cross_fr[r]))).collect::<Vec<_>>().join("; ")
    ));
    for (i, m) in maps.iter_mut().enumerate() {
        for r in 0..8 {
            let fr = if r < 4 { tag_fr[i * 4 + r] } else { panel_fr[i * 4 + r - 4] };
            m.shown[r] = fr >= if r < 4 { tag_mask.min_frac } else { panel_mask.min_frac } && cross_fr[r][i] < cross_masks[r].min_frac;
        }
    }
    for (i, d) in deaths.iter_mut().enumerate() {
        d.shown = death_fr[i] >= death_mask.min_frac;
    }
    for (i, p) in posts.iter_mut().enumerate() {
        p.shown = post_fr[i] >= post_mask.min_frac;
    }
    let shown_rows: usize = maps.iter().map(|m| m.shown.iter().filter(|s| **s).count()).sum();
    progress(&format!("rows shown {shown_rows} of {}; death panels shown {} of {}; gear panels {} of {}", maps.len() * 8, deaths.iter().filter(|d| d.shown).count(), deaths.len(), posts.iter().filter(|p| p.shown).count(), posts.len()));

    // ---------------------------------------------------------------- the map: pairing and sets
    let map_specs: [Spec; 4] = [
        Spec { w: 36, h: 24, feat: Feat::MaxMin, pool: 2 },
        Spec { w: 22, h: 22, feat: Feat::MaxMin, pool: 2 },
        Spec { w: 22, h: 22, feat: Feat::MaxMin, pool: 2 },
        Spec { w: 24, h: 24, feat: Feat::Rgb, pool: 2 },
    ];
    let rf = map_row_feats(&maps, &map_specs);
    let boot = MapSets {
        w: map_specs[0].set(Vec::new()),
        s: map_specs[1].set(reference_classes(&map_specs[1], "sub", 22.0)),
        p: map_specs[2].set(reference_classes(&map_specs[2], "special", 22.0)),
        a: map_specs[3].set(reference_classes(&map_specs[3], "ability", 26.0)),
    };
    let (mut asg, mut margin) = assign_rows(&maps, &rf, &boot, false);
    let agree = |a: &[[Option<usize>; 8]], b: &[[Option<usize>; 8]]| a.iter().zip(b).map(|(x, y)| (1..8).filter(|&r| x[r] == y[r]).count()).sum::<usize>() as f64 / (a.len() * 7).max(1) as f64;
    let ms: Vec<f32> = margin.values().copied().collect();
    progress(&format!("pairing 0 (reference icons): margin per frame median {:.3}", median(&ms)));
    for round in 1..=3 {
        let sets = learn_map(&maps, &rf, &asg, &margin, if round == 1 { median(&ms) } else { 0.02 }, &map_specs, None);
        let (a2, m2) = assign_rows(&maps, &rf, &sets, true);
        let ms2: Vec<f32> = m2.values().copied().collect();
        progress(&format!("pairing {round}: {:.1} % of rows as before, margin per frame median {:.3}, under 0.05: {} of {}", 100.0 * agree(&asg, &a2), median(&ms2), ms2.iter().filter(|m| **m < 0.05).count(), ms2.len()));
        asg = a2;
        margin = m2;
    }
    // the final pairing of each fold from the others (no session pairs its own rows by what it taught)
    let mut final_asg = asg.clone();
    let mut final_margin = margin.clone();
    for fold in 0..5 {
        let sets = learn_map(&maps, &rf, &asg, &margin, 0.02, &map_specs, Some((fold, &fold_of)));
        let (a2, m2) = assign_rows(&maps, &rf, &sets, true);
        for (i, it) in maps.iter().enumerate() {
            if fold_of.get(&it.session) == Some(&fold) {
                final_asg[i] = a2[i];
                for t in 0..2 {
                    if let Some(m) = m2.get(&(it.session.clone(), it.battle, t)) {
                        final_margin.insert((it.session.clone(), it.battle, t), *m);
                    }
                }
            }
        }
    }
    progress(&format!("pairing from the other folds: {:.1} % of rows as with all folds", 100.0 * agree(&asg, &final_asg)));
    let min_pair = 0.02f32;
    // the rows with their players (pairings with a clear margin), and their labelled crops
    let mut recs: Vec<RowRec> = Vec::new();
    for (i, it) in maps.iter().enumerate() {
        for row in 0..8 {
            if !it.shown[row] {
                continue;
            }
            if row > 0 && final_margin.get(&(it.session.clone(), it.battle, if row < 4 { 0 } else { 1 })).map_or(true, |m| *m < min_pair) {
                continue;
            }
            let Some(k) = row_kit(it, row, &final_asg[i]) else { continue };
            recs.push(RowRec { img: &it.img, row, kit: k, session: &it.session, group: format!("{}#{}#{}", it.session, it.battle, row) });
        }
    }
    // each icon place where its crops are the most distinct (the layout constants are within a few px)
    let mut centres: Vec<[(f32, f32); 6]> = (0..8).map(|row| std::array::from_fn(|f| map_centre(row, f))).collect();
    {
        let mut places: Vec<(usize, Vec<Sample>)> = Vec::new();
        for row in 0..8 {
            for f in 0..6 {
                let ss: Vec<Sample> = recs
                    .iter()
                    .filter(|r| r.row == row && !r.kit.map_label(f).is_empty())
                    .map(|r| Sample { img: r.img, c: centres[row][f], label: r.kit.map_label(f).to_string(), session: r.session, group: String::new(), piece: 0, slot: 9 })
                    .collect();
                places.push((f.min(3), ss));
            }
        }
        let off = align_places(&map_specs, &places, 2);
        let mut shifts = Vec::new();
        for row in 0..8 {
            for f in 0..6 {
                let (dx, dy) = off[row * 6 + f];
                centres[row][f] = (centres[row][f].0 + dx, centres[row][f].1 + dy);
                shifts.push(format!("{row}.{f}:{dx:+.0}{dy:+.0}"));
            }
        }
        progress(&format!("map icon places moved by {}", shifts.join(" ")));
    }
    let mut map_samples: [Vec<Sample>; 4] = Default::default();
    for r in &recs {
        for f in 0..6 {
            let label = r.kit.map_label(f);
            if label.is_empty() {
                continue;
            }
            map_samples[f.min(3)].push(Sample { img: r.img, c: centres[r.row][f], label: label.to_string(), session: r.session, group: format!("{}#{}", r.group, f), piece: f.saturating_sub(3), slot: if f >= 3 { 0 } else { 9 } });
        }
    }

    // ---------------------------------------------------------------- configurations and accuracy
    let mut report = serde_json::Map::new();
    let pick_spec = |name: &str, base: Spec, samples: &[Sample], options: &[Spec], progress: &mut dyn FnMut(&str)| -> Spec {
        let mut best = (base, -1.0f64);
        for o in std::iter::once(&base).chain(options.iter()) {
            let h = held_out(o, samples, &fold_of, 1);
            let acc = h.iter().filter(|x| x.3).count() as f64 / h.len().max(1) as f64;
            progress(&format!("  {name} {}x{} {:?} pool {}: {:.2} % right", o.w, o.h, o.feat, o.pool, 100.0 * acc));
            if acc > best.1 {
                best = (*o, acc);
            }
        }
        best.0
    };
    progress("map (held out by session):");
    let names = ["map_weapon", "map_sub", "map_special", "map_ability"];
    let mut final_specs = map_specs;
    let ab_options = [
        Spec { w: 24, h: 24, feat: Feat::Rgb, pool: 1 },
        Spec { w: 24, h: 24, feat: Feat::MaxMin, pool: 2 },
        Spec { w: 26, h: 26, feat: Feat::Rgb, pool: 2 },
        Spec { w: 20, h: 20, feat: Feat::Rgb, pool: 1 },
    ];
    final_specs[3] = pick_spec("map_ability", map_specs[3], &map_samples[3], &ab_options, progress);
    final_specs[0] = pick_spec("map_weapon", map_specs[0], &map_samples[0], &[Spec { w: 36, h: 24, feat: Feat::MaxMin, pool: 1 }, Spec { w: 40, h: 26, feat: Feat::MaxMin, pool: 2 }], progress);
    let mut sets_out: Vec<IconSet> = Vec::new();
    let kit_weight = 0.5f32;
    // weapons with the same kit told apart by a discriminant of their icons
    let pairs = same_kit_pairs(&map_samples[0]);
    let mut kit_pairs: Vec<KitPair> = Vec::new();
    for j in 0..4 {
        let h = if j == 0 {
            let (mut h, pair_of) = held_out_kit_pairs(&final_specs, &recs, &map_samples, &centres, &fold_of, kit_weight, &pairs);
            // per pair: the P from which its held-out decisions are 99 % right
            let mut p_min = vec![1.01f32; pairs.len()];
            for (k, (a, b)) in pairs.iter().enumerate() {
                let mut v: Vec<(f32, bool)> = h.iter().zip(&pair_of).filter_map(|(x, p)| p.filter(|p| p.0 == k).map(|p| (p.1, x.3))).collect();
                v.sort_by(|x, y| y.0.partial_cmp(&x.0).unwrap());
                let mut ok = 0usize;
                for (i, (c, r)) in v.iter().enumerate() {
                    ok += *r as usize;
                    if ok as f64 >= 0.99 * (i + 1) as f64 {
                        p_min[k] = *c;
                    }
                }
                let sure = v.iter().filter(|x| x.0 >= p_min[k]).count();
                progress(&format!("  same kit {a} / {b}: {} readings, {} right, sure from P {:.2}: {} of them", v.len(), v.iter().filter(|x| x.1).count(), p_min[k], sure));
            }
            // as the reader gives them: a pair's decision is sure from its P
            for (x, p) in h.iter_mut().zip(&pair_of) {
                if let Some((k, c)) = p {
                    x.2 = if *c >= p_min[*k] { x.1 - 1.0 } else { x.1 };
                }
            }
            let fx: Vec<Option<Vec<f32>>> = map_samples[0].par_iter().map(|s| feats(&final_specs[0], s)).collect();
            kit_pairs = pairs
                .iter()
                .enumerate()
                .filter_map(|(k, (a, b))| fit_pair(&map_samples[0], &fx, a, b, None).map(|(w, bias)| KitPair { a: a.clone(), b: b.clone(), w: w.iter().map(|v| (v * 1e5).round() / 1e5).collect(), bias, p_min: p_min[k] }))
                .collect();
            h
        } else {
            held_out(&final_specs[j], &map_samples[j], &fold_of, 1)
        };
        let th = thresholds(&h, 0.99);
        report.insert(names[j].into(), report_set(names[j], &h, &map_samples[j], th, progress));
        let cs = if j == 0 { recs.iter().filter(|r| !r.kit.weapon.is_empty()).map(|r| Sample { img: r.img, c: (0.0, 0.0), label: r.kit.weapon.clone(), session: r.session, group: String::new(), piece: 0, slot: 9 }).collect::<Vec<_>>() } else { map_samples[j].clone() };
        progress(&format!("    confused: {}", confusions(&h, &cs, 12)));
        if j > 0 {
            dump_misread(names[j], &h, &map_samples[j], &final_specs[j]);
        } else {
            let ws: Vec<Sample> = recs.iter().filter(|r| !r.kit.weapon.is_empty()).map(|r| Sample { img: r.img, c: centres[r.row][0], label: r.kit.weapon.clone(), session: r.session, group: r.group.clone(), piece: 0, slot: 9 }).collect();
            dump_misread(names[j], &h, &ws, &final_specs[j]);
        }
        let fx: Vec<(String, Vec<f32>)> = map_samples[j].par_iter().filter_map(|s| Some((s.label.clone(), feats(&final_specs[j], s)?))).collect();
        let mut set = final_specs[j].set(means(fx.iter().map(|(k, f)| (k.as_str(), f.as_slice())), final_specs[j].feat.parts()));
        set.min_score = th.0;
        set.min_margin = th.1;
        sets_out.push(set);
    }

    // ---------------------------------------------------------------- the death screen
    let death_specs = [Spec { w: 30, h: 30, feat: Feat::Rgb, pool: 2 }, Spec { w: 22, h: 22, feat: Feat::Rgb, pool: 2 }];
    let mut death_sets: [Option<IconSet>; 2] = [None, None];
    let mut death_centres: Vec<[(f32, f32); 4]> = Vec::new();
    // the death screens' labelled crops (main, sub), for the gear panel's classes the player never wore
    let mut death_samples: [Vec<Sample>; 2] = Default::default();
    let mut death_report = Value::Null;
    if deaths.iter().filter(|d| d.shown).count() >= 50 {
        // bootstrap with the map's abilities (their size), then the death screen's own icons
        let ab_spec = Spec { w: final_specs[3].w, h: final_specs[3].h, feat: final_specs[3].feat, pool: final_specs[3].pool };
        let map_ab = &sets_out[3];
        let mut killer_of: HashMap<usize, (usize, f32)> = HashMap::new();
        let mut sets: [IconSet; 2] = [map_ab.clone(), map_ab.clone()];
        let mut specs = [ab_spec, ab_spec];
        for round in 0..3 {
            // per death: how well each opponent's gear fits its frames
            let mut fit: HashMap<usize, Vec<f32>> = HashMap::new();
            let mut nfr: HashMap<usize, usize> = HashMap::new();
            for d in deaths.iter().filter(|d| d.shown && d.enemies.len() == 4) {
                let e = fit.entry(d.death).or_insert_with(|| vec![0.0; 4]);
                *nfr.entry(d.death).or_insert(0) += 1;
                for p in 0..3 {
                    for k in 0..4 {
                        let set = &sets[(k > 0) as usize];
                        let sp = &specs[(k > 0) as usize];
                        let f = if round == 0 {
                            let r = if k == 0 { 38.0 / 32.0 } else { 28.0 / 32.0 };
                            feats_crop(sp, &d.img, death_centre(p, k), (sp.w as f32 * r).round() as usize, (sp.h as f32 * r).round() as usize)
                        } else {
                            sp.set(Vec::new()).features_at(&d.img, 1.0, 1.0, death_centre(p, k).0, death_centre(p, k).1, 0, 0)
                        };
                        let Some(f) = f else { continue };
                        for (j, en) in d.enemies.iter().enumerate() {
                            let lab = &en.gear[p][k];
                            if !lab.is_empty() {
                                e[j] += score_of(set, &f, lab);
                            }
                        }
                    }
                }
                // the cause: an opponent whose kit lacks it did not splat the player
                if let Some(c) = &d.cause {
                    for (j, en) in d.enemies.iter().enumerate() {
                        if ![&en.weapon, &en.sub, &en.special].iter().any(|k| *k == c) {
                            e[j] -= 2.0;
                        }
                    }
                }
            }
            killer_of.clear();
            for (death, f) in &fit {
                let n = *nfr.get(death).unwrap_or(&1) as f32;
                let mut idx: Vec<usize> = (0..4).collect();
                idx.sort_by(|a, b| f[*b].partial_cmp(&f[*a]).unwrap());
                killer_of.insert(*death, (idx[0], (f[idx[0]] - f[idx[1]]) / n));
            }
            let mut per: [Vec<(String, Vec<f32>)>; 2] = Default::default();
            let next = [death_specs[0], death_specs[1]];
            for d in deaths.iter().filter(|d| d.shown) {
                let Some((j, m)) = killer_of.get(&d.death) else { continue };
                if *m < 0.3 {
                    continue;
                }
                for p in 0..3 {
                    for k in 0..4 {
                        let lab = &d.enemies[*j].gear[p][k];
                        if lab.is_empty() {
                            continue;
                        }
                        let sp = &next[(k > 0) as usize];
                        if let Some(f) = sp.set(Vec::new()).features_at(&d.img, 1.0, 1.0, death_centre(p, k).0, death_centre(p, k).1, 0, 0) {
                            per[(k > 0) as usize].push((lab.clone(), f));
                        }
                    }
                }
            }
            let ms: Vec<f32> = killer_of.values().map(|x| x.1).collect();
            progress(&format!("death screens, pairing {round}: {} deaths, margin median {:.3}, {} under 0.3", killer_of.len(), median(&ms), ms.iter().filter(|m| **m < 0.3).count()));
            for j in 0..2 {
                sets[j] = next[j].set(means(per[j].iter().map(|(k, f)| (k.as_str(), f.as_slice())), next[j].feat.parts()));
                specs[j] = next[j];
            }
        }
        // labelled samples (deaths paired with a clear margin), each icon place aligned
        let mut dc: Vec<[(f32, f32); 4]> = (0..3).map(|p| std::array::from_fn(|k| death_centre(p, k))).collect();
        let paired: Vec<(&DeathItem, usize)> = deaths.iter().filter(|d| d.shown).filter_map(|d| killer_of.get(&d.death).filter(|(_, m)| *m >= 0.3).map(|(j, _)| (d, *j))).collect();
        {
            let mut places: Vec<(usize, Vec<Sample>)> = Vec::new();
            for p in 0..3 {
                for k in 0..4 {
                    let ss: Vec<Sample> = paired.iter().filter(|(d, j)| !d.enemies[*j].gear[p][k].is_empty()).map(|(d, j)| Sample { img: &d.img, c: dc[p][k], label: d.enemies[*j].gear[p][k].clone(), session: &d.session, group: String::new(), piece: p, slot: k }).collect();
                    places.push(((k > 0) as usize, ss));
                }
            }
            let off = align_places(&death_specs, &places, 2);
            for p in 0..3 {
                for k in 0..4 {
                    let (dx, dy) = off[p * 4 + k];
                    dc[p][k] = (dc[p][k].0 + dx, dc[p][k].1 + dy);
                }
            }
        }
        let mut ds: [Vec<Sample>; 2] = Default::default();
        for (d, j) in &paired {
            for p in 0..3 {
                for k in 0..4 {
                    let lab = &d.enemies[*j].gear[p][k];
                    if lab.is_empty() {
                        continue;
                    }
                    ds[(k > 0) as usize].push(Sample { img: &d.img, c: dc[p][k], label: lab.clone(), session: &d.session, group: format!("{}#{}#{}", d.death, p, k), piece: p, slot: k });
                }
            }
        }
        death_centres = dc.iter().map(|c| std::array::from_fn(|k| (c[k].0 + DEATH_ORIGIN.0, c[k].1 + DEATH_ORIGIN.1))).collect();
        death_samples = ds.clone();
        progress("death screen (held out by session):");
        let mut rep = serde_json::Map::new();
        for j in 0..2 {
            let name = ["death_main", "death_sub"][j];
            let opts = if j == 0 { vec![Spec { w: 30, h: 30, feat: Feat::Rgb, pool: 1 }, Spec { w: 26, h: 26, feat: Feat::Rgb, pool: 2 }] } else { vec![Spec { w: 22, h: 22, feat: Feat::Rgb, pool: 1 }, Spec { w: 20, h: 20, feat: Feat::Rgb, pool: 1 }] };
            let spec = pick_spec(name, death_specs[j], &ds[j], &opts, progress);
            let h = held_out(&spec, &ds[j], &fold_of, 1);
            let th = thresholds(&h, 0.99);
            rep.insert(name.into(), report_set(name, &h, &ds[j], th, progress));
            progress(&format!("    confused: {}", confusions(&h, &ds[j], 10)));
            let fx: Vec<(String, Vec<f32>)> = ds[j].par_iter().filter_map(|s| Some((s.label.clone(), feats(&spec, s)?))).collect();
            let mut set = spec.set(means(fx.iter().map(|(k, f)| (k.as_str(), f.as_slice())), spec.feat.parts()));
            set.min_score = th.0;
            set.min_margin = th.1;
            death_sets[j] = Some(set);
        }
        let ms: Vec<f32> = killer_of.values().map(|x| x.1).collect();
        rep.insert("deaths".into(), json!({"frames": deaths.len(), "shown": deaths.iter().filter(|d| d.shown).count(), "deaths": death_ids.len(), "paired": ms.iter().filter(|m| **m >= 0.3).count()}));
        death_report = Value::Object(rep);
    }

    // ---------------------------------------------------------------- the gear panel after the battle
    let mut post_sets: [Option<IconSet>; 2] = [None, None];
    let mut post_centres: Vec<[(f32, f32); 4]> = Vec::new();
    let mut post_report = Value::Null;
    if posts.iter().filter(|p| p.shown).count() >= 30 {
        let post_specs = [Spec { w: 28, h: 28, feat: Feat::Rgb, pool: 2 }, Spec { w: 22, h: 22, feat: Feat::Rgb, pool: 2 }];
        let mut pc: Vec<[(f32, f32); 4]> = (0..3).map(|p| std::array::from_fn(|k| post_centre(p, k))).collect();
        {
            let mut places: Vec<(usize, Vec<Sample>)> = Vec::new();
            for p in 0..3 {
                for k in 0..4 {
                    let ss: Vec<Sample> = posts.iter().filter(|it| it.shown && !it.me.gear[p][k].is_empty()).map(|it| Sample { img: &it.img, c: pc[p][k], label: it.me.gear[p][k].clone(), session: &it.session, group: String::new(), piece: p, slot: k }).collect();
                    places.push(((k > 0) as usize, ss));
                }
            }
            let off = align_places(&post_specs, &places, 2);
            for p in 0..3 {
                for k in 0..4 {
                    let (dx, dy) = off[p * 4 + k];
                    pc[p][k] = (pc[p][k].0 + dx, pc[p][k].1 + dy);
                }
            }
        }
        post_centres = pc.iter().map(|c| std::array::from_fn(|k| (c[k].0 + POST_ORIGIN.0, c[k].1 + POST_ORIGIN.1))).collect();
        let mut ps: [Vec<Sample>; 2] = Default::default();
        for it in posts.iter().filter(|p| p.shown) {
            for p in 0..3 {
                for k in 0..4 {
                    let lab = &it.me.gear[p][k];
                    if lab.is_empty() {
                        continue;
                    }
                    ps[(k > 0) as usize].push(Sample { img: &it.img, c: pc[p][k], label: lab.clone(), session: &it.session, group: format!("{}#{}#{}#{}", it.session, it.battle, p, k), piece: p, slot: k });
                }
            }
        }
        progress("gear panel after the battle (held out by session):");
        let mut rep = serde_json::Map::new();
        for j in 0..2 {
            let name = ["post_main", "post_sub"][j];
            let opts = if j == 0 { vec![Spec { w: 28, h: 28, feat: Feat::Rgb, pool: 1 }] } else { vec![Spec { w: 22, h: 22, feat: Feat::Rgb, pool: 1 }] };
            let spec = pick_spec(name, post_specs[j], &ps[j], &opts, progress);
            let h = held_out_with(&spec, &ps[j], &death_samples[j], &fold_of, 1);
            let th = thresholds(&h, 0.99);
            rep.insert(name.into(), report_set(name, &h, &ps[j], th, progress));
            progress(&format!("    confused: {}", confusions(&h, &ps[j], 10)));
            dump_misread(name, &h, &ps[j], &spec);
            let fx: Vec<(String, Vec<f32>)> = ps[j].par_iter().filter_map(|s| Some((s.label.clone(), feats(&spec, s)?))).collect();
            let fb: Vec<(String, Vec<f32>)> = death_samples[j].par_iter().filter_map(|s| Some((s.label.clone(), feats(&spec, s)?))).collect();
            let own = means(fx.iter().map(|(k, f)| (k.as_str(), f.as_slice())), spec.feat.parts());
            let mut set = spec.set(with_fallback(own, means(fb.iter().map(|(k, f)| (k.as_str(), f.as_slice())), spec.feat.parts())));
            set.min_score = th.0;
            set.min_margin = th.1;
            post_sets[j] = Some(set);
        }
        post_report = Value::Object(rep);
    }

    let [map_weapon, map_sub, map_special, map_ability]: [IconSet; 4] = sets_out.try_into().map_err(|_| anyhow::anyhow!("map sets"))?;
    let n_battles = maps.iter().map(|m| (&m.session, m.battle)).collect::<std::collections::HashSet<_>>().len();
    report.insert("death".into(), death_report);
    report.insert("post".into(), post_report);
    report.insert("data".into(), json!({"map_frames": maps.len(), "battles": n_battles, "sessions": sessions.len(), "rows_shown": shown_rows}));
    let [death_main, death_sub] = death_sets;
    let [post_main, post_sub] = post_sets;
    Ok(GearIcons {
        version: 1,
        map_weapon,
        map_sub,
        map_special,
        map_ability,
        death_main,
        death_sub,
        post_main,
        post_sub,
        kit_weight,
        tag_mask,
        panel_mask,
        death_mask,
        post_mask,
        post_dark_mask,
        death_light_mask,
        map_centres: centres
            .iter()
            .enumerate()
            .map(|(row, c)| std::array::from_fn(|f| (MAP_ROWS[row].0 + c[f].0 - STRIP_L, MAP_ROWS[row].1 + c[f].1 - (STRIP_H / 2.0 + STRIP_H * row as f32))))
            .collect(),
        death_centres,
        post_centres,
        cross_masks,
        kit_pairs,
        report: Value::Object(report),
    })
}

fn median(v: &[f32]) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    s[s.len() / 2]
}
