//! Survey walks (`survey`): ground truth for the stage models from a walk in さんぽ, where the player
//! stops, opens the map, turns the camera with the map open, closes it and walks on
//! (s3::position::survey). Data in data/position/survey/<session>/.
//!
//!   scan    map views, the badge followed through each, the turning centre of every stop
//!   probe   localise the still frames around every stop (for tools/stage3d/calibrate.py --survey)
//!   walk    localise the whole walk, pick the side of the stage, score both at the stops
//!   frames  the walk's frames as model images (tools/stage3d/sfm.py)
//!   splat       a Gaussian-splatting dataset (Brush: COLMAP layout, masks, the odd stops as eval views)
//!   splat-eval  the splat's renders of the eval views against the real frames
//!   splat-render  the splat drawn at a dataset image's pose (checks the renderer)
//!   warp    a local correction of the model -> drawing mapping, fitted on the even stops

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use s3::ffmpeg::{self, DecodeOptions, VideoSource};
use s3::frame::{Frame, Rect};
use s3::position::mapscreen::MapScreen;
use s3::position::survey::{self as sv, BadgeTemplates, Hit, Searcher};

#[derive(Args, Debug)]
pub(crate) struct SurveyArgs {
    #[command(subcommand)]
    cmd: SurveyCmd,
}

#[derive(Subcommand, Debug)]
enum SurveyCmd {
    /// マップを開いた場面を探し、自分のアイコンを追って立ち止まった位置 (回転の中心) を求める
    Scan(ScanArgs),
    /// 立ち止まった前後のフレームを 3D モデルで位置推定する (calibrate.py --survey 用)
    Probe(ProbeArgs),
    /// 歩いた全体を位置推定し、ステージのどちら側にいるかを決めて、立ち止まった位置で採点する
    Walk(WalkArgs),
    /// 歩いた映像のフレームをモデル用の画像として書き出す (sfm.py 用)
    Frames(FramesArgs),
    /// 3D Gaussian Splatting の学習データを作る (Brush 用: COLMAP 形式、マスク、奇数番目の停止位置を評価用に)
    Splat(SplatArgs),
    /// Gaussian Splatting の評価画像を実際のフレームと比べる
    SplatEval(SplatEvalArgs),
    /// Gaussian Splatting のモデルを、学習データの画像の姿勢で描画する (描画の確認用)
    SplatRender(SplatRenderArgs),
    /// 調査の停止位置からモデル→地図の対応を局所的に補正し、奇数番目の停止位置で採点する
    Warp(WarpArgs),
}

pub(crate) fn cmd_survey(a: SurveyArgs) -> Result<()> {
    match a.cmd {
        SurveyCmd::Scan(a) => cmd_scan(a),
        SurveyCmd::Probe(a) => cmd_probe(a),
        SurveyCmd::Walk(a) => cmd_walk(a),
        SurveyCmd::Frames(a) => cmd_frames(a),
        SurveyCmd::Splat(a) => cmd_splat(a),
        SurveyCmd::SplatEval(a) => cmd_splat_eval(a),
        SurveyCmd::SplatRender(a) => cmd_splat_render(a),
        SurveyCmd::Warp(a) => cmd_warp(a),
    }
}

fn survey_dir() -> PathBuf {
    s3::config::data_dir().join("position").join("survey")
}

