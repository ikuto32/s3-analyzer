//! From analysis files to what goes out: `clips`, `payload`, `upload`, `report`, `compare`.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use clap::Args;
use serde_json::Value;

use s3::analysis::{self, Record};
use s3::config::data_dir;
use s3::{clips, compare, report, statink};

use crate::common::*;

#[derive(Args, Debug)]
pub(crate) struct ClipsArgs {
    /// analyze の出力JSON
    #[arg(long, required = true, num_args = 1..)]
    battles: Vec<PathBuf>,
    /// 元動画 (省略時はJSONの source)
    #[arg(long)]
    video: Option<PathBuf>,
    #[arg(long)]
    out: PathBuf,
    /// 試合番号をカンマ区切りで指定
    #[arg(long)]
    only: Option<String>,
    #[arg(long, default_value_t = 3.0)]
    pad_before: f64,
    #[arg(long, default_value_t = 2.0)]
    pad_after: f64,
    #[arg(long)]
    reencode: bool,
}

/// The recording an analysis file names as its source, when it is a file that is there (as
/// written, or from the project folder `root`): what the clips are cut from without `--video`.
/// An analysis file may come from anywhere and its source goes to ffmpeg as the input, which
/// opens an address or a `concat:` list as readily as a file: only a file is taken from it.
fn recording_named(source: Option<&str>, root: &Path) -> Result<PathBuf> {
    let Some(source) = source else { bail!("no battles and no --video") };
    let given = PathBuf::from(source);
    let from_root = root.join(&given);
    [given, from_root].into_iter().find(|p| p.is_file()).ok_or_else(|| anyhow!("recording not found: {source} (name it with --video)"))
}

pub(crate) fn cmd_clips(a: ClipsArgs) -> Result<()> {
    let battles = load_battles(&a.battles)?;
    let src = match &a.video {
        Some(video) => video.clone(),
        None => recording_named(battles.first().map(|b| b.source.as_str()), &s3::config::project_root())?,
    };
    let only: Option<Vec<usize>> = a.only.as_deref().map(|s| s.split(',').filter_map(|x| x.trim().parse().ok()).collect());
    let paths = clips::export_clips(&src, &battles, &a.out, a.pad_before, a.pad_after, a.reencode, only.as_deref(), |m| eprintln!("{m}"))?;
    println!("{} clips -> {}", paths.len(), a.out.display());
    Ok(())
}

#[cfg(test)]
mod clips_tests {
    use super::*;

