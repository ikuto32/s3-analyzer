//! Console tables (comfy-table) and Markdown for summaries, per-battle situations and the battles
//! extracted from a capture.

use comfy_table::{presets::UTF8_FULL_CONDENSED, Cell, CellAlignment, ContentArrangement, Table};

use crate::analysis::{classify, Bucket, Record, Stat, Summary};
use crate::battle::Battle;
use crate::detectors::Outcome;
use crate::refdata;

pub fn pct(x: Option<f64>) -> String {
    x.map(|v| format!("{:.1}%", v * 100.0)).unwrap_or_else(|| "-".into())
}

pub fn num(x: Option<f64>, nd: usize) -> String {
    x.map(|v| format!("{v:.nd$}")).unwrap_or_else(|| "-".into())
}

pub fn int<T: std::fmt::Display>(x: Option<T>) -> String {
    x.map(|v| v.to_string()).unwrap_or_else(|| "-".into())
}

/// `h:mm:ss` position in the recording.
pub fn hms(t: f64) -> String {
    let t = t.max(0.0) as i64;
    format!("{}:{:02}:{:02}", t / 3600, (t % 3600) / 60, t % 60)
}

fn new_table(headers: &[&str], right_from: usize) -> Table {
    let mut t = Table::new();
    t.load_preset(UTF8_FULL_CONDENSED);
    t.set_content_arrangement(ContentArrangement::Disabled);
    t.set_header(headers.iter().enumerate().map(|(i, h)| {
        let c = Cell::new(h);
        if i >= right_from { c.set_alignment(CellAlignment::Right) } else { c }
    }));
    t
}

fn row(t: &mut Table, cells: Vec<String>, right_from: usize) {
    t.add_row(cells.into_iter().enumerate().map(|(i, s)| {
        let c = Cell::new(s);
        if i >= right_from { c.set_alignment(CellAlignment::Right) } else { c }
    }));
}

fn bucket_table(title: &str, buckets: &[Bucket], min_n: usize, limit: usize) -> String {
    let mut t = new_table(&["区分", "試合", "勝", "負", "勝率", "95%CI", "K", "D", "SP", "塗り"], 1);
    for bk in buckets.iter().take(limit) {
        if bk.n() < min_n {
            continue;
        }
        let (lo, hi) = bk.ci();
        row(
            &mut t,
            vec![
                bk.label.clone(),
                bk.n().to_string(),
                bk.wins().to_string(),
                bk.losses().to_string(),
                pct(bk.win_rate()),
                format!("{:.0}-{:.0}", lo * 100.0, hi * 100.0),
                num(bk.avg(Stat::Kill), 1),
                num(bk.avg(Stat::Death), 1),
                num(bk.avg(Stat::Special), 1),
                num(bk.avg(Stat::Inked), 0),
            ],
            1,
        );
    }
    format!("\n{title}\n{t}\n")
}

