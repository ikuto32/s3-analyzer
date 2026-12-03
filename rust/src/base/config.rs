//! Paths and small runtime settings.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The project folder, recognised by holding both `data/` and `rust/`: the current directory when it
/// is one, otherwise the nearest such ancestor of the executable (the build lives in
/// `<root>/rust/target/release`), so `s3` also works when started from another folder.
/// Empty (= current directory) when neither is found.
pub fn project_root() -> PathBuf {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    let is_root = |d: &Path| d.join("data").is_dir() && d.join("rust").is_dir();
    ROOT.get_or_init(|| {
        if is_root(Path::new(".")) {
            return PathBuf::new();
        }
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.ancestors().skip(1).find(|d| is_root(d)).map(Path::to_path_buf))
            .unwrap_or_default()
    })
    .clone()
}

/// Root for cached data, templates, assets and outputs (`S3_DATA_DIR`, default `<project>/data`).
pub fn data_dir() -> PathBuf {
    let d = std::env::var("S3_DATA_DIR").map(PathBuf::from).unwrap_or_else(|_| project_root().join("data"));
    let _ = std::fs::create_dir_all(&d);
    d
}

/// The files the page handed over (browser build): path under the data folder -> bytes.
#[cfg(target_arch = "wasm32")]
fn handed_over() -> &'static std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<Vec<u8>>>> {
    static FILES: OnceLock<std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<Vec<u8>>>>> = OnceLock::new();
    FILES.get_or_init(Default::default)
}

/// Hand a data file to the browser build (`rel`: its path under the data folder, with `/`).
#[cfg(target_arch = "wasm32")]
pub fn set_data_file(rel: &str, bytes: Vec<u8>) {
    if let Ok(mut m) = handed_over().lock() {
        m.insert(rel.trim_start_matches('/').to_string(), std::sync::Arc::new(bytes));
    }
}

/// Let go of a handed-over file that has been read for good (the glyph fonts are 17 MB of text
/// that would stay beside the fonts made from them for as long as the worker lives). Whoever
/// needs it again hands it over again.
#[cfg(target_arch = "wasm32")]
pub fn forget_data_file(rel: &str) {
    if let Ok(mut m) = handed_over().lock() {
        m.remove(rel.trim_start_matches('/'));
    }
}

/// A data file by its path under the data folder (`glyphs/fonts.json`, with `/`): read from disk,
/// or in the browser from the files the page handed over.
pub fn read_data(rel: &str) -> std::io::Result<Vec<u8>> {
    #[cfg(target_arch = "wasm32")]
    {
        let m = handed_over().lock().map_err(|_| std::io::Error::other("data files lock"))?;
        m.get(rel.trim_start_matches('/')).map(|b| b.to_vec()).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, format!("{rel} was not handed over")))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::fs::read(data_dir().join(rel))
    }
}

/// `read_data` as UTF-8 text.
pub fn read_data_string(rel: &str) -> std::io::Result<String> {
    String::from_utf8(read_data(rel)?).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// A JSON data file (a learnt model, an index), or None when it is missing or does not parse.
pub fn read_data_json<T: serde::de::DeserializeOwned>(rel: &str) -> Option<T> {
    serde_json::from_slice(&read_data(rel).ok()?).ok()
}

pub const STATINK_BASE: &str = "https://stat.ink";
pub const USER_AGENT: &str = concat!("s3_analyzer/", env!("CARGO_PKG_VERSION"), " (rust)");
