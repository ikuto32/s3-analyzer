//! `live`: a capture device or stream read as it plays, with the dashboard.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use clap::Args;

use s3::battle::BattleFile;
use s3::config::data_dir;
use s3::detectors::{Detectors, Scene};
use s3::ffmpeg::CaptureSource;
use s3::icons::WeaponIconMatcher;
use s3::ocr::{self, Ocr};
use s3::pipeline::{MultiObserver, Observer, Pipeline};
use s3::web;

use crate::common::*;

#[derive(Args, Debug)]
pub(crate) struct LiveArgs {
    /// 入力: 'video=<DirectShowデバイス名>' / rtmp://.. / udp://.. / ファイル。省略すると、前にページの
    /// 「入力の設定」で選んだ機器、なければキャプチャボードを探して読む (仮想カメラとウェブカメラは自動では
    /// 選ばない)。見つからなければ --http のページで選ぶ
    #[arg(long)]
    source: Option<String>,
    #[arg(long, default_value_t = 2.0)]
    fps: f64,
    /// 上のアイコン(8人のやられた・スペシャルの光)を読むfps。0 で読まない
    #[arg(long, default_value_t = 10.0)]
    icon_fps: f64,
    /// ブラウザ用ダッシュボードを配信するアドレス (例 127.0.0.1:8765)
    #[arg(long, value_name = "ADDR", num_args = 0..=1, default_missing_value = "127.0.0.1:8765")]
    http: Option<String>,
    #[arg(long, default_value_t = 1280)]
    width: usize,
    #[arg(long, default_value_t = 720)]
    height: usize,
    #[arg(long)]
    out: Option<PathBuf>,
    /// 指定秒数で停止 (動作確認用)
    #[arg(long)]
    max_seconds: Option<f64>,
    /// ファイルをソースにした時の再生開始位置 (秒、動作確認用)
    #[arg(long, default_value_t = 0.0)]
    start: f64,
    /// DirectShow デバイス一覧を表示して終了
    #[arg(long)]
    list_devices: bool,
    #[command(flatten)]
    pipe: PipelineOpts,
}

/// Frames a second handed to the position estimate (when it is on: `s3::position::ENABLED`).
const POSITION_FPS: f64 = 4.0;

/// The pipeline's own log lines, printed in the window `s3 live` runs in.
struct ConsoleLog;

impl Observer for ConsoleLog {
    fn log(&mut self, msg: &str) {
        println!("{msg}");
    }
}

