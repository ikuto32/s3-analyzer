//! Text-line recognition with the PaddleOCR PP-OCRv6 recognition model through ONNX Runtime (`ort`).
//!
//! The model (bundled with rapidocr, Apache-2.0) covers Latin, digits, kana and kanji, so a single
//! session serves every HUD region. Lines are recognised in batches: all crops of a frame are padded
//! to the widest one and run in one inference call, which is what makes GPU execution worthwhile.
//!
//! Pre-processing mirrors rapidocr: resize to height 48 keeping the aspect ratio (capped by the batch's
//! widest ratio), scale to [-1, 1], NCHW BGR; decoding is greedy CTC over the softmax output with the
//! character list stored in the model's metadata (`character`), plus `blank` (0) and a trailing space.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{anyhow, Context, Result};
use ort::session::Session;
use ort::value::Tensor;

use crate::frame::Frame;
use crate::onnx::{oe, venv_dirs};
pub use crate::onnx::{prepare_cuda_path, Device};
pub use crate::text::{profile_enabled, trace_enabled, Line};

pub const REC_H: usize = 48;
pub const REC_W: usize = 320;
/// On GPU devices batch widths are rounded up to a multiple of this, so only a modest number of input
/// shapes ever reach the GPU (each new shape costs a cuDNN planning pass; with the heuristic search
/// configured for CUDA that is milliseconds rather than the hundreds of milliseconds of the exhaustive
/// default).
pub const W_STEP: usize = 32;
/// Images per inference call.
pub const MAX_BATCH: usize = 8;



pub struct Ocr {
    session: Mutex<Session>,
    fallback: Mutex<Option<Session>>,
    gpu_broken: std::sync::atomic::AtomicBool,
    model: PathBuf,
    threads: usize,
    chars: Vec<String>,
    input_name: String,
    output_name: String,
    /// the model carries ArgMax/ReduceMax outputs (`argmax`, `maxprob`) instead of the full softmax
    argmax: bool,
    pub device: Device,
}

