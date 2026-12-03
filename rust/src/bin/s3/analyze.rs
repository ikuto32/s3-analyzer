//! Reading recordings: `analyze`, and the tools to check a reader (`bench`, `calibrate`, `ocr`).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{anyhow, bail, Context, Result};
use clap::Args;

use s3::battle::BattleFile;
use s3::config::data_dir;
use s3::detectors::{Detectors, Scene};
use s3::ffmpeg::{self, DecodeOptions, VideoSource};
use s3::frame;
use s3::icons::WeaponIconMatcher;
use s3::ocr::{self, Ocr};
use s3::parallel::{analyze_video, AnalyzeOptions};
use s3::pipeline::Pipeline;
use s3::scoreboard::ScoreboardParser;
use s3::{clips, report, statink};

use crate::common::*;

#[derive(Args, Debug)]
pub(crate) struct AnalyzeArgs {
    video: PathBuf,
    /// HUD を読む回数 (1 秒あたり)。既定は文字の読み方で決まる: 字形の型合わせ (--text glyphs) なら 10 (ブラウザ版と同じ)、
    /// OCR (--text ocr) なら 2
    #[arg(long)]
    fps: Option<f64>,
    #[arg(long, default_value_t = 0.0)]
    start: f64,
    #[arg(long)]
    end: Option<f64>,
    /// 出力JSON (既定 data/battles/<動画名>.json)
    #[arg(long)]
    out: Option<PathBuf>,
    /// 各フレームのこの範囲だけを解析する 'X:Y:W:H' (元動画のピクセル)。配信画面 (OBS の出力) の録画では
    /// ゲーム画面のパネルの位置 (例 0:0:1440:810)。位置推定もこの範囲で行う
    #[arg(long, value_name = "X:Y:W:H")]
    crop: Option<String>,
    /// 試合ごとの切り抜きを出力するディレクトリ
    #[arg(long)]
    clips: Option<PathBuf>,
    /// 切り抜きを再エンコード (既定はストリームコピー)
    #[arg(long)]
    reencode: bool,
    /// stat.ink 投稿JSONを出力するディレクトリ
    #[arg(long)]
    payload_dir: Option<PathBuf>,
    /// 自分のブキ (stat.ink key, 例 rapid)。アイコン認識できない場合の既定値
    #[arg(long)]
    my_weapon: Option<String>,
    /// 試合番号ごとのブキ指定 '3=hydra_atsu,4=jetsweeper'
    #[arg(long)]
    weapon_map: Option<String>,
    /// payload に test=yes を付ける
    #[arg(long)]
    test: bool,
    /// 並列ワーカー数 (0 = 自動)。動画を時間で分割し、各ワーカーがデコーダとOCRを持つ
    #[arg(long, short = 'j', default_value_t = 0)]
    jobs: usize,
    /// 動画デコードのハードウェア支援: none|cuda|auto (このマシンではソフトウェアの方が速い)
    #[arg(long, default_value = "none")]
    hwaccel: String,
    /// 非参照フレームもデコードする (既定はスキップして高速化)
    #[arg(long)]
    full_decode: bool,
    /// デコード時にこの幅へ縮小 (例 1280)
    #[arg(long)]
    width: Option<usize>,
    /// ffmpeg デコードスレッド数/ワーカー (0 = 自動)
    #[arg(long, default_value_t = 0)]
    decode_threads: usize,
    /// ワーカーが担当範囲の終端を越えて試合を追い続けられる最大秒数
    #[arg(long, default_value_t = 600.0)]
    tail: f64,
    /// 進行ログを出さない
    #[arg(long, short)]
    quiet: bool,
    /// 進み具合を出す間隔 (秒)
    #[arg(long, default_value_t = 30.0)]
    progress_every: f64,
    /// 上のアイコン(8人のやられた・スペシャルの光)を読むfps。満タンと同時に発動すると光は数フレームしか出ないので、多いほど数えられる。0 で読まない
    #[arg(long, default_value_t = 10.0)]
    icon_fps: f64,
    /// ステージ上の位置 (3Dモデルのあるステージ) を求めるfps。0 で求めない (やられる直前の 4 秒は 4fps)。
    /// 位置推定は無効にしてあり (rust/src/position/mod.rs の ENABLED)、有効にしたビルドでだけ 0 より大きい値を使える
    /// (そのビルドでの既定は 1)
    #[arg(long, default_value_t = if s3::position::ENABLED { 1.0 } else { 0.0 })]
    position_fps: f64,
    /// 位置を求める並列ワーカー数 (0 = 2)
    #[arg(long, default_value_t = 0)]
    position_jobs: usize,
    /// 読み取った文字の切り出しと OCR の結果をこのフォルダに残す (字形テンプレートの見本集め)
    #[arg(long, value_name = "DIR")]
    harvest_text: Option<PathBuf>,
    /// 文字の読み取り: glyphs (既定。ブラウザ版と同じ字形の型合わせ。data/glyphs/fonts.json に字形のない 3 つの欄だけ OCR) |
    /// ocr (すべて OCR。--harvest-text を付けたときの既定: 見本には OCR の読みを残す)
    #[arg(long)]
    text: Option<String>,
    #[command(flatten)]
    pipe: PipelineOpts,
}