pub fn render_summary(s: &Summary, stages: bool) -> String {
    let mut out = String::new();
    let ov = &s.overall;
    let period = s.period().map(|(a, b)| format!("{} 〜 {}", a.format("%Y-%m-%d"), b.format("%Y-%m-%d"))).unwrap_or_else(|| "-".into());
    out.push_str(&format!("期間 {period}   試合数 {}  勝率 {}  (勝{} 負{})\n", ov.n(), pct(ov.win_rate()), ov.wins(), ov.losses()));
    let st = &s.streaks;
    out.push_str(&format!(
        "連勝/連敗: 現在 {}{}  最大{}連勝 / {}連敗   KO勝ち{} KO負け{} 僅差勝ち{} 僅差負け{}\n",
        st.current,
        if st.current_kind == Some("win") { "連勝" } else { "連敗" },
        st.max_win,
        st.max_lose,
        s.ko_wins,
        s.ko_losses,
        s.close_wins,
        s.close_losses
    ));
    out.push_str(&bucket_table("ルール別", &s.by_rule, 1, 30));
    out.push_str(&bucket_table("ロビー別", &s.by_lobby, 1, 30));
    out.push_str(&bucket_table("ブキ別", &s.by_weapon, 1, 10));
    if stages {
        for (rule, buckets) in &s.by_rule_stage {
            let label = s.by_rule.iter().find(|bk| &bk.key == rule).map(|bk| bk.label.clone()).unwrap_or_else(|| rule.clone());
            let mut sorted: Vec<Bucket> = buckets.clone();
            sorted.sort_by(|a, b| a.win_rate().unwrap_or(0.0).partial_cmp(&b.win_rate().unwrap_or(0.0)).unwrap());
            out.push_str(&bucket_table(&format!("ステージ別 ({label})"), &sorted, 5, 30));
        }
    }
    out.push_str(&bucket_table("時間帯別", &s.by_hour, 5, 30));
    out.push_str(&bucket_table("セッション内の試合番号別", &s.by_session_index, 1, 30));
    out.push_str(&bucket_table("連敗直後", &[s.after_2l.clone(), s.after_3l.clone()], 1, 30));
    out.push_str(&bucket_table("勝ち/負け試合の個人成績", &[s.win_split.clone(), s.lose_split.clone()], 1, 30));
    if !s.benchmarks.is_empty() {
        let mut t = new_table(&["ブキ", "自分n", "K", "D", "SP", "塗り", "他者n", "K", "D", "SP", "塗り"], 1);
        for bm in &s.benchmarks {
            row(
                &mut t,
                vec![
                    bm.weapon_name.clone(),
                    bm.my_n.to_string(),
                    num(bm.my_kill, 1),
                    num(bm.my_death, 1),
                    num(bm.my_special, 1),
                    num(bm.my_inked, 0),
                    bm.others_n.to_string(),
                    num(bm.others_kill, 1),
                    num(bm.others_death, 1),
                    num(bm.others_special, 1),
                    num(bm.others_inked, 0),
                ],
                1,
            );
        }
        out.push_str(&format!("\n同ブキの他プレイヤーとの比較 (1試合平均)\n{t}\n"));
    }
    out.push_str(&bucket_table("相手ブキ種別 (そのブキ種が相手にいる試合)", &s.enemy_types, 10, 30));
    if let Some((_, last)) = s.rolling.last() {
        out.push_str(&format!("直近20試合の勝率: {}\n", pct(Some(*last))));
    }
    for (rule, pts) in &s.power {
        if let Some((_, cur)) = pts.last() {
            let best = pts.iter().map(|p| p.1).fold(f64::MIN, f64::max);
            let trend = s.power_slope_last50.iter().find(|(r, _)| r == rule).and_then(|(_, sl)| *sl).map(|sl| format!("  直近50試合の傾き {:+.0}", sl * 50.0)).unwrap_or_default();
            out.push_str(&format!("パワー[{}]: 現在 {cur:.1}  最高 {best:.1}{trend}\n", refdata::rule_ja(rule)));
        }
    }
    out
}

pub fn render_records(records: &[&Record], limit: usize) -> String {
    let mut t = new_table(&["日時", "ルール", "ステージ", "ブキ", "結果", "K/A", "D", "SP", "塗り", "順位", "タグ"], 5);
    for b in records.iter().take(limit) {
        let s = classify(b);
        let when = b.start_jst().map(|d| d.format("%m/%d %H:%M").to_string()).unwrap_or_else(|| "-".into());
        let k = b.kill_or_assist.or(b.kill);
        row(
            &mut t,
            vec![when, b.rule_ja(), b.stage.clone(), b.weapon.name.clone(), s.headline.clone(), int(k), int(b.death), int(b.special), int(b.inked), int(b.rank_in_team), s.tags.join(" ")],
            5,
        );
    }
    format!("\n試合ごとの戦況 (直近{}試合)\n{t}\n", limit.min(records.len()))
}

