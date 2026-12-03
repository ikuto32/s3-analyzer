//! Learning the readers and models from analysed recordings: `glyphs`, `gear`, `icons`, `evaluate`, `stats`.

use std::path::PathBuf;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use clap::Args;

#[derive(Args, Debug)]
pub(crate) struct GlyphsArgs {
    /// build: 見本 (analyze --harvest-text の出力) から字形を学ぶ
    #[arg(long, default_value = "data/glyphs/harvest")]
    harvest: PathBuf,
    /// 書き出す字形ファイル
    #[arg(long, default_value = "data/glyphs/fonts.json")]
    out: PathBuf,
    /// 学ぶ欄 (カンマ区切り、例 timer,count)
    #[arg(long, default_value = "timer,count,penalty")]
    fields: String,
    /// 1 欄あたりの見本の上限
    #[arg(long, default_value_t = 6000)]
    max_per_field: usize,
}

pub(crate) fn cmd_glyphs(a: GlyphsArgs) -> Result<()> {
    let fields: Vec<s3::text::Field> = a
        .fields
        .split(',')
        .filter(|s| !s.is_empty())
        .map(|s| s3::text::Field::from_name(s.trim()).with_context(|| format!("unknown field {s}")))
        .collect::<Result<_>>()?;
    let root = s3::config::project_root();
    let harvest = if a.harvest.is_absolute() { a.harvest.clone() } else { root.join(&a.harvest) };
    let out = if a.out.is_absolute() { a.out.clone() } else { root.join(&a.out) };
    let (mut fonts, reports) = s3::glyphs::build_fonts(&harvest, &fields, a.max_per_field)?;
    // other fields already in the file are kept
    if let Ok(old) = std::fs::read_to_string(&out).map_err(anyhow::Error::from).and_then(|s| s3::glyphs::GlyphFonts::from_json(&s)) {
        for s in old.sets {
            if !fields.contains(&s.field) {
                fonts.sets.push(s);
            }
        }
        fonts.prepare();
    }
    // a freshly learnt filled-box set also reads with the count set's glyphs
    if fields.contains(&s3::text::Field::CountFilled) {
        fonts.add_count_glyphs_to_filled();
    }
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&out, serde_json::to_string(&fonts)?)?;
    std::fs::write(out.with_extension("report.json"), serde_json::to_string_pretty(&reports)?)?;
    for r in &reports {
        for (want, got) in r.wrong.iter().take(6) {
            eprintln!("  {}: OCR {:?} glyphs {:?}", r.field.name(), want, got);
        }
    }
    eprintln!("{} glyph sets -> {}", fonts.sets.len(), out.display());
    Ok(())
}

#[derive(Args, Debug)]
pub(crate) struct GearArgs {
    /// train: 学ぶ (data/models/hud/gear_icons.json) | read: 画像 (1280x720 の画面) を読む
    #[arg(value_parser = ["train", "read"])]
    action: String,
    /// tools/gear_gt.py が作った切り抜き
    #[arg(long, default_value = "data/icons/gear_gt")]
    dir: PathBuf,
    /// train: このセッションを除いて学ぶ (カンマ区切り。除いたセッションでライブ解析を通して測るため)
    #[arg(long)]
    exclude: Option<String>,
    /// train: 書き出し先 (既定 data/models/hud/gear_icons.json)
    #[arg(long)]
    out: Option<PathBuf>,
    /// read: 画面の画像
    files: Vec<PathBuf>,
}

