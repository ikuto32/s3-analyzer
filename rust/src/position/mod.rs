//! Camera-based stage position: the player's position on the stage drawing from the gameplay view,
//! by localising each frame against a per-stage 3D model built from recordings (tools/stage3d).
pub mod bounds;
#[cfg(not(target_arch = "wasm32"))]
pub mod colmap;
pub mod feat;
#[cfg(not(target_arch = "wasm32"))]
pub mod features;
pub mod locate;
#[cfg(not(target_arch = "wasm32"))]
pub mod localizer;
pub mod mapscreen;
#[cfg(not(target_arch = "wasm32"))]
pub mod matcher;
pub mod model;
pub mod pnp;
pub mod shadow;
pub mod side;
#[cfg(not(target_arch = "wasm32"))]
pub mod service;
#[cfg(not(target_arch = "wasm32"))]
pub mod splat;
#[cfg(not(target_arch = "wasm32"))]
pub mod refine;
#[cfg(not(target_arch = "wasm32"))]
pub mod survey;
pub mod types;
pub mod warp;

pub use types::{Fix, PosSample, PositionSource, PX_PER_LINE};

/// The stage map and the position estimate are switched off (2026-11-16: the pages no longer show
/// the map, and the browser version, which is the main one, ships neither the stage drawings nor
/// the networks and stage models). Everything of them is still in the source. With `true` and a
/// rebuild:
/// - `s3 site build` puts the stage drawings, the stage models and the networks into a site again
///   (unless `--without` or `--public` leaves them out), and `s3 app` / `s3 live --http` offer them;
///   the pages follow what their site or host says it has (`features.js`), so the map panel and the
///   position work are back by themselves;
/// - `s3 analyze` estimates positions again (`--position-fps`, 1 by default then), and so do `s3
///   live`, the review reading of `s3 app`, `s3 positions` and `s3 position`.
/// The models stay where they were (`data/position/` on this computer); nothing deletes them.
pub const ENABLED: bool = false;

/// What a command says when it is asked for positions while they are switched off.
pub const DISABLED: &str = "ステージ上の位置の推定は無効にしてあります (rust/src/position/mod.rs の ENABLED を true にしてビルドし直すと使えます)";

/// Index of the drawing spawn nearest to a drawing position (the player's own spawn at battle start),
/// among the spawns of the battle's rule.
pub fn nearest_spawn(stage: &str, rule: Option<&str>, p: [f64; 2]) -> Option<u8> {
    let maps = crate::stagemap::StageMaps::load();
    let m = maps.get(stage)?;
    m.spawns_for(rule)
        .iter()
        .enumerate()
        .map(|(i, s)| (i, (s[0] - p[0]).powi(2) + (s[1] - p[1]).powi(2)))
        .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(i, _)| i as u8)
}

/// The feature network and the matcher on the requested device. `auto` tries CUDA first (session
/// creation fails when the CUDA runtime is missing) and falls back to the CPU.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_networks(spec: &str) -> anyhow::Result<(features::Extractor, matcher::LightGlue)> {
    use crate::ocr::Device;
    let fm = service::feature_model_path();
    let mm = service::matcher_model_path();
    let device = if spec.eq_ignore_ascii_case("auto") {
        if std::env::var_os("S3_NO_CUDA").is_some() {
            Device::Cpu
        } else {
            match (features::Extractor::load(&fm, Device::Cuda), matcher::LightGlue::load(&mm, Device::Cuda)) {
                (Ok(e), Ok(l)) => return Ok((e, l)),
                (Err(e), _) | (_, Err(e)) => {
                    eprintln!("位置推定: CUDA を使えないため CPU で実行します ({e:#})");
                    Device::Cpu
                }
            }
        }
    } else {
        spec.parse()?
    };
    Ok((features::Extractor::load(&fm, device)?, matcher::LightGlue::load(&mm, device)?))
}
