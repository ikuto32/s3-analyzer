//! The app as a static web site: `s3 site build` puts the pages (`rust/web/app/`), the wasm build
//! and the data files the pages read into one folder (`dist/`) that any static file host can
//! serve. No server code is needed: everything runs in the visitor's browser.
//!
//! Data files: only what the pages read (never recordings, battles, cookies or the player's
//! stat.ink data), listed in `data/manifest.json` with their sizes so the pages know what exists
//! without asking the host (a static host cannot list a folder). Large JSON files are stored
//! gzip-compressed (`<name>.gz`, unpacked by the page: no host setting is needed for them to
//! travel compressed), stage drawings get plain ASCII names (hosts and upload tools differ in how
//! they treat Japanese file names). `s3 app` serves the same manifest for the data folder as it is.
//!
//! Hosts cap the size of a file (Cloudflare Pages: 25 MiB), so no file of a built site is larger
//! than `BuildOptions::max_file` (24 MiB unless told otherwise): a larger one, a data file or one
//! of the app's own (the ONNX Runtime wasm), is stored as `<name>.p0`, `<name>.p1`, ... and the
//! manifest lists the parts' sizes and the SHA-256 of the file they make. The pages put the parts
//! together again (`data.js`). The build fails if a file over the limit is left in the folder.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

/// JSON files at least this large are stored compressed.
const GZIP_FROM: u64 = 256 << 10;

/// The response headers a host is asked to add (`_headers`, read by Cloudflare and Netlify): the two
/// that make every file cross-origin isolated, and `no-transform` on the pages (why: where the
/// file is written). The second rule is for the address without a file name, the third for the
/// pages by their names.
const HEADERS: &[u8] = b"/*\n  Cross-Origin-Opener-Policy: same-origin\n  Cross-Origin-Embedder-Policy: require-corp\n\
/\n  Cache-Control: public, max-age=0, must-revalidate, no-transform\n\
/*.html\n  Cache-Control: public, max-age=0, must-revalidate, no-transform\n";

/// The largest file a site holds unless told otherwise: under Cloudflare Pages' 25 MiB a file.
pub const MAX_FILE_DEFAULT: u64 = 24 << 20;

/// A file stored in parts: the parts' sizes in order, and the SHA-256 (hex) of the bytes they make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parts {
    pub sizes: Vec<u64>,
    pub sha256: String,
}

/// The name of part `k` of the file stored as `rel`.
pub fn part_name(rel: &str, k: usize) -> String {
    format!("{rel}.p{k}")
}

fn sha256_hex(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// What a group of data files is for (`--without <group>` leaves it out of the site).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// what every analysis needs: glyph fonts, HUD icon models, the stage index, the evaluation
    Core,
    /// the game's weapon, sub, special and ability icons and the table that names the weapon icons'
    /// files (`assets/`, the game's own data): shown in the panels. A site without them shows
    /// every weapon, sub, special and ability by name (`web/app/tags.js`); nothing is read with
    /// them while the learnt icon readers (`models/hud/sb_icons.json`, `gear_icons.json`) are there
    Icons,
    /// the stage drawings (the map panel; the stage outline of the positions)
    Stages,
    /// the stage 3D models and the networks that place the player on the stage
    Positions,
    /// the win/loss model made from stat.ink's public battle data
    Insights,
}

/// The groups no site has while the stage map and the position estimate are switched off
/// (`crate::position::ENABLED`): the stage drawings and everything of the positions. `s3 site
/// build` leaves them out of every site, and the local hosts name them to their pages
/// (`api/host`), so that built sites and hosts alike have pages without the map panel and the
/// position work.
pub fn off_groups() -> Vec<Group> {
    if crate::position::ENABLED {
        Vec::new()
    } else {
        vec![Group::Stages, Group::Positions]
    }
}

impl Group {
    /// The group's name in `--without` and in a site's list of what it was built without.
    pub fn name(self) -> String {
        format!("{self:?}").to_lowercase()
    }

    pub fn parse(s: &str) -> Option<Group> {
        match s.trim().to_ascii_lowercase().as_str() {
            "core" => Some(Group::Core),
            "icons" => Some(Group::Icons),
            "stages" => Some(Group::Stages),
            "positions" => Some(Group::Positions),
            "insights" => Some(Group::Insights),
            _ => None,
        }
    }
}

/// A data file of the site.
#[derive(Clone, Debug)]
pub struct DataFile {
    /// the path the pages ask for, under `data/` (with `/`)
    pub rel: String,
    /// where it is on disk
    pub src: PathBuf,
    pub size: u64,
    pub group: Group,
}

fn file(data: &Path, rel: &str, group: Group, out: &mut Vec<DataFile>) {
    let src = data.join(rel);
    if let Ok(m) = std::fs::metadata(&src) {
        if m.is_file() {
            out.push(DataFile { rel: rel.to_string(), src, size: m.len(), group });
        }
    }
}

fn dir(data: &Path, rel: &str, group: Group, keep: impl Fn(&str) -> bool, out: &mut Vec<DataFile>) {
    let Ok(rd) = std::fs::read_dir(data.join(rel)) else { return };
    let mut names: Vec<String> = rd.flatten().filter(|e| e.path().is_file()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| keep(n)).collect();
    names.sort();
    for n in names {
        file(data, &format!("{rel}/{n}"), group, out);
    }
}