pub(crate) fn cmd_analyze(a: AnalyzeArgs) -> Result<()> {
    if a.position_fps > 0.0 && !s3::position::ENABLED {
        bail!(s3::position::DISABLED);
    }
    // text by glyph matching, as the browser build reads; samples for the glyph fonts are kept with
    // OCR's reading of them, so harvesting reads by OCR unless told otherwise
    let text = a.text.clone().unwrap_or_else(|| if a.harvest_text.is_some() { "ocr" } else { "glyphs" }.to_string());
    // ten HUD readings a second for glyphs; OCR is slower by the reading and was measured at two
    let fps = a.fps.unwrap_or(if text == "ocr" { 2.0 } else { 10.0 });
    if let Some(c) = &a.crop {
        let v: Vec<usize> = c.split(':').map(|x| x.trim().parse()).collect::<Result<_, _>>().map_err(|_| anyhow::anyhow!("--crop は X:Y:W:H です ({c})"))?;
        let [x, y, w, h] = v[..] else { bail!("--crop は X:Y:W:H です ({c})") };
        if w < 320 || h < 180 {
            bail!("--crop の範囲が小さすぎます ({c})");
        }
        ffmpeg::set_crop(x, y, w, h);
    }
    let info = ffmpeg::probe(&a.video)?;
    let out = a.out.clone().unwrap_or_else(|| default_out(&a.video));
    let model = model_path(&a.pipe)?;
    let device = ocr::resolve_device(&a.pipe.device, &model)?;
    let logical = num_cpus::get();
    let end = a.end.unwrap_or(info.duration);
    let span = (end - a.start).max(0.0);
    let jobs = if a.jobs > 0 { a.jobs } else { (logical / 4).clamp(1, 8) };
    let jobs = jobs.min(((span / 600.0).ceil() as usize).max(1));
    let threads = ocr_threads(&a.pipe, device, jobs);
    let decode_threads = if a.decode_threads > 0 { a.decode_threads } else { (logical / jobs).clamp(2, 8) };
    eprintln!(
        "{}  {}x{} {:.2}fps  {}  sampling {}fps  ocr={:?}  jobs={jobs}  -> {}",
        a.video.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
        info.width,
        info.height,
        info.fps,
        report::hms(info.duration),
        fps,
        device,
        out.display()
    );
    let icons = WeaponIconMatcher::load();
    if !icons.available() {
        eprintln!("note: weapon icon assets not found under {} (scoreboard weapons will be unknown)", s3::assets::assets_dir().display());
    }
    let opts = AnalyzeOptions {
        fps,
        start: a.start,
        end: a.end,
        jobs,
        device,
        threads,
        hwaccel: a.hwaccel.parse()?,
        skip_noref: !a.full_decode,
        width: a.width,
        decode_threads,
        clock_offset: parse_clock(a.pipe.video_start.as_deref())?,
        read_clock: !a.pipe.no_clock,
        model,
        tail: a.tail,
        quiet: a.quiet,
        progress_every: a.progress_every,
        icon_fps: a.icon_fps,
        harvest: a.harvest_text.clone(),
        glyph_fonts: match text.as_str() {
            "ocr" => None,
            "glyphs" => Some(Arc::new(s3::glyphs::GlyphFonts::load_default()?)),
            other => bail!("--text は ocr か glyphs です ({other})"),
        },
        harvest_run: a.video.file_stem().map(|s| s.to_string_lossy().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect()).unwrap_or_default(),
    };
    let t0 = Instant::now();
    let mut battles = analyze_video(&a.video, &opts, &icons)?;
    if a.position_fps > 0.0 {
        s3::position_pass::annotate(&a.video, &mut battles, a.position_fps, &a.pipe.device, a.quiet, a.position_jobs)?;
        // death places come from the fixes just before each death
        for b in battles.iter_mut() {
            s3::deaths::attach_positions(b);
        }
    }
    BattleFile::new(&a.video.to_string_lossy(), battles.clone()).save(&out, a.pipe.readings)?;
    let elapsed = t0.elapsed().as_secs_f64();
    eprintln!("saved {} battles -> {}  ({elapsed:.0}s, {:.1}x realtime)", battles.len(), out.display(), if elapsed > 0.0 { span / elapsed } else { 0.0 });
    print!("{}", report::render_extracted(&battles));
    print!("{}", report::render_deaths(&battles));
    for b in &battles {
        for w in &b.warnings {
            println!("  #{}: {w}", b.index);
        }
    }
    if let Some(dir) = &a.clips {
        let paths = clips::export_clips(&a.video, &battles, dir, 3.0, 2.0, a.reencode, None, |m| eprintln!("{m}"))?;
        eprintln!("{} clips -> {}", paths.len(), dir.display());
    }
    if let Some(dir) = &a.payload_dir {
        let wmap = statink::parse_weapon_map(a.weapon_map.as_deref());
        let paths = statink::write_payloads(&battles, dir, a.my_weapon.as_deref(), a.test, &wmap, false)?;
        eprintln!("wrote {} stat.ink payloads -> {} ({} incomplete battles skipped)", paths.len(), dir.display(), battles.len() - paths.len());
    }
    Ok(())
}

