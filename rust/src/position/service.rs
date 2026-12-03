//! Background localisation for live capture and analysis: one thread owns the feature network and
//! the stage models (loaded on first use). Frames are handed over without blocking the caller: while
//! the previous frame is still being processed a new one is dropped, so the capture never waits.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::Result;
use crossbeam_channel::{bounded, unbounded, Receiver, Sender, TrySendError};

use super::localizer::Localizer;
use super::types::{Fix, PositionSource};
use super::model::{models_dir, StageModel};
use crate::frame::Frame;
use crate::ocr::Device;

pub use super::types::PosSample;

enum Job {
    Frame { t: f64, stage: String, frame: Frame },
    Reset,
}

pub struct PositionService {
    tx: Sender<Job>,
    rx: Receiver<(f64, String, Option<Fix>)>,
    busy: Arc<AtomicBool>,
    pub device: Device,
}

pub fn feature_model_path() -> PathBuf {
    crate::config::data_dir().join("models").join("position").join("aliked_full.onnx")
}

pub fn matcher_model_path() -> PathBuf {
    crate::config::data_dir().join("models").join("position").join("lightglue_aliked.onnx")
}

/// Stages that have an exported model.
pub fn available_stages() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(models_dir())
        .map(|rd| rd.flatten().filter(|e| e.path().join("model.json").exists()).map(|e| e.file_name().to_string_lossy().to_string()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

impl PositionService {
    /// `None` when there is no feature network or no stage model at all.
    pub fn start(device_spec: &str) -> Result<Option<Self>> {
        let model = feature_model_path();
        if !model.exists() || !matcher_model_path().exists() || available_stages().is_empty() {
            return Ok(None);
        }
        let (ext, lg) = super::load_networks(device_spec)?;
        let device = ext.device;
        let lg = Arc::new(lg);
        let (tx, jobs) = bounded::<Job>(2);
        let (res_tx, rx) = unbounded();
        let busy = Arc::new(AtomicBool::new(false));
        let busy2 = busy.clone();
        std::thread::Builder::new().name("position".into()).spawn(move || {
            let mut locs: HashMap<String, Option<Localizer>> = HashMap::new();
            // map screens are no gameplay views (mapscreen.rs)
            let maps = super::mapscreen::MapScreen::load().map_err(|e| eprintln!("position: map screen templates: {e:#}")).ok();
            let mut track = super::localizer::Track::default();
            for job in jobs {
                match job {
                    Job::Reset => {
                        locs.values_mut().flatten().for_each(|l| l.reset_tracking());
                        track.reset();
                    }
                    Job::Frame { t, stage, frame } => {
                        let loc = locs.entry(stage.clone()).or_insert_with(|| match StageModel::load(&stage) {
                            Ok(m) => Some(Localizer::new(m, lg.clone())),
                            Err(e) => {
                                eprintln!("position: no model for {stage}: {e:#}");
                                None
                            }
                        });
                        let map_open = maps.as_ref().map_or(false, |m| m.shown(&frame));
                        let fix = match (loc.as_mut(), if map_open { Err(anyhow::anyhow!("map screen")) } else { ext.extract(&frame) }) {
                            (_, Err(_)) if map_open => None,
                            (Some(l), Ok(feats)) => l.localize(&feats).unwrap_or_else(|e| {
                                eprintln!("position: matching failed: {e:#}");
                                None
                            }),
                            (_, Err(e)) => {
                                eprintln!("position: feature extraction failed: {e:#}");
                                None
                            }
                            _ => None,
                        };
                        match fix {
                            Some(f) => {
                                for (tt, ff) in track.accept(t, f) {
                                    let _ = res_tx.send((tt, stage.clone(), Some(ff)));
                                }
                            }
                            None => {
                                let _ = res_tx.send((t, stage, None));
                            }
                        }
                    }
                }
                busy2.store(false, Ordering::Release);
            }
        })?;
        Ok(Some(PositionService { tx, rx, busy, device }))
    }

    /// Hand a frame over; `false` when the worker is still busy (the frame is dropped).
    pub fn submit(&self, t: f64, stage: &str, frame: &Frame) -> bool {
        if self.busy.swap(true, Ordering::AcqRel) {
            return false;
        }
        match self.tx.try_send(Job::Frame { t, stage: stage.to_string(), frame: frame.clone() }) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                self.busy.store(false, Ordering::Release);
                false
            }
        }
    }

    /// Forget the tracking prior (respawn, super jump, new battle).
    pub fn reset(&self) {
        let _ = self.tx.try_send(Job::Reset);
    }

    pub fn poll(&self) -> Vec<(f64, String, Option<Fix>)> {
        self.rx.try_iter().collect()
    }
}

impl PositionSource for PositionService {
    fn stages(&self) -> Vec<String> {
        available_stages()
    }

    fn submit(&self, t: f64, stage: &str, frame: &Frame) -> bool {
        PositionService::submit(self, t, stage, frame)
    }

    fn reset(&self) {
        PositionService::reset(self)
    }

    fn poll(&self) -> Vec<(f64, String, Option<Fix>)> {
        PositionService::poll(self)
    }
}