/// The stage drawings `stages.json` names: (path under the project folder as written there, rule,
/// stage key).
fn drawings(index: &Value) -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    for s in index["stages"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        let Some(key) = s["key"].as_str() else { continue };
        if let Some(rules) = s["rules"].as_object() {
            for (rule, p) in rules {
                if let Some(p) = p.as_str() {
                    out.push((p.to_string(), rule.clone(), key.to_string()));
                }
            }
        }
        if let Some(p) = s["file"].as_str() {
            if !out.iter().any(|x| x.0 == p) {
                out.push((p.to_string(), "nawabari".into(), key.to_string()));
            }
        }
    }
    out
}

/// Every data file the pages may read, as it is in the data folder.
pub fn data_files(data: &Path) -> Vec<DataFile> {
    let mut out = Vec::new();
    for f in ["glyphs/fonts.json", "stage/stages.json", "models/hud/sb_icons.json", "models/hud/gear_icons.json", "models/hud/overtime_label.json", "models/eval/live.json", "models/eval/players.json"] {
        file(data, f, Group::Core, &mut out);
    }
    // the game's icons, and the table that names the weapon icons' files
    file(data, "assets/WeaponInfoMain.json", Group::Icons, &mut out);
    let png = |n: &str| n.to_ascii_lowercase().ends_with(".png");
    for d in ["assets/weapon_flat", "assets/skill", "assets/subspe"] {
        dir(data, d, Group::Icons, png, &mut out);
    }
    // the stage drawings the index names (paths there start at the project folder: "data/stage/...")
    if let Ok(index) = std::fs::read(data.join("stage/stages.json")).map_err(anyhow::Error::from).and_then(|b| Ok(serde_json::from_slice::<Value>(&b)?)) {
        for (p, _, _) in drawings(&index) {
            if let Some(rel) = p.strip_prefix("data/") {
                file(data, rel, Group::Stages, &mut out);
            }
        }
    }
    for f in ["position/templates/map_close.png", "position/templates/map_start_button.png", "models/position/aliked_full_gpu.onnx", "models/position/aliked_full.onnx", "models/position/lightglue_aliked.onnx"] {
        file(data, f, Group::Positions, &mut out);
    }
    if let Ok(rd) = std::fs::read_dir(data.join("position/models")) {
        let mut stages: Vec<String> = rd.flatten().filter(|e| e.path().join("model.json").is_file()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
        stages.sort();
        for s in stages {
            for f in ["model.json", "centroids.f32", "points.bin", "frames.bin"] {
                file(data, &format!("position/models/{s}/{f}"), Group::Positions, &mut out);
            }
        }
    }
    // the win/loss analysis: what it needs of everyone's battles, a file per band of X power
    file(data, "models/statink/global.json", Group::Insights, &mut out);
    dir(data, "models/statink/bands", Group::Insights, |n: &str| n.ends_with(".json"), &mut out);
    out
}

/// Whether the pages may read `rel` (a path under the data folder): `s3 app` serves nothing else
/// of the folder.
pub fn is_site_data(rel: &str) -> bool {
    const FILES: &[&str] = &["glyphs/fonts.json"];
    const DIRS: &[&str] = &["assets/", "stage/", "position/templates/", "position/models/", "models/position/", "models/hud/", "models/eval/", "models/statink/"];
    FILES.contains(&rel) || DIRS.iter().any(|d| rel.starts_with(d))
}

/// What the manifest says of the files stored in a special way.
#[derive(Clone, Debug, Default)]
pub struct Stored {
    /// compressed sizes by path of the data files stored as `<path>.gz`
    pub gz: BTreeMap<String, u64>,
    /// the data files stored in parts (of `<path>` or, when compressed, of `<path>.gz`)
    pub parts: BTreeMap<String, Parts>,
    /// the app's own files stored in parts, by their path in the app folder, with their sizes
    pub app: BTreeMap<String, (u64, Parts)>,
    /// the limit the site was built with (0: none)
    pub max_file: u64,
    /// a built site (nothing but files: the pages need not ask for the local host `s3 app`)
    pub built: bool,
    /// the groups left out (`icons`, `stages`, `positions`, `insights`): the pages are built
    /// without what needs them (no map without the stage drawings, no positions without theirs)
    pub without: Vec<String>,
}

/// The manifest of `files`: `{"files": {"<path>": {"size", "gz"?, "parts"?, "sha256"?}}, "app":
/// {"<path>": {"size", "parts", "sha256"}}, "max_file", "static"}`. `parts` are the sizes of
/// `<stored name>.p0`, `.p1`, ...; `sha256` is of the bytes the parts make (the stored file);
/// `static` is true in a built site.
pub fn manifest(files: &[DataFile], stored: &Stored) -> Value {
    let mut m = serde_json::Map::new();
    for f in files {
        let mut entry = serde_json::Map::new();
        entry.insert("size".into(), json!(f.size));
        if let Some(z) = stored.gz.get(&f.rel) {
            entry.insert("gz".into(), json!(z));
        }
        if let Some(p) = stored.parts.get(&f.rel) {
            entry.insert("parts".into(), json!(p.sizes));
            entry.insert("sha256".into(), json!(p.sha256));
        }
        m.insert(f.rel.clone(), Value::Object(entry));
    }
    let mut doc = json!({
        "version": 1,
        "core": env!("CARGO_PKG_VERSION"),
        "built": chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string(),
        "files": m,
    });
    if !stored.app.is_empty() {
        doc["app"] = stored.app.iter().map(|(k, (size, p))| (k.clone(), json!({ "size": size, "parts": p.sizes, "sha256": p.sha256 }))).collect::<serde_json::Map<_, _>>().into();
    }
    if stored.max_file > 0 {
        doc["max_file"] = json!(stored.max_file);
    }
    if stored.built {
        doc["static"] = json!(true);
    }
    if !stored.without.is_empty() {
        doc["without"] = json!(stored.without);
    }
    doc
}

/// The manifest of the data folder as it is (what `s3 app` answers `data/manifest.json` with).
pub fn live_manifest(data: &Path) -> Value {
    manifest(&data_files(data), &Stored::default())
}

#[derive(Clone, Debug)]
pub struct BuildOptions {
    /// hard links instead of copies where the disk allows (a quick local build; not for upload
    /// tools that replace files in place)
    pub link: bool,
    pub without: Vec<Group>,
    /// no file of the site is larger than this many bytes: larger ones are stored in parts
    /// (0: no limit)
    pub max_file: u64,
}

impl Default for BuildOptions {
    fn default() -> Self {
        BuildOptions { link: false, without: Vec::new(), max_file: MAX_FILE_DEFAULT }
    }
}

#[derive(Clone, Debug, Default)]
pub struct BuildReport {
    pub app_files: usize,
    pub app_bytes: u64,
    pub data_files: usize,
    pub data_bytes: u64,
    /// bytes of the data as stored (after compression)
    pub data_stored: u64,
    pub by_group: Vec<(String, usize, u64)>,
    /// the files stored in parts (path in the site, number of parts)
    pub split: Vec<(String, usize)>,
    /// every file of the site, and the largest of them (bytes)
    pub files: usize,
    pub largest: u64,
    /// the groups left out, with the number of data files each would have added
    pub left_out: Vec<(String, usize)>,
}

fn put(src: &Path, dst: &Path, link: bool) -> Result<()> {
    if let Some(d) = dst.parent() {
        std::fs::create_dir_all(d)?;
    }
    let _ = std::fs::remove_file(dst);
    if link && std::fs::hard_link(src, dst).is_ok() {
        return Ok(());
    }
    std::fs::copy(src, dst).with_context(|| format!("copying {} to {}", src.display(), dst.display()))?;
    Ok(())
}

/// Write `bytes` as the site's file `rel`, in parts when it is over the limit.
fn store_bytes(out: &Path, rel: &str, bytes: &[u8], max: u64, written: &mut std::collections::BTreeSet<PathBuf>) -> Result<Option<Parts>> {
    let dst = out.join(rel);
    if let Some(d) = dst.parent() {
        std::fs::create_dir_all(d)?;
    }
    if max == 0 || bytes.len() as u64 <= max {
        let _ = std::fs::remove_file(&dst);
        std::fs::write(&dst, bytes).with_context(|| format!("writing {}", dst.display()))?;
        written.insert(PathBuf::from(rel));
        return Ok(None);
    }
    let mut sizes = Vec::new();
    for (k, chunk) in bytes.chunks(max as usize).enumerate() {
        let name = part_name(rel, k);
        let p = out.join(&name);
        let _ = std::fs::remove_file(&p);
        std::fs::write(&p, chunk).with_context(|| format!("writing {}", p.display()))?;
        written.insert(PathBuf::from(name));
        sizes.push(chunk.len() as u64);
    }
    Ok(Some(Parts { sizes, sha256: sha256_hex(bytes) }))
}

/// Put the file `src` into the site as `rel` (a copy or a hard link), in parts when it is over
/// the limit.
fn store_file(out: &Path, rel: &str, src: &Path, link: bool, max: u64, written: &mut std::collections::BTreeSet<PathBuf>) -> Result<Option<Parts>> {
    let size = std::fs::metadata(src).with_context(|| format!("{}", src.display()))?.len();
    if max == 0 || size <= max {
        put(src, &out.join(rel), link)?;
        written.insert(PathBuf::from(rel));
        return Ok(None);
    }
    let bytes = std::fs::read(src).with_context(|| format!("{}", src.display()))?;
    store_bytes(out, rel, &bytes, max, written)
}

/// The files under `dir` larger than `max` bytes (path from `dir`, size), and the count and the
/// largest size of all files there.
pub fn over_limit(dir: &Path, max: u64) -> Result<(Vec<(PathBuf, u64)>, usize, u64)> {
    fn walk(dir: &Path, rel: &Path, max: u64, over: &mut Vec<(PathBuf, u64)>, n: &mut usize, largest: &mut u64) -> Result<()> {
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let r = rel.join(e.file_name());
            if e.path().is_dir() {
                walk(&e.path(), &r, max, over, n, largest)?;
            } else {
                let size = e.metadata()?.len();
                *n += 1;
                *largest = (*largest).max(size);
                if max > 0 && size > max {
                    over.push((r, size));
                }
            }
        }
        Ok(())
    }
    let (mut over, mut n, mut largest) = (Vec::new(), 0, 0);
    walk(dir, Path::new(""), max, &mut over, &mut n, &mut largest)?;
    over.sort();
    Ok((over, n, largest))
}

