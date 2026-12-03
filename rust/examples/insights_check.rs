//! How much the win/loss analysis changes when a player's battles are explained against the
//! nearest band a site ships instead of a band made for exactly the player's own range.
//!
//!   cargo run --release --example insights_check -- <statink export .json.gz> [data/statink]
//!
//! Prints, for the exact band and for the nearest band of a few grids: the overlap of the two
//! ranges, the team model's weights per rule, and how far each of the player's battles moves
//! (the player's own impact and the battle's log-odds).
use s3::insights::{self, BandEntry, GlobalIndex};
use s3::statink3::{self, Keys};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let export = args.get(1).expect("the export file");
    let dir = std::path::PathBuf::from(args.get(2).cloned().unwrap_or_else(|| "data/statink".into()));
    let global = statink3::read_table(&dir.join("global.bin"))?;
    let mut keys = Keys::default();
    let mut my = statink3::parse_my_export(&std::fs::read(export)?, &mut keys)?;
    let mine = statink3::my_table(&mut my, &keys);
    let want = insights::player_band(&mine);
    println!("{} battles, {} ranked; own range {:.1}-{:.1}", my.len(), mine.battles.len(), want.0, want.1);
    let since = insights::SINCE_DEFAULT;
    let exact = insights::band_model(&global, want, since)?;
    let doc0 = insights::explain(&exact, &mine, &my, 540);
    let mine_impact = |d: &serde_json::Value| -> Vec<(f64, f64)> { d["battles"].as_array().unwrap().iter().map(|b| (b["players"][0]["impact"].as_f64().unwrap(), b["logit"].as_f64().unwrap())).collect() };
    let base = mine_impact(&doc0);
    let show = |name: &str, m: &insights::BandModel, d: &serde_json::Value| {
        let v = mine_impact(d);
        let n = v.len() as f64;
        let mad_i = v.iter().zip(&base).map(|(a, b)| (a.0 - b.0).abs()).sum::<f64>() / n;
        let mad_l = v.iter().zip(&base).map(|(a, b)| (a.1 - b.1).abs()).sum::<f64>() / n;
        let max_i = v.iter().zip(&base).map(|(a, b)| (a.0 - b.0).abs()).fold(0.0, f64::max);
        let sd_i = (base.iter().map(|b| b.0 * b.0).sum::<f64>() / n).sqrt();
        let inter = (m.band[1].min(want.1) - m.band[0].max(want.0)).max(0.0);
        let union = m.band[1].max(want.1) - m.band[0].min(want.0);
        println!("{name}: band {:.0}-{:.0} ({} battles, overlap {:.2})", m.band[0], m.band[1], m.battles, inter / union);
        for (r, rule) in m.rules.iter().enumerate() {
            let e = &exact.rules[r];
            println!(
                "    {:6} deaths {:+.4} ({:+.1} %)  inked {:+.5} ({:+.1} %)  accuracy {:.4}  pre auc {:.4}",
                statink3::MODES[r],
                rule.team[1],
                (rule.team[1] / e.team[1] - 1.0) * 100.0,
                rule.team[2],
                (rule.team[2] / e.team[2] - 1.0) * 100.0,
                rule.team_accuracy,
                rule.pre_auc
            );
        }
        println!("    my impact per battle: mean |difference| {mad_i:.4} (typical size {sd_i:.3}), largest {max_i:.3}; battle log-odds: mean |difference| {mad_l:.4}");
        println!("    mean impact parts: {} vs exact {}", d["mine"]["impact_parts"], doc0["mine"]["impact_parts"]);
    };
    show("exact", &exact, &doc0);
    let grids: Vec<(&str, Vec<(f32, f32)>)> = vec![
        ("the bands a site ships", insights::band_grid()),
        ("edges every 100, widths 300-1000", {
            let mut v = Vec::new();
            for lo in (1100..=3300).step_by(100) {
                for w in (300..=1000).step_by(100) {
                    v.push((lo as f32, (lo + w) as f32));
                }
            }
            v
        }),
    ];
    for (name, grid) in grids {
        let index = GlobalIndex { version: 1, generated: String::new(), source: String::new(), since, bands: grid.iter().map(|b| BandEntry { band: [b.0, b.1], battles: 0, file: insights::band_file(*b) }).collect() };
        let e = index.pick(want).unwrap();
        let m = insights::band_model(&global, (e.band[0], e.band[1]), since)?;
        let d = insights::explain(&m, &mine, &my, 540);
        show(name, &m, &d);
    }
    Ok(())
}