/// Session key of a recording, as tools/stage3d/sfm.py `session_name`: its first word (24 characters
/// at most), plus the YouTube id of names ending in "[<id>]".
fn session_name(video: &Path) -> String {
    let stem = video.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let base: String = stem.split(' ').next().unwrap_or("").replace('-', "_").chars().take(24).collect();
    let id = stem.strip_suffix(']').and_then(|s| s.rsplit_once('[')).map(|(_, id)| id.to_string()).filter(|id| id.len() == 11);
    match id {
        Some(id) => format!("{base}_{id}"),
        None => base,
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Stop {
    name: String,
    battle: u32,
    stage: String,
    rule: String,
    /// first frame with the map (close button) on screen
    t_open: f64,
    /// the crispest map frame (saved as <name>_map.png)
    t_map: f64,
    /// first and last map frame of the 10-per-second scan
    span: [f64; 2],
    /// the badge in the first open frame
    badge: Option<[f64; 2]>,
    badge_score: Option<f32>,
    heading_deg: Option<i32>,
    shape: Option<String>,
    /// turning centre (map-screen pixels, 1280x720): where the player stood; None when the stop was
    /// not still (or the badge not followed)
    centre: Option<[f64; 2]>,
    centre_hits: usize,
    centre_frames: usize,
    centre_turn_deg: f64,
    centre_resid_px: Option<f64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    rejected: bool,
}

#[derive(Serialize, Deserialize, Debug)]
struct Survey {
    video: String,
    session: String,
    stage: String,
    rule: String,
    points: Vec<Stop>,
    /// per badge shape (head, squid): offset of the template centre from the turning centre
    centre_offsets: Vec<[f64; 2]>,
}

fn load_surveys(stage: &str) -> Result<Vec<Survey>> {
    let mut out = Vec::new();
    let dir = survey_dir();
    if !dir.exists() {
        return Ok(out);
    }
    for e in std::fs::read_dir(&dir)? {
        let p = e?.path().join("points.json");
        if p.exists() {
            let s: Survey = serde_json::from_slice(&std::fs::read(&p)?).with_context(|| p.display().to_string())?;
            if s.stage == stage {
                out.push(s);
            }
        }
    }
    out.sort_by(|a, b| a.session.cmp(&b.session));
    Ok(out)
}

fn decoder(video: &Path, fps: f64, start: f64, end: f64) -> Result<VideoSource> {
    let o = DecodeOptions { fps, start: start.max(0.0), end: Some(end), width: Some(1280), skip_noref: false, ..Default::default() };
    VideoSource::open_with(video, &o)
}

// ------------------------------------------------------------------------------------------- scan
#[derive(Args, Debug)]
struct ScanArgs {
    /// さんぽの録画
    #[arg(long)]
    video: PathBuf,
    /// ステージ (stat.ink のキー)
    #[arg(long)]
    stage: String,
    /// ルール (stat.ink のキー: area, yagura, hoko, asari, nawabari)
    #[arg(long)]
    rule: String,
    /// アイコンのテンプレートを作る: 停止位置の番号:x,y (拡大して目で決めた回転の中心)。頭の形、イカの形の順に
    #[arg(long)]
    seed: Vec<String>,
    #[arg(long, default_value_t = 0.0)]
    start: f64,
    #[arg(long)]
    end: Option<f64>,
}

const SCAN_FPS: f64 = 10.0;
const TRACK_FPS: f64 = 20.0;
const TRACK_WIN: usize = 30;
const TRACK_TURN: i32 = 40;
const TRACK_MIN_SCORE: f32 = 0.55;
/// a still stop: at least this many followed frames, and this share of them about one centre
const MIN_CENTRE_HITS: usize = 8;
const MIN_CENTRE_SHARE: f64 = 0.6;
const CENTRE_TOL_PX: f64 = 3.0;

fn cmd_scan(a: ScanArgs) -> Result<()> {
    let video = a.video.canonicalize().with_context(|| a.video.display().to_string())?;
    let sess = session_name(&video);
    let out = survey_dir().join(&sess);
    std::fs::create_dir_all(&out)?;
    let ms = MapScreen::load()?;
    let info = ffmpeg::probe(&video)?;
    let end = a.end.unwrap_or(info.duration);
    // 1. map views at SCAN_FPS
    let mut spans: Vec<[f64; 2]> = Vec::new();
    for (t, f) in decoder(&video, SCAN_FPS, a.start, end)? {
        let (c, s) = ms.scores(&f);
        if c >= 0.8 && s >= 0.5 {
            match spans.last_mut() {
                Some(sp) if t - sp[1] <= 0.5 => sp[1] = t,
                _ => spans.push([t, t]),
            }
        }
    }
    eprintln!("{} map views", spans.len());
    // 2. per view at the full frame rate: the opening, and the crispest frame
    let fps = info.fps.max(1.0);
    let mut stops: Vec<Stop> = spans
        .par_iter()
        .filter_map(|sp| {
            let s0 = sp[0] - 1.0;
            let mut t_open = None;
            let mut best: Option<(f64, f64, Frame)> = None;
            for (t, f) in decoder(&video, fps, s0, sp[1] + 0.6).ok()? {
                let (c, _) = ms.scores(&f);
                if t_open.is_none() && c >= 0.6 {
                    t_open = Some(t);
                }
                if c > 0.9 {
                    let k = sv::map_contrast(&f);
                    if best.as_ref().map_or(true, |b| k > b.0) {
                        best = Some((k, t, f));
                    }
                }
            }
            let (t_open, (_, t_map, f)) = (t_open?, best?);
            let name = format!("{sess}_b01_{:08.2}", t_open);
            s3::frame::save_png(&f, &out.join(format!("{name}_map.png"))).ok()?;
            Some(Stop {
                name,
                battle: 1,
                stage: a.stage.clone(),
                rule: a.rule.clone(),
                t_open: (t_open * 1000.0).round() / 1000.0,
                t_map: (t_map * 1000.0).round() / 1000.0,
                span: [sp[0], sp[1]],
                badge: None,
                badge_score: None,
                heading_deg: None,
                shape: None,
                centre: None,
                centre_hits: 0,
                centre_frames: 0,
                centre_turn_deg: 0.0,
                centre_resid_px: None,
                rejected: false,
            })
        })
        .collect();
    stops.sort_by(|x, y| x.t_open.partial_cmp(&y.t_open).unwrap());
    // 3. the badge templates: from seeds, or the saved ones
    let tpl = if a.seed.is_empty() {
        BadgeTemplates::load()?
    } else {
        let mut seeds = Vec::new();
        for s in &a.seed {
            let (i, xy) = s.split_once(':').context("--seed i:x,y")?;
            let (x, y) = xy.split_once(',').context("--seed i:x,y")?;
            let st = stops.get(i.parse::<usize>()?).context("--seed: no such stop")?;
            let (f, _) = s3::frame::load_image(&out.join(format!("{}_map.png", st.name)))?;
            seeds.push((f, x.parse::<f64>()?, y.parse::<f64>()?));
        }
        let t = BadgeTemplates::from_seeds(&seeds);
        t.save()?;
        t
    };
    // 4. the badge through every open frame of each view
    let tracks: Vec<Vec<Hit>> = stops.par_iter().map(|st| track(&video, st, &ms, &tpl).unwrap_or_default()).collect();
    for (st, h) in stops.iter_mut().zip(&tracks) {
        if let Some(f) = h.first() {
            st.badge = Some([f.x, f.y]);
            st.badge_score = Some(f.score);
            st.heading_deg = Some(f.angle);
            st.shape = Some(if f.shape == 0 { "head" } else { "squid" }.into());
        }
        st.centre_frames = h.len();
    }
    std::fs::write(out.join("tracks.json"), serde_json::to_string(&tracks)?)?;
    // 5. turning centres: a first fit, then again from the still stops only (a player moving with the
    // map open fits no centre and would only pull the shape offsets)
    let shapes = tpl.shapes.len();
    let fit = sv::fit_centres(&tracks, shapes, 4, CENTRE_TOL_PX);
    let still: Vec<bool> = fit.used.iter().zip(&tracks).map(|(u, h)| {
        let n = u.iter().filter(|&&x| x).count();
        n >= MIN_CENTRE_HITS && n as f64 >= MIN_CENTRE_SHARE * h.len() as f64
    }).collect();
    let kept: Vec<Vec<Hit>> = tracks.iter().zip(&still).map(|(h, &s)| if s { h.clone() } else { Vec::new() }).collect();
    let fit = sv::fit_centres(&kept, shapes, 4, CENTRE_TOL_PX);
    let res: Vec<f64> = fit.resid.iter().zip(&fit.used).flat_map(|(r, u)| r.iter().zip(u).filter(|(_, &u)| u).map(|(e, _)| *e)).collect();
    eprintln!(
        "template centre offsets from the turning centre: {:?}; residual median {:.2} px, 90th pct {:.2} px over {} frames",
        fit.offsets.iter().map(|o| [(o[0] * 100.0).round() / 100.0, (o[1] * 100.0).round() / 100.0]).collect::<Vec<_>>(),
        pct(&res, 50.0),
        pct(&res, 90.0),
        res.len()
    );
    for (i, st) in stops.iter_mut().enumerate() {
        let u = &fit.used[i];
        st.centre_hits = u.iter().filter(|&&x| x).count();
        if let Some(c) = fit.centres[i].filter(|_| still[i]) {
            st.centre = Some([(c[0] * 100.0).round() / 100.0, (c[1] * 100.0).round() / 100.0]);
            let r: Vec<f64> = fit.resid[i].iter().zip(u).filter(|(_, &u)| u).map(|(e, _)| *e).collect();
            st.centre_resid_px = Some((pct(&r, 50.0) * 100.0).round() / 100.0);
            let angs: Vec<f64> = kept[i].iter().zip(u).filter(|(_, &u)| u).map(|(h, _)| h.angle as f64).collect();
            st.centre_turn_deg = turned(&angs);
        } else {
            eprintln!("{}: left out ({} of {} frames turn about one point)", st.name, st.centre_hits, st.centre_frames);
        }
    }
    let n_ok = stops.iter().filter(|s| s.centre.is_some()).count();
    let survey = Survey {
        video: video.display().to_string(),
        session: sess.clone(),
        stage: a.stage.clone(),
        rule: a.rule.clone(),
        points: stops,
        centre_offsets: fit.offsets.clone(),
    };
    std::fs::write(out.join("points.json"), serde_json::to_string_pretty(&survey)?)?;
    sheets(&out, &survey.points)?;
    eprintln!("{n_ok} of {} stops have a centre -> {}", survey.points.len(), out.display());
    Ok(())
}

fn pct(v: &[f64], p: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let k = (p / 100.0 * (s.len() - 1) as f64).round() as usize;
    s[k]
}

/// How far the camera turned (the circular range of the angles, degrees).
fn turned(angs: &[f64]) -> f64 {
    if angs.len() < 2 {
        return 0.0;
    }
    let mut s: Vec<f64> = angs.iter().map(|a| a.rem_euclid(360.0)).collect();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut gap = s[0] + 360.0 - s[s.len() - 1];
    for w in s.windows(2) {
        gap = gap.max(w[1] - w[0]);
    }
    360.0 - gap
}

/// The badge in every open frame of a stop's map view: searched whole in the first, then followed.
fn track(video: &Path, st: &Stop, ms: &MapScreen, tpl: &BadgeTemplates) -> Result<Vec<Hit>> {
    let mut hits: Vec<Hit> = Vec::new();
    let mut last: Option<Hit> = None;
    for (_t, f) in decoder(video, TRACK_FPS, st.t_open, st.span[1] + 0.4)? {
        // fading in or out the icon is half transparent
        if ms.scores(&f).0 < 0.9 {
            continue;
        }
        let se = Searcher::new(tpl, &f);
        let h = match &last {
            None => se.find(),
            Some(p) => match se.follow(p, TRACK_WIN, TRACK_TURN) {
                Some(h) if h.score >= TRACK_MIN_SCORE => Some(h),
                _ => se.near(p.x, p.y, TRACK_WIN),
            },
        };
        if let Some(h) = h.filter(|h| h.score >= TRACK_MIN_SCORE) {
            hits.push(h);
            last = Some(h);
        }
    }
    Ok(hits)
}

/// review_<k>.png: 64 px around each stop's centre (or badge) enlarged twice, the place marked;
/// coverage.png: every stop on the first map picture.
fn sheets(out: &Path, stops: &[Stop]) -> Result<()> {
    let mut tiles: Vec<Frame> = Vec::new();
    for st in stops {
        let (f, _) = s3::frame::load_image(&out.join(format!("{}_map.png", st.name)))?;
        let mut t = Frame::zeros(128, 128);
        if let Some(c) = st.centre.or(st.badge) {
            let (cx, cy) = (c[0].round() as i32, c[1].round() as i32);
            let crop = f.crop(Rect::new(cx - 32, cy - 32, cx + 32, cy + 32));
            if crop.width > 0 && crop.height > 0 {
                t = crop.resize(128, 128);
            }
            let col = if st.centre.is_some() { [0, 255, 0] } else { [0, 0, 255] };
            for k in -5i32..=5 {
                t.set_px((64 + k) as usize, 64, col);
                t.set_px(64, (64 + k) as usize, col);
            }
        }
        tiles.push(t);
    }
    for (k, chunk) in tiles.chunks(80).enumerate() {
        let rows = (chunk.len() + 9) / 10;
        let mut sheet = Frame::zeros(1280, 128 * rows);
        for (i, t) in chunk.iter().enumerate() {
            let (ox, oy) = ((i % 10) * 128, (i / 10) * 128);
            for y in 0..128 {
                for x in 0..128 {
                    sheet.set_px(ox + x, oy + y, t.px(x, y));
                }
            }
        }
        s3::frame::save_png(&sheet, &out.join(format!("review_{k}.png")))?;
    }
    if let Some(first) = stops.first() {
        let (mut base, _) = s3::frame::load_image(&out.join(format!("{}_map.png", first.name)))?;
        for p in base.data.iter_mut() {
            *p /= 2;
        }
        for st in stops {
            let Some(c) = st.centre.or(st.badge) else { continue };
            let col = if st.centre.is_some() { [0, 255, 255] } else { [0, 0, 255] };
            for dy in -4i32..=4 {
                for dx in -4i32..=4 {
                    if dx * dx + dy * dy <= 16 {
                        let (x, y) = (c[0] as i32 + dx, c[1] as i32 + dy);
                        if x >= 0 && y >= 0 && (x as usize) < base.width && (y as usize) < base.height {
                            base.set_px(x as usize, y as usize, col);
                        }
                    }
                }
            }
        }
        s3::frame::save_png(&base, &out.join("coverage.png"))?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------ probe
#[derive(Args, Debug)]
struct ProbeArgs {
    #[arg(long)]
    stage: String,
    /// 3D モデルのフォルダ (model.json など。export_model.py の出力)
    #[arg(long)]
    model_dir: PathBuf,
    /// 書き出し先 (calibrate.py は作業フォルダの survey_probes.json を読む)
    #[arg(long)]
    out: PathBuf,
    #[arg(long, default_value_t = 10.0)]
    fps: f64,
    /// 実行デバイス: auto|cpu|cuda
    #[arg(long, default_value = "auto")]
    device: String,
    /// Gaussian Splatting のモデル (.ply、同じ座標の 3D モデルから学習したもの): 描画と照合して姿勢を補正する
    #[arg(long)]
    splat: Option<PathBuf>,
    /// 補正の繰り返し回数
    #[arg(long, default_value_t = 1)]
    refine_iters: usize,
}

/// Seconds on each side of a map view that are localised (the player stands still around it).
const STILL_S: f64 = 2.0;

type Networks = (s3::position::features::Extractor, s3::position::localizer::Localizer, Arc<s3::position::matcher::LightGlue>);

fn localizer(dir: &Path, device: &str) -> Result<Networks> {
    let model = s3::position::model::StageModel::load_dir(dir)?;
    eprintln!("model {}: {} points, {} images", dir.display(), model.meta.n_points, model.meta.n_frames);
    let (ext, lg) = s3::position::load_networks(device)?;
    let lg = Arc::new(lg);
    let mut loc = s3::position::localizer::Localizer::new(model, lg.clone());
    // calibrations are measured with every pose, also those the current one puts off the stage
    loc.core.check_bounds = false;
    Ok((ext, loc, lg))
}

fn cmd_probe(a: ProbeArgs) -> Result<()> {
    use s3::position::pnp::Pose;
    let (ext, mut loc, lg) = localizer(&a.model_dir, &a.device)?;
    let refiner = match &a.splat {
        Some(p) => {
            let t0 = std::time::Instant::now();
            let sp = s3::position::splat::Splats::load_ply(p)?;
            eprintln!("splat {}: {} splats ({:.1}s)", p.display(), sp.len(), t0.elapsed().as_secs_f64());
            Some(s3::position::refine::Refiner::new(sp, loc.core.model.camera()))
        }
        None => None,
    };
    let (mut n_refined, mut n_tried) = (0usize, 0usize);
    let mut moved: Vec<f64> = Vec::new();
    let ms = MapScreen::load()?;
    let mut points = Vec::new();
    for s in load_surveys(&a.stage)? {
        let video = PathBuf::from(&s.video);
        for (i, st) in s.points.iter().enumerate() {
            if st.rejected || st.centre.is_none() {
                continue;
            }
            // before the opening and after the closing, never into a neighbouring view
            let t_close = st.span[1] + 0.1;
            let prev = s.points[..i].iter().map(|q| q.span[1] + 0.4).fold(0.0, f64::max);
            let next = s.points[i + 1..].iter().map(|q| q.t_open - 0.1).fold(f64::INFINITY, f64::min);
            let mut frames = Vec::new();
            for (w0, w1, after) in [((st.t_open - STILL_S).max(prev), st.t_open - 0.05, false), (t_close + 0.2, (t_close + 0.2 + STILL_S).min(next), true)] {
                if w1 <= w0 {
                    continue;
                }
                loc.reset_tracking();
                for (t, f) in decoder(&video, a.fps, w0, w1)? {
                    if ms.shown(&f) {
                        continue;
                    }
                    let feats = ext.extract(&f)?;
                    if loc.localize(&feats)?.is_some() {
                        let l = loc.core.last.clone();
                        let dt = if after { t - t_close } else { t - st.t_open };
                        let mut row = serde_json::json!({"t": (t * 1000.0).round() / 1000.0, "dt": (dt * 1000.0).round() / 1000.0,
                            "center": l.center, "R": l.rot, "inliers": l.inliers});
                        if let (Some(rf), Some(c), Some(r)) = (&refiner, l.center, l.rot) {
                            // the localised pose, then the one the splat's render gives (kept apart as center_loc / R_loc)
                            let t3 = [0, 1, 2].map(|k| -(r[k][0] * c[0] + r[k][1] * c[1] + r[k][2] * c[2]));
                            let p0 = Pose { r, t: t3 };
                            let (p1, infos) = rf.refine(&ext, &lg, &feats, &p0, a.refine_iters)?;
                            n_tried += 1;
                            let c1 = p1.center();
                            let mv = ((c1[0] - c[0]).powi(2) + (c1[1] - c[1]).powi(2) + (c1[2] - c[2]).powi(2)).sqrt();
                            if infos.iter().any(|i| i.inliers >= rf.min_inliers) {
                                n_refined += 1;
                                moved.push(mv);
                            }
                            row["center_loc"] = serde_json::json!(c);
                            row["R_loc"] = serde_json::json!(r);
                            row["center"] = serde_json::json!(c1);
                            row["R"] = serde_json::json!(p1.r);
                            row["refine"] = serde_json::to_value(&infos)?;
                        }
                        frames.push(row);
                    }
                }
            }
            eprintln!("{}: {} frames localised", st.name, frames.len());
            points.push(serde_json::json!({"name": st.name, "session": s.session, "t_open": st.t_open, "t_close": t_close, "frames": frames}));
        }
    }
    if refiner.is_some() {
        eprintln!("refined {n_refined} of {n_tried} poses; camera moved by median {:.4} model units", pct(&moved, 50.0));
    }
    std::fs::write(&a.out, serde_json::to_string(&serde_json::json!({"points": points}))?)?;
    eprintln!("-> {}", a.out.display());
    Ok(())
}

// ------------------------------------------------------------------------------------------- walk
#[derive(Args, Debug)]
struct WalkArgs {
    #[arg(long)]
    stage: String,
    #[arg(long)]
    model_dir: PathBuf,
    #[arg(long, default_value_t = 5.0)]
    fps: f64,
    /// 位置推定の結果を保存する / あれば読み直す (推定をやり直さずに側の決め方だけ試す)
    #[arg(long)]
    fixes: Option<PathBuf>,
    /// 位置の飛び 1 本あたりのコストの単位 (試し打ちライン)
    #[arg(long, default_value_t = 1.0)]
    lines: f64,
    /// 向きの飛びのコストの単位 (度)
    #[arg(long, default_value_t = 45.0)]
    degrees: f64,
    /// 採点に使う、マップを開く前の秒数
    #[arg(long, default_value_t = 1.5)]
    before: f64,
    /// 各フレームの位置と選んだ側、停止位置の正解を JSON に書き出す (調べる用)
    #[arg(long)]
    trace: Option<PathBuf>,
    /// 自分の影の向きで側を決める重み (0: 使わない)
    #[arg(long, default_value_t = 0.0)]
    shadow_weight: f64,
    /// 影の向きのモデル (無ければ偶数番目の停止位置の前のフレームで当てはめて書き出す)
    #[arg(long)]
    shadow_model: Option<PathBuf>,
    #[arg(long, default_value = "auto")]
    device: String,
}

fn cmd_walk(a: WalkArgs) -> Result<()> {
    use s3::position::side::{smooth, Sample, SideCosts, Symmetry};
    let surveys = load_surveys(&a.stage)?;
    let Some(s) = surveys.first() else { bail!("no survey of {}", a.stage) };
    let video = PathBuf::from(&s.video);
    let fixes: Vec<(f64, s3::position::Fix)> = match &a.fixes {
        Some(p) if p.exists() => serde_json::from_slice(&std::fs::read(p)?)?,
        _ => {
            let (ext, mut loc, _) = localizer(&a.model_dir, &a.device)?;
            let ms = MapScreen::load()?;
            let t0 = s.points.first().map_or(0.0, |p| p.t_open - 10.0);
            let t1 = s.points.last().map_or(0.0, |p| p.span[1] + 5.0);
            let mut out = Vec::new();
            for (t, f) in decoder(&video, a.fps, t0, t1)? {
                if ms.shown(&f) {
                    loc.reset_tracking();
                    continue;
                }
                let feats = ext.extract(&f)?;
                if let Some(fx) = loc.localize(&feats)? {
                    out.push((t, fx));
                }
            }
            if let Some(p) = &a.fixes {
                std::fs::write(p, serde_json::to_string(&out)?)?;
            }
            out
        }
    };
    eprintln!("{} fixes", fixes.len());
    let rule = Some(s.rule.as_str());
    let sym = Symmetry::of(&a.stage, rule).context("stage symmetry")?;
    let mut samples: Vec<Sample> = fixes.iter().map(|(t, f)| Sample::of(*t, f)).collect();
    let to_drawing = sv::screen_to_drawing(&a.stage, rule, 0)?;
    let d_lines = |p: [f64; 2], q: [f64; 2]| ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt() / s3::position::PX_PER_LINE;
    // the frames shortly before a map opening, and whether the model put that stop on the twin (the
    // truth of the side), from the frames as localised
    let window = |smp: &[Sample], t_open: f64, before: f64| -> Vec<usize> { (0..smp.len()).filter(|&i| smp[i].t >= t_open - before && smp[i].t < t_open).collect() };
    let truth_of = |smp: &[Sample], sel: &[usize], gt: [f64; 2]| -> ([f64; 2], u8) {
        let raw = [pct(&sel.iter().map(|&i| smp[i].x).collect::<Vec<_>>(), 50.0), pct(&sel.iter().map(|&i| smp[i].y).collect::<Vec<_>>(), 50.0)];
        let tw = sym.twin(raw[0], raw[1], 0.0);
        (raw, (d_lines([tw.0, tw.1], gt) < d_lines(raw, gt)) as u8)
    };
    if a.shadow_weight > 0.0 || a.shadow_model.is_some() {
        use s3::position::shadow::{self, ShadowModel};
        let feats = shadow_features(&video, &fixes, a.fps, a.fixes.as_deref())?;
        let model: ShadowModel = match &a.shadow_model {
            Some(p) if p.exists() => serde_json::from_slice(&std::fs::read(p)?)?,
            _ => {
                // the frames before the even stops, with their real heading
                let (mut fs, mut hs) = (Vec::new(), Vec::new());
                for (k, st) in s.points.iter().enumerate() {
                    let Some(c) = st.centre else { continue };
                    let sel = window(&samples, st.t_open, a.before);
                    if k % 2 == 1 || sel.is_empty() {
                        continue;
                    }
                    let (_, truth) = truth_of(&samples, &sel, to_drawing(c));
                    for i in window(&samples, st.t_open, 1.5) {
                        fs.push(feats[i].clone());
                        hs.push(samples[i].heading + 180.0 * truth as f64);
                    }
                }
                let m = ShadowModel::fit(&fs, &hs, 0.1).context("shadow fit")?;
                eprintln!("shadow model from {} frames of the even stops: shadows fall at {:.0} deg on the drawing ({} x {} grid)", fs.len(), m.sun_deg, shadow::COLS, shadow::ROWS);
                if let Some(p) = &a.shadow_model {
                    std::fs::write(p, serde_json::to_string(&m)?)?;
                }
                m
            }
        };
        for (smp, f) in samples.iter_mut().zip(&feats) {
            smp.shadow = model.score(f, smp.heading);
        }
    }
    // the walk starts on the own spawn: the own side
    let sides = smooth(&samples, &sym, Some(0), &SideCosts { lines: a.lines, degrees: a.degrees, gap: 0.4, shadow: a.shadow_weight });
    let (mut e_raw, mut e_side) = (Vec::new(), Vec::new());
    // the odd stops (calibrate.py --survey-test odd, `s3 survey warp`: never fitted)
    let (mut o_raw, mut o_side, mut o_best) = (Vec::new(), Vec::new(), Vec::new());
    let (mut n, mut side_ok) = (0, 0);
    let (mut odd_n, mut odd_ok, mut shadow_ok) = (0, 0, 0);
    let mut trace_stops = Vec::new();
    for (k, st) in s.points.iter().enumerate() {
        let Some(c) = st.centre else { continue };
        let gt = to_drawing(c);
        // the frames just before the map opened
        let sel = window(&samples, st.t_open, a.before);
        if sel.is_empty() {
            continue;
        }
        let med = |v: Vec<f64>| pct(&v, 50.0);
        let (raw, truth) = truth_of(&samples, &sel, gt);
        let unf: Vec<(f64, f64)> = sel.iter().map(|&i| {
            let p = &samples[i];
            if sides[i] == 1 { let (x, y, _) = sym.twin(p.x, p.y, p.heading); (x, y) } else { (p.x, p.y) }
        }).collect();
        let un = [med(unf.iter().map(|p| p.0).collect()), med(unf.iter().map(|p| p.1).collect())];
        let d = |p: [f64; 2]| d_lines(p, gt);
        let tw = sym.twin(raw[0], raw[1], 0.0);
        let mine = (sel.iter().filter(|&&i| sides[i] == 1).count() * 2 > sel.len()) as u8;
        side_ok += (mine == truth) as usize;
        trace_stops.push(serde_json::json!({"k": k, "t_open": st.t_open, "gt": gt, "truth": truth, "mine": mine}));
        n += 1;
        e_raw.push(d(raw));
        e_side.push(d(un));
        if k % 2 == 1 {
            odd_n += 1;
            odd_ok += (mine == truth) as usize;
            // the shadow alone (the stop's frames summed)
            let sh: f64 = sel.iter().map(|&i| samples[i].shadow).sum();
            shadow_ok += ((sh < 0.0) as u8 == truth && sh != 0.0) as usize;
            o_raw.push(d(raw));
            o_side.push(d(un));
            o_best.push(d(raw).min(d([tw.0, tw.1])));
        }
    }
    if let Some(p) = &a.trace {
        let smp: Vec<_> = fixes.iter().zip(&sides).map(|((t, f), s)| serde_json::json!([t, f.x, f.y, f.heading, s, f.inliers])).collect();
        std::fs::write(p, serde_json::to_string(&serde_json::json!({"centre": match sym { Symmetry::Point(m) => m, Symmetry::Mirror { a, .. } => a }, "samples": smp, "stops": trace_stops}))?)?;
    }
    let flips = sides.windows(2).filter(|w| w[0] != w[1]).count();
    println!("stops {n}: side right at {side_ok}; side changes chosen {flips}");
    println!("as localised:   median {:.2}  90th pct {:.2} lines", pct(&e_raw, 50.0), pct(&e_raw, 90.0));
    println!("with the side:  median {:.2}  90th pct {:.2} lines", pct(&e_side, 50.0), pct(&e_side, 90.0));
    println!("odd stops: side right at {odd_ok} of {odd_n} (the shadow alone: {shadow_ok})");
    println!("odd stops ({}): as localised {:.2} / {:.2}, with the side {:.2} / {:.2}, right side given {:.2} / {:.2} lines",
        o_raw.len(), pct(&o_raw, 50.0), pct(&o_raw, 90.0), pct(&o_side, 50.0), pct(&o_side, 90.0), pct(&o_best, 50.0), pct(&o_best, 90.0));
    Ok(())
}

/// The shadow features (shadow.rs) of every fix's frame: decoded again at the fixes' times, cached
/// beside the fixes as <fixes>.shadow.json.
fn shadow_features(video: &Path, fixes: &[(f64, s3::position::Fix)], fps: f64, cache: Option<&Path>) -> Result<Vec<Vec<f32>>> {
    let cache = cache.map(|p| p.with_extension("shadow.json"));
    if let Some(p) = cache.as_ref().filter(|p| p.exists()) {
        let v: Vec<Vec<f32>> = serde_json::from_slice(&std::fs::read(p)?)?;
        if v.len() == fixes.len() {
            return Ok(v);
        }
    }
    let (Some(first), Some(last)) = (fixes.first(), fixes.last()) else { return Ok(Vec::new()) };
    let mut out = vec![Vec::new(); fixes.len()];
    let mut i = 0;
    // the same decoder as the localisation: the fixes' times are frame times of it
    for (t, f) in decoder(video, fps, first.0 - 1.0 / fps, last.0 + 1.0)? {
        while i < fixes.len() && fixes[i].0 < t - 0.5 / fps {
            i += 1;
        }
        if i < fixes.len() && (fixes[i].0 - t).abs() <= 0.5 / fps {
            out[i] = s3::position::shadow::features(&f);
            i += 1;
        }
        if i >= fixes.len() {
            break;
        }
    }
    let missing = out.iter().filter(|v| v.is_empty()).count();
    if missing > 0 {
        eprintln!("shadow features: {missing} frames not found again");
        for v in out.iter_mut().filter(|v| v.is_empty()) {
            *v = vec![0.0; s3::position::shadow::COLS * s3::position::shadow::ROWS];
        }
    }
    if let Some(p) = &cache {
        std::fs::write(p, serde_json::to_string(&out)?)?;
    }
    Ok(out)
}

// ----------------------------------------------------------------------------------------- frames
#[derive(Args, Debug)]
struct FramesArgs {
    #[arg(long)]
    stage: String,
    /// 作業フォルダ (images/ と frames.json)
    #[arg(long)]
    work: PathBuf,
    #[arg(long, default_value_t = 3.0)]
    fps: f64,
    /// odd: 奇数番目の停止位置の前後 (静止中) をモデルに入れない (それらを試験用に残す)
    #[arg(long, default_value = "none")]
    test: String,
}

/// Screen parts that never show the stage (tools/stage3d/sfm.py MASK_BOXES).
const MASK_BOXES: [(usize, usize, usize, usize); 7] = [
    (215, 0, 965, 188),
    (1090, 0, 1270, 145),
    (20, 585, 115, 710),
    (1155, 655, 1280, 720),
    (455, 605, 825, 705),
    (520, 290, 790, 610),
    (1120, 580, 1280, 655),
];

/// Sharpness as sfm.py measures it: variance of the Laplacian of the half-size gray image outside the masks.
fn sharpness(f: &Frame) -> f64 {
    let h = f.resize(640, 360);
    let g = h.gray();
    let masked = |x: usize, y: usize| MASK_BOXES.iter().any(|&(x0, y0, x1, y1)| 2 * x >= x0 && 2 * x < x1 && 2 * y >= y0 && 2 * y < y1);
    let (mut s, mut s2, mut n) = (0f64, 0f64, 0f64);
    for y in 1..359 {
        for x in 1..639 {
            if masked(x, y) {
                continue;
            }
            let l = g[(y - 1) * 640 + x] as f64 + g[(y + 1) * 640 + x] as f64 + g[y * 640 + x - 1] as f64 + g[y * 640 + x + 1] as f64 - 4.0 * g[y * 640 + x] as f64;
            s += l;
            s2 += l * l;
            n += 1.0;
        }
    }
    s2 / n - (s / n).powi(2)
}

fn cmd_frames(a: FramesArgs) -> Result<()> {
    let img_dir = a.work.join("images");
    std::fs::create_dir_all(&img_dir)?;
    let fp = a.work.join("frames.json");
    let mut frames: Vec<serde_json::Value> = if fp.exists() { serde_json::from_slice(&std::fs::read(&fp)?)? } else { Vec::new() };
    let have: std::collections::HashSet<String> = frames.iter().filter_map(|f| f["name"].as_str().map(String::from)).collect();
    let ms = MapScreen::load()?;
    for s in load_surveys(&a.stage)? {
        let pts = &s.points;
        let (Some(first), Some(last)) = (pts.first(), pts.last()) else { continue };
        let maps: Vec<(f64, f64)> = pts.iter().map(|p| (p.t_open - 0.3, p.span[1] + 0.8)).collect();
        let test: Vec<(f64, f64)> = if a.test == "odd" {
            pts.iter().enumerate().filter(|(i, _)| i % 2 == 1).map(|(_, p)| (p.t_open - 2.5, p.span[1] + 2.6)).collect()
        } else {
            Vec::new()
        };
        let video = PathBuf::from(&s.video);
        let mut n = 0;
        for (t, f) in decoder(&video, a.fps, first.t_open - 10.0, last.span[1] + 5.0)? {
            if maps.iter().chain(&test).any(|&(x, y)| x <= t && t <= y) || ms.shown(&f) {
                continue;
            }
            let sh = sharpness(&f);
            if sh < 15.0 {
                continue;
            }
            let name = format!("{}_b01_{:08.1}.jpg", s.session, t);
            if have.contains(&name) {
                continue;
            }
            let mut rgb = Vec::with_capacity(f.data.len());
            for p in f.data.chunks_exact(3) {
                rgb.extend_from_slice(&[p[2], p[1], p[0]]);
            }
            let file = std::fs::File::create(img_dir.join(&name))?;
            image::codecs::jpeg::JpegEncoder::new_with_quality(std::io::BufWriter::new(file), 93).encode(&rgb, f.width as u32, f.height as u32, image::ExtendedColorType::Rgb8)?;
            frames.push(serde_json::json!({"name": name, "session": s.session, "battle": 1, "t": (t * 100.0).round() / 100.0,
                "rule": s.rule, "sharpness": (sh * 10.0).round() / 10.0, "survey": true}));
            n += 1;
        }
        eprintln!("{}: {n} survey frames", s.session);
    }
    frames.sort_by(|x, y| {
        let k = |v: &serde_json::Value| (v["session"].as_str().unwrap_or("").to_string(), v["battle"].as_u64().unwrap_or(0), (v["t"].as_f64().unwrap_or(0.0) * 1000.0) as i64);
        k(x).cmp(&k(y))
    });
    std::fs::write(&fp, serde_json::to_string(&frames)?)?;
    eprintln!("{} frames in {}", frames.len(), a.work.display());
    Ok(())
}

// ------------------------------------------------------------------------------------------ splat
#[derive(Args, Debug)]
struct SplatArgs {
    #[arg(long)]
    stage: String,
    /// モデルの作業フォルダ (colmap/sparse/0, images/, frames.json, survey_probes.json)
    #[arg(long)]
    work: PathBuf,
    /// 書き出し先
    #[arg(long)]
    out: PathBuf,
    /// 評価用の停止位置 1 つあたりのフレーム数 (地図を開く前と閉じた後から)
    #[arg(long, default_value_t = 2)]
    per_stop: usize,
}

/// A mask of the screen parts that never show the stage (white: used, black: ignored).
fn screen_mask() -> Frame {
    let mut m = Frame::zeros(1280, 720);
    for p in m.data.iter_mut() {
        *p = 255;
    }
    for &(x0, y0, x1, y1) in &MASK_BOXES {
        for y in y0..y1.min(720) {
            for x in x0..x1.min(1280) {
                m.set_px(x, y, [0, 0, 0]);
            }
        }
    }
    m
}

#[derive(Serialize, Deserialize, Clone)]
struct EvalView {
    /// file stem in the dataset
    name: String,
    stop: String,
    t: f64,
    /// seconds from the map view (negative: before it opened)
    dt: f64,
    /// the stop on the drawing (own spawn = spawn 0), and along the spawn-to-spawn axis in lines from
    /// the centre (the own half negative)
    drawing: [f64; 2],
    axis_lines: f64,
}

fn cmd_splat(a: SplatArgs) -> Result<()> {
    use s3::position::colmap;
    let sp = a.work.join("colmap").join("sparse").join("0");
    let cams = colmap::read_cameras(&sp.join("cameras.bin"))?;
    let imgs = colmap::read_images(&sp.join("images.bin"))?;
    let pts = colmap::read_points(&sp.join("points3D.bin"))?;
    let frames: Vec<serde_json::Value> = serde_json::from_slice(&std::fs::read(a.work.join("frames.json"))?)?;
    let survey: std::collections::HashSet<String> =
        frames.iter().filter(|f| f["survey"].as_bool() == Some(true)).filter_map(|f| f["name"].as_str().map(String::from)).collect();
    let mut train: Vec<&colmap::Image> = imgs.iter().filter(|i| survey.contains(&i.name)).collect();
    train.sort_by(|x, y| x.name.cmp(&y.name));
    eprintln!("{} of {} model images are survey frames", train.len(), imgs.len());
    // eval views: frames of the odd stops (never model images), posed by `s3 survey probe`
    let probes: serde_json::Value = serde_json::from_slice(&std::fs::read(a.work.join("survey_probes.json"))?)?;
    let surveys = load_surveys(&a.stage)?;
    let s = surveys.first().context("no survey")?;
    let index: std::collections::HashMap<&str, usize> = s.points.iter().enumerate().map(|(i, p)| (p.name.as_str(), i)).collect();
    let rule = Some(s.rule.as_str());
    let to_drawing = sv::screen_to_drawing(&a.stage, rule, 0)?;
    let maps = s3::stagemap::StageMaps::load();
    let spawns = maps.get(&a.stage).context("stage")?.spawns_for(rule).to_vec();
    let mid = [(spawns[0][0] + spawns[1][0]) / 2.0, (spawns[0][1] + spawns[1][1]) / 2.0];
    let ax = {
        let d = [spawns[1][0] - spawns[0][0], spawns[1][1] - spawns[0][1]];
        let n = (d[0] * d[0] + d[1] * d[1]).sqrt();
        [d[0] / n, d[1] / n]
    };
    let mut evals: Vec<(EvalView, colmap::Image)> = Vec::new();
    for p in probes["points"].as_array().context("probes")? {
        let name = p["name"].as_str().unwrap_or("");
        let Some(&i) = index.get(name) else { continue };
        let st = &s.points[i];
        let Some(c) = st.centre else { continue };
        if i % 2 == 0 {
            continue;
        }
        let d = to_drawing(c);
        let axis = ((d[0] - mid[0]) * ax[0] + (d[1] - mid[1]) * ax[1]) / s3::position::PX_PER_LINE;
        let fr: Vec<&serde_json::Value> = p["frames"].as_array().map(|v| v.iter().collect()).unwrap_or_default();
        // the frame nearest the map view before it opened, and after it closed
        let nearest = |before: bool| {
            fr.iter()
                .filter(|f| (f["dt"].as_f64().unwrap_or(0.0) < 0.0) == before)
                .min_by(|x, y| x["dt"].as_f64().unwrap_or(9.0).abs().partial_cmp(&y["dt"].as_f64().unwrap_or(9.0).abs()).unwrap())
                .copied()
        };
        for f in [nearest(true), nearest(false)].into_iter().flatten().take(a.per_stop) {
            // the map fades in and out over a few frames: those are no view of the stage
            if f["dt"].as_f64().map_or(true, |d| d > -0.3 && d < 0.3) {
                continue;
            }
            let t = f["t"].as_f64().unwrap_or(0.0);
            let c3: [f64; 3] = serde_json::from_value(f["center"].clone())?;
            let r: [[f64; 3]; 3] = serde_json::from_value(f["R"].clone())?;
            // world -> camera translation: t = -R c
            let tv = [0, 1, 2].map(|k| -(r[k][0] * c3[0] + r[k][1] * c3[1] + r[k][2] * c3[2]));
            let stem = format!("eval_{}_{:08.2}", st.name, t);
            evals.push((
                EvalView { name: stem.clone(), stop: st.name.clone(), t, dt: f["dt"].as_f64().unwrap_or(0.0), drawing: d, axis_lines: axis },
                colmap::Image { id: 0, q: colmap::quat_of(&r), t: tv, camera: cams[0].id, name: stem },
            ));
        }
    }
    eprintln!("{} eval views from the odd stops", evals.len());
    // interleave: Brush sorts the images by name and makes every n-th one an eval view
    // (--eval-split-every n), so the eval views get the names at multiples of n
    let total = train.len() + evals.len();
    let n = (total / evals.len().max(1)).max(2);
    let img_dir = a.out.join("images");
    let mask_dir = a.out.join("masks");
    let sp_out = a.out.join("sparse").join("0");
    for d in [&img_dir, &mask_dir, &sp_out] {
        std::fs::create_dir_all(d)?;
    }
    let mask = screen_mask();
    let ms = MapScreen::load()?;
    let video = PathBuf::from(&s.video);
    let mut out_imgs = Vec::new();
    let mut out_evals = Vec::new();
    let mut ti = 0usize;
    let mut evals = std::collections::VecDeque::from(evals);
    let mut next_id = imgs.iter().map(|i| i.id).max().unwrap_or(0) + 1;
    for k in 0..total {
        if (k % n == 0 && !evals.is_empty()) || ti >= train.len() {
            let (mut ev, mut im) = evals.pop_front().unwrap();
            ev.name = format!("{k:05}_{}", ev.name);
            im.name = format!("{}.png", ev.name);
            im.id = next_id;
            next_id += 1;
            let f = ffmpeg::frame_at(&video, ev.t)?;
            let f = if f.width != 1280 { f.resize(1280, 720) } else { f };
            let (c, st) = ms.scores(&f);
            if c >= 0.5 || st >= 0.5 {
                eprintln!("note: eval view {} shows the map (left out when scored)", ev.name);
            }
            s3::frame::save_png(&f, &img_dir.join(&im.name))?;
            s3::frame::save_png(&mask, &mask_dir.join(format!("{}.png", ev.name)))?;
            if k % n != 0 {
                eprintln!("warning: eval view {} is not on an eval slot (Brush trains on it)", ev.name);
            }
            out_imgs.push(im);
            out_evals.push(ev);
        } else {
            let src = train[ti];
            ti += 1;
            let stem = Path::new(&src.name).file_stem().unwrap().to_string_lossy().to_string();
            let name = format!("{k:05}_{stem}.jpg");
            let dst = img_dir.join(&name);
            if !dst.exists() && std::fs::hard_link(a.work.join("images").join(&src.name), &dst).is_err() {
                std::fs::copy(a.work.join("images").join(&src.name), &dst)?;
            }
            s3::frame::save_png(&mask, &mask_dir.join(format!("{k:05}_{stem}.png")))?;
            let mut im = src.clone();
            im.name = name;
            out_imgs.push(im);
        }
    }
    colmap::write_cameras(&sp_out.join("cameras.bin"), &cams)?;
    colmap::write_images(&sp_out.join("images.bin"), &out_imgs)?;
    colmap::write_points(&sp_out.join("points3D.bin"), &pts)?;
    std::fs::write(a.out.join("eval_views.json"), serde_json::to_string_pretty(&out_evals)?)?;
    println!("{} images ({} eval), {} points -> {}", out_imgs.len(), out_evals.len(), pts.len(), a.out.display());
    println!("train with: brush_app.exe {} --eval-split-every {n} --eval-save-to-disk", a.out.display());
    Ok(())
}

#[derive(Args, Debug)]
struct SplatEvalArgs {
    /// `splat` の書き出し先
    #[arg(long)]
    dataset: PathBuf,
    /// Brush が保存した評価画像のフォルダ (eval_<iter>)
    #[arg(long)]
    renders: PathBuf,
}

/// Rows above this (1280x720) show mostly the distant scenery.
const BACKGROUND_ROWS: usize = 250;

/// PSNR (dB) of two frames over the mask's white pixels.
fn masked_psnr(a: &Frame, b: &Frame, mask: &Frame) -> f64 {
    let (mut se, mut n) = (0f64, 0f64);
    for i in 0..a.width * a.height {
        if mask.data[3 * i] < 128 {
            continue;
        }
        for c in 0..3 {
            let d = a.data[3 * i + c] as f64 - b.data[3 * i + c] as f64;
            se += d * d;
        }
        n += 3.0;
    }
    10.0 * (255.0f64 * 255.0 / (se / n).max(1e-9)).log10()
}

fn cmd_splat_eval(a: SplatEvalArgs) -> Result<()> {
    let views: Vec<EvalView> = serde_json::from_slice(&std::fs::read(a.dataset.join("eval_views.json"))?)?;
    let mask = screen_mask();
    // the distant scenery (top of the view, above the HUD band's bottom) is where the two halves differ
    let mut top = mask.clone();
    for y in BACKGROUND_ROWS..720 {
        for x in 0..1280 {
            top.set_px(x, y, [0, 0, 0]);
        }
    }
    let ms = MapScreen::load()?;
    let mut rows: Vec<(EvalView, f64, f64)> = Vec::new();
    let mut skipped = 0;
    for v in &views {
        let rp = a.renders.join(format!("{}.png", v.name));
        if !rp.exists() {
            continue;
        }
        let (r, _) = s3::frame::load_image(&rp)?;
        let (g, _) = s3::frame::load_image(&a.dataset.join("images").join(format!("{}.png", v.name)))?;
        // a real frame taken while the map faded in or out is no view of the stage
        let (c, st) = ms.scores(&g);
        if c >= 0.5 || st >= 0.5 {
            skipped += 1;
            continue;
        }
        let r = if r.width != g.width { r.resize(g.width, g.height) } else { r };
        rows.push((v.clone(), masked_psnr(&r, &g, &mask), masked_psnr(&r, &g, &top)));
    }
    if skipped > 0 {
        println!("{skipped} eval views left out: the real frame shows the map");
    }
    // model images that fell on an eval slot: held out too, but posed by the reconstruction itself (a
    // localised pose is a little off; the difference is what the pose costs)
    let listed: std::collections::HashSet<&str> = views.iter().map(|v| v.name.as_str()).collect();
    let mut posed = Vec::new();
    for e in std::fs::read_dir(&a.renders)? {
        let p = e?.path();
        let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let gt = a.dataset.join("images").join(format!("{stem}.jpg"));
        if listed.contains(stem.as_str()) || !gt.exists() {
            continue;
        }
        let (r, _) = s3::frame::load_image(&p)?;
        let (g, _) = s3::frame::load_image(&gt)?;
        let r = if r.width != g.width { r.resize(g.width, g.height) } else { r };
        posed.push(masked_psnr(&r, &g, &mask));
    }
    if !posed.is_empty() {
        println!("model images on eval slots (reconstruction poses): {} views, PSNR median {:.2} dB", posed.len(), pct(&posed, 50.0));
    }
    let show = |label: &str, sel: Vec<&(EvalView, f64, f64)>| {
        if !sel.is_empty() {
            let all: Vec<f64> = sel.iter().map(|r| r.1).collect();
            let bg: Vec<f64> = sel.iter().map(|r| r.2).collect();
            println!("{label}: {} views, PSNR median {:.2} dB (10th pct {:.2}); distant scenery {:.2} dB", sel.len(), pct(&all, 50.0), pct(&all, 10.0), pct(&bg, 50.0));
        }
    };
    show("all", rows.iter().collect());
    show("own half", rows.iter().filter(|r| r.0.axis_lines < 0.0).collect());
    show("far half", rows.iter().filter(|r| r.0.axis_lines >= 0.0).collect());
    show("far half, over 8 lines past the centre", rows.iter().filter(|r| r.0.axis_lines > 8.0).collect());
    let mut by: Vec<(EvalView, f64)> = rows.iter().map(|r| (r.0.clone(), r.1)).collect();
    by.sort_by(|x, y| x.1.partial_cmp(&y.1).unwrap());
    println!("worst: {}", by.iter().take(6).map(|r| format!("{} ({:.1} dB, {:+.1} lines)", r.0.name, r.1, r.0.axis_lines)).collect::<Vec<_>>().join(", "));
    Ok(())
}

#[derive(Args, Debug)]
struct SplatRenderArgs {
    /// `splat` の書き出し先 (sparse/0 と images/)
    #[arg(long)]
    dataset: PathBuf,
    #[arg(long)]
    ply: PathBuf,
    /// 画像の名前 (images/ のファイル名)
    #[arg(long)]
    image: String,
    /// 書き出す PNG (左: 実際の画像、右: 描画)
    #[arg(long)]
    out: PathBuf,
}

fn cmd_splat_render(a: SplatRenderArgs) -> Result<()> {
    use s3::position::colmap;
    let sp = a.dataset.join("sparse").join("0");
    let cams = colmap::read_cameras(&sp.join("cameras.bin"))?;
    let imgs = colmap::read_images(&sp.join("images.bin"))?;
    let im = imgs.iter().find(|i| i.name == a.image).context("no such image")?;
    let c = &cams[0];
    let cam = s3::position::pnp::Camera { f: c.params[0], cx: c.params[1], cy: c.params[2] };
    let [w, x, y, z] = im.q;
    let r = [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - w * z), 2.0 * (x * z + w * y)],
        [2.0 * (x * y + w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - w * x)],
        [2.0 * (x * z - w * y), 2.0 * (y * z + w * x), 1.0 - 2.0 * (x * x + y * y)],
    ];
    let t0 = std::time::Instant::now();
    let splats = s3::position::splat::Splats::load_ply(&a.ply)?;
    eprintln!("{} splats loaded in {:.1}s", splats.len(), t0.elapsed().as_secs_f64());
    let t1 = std::time::Instant::now();
    let rd = splats.render(&cam, c.width as usize, c.height as usize, &r, &im.t);
    eprintln!("rendered in {:.0} ms", t1.elapsed().as_secs_f64() * 1000.0);
    let t2 = std::time::Instant::now();
    let _ = splats.render(&cam, c.width as usize, c.height as usize, &r, &im.t);
    eprintln!("rendered again in {:.0} ms", t2.elapsed().as_secs_f64() * 1000.0);
    let (real, _) = s3::frame::load_image(&a.dataset.join("images").join(&a.image))?;
    let mut out = Frame::zeros(real.width * 2, real.height);
    for yy in 0..real.height {
        for xx in 0..real.width {
            out.set_px(xx, yy, real.px(xx, yy));
            out.set_px(real.width + xx, yy, rd.frame.px(xx, yy));
        }
    }
    s3::frame::save_png(&out, &a.out)?;
    let mask = screen_mask();
    println!("PSNR against the real image (masked): {:.2} dB", masked_psnr(&rd.frame, &real, &mask));
    Ok(())
}

#[derive(Args, Debug)]
struct WarpArgs {
    /// tools/stage3d/calibrate.py --survey --survey-test odd --dump の出力
    #[arg(long)]
    dump: PathBuf,
    /// 補正を書き出す JSON
    #[arg(long)]
    out: Option<PathBuf>,
    /// 補正をこのモデルの model.json に書き込む (dump と同じ較正で書き出したモデルのみ)
    #[arg(long)]
    model_dir: Option<PathBuf>,
    /// 対戦中にマップを開いた場面も補正の学習に使う
    #[arg(long)]
    with_battles: bool,
    /// 外れ値の重みを下げ始める誤差 (ライン)
    #[arg(long, default_value_t = 1.5)]
    huber_lines: f64,
}

#[derive(Deserialize)]
struct WarpDump {
    centre: [f64; 2],
    scale: f64,
    angle: f64,
    views: Vec<WarpView>,
}

#[derive(Deserialize, Clone)]
struct WarpView {
    name: String,
    #[serde(default)]
    survey: bool,
    #[serde(default)]
    fit: bool,
    gt: [f64; 2],
    pred: [f64; 2],
    #[serde(default)]
    pred_fit: Option<[f64; 2]>,
    /// battle views: the camera heading on the drawing
    #[serde(default)]
    heading_deg: Option<f64>,
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn med_p90(v: &[f64]) -> (f64, f64) {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if s.is_empty() {
        return (f64::NAN, f64::NAN);
    }
    let q = |p: f64| {
        let x = p * (s.len() - 1) as f64;
        let (i, f) = (x.floor() as usize, x - x.floor());
        s[i] + (s[(i + 1).min(s.len() - 1)] - s[i]) * f
    };
    (q(0.5), q(0.9))
}

/// A local correction of the model -> drawing mapping: fitted on the even survey stops (and, with
/// --with-battles, the battle map views), scored on the odd stops and on the battle views (10-fold).
fn cmd_warp(a: WarpArgs) -> Result<()> {
    use s3::position::types::PX_PER_LINE as L;
    use s3::position::warp::Warp;
    let d: WarpDump = serde_json::from_str(&std::fs::read_to_string(&a.dump).with_context(|| a.dump.display().to_string())?)?;
    let c = d.centre;
    let mirror = |p: [f64; 2]| [2.0 * c[0] - p[0], 2.0 * c[1] - p[1]];
    // a stop's target on the side its prediction is on: on a point-symmetric stage the model can put
    // the far half onto the near one, and which half the player is on is decided apart (side.rs)
    let near_side = |pred: [f64; 2], gt: [f64; 2]| if dist(pred, gt) <= dist(pred, mirror(gt)) { gt } else { mirror(gt) };
    let fit_stops: Vec<&WarpView> = d.views.iter().filter(|v| v.survey && v.fit).collect();
    let test_stops: Vec<&WarpView> = d.views.iter().filter(|v| v.survey && !v.fit).collect();
    let battles: Vec<&WarpView> = d.views.iter().filter(|v| !v.survey && v.pred_fit.is_some()).collect();
    println!("{} fitted stops, {} test stops, {} battle views", fit_stops.len(), test_stops.len(), battles.len());
    if fit_stops.is_empty() {
        bail!("no fitted survey stops in the dump (calibrate.py --survey --survey-test odd)");
    }
    let train = |skip_battle: &dyn Fn(usize) -> bool| {
        let mut p = Vec::new();
        let mut g = Vec::new();
        for v in &fit_stops {
            p.push(v.pred);
            g.push(near_side(v.pred, v.gt));
        }
        if a.with_battles {
            for (i, v) in battles.iter().enumerate() {
                if !skip_battle(i) {
                    p.push(v.pred_fit.unwrap());
                    g.push(v.gt);
                }
            }
        }
        (p, g)
    };
    // kernel length and smoothness by leave-one-out over the training points
    let (p, g) = train(&|_| false);
    let cap = 3.0 * L;
    let score = |e: &[f64]| e.iter().map(|x| x.min(cap).powi(2)).sum::<f64>() / e.len() as f64;
    let base: Vec<f64> = p.iter().zip(&g).map(|(a, b)| dist(*a, *b)).collect();
    println!("training points without correction: median {:.2} lines, score {:.3}", med_p90(&base).0 / L, score(&base) / (L * L));
    let mut best = (f64::INFINITY, 0.0, 0.0);
    for &l in &[1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 11.0, 16.0] {
        let mut row = format!("  l {l:>3.1} lines:");
        for &nz in &[0.03, 0.1, 0.3, 1.0, 3.0] {
            let Some(e) = Warp::loo_errors(&p, &g, l * L, nz) else { continue };
            let s = score(&e);
            row += &format!("  {nz}: {:.2}/{:.3}", med_p90(&e).0 / L, s / (L * L));
            if s < best.0 {
                best = (s, l, nz);
            }
        }
        println!("{row}");
    }
    let (_, l, nz) = best;
    println!("chosen: length {l} lines, noise {nz} (leave-one-out median / score)");
    let fit = |p: &[[f64; 2]], g: &[[f64; 2]]| Warp::fit(p, g, l * L, nz, a.huber_lines * L).context("correction fit failed");
    let w = fit(&p, &g)?;

    // the odd stops: never fitted
    let (mut b_dir, mut b_side, mut a_dir, mut a_side) = (vec![], vec![], vec![], vec![]);
    let (mut flips_b, mut flips_a) = (0, 0);
    for v in &test_stops {
        let q = w.apply(v.pred);
        b_dir.push(dist(v.pred, v.gt) / L);
        a_dir.push(dist(q, v.gt) / L);
        b_side.push(dist(v.pred, v.gt).min(dist(v.pred, mirror(v.gt))) / L);
        a_side.push(dist(q, v.gt).min(dist(q, mirror(v.gt))) / L);
        flips_b += (dist(v.pred, mirror(v.gt)) < dist(v.pred, v.gt)) as usize;
        flips_a += (dist(q, mirror(v.gt)) < dist(q, v.gt)) as usize;
    }
    let f = |v: &[f64]| {
        let (m, p) = med_p90(v);
        format!("{m:.2} / {p:.2}")
    };
    println!("test stops (n={}), median / p90 lines:", test_stops.len());
    println!("  right side picked: {} -> {}", f(&b_side), f(&a_side));
    println!("  as predicted:      {} -> {}  (on the mirror side: {flips_b} -> {flips_a})", f(&b_dir), f(&a_dir));
    let mut worse: Vec<(&str, f64, f64)> = test_stops.iter().zip(b_side.iter().zip(&a_side)).map(|(v, (b, a))| (v.name.as_str(), *b, *a)).collect();
    worse.sort_by(|x, y| (y.2 - y.1).partial_cmp(&(x.2 - x.1)).unwrap());
    println!("  most worsened: {}", worse.iter().take(4).map(|r| format!("{} {:.2}->{:.2}", r.0, r.1, r.2)).collect::<Vec<_>>().join(", "));
    println!("  improved {} of {}", a_side.iter().zip(&b_side).filter(|(a, b)| a < b).count(), a_side.len());

    // battle views: each corrected by a field fitted without its fold (and applied to the prediction of
    // the calibration fitted without it)
    if !battles.is_empty() {
        let (mut bb, mut ab) = (vec![], vec![]);
        // the error across the camera heading: the player walks on between the localised frame and
        // the map opening (along the heading), so only the across part measures the model
        let (mut bx, mut ax) = (vec![], vec![]);
        let across = |p: [f64; 2], v: &WarpView| {
            let h = v.heading_deg?.to_radians();
            let (dx, dy) = (v.gt[0] - p[0], v.gt[1] - p[1]);
            Some((-dx * h.sin() + dy * h.cos()).abs() / L)
        };
        for k in 0..10 {
            let (p, g) = train(&|i| i % 10 == k);
            let wk = fit(&p, &g)?;
            for (i, v) in battles.iter().enumerate() {
                if i % 10 == k {
                    let q = wk.apply(v.pred);
                    bb.push(dist(v.pred, v.gt) / L);
                    ab.push(dist(q, v.gt) / L);
                    if let (Some(b), Some(a)) = (across(v.pred, v), across(q, v)) {
                        bx.push(b);
                        ax.push(a);
                    }
                }
            }
        }
        println!("battle map views (n={}, held out): {} -> {}", battles.len(), f(&bb), f(&ab));
        if !bx.is_empty() {
            println!("  across the camera heading (n={}): {} -> {}", bx.len(), f(&bx), f(&ax));
        }
    }
    // battle views against the survey-only field: a constant offset there is a bias of the battle
    // ground truth (which badge pixel is the position), not of the model
    if !battles.is_empty() {
        let fs: Vec<[f64; 2]> = fit_stops.iter().map(|v| v.pred).collect();
        let gs: Vec<[f64; 2]> = fit_stops.iter().map(|v| near_side(v.pred, v.gt)).collect();
        let ws = fit(&fs, &gs)?;
        let r: Vec<[f64; 2]> = battles.iter().map(|v| {
            let q = ws.apply(v.pred);
            [v.gt[0] - q[0], v.gt[1] - q[1]]
        }).collect();
        let mut rx: Vec<f64> = r.iter().map(|v| v[0]).collect();
        let mut ry: Vec<f64> = r.iter().map(|v| v[1]).collect();
        let (mx, my) = (med_p90(&rx).0, med_p90(&ry).0);
        rx.iter_mut().for_each(|x| *x -= mx);
        ry.iter_mut().for_each(|y| *y -= my);
        let spread: Vec<f64> = rx.iter().zip(&ry).map(|(x, y)| (x * x + y * y).sqrt() / L).collect();
        let near = battles.iter().filter(|v| fs.iter().any(|p| dist(*p, v.pred) < 3.0 * L)).count();
        println!("battle views after the survey-only correction: median offset ({:+.1}, {:+.1}) px = {:.2} lines, spread about it {}; {near} of {} within 3 lines of a fitted stop",
            mx, my, (mx * mx + my * my).sqrt() / L, f(&spread), battles.len());
        let shifted: Vec<f64> = battles.iter().map(|v| {
            let q = ws.apply(v.pred);
            dist([q[0] + mx, q[1] + my], v.gt) / L
        }).collect();
        println!("  with that offset taken out (in-sample): {}", f(&shifted));
    }
    if let Some(out) = &a.out {
        std::fs::write(out, serde_json::to_string(&w)?)?;
        println!("wrote {}", out.display());
    }
    if let Some(dir) = &a.model_dir {
        // the correction is in drawing pixels after the similarity it was fitted with: the model has to
        // carry that similarity (calibrate.py's fit written and exported, not a dry run)
        let path = dir.join("model.json");
        let mut m: s3::position::model::ModelMeta = serde_json::from_str(&std::fs::read_to_string(&path).with_context(|| path.display().to_string())?)?;
        let [s, _] = m.to_drawing;
        let (scale, angle) = ((s[0] * s[0] + s[1] * s[1]).sqrt(), s[1].atan2(s[0]).to_degrees());
        if (scale / d.scale - 1.0).abs() > 1e-3 || (angle - d.angle).abs() > 0.05 {
            bail!("{}: scale {scale:.2} px/unit, angle {angle:.2} deg; the dump was fitted with {:.2}, {:.2}: export the model from that calibration first", path.display(), d.scale, d.angle);
        }
        m.warp = Some(w);
        std::fs::write(&path, serde_json::to_string_pretty(&m)?)?;
        println!("wrote the correction into {}", path.display());
    }
    Ok(())
}