/// Table of battles extracted from a capture (`analyze` result).
pub fn render_extracted(battles: &[Battle]) -> String {
    let mut t = new_table(&["#", "開始(動画)", "時計", "ルール", "ステージ", "結果", "カウント", "K/A", "D", "SP", "塗り", "K映像", "D映像", "SP映像", "Xパワー", "警告"], 7);
    for b in battles {
        let me = b.me();
        let rule = b.rule.as_deref().map(|r| refdata::name_ja("rule", r)).unwrap_or_else(|| "?".into());
        let stage = b.stage.as_deref().map(|s| refdata::name_ja("stage", s)).unwrap_or_else(|| "?".into());
        let res = match b.result {
            Some(Outcome::Win) => "WIN",
            Some(Outcome::Lose) => "LOSE",
            None => "?",
        };
        let (o, th) = b.final_scores();
        let score = if b.knockout == Some(true) { "KO".to_string() } else if let (Some(o), Some(th)) = (o, th) { format!("{o}-{th}") } else { String::new() };
        let xp = match (b.x_power_before, b.x_power_after) {
            (Some(a), Some(c)) => format!("{a:.1}→{c:.1}"),
            (Some(a), None) => format!("{a:.1}"),
            (None, Some(c)) => format!("→{c:.1}"),
            _ => String::new(),
        };
        row(
            &mut t,
            vec![
                b.index.to_string(),
                hms(b.t_start.or(b.t_intro).unwrap_or(0.0)),
                b.clock_start.map(|c| c.format("%m/%d %H:%M").to_string()).unwrap_or_else(|| "-".into()),
                rule,
                stage,
                res.into(),
                score,
                int(me.and_then(|m| m.kill_or_assist)),
                int(me.and_then(|m| m.death)),
                int(me.and_then(|m| m.special)),
                int(me.and_then(|m| m.inked)),
                b.my_kills.to_string(),
                b.my_deaths.to_string(),
                b.specials_used.to_string(),
                xp,
                b.warnings.len().to_string(),
            ],
            7,
        );
    }
    format!("抽出した試合\n{t}\n")
}

pub fn to_markdown(s: &Summary, records: &[&Record]) -> String {
    let mut lines: Vec<String> = vec!["# Splatoon 3 戦績レポート".into(), String::new()];
    let ov = &s.overall;
    let period = s.period().map(|(a, b)| format!("{} 〜 {}", a.format("%Y-%m-%d"), b.format("%Y-%m-%d"))).unwrap_or_else(|| "-".into());
    lines.push(format!("- 期間: {period}"));
    lines.push(format!("- 試合数: {} (勝{} 負{}) 勝率 {}", ov.n(), ov.wins(), ov.losses(), pct(ov.win_rate())));
    lines.push(format!("- 最大{}連勝 / {}連敗、KO負け{}、僅差負け{}", s.streaks.max_win, s.streaks.max_lose, s.ko_losses, s.close_losses));
    let md_table = |lines: &mut Vec<String>, title: &str, buckets: &[Bucket], min_n: usize| {
        lines.extend(["".into(), format!("## {title}"), "".into(), "| 区分 | 試合 | 勝率 | K | D | SP | 塗り |".into(), "|---|---:|---:|---:|---:|---:|---:|".into()]);
        for bk in buckets {
            if bk.n() >= min_n {
                lines.push(format!("| {} | {} | {} | {} | {} | {} | {} |", bk.label, bk.n(), pct(bk.win_rate()), num(bk.avg(Stat::Kill), 1), num(bk.avg(Stat::Death), 1), num(bk.avg(Stat::Special), 1), num(bk.avg(Stat::Inked), 0)));
            }
        }
    };
    md_table(&mut lines, "ルール別", &s.by_rule, 1);
    md_table(&mut lines, "ブキ別", &s.by_weapon[..s.by_weapon.len().min(10)], 1);
    for (rule, buckets) in &s.by_rule_stage {
        let label = s.by_rule.iter().find(|bk| &bk.key == rule).map(|bk| bk.label.clone()).unwrap_or_else(|| rule.clone());
        let mut sorted: Vec<Bucket> = buckets.clone();
        sorted.sort_by(|a, b| a.win_rate().unwrap_or(0.0).partial_cmp(&b.win_rate().unwrap_or(0.0)).unwrap());
        md_table(&mut lines, &format!("ステージ別 ({label})"), &sorted, 5);
    }
    md_table(&mut lines, "時間帯別", &s.by_hour, 5);
    md_table(&mut lines, "連敗直後", &[s.after_2l.clone(), s.after_3l.clone()], 1);
    if !records.is_empty() {
        lines.extend(["".into(), "## 直近の試合".into(), "".into(), "| 日時 | ルール | ステージ | 結果 | K/A | D | SP | タグ |".into(), "|---|---|---|---|---:|---:|---:|---|".into()]);
        for b in records.iter().take(30) {
            let sit = classify(b);
            let when = b.start_jst().map(|d| d.format("%m/%d %H:%M").to_string()).unwrap_or_else(|| "-".into());
            lines.push(format!("| {when} | {} | {} | {} | {} | {} | {} | {} |", b.rule_ja(), b.stage, sit.headline, int(b.kill_or_assist.or(b.kill)), int(b.death), int(b.special), sit.tags.join(" ")));
        }
    }
    lines.join("\n") + "\n"
}

