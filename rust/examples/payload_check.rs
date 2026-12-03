//! Every battle of analysis files as the stat.ink payload it would be sent as, checked against
//! stat.ink's rules and for agreeing with itself (`statink::check_payload`):
//!
//!   cargo run --release --example payload_check -- [--out payloads.jsonl] ANALYSIS.json|DIR ...
//!
//! Prints how many battles would be sent, how many stat.ink would refuse and why, and every
//! warning by kind. `--out` writes one line per battle ({"file", "index", "t_intro", "payload"})
//! for tools/payload_check.py, which compares the payloads with the player's stat.ink export.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;

use s3::battle::Battle;
use s3::statink::{build_payload, check_payload, is_uploadable};

fn files(args: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for a in args {
        let p = PathBuf::from(a);
        if p.is_dir() {
            let mut v: Vec<PathBuf> = std::fs::read_dir(&p).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json") && !p.to_string_lossy().ends_with(".meta.json")).collect();
            v.sort();
            out.extend(v);
        } else {
            out.push(p);
        }
    }
    out
}

/// A message without its numbers, to count messages of a kind together.
fn kind(msg: &str) -> String {
    let mut out = String::new();
    let mut digit = false;
    for c in msg.chars() {
        if c.is_ascii_digit() || (digit && c == '.') {
            if !digit {
                out.push('#');
            }
            digit = true;
        } else {
            digit = false;
            out.push(c);
        }
    }
    out
}

fn main() -> anyhow::Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let out = args.iter().position(|a| a == "--out").map(|i| {
        let p = args.remove(i + 1);
        args.remove(i);
        PathBuf::from(p)
    });
    let mut w = match &out {
        Some(p) => Some(std::io::BufWriter::new(std::fs::File::create(p)?)),
        None => None,
    };
    let (mut battles, mut sent, mut refused) = (0, 0, 0);
    let mut errors: BTreeMap<String, usize> = BTreeMap::new();
    let mut warnings: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let mut filled: BTreeMap<&str, usize> = BTreeMap::new();
    for f in files(&args) {
        let text = std::fs::read_to_string(&f)?;
        let v: serde_json::Value = serde_json::from_str(&text)?;
        let list: Vec<Battle> = serde_json::from_value(v.get("battles").cloned().unwrap_or(v))?;
        let name = f.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        for b in &list {
            battles += 1;
            if !is_uploadable(b) {
                continue;
            }
            sent += 1;
            let p = build_payload(b, None, false);
            for k in ["weapon", "kill", "death", "special", "inked", "medals", "challenge_win", "our_team_count", "x_power_before", "start_at", "our_team_players", "their_team_players"] {
                if p.get(k).is_some() {
                    *filled.entry(k).or_default() += 1;
                }
            }
            let gears = ["our_team_players", "their_team_players"].iter().filter_map(|k| p.get(*k)).flat_map(|t| t.as_array().cloned().unwrap_or_default()).filter(|r| r.get("gears").is_some()).count();
            *filled.entry("players with gears").or_default() += gears;
            let c = check_payload(&p);
            if !c.errors.is_empty() {
                refused += 1;
            }
            for e in &c.errors {
                *errors.entry(kind(e)).or_default() += 1;
            }
            for x in &c.warnings {
                let e = warnings.entry(kind(x)).or_insert((0, format!("{name} #{}: {x}", b.index)));
                e.0 += 1;
            }
            if let Some(w) = w.as_mut() {
                writeln!(w, "{}", serde_json::json!({"file": name, "index": b.index, "t_intro": b.t_intro, "errors": c.errors, "warnings": c.warnings, "payload": p}))?;
            }
        }
    }
    println!("battles {battles}, sent {sent} (rule, stage and result known), refused by stat.ink {refused}");
    println!("fields filled (of {sent}):");
    for (k, n) in &filled {
        println!("  {k:20} {n}");
    }
    if !errors.is_empty() {
        println!("errors:");
        for (k, n) in &errors {
            println!("  {n:5}  {k}");
        }
    }
    if !warnings.is_empty() {
        println!("warnings:");
        for (k, (n, ex)) in &warnings {
            println!("  {n:5}  {k}\n         e.g. {ex}");
        }
    }
    Ok(())
}
