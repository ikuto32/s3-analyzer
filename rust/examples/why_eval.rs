//! The death analysis (`s3::why`) run over analysis files saved with their readings, for checking
//! it against deaths labelled by watching the recordings.
//!
//!   cargo run --release --example why_eval -- [--labels LABELS.json] [--out DEATHS.json] FILE...
//!
//! Prints how often each reason was given, how many items the pages show per death and per battle
//! (the death's reasons and advice; the battle's summary and advice), as the files had them and as
//! the analysis gives them now, how often each item is given and, with `--labels`, per reason how
//! many it gave were right (precision) and how many of the labelled ones it gave (recall). `--out`
//! writes every death with its facts, reasons and advice (the list the labelling starts from).
//!
//! LABELS.json: `[{"file": "2026_02_09", "battle": 3, "t": 898.9, "reasons": ["outnumbered", ...],
//! "not": ["special_unused", ...]}]`: the reasons that applied (`reasons`) and the reasons checked
//! and found not to apply (`not`); a reason in neither was not judged for that death (left out of
//! both rates). `file` is the start of the analysis file's name.

use std::collections::BTreeMap;

use s3::battle::BattleFile;

#[derive(serde::Deserialize)]
struct Label {
    file: String,
    battle: usize,
    t: f64,
    #[serde(default)]
    reasons: Vec<String>,
    #[serde(default)]
    not: Vec<String>,
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut files = Vec::new();
    let mut labels_path = None;
    let mut out_path = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--labels" => {
                labels_path = args.get(i + 1).cloned();
                i += 2;
            }
            "--out" => {
                out_path = args.get(i + 1).cloned();
                i += 2;
            }
            f => {
                files.push(f.to_string());
                i += 1;
            }
        }
    }
    let labels: Vec<Label> = match &labels_path {
        Some(p) => serde_json::from_str(&std::fs::read_to_string(p)?)?,
        None => Vec::new(),
    };
    let mut given: BTreeMap<String, usize> = BTreeMap::new();
    let mut deaths = 0usize;
    let mut unknown = 0usize;
    // per reason: (true positives, false positives, false negatives)
    let mut score: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    let mut misses: Vec<String> = Vec::new();
    // the items the pages show: per death (as stored in the files, as analysed now), per battle
    // (as analysed now), and how often each item is given
    let (mut stored_items, mut now_items, mut battle_items, mut battles) = (0usize, 0usize, 0usize, 0usize);
    let mut item_count: BTreeMap<String, usize> = BTreeMap::new();
    let mut rows = Vec::new();
    for path in &files {
        let name = std::path::Path::new(path).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let mut bf = BattleFile::load(std::path::Path::new(path))?;
        stored_items += bf.battles.iter().flat_map(|b| b.deaths.iter()).filter(|d| d.why.is_some()).map(|d| d.advice.len()).sum::<usize>();
        for b in bf.battles.iter_mut() {
            s3::why::analyse(b);
            if let Some(w) = s3::advice::battle(b) {
                battles += 1;
                for a in w.items() {
                    battle_items += 1;
                    *item_count.entry(format!("battle {}", a.id)).or_insert(0) += 1;
                }
            }
        }
        for b in bf.battles.iter_mut() {
            for d in &b.deaths {
                let Some(w) = &d.why else { continue };
                deaths += 1;
                now_items += d.advice.len();
                for a in &w.advice {
                    *item_count.entry(a.id.clone()).or_insert(0) += 1;
                }
                if w.unknown() {
                    unknown += 1;
                }
                for r in &w.reasons {
                    *given.entry(r.id.clone()).or_insert(0) += 1;
                }
                rows.push(serde_json::json!({
                    "file": name, "battle": b.index, "t": (d.t * 100.0).round() / 100.0,
                    "rule": b.rule, "cause": d.cause.as_ref().map(|c| c.name.clone()), "killer": d.killer,
                    "reasons": w.reasons.iter().map(|r| r.id.clone()).collect::<Vec<_>>(),
                    "advice": w.advice.iter().map(|a| a.id.clone()).collect::<Vec<_>>(),
                    "texts": d.advice.iter().map(|a| a.text.clone()).collect::<Vec<_>>(),
                    "facts": w.facts,
                }));
                for l in labels.iter().filter(|l| name.starts_with(&l.file) && l.battle == b.index && (l.t - d.t).abs() <= 0.6) {
                    for id in s3::why::REASON_IDS {
                        let gave = w.has(id);
                        let yes = l.reasons.iter().any(|x| x == id);
                        let no = l.not.iter().any(|x| x == id);
                        if !yes && !no {
                            continue;
                        }
                        let e = score.entry(id.to_string()).or_insert((0, 0, 0));
                        match (gave, yes) {
                            (true, true) => e.0 += 1,
                            (true, false) => {
                                e.1 += 1;
                                misses.push(format!("{name} b{} t{:.1}: gave {id}, labelled not", b.index, d.t));
                            }
                            (false, true) => {
                                e.2 += 1;
                                misses.push(format!("{name} b{} t{:.1}: missed {id}", b.index, d.t));
                            }
                            (false, false) => {}
                        }
                    }
                }
            }
        }
    }
    println!("deaths {deaths}, nothing found {unknown} ({:.0} %)", 100.0 * unknown as f64 / deaths.max(1) as f64);
    for (id, n) in &given {
        println!("  {id:<22} {n:>4} ({:.1} %)", 100.0 * *n as f64 / deaths.max(1) as f64);
    }
    println!(
        "items per death (reasons or 「分からない」, then advice): {:.2} as the files had them, {:.2} now; per battle (summary and advice): {:.2} now",
        stored_items as f64 / deaths.max(1) as f64,
        now_items as f64 / deaths.max(1) as f64,
        battle_items as f64 / battles.max(1) as f64
    );
    for (id, n) in &item_count {
        println!("  {id:<40} {n:>4}");
    }
    if !labels.is_empty() {
        println!("\nagainst {} labelled deaths: reason, given right / given (precision), found / labelled (recall)", labels.len());
        for (id, (tp, fp, fneg)) in &score {
            let p = if tp + fp > 0 { format!("{:.0} %", 100.0 * *tp as f64 / (tp + fp) as f64) } else { "-".into() };
            let r = if tp + fneg > 0 { format!("{:.0} %", 100.0 * *tp as f64 / (tp + fneg) as f64) } else { "-".into() };
            println!("  {id:<22} {tp}/{} ({p}), {tp}/{} ({r})", tp + fp, tp + fneg);
        }
        for m in &misses {
            println!("  {m}");
        }
    }
    if let Some(p) = out_path {
        std::fs::write(p, serde_json::to_string_pretty(&rows)?)?;
    }
    Ok(())
}
