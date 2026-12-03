//! Learning a field's font from harvested samples (the crop and what OCR read): each line aligned
//! with its text, the glyphs of one character averaged into a few prototypes (k-means), the
//! network that tells look-alikes apart, the thresholds; `build_fonts` for every field.

use super::*;

/// One aligned glyph of a training line.
pub(super) struct GlyphSample {
    band: usize,
    s: usize,
    e: usize,
    ch: String,
    /// the window where the character's mean template fits best, at the template's width
    v: Vec<f32>,
    own: f32,
}

/// Train a field's network on its aligned glyphs: one output per character with at least 30
/// samples (whole words excluded), inputs shifted by up to a column and a row.
pub(super) fn train_net(field: Field, bands: &[(Vec<char>, Vec<bool>, Band)], gs: &[GlyphSample], glyphs: &[Glyph]) -> Option<GlyphNet> {
    let mut count: HashMap<&str, usize> = HashMap::new();
    for g in gs {
        *count.entry(g.ch.as_str()).or_insert(0) += 1;
    }
    let mut classes: Vec<String> = count
        .iter()
        .filter(|(c, n)| **n >= 30 && c.chars().count() == 1 && !('\u{E000}'..='\u{F8FF}').contains(&c.chars().next().unwrap_or(' ')))
        .map(|(c, _)| c.to_string())
        .collect();
    if classes.len() < 2 {
        return None;
    }
    classes.sort();
    let widest = glyphs.iter().filter(|g| classes.contains(&g.ch)).map(|g| g.w).max().unwrap_or(H);
    let win = widest + 4;
    // at most 1500 samples of a character (the common digits would otherwise dominate the time)
    let mut per: HashMap<usize, usize> = HashMap::new();
    let samples: Vec<(usize, f32, usize)> = gs
        .iter()
        .filter_map(|g| {
            let c = classes.iter().position(|x| *x == g.ch)?;
            let n = per.entry(c).or_insert(0);
            *n += 1;
            (*n <= 1500).then_some((g.band, (g.s + g.e) as f32 / 2.0, c))
        })
        .collect();
    let mut mlp = crate::mlp::Mlp::new(H * win, 64, classes.len(), 17);
    let acc = mlp.train(samples.len(), 14, 0.01, 23, |i, rng| {
        let (bi, centre, y) = samples[i];
        let dx = rng.below(3) as f32 - 1.0;
        let dy = match rng.below(4) {
            0 => -1,
            1 => 1,
            _ => 0,
        };
        (glyph_window(&bands[bi].2, centre + dx, win, dy), y)
    });
    eprintln!("{}: network over {} characters, {} samples, window {win}: training accuracy {:.2}%", field.name(), classes.len(), samples.len(), acc * 100.0);
    Some(GlyphNet { classes, win, mlp })
}