fn cause_cell(d: &crate::deaths::DeathRecord) -> String {
    match (&d.cause, &d.cause_text) {
        (Some(c), _) => format!("{} ({})", c.name, c.kind_ja()),
        (None, Some(t)) => format!("? 「{t}」"),
        _ => "-".into(),
    }
}

fn death_rows(battles: &[Battle]) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    for b in battles {
        for (i, d) in b.deaths.iter().enumerate() {
            rows.push(vec![
                format!("{}-{}", b.index, i + 1),
                b.stage.as_deref().map(|s| refdata::name_ja("stage", s)).unwrap_or_else(|| "?".into()),
                d.timer.map(|t| format!("{}:{:02}", t / 60, t % 60)).unwrap_or_else(|| "-".into()),
                cause_cell(d),
                d.zone().unwrap_or("-").to_string(),
                match (d.alive_ours, d.alive_theirs) {
                    (Some(o), Some(t)) => format!("{o}対{t}"),
                    _ => "-".into(),
                },
                match (d.count_ours, d.count_theirs) {
                    (Some(o), Some(t)) => format!("{o}-{t}"),
                    _ => "-".into(),
                },
                match (d.special_before, d.special_after) {
                    (Some(a), Some(c)) => format!("{a}%→{c}%"),
                    (Some(a), None) => format!("{a}%"),
                    _ => "-".into(),
                },
                d.life.map(|l| format!("{l:.0}秒")).unwrap_or_else(|| "-".into()),
            ]);
        }
    }
    rows
}

const DEATH_HEADERS: [&str; 9] = ["#", "ステージ", "残り", "やられた相手のブキ", "場所", "人数", "カウント", "SP", "生存"];

fn summary_lines(s: &crate::deaths::DeathSummary) -> Vec<String> {
    let list = |v: &[(String, usize)], n: usize| v.iter().take(n).map(|(k, c)| format!("{k} {c}")).collect::<Vec<_>>().join("、");
    let mut out = vec![format!(
        "{} デス({} 試合): 死因が読めた {}、位置が分かった {}、人数不利 {}、SP満タン {}、復活20秒以内 {}、開幕1分 {}、カウント有利中 {} / 不利中 {}",
        s.deaths, s.battles, s.with_cause, s.with_pos, s.outnumbered, s.special_full, s.quick, s.early, s.while_ahead, s.while_behind
    )];
    if !s.by_cause.is_empty() {
        out.push(format!("相手ブキ: {}", list(&s.by_cause, 8)));
    }
    if !s.by_type.is_empty() {
        out.push(format!("ブキ種: {}", list(&s.by_type, 6)));
    }
    if !s.by_kind.is_empty() {
        out.push(format!("種類: {}", list(&s.by_kind, 5)));
    }
    if !s.by_zone.is_empty() {
        out.push(format!("場所: {}", list(&s.by_zone, 3)));
    }
    if let Some(l) = s.special_loss {
        out.push(format!("デスでのスペシャル減少: 平均 {l:.0} ポイント(%)"));
    }
    out
}

/// Every death with its cause, place and situation, then the summary.
pub fn render_deaths(battles: &[Battle]) -> String {
    let rows = death_rows(battles);
    if rows.is_empty() {
        return String::new();
    }
    let mut t = new_table(&DEATH_HEADERS, 2);
    for r in rows {
        row(&mut t, r, 2);
    }
    let s = crate::deaths::summarize(battles.iter());
    let mut out = format!("\nデスの内訳\n{t}\n");
    for l in summary_lines(&s) {
        out.push_str(&format!("  {l}\n"));
    }
    out
}

pub fn deaths_markdown(battles: &[Battle]) -> String {
    let rows = death_rows(battles);
    if rows.is_empty() {
        return String::new();
    }
    let mut md = String::from("\n## デスの内訳\n\n");
    md.push_str(&format!("| {} |\n|{}\n", DEATH_HEADERS.join(" | "), "---|".repeat(DEATH_HEADERS.len())));
    for r in rows {
        md.push_str(&format!("| {} |\n", r.join(" | ")));
    }
    let s = crate::deaths::summarize(battles.iter());
    md.push('\n');
    for l in summary_lines(&s) {
        md.push_str(&format!("- {l}\n"));
    }
    md
}