#[derive(Args, Debug)]
pub(crate) struct BenchArgs {
    video: PathBuf,
    #[arg(long, default_value_t = 600.0)]
    at: f64,
    #[arg(long, default_value_t = 60.0)]
    seconds: f64,
    #[arg(long, default_value_t = 2.0)]
    fps: f64,
    #[arg(long, default_value = "none")]
    hwaccel: String,
    #[arg(long)]
    full_decode: bool,
    #[arg(long)]
    width: Option<usize>,
    #[command(flatten)]
    pipe: PipelineOpts,
}

pub(crate) fn cmd_bench(a: BenchArgs) -> Result<()> {
    let t0 = Instant::now();
    let dec = DecodeOptions { fps: a.fps, start: a.at, end: Some(a.at + a.seconds), hw: a.hwaccel.parse()?, width: a.width, skip_noref: !a.full_decode, threads: 0 };
    let frames: Vec<(f64, frame::Frame)> = VideoSource::open_with(&a.video, &dec)?.collect();
    let dt = t0.elapsed().as_secs_f64();
    let (w, h) = frames.first().map(|(_, f)| (f.width, f.height)).unwrap_or((0, 0));
    println!("decode : {} frames ({w}x{h}) of {:.0}s video in {dt:.2}s = {:.1}x realtime (hwaccel {}, skip_noref {})", frames.len(), a.seconds, a.seconds / dt.max(1e-9), a.hwaccel, !a.full_decode);
    let model = model_path(&a.pipe)?;
    let device = ocr::resolve_device(&a.pipe.device, &model)?;
    let t1 = Instant::now();
    let det = Detectors::new(Arc::new(Ocr::load(&model, device, ocr_threads(&a.pipe, device, 1))?), true);
    println!("ocr    : {} loaded on {device:?} in {:.2}s", model.display(), t1.elapsed().as_secs_f64());
    let (mut nb, mut no, mut tb, mut to) = (0usize, 0usize, 0.0f64, 0.0f64);
    for (t, f) in &frames {
        let s = Instant::now();
        if det.timer_visible(f) {
            let _ = det.read_battle_frame(f, *t, true, Default::default());
            tb += s.elapsed().as_secs_f64();
            nb += 1;
        } else {
            let _ = det.scene_non_battle(f, true);
            to += s.elapsed().as_secs_f64();
            no += 1;
        }
    }
    println!("frames : battle {nb} x {:.1} ms, other {no} x {:.1} ms", if nb > 0 { tb / nb as f64 * 1e3 } else { 0.0 }, if no > 0 { to / no as f64 * 1e3 } else { 0.0 });
    let icons = WeaponIconMatcher::load();
    let mut pipe = Pipeline::new(&det, &icons, "bench", None);
    let s = Instant::now();
    let mut last = a.at;
    for (t, f) in &frames {
        pipe.feed(*t, f);
        last = *t;
    }
    pipe.finish(last);
    let pt = s.elapsed().as_secs_f64();
    println!("pipeline: {pt:.2}s for {:.0}s of video = {:.1}x realtime per worker (decode excluded); battles seen {}", a.seconds, a.seconds / pt.max(1e-9), pipe.battles.len());
    Ok(())
}