fn gzip(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    e.write_all(bytes)?;
    Ok(e.finish()?)
}

/// The group an app file belongs to: what only the positions use (ONNX Runtime, the worker that runs
/// the networks, the networks' and the runtime's licences) goes with them; the rest is the core
/// (the MIT and Apache-2.0 texts among it: the list of the core's Rust libraries names them).
pub fn app_group(rel: &str) -> Group {
    let r = rel.replace('\\', "/");
    const POSITIONS: &[&str] = &["pos_worker.js", "licenses/ALIKED-BSD-3-Clause.txt", "licenses/onnxruntime-MIT.txt"];
    if r.starts_with("vendor/ort/") || POSITIONS.contains(&r.as_str()) {
        Group::Positions
    } else {
        Group::Core
    }
}

/// The app's own files (pages, scripts, styles, texts, the wasm build, the vendored runtime, the
/// sample battle): everything under `app` but its tests and editor leftovers.
fn app_files(app: &Path) -> Result<Vec<PathBuf>> {
    fn walk(dir: &Path, rel: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let name = e.file_name().to_string_lossy().to_string();
            let r = rel.join(&name);
            if e.path().is_dir() {
                if rel.as_os_str().is_empty() && (name == "test" || name == "data" || name.starts_with('.')) {
                    continue;
                }
                walk(&e.path(), &r, out)?;
            } else if !(name.starts_with('.') || name.ends_with(".bak") || name.ends_with(".tmp") || name.ends_with(".d.ts") || name == ".gitignore") {
                out.push(r);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(app, Path::new(""), &mut out)?;
    out.sort();
    Ok(out)
}

/// Build the site into `out` from the app folder and the data folder.
pub fn build(app: &Path, data: &Path, out: &Path, opts: &BuildOptions) -> Result<BuildReport> {
    if !app.join("index.html").is_file() {
        bail!("{} has no index.html", app.display());
    }
    if !app.join("pkg").join("s3_web_bg.wasm").is_file() {
        bail!("the wasm build is missing ({}): build it first (README: ブラウザ版のビルド)", app.join("pkg").display());
    }
    std::fs::create_dir_all(out)?;
    // files an earlier build left are removed below: only ever in a folder that is a site already
    // (or is empty), never in some other folder given by mistake
    let empty = std::fs::read_dir(out)?.next().is_none();
    if !empty && !out.join("data").join("manifest.json").is_file() {
        bail!("{} is not empty and is not a site built before: choose an empty folder", out.display());
    }
    // never build into the sources
    let (o, a, d) = (std::fs::canonicalize(out)?, std::fs::canonicalize(app)?, std::fs::canonicalize(data)?);
    if o == a || o == d || a.starts_with(&o) || d.starts_with(&o) {
        bail!("{} holds the app or the data: choose another folder", out.display());
    }
    let mut report = BuildReport::default();
    // what a build before left that this one does not write is removed at the end
    let mut written: std::collections::BTreeSet<PathBuf> = Default::default();
    let mut stored = Stored { max_file: opts.max_file, built: true, without: opts.without.iter().map(|g| format!("{g:?}").to_lowercase()).collect(), ..Default::default() };
    let mut app_left_out: Vec<String> = Vec::new();
    for rel in app_files(app)? {
        let name = rel.to_string_lossy().replace('\\', "/");
        // (a group left out takes the app's own files for it along: ONNX Runtime with the positions)
        if opts.without.contains(&app_group(&name)) {
            app_left_out.push(name);
            continue;
        }
        let src = app.join(&rel);
        let size = std::fs::metadata(&src)?.len();
        if let Some(p) = store_file(out, &name, &src, opts.link, opts.max_file, &mut written)? {
            report.split.push((name.clone(), p.sizes.len()));
            stored.app.insert(name, (size, p));
        }
        report.app_files += 1;
        report.app_bytes += size;
    }
    let (files, left_out): (Vec<DataFile>, Vec<DataFile>) = data_files(data).into_iter().partition(|f| !opts.without.contains(&f.group));
    // stage drawings under plain names: data/stage/<rule>/<key>.<ext>, and the index rewritten
    let mut index: Option<Value> = std::fs::read(data.join("stage/stages.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let mut renamed: BTreeMap<String, String> = BTreeMap::new();
    if let Some(ix) = &index {
        for (p, rule, key) in drawings(ix) {
            let ext = Path::new(&p).extension().and_then(|e| e.to_str()).unwrap_or("jpg").to_ascii_lowercase();
            renamed.insert(p, format!("data/stage/{rule}/{key}.{ext}"));
        }
    }
    if let Some(ix) = index.as_mut() {
        let fix = |v: &mut Value| {
            if let Some(n) = v.as_str().and_then(|s| renamed.get(s)) {
                *v = Value::String(n.clone());
            }
        };
        for s in ix["stages"].as_array_mut().map(|a| a.iter_mut()).into_iter().flatten() {
            fix(&mut s["file"]);
            if let Some(rules) = s["rules"].as_object_mut() {
                rules.values_mut().for_each(fix);
            }
            // (the other framings a stage was drawn in are not used by the pages)
            if let Some(o) = s.as_object_mut() {
                o.remove("variants");
            }
        }
    }
    let mut listed: Vec<DataFile> = Vec::new();
    let mut groups: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    for f in &files {
        let mut f = f.clone();
        let mut bytes: Option<Vec<u8>> = None;
        if f.rel == "stage/stages.json" {
            if let Some(ix) = &index {
                bytes = Some(serde_json::to_vec(ix)?);
            }
        } else if let Some(n) = renamed.get(&format!("data/{}", f.rel)) {
            f.rel = n.trim_start_matches("data/").to_string();
        }
        let json_file = f.rel.ends_with(".json");
        if let Some(b) = &bytes {
            f.size = b.len() as u64;
        }
        let size_stored;
        let (rel, parts) = if json_file && f.size >= GZIP_FROM {
            let raw = match bytes {
                Some(b) => b,
                None => std::fs::read(&f.src)?,
            };
            let z = gzip(&raw)?;
            let rel = format!("data/{}.gz", f.rel);
            size_stored = z.len() as u64;
            stored.gz.insert(f.rel.clone(), size_stored);
            let parts = store_bytes(out, &rel, &z, opts.max_file, &mut written)?;
            (rel, parts)
        } else {
            let rel = format!("data/{}", f.rel);
            size_stored = f.size;
            let parts = match bytes {
                Some(b) => store_bytes(out, &rel, &b, opts.max_file, &mut written)?,
                None => store_file(out, &rel, &f.src, opts.link, opts.max_file, &mut written)?,
            };
            (rel, parts)
        };
        if let Some(p) = parts {
            report.split.push((rel, p.sizes.len()));
            stored.parts.insert(f.rel.clone(), p);
        }
        report.data_files += 1;
        report.data_bytes += f.size;
        report.data_stored += size_stored;
        let g = groups.entry(format!("{:?}", f.group).to_lowercase()).or_default();
        g.0 += 1;
        g.1 += size_stored;
        listed.push(f);
    }
    report.by_group = groups.into_iter().map(|(k, v)| (k, v.0, v.1)).collect();
    std::fs::write(out.join("data").join("manifest.json"), serde_json::to_vec(&manifest(&listed, &stored))?)?;
    written.insert(PathBuf::from("data/manifest.json"));
    // GitHub Pages runs sites through Jekyll unless told not to (it drops files and folders it
    // does not know)
    std::fs::write(out.join(".nojekyll"), b"")?;
    written.insert(PathBuf::from(".nojekyll"));
    // Cloudflare Pages and Netlify read their response headers from this file: the two headers that
    // make the pages cross-origin isolated (hosts without such a file get them from `sw.js`).
    // The pages also say `no-transform`: a host's proxy may otherwise rewrite the HTML it passes on
    // (Cloudflare adds its Web Analytics script to every page of a zone that has it on; the pages'
    // content policy refuses that script, which leaves an error in the console of every page).
    // Only the pages: the same word on the scripts and the data would stop the proxy compressing them.
    std::fs::write(out.join("_headers"), HEADERS)?;
    written.insert(PathBuf::from("_headers"));
    // The site's address without a file name opens the home page. Hosts that serve files by their
    // exact names only (Cloudflare Workers with `html_handling: "none"`, see wrangler.jsonc) answer
    // 404 there unless told; hosts that do this by themselves lose nothing by the rule.
    std::fs::write(out.join("_redirects"), b"/ /index.html 200\n")?;
    written.insert(PathBuf::from("_redirects"));
    prune(out, Path::new(""), &written)?;
    // a group left out leaves nothing behind: none of its files may be in the folder, under any of
    // the names a build stores a file by (what an earlier build put there was removed just now)
    let mut groups: BTreeMap<String, usize> = BTreeMap::new();
    for f in &left_out {
        *groups.entry(format!("{:?}", f.group).to_lowercase()).or_default() += 1;
        let rel = renamed.get(&format!("data/{}", f.rel)).cloned().unwrap_or_else(|| format!("data/{}", f.rel));
        for name in [rel.clone(), format!("{rel}.gz"), part_name(&rel, 0), part_name(&format!("{rel}.gz"), 0)] {
            if out.join(&name).exists() {
                bail!("{} is still in the site though its group was left out", name);
            }
        }
    }
    for name in &app_left_out {
        if out.join(name).exists() || out.join(part_name(name, 0)).exists() {
            bail!("{} is still in the site though its group was left out", name);
        }
    }
    if !app_left_out.is_empty() {
        *groups.entry("positions".into()).or_default() += app_left_out.len();
    }
    if opts.without.contains(&Group::Icons) && out.join("data").join("assets").exists() {
        bail!("{} is still in the site though the icons were left out", out.join("data").join("assets").display());
    }
    report.left_out = groups.into_iter().collect();
    // the site as it is on disk now: nothing over the limit may be left
    let (over, files, largest) = over_limit(out, opts.max_file)?;
    if let Some((p, size)) = over.first() {
        bail!("{} is {} bytes, over the limit of {} ({} such files): the site would not deploy", p.display(), size, opts.max_file, over.len());
    }
    report.files = files;
    report.largest = largest;
    Ok(report)
}

/// Remove what an earlier build left in `out` that this one did not write.
fn prune(out: &Path, rel: &Path, keep: &std::collections::BTreeSet<PathBuf>) -> Result<()> {
    let dir = out.join(rel);
    for e in std::fs::read_dir(&dir)? {
        let e = e?;
        let r = rel.join(e.file_name());
        if e.path().is_dir() {
            prune(out, &r, keep)?;
            if std::fs::read_dir(e.path())?.next().is_none() {
                let _ = std::fs::remove_dir(e.path());
            }
        } else if !keep.contains(&r) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_page_data_is_served() {
        assert!(is_site_data("glyphs/fonts.json"));
        assert!(is_site_data("models/eval/live.json"));
        assert!(is_site_data("stage/画像（ナワバリ）/a.jpg"));
        assert!(!is_site_data("glyphs/harvest/x.png"));
        assert!(!is_site_data("cookies.txt"));
        assert!(!is_site_data("battles/x.json"));
        assert!(!is_site_data("statink/mine.json"));
        assert!(!is_site_data("app/stream_layout.json"));
    }

    #[test]
    fn a_site_from_a_small_project() {
        let tmp = std::env::temp_dir().join(format!("s3_site_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let (app, data, out) = (tmp.join("app"), tmp.join("data"), tmp.join("dist"));
        let w = |p: PathBuf, b: &[u8]| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b).unwrap();
        };
        w(app.join("index.html"), b"<html></html>");
        w(app.join("pkg/s3_web_bg.wasm"), b"\0asm");
        w(app.join("pkg/s3_web.d.ts"), b"types");
        w(app.join("test/clip.mp4"), b"video");
        w(app.join("vendor/ort/ort.webgpu.bundle.min.mjs"), b"ort");
        w(app.join("pos_worker.js"), b"worker");
        w(app.join("licenses/onnxruntime-MIT.txt"), b"MIT");
        w(app.join("licenses/rust-crates.txt"), b"crates");
        w(app.join("licenses/Apache-2.0.txt"), b"Apache");
        w(app.join("licenses/MIT.txt"), b"MIT");
        w(data.join("glyphs/fonts.json"), &vec![b' '; 300_000]);
        w(data.join("glyphs/harvest/x.png"), b"png");
        w(data.join("cookies.txt"), b"secret");
        w(data.join("statink/mine.json"), b"private");
        w(data.join("models/eval/live.json"), b"{}");
        w(data.join("stage/画像/（ナワバリ）海女.jpg"), b"jpg");
        w(data.join("stage/stages.json"), r#"{"stages":[{"key":"amabi","file":"data/stage/画像/（ナワバリ）海女.jpg","rules":{"nawabari":"data/stage/画像/（ナワバリ）海女.jpg"},"variants":["x"]}]}"#.as_bytes());
        w(data.join("position/models/amabi/model.json"), b"{}");
        w(data.join("position/models/amabi/frames.json"), b"{}");
        // a folder with other things in it is refused
        w(out.join("notes.txt"), b"not a site");
        assert!(build(&app, &data, &out, &BuildOptions::default()).is_err());
        std::fs::remove_file(out.join("notes.txt")).unwrap();
        build(&app, &data, &out, &BuildOptions::default()).unwrap();
        w(out.join("old.txt"), b"left by an earlier build");
        let r = build(&app, &data, &out, &BuildOptions::default()).unwrap();
        assert_eq!(r.app_files, 8);
        assert!(out.join("index.html").is_file() && out.join("pkg/s3_web_bg.wasm").is_file());
        // the files hosts read: headers, the home page at the bare address, no Jekyll
        assert!(out.join(".nojekyll").is_file());
        let headers = std::fs::read_to_string(out.join("_headers")).unwrap();
        assert!(headers.starts_with("/*\n  Cross-Origin-Opener-Policy: same-origin\n  Cross-Origin-Embedder-Policy: require-corp\n"));
        // the pages, and only they, are kept from being rewritten on the way
        assert_eq!(headers.matches("no-transform").count(), 2);
        assert!(headers.contains("\n/\n  Cache-Control:") && headers.contains("\n/*.html\n  Cache-Control:"));
        assert_eq!(std::fs::read(out.join("_redirects")).unwrap(), b"/ /index.html 200\n");
        assert!(!out.join("test").exists() && !out.join("pkg/s3_web.d.ts").exists() && !out.join("old.txt").exists());
        // large JSON compressed, private files never copied, drawings renamed and the index with them
        assert!(out.join("data/glyphs/fonts.json.gz").is_file() && !out.join("data/glyphs/fonts.json").exists());
        assert!(!out.join("data/cookies.txt").exists() && !out.join("data/statink").exists() && !out.join("data/glyphs/harvest").exists());
        assert!(out.join("data/stage/nawabari/amabi.jpg").is_file());
        let ix: Value = serde_json::from_slice(&std::fs::read(out.join("data/stage/stages.json")).unwrap()).unwrap();
        assert_eq!(ix["stages"][0]["file"], "data/stage/nawabari/amabi.jpg");
        assert_eq!(ix["stages"][0]["rules"]["nawabari"], "data/stage/nawabari/amabi.jpg");
        assert!(ix["stages"][0].get("variants").is_none());
        let m: Value = serde_json::from_slice(&std::fs::read(out.join("data/manifest.json")).unwrap()).unwrap();
        assert_eq!(m["files"]["glyphs/fonts.json"]["size"], 300_000);
        assert!(m["files"]["glyphs/fonts.json"]["gz"].as_u64().unwrap() < 2000);
        assert!(m["files"]["stage/nawabari/amabi.jpg"].is_object());
        assert!(m["files"]["position/models/amabi/model.json"].is_object());
        assert!(m["files"].get("position/models/amabi/frames.json").is_none());
        assert!(out.join("vendor/ort/ort.webgpu.bundle.min.mjs").is_file() && out.join("pos_worker.js").is_file());
        assert!(m.get("without").is_none());
        // a group left out: its data, and the app's own files for it (ONNX Runtime, the position
        // worker, their licences); the manifest says what was left out
        let r = build(&app, &data, &out, &BuildOptions { link: true, without: vec![Group::Stages, Group::Positions], ..Default::default() }).unwrap();
        assert!(!out.join("data/stage/nawabari").exists() && !out.join("data/position").exists());
        assert!(out.join("data/stage/stages.json").is_file());
        assert!(r.data_files < 5);
        assert!(!out.join("vendor").exists() && !out.join("pos_worker.js").exists() && !out.join("licenses/onnxruntime-MIT.txt").exists());
        // (the list of the core's libraries, and the licence texts it names)
        assert!(out.join("licenses/rust-crates.txt").is_file() && out.join("licenses/Apache-2.0.txt").is_file() && out.join("licenses/MIT.txt").is_file());
        let m: Value = serde_json::from_slice(&std::fs::read(out.join("data/manifest.json")).unwrap()).unwrap();
        assert_eq!(m["without"], json!(["stages", "positions"]));
        // the sources are never a target
        assert!(build(&app, &data, &app, &BuildOptions::default()).is_err());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_site_without_the_icons_has_none_of_them() {
        let tmp = std::env::temp_dir().join(format!("s3_site_icons_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let (app, data, out) = (tmp.join("app"), tmp.join("data"), tmp.join("dist"));
        let w = |p: PathBuf, b: &[u8]| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b).unwrap();
        };
        w(app.join("index.html"), b"<html></html>");
        w(app.join("pkg/s3_web_bg.wasm"), b"\0asm");
        w(data.join("glyphs/fonts.json"), b"{}");
        w(data.join("models/hud/sb_icons.json"), b"{}");
        w(data.join("models/hud/gear_icons.json"), b"{}");
        // the table is large enough to be stored compressed
        w(data.join("assets/WeaponInfoMain.json"), &vec![b' '; 300_000]);
        w(data.join("assets/weapon_flat/Path_Wst_Shooter_Normal_00.png"), b"png");
        w(data.join("assets/skill/ComeBack.png"), b"png");
        w(data.join("assets/subspe/Wsb_Bomb_Splash00.png"), b"png");
        let files_of = |out: &Path| -> Vec<String> {
            let m: Value = serde_json::from_slice(&std::fs::read(out.join("data/manifest.json")).unwrap()).unwrap();
            m["files"].as_object().unwrap().keys().cloned().collect()
        };
        // with the icons: the pictures and the table that names the weapons' pictures
        let r = build(&app, &data, &out, &BuildOptions::default()).unwrap();
        assert!(r.left_out.is_empty());
        assert!(out.join("data/assets/WeaponInfoMain.json.gz").is_file() && out.join("data/assets/skill/ComeBack.png").is_file());
        assert_eq!(files_of(&out).iter().filter(|k| k.starts_with("assets/")).count(), 4);
        // built again without them: not one file of theirs is left in the folder or in the list,
        // and the readers' own models stay
        let r = build(&app, &data, &out, &BuildOptions { without: vec![Group::Icons], ..Default::default() }).unwrap();
        assert_eq!(r.left_out, vec![("icons".to_string(), 4)]);
        assert!(!out.join("data/assets").exists());
        assert!(files_of(&out).iter().all(|k| !k.starts_with("assets/")), "{:?}", files_of(&out));
        assert!(out.join("data/models/hud/sb_icons.json").is_file() && out.join("data/models/hud/gear_icons.json").is_file());
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                if e.path().is_dir() {
                    walk(&e.path(), out);
                } else {
                    out.push(e.path());
                }
            }
        }
        let mut left = Vec::new();
        walk(&out, &mut left);
        assert!(left.iter().all(|p| !p.to_string_lossy().to_ascii_lowercase().ends_with(".png") && !p.to_string_lossy().contains("WeaponInfoMain")), "{left:?}");
        // the icons are the files under assets/, and nothing else is there
        assert!(data_files(&data).iter().all(|f| (f.group == Group::Icons) == f.rel.starts_with("assets/")));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn no_file_of_a_site_is_over_the_limit() {
        let tmp = std::env::temp_dir().join(format!("s3_site_split_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let (app, data, out) = (tmp.join("app"), tmp.join("data"), tmp.join("dist"));
        let w = |p: PathBuf, b: &[u8]| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b).unwrap();
        };
        // bytes that do not compress (a fixed pseudo-random sequence)
        let noise = |n: usize, mut s: u32| -> Vec<u8> {
            (0..n)
                .map(|_| {
                    s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                    (s >> 24) as u8
                })
                .collect()
        };
        let runtime = noise(10_000, 1);
        let network = noise(20_000, 2);
        // a JSON file large enough to be compressed, still over the limit when it is
        let table: Vec<u8> = noise(300_000, 3).iter().map(|b| b"0123456789abcdef"[(b & 15) as usize]).collect();
        w(app.join("index.html"), b"<html></html>");
        w(app.join("pkg/s3_web_bg.wasm"), b"\0asm");
        w(app.join("vendor/ort/runtime.wasm"), &runtime);
        w(data.join("glyphs/fonts.json"), b"{}");
        w(data.join("models/position/lightglue_aliked.onnx"), &network);
        w(data.join("models/hud/sb_icons.json"), &table);
        // (the list of files itself has to fit: it cannot be in parts)
        let limit = 4096u64;
        let r = build(&app, &data, &out, &BuildOptions { max_file: limit, ..Default::default() }).unwrap();
        // nothing over the limit, on disk and as the report has it
        let (over, files, largest) = over_limit(&out, limit).unwrap();
        assert!(over.is_empty(), "{over:?}");
        assert_eq!((r.files, r.largest), (files, largest));
        assert!(largest <= limit);
        assert_eq!(r.split.len(), 3, "{:?}", r.split);
        // the parts make the files again, as the manifest says
        let m: Value = serde_json::from_slice(&std::fs::read(out.join("data/manifest.json")).unwrap()).unwrap();
        assert_eq!(m["max_file"], limit);
        let joined = |stored: &str, entry: &Value| -> Vec<u8> {
            let mut all = Vec::new();
            for (k, size) in entry["parts"].as_array().unwrap().iter().enumerate() {
                let part = std::fs::read(out.join(part_name(stored, k))).unwrap();
                assert_eq!(part.len() as u64, size.as_u64().unwrap());
                assert!(part.len() as u64 <= limit);
                all.extend(part);
            }
            assert_eq!(sha256_hex(&all), entry["sha256"].as_str().unwrap());
            all
        };
        let e = &m["files"]["models/position/lightglue_aliked.onnx"];
        assert_eq!(e["size"], 20_000);
        assert_eq!(e["parts"].as_array().unwrap().len(), 5);
        assert_eq!(joined("data/models/position/lightglue_aliked.onnx", e), network);
        assert!(!out.join("data/models/position/lightglue_aliked.onnx").exists());
        // a compressed file is split as it is stored
        let e = &m["files"]["models/hud/sb_icons.json"];
        assert_eq!(e["size"], 300_000);
        let z = joined("data/models/hud/sb_icons.json.gz", e);
        assert_eq!(z.len() as u64, e["gz"].as_u64().unwrap());
        let mut raw = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&z[..]), &mut raw).unwrap();
        assert_eq!(raw, table);
        // one of the app's own files
        let e = &m["app"]["vendor/ort/runtime.wasm"];
        assert_eq!(e["size"], 10_000);
        assert_eq!(joined("vendor/ort/runtime.wasm", e), runtime);
        assert!(!out.join("vendor/ort/runtime.wasm").exists());
        // small files are left whole and are not listed as split
        assert!(m["files"]["glyphs/fonts.json"].get("parts").is_none());
        assert!(out.join("index.html").is_file());
        // built again without a limit: whole files, and the parts of the build before are gone
        let r = build(&app, &data, &out, &BuildOptions { max_file: 0, ..Default::default() }).unwrap();
        assert!(r.split.is_empty());
        assert_eq!(std::fs::read(out.join("vendor/ort/runtime.wasm")).unwrap(), runtime);
        assert!(!out.join(part_name("vendor/ort/runtime.wasm", 0)).exists());
        assert!(!out.join(part_name("data/models/position/lightglue_aliked.onnx", 0)).exists());
        let m: Value = serde_json::from_slice(&std::fs::read(out.join("data/manifest.json")).unwrap()).unwrap();
        assert!(m.get("app").is_none() && m.get("max_file").is_none());
        // a built site says that it is one; the list `s3 app` makes of the data folder does not
        assert_eq!(m["static"], true);
        assert!(live_manifest(&data).get("static").is_none());
        // the known vector of SHA-256
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