pub(crate) fn cmd_gear(a: GearArgs) -> Result<()> {
    let root = s3::config::project_root();
    match a.action.as_str() {
        "train" => {
            let dir = if a.dir.is_absolute() { a.dir.clone() } else { root.join(&a.dir) };
            let t0 = Instant::now();
            let exclude: Vec<String> = a.exclude.as_deref().map(|e| e.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
            let m = s3::gear_train::train(&dir, &exclude, &mut |m: &str| eprintln!("{m}"))?;
            let out = a.out.clone().unwrap_or_else(|| s3::config::data_dir().join(s3::gear::GearIcons::PATH));
            if let Some(d) = out.parent() {
                std::fs::create_dir_all(d)?;
            }
            std::fs::write(&out, serde_json::to_vec(&m)?)?;
            eprintln!("-> {} ({} weapons, {} subs, {} specials, {} abilities, {:.0} s)", out.display(), m.map_weapon.classes.len(), m.map_sub.classes.len(), m.map_special.classes.len(), m.map_ability.classes.len(), t0.elapsed().as_secs_f64());
        }
        "read" => {
            let m = s3::gear::GearIcons::load().context("data/models/hud/gear_icons.json がありません (s3 gear train)")?;
            let show = |p: &Option<s3::gear::Pick>| p.as_ref().map(|p| format!("{} {:.2}/{:.2}", p.key, p.score, p.second)).unwrap_or_else(|| "-".into());
            for f in &a.files {
                let (frame, _) = s3::frame::load_image(f)?;
                println!("{}: map {}, death panel {}, gear panel {}", f.display(), m.map_shown(&frame), m.death_shown(&frame), m.post_shown(&frame));
                let rows = m.read_map(&frame);
                for (i, r) in rows.iter().enumerate() {
                    if let Some(r) = r {
                        println!("  row {i}: {} | {} | {} | {} {} {}", show(&r.weapon), show(&r.sub), show(&r.special), show(&r.mains[0]), show(&r.mains[1]), show(&r.mains[2]));
                    }
                }
                for (name, panel) in [("death", m.read_death(&frame)), ("post", m.read_post(&frame))] {
                    if let Some(p) = panel {
                        for (i, piece) in p.iter().enumerate() {
                            println!("  {name} piece {i}: {}", piece.iter().map(show).collect::<Vec<_>>().join(" | "));
                        }
                    }
                }
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

#[derive(Args, Debug)]
pub(crate) struct IconsArgs {
    /// train: 学ぶ (data/models/hud/sb_icons.json)
    #[arg(value_parser = ["train"])]
    action: String,
    /// tools/scoreboard_gt.py が作った切り抜き
    #[arg(long, default_value = "data/icons/sb_gt")]
    dir: PathBuf,
}

pub(crate) fn cmd_icons(a: IconsArgs) -> Result<()> {
    let root = s3::config::project_root();
    let dir = if a.dir.is_absolute() { a.dir.clone() } else { root.join(&a.dir) };
    let t0 = Instant::now();
    let m = s3::sb_icons::train::train(&dir, &mut |m: &str| eprintln!("{m}"))?;
    let out = s3::config::data_dir().join(s3::sb_icons::SbIcons::PATH);
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&out, serde_json::to_vec(&m)?)?;
    eprintln!("-> {} ({} weapons, {} specials, {:.0} s)", out.display(), m.weapons.len(), m.specials.len(), t0.elapsed().as_secs_f64());
    Ok(())
}

#[derive(Args, Debug)]
pub(crate) struct EvaluateArgs {
    /// train: モデルを作る (data/models/eval/live.json) | show: 1 試合の評価値の推移を表示
    #[arg(value_parser = ["train", "show"])]
    action: String,
    /// train: HUD の読み取りを残した試合の解析のフォルダ (tools/archives.py evaldata が作る)
    #[arg(long, default_value = "data/battles_eval")]
    battles: PathBuf,
    /// show: 試合 JSON (s3 analyze --readings の出力)
    #[arg(long)]
    file: Option<PathBuf>,
    /// show: 試合番号 (既定: すべて)
    #[arg(long)]
    battle: Option<usize>,
    /// show: 表示の間隔 (秒)
    #[arg(long, default_value_t = 10.0)]
    every: f64,
    /// train: 出力先
    #[arg(long, default_value = "data/models/eval")]
    out: PathBuf,
}

pub(crate) fn cmd_evaluate(a: EvaluateArgs) -> Result<()> {
    let root = s3::config::project_root();
    let abs = |p: &PathBuf| if p.is_absolute() { p.clone() } else { root.join(p) };
    match a.action.as_str() {
        "train" => {
            let t0 = Instant::now();
            let opt = s3::evaluate::train::Options::default();
            let (model, report) = s3::evaluate::train::train(&abs(&a.battles), &opt, &mut |m: &str| eprintln!("{m}"))?;
            let out = abs(&a.out);
            std::fs::create_dir_all(&out)?;
            std::fs::write(out.join("live.json"), serde_json::to_vec_pretty(&model)?)?;
            std::fs::write(out.join("live_report.json"), serde_json::to_vec_pretty(&report)?)?;
            eprintln!("-> {} ({:.0} s)", out.join("live.json").display(), t0.elapsed().as_secs_f64());
        }
        "show" => {
            let model = s3::evaluate::EvalModel::load().context("data/models/eval/live.json がありません: 先に s3 evaluate train")?;
            let players = s3::review::PlayersModel::load();
            let file = a.file.as_ref().context("--file を指定してください")?;
            let bf = s3::battle::BattleFile::load(&abs(file))?;
            for b in bf.battles.iter().filter(|b| a.battle.map_or(true, |n| n == b.index)) {
                let Some(t0) = b.t_start else { continue };
                println!("#{} {} {}", b.index, b.label(), if b.readings.is_empty() { "(読み取りなし)" } else { "" });
                if let Some(rv) = players.as_ref().and_then(|m| s3::review::review(b, m)) {
                    println!(
                        "  スコアボード: {:.1} 分, デス 味方 {} 相手 {}, 塗り 味方 {} 相手 {} -> 数字から見た勝率 {}",
                        rv.minutes, rv.deaths[0], rv.deaths[1], rv.inked[0], rv.inked[1],
                        rv.numbers_win.map(|w| format!("{:.0}%", w * 100.0)).unwrap_or_else(|| "-".into())
                    );
                    for p in &rv.players {
                        let n = |v: Option<i32>| v.map(|v| v.to_string()).unwrap_or_else(|| "-".into());
                        println!(
                            "    {}{} {:<24} K+A {:>3} ({:>4.1}) D {:>3} ({:>4.1}) SP {:>3} ({:>4.1}) 塗り {:>5} ({:>5.0})  キルデス {:>+5.0} 塗り {:>+5.0}",
                            if p.team == 0 { "味方" } else { "相手" }, if p.me { "*" } else { " " },
                            p.weapon_name.clone().unwrap_or_else(|| "?".into()),
                            n(p.kill_or_assist), p.typical[0], n(p.death), p.typical[1], n(p.special), p.typical[2], n(p.inked), p.typical[3], p.kd, p.ink
                        );
                    }
                }
                let mut tr = s3::evaluate::Tracker::default();
                let mut next = 0.0;
                for r in &s3::evaluate::replay_readings(b, b.rule.as_deref()) {
                    let Some(e) = tr.evaluate(&model, b.index, Some(t0), b.rule.as_deref(), r).cloned() else { continue };
                    if e.state.elapsed < next || r.t > b.t_end.unwrap_or(f64::MAX) {
                        continue;
                    }
                    next = e.state.elapsed + a.every;
                    let s = &e.state;
                    let count = s.count.map(|c| format!("{:>3}-{:<3}", 100 - c[0], 100 - c[1])).unwrap_or_else(|| "   -   ".into());
                    println!(
                        "  {:>3.0}s 残り{:>3.0}{} カウント {count} 罰{:>2}/{:<2} 人数 {}対{} デス {:>2}/{:<2} SP {}/{}  評価値 {:>+6.0} 勝率 {:>3.0}%  [カウント {:>+5.0} 人数 {:>+5.0} デス {:>+5.0} SP {:>+5.0}]",
                        s.elapsed, s.left, if s.overtime { " 延長" } else { "     " }, s.penalty[0], s.penalty[1], s.alive[0], s.alive[1], s.deaths[0], s.deaths[1], s.sp_ready[0], s.sp_ready[1],
                        e.value, e.win * 100.0, e.factors[0], e.factors[1], e.factors[2], e.factors[3]
                    );
                }
                tr.finish(b.result.map(|r| r == s3::detectors::Outcome::Win));
                for sw in &tr.swings {
                    let (f, t) = (&sw.from, &sw.to);
                    println!(
                        "  大きく動いた: {:>3.0}s {:>+6.0} {} (人数 {}対{} → {}対{}, のこり {:?} → {:?}, デス {:?} → {:?})",
                        sw.at, sw.delta, s3::evaluate::FACTORS[sw.factor as usize], f.alive[0], f.alive[1], t.alive[0], t.alive[1], f.count, t.count, f.deaths, t.deaths
                    );
                }
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

#[derive(Args, Debug)]
pub(crate) struct StatsArgs {
    /// import: 取り込む (data/statink に表を作る) | insights: 勝敗の分析を作る (data/statink/insights.json) |
    /// global: ブラウザ版に載せる全体のモデルを作る (X パワー帯ごと。data/models/statink。個々の試合は入りません)
    #[arg(value_parser = ["import", "insights", "global"])]
    action: String,
    /// insights: 比べる X パワーの範囲 'LO:HI' (既定: 自分の X パワーの 10-90 % に 100 ずつ足した範囲)
    #[arg(long)]
    band: Option<String>,
    /// insights: この日以降の試合と比べる (既定 2025-01-01)
    #[arg(long)]
    since: Option<String>,
    /// stat.ink の battle-results-csv.zip (https://stat.ink/downloads)
    #[arg(long)]
    archive: Option<PathBuf>,
    /// 自分の試合のエクスポート (statink-<名前>.json.gz)
    #[arg(long)]
    mine: Option<PathBuf>,
    /// 出力先
    #[arg(long, default_value = "data/statink")]
    out: PathBuf,
    /// global: モデルの出力先
    #[arg(long, default_value = "data/models/statink")]
    model_out: PathBuf,
    /// global: 同時に計算する X パワー帯の数
    #[arg(long, default_value_t = 4)]
    threads: usize,
}

pub(crate) fn cmd_stats(a: StatsArgs) -> Result<()> {
    let root = s3::config::project_root();
    let out = if a.out.is_absolute() { a.out.clone() } else { root.join(&a.out) };
    match a.action.as_str() {
        "import" => {
            if a.archive.is_none() && a.mine.is_none() {
                bail!("--archive か --mine を指定してください");
            }
            let t0 = Instant::now();
            s3::statink3::import(a.archive.as_deref(), a.mine.as_deref(), &out, &mut |m: &str| eprintln!("{m}"))?;
            eprintln!("-> {} ({:.0} s)", out.display(), t0.elapsed().as_secs_f64());
        }
        "insights" => {
            let mut opt = s3::insights::Options::default();
            if let Some(b) = &a.band {
                let (lo, hi) = b.split_once(':').context("--band は LO:HI です")?;
                opt.band = Some((lo.trim().parse()?, hi.trim().parse()?));
            }
            if let Some(h) = since_hours(a.since.as_deref())? {
                opt.since = h;
            }
            let t0 = Instant::now();
            let doc = s3::insights::build(&out, &opt, &mut |m: &str| eprintln!("{m}"))?;
            for (mode, v) in doc["population"]["modes"].as_object().into_iter().flatten() {
                eprintln!(
                    "  {mode}: {} battles, decided by the stats AUC {:.3} ({:.1} %), by weapons and gear before the battle AUC {:.3}",
                    v["battles"], v["team"]["auc"].as_f64().unwrap_or(0.0), v["team"]["accuracy"].as_f64().unwrap_or(0.0) * 100.0, v["prebattle"]["auc"].as_f64().unwrap_or(0.0)
                );
            }
            eprintln!("-> {} ({:.0} s)", out.join("insights.json").display(), t0.elapsed().as_secs_f64());
        }
        "global" => {
            let since = since_hours(a.since.as_deref())?.unwrap_or(s3::insights::SINCE_DEFAULT);
            let model_out = if a.model_out.is_absolute() { a.model_out.clone() } else { root.join(&a.model_out) };
            let t0 = Instant::now();
            let index = s3::insights::build_global(&out, &model_out, since, a.threads, &|m: &str| eprintln!("{m}"))?;
            eprintln!("-> {}: {} 帯 ({:.0} s)", model_out.display(), index.bands.len(), t0.elapsed().as_secs_f64());
        }
        _ => unreachable!(),
    }
    Ok(())
}

/// `--since YYYY-MM-DD` as hours since 1970 (UTC midnight of that day), the unit of stat.ink's
/// archive times.
fn since_hours(s: Option<&str>) -> Result<Option<u32>> {
    let Some(s) = s else { return Ok(None) };
    let d = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").context("--since は YYYY-MM-DD です")?;
    Ok(Some((d.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp() / 3600) as u32))
}