#[derive(Args, Debug)]
pub(crate) struct CalibrateArgs {
    video: PathBuf,
    #[arg(long)]
    at: f64,
    #[arg(long)]
    out: Option<PathBuf>,
    /// ルール (カウント表示の場所の判定に使う: area/asari/yagura/hoko)
    #[arg(long)]
    rule: Option<String>,
    /// やられ中として読む (やられた理由の表示を探す)
    #[arg(long)]
    dead: bool,
    #[command(flatten)]
    pipe: PipelineOpts,
}

pub(crate) fn cmd_calibrate(a: CalibrateArgs) -> Result<()> {
    let frame = ffmpeg::frame_at(&a.video, a.at)?;
    let model = model_path(&a.pipe)?;
    let device = ocr::resolve_device(&a.pipe.device, &model)?;
    let det = Detectors::new(Arc::new(Ocr::load(&model, device, ocr_threads(&a.pipe, device, 1))?), true);
    let icons = WeaponIconMatcher::load();
    let stem = a.video.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "video".into());
    let out = a.out.clone().unwrap_or_else(|| data_dir().join("calibrate").join(format!("{stem}_{}", a.at as i64)));
    std::fs::create_dir_all(&out)?;
    let scr = det.screen(&frame);
    let mut overlay = frame.clone();
    for (name, r) in det.layout.named_boxes() {
        let crop = scr.crop(&frame, r);
        if !crop.is_empty() {
            frame::save_png(&crop, &out.join(format!("{name}.png")))?;
        }
        frame::draw_rect(&mut overlay, scr.rect(r), [0, 255, 255]);
    }
    frame::save_png(&overlay, &out.join("overlay.png"))?;
    let mut battle_frame = None;
    if det.timer_visible(&frame) {
        let ctx = s3::detectors::FrameContext { rule: a.rule.as_deref(), dead: a.dead, teams: None };
        let bf = det.read_battle_frame(&frame, a.at, true, ctx);
        if bf.hud.timer.is_some() {
            battle_frame = Some(bf);
        }
    }
    let scene = if battle_frame.is_some() { Scene::Battle } else { det.scene_non_battle(&frame, true) };
    println!("frame {:.1}s  {}x{}  scene={scene:?}  crops -> {}", a.at, frame.width, frame.height, out.display());
    match scene {
        Scene::Battle => {
            let bf = battle_frame.expect("battle frame");
            println!("{:#?}", bf.hud);
            println!("dead={:?} feed={:?}", bf.dead, bf.feed);
            let h = &bf.hud;
            println!("summary: timer={:?} count(ours-theirs)={:?}-{:?} raw={:?}-{:?} penalty={:?}-{:?} special={:?}% ready={} death_text={:?} dead_label={:?}", h.timer, h.count_l, h.count_r, h.count_l_raw, h.count_r_raw, h.penalty_l, h.penalty_r, h.special_pct, h.special_ready, h.death_text, bf.dead);
            println!("count labels={:?}", bf.labels);
            println!("special gauge={:?}", s3::gauge::read(&frame));
        }
        Scene::Scoreboard => {
            let sb = ScoreboardParser::new(&det, &icons).parse(&frame, a.at);
            println!("lobby={:?} rule={:?} stage={:?} ko={:?} top={:?} me_team={:?}", sb.lobby, sb.rule, sb.stage, sb.knockout, sb.top_result, sb.me_team());
            for p in sb.top.iter().chain(sb.bottom.iter()) {
                println!("  {:6} #{} me={} name={:?} weapon={:?}({:.2}) k/a={:?} d={:?} sp={:?} p={:?}", p.team, p.rank_in_team, p.me, p.name, p.weapon, p.weapon_score, p.kill_or_assist, p.death, p.special, p.inked);
            }
        }
        Scene::Intro => println!("intro (rule, stage) = {:?}", det.read_intro(&frame)),
        Scene::Lobby => println!("lobby = {:?}", det.read_lobby(&frame)),
        Scene::Judge | Scene::ResultBanner => println!("judge={:?} banner={:?}", det.read_judge(&frame), det.read_result_banner(&frame)),
        _ => {}
    }
    println!("clock={:?}", det.read_clock(&frame));
    Ok(())
}

