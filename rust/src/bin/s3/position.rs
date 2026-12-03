//! Stage positions: `positions` (add them to analysis files) and `position` (check a stretch).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use clap::Args;

use s3::battle::{Battle, BattleFile};
use s3::ffmpeg::{self, DecodeOptions, VideoSource};

use crate::common::*;

#[derive(Args, Debug)]
pub(crate) struct PositionsArgs {
    /// 試合 JSON (analyze / live の出力)
    #[arg(required = true)]
    files: Vec<PathBuf>,
    /// 書き出し先のディレクトリ (同じファイル名で保存)
    #[arg(long)]
    out_dir: Option<PathBuf>,
    /// 元のファイルを書き換える
    #[arg(long)]
    in_place: bool,
    /// 位置を求めるfps (やられる直前の 4 秒は 4fps)
    #[arg(long, default_value_t = 1.0)]
    fps: f64,
    /// 並列ワーカー数 (0 = 2)
    #[arg(short, long, default_value_t = 0)]
    jobs: usize,
    /// 実行デバイス: auto|cpu|cuda
    #[arg(long, default_value = "auto")]
    device: String,
    /// 進行ログを出さない
    #[arg(short, long)]
    quiet: bool,
}

/// Positions and death places of saved battles computed again with the stage models in use, e.g.
/// after the models were rebuilt (a full analysis of a long recording takes far longer).
pub(crate) fn cmd_positions(a: PositionsArgs) -> Result<()> {
    if !s3::position::ENABLED {
        bail!(s3::position::DISABLED);
    }
    if a.out_dir.is_none() && !a.in_place {
        bail!("--out-dir か --in-place を指定してください");
    }
    for f in &a.files {
        let t0 = Instant::now();
        let mut file = BattleFile::load(f).with_context(|| format!("loading {}", f.display()))?;
        // battles grouped by their recording (paths relative to the project folder as analyze wrote them)
        let mut by_src: std::collections::BTreeMap<String, Vec<usize>> = std::collections::BTreeMap::new();
        for (i, b) in file.battles.iter().enumerate() {
            let src = if b.source.is_empty() { file.source.clone() } else { b.source.clone() };
            by_src.entry(src).or_default().push(i);
        }
        for (src, idx) in by_src {
            let mut video = PathBuf::from(&src);
            if !video.exists() {
                video = s3::config::project_root().join(&src);
            }
            if !video.exists() {
                bail!("{}: recording not found: {src}", f.display());
            }
            let mut sub: Vec<Battle> = idx.iter().map(|&i| file.battles[i].clone()).collect();
            for b in sub.iter_mut() {
                b.positions.clear();
            }
            s3::position_pass::annotate(&video, &mut sub, a.fps, &a.device, a.quiet, a.jobs)?;
            for (mut b, &i) in sub.into_iter().zip(idx.iter()) {
                s3::deaths::attach_positions(&mut b);
                file.battles[i] = b;
            }
        }
        let out = match &a.out_dir {
            Some(d) => d.join(f.file_name().context("file name")?),
            None => f.clone(),
        };
        // readings stay in the file when it has them
        file.save(&out, true)?;
        let with_pos = file.battles.iter().filter(|b| !b.positions.is_empty()).count();
        let deaths: usize = file.battles.iter().map(|b| b.deaths.len()).sum();
        let placed: usize = file.battles.iter().map(|b| b.deaths.iter().filter(|d| d.x.is_some()).count()).sum();
        eprintln!(
            "{}: positions in {with_pos}/{} battles, death places {placed}/{deaths} ({:.0}s) -> {}",
            f.display(),
            file.battles.len(),
            t0.elapsed().as_secs_f64(),
            out.display()
        );
    }
    Ok(())
}

#[derive(Args, Debug)]
pub(crate) struct PositionArgs {
    video: PathBuf,
    /// ステージ (stat.ink のキー、data/position/models/<stage>)
    #[arg(long)]
    stage: String,
    #[arg(long, default_value_t = 0.0)]
    start: f64,
    #[arg(long)]
    end: Option<f64>,
    #[arg(long, default_value_t = 1.0)]
    fps: f64,
    /// 結果を JSON で保存
    #[arg(long)]
    out: Option<PathBuf>,
    #[command(flatten)]
    pipe: PipelineOpts,
}

pub(crate) fn cmd_position(a: PositionArgs) -> Result<()> {
    use s3::position::{localizer::Localizer, model::StageModel};
    if !s3::position::ENABLED {
        bail!(s3::position::DISABLED);
    }
    let model = StageModel::load(&a.stage)?;
    eprintln!("model {}: {} points, {} images", a.stage, model.meta.n_points, model.meta.n_frames);
    let (ext, lg) = s3::position::load_networks(&a.pipe.device)?;
    eprintln!("networks on {:?}", ext.device);
    let mut loc = Localizer::new(model, Arc::new(lg));
    let info = ffmpeg::probe(&a.video)?;
    let end = a.end.unwrap_or(info.duration);
    let dec = DecodeOptions { fps: a.fps, start: a.start, end: Some(end), width: Some(1280), ..Default::default() };
    let src = VideoSource::open_with(&a.video, &dec)?;
    let mut rows = Vec::new();
    let (mut ok, mut n) = (0usize, 0usize);
    let t0 = Instant::now();
    for (t, frame) in src {
        n += 1;
        let ts = Instant::now();
        let feats = ext.extract(&frame)?;
        let t_feat = ts.elapsed().as_secs_f64();
        let fix = loc.localize(&feats)?;
        let t_all = ts.elapsed().as_secs_f64();
        match &fix {
            Some(f) => {
                ok += 1;
                println!("{t:8.1}  x {:7.1}  y {:7.1}  heading {:6.1}  inliers {:4}/{:4}  ({:.0}+{:.0} ms)", f.x, f.y, f.heading, f.inliers, f.matches, t_feat * 1000.0, (t_all - t_feat) * 1000.0);
            }
            None => println!("{t:8.1}  -  ({} keypoints)", feats.len()),
        }
        rows.push(serde_json::json!({"t": t, "fix": fix}));
    }
    eprintln!("localised {ok}/{n} frames in {:.1}s", t0.elapsed().as_secs_f64());
    if let Some(out) = a.out {
        std::fs::write(&out, serde_json::to_string_pretty(&rows)?)?;
    }
    Ok(())
}