/// Learn a field's glyphs from labelled crops: align, average per character, align again with the
/// averages (a few rounds). Characters seen fewer than `min_n` times are left out.
pub fn learn(field: Field, samples: &[(String, Frame)], rounds: usize, min_n: usize) -> GlyphSet {
    if spotted(field) {
        return learn_spot(field, samples, rounds, min_n);
    }
    let ink = Ink::for_field(field);
    let rows = rows_for(field);
    let words = crate::vocab::field_words(field);
    // a word is as wide as its characters
    let prior = |c: char| -> f32 {
        match crate::vocab::token_word(c, &words) {
            Some(w) => w.chars().map(width_prior).sum::<f32>().max(1.0),
            None => width_prior(c),
        }
    };
    // characters of each label, and whether a space comes before each
    let bands: Vec<(Vec<char>, Vec<bool>, Band)> = samples
        .iter()
        .filter_map(|(text, crop)| {
            let mut chars = Vec::new();
            let mut space_before = Vec::new();
            let mut sp = false;
            for c in crate::vocab::tokenize(text.trim(), &words) {
                if c.is_whitespace() {
                    sp = true;
                } else {
                    chars.push(c);
                    space_before.push(sp);
                    sp = false;
                }
            }
            field_band(field, crop, ink, rows).map(|b| (chars, space_before, b))
        })
        .filter(|(c, _, _)| !c.is_empty())
        .collect();
    let mut gaps_plain: Vec<usize> = Vec::new();
    let mut gaps_space: Vec<usize> = Vec::new();
    let mut templates: HashMap<String, Glyph> = HashMap::new();
    // group widths of each character in the previous round (the template window follows them)
    let mut obs_w: HashMap<String, usize> = HashMap::new();
    for round in 0..rounds.max(1) {
        let mut acc: HashMap<String, (Vec<f32>, usize, usize)> = HashMap::new(); // ch -> (sum, width, n)
        let mut word_w: HashMap<String, Vec<usize>> = HashMap::new(); // word -> group widths
        let mut this_w: HashMap<String, Vec<usize>> = HashMap::new(); // char -> group widths
        let mut used = 0;
        let last_round = round + 1 == rounds.max(1);
        for (chars, space_before, band) in &bands {
            let k = line_scale(band, chars, &templates, &prior);
            let line_prior = |c: char| prior(c) * k;
            let Some((segs, corr)) = align(band, chars, &templates, &line_prior) else { continue };
            // with templates, only confident alignments teach (a misread label is skipped); a whole
            // word is long and its few samples sit on varied scenery: a lower bar
            let is_word = chars.len() == 1 && crate::vocab::token_word(chars[0], &words).is_some();
            if round > 0 && corr < if is_word { 0.4 } else { 0.55 } {
                continue;
            }
            used += 1;
            if last_round {
                for i in 1..segs.len() {
                    let gap = segs[i].0.saturating_sub(segs[i - 1].1);
                    if space_before[i] { gaps_space.push(gap) } else { gaps_plain.push(gap) }
                }
            }
            for (i, &(s, _e)) in segs.iter().enumerate() {
                let ch = chars[i].to_string();
                // one window width per character: its template's, or (first round) its prior plus a
                // margin; the window starts at the glyph's first ink column
                this_w.entry(ch.clone()).or_default().push(_e - s);
                let base = templates.get(&ch).map(|g| g.w).unwrap_or((line_prior(chars[i]) * H as f32).round() as usize + 3);
                let gw = base.max(obs_w.get(&ch).map_or(0, |w| w + 2)).max(1);
                let entry = acc.entry(ch.clone()).or_insert_with(|| (vec![0f32; H * gw], gw, 0));
                if entry.1 != gw {
                    continue;
                }
                if crate::vocab::token_word(chars[i], &words).is_some() {
                    // a word: its group resampled to the template width
                    for (k, v) in resample_cols(band, s, _e, gw).into_iter().enumerate() {
                        entry.0[k] += v;
                    }
                    entry.2 += 1;
                    word_w.entry(ch).or_default().push(_e - s);
                    continue;
                }
                // where the window goes: with a template, where it fits best near the group's start or
                // centre; in the first round, at the group's first ink column
                let x0 = match templates.get(&ch) {
                    Some(t) => {
                        let centred = s as i32 + ((_e - s) as i32 - gw as i32) / 2;
                        let mut best = (f32::MIN, s as i32);
                        for base in [s as i32, centred] {
                            for dx in -3..=3 {
                                let x = base + dx;
                                if x >= 0 && (x as usize) + gw <= band.w {
                                    let r = t.ncc(band, x as usize);
                                    if r > best.0 {
                                        best = (r, x);
                                    }
                                }
                            }
                        }
                        best.1
                    }
                    None => s as i32,
                };
                // the glyph's own columns only: a neighbour inside the window would become part of
                // a narrow glyph's template ("1" followed by "0")
                for y in 0..H {
                    for x in 0..gw {
                        let bx = x0 + x as i32;
                        if bx >= s as i32 && bx < _e as i32 && (bx as usize) < band.w {
                            entry.0[y * gw + x] += band.at(bx as usize, y);
                        }
                    }
                }
                entry.2 += 1;
            }
        }
        let mut next = HashMap::new();
        for (ch, (sum, gw, n)) in acc {
            if n < min_n {
                continue;
            }
            let is_word = ch.chars().next().map_or(false, |c| crate::vocab::token_word(c, &words).is_some());
            let mean: Vec<f32> = sum.iter().map(|v| v / n as f32).collect();
            // a word's template takes the median width of its groups
            let (mean, gw) = match word_w.get_mut(&ch) {
                Some(ws) if is_word && !ws.is_empty() => {
                    ws.sort_unstable();
                    let mw = ws[ws.len() / 2].max(4);
                    let tmp = Band { w: gw, data: mean };
                    (resample_cols(&tmp, 0, gw, mw), mw)
                }
                _ => (mean, gw),
            };
            let data: Vec<u8> = mean.iter().map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8).collect();
            // trim blank columns at both ends (the widths settle on the glyph's ink)
            let colsum = |x: usize| (0..H).map(|y| data[y * gw + x] as u32).sum::<u32>();
            let mut a = 0;
            while a < gw && colsum(a) < 40 {
                a += 1;
            }
            let mut b = gw;
            while b > a + 1 && colsum(b - 1) < 40 {
                b -= 1;
            }
            let nw = (b - a).max(1);
            let mut d2 = vec![0u8; H * nw];
            for y in 0..H {
                d2[y * nw..(y + 1) * nw].copy_from_slice(&data[y * gw + a..y * gw + a + nw]);
            }
            let mut g = Glyph { ch: ch.clone(), w: nw, data: d2, n, word: is_word, zn: Vec::new() };
            g.prepare();
            next.insert(ch, g);
        }
        eprintln!("{}: round {round}: {used}/{} lines aligned, {} glyphs", field.name(), bands.len(), next.len());
        templates = next;
        obs_w = this_w
            .into_iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(c, mut v)| {
                v.sort_unstable();
                (c, v[v.len() / 2])
            })
            .collect();
    }
    // several prototypes per character: k-means of the aligned samples (white on blue, pale on
    // orange, blurred) — one mean blurs exactly the strokes that tell 5, 6 and 8 apart
    let mut gs: Vec<GlyphSample> = Vec::new();
    let mut dropped_label = 0usize;
    for (bi, (chars, _, band)) in bands.iter().enumerate() {
        let Some((segs, corr)) = align(band, chars, &templates, &prior) else { continue };
        if corr < 0.6 {
            continue;
        }
        for (i, &(s, e)) in segs.iter().enumerate() {
            let ch = chars[i].to_string();
            let Some(t) = templates.get(&ch) else { continue };
            // the window where the template fits this sample best (a word: its group resampled)
            let gw = t.w;
            let mut best = (f32::MIN, 0usize);
            let mut word_v: Option<Vec<f32>> = None;
            if t.word {
                let v = resample_cols(band, s, e, gw);
                best = (t.ncc_window(&v), s);
                word_v = Some(v);
            } else {
                let centred = s as i32 + ((e - s) as i32 - gw as i32) / 2;
                for base in [s as i32, centred] {
                    for dx in -2..=2 {
                        let x = base + dx;
                        if x >= 0 && (x as usize) + gw <= band.w {
                            let r = t.ncc(band, x as usize);
                            if r > best.0 {
                                best = (r, x as usize);
                            }
                        }
                    }
                }
            }
            if best.0 < 0.6 {
                continue;
            }
            // another character's mean fits better: OCR misread the label, or the glyph is
            // ambiguous (blurred mid-change); either way it would teach the wrong shape
            let other = templates
                .iter()
                .filter(|(c, _)| **c != ch)
                .map(|(_, g)| group_score(g, band, s, e))
                .fold(f32::MIN, f32::max);
            // a small alphabet (digits) has distinct means: a near tie is suspect; with many look-alike
            // kana a near tie is normal, only a clearly better other character is
            let margin = if templates.len() > 20 { -0.03 } else { 0.02 };
            if other > best.0 - margin {
                dropped_label += 1;
                continue;
            }
            let v = match word_v {
                Some(v) => v,
                None => {
                    let mut v = vec![0f32; H * gw];
                    for y in 0..H {
                        for x in 0..gw {
                            v[y * gw + x] = band.at(best.1 + x, y);
                        }
                    }
                    v
                }
            };
            gs.push(GlyphSample { band: bi, s, e, ch, v, own: best.0 });
        }
    }
    let mut glyphs: Vec<Glyph> = Vec::new();
    for (ch, t) in &templates {
        let idx: Vec<usize> = (0..gs.len()).filter(|&i| gs[i].ch == *ch).collect();
        let vs: Vec<Vec<f32>> = idx.iter().map(|&i| gs[i].v.clone()).collect();
        let own: Vec<f32> = idx.iter().map(|&i| gs[i].own).collect();
        let k = (vs.len() / 40).clamp(1, 6);
        if k <= 1 || vs.is_empty() {
            glyphs.push(t.clone());
            continue;
        }
        let min_cluster = min_n.max(vs.len() / 50);
        for (centre, n) in kmeans(&vs, &own, k, 8) {
            if n < min_cluster {
                continue;
            }
            let data: Vec<u8> = centre.iter().map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8).collect();
            let mut g = Glyph { ch: ch.clone(), w: t.w, data, n, word: t.word, zn: Vec::new() };
            g.prepare();
            glyphs.push(g);
        }
    }
    // prototypes that read other characters' training glyphs more often than their own go
    let mut dropped_proto = 0usize;
    for _pass in 0..2 {
        let mut right = vec![0usize; glyphs.len()];
        let mut wrong = vec![0usize; glyphs.len()];
        for g in &gs {
            let band = &bands[g.band].2;
            let mut best = (f32::MIN, usize::MAX);
            for (pi, p) in glyphs.iter().enumerate() {
                let r = group_score(p, band, g.s, g.e);
                if r > best.0 {
                    best = (r, pi);
                }
            }
            if best.1 == usize::MAX {
                continue;
            }
            if glyphs[best.1].ch == g.ch {
                right[best.1] += 1;
            } else {
                wrong[best.1] += 1;
            }
        }
        let before = glyphs.len();
        let mut keep = Vec::new();
        for (pi, p) in glyphs.into_iter().enumerate() {
            // the only prototype of its character stays (it is needed to read it at all)
            if wrong[pi] >= 3 && wrong[pi] * 2 > right[pi] {
                dropped_proto += 1;
                eprintln!("  {}: prototype {:?} (n {}) dropped: {} right, {} wrong", field.name(), p.ch, p.n, right[pi], wrong[pi]);
                continue;
            }
            keep.push(p);
        }
        // a character must keep one prototype
        glyphs = keep;
        for (ch, t) in &templates {
            if !glyphs.iter().any(|g| g.ch == *ch) {
                glyphs.push(t.clone());
            }
        }
        if glyphs.len() == before {
            break;
        }
    }
    eprintln!("{}: {} glyph samples ({} mislabelled or ambiguous left out), {} prototypes ({} dropped)", field.name(), gs.len(), dropped_label, glyphs.len(), dropped_proto);
    glyphs.sort_by(|a, b| a.ch.cmp(&b.ch));
    // a space: a gap between the usual letter spacing and the usual word gap (no labelled space in
    // the field: never)
    let med = |v: &mut Vec<usize>| -> Option<usize> {
        if v.is_empty() {
            return None;
        }
        v.sort_unstable();
        Some(v[v.len() / 2])
    };
    let space = match (med(&mut gaps_plain), med(&mut gaps_space)) {
        (Some(p), Some(sp)) if sp > p => (p + sp) / 2,
        (_, Some(sp)) => sp.saturating_sub(2).max(1),
        _ => NO_SPACE,
    };
    let net = train_net(field, &bands, &gs, &glyphs);
    // whole words get their text back
    for g in &mut glyphs {
        let mut cs = g.ch.chars();
        if let (Some(c), None) = (cs.next(), cs.next()) {
            if let Some(w) = crate::vocab::token_word(c, &words) {
                g.ch = w.to_string();
            }
        }
    }
    // true glyphs correlate 0.85-0.99; a stray edge (a flag outline) as a "1" around 0.6
    let mut set = GlyphSet { field, ink, glyphs, accept: crate::vocab::accept(field), space, net, rows, spot: None, class_of: Vec::new(), punct: Vec::new() };
    set.prepare();
    set
}

