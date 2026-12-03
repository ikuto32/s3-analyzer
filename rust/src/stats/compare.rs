//! Field-by-field comparison of extracted battles with a stat.ink export of the same session
//! (ground truth for validating the extractor). Battles are matched by start time.

use std::collections::HashMap;
use std::fmt;

use serde_json::{json, Value};

use crate::analysis::Record;
use crate::battle::Battle;
use crate::statink::build_payload;

pub const FIELDS: &[&str] = &[
    "lobby",
    "rule",
    "stage",
    "result",
    "knockout",
    "kill",
    "kill_or_assist",
    "death",
    "special",
    "inked",
    "rank_in_team",
    "our_team_count",
    "their_team_count",
    "our_team_inked",
    "their_team_inked",
    "x_power_before",
    "x_power_after",
    "weapon",
];

pub struct FieldScore {
    pub name: String,
    pub ok: usize,
    pub present: usize,
}

pub struct CompareReport {
    pub lines: Vec<String>,
    pub matched: usize,
    pub extracted: usize,
    pub unmatched_ref: usize,
    pub fields: Vec<FieldScore>,
    pub rows_ok: usize,
    pub rows_n: usize,
}

impl CompareReport {
    /// Fraction of compared scalar fields that matched (1.0 when nothing was compared).
    pub fn accuracy(&self) -> f64 {
        let (ok, n) = self.fields.iter().fold((0, 0), |(a, b), f| (a + f.ok, b + f.present));
        if n == 0 { 1.0 } else { ok as f64 / n as f64 }
    }
}

impl fmt::Display for CompareReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for l in &self.lines {
            writeln!(f, "{l}")?;
        }
        writeln!(f, "\nmatched {}/{} extracted; reference battles not matched: {}", self.matched, self.extracted, self.unmatched_ref)?;
        for fs in &self.fields {
            if fs.present > 0 {
                writeln!(f, "  {:17} {:3}/{:3}  {:5.1}%", fs.name, fs.ok, fs.present, fs.ok as f64 / fs.present as f64 * 100.0)?;
            }
        }
        if self.rows_n > 0 {
            writeln!(f, "  {:17} {:3}/{:3}  {:5.1}%", "player rows", self.rows_ok, self.rows_n, self.rows_ok as f64 / self.rows_n as f64 * 100.0)?;
        }
        writeln!(f, "  field accuracy {:.1}%", self.accuracy() * 100.0)
    }
}

fn truth_values(r: &Record) -> HashMap<&'static str, Value> {
    let mut m = HashMap::new();
    let mut put = |k: &'static str, v: Value| {
        if !v.is_null() {
            m.insert(k, v);
        }
    };
    put("lobby", json!(r.lobby));
    put("rule", json!(r.rule));
    put("stage", json!(r.stage_key));
    put("result", json!(r.result));
    put("knockout", r.knockout.map(|k| json!(if k { "yes" } else { "no" })).unwrap_or(Value::Null));
    put("kill", json!(r.kill));
    put("kill_or_assist", r.kill.map(|k| json!(k + r.assist.unwrap_or(0))).unwrap_or(Value::Null));
    put("death", json!(r.death));
    put("special", json!(r.special));
    put("inked", json!(r.inked));
    put("rank_in_team", json!(r.rank_in_team));
    put("our_team_count", json!(r.our_count));
    put("their_team_count", json!(r.their_count));
    put("our_team_inked", json!(r.our_inked));
    put("their_team_inked", json!(r.their_inked));
    put("x_power_before", json!(r.x_power_before));
    put("x_power_after", json!(r.x_power_after));
    if r.weapon.key != "?" {
        put("weapon", json!(r.weapon.key));
    }
    m
}

fn same(a: Option<&Value>, b: &Value) -> bool {
    match a {
        None => false,
        Some(a) => match (a.as_f64(), b.as_f64()) {
            (Some(x), Some(y)) => (x - y).abs() < 0.05,
            _ => a == b,
        },
    }
}

/// `tolerance`: max distance in seconds between the extracted clock and the reference start.
pub fn compare(extracted: &[Battle], refs: &[Record], my_weapon: Option<&str>, weapon_map: &HashMap<usize, String>, tolerance: f64) -> CompareReport {
    let mut rep = CompareReport {
        lines: Vec::new(),
        matched: 0,
        extracted: extracted.len(),
        unmatched_ref: 0,
        fields: FIELDS.iter().map(|f| FieldScore { name: f.to_string(), ok: 0, present: 0 }).collect(),
        rows_ok: 0,
        rows_n: 0,
    };
    let mut used = vec![false; refs.len()];
    for b in extracted {
        let w = weapon_map.get(&b.index).map(|s| s.as_str()).or(my_weapon);
        let pl = build_payload(b, w, false);
        let Some(ts) = b.clock_start.and_then(|c| c.and_local_timezone(chrono::Local).single()).map(|d| d.timestamp()) else {
            rep.lines.push(format!("#{:2} {:40} no clock -> cannot match", b.index, b.label()));
            continue;
        };
        let mut best: Option<(f64, usize)> = None;
        for (i, r) in refs.iter().enumerate() {
            let Some(rt) = r.start_at else { continue };
            let dt = (rt - ts).abs() as f64;
            if best.map_or(true, |(bd, _)| dt < bd) {
                best = Some((dt, i));
            }
        }
        let Some((dt, ri)) = best else { continue };
        if dt > tolerance {
            rep.lines.push(format!("#{:2} {:40} no reference within {tolerance:.0}s (nearest {dt:.0}s)", b.index, b.label()));
            continue;
        }
        rep.matched += 1;
        used[ri] = true;
        let r = &refs[ri];
        let truth = truth_values(r);
        let mut diffs = Vec::new();
        for fs in rep.fields.iter_mut() {
            let Some(tv) = truth.get(fs.name.as_str()) else { continue };
            fs.present += 1;
            let ev = pl.get(fs.name.as_str());
            if same(ev, tv) {
                fs.ok += 1;
            } else {
                diffs.push(format!("{}: got {} want {}", fs.name, ev.map(|v| v.to_string()).unwrap_or_else(|| "null".into()), tv));
            }
        }
        let (mut row_ok, mut row_n) = (0, 0);
        for (side, mine, theirs) in [("our", b.our_players(), &r.our_members), ("their", b.their_players(), &r.their_members)] {
            for (i, (p, q)) in mine.iter().zip(theirs.iter()).enumerate() {
                let pairs = [
                    ("ka", p.kill_or_assist, q.kill.map(|k| k + q.assist.unwrap_or(0))),
                    ("d", p.death, q.death),
                    ("sp", p.special, q.special),
                    ("p", p.inked, q.inked),
                ];
                for (name, got, want) in pairs {
                    let Some(want) = want else { continue };
                    row_n += 1;
                    if got == Some(want) {
                        row_ok += 1;
                    } else {
                        diffs.push(format!("{side}#{} {name}: got {} want {want}", i + 1, got.map(|v| v.to_string()).unwrap_or_else(|| "null".into())));
                    }
                }
            }
        }
        rep.rows_ok += row_ok;
        rep.rows_n += row_n;
        let clock = b.clock_start.map(|c| c.format("%H:%M:%S").to_string()).unwrap_or_default();
        let status = if diffs.is_empty() { "ALL OK".to_string() } else { diffs.join("; ") };
        rep.lines.push(format!("#{:2} {clock} dt={dt:4.0}s {:40} rows {row_ok}/{row_n}  {status}", b.index, b.label()));
    }
    rep.unmatched_ref = used.iter().filter(|u| !**u).count();
    rep
}