/// Where the recognition model lives: `S3_OCR_MODEL`, the data directory, next to the executable,
/// or the Python package's rapidocr install (development machine).
pub fn default_model_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("S3_OCR_MODEL") {
        let p = PathBuf::from(p);
        if p.exists() {
            return Some(p);
        }
    }
    let mut dirs: Vec<PathBuf> = vec![crate::config::data_dir().join("models")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            dirs.push(d.join("models"));
        }
    }
    for venv in venv_dirs() {
        dirs.push(venv.join("Lib").join("site-packages").join("rapidocr").join("models"));
    }
    // the `.argmax` variant (tools/make_argmax_model.py) decodes on the device and is preferred
    for d in &dirs {
        for name in ["PP-OCRv6_rec_small.argmax.onnx", "PP-OCRv6_rec_small.onnx"] {
            let p = d.join(name);
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

/// Resolve `auto|cpu|dml|cuda`: `auto` is CUDA when the provider and its runtime libraries load,
/// otherwise CPU (`S3_NO_CUDA=1` forces CPU).
pub fn resolve_device(spec: &str, model: &Path) -> Result<Device> {
    if !spec.eq_ignore_ascii_case("auto") {
        return spec.parse();
    }
    if std::env::var_os("S3_NO_CUDA").is_some() {
        return Ok(Device::Cpu);
    }
    match Ocr::load(model, Device::Cuda, 1) {
        Ok(_) => Ok(Device::Cuda),
        Err(e) => {
            let msg = format!("{e:#}");
            eprintln!("CUDA execution provider unavailable, using CPU ({})", msg.lines().next().unwrap_or(""));
            Ok(Device::Cpu)
        }
    }
}



impl Ocr {
    fn build_session(model: &Path, device: Device, threads: usize) -> Result<Session> {
        crate::onnx::session(model, device, threads.max(1), "OCR model")
    }

    pub fn load(model: &Path, device: Device, threads: usize) -> Result<Self> {
        if device == Device::Cuda {
            prepare_cuda_path();
        }
        let session = Self::build_session(model, device, threads)?;
        let dict = {
            let meta = oe(session.metadata())?;
            meta.custom("character").ok_or_else(|| anyhow!("model has no 'character' metadata"))?
        };
        let mut chars: Vec<String> = vec!["blank".to_string()];
        chars.extend(dict.lines().map(|l| l.to_string()));
        chars.push(" ".to_string());
        let input_name = session.inputs().first().map(|i| i.name().to_string()).ok_or_else(|| anyhow!("model has no input"))?;
        let output_names: Vec<String> = session.outputs().iter().map(|o| o.name().to_string()).collect();
        let output_name = output_names.first().cloned().ok_or_else(|| anyhow!("model has no output"))?;
        let argmax = output_names.iter().any(|n| n == "argmax") && output_names.iter().any(|n| n == "maxprob");
        Ok(Ocr {
            session: Mutex::new(session),
            fallback: Mutex::new(None),
            gpu_broken: std::sync::atomic::AtomicBool::new(false),
            model: model.to_path_buf(),
            threads,
            chars,
            input_name,
            output_name,
            argmax,
            device,
        })
    }

    /// Run one batch on the configured device; if a GPU session fails (a CUDA context that hit an
    /// error stays unusable), finish on a CPU session so a live session keeps going.
    fn run_batch(&self, imgs: &[&Frame]) -> Result<Vec<Line>> {
        use std::sync::atomic::Ordering;
        if self.device == Device::Cpu {
            let mut s = self.session.lock().map_err(|_| anyhow!("ocr session poisoned"))?;
            return self.run_batch_on(&mut s, imgs, false);
        }
        if !self.gpu_broken.load(Ordering::Relaxed) {
            let r = {
                let mut s = self.session.lock().map_err(|_| anyhow!("ocr session poisoned"))?;
                self.run_batch_on(&mut s, imgs, true)
            };
            match r {
                Ok(v) => return Ok(v),
                Err(e) => {
                    self.gpu_broken.store(true, Ordering::Relaxed);
                    eprintln!("warning: {:?} inference failed ({e:#}); continuing on CPU", self.device);
                }
            }
        }
        let mut fb = self.fallback.lock().map_err(|_| anyhow!("ocr fallback poisoned"))?;
        if fb.is_none() {
            *fb = Some(Self::build_session(&self.model, Device::Cpu, self.threads.max(2))?);
        }
        self.run_batch_on(fb.as_mut().expect("fallback session"), imgs, false)
    }

    /// Recognise one line.
    pub fn line(&self, crop: &Frame, scale: f64) -> Line {
        self.lines(&[crop], scale).into_iter().next().unwrap_or_default()
    }

    /// Recognise several independent line crops in one batched inference call.
    pub fn lines(&self, crops: &[&Frame], scale: f64) -> Vec<Line> {
        let mut out = vec![Line::default(); crops.len()];
        let mut todo: Vec<(usize, Frame)> = Vec::new();
        for (i, c) in crops.iter().enumerate() {
            if c.is_empty() || c.width < 4 || c.height < 4 {
                continue;
            }
            let f = if (scale - 1.0).abs() > 1e-6 { c.scale(scale) } else { (*c).clone() };
            todo.push((i, f));
        }
        if todo.is_empty() {
            return out;
        }
        let ratio = |f: &Frame| f.width as f64 / f.height as f64;
        todo.sort_by(|a, b| ratio(&a.1).partial_cmp(&ratio(&b.1)).unwrap_or(std::cmp::Ordering::Equal));
        // a batch is padded to its widest image, so images of similar aspect ratio go together: a
        // wide kill-feed row would otherwise triple the work for the narrow timer/count crops
        let floor = REC_W as f64 / REC_H as f64;
        let mut start = 0;
        while start < todo.len() {
            let r0 = ratio(&todo[start].1).max(floor);
            let mut end = start + 1;
            while end < todo.len() && end - start < MAX_BATCH && ratio(&todo[end].1) <= r0 * 1.6 {
                end += 1;
            }
            let chunk = &todo[start..end];
            let imgs: Vec<&Frame> = chunk.iter().map(|(_, f)| f).collect();
            match self.run_batch(&imgs) {
                Ok(res) => {
                    for ((i, _), line) in chunk.iter().zip(res) {
                        out[*i] = line;
                    }
                }
                Err(e) => eprintln!("ocr batch failed: {e:#}"),
            }
            start = end;
        }
        if trace_enabled() {
            for (i, (c, l)) in crops.iter().zip(out.iter()).enumerate() {
                eprintln!("ocr[{i}] {}x{} -> {:?} ({:.2})", c.width, c.height, l.text, l.score);
            }
        }
        out
    }

    /// Greedy CTC decode: collapse repeats, drop blanks (class 0).
    fn ctc_decode(&self, steps: impl Iterator<Item = (usize, f32)>) -> Line {
        let mut text = String::new();
        let mut confs: Vec<f32> = Vec::new();
        let mut prev = usize::MAX;
        for (best, bp) in steps {
            if best != 0 && best != prev {
                if let Some(ch) = self.chars.get(best) {
                    text.push_str(ch);
                    confs.push(bp);
                }
            }
            prev = best;
        }
        let score = if confs.is_empty() { 0.0 } else { confs.iter().sum::<f32>() / confs.len() as f32 };
        Line { text, score }
    }

    fn run_batch_on(&self, session: &mut Session, imgs: &[&Frame], gpu: bool) -> Result<Vec<Line>> {
        let prof = profile_enabled();
        let t0 = std::time::Instant::now();
        let n_real = imgs.len();
        // batches of 2, 6, ... images (n = 2 mod 4) make the CUDA provider's reduction kernels fail
        // on this ONNX Runtime build; one blank image more avoids those shapes
        let n = if gpu && n_real % 4 == 2 { n_real + 1 } else { n_real };
        let mut max_ratio = REC_W as f64 / REC_H as f64;
        for f in imgs {
            max_ratio = max_ratio.max(f.width as f64 / f.height as f64);
        }
        let mut w = (REC_H as f64 * max_ratio).ceil() as usize;
        if gpu {
            w = w.div_ceil(W_STEP) * W_STEP;
        }
        let mut data = vec![0f32; n * 3 * REC_H * w];
        for (bi, f) in imgs.iter().enumerate() {
            let ratio = f.width as f64 / f.height as f64;
            let rw = ((REC_H as f64 * ratio).ceil() as usize).min(w).max(1);
            let r = f.resize(rw, REC_H);
            let base = bi * 3 * REC_H * w;
            for y in 0..REC_H {
                for x in 0..rw {
                    let p = r.px(x, y);
                    for c in 0..3 {
                        data[base + c * REC_H * w + y * w + x] = (p[c] as f32 / 255.0 - 0.5) / 0.5;
                    }
                }
            }
        }
        let shape: [i64; 4] = [n as i64, 3, REC_H as i64, w as i64];
        let tensor = oe(Tensor::from_array((shape, data)))?;
        let t1 = std::time::Instant::now();
        let outputs = oe(session.run(ort::inputs![self.input_name.as_str() => tensor])).with_context(|| format!("batch n={n} w={w} (ratios {:?})", imgs.iter().map(|f| (f.width, f.height)).collect::<Vec<_>>()))?;
        let t2;
        let steps;
        let mut lines = Vec::with_capacity(n_real);
        if self.argmax {
            let (ashape, amax) = oe(outputs["argmax"].try_extract_tensor::<i64>())?;
            let (_, aprob) = oe(outputs["maxprob"].try_extract_tensor::<f32>())?;
            t2 = std::time::Instant::now();
            let dims: Vec<usize> = ashape.iter().map(|&d| d as usize).collect();
            if dims.len() != 2 || dims[0] != n {
                return Err(anyhow!("unexpected argmax output shape {dims:?}"));
            }
            steps = dims[1];
            for bi in 0..n_real {
                lines.push(self.ctc_decode((0..steps).map(|t| (amax[bi * steps + t] as usize, aprob[bi * steps + t]))));
            }
        } else {
            let (shape, probs) = oe(outputs[self.output_name.as_str()].try_extract_tensor::<f32>())?;
            t2 = std::time::Instant::now();
            let dims: Vec<usize> = shape.iter().map(|&d| d as usize).collect();
            if dims.len() != 3 || dims[0] != n {
                return Err(anyhow!("unexpected rec output shape {dims:?}"));
            }
            let classes = dims[2];
            steps = dims[1];
            for bi in 0..n_real {
                lines.push(self.ctc_decode((0..steps).map(|t| {
                    let row = &probs[(bi * steps + t) * classes..(bi * steps + t + 1) * classes];
                    let (mut best, mut bp) = (0usize, f32::MIN);
                    for (k, &p) in row.iter().enumerate() {
                        if p > bp {
                            bp = p;
                            best = k;
                        }
                    }
                    (best, bp)
                })));
            }
        }
        if prof {
            eprintln!(
                "ocr batch n={n} w={w} steps={steps}: prep {:.1} ms, run {:.1} ms, decode {:.1} ms",
                (t1 - t0).as_secs_f64() * 1e3,
                (t2 - t1).as_secs_f64() * 1e3,
                t2.elapsed().as_secs_f64() * 1e3
            );
        }
        Ok(lines)
    }
}

impl crate::text::TextReader for Ocr {
    fn read(&self, items: &[crate::text::TextItem<'_>]) -> Vec<Line> {
        let scaled: Vec<Frame> = items
            .iter()
            .map(|it| if !it.crop.is_empty() && (it.ocr_scale - 1.0).abs() > 1e-6 { it.crop.scale(it.ocr_scale) } else { it.crop.clone() })
            .collect();
        let refs: Vec<&Frame> = scaled.iter().collect();
        self.lines(&refs, 1.0)
    }
}