/// Learn a spotted field (`spotted`): its words are drawn right-aligned at one place, so a word's
/// template is the average of its samples cut where the text ends, at the word's width. The end
/// and each word's width start from the samples' ink (medians: scenery reaches into some
/// samples), then follow the samples' best correlations with the templates for a few rounds.
/// Words with fewer than `min_n` samples are left out.
pub(super) fn learn_spot(field: Field, samples: &[(String, Frame)], rounds: usize, min_n: usize) -> GlyphSet {
    let ink = Ink::for_field(field);
    let rows = rows_for(field);
    let words = crate::vocab::field_words(field);
    let mut by_word: Vec<(String, Vec<Band>)> = Vec::new();
    for (text, crop) in samples {
        let t = text.trim();
        if !words.iter().any(|w| w == t) {
            continue;
        }
        let Some(b) = field_band(field, crop, ink, rows) else { continue };
        match by_word.iter_mut().find(|(w, _)| w == t) {
            Some((_, v)) => v.push(b),
            None => by_word.push((t.to_string(), vec![b])),
        }
    }
    by_word.retain(|(_, v)| v.len() >= min_n);
    by_word.sort_by(|a, b| a.0.cmp(&b.0));
    let median = |mut v: Vec<f32>| -> Option<f32> {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        (!v.is_empty()).then(|| v[v.len() / 2])
    };
    // the text of a band: its ink pieces that follow each other with small gaps, the last run
    // (the text ends the line; scenery right of it is rare, left of it common)
    let text_run = |b: &Band| -> Option<(usize, usize)> {
        let col = b.col_ink();
        let ps: Vec<(usize, usize, f32, bool)> = pieces(&col, b.w.max(1)).into_iter().filter(|p| p.2 >= SPECK_INK).collect();
        let (mut s, e) = (ps.last()?.0, ps.last()?.1);
        for q in ps.iter().rev().skip(1) {
            if s - q.1 > H / 2 {
                break;
            }
            s = q.0;
        }
        Some((s, e))
    };
    let Some(mut end) = median(by_word.iter().flat_map(|(_, v)| v.iter()).filter_map(|b| text_run(b).map(|r| r.1 as f32)).collect()) else {
        return GlyphSet { field, ink, glyphs: Vec::new(), accept: crate::vocab::accept(field), space: NO_SPACE, net: None, rows, spot: None, class_of: Vec::new(), punct: Vec::new() };
    };
    let mut widths: Vec<f32> = by_word
        .iter()
        .map(|(_, v)| median(v.iter().filter_map(text_run).filter(|r| (r.1 as f32 - end).abs() <= SPOT_TOL).map(|r| end - r.0 as f32).collect()).unwrap_or(H as f32 * 4.0))
        .collect();
    let mut glyphs: Vec<Glyph> = Vec::new();
    for round in 0..rounds.max(1) {
        let mut ends: Vec<f32> = Vec::new();
        let mut next = Vec::new();
        for (wi, (word, bands)) in by_word.iter().enumerate() {
            let tw = widths[wi].round().max(4.0) as usize;
            let mut sum = vec![0f32; H * tw];
            let mut n = 0usize;
            let mut seen_w: Vec<f32> = Vec::new();
            for b in bands {
                // first round: cut at the medians; then where the template correlates best (wide
                // stretch: the first widths can be off by scenery)
                let (e, w) = match glyphs.get(wi) {
                    None => (end, widths[wi]),
                    Some(g) => {
                        let (r, e, w) = spot_score(g, b, Spot { end, tol: SPOT_TOL }, 0.1);
                        if r < 0.5 {
                            continue;
                        }
                        (e, w * tw as f32 / g.w as f32)
                    }
                };
                for (a, v) in sum.iter_mut().zip(resample_span(b, e - w, e, tw)) {
                    *a += v;
                }
                n += 1;
                ends.push(e);
                seen_w.push(w);
            }
            if n == 0 {
                next.push(glyphs.get(wi).cloned().unwrap_or(Glyph { ch: word.clone(), w: tw, data: vec![0; H * tw], n: 0, word: true, zn: Vec::new() }));
                continue;
            }
            let data: Vec<u8> = sum.iter().map(|v| (v / n as f32 * 255.0).round().clamp(0.0, 255.0) as u8).collect();
            let mut g = Glyph { ch: word.clone(), w: tw, data, n, word: true, zn: Vec::new() };
            g.prepare();
            next.push(g);
            if round > 0 {
                if let Some(m) = median(seen_w) {
                    widths[wi] = m;
                }
            }
        }
        glyphs = next;
        if round > 0 {
            if let Some(m) = median(ends) {
                end = m;
            }
        }
    }
    glyphs.retain(|g| g.n >= min_n);
    let mut set = GlyphSet { field, ink, glyphs, accept: crate::vocab::accept(field), space: NO_SPACE, net: None, rows, spot: Some(Spot { end, tol: SPOT_TOL }), class_of: Vec::new(), punct: Vec::new() };
    set.prepare();
    set
}