pub(crate) fn cmd_live(a: LiveArgs) -> Result<()> {
    if a.list_devices {
        let out = std::process::Command::new("ffmpeg").args(["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"]).output().context("ffmpeg not found on PATH")?;
        let text = String::from_utf8_lossy(&out.stderr);
        print!("{text}");
        // what each picture device is, and the one read when --source is left out
        let (video, _) = s3::inputs::parse_list(&text);
        let ranked = s3::inputs::ranked(&video);
        println!();
        for d in &ranked {
            let what = match d.kind { "capture" => "キャプチャボード", "virtual" => "仮想カメラ (自動では選ばない)", "camera" => "カメラ (自動では選ばない)", _ => "不明" };
            println!("  {}  ... {what}", d.name);
        }
        match (s3::inputs::saved(), s3::inputs::choose(&ranked)) {
            (Some(n), _) if video.contains(&n) => println!("--source なしで読む機器: {n} (前にページで選んだ機器)"),
            (_, Some(d)) => println!("--source なしで読む機器: {}", d.name),
            _ => println!("--source なしでは読む機器がありません (--http のページの「入力の設定」で選べます)"),
        }
        return Ok(());
    }
    // what to read: --source; else the device chosen on the page last time (when it is there); else
    // a capture card among the devices (never a virtual camera, never a webcam); else nothing until
    // the page chooses one
    let mut input = s3::inputs::LiveInput::default();
    match &a.source {
        Some(src) => {
            input.source = Some(src.clone());
            input.how = "given";
        }
        None => {
            input.refresh(true);
            if let Some(e) = &input.error {
                eprintln!("入力の機器を一覧できません: {e}");
            }
            let names: Vec<String> = input.devices.iter().map(|d| if d.kind == "virtual" { format!("{} (仮想カメラ)", d.name) } else { d.name.clone() }).collect();
            eprintln!("この PC の映像の機器: {}", if names.is_empty() { "(なし)".to_string() } else { names.join(" / ") });
            let saved = s3::inputs::saved().filter(|n| input.devices.iter().any(|d| &d.name == n));
            if let Some(n) = saved {
                eprintln!("入力: {n} (前にページの「入力の設定」で選んだ機器)");
                input.source = Some(format!("video={n}"));
                input.how = "saved";
            } else if let Some(d) = s3::inputs::choose(&input.devices) {
                eprintln!("入力: {} (キャプチャボードとして選びました。ほかの機器は --source \"video=<名前>\" か、ページの「入力の設定」で)", d.name);
                input.source = Some(format!("video={}", d.name));
                input.how = "auto";
            } else if a.http.is_some() {
                eprintln!("キャプチャボードが見つかりません (仮想カメラとウェブカメラは自動では選びません)。ページの「入力の設定」で選んでください");
                input.how = "none";
            } else {
                bail!("キャプチャボードが見つかりません (仮想カメラとウェブカメラは自動では選びません)。--source \"video=<名前>\" で指定してください (名前は --list-devices で分かります)");
            }
        }
    }
    let input: s3::inputs::SharedInput = Arc::new(std::sync::Mutex::new(input));
    let model = model_path(&a.pipe)?;
    // starting CUDA takes a few seconds: say what is happening first
    eprintln!("OCR モデルを読み込んでいます ({}, --device {}) ...", model.display(), a.pipe.device);
    let device = ocr::resolve_device(&a.pipe.device, &model)?;
    let ocr = Arc::new(Ocr::load(&model, device, ocr_threads(&a.pipe, device, 1))?);
    let det = Detectors::new(ocr, !a.pipe.no_clock);
    let icons = WeaponIconMatcher::load();
    let first_source = input.lock().ok().and_then(|i| i.source.clone()).unwrap_or_else(|| "none".into());
    let label = format!("live:{first_source}");
    let out = a.out.clone().unwrap_or_else(|| data_dir().join("battles").join(format!("live_{}.json", chrono::Local::now().format("%Y%m%d_%H%M%S"))));
    // the dashboard: the app's pages served from here, with this analysis as their live state
    let (web_state, feed) = match &a.http {
        Some(addr) => {
            let st = web::new_state();
            let feed = s3::app_server::serve_live(addr, st.clone(), input.clone())?;
            eprintln!("ダッシュボード: http://{addr}/live.html  (ブラウザか OBS のカスタムブラウザドックで開いてください)");
            (Some(st), Some(feed))
        }
        None => (None, None),
    };
    let mut observers: Vec<Box<dyn Observer>> = Vec::new();
    if let Some(st) = &web_state {
        observers.push(Box::new(web::WebObserver::new(st.clone())));
    }
    // the pipeline's log lines ("[battle 1] ... deaths=...", "[discarded] ...") go to this window
    observers.push(Box::new(ConsoleLog));
    // (the stage positions are switched off: `s3::position::ENABLED`)
    let pos_svc = if !s3::position::ENABLED {
        None
    } else {
        match s3::position::service::PositionService::start(&a.pipe.device) {
            Ok(Some(svc)) => {
                eprintln!("位置推定: 3Dモデルのあるステージ {:?}", s3::position::service::available_stages());
                Some(svc)
            }
            Ok(None) => {
                eprintln!("位置推定: 3Dモデルがないため位置は出ません (data/position/models)");
                None
            }
            Err(e) => {
                eprintln!("位置推定を開始できません: {e:#}");
                None
            }
        }
    };
    let mut pipe = Pipeline::new(&det, &icons, &label, parse_clock(a.pipe.video_start.as_deref())?)
        .with_rates(a.icon_fps, POSITION_FPS)
        .with_observer(Box::new(MultiObserver(observers)))
        .with_position(pos_svc.as_ref().map(|s| s as &dyn s3::position::PositionSource));
    let (decode_fps, every) = s3::parallel::decode_rate(a.fps, a.icon_fps);
    eprintln!("入力 {first_source:?} を {}fps ({}x{}) で解析します (OCR: {device:?})。Ctrl-C で終了。試合は終わるごとに保存 -> {}", a.fps, a.width, a.height, out.display());
    let t0 = Instant::now();
    // whether the input shows the game at all (a stopped virtual camera, no signal): told to the pages
    let mut look = s3::look::Look::default();
    let changed = |input: &s3::inputs::SharedInput| input.lock().map_or(false, |i| i.changed);
    let mut saved = 0;
    let mut last_t = 0.0;
    let mut i = 0usize;
    let mut outage_reported = false;
    // a dimmed capture (white well under normal) is corrected before anything reads it
    let mut levels = s3::levels::Levels::new(None);
    'capture: loop {
        let (source, name) = match input.lock() {
            Ok(mut i) => {
                i.changed = false;
                (i.source.clone(), i.name().map(str::to_string))
            }
            Err(_) => (None, None),
        };
        // nothing chosen yet: the page's 「入力の設定」 chooses
        let Some(source) = source else {
            end_if_asked(&input, &mut pipe, last_t, &mut saved, &label, &out, a.pipe.readings)?;
            if let Some(st) = &web_state {
                web::set_input(st, false, "入力が選ばれていません。「入力の設定」で、ゲーム機の映像が来ているキャプチャボードを選んでください");
            }
            if a.max_seconds.map_or(false, |m| t0.elapsed().as_secs_f64() >= m) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
            continue;
        };
        let name = name.unwrap_or_else(|| source.clone());
        let replay = CaptureSource::is_file(&source);
        let is_virtual = s3::inputs::kind_of(&name) == "virtual";
        if let Some(st) = &web_state {
            web::set_input(st, false, &format!("接続中: {name}"));
        }
        let mut src = match CaptureSource::open_at(&source, decode_fps, a.width, a.height, a.start, t0) {
            Ok(s) => s,
            Err(e) if replay => return Err(e),
            Err(e) => {
                eprintln!("入力を開けません: {source}: {e:#}");
                std::thread::sleep(std::time::Duration::from_secs(2));
                continue;
            }
        };
        let mut got = 0usize;
        let mut switched = false;
        while let Some((t, mut frame)) = src.next() {
            if levels.process(t, &mut frame) {
                match levels.white() {
                    Some(w) if levels.gain() != 1.0 => eprintln!("入力の映像が暗いため明るさを補正しています (白 {w:.0} → x{:.2})。キャプチャの明るさ設定も確認してください", levels.gain()),
                    _ => eprintln!("入力の映像の明るさは正常です (補正なし)"),
                }
            }
            if got == 0 {
                eprintln!("入力を受信しています: {name}");
                if let Some(st) = &web_state {
                    web::set_input(st, true, &format!("入力: {name}"));
                }
                outage_reported = false;
            }
            got += 1;
            if let Some(feed) = &feed {
                feed.frame(&frame);
            }
            pipe.feed_frame(t, &frame);
            if i % every == 0 {
                let scene = pipe.feed(t, &frame);
                if let Some(st) = &web_state {
                    web::set_look(st, look.feed(t, &frame, scene != Scene::Other));
                }
                last_t = t;
                if pipe.battles.len() > saved {
                    saved = pipe.battles.len();
                    BattleFile::new(&label, pipe.battles.clone()).save(&out, a.pipe.readings)?;
                }
                end_if_asked(&input, &mut pipe, last_t, &mut saved, &label, &out, a.pipe.readings)?;
            }
            i += 1;
            if a.max_seconds.map_or(false, |m| t >= m) {
                break 'capture;
            }
            // the page chose another device: that one is opened
            if got % 8 == 0 && changed(&input) {
                switched = true;
                break;
            }
        }
        let errors = src.finish();
        if switched || changed(&input) {
            eprintln!("入力をページで選んだ機器に切り替えます");
            look = s3::look::Look::default();
            outage_reported = false;
            continue;
        }
        if replay {
            break;
        }
        // a capture device or stream: say once why it stopped (here and on the pages), then wait
        // for it to come back
        if !outage_reported {
            outage_reported = true;
            eprintln!("{}: {}", if got == 0 { "入力を開けません" } else { "入力が途切れました" }, source);
            for e in &errors {
                eprintln!("  ffmpeg: {e}");
            }
            let hint = if is_virtual {
                "仮想カメラはそのソフト (OBS なら「仮想カメラ開始」) が出力しているときだけ映ります。ゲーム機の映像が来ているキャプチャボードを「入力の設定」で選べます"
            } else if source.starts_with("video=") {
                "キャプチャボードがつながっているか、ほかのソフト (OBS など) が使っていないか確かめてください。機器は「入力の設定」で選び直せます (名前は --list-devices で分かります)"
            } else {
                ""
            };
            if !hint.is_empty() {
                eprintln!("  {hint}");
            }
            eprintln!("  入力が戻るまで 2 秒ごとに再接続します (Ctrl-C で終了)。");
            if let Some(st) = &web_state {
                let why = errors.first().map(|e| format!(" (ffmpeg: {})", e.chars().take(160).collect::<String>())).unwrap_or_default();
                web::set_input(st, false, &format!("{}: {name}{why}。{hint}", if got == 0 { "入力を開けません" } else { "入力が途切れました" }));
            }
        }
        if a.max_seconds.map_or(false, |m| t0.elapsed().as_secs_f64() >= m) {
            break;
        }
        // (a device chosen on the page meanwhile is opened at once; the battle that was being read
        // can be ended meanwhile)
        for _ in 0..20 {
            end_if_asked(&input, &mut pipe, last_t, &mut saved, &label, &out, a.pipe.readings)?;
            if changed(&input) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    pipe.finish(last_t);
    BattleFile::new(&label, pipe.battles.clone()).save(&out, a.pipe.readings)?;
    eprintln!("saved {} battles -> {}", pipe.battles.len(), out.display());
    if web_state.is_some() {
        // let the dashboard fetch the final state (it asks a few times a second) before the server goes away
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
    Ok(())
}

/// The page's 「試合終了」 (`POST api/end_battle`), when it was asked for: the open battle closed
/// now (`t`: the last frame read) as an automatic end closes it, the page told, and the session's
/// file written with it.
fn end_if_asked(input: &s3::inputs::SharedInput, pipe: &mut Pipeline<'_>, t: f64, saved: &mut usize, label: &str, out: &std::path::Path, readings: bool) -> Result<()> {
    if !s3::inputs::take_end(input) {
        return Ok(());
    }
    let ended = pipe.end_by_hand(t);
    s3::inputs::answer_end(input, ended);
    if ended {
        eprintln!("試合をページの「試合終了」で終えました");
    }
    if pipe.battles.len() > *saved {
        *saved = pipe.battles.len();
        BattleFile::new(label, pipe.battles.clone()).save(out, readings)?;
    }
    Ok(())
}