#[derive(Args, Debug)]
pub(crate) struct OcrArgs {
    images: Vec<PathBuf>,
    /// OCR 前の拡大率
    #[arg(long, default_value_t = 2.0)]
    scale: f64,
    /// 画像を 1 バッチにまとめて推論する
    #[arg(long)]
    batch: bool,
    /// 合成画像で入力形状 N:W (枚数:幅ピクセル、高さ48) の推論を試す (デバイス不具合の切り分け用)
    #[arg(long, value_name = "N:W")]
    shape: Option<String>,
    #[command(flatten)]
    pipe: PipelineOpts,
}

pub(crate) fn cmd_ocr(a: OcrArgs) -> Result<()> {
    let model = model_path(&a.pipe)?;
    let device = ocr::resolve_device(&a.pipe.device, &model)?;
    let ocr = Ocr::load(&model, device, ocr_threads(&a.pipe, device, 1))?;
    if let Some(spec) = &a.shape {
        let (n, w) = spec.split_once(':').and_then(|(n, w)| Some((n.parse::<usize>().ok()?, w.parse::<usize>().ok()?))).ok_or_else(|| anyhow!("--shape expects N:W"))?;
        let mut imgs = Vec::new();
        for i in 0..n {
            let mut f = frame::Frame::zeros(w, 48);
            for y in 0..48 {
                for x in 0..w {
                    let v = (((x * 7 + y * 13 + i * 31) % 97) as f64 / 97.0 * 255.0) as u8;
                    f.set_px(x, y, [v, v, v]);
                }
            }
            imgs.push(f);
        }
        let refs: Vec<&frame::Frame> = imgs.iter().collect();
        let lines = ocr.lines(&refs, 1.0);
        println!("shape {n}x{w}: {} results", lines.len());
        return Ok(());
    }
    if a.batch {
        let mut imgs = Vec::new();
        for p in &a.images {
            imgs.push(frame::load_image(p).with_context(|| format!("loading {}", p.display()))?.0);
        }
        let refs: Vec<&frame::Frame> = imgs.iter().collect();
        for (p, l) in a.images.iter().zip(ocr.lines(&refs, a.scale)) {
            println!("{}  -> {:?} ({:.2})", p.display(), l.text, l.score);
        }
        return Ok(());
    }
    for p in &a.images {
        let (img, _) = frame::load_image(p).with_context(|| format!("loading {}", p.display()))?;
        let l = ocr.line(&img, a.scale);
        println!("{}  {}x{} x{}  -> {:?} ({:.2})", p.display(), img.width, img.height, a.scale, l.text, l.score);
    }
    Ok(())
}