    #[test]
    fn clips_are_cut_from_a_source_that_is_a_file() {
        let dir = std::env::temp_dir().join(format!("s3_clips_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("video")).unwrap();
        let recording = dir.join("video").join("2026-11-10 21-04-05.mkv");
        std::fs::write(&recording, b"a recording").unwrap();
        // as `s3 analyze` wrote it: the whole path, or the path from the project folder
        assert_eq!(recording_named(Some(&recording.to_string_lossy()), Path::new("elsewhere")).unwrap(), recording);
        assert_eq!(recording_named(Some("video/2026-11-10 21-04-05.mkv"), &dir).unwrap(), recording);
        // what ffmpeg would open all the same, or could not: an address, a list of files, a
        // session of the browser or of `s3 live`, a folder, nothing
        for source in ["http://example.invalid/a.mp4", "concat:a.mp4|b.mp4", "browser:stream", "live:video=Live Gamer EXTREME 3", "video", ""] {
            assert!(recording_named(Some(source), &dir).is_err(), "{source:?}");
        }
        assert!(recording_named(None, &dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[derive(Args, Debug)]
pub(crate) struct PayloadArgs {
    #[arg(long, required = true, num_args = 1..)]
    battles: Vec<PathBuf>,
    /// 出力ディレクトリ (既定 data/payloads)
    #[arg(long)]
    out: Option<PathBuf>,
    #[arg(long)]
    my_weapon: Option<String>,
    #[arg(long)]
    weapon_map: Option<String>,
    #[arg(long)]
    test: bool,
    /// ルール/ステージ/勝敗が欠けた試合も出力する
    #[arg(long)]
    include_incomplete: bool,
    /// ファイルに書かず表示
    #[arg(long)]
    print: bool,
}

pub(crate) fn cmd_payload(a: PayloadArgs) -> Result<()> {
    let mut battles = load_battles(&a.battles)?;
    // (an analysis made before the X powers were settled rule by rule)
    s3::battle::settle_x_power(&mut battles);
    let wmap = statink::parse_weapon_map(a.weapon_map.as_deref());
    if a.print {
        for b in &battles {
            let pl = statink::build_payload(b, wmap.get(&b.index).map(|s| s.as_str()).or(a.my_weapon.as_deref()), a.test);
            println!("{}", serde_json::to_string_pretty(&pl)?);
        }
        return Ok(());
    }
    let out = a.out.clone().unwrap_or_else(|| data_dir().join("payloads"));
    let paths = statink::write_payloads(&battles, &out, a.my_weapon.as_deref(), a.test, &wmap, a.include_incomplete)?;
    let skipped = battles.len() - paths.len();
    println!("wrote {} payloads -> {}{}", paths.len(), out.display(), if skipped > 0 { format!("  (skipped {skipped} incomplete; --include-incomplete to keep)") } else { String::new() });
    Ok(())
}

#[derive(Args, Debug)]
pub(crate) struct UploadArgs {
    /// JSONファイル or ディレクトリ
    #[arg(required = true, num_args = 1..)]
    payloads: Vec<PathBuf>,
    /// stat.ink API key (または環境変数 STATINK_API_KEY)
    #[arg(long)]
    api_key: Option<String>,
    /// test=yes で送信 (保存されない)
    #[arg(long)]
    test: bool,
    #[arg(long)]
    dry_run: bool,
    /// アップロード済み記録を無視
    #[arg(long)]
    force: bool,
    /// 時刻 (start_at) のない試合も送る (stat.ink は送った時刻の試合として扱い、シーズンや
    /// スケジュールがずれる。録画に時計が映っていなければ analyze --video-start で時刻を付ける)
    #[arg(long)]
    allow_no_time: bool,
}

pub(crate) fn cmd_upload(a: UploadArgs) -> Result<()> {
    let key = match statink::api_key_from(a.api_key.as_deref()) {
        Ok(k) => k,
        Err(e) if a.dry_run => {
            eprintln!("note: {e}");
            String::new()
        }
        Err(e) => return Err(e),
    };
    let mut files: Vec<PathBuf> = Vec::new();
    for p in &a.payloads {
        if p.is_dir() {
            let mut v: Vec<PathBuf> = std::fs::read_dir(p)?.flatten().map(|e| e.path()).filter(|q| q.extension().map_or(false, |x| x == "json")).collect();
            v.sort();
            files.extend(v);
        } else {
            files.push(p.clone());
        }
    }
    let mut done = statink::load_uploaded();
    for f in files {
        let mut payload: Value = serde_json::from_str(&std::fs::read_to_string(&f)?).with_context(|| format!("reading {}", f.display()))?;
        if a.test {
            payload["test"] = Value::String("yes".into());
        }
        let uuid = payload["uuid"].as_str().unwrap_or("").to_string();
        let name = f.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        if !a.force {
            if let Some(u) = done.get(&uuid) {
                println!("skip {name}: already uploaded ({u})");
                continue;
            }
        }
        // what stat.ink would refuse, and where the payload disagrees with itself
        let check = statink::check_payload(&payload);
        if !check.errors.is_empty() {
            println!("skip {name}: stat.ink would refuse it: {}", check.errors.join("; "));
            continue;
        }
        for w in &check.warnings {
            println!("note {name}: {w}");
        }
        if payload.get("start_at").is_none() && !a.allow_no_time {
            println!("skip {name}: no start_at (give the recording's time with analyze --video-start, or --allow-no-time)");
            continue;
        }
        if a.dry_run {
            println!("[dry-run] {name}: {} {} {}", payload["rule"], payload["stage"], payload["result"]);
            continue;
        }
        let res = statink::upload_payload(&payload, &key, None)?;
        let url = res.body.get("url").and_then(|u| u.as_str()).map(|s| s.to_string());
        let state = if res.created { "created" } else if res.ok { "exists" } else { "FAILED" };
        println!("{name}: HTTP {} {state} {}", res.status, url.clone().unwrap_or_else(|| res.body.to_string()));
        if res.ok && !a.test {
            done.insert(uuid, url.unwrap_or_else(|| res.status.to_string()));
            statink::save_uploaded(&done)?;
        }
    }
    Ok(())
}

#[derive(Args, Debug)]
pub(crate) struct ReportArgs {
    /// analyze の出力JSON
    #[arg(long, num_args = 0..)]
    battles: Vec<PathBuf>,
    /// stat.ink からエクスポートした戦績JSON
    #[arg(long, num_args = 0..)]
    statink_json: Vec<PathBuf>,
    #[arg(long)]
    my_weapon: Option<String>,
    #[arg(long)]
    weapon_map: Option<String>,
    #[arg(long)]
    lobby: Option<String>,
    #[arg(long)]
    rule: Option<String>,
    #[arg(long)]
    weapon: Option<String>,
    #[arg(long)]
    last: Option<usize>,
    /// 試合一覧に表示する件数
    #[arg(long, default_value_t = 30)]
    show: usize,
    #[arg(long)]
    no_stages: bool,
    /// Markdownレポートの出力先
    #[arg(long)]
    md: Option<PathBuf>,
}

pub(crate) fn cmd_report(a: ReportArgs) -> Result<()> {
    let wmap = statink::parse_weapon_map(a.weapon_map.as_deref());
    let extracted = load_battles(&a.battles)?;
    let mut records: Vec<Record> = extracted.iter().map(|b| Record::from_json(&statink::to_feed_json(b, wmap.get(&b.index).map(|s| s.as_str()).or(a.my_weapon.as_deref())))).collect();
    for p in &a.statink_json {
        records.extend(Record::load_feed(p).with_context(|| format!("loading {}", p.display()))?);
    }
    if records.is_empty() {
        bail!("no battles given (--battles FILE.json / --statink-json FILE.json)");
    }
    records.sort_by_key(|r| std::cmp::Reverse(r.ts()));
    let all: Vec<&Record> = records.iter().collect();
    let filt = analysis::Filter { lobby: a.lobby.clone(), rule: a.rule.clone(), weapon: a.weapon.clone(), last: a.last, ..Default::default() };
    let refs = analysis::filter_battles(&all, &filt);
    let s = analysis::summarize(&refs, 3);
    print!("{}", report::render_summary(&s, !a.no_stages));
    print!("{}", report::render_records(&refs, a.show));
    print!("{}", report::render_deaths(&extracted));
    if let Some(md) = &a.md {
        if let Some(d) = md.parent() {
            std::fs::create_dir_all(d)?;
        }
        let mut doc = report::to_markdown(&s, &refs);
        doc.push_str(&report::deaths_markdown(&extracted));
        std::fs::write(md, doc)?;
        eprintln!("markdown report -> {}", md.display());
    }
    Ok(())
}

#[derive(Args, Debug)]
pub(crate) struct CompareArgs {
    #[arg(long, required = true, num_args = 1..)]
    battles: Vec<PathBuf>,
    #[arg(long, required = true, num_args = 1..)]
    statink_json: Vec<PathBuf>,
    #[arg(long)]
    my_weapon: Option<String>,
    #[arg(long)]
    weapon_map: Option<String>,
    /// 開始時刻の許容差 (秒)
    #[arg(long, default_value_t = 240.0)]
    tolerance: f64,
}

pub(crate) fn cmd_compare(a: CompareArgs) -> Result<()> {
    let extracted = load_battles(&a.battles)?;
    let mut refs = Vec::new();
    for p in &a.statink_json {
        refs.extend(Record::load_feed(p).with_context(|| format!("loading {}", p.display()))?);
    }
    refs.sort_by_key(|r| r.ts());
    let wmap = statink::parse_weapon_map(a.weapon_map.as_deref());
    let rep = compare::compare(&extracted, &refs, a.my_weapon.as_deref(), &wmap, a.tolerance);
    print!("{rep}");
    Ok(())
}
