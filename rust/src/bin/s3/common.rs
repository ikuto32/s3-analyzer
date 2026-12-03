//! What several commands share: the reading options and small helpers.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use clap::Args;

use s3::battle::{Battle, BattleFile};
use s3::config::data_dir;
use s3::ocr::{self, Device};

#[derive(Args, Debug, Clone)]
pub(crate) struct PipelineOpts {
    /// 動画0秒の実時刻 'YYYY-MM-DD HH:MM:SS' (録画に時計オーバーレイが無い場合)
    #[arg(long, value_name = "DATETIME")]
    pub(crate) video_start: Option<String>,
    /// 画面右下の時計オーバーレイを読まない
    #[arg(long)]
    pub(crate) no_clock: bool,
    /// HUDの時系列サンプルもJSONに保存
    #[arg(long)]
    pub(crate) readings: bool,
    /// OCR 実行デバイス: auto|cpu|dml|cuda (auto = CUDAが使えればCUDA)
    #[arg(long, default_value = "auto")]
    pub(crate) device: String,
    /// OCR 認識モデル PP-OCRv6_rec_small.onnx のパス (既定: S3_OCR_MODEL, data/models/, 実行ファイル横)
    #[arg(long)]
    pub(crate) model: Option<PathBuf>,
    /// OCR セッションのスレッド数 (0 = 自動)
    #[arg(long, default_value_t = 0)]
    pub(crate) ocr_threads: usize,
}

pub(crate) fn parse_clock(s: Option<&str>) -> Result<Option<f64>> {
    let Some(s) = s else { return Ok(None) };
    let s = s.trim().replace('/', "-").replace('T', " ");
    let naive = chrono::NaiveDateTime::parse_from_str(&s, "%Y-%m-%d %H:%M:%S")
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(&s, "%Y-%m-%d %H:%M"))
        .with_context(|| format!("cannot parse --video-start {s:?} (YYYY-MM-DD HH:MM:SS)"))?;
    let local = naive.and_local_timezone(chrono::Local).single().ok_or_else(|| anyhow!("ambiguous local time {s}"))?;
    Ok(Some(local.timestamp() as f64))
}

pub(crate) fn model_path(p: &PipelineOpts) -> Result<PathBuf> {
    if let Some(m) = &p.model {
        if !m.exists() {
            bail!("OCR model not found: {}", m.display());
        }
        return Ok(m.clone());
    }
    ocr::default_model_path().ok_or_else(|| anyhow!("OCR model PP-OCRv6_rec_small.onnx not found: pass --model, set S3_OCR_MODEL, or put it in data/models/"))
}

pub(crate) fn load_battles(paths: &[PathBuf]) -> Result<Vec<Battle>> {
    let mut out = Vec::new();
    for p in paths {
        let f = BattleFile::load(p).with_context(|| format!("loading {}", p.display()))?;
        let src = f.source.clone();
        for mut b in f.battles {
            if b.source.is_empty() {
                b.source = src.clone();
            }
            out.push(b);
        }
    }
    Ok(out)
}

pub(crate) fn default_out(video: &Path) -> PathBuf {
    let stem = video.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "video".into());
    data_dir().join("battles").join(format!("{stem}.json"))
}

pub(crate) fn ocr_threads(p: &PipelineOpts, device: Device, jobs: usize) -> usize {
    if p.ocr_threads > 0 {
        return p.ocr_threads;
    }
    match device {
        Device::Cpu => (num_cpus::get() / jobs.max(1)).clamp(1, 4),
        _ => 1,
    }
}