/// k-means of equally long vectors, compared after removing each vector's mean (like the
/// correlation the reader uses); returns the centres with their sizes.
pub(super) fn kmeans(vs: &[Vec<f32>], own: &[f32], k: usize, iters: usize) -> Vec<(Vec<f32>, usize)> {
    let d = vs[0].len();
    let zero_mean = |v: &[f32]| -> Vec<f32> {
        let m = v.iter().sum::<f32>() / d as f32;
        let mut z: Vec<f32> = v.iter().map(|x| x - m).collect();
        let n = z.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
        z.iter_mut().for_each(|x| *x /= n);
        z
    };
    let zs: Vec<Vec<f32>> = vs.iter().map(|v| zero_mean(v)).collect();
    // the first start is the most typical sample (best fit to the character's mean); later starts
    // are the samples farthest from every start so far, among the typical ones only (an outlier as
    // a start becomes a prototype of its own)
    let mut order: Vec<usize> = (0..zs.len()).collect();
    order.sort_by(|&a, &b| own[b].partial_cmp(&own[a]).unwrap_or(std::cmp::Ordering::Equal));
    let typical: Vec<usize> = order.iter().copied().take((zs.len() * 4 / 5).max(1)).collect();
    let mut centres: Vec<Vec<f32>> = vec![zs[order[0]].clone()];
    while centres.len() < k {
        let far = typical
            .iter()
            .copied()
            .max_by(|&a, &b| {
                let da = centres.iter().map(|c| dot(c, &zs[a])).fold(f32::MIN, f32::max);
                let db = centres.iter().map(|c| dot(c, &zs[b])).fold(f32::MIN, f32::max);
                db.partial_cmp(&da).unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or(0);
        centres.push(zs[far].clone());
    }
    let mut assign = vec![0usize; zs.len()];
    for _ in 0..iters {
        for (i, z) in zs.iter().enumerate() {
            assign[i] = (0..centres.len()).max_by(|&a, &b| dot(&centres[a], z).partial_cmp(&dot(&centres[b], z)).unwrap_or(std::cmp::Ordering::Equal)).unwrap_or(0);
        }
        for (c, centre) in centres.iter_mut().enumerate() {
            let mut sum = vec![0f32; d];
            let mut n = 0;
            for (i, z) in zs.iter().enumerate() {
                if assign[i] == c {
                    sum.iter_mut().zip(z).for_each(|(a, b)| *a += b);
                    n += 1;
                }
            }
            if n > 0 {
                *centre = zero_mean(&sum);
            }
        }
    }
    // the centres as ink images: the mean of each cluster's raw samples
    (0..centres.len())
        .map(|c| {
            let mut sum = vec![0f32; d];
            let mut n = 0;
            for (i, v) in vs.iter().enumerate() {
                if assign[i] == c {
                    sum.iter_mut().zip(v).for_each(|(a, b)| *a += b);
                    n += 1;
                }
            }
            (sum.iter().map(|x| x / n.max(1) as f32).collect(), n)
        })
        .filter(|(_, n)| *n > 0)
        .collect()
}

pub(super) fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Per-field result of `build_fonts`.
#[derive(Clone, Debug, Serialize)]
pub struct FieldReport {
    pub field: Field,
    pub train: usize,
    pub test: usize,
    pub glyphs: usize,
    /// held-out lines read exactly as their (canonical) label (spaces ignored)
    pub exact: f64,
    /// held-out lines whose reading means the same to the pipeline (the same weapon, stage, kill)
    pub meaning: f64,
    pub wrong: Vec<(String, String)>,
}

/// Learn the glyph sets of `fields` from every recorder run in `harvest`; one sample in five is
/// held out to measure how often the glyph reader agrees with OCR.
#[cfg(not(target_arch = "wasm32"))]
pub fn build_fonts(harvest: &std::path::Path, fields: &[Field], max_per_field: usize) -> anyhow::Result<(GlyphFonts, Vec<FieldReport>)> {
    let mut runs: Vec<String> = std::fs::read_dir(harvest)?
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".jsonl")).map(|s| s.to_string()))
        .collect();
    runs.sort();
    let mut by_field: HashMap<Field, Vec<(String, Frame)>> = HashMap::new();
    for run in &runs {
        for (s, f) in crate::text::load_samples(harvest, run)? {
            // the result panel's X power was recorded as x_power before it had its own field
            if !fields.contains(&s.field) && !(s.field == Field::XPower && fields.contains(&Field::XPowerResult)) {
                continue;
            }
            if let Some(label) = crate::vocab::canonical_label(s.field, &s.text, s.score) {
                // feed rows recorded before 2026-11-10 began with the splat icons (x 467-508)
                let f = if s.field == Field::Feed && f.width == 343 { f.crop(crate::frame::Rect::new(42, 0, 343, f.height as i32)) } else { f };
                // penalty boxes recorded before 2026-11-10 were too narrow (digits cut)
                if s.field == Field::Penalty && f.width < 80 {
                    continue;
                }
                // the lobby's X power box (220 wide, 235 since 2026-11-10) always shows "Xパワー:" before the number, even
                // when OCR left it out; the result panel (320 wide) shows the number alone: its own
                // field (recorded as x_power before 2026-11-10)
                // lobby boxes recorded before 2026-11-10 (220 wide) cut the decimal digit
                if s.field == Field::XPower && f.width < 230 {
                    continue;
                }
                let (field, label) = match s.field {
                    Field::XPower if f.width < 280 => (Field::XPower, label.trim_start_matches("Xパワー:").to_string()),
                    Field::XPower | Field::XPowerResult => (Field::XPowerResult, label.trim_start_matches("Xパワー:").to_string()),
                    other => (other, label),
                };
                if !fields.contains(&field) {
                    continue;
                }
                let v = by_field.entry(field).or_default();
                if v.len() < max_per_field {
                    v.push((label, f));
                }
            }
        }
    }
    let mut fonts = GlyphFonts::default();
    let mut reports = Vec::new();
    for &field in fields {
        let Some(all) = by_field.get(&field) else { continue };
        let (mut train, mut test) = (Vec::new(), Vec::new());
        for (i, s) in all.iter().enumerate() {
            if i % 5 == 4 { test.push(s.clone()) } else { train.push(s.clone()) }
        }
        let set = learn(field, &train, 4, 3);
        let norm = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
        let mut ok = 0;
        let mut same = 0;
        let mut wrong = Vec::new();
        let debug = std::env::var("S3_GLYPH_DEBUG").ok().map(std::path::PathBuf::from);
        for (text, crop) in &test {
            let got = set.read(crop).text;
            if crate::vocab::same_meaning(field, &got, text) {
                same += 1;
            }
            if norm(&got) == norm(text) {
                ok += 1;
            } else if wrong.len() < 40 {
                if let (Some(dir), Some(band)) = (&debug, set.band(crop)) {
                    let _ = std::fs::create_dir_all(dir);
                    let col = band.col_ink();
                    let ps = pieces(&col, set.split_width());
                    let mut img: Vec<u8> = band.data.iter().map(|v| (v * 255.0) as u8).collect();
                    for &(a, _, _, soft) in &ps {
                        for y in 0..H {
                            if y % 2 == 0 || !soft {
                                img[y * band.w + a] = 128;
                            }
                        }
                    }
                    // the crop (3x) above the band with its piece cuts (2x)
                    let (cw, chh) = (crop.width * 3, crop.height * 3);
                    let (bw, bh) = (band.w * 2, H * 2);
                    let mut out = Frame::zeros(cw.max(bw), chh + bh + 2);
                    for y in 0..chh {
                        for x in 0..cw {
                            out.set_px(x, y, crop.px(x / 3, y / 3));
                        }
                    }
                    for y in 0..bh {
                        for x in 0..bw {
                            let v = img[(y / 2) * band.w + x / 2];
                            out.set_px(x, chh + 2 + y, [v, v, v]);
                        }
                    }
                    let name = format!("{}_{}_{}_{}.png", field.name(), wrong.len(), text.replace(['/', ':', '+'], "_"), got.replace(['/', ':', '+'], "_"));
                    let _ = crate::frame::save_png(&out, &dir.join(name));
                    eprintln!("  debug {} {:?} -> {:?}: pieces {:?}", field.name(), text, got, ps.iter().map(|p| (p.0, p.1, p.3)).collect::<Vec<_>>());
                }
                wrong.push((text.clone(), got));
            }
        }
        let rep = FieldReport { field, train: train.len(), test: test.len(), glyphs: set.glyphs.len(), exact: ok as f64 / test.len().max(1) as f64, meaning: same as f64 / test.len().max(1) as f64, wrong };
        eprintln!("{}: {} train, {} test, {} glyphs, exact {:.1}%, same meaning {:.1}%", field.name(), rep.train, rep.test, rep.glyphs, rep.exact * 100.0, rep.meaning * 100.0);
        if field == Field::Feed {
            // every held-out feed label is a kill: how many of them the reading still calls one
            let kills = test.iter().filter(|(_, crop)| ["たおし", "おした", "おしだ", "おしE", "倒し"].iter().any(|k| set.read(crop).text.contains(k))).count();
            eprintln!("feed: read as a kill {kills} of {} ({:.1}%)", test.len(), kills as f64 * 100.0 / test.len().max(1) as f64);
        }
        reports.push(rep);
        fonts.sets.push(set);
    }
    fonts.prepare();
    Ok((fonts, reports))
}
