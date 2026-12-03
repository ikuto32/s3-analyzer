//! ONNX Runtime for the native build: the one environment of the process, sessions on the CPU,
//! DirectML or CUDA, and the CUDA DLLs installed through pip. The OCR model (`crate::ocr`) and the
//! position networks (`crate::position::features`, `matcher`) open their sessions here.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{anyhow, Context, Result};
use ort::ep::cuda::ConvAlgorithmSearch;
use ort::ep::{ExecutionProviderDispatch, CPU, CUDA, DirectML};
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Cpu,
    DirectMl,
    Cuda,
}

impl std::str::FromStr for Device {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s.to_ascii_lowercase().as_str() {
            "cpu" | "none" => Ok(Device::Cpu),
            "dml" | "directml" => Ok(Device::DirectMl),
            "cuda" | "gpu" => Ok(Device::Cuda),
            other => Err(anyhow!("unknown device {other} (cpu|dml|cuda)")),
        }
    }
}

pub(crate) fn oe<T>(r: std::result::Result<T, impl std::fmt::Display>) -> Result<T> {
    r.map_err(|e| anyhow!("onnxruntime: {e}"))
}

/// The project's Python virtualenv (pip-installed CUDA runtime DLLs, reference OCR models).
pub(crate) fn venv_dirs() -> Vec<PathBuf> {
    let mut v = vec![crate::config::project_root().join(".venv"), PathBuf::from(".venv"), PathBuf::from("../.venv")];
    v.dedup();
    v
}

/// Make the CUDA runtime / cuDNN DLLs installed through pip (`nvidia-*-cu12` packages) loadable by
/// prepending their `bin` directories to PATH. `S3_CUDA_BIN_DIRS` (`;`-separated) adds more.
pub fn prepare_cuda_path() {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(extra) = std::env::var("S3_CUDA_BIN_DIRS") {
        dirs.extend(extra.split(';').filter(|s| !s.is_empty()).map(PathBuf::from));
    }
    for root in venv_dirs() {
        let nv = root.join("Lib").join("site-packages").join("nvidia");
        if let Ok(rd) = std::fs::read_dir(&nv) {
            for e in rd.flatten() {
                let bin = e.path().join("bin");
                if bin.is_dir() {
                    dirs.push(bin);
                }
            }
        }
    }
    if dirs.is_empty() {
        return;
    }
    let old = std::env::var("PATH").unwrap_or_default();
    let mut parts: Vec<String> = Vec::new();
    for d in dirs.iter().filter_map(|d| d.canonicalize().ok()) {
        let d = d.to_string_lossy().trim_start_matches(r"\\?\").to_string();
        if !parts.contains(&d) {
            parts.push(d);
        }
    }
    parts.push(old);
    std::env::set_var("PATH", parts.join(";"));
}

/// ONNX Runtime allows one environment per process; every session (one per worker thread) shares it.
pub(crate) fn environment() -> Result<&'static ort::environment::Environment> {
    static ENV: std::sync::OnceLock<ort::environment::Environment> = std::sync::OnceLock::new();
    static INIT: Mutex<()> = Mutex::new(());
    if let Some(e) = ENV.get() {
        return Ok(e);
    }
    let _guard = INIT.lock().map_err(|_| anyhow!("environment init lock poisoned"))?;
    if let Some(e) = ENV.get() {
        return Ok(e);
    }
    let env = oe(ort::init().with_name("s3").build())?;
    let _ = ENV.set(env);
    Ok(ENV.get().expect("environment just set"))
}

/// A session of the model at `model` on `device` (DirectML or CUDA first, the CPU after; CUDA picks
/// its convolution algorithms by heuristic, as an exhaustive search costs up to a second for every
/// new input shape), with `threads` threads for one operator. `what` names the model in errors.
pub fn session(model: &Path, device: Device, threads: usize, what: &str) -> Result<Session> {
    let env = environment()?;
    let eps: Vec<ExecutionProviderDispatch> = match device {
        Device::Cpu => vec![CPU::default().build()],
        Device::DirectMl => vec![DirectML::default().build(), CPU::default().build()],
        Device::Cuda => vec![CUDA::default().with_conv_algorithm_search(ConvAlgorithmSearch::Heuristic).build().error_on_failure(), CPU::default().build()],
    };
    let b = oe(Session::builder(env))?;
    let b = oe(b.with_optimization_level(GraphOptimizationLevel::Level3))?;
    let b = oe(b.with_intra_threads(threads))?;
    let mut b = oe(b.with_execution_providers(eps))?;
    oe(b.commit_from_file(model)).with_context(|| format!("loading {what} {}", model.display()))
}
