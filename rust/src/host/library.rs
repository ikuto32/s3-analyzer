//! The recordings the review page offers and their analyses (native only, used by `s3 app`).
//!
//! Recordings: the videos in the project's `video/` folder and `%USERPROFILE%\Videos\s3_archive`
//! (the stream archives), and the files the player opened through the page (remembered in
//! `data/app/recordings.json`). Each recording's analysis for the review is `data/reviews/<id>.json`:
//! `s3 analyze` with the HUD readings kept and every reader at its most accurate, as fast as the
//! machine goes (all workers, the GPU; below normal priority, so a game capture or a stream running
//! at the same time keeps its share). Until a recording has one, an older analysis of the same
//! video in `data/battles/` is shown (without the win chance at each moment).
//!
//! A recording of the stream page (the OBS output) has the game in one panel: the analysis cuts out
//! the game's rectangle, found from where the picture moves (`detect_game_area`).

use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// File extensions listed as recordings (each is served to the player as a video:
/// `app_server::video_mime`).
pub(crate) const VIDEO_EXT: &[&str] = &["mp4", "mkv", "mov", "webm", "m4v", "ts", "flv"];
/// Smaller files are no recordings of a session (clips, partial downloads).
const MIN_SIZE: u64 = 20 << 20;

/// The analysis settings, chosen against the player's stat.ink record (README 精度検証,
/// `tools/accuracy.py`): text by glyph matching at 10 HUD readings a second, as the browser build
/// reads (`s3 analyze`'s own defaults, named here so that the review does not change with them).
/// Against OCR at 2 readings a second, which this was until 2026-11-16, every row of the accuracy
/// table is equal or better on the three test recordings (kills right in 103 battles of 110 for
/// 101, deaths 107 for 102, the own team's final count 61 of 61 for 59) in about a third of the
/// time.
const HUD_FPS: &str = "10";
const TEXT: &str = "glyphs";
/// (no position pass while the positions are switched off: `crate::position::ENABLED`)
const POSITION_FPS: &str = if crate::position::ENABLED { "1" } else { "0" };

#[cfg(windows)]
const BELOW_NORMAL: u32 = 0x0000_4000;
#[cfg(windows)]
const NO_WINDOW: u32 = 0x0800_0000;

fn quiet_child(cmd: &mut Command, low: bool) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(NO_WINDOW | if low { BELOW_NORMAL } else { 0 });
    }
    #[cfg(not(windows))]
    let _ = (cmd, low);
}

/// A path as Windows compares them: backslashes, no verbatim `\\?\` prefix, any case.
fn norm(p: &str) -> String {
    let s = p.replace('/', "\\");
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_lowercase()
}

/// A path made absolute (the analyses name their recordings by full path).
fn absolute(p: PathBuf) -> PathBuf {
    let p = if p.as_os_str().is_empty() { PathBuf::from(".") } else { p };
    std::path::absolute(&p).unwrap_or(p)
}

/// A recording's id: FNV-1a of its full path (case and separators as Windows compares them).
pub fn rec_id(path: &Path) -> String {
    let s = norm(&path.to_string_lossy());
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn same_path(a: &str, b: &Path) -> bool {
    norm(a) == norm(&b.to_string_lossy())
}

#[derive(Default, Serialize, Deserialize)]
struct Registry {
    /// files opened through the page (outside the recording folders)
    #[serde(default)]
    picked: Vec<PathBuf>,
    /// recording id -> length in seconds
    #[serde(default)]
    durations: HashMap<String, f64>,
}

/// What an analysis job is doing, for the page.
#[derive(Clone, Debug, Serialize)]
pub struct JobView {
    pub id: String,
    pub name: String,
    /// "wait" | "prepare" | "read" | "positions" | "save" | "done" | "failed" | "cancelled"
    pub phase: String,
    /// 0..1 over the whole analysis
    pub progress: f32,
    pub elapsed: f64,
    /// seconds still to go (an estimate)
    pub remaining: Option<f64>,
    pub error: Option<String>,
}

struct Job {
    id: String,
    name: String,
    phase: &'static str,
    read: f32,
    pos: (usize, usize),
    started: Instant,
    read_done: Option<Instant>,
    finished: Option<Instant>,
    error: Option<String>,
    cancel: bool,
    child: Option<Arc<Mutex<Child>>>,
}

impl Job {
    fn new(id: &str, path: &Path) -> Job {
        Job {
            id: id.to_string(),
            name: path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
            phase: "wait",
            read: 0.0,
            pos: (0, 0),
            started: Instant::now(),
            read_done: None,
            finished: None,
            error: None,
            cancel: false,
            child: None,
        }
    }

    /// The share of the work done: reading the battles is about 70 % of an analysis, positions the rest.
    fn progress(&self) -> f32 {
        match self.phase {
            "wait" | "prepare" => 0.0,
            "read" => 0.7 * self.read,
            "positions" => 0.7 + 0.28 * if self.pos.1 > 0 { self.pos.0 as f32 / self.pos.1 as f32 } else { 0.0 },
            "save" => 0.98,
            _ => 1.0,
        }
    }

    fn view(&self) -> JobView {
        let elapsed = self.finished.unwrap_or_else(Instant::now).duration_since(self.started).as_secs_f64();
        let p = self.progress() as f64;
        let remaining = match self.phase {
            // the reading so far says how fast this machine goes on this recording
            "read" if p > 0.02 => Some(elapsed * (1.0 - p) / p),
            "positions" => self.read_done.map(|r| {
                let per = if self.pos.0 > 0 { r.elapsed().as_secs_f64() / self.pos.0 as f64 } else { 6.0 };
                per * (self.pos.1.saturating_sub(self.pos.0)) as f64 + 3.0
            }),
            _ => None,
        };
        JobView { id: self.id.clone(), name: self.name.clone(), phase: self.phase.to_string(), progress: self.progress(), elapsed, remaining, error: self.error.clone() }
    }
}

struct Inner {
    reg: Registry,
    /// the job running or the last finished one, and the ones waiting
    job: Option<Job>,
    queue: VecDeque<(String, PathBuf)>,
    runner: bool,
    /// built reviews by (id, language): the analysis file's time and the JSON
    reviews: HashMap<(String, String), (SystemTime, Arc<Vec<u8>>)>,
    /// older analyses in data/battles: (file, modified) -> its recording's path
    old: HashMap<PathBuf, (SystemTime, String)>,
    durations_busy: bool,
    picking: bool,
}

pub struct Library {
    root: PathBuf,
    data: PathBuf,
    inner: Mutex<Inner>,
}

impl Library {
    pub fn new(root: PathBuf, data: PathBuf) -> Arc<Library> {
        let reg = std::fs::read(data.join("app").join("recordings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Arc::new(Library {
            root: absolute(root),
            data: absolute(data),
            inner: Mutex::new(Inner { reg, job: None, queue: VecDeque::new(), runner: false, reviews: HashMap::new(), old: HashMap::new(), durations_busy: false, picking: false }),
        })
    }

    fn reviews_dir(&self) -> PathBuf {
        self.data.join("reviews")
    }

    fn analysis_file(&self, id: &str) -> PathBuf {
        self.reviews_dir().join(format!("{id}.json"))
    }

    /// The folders whose videos are listed.
    pub fn folders(&self) -> Vec<PathBuf> {
        let mut v = vec![self.root.join("video")];
        if let Ok(home) = std::env::var("USERPROFILE") {
            v.push(Path::new(&home).join("Videos").join("s3_archive"));
        }
        v.into_iter().filter(|p| p.is_dir()).collect()
    }

    fn save_registry(&self, reg: &Registry) {
        let path = self.data.join("app").join("recordings.json");
        if let Ok(b) = serde_json::to_vec_pretty(reg) {
            let _ = std::fs::create_dir_all(path.parent().unwrap());
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, b).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }

    /// Every recording: (id, path).
    fn recordings(&self) -> Vec<(String, PathBuf)> {
        let mut out: Vec<(String, PathBuf)> = Vec::new();
        for dir in self.folders() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                let ok = p.extension().and_then(|x| x.to_str()).map(|x| VIDEO_EXT.contains(&x.to_ascii_lowercase().as_str())).unwrap_or(false);
                if ok && e.metadata().map(|m| m.is_file() && m.len() >= MIN_SIZE).unwrap_or(false) {
                    out.push((rec_id(&p), p));
                }
            }
        }
        let picked = self.inner.lock().map(|i| i.reg.picked.clone()).unwrap_or_default();
        for p in picked {
            let id = rec_id(&p);
            if p.is_file() && !out.iter().any(|(i, _)| *i == id) {
                out.push((id, p));
            }
        }
        out
    }

    /// The recording's file, if it is one of the listed recordings (nothing else is ever served).
    pub fn path_of(&self, id: &str) -> Option<PathBuf> {
        self.recordings().into_iter().find(|(i, _)| i == id).map(|(_, p)| p)
    }

    /// Older analyses (data/battles/*.json) by the recording they were made from.
    fn old_analyses(&self) -> Vec<(PathBuf, String)> {
        let dir = self.data.join("battles");
        let mut files: Vec<(PathBuf, SystemTime)> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().map_or(false, |x| x == "json") {
                    if let Ok(t) = e.metadata().and_then(|m| m.modified()) {
                        files.push((p, t));
                    }
                }
            }
        }
        let mut inner = self.inner.lock().unwrap();
        inner.old.retain(|p, _| files.iter().any(|(f, _)| f == p));
        let mut out = Vec::new();
        for (p, t) in files {
            let known = inner.old.get(&p).filter(|(at, _)| *at == t).map(|(_, s)| s.clone());
            let src = match known {
                Some(s) => s,
                None => {
                    let s = source_of(&p).unwrap_or_default();
                    inner.old.insert(p.clone(), (t, s.clone()));
                    s
                }
            };
            if !src.is_empty() {
                out.push((p, src));
            }
        }
        out
    }

    /// The recordings for the page's list, newest first.
    pub fn list(self: &Arc<Self>) -> Value {
        let recs = self.recordings();
        let old = self.old_analyses();
        let (durations, job, queued) = {
            let i = self.inner.lock().unwrap();
            (i.reg.durations.clone(), i.job.as_ref().map(|j| j.view()), i.queue.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>())
        };
        let mut missing = Vec::new();
        let mut rows: Vec<(String, Value)> = recs
            .iter()
            .map(|(id, p)| {
                let meta = std::fs::metadata(p).ok();
                let modified = meta.as_ref().and_then(|m| m.modified().ok()).unwrap_or(SystemTime::UNIX_EPOCH);
                let size = meta.map(|m| m.len()).unwrap_or(0);
                let new = self.analysis_file(id);
                let summary = std::fs::read(self.reviews_dir().join(format!("{id}.meta.json"))).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
                let analysis = if new.is_file() {
                    "new"
                } else if old.iter().any(|(_, s)| same_path(s, p)) {
                    "old"
                } else {
                    ""
                };
                let duration = durations.get(id).copied();
                if duration.is_none() {
                    missing.push((id.clone(), p.clone()));
                }
                // running, failed or cancelled (a finished one shows as analysed)
                let state = match &job {
                    Some(j) if j.id == *id && j.phase != "done" => Some(j.clone()),
                    _ if queued.contains(id) => Some(JobView { id: id.clone(), name: String::new(), phase: "wait".into(), progress: 0.0, elapsed: 0.0, remaining: None, error: None }),
                    _ => None,
                };
                let modified_s = modified.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                (
                    sort_key(p, modified_s),
                    json!({
                        "id": id,
                        "name": p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
                        "folder": p.parent().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
                        "size": size,
                        "modified": modified_s,
                        "duration": duration,
                        "analysis": analysis,
                        "summary": summary,
                        "job": state,
                    }),
                )
            })
            .collect();
        // newest first: by the date in the name (an archive's file date is when it was downloaded)
        rows.sort_by(|a, b| b.0.cmp(&a.0));
        if !missing.is_empty() {
            self.fill_durations(missing);
        }
        json!({ "recordings": rows.into_iter().map(|r| r.1).collect::<Vec<_>>(), "job": job, "folders": self.folders() })
    }

    /// Video lengths by ffprobe, in the background (the list shows them once known).
    fn fill_durations(self: &Arc<Self>, todo: Vec<(String, PathBuf)>) {
        {
            let mut i = self.inner.lock().unwrap();
            if i.durations_busy {
                return;
            }
            i.durations_busy = true;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            for (id, p) in todo {
                if let Ok(info) = crate::ffmpeg::probe(&p) {
                    if let Ok(mut i) = me.inner.lock() {
                        i.reg.durations.insert(id, info.duration);
                    }
                }
            }
            let mut i = me.inner.lock().unwrap();
            i.durations_busy = false;
            me.save_registry(&i.reg);
        });
    }

    /// The Windows file dialog on this PC: the chosen file becomes a recording. `title` and
    /// `filter_name` are the dialog's texts in the page's language.
    pub fn pick(self: &Arc<Self>, title: &str, filter_name: &str, all_name: &str) -> Result<Option<Value>> {
        {
            let mut i = self.inner.lock().unwrap();
            if i.picking {
                bail!("busy");
            }
            i.picking = true;
        }
        let r = open_dialog(title, filter_name, all_name, self.folders().first().map(|p| p.as_path()));
        self.inner.lock().unwrap().picking = false;
        let Some(path) = r? else { return Ok(None) };
        let id = rec_id(&path);
        let listed = self.recordings().iter().any(|(i, _)| *i == id);
        if !listed {
            let mut i = self.inner.lock().unwrap();
            i.reg.picked.push(path.clone());
            self.save_registry(&i.reg);
        }
        Ok(Some(json!({ "id": id, "name": path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default() })))
    }

    /// Queue an analysis of the recording.
    pub fn start(self: &Arc<Self>, id: &str) -> Result<()> {
        let path = self.path_of(id).ok_or_else(|| anyhow!("no such recording"))?;
        let run = {
            let mut i = self.inner.lock().unwrap();
            let running = i.job.as_ref().map_or(false, |j| j.id == id && j.finished.is_none());
            if running || i.queue.iter().any(|(q, _)| q == id) {
                return Ok(());
            }
            i.queue.push_back((id.to_string(), path));
            let start = !i.runner;
            i.runner = true;
            start
        };
        if run {
            let me = self.clone();
            std::thread::Builder::new().name("analysis-jobs".into()).spawn(move || me.run_jobs())?;
        }
        Ok(())
    }

    /// Stop a running analysis or take it off the queue.
    pub fn cancel(&self, id: &str) {
        let mut i = self.inner.lock().unwrap();
        i.queue.retain(|(q, _)| q != id);
        if let Some(j) = i.job.as_mut().filter(|j| j.id == id && j.finished.is_none()) {
            j.cancel = true;
            if let Some(c) = &j.child {
                let _ = c.lock().map(|mut c| c.kill());
            }
        }
    }

    pub fn jobs(&self) -> Value {
        let i = self.inner.lock().unwrap();
        json!({ "job": i.job.as_ref().map(|j| j.view()), "queue": i.queue.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>() })
    }

    fn run_jobs(self: Arc<Self>) {
        loop {
            let next = {
                let mut i = self.inner.lock().unwrap();
                match i.queue.pop_front() {
                    Some(n) => {
                        i.job = Some(Job::new(&n.0, &n.1));
                        Some(n)
                    }
                    None => {
                        i.runner = false;
                        None
                    }
                }
            };
            let Some((id, path)) = next else { return };
            let r = self.analyse(&id, &path);
            let mut i = self.inner.lock().unwrap();
            if let Some(j) = i.job.as_mut().filter(|j| j.id == id) {
                j.finished = Some(Instant::now());
                j.child = None;
                match r {
                    Ok(()) => j.phase = "done",
                    Err(_) if j.cancel => j.phase = "cancelled",
                    Err(e) => {
                        j.phase = "failed";
                        j.error = Some(format!("{e:#}"));
                    }
                }
            }
            i.reviews.retain(|(rid, _), _| *rid != id);
        }
    }

    fn set_job(&self, id: &str, f: impl FnOnce(&mut Job)) {
        if let Ok(mut i) = self.inner.lock() {
            if let Some(j) = i.job.as_mut().filter(|j| j.id == id) {
                f(j);
            }
        }
    }

    fn analyse(&self, id: &str, path: &Path) -> Result<()> {
        self.set_job(id, |j| j.phase = "prepare");
        let info = crate::ffmpeg::probe(path)?;
        let crop = detect_game_area(path, info.width, info.height, info.duration).unwrap_or(None);
        let dir = self.reviews_dir();
        std::fs::create_dir_all(&dir)?;
        let tmp = dir.join(format!("{id}.part"));
        let exe = std::env::current_exe().context("the analyzer's own program")?;
        let mut cmd = Command::new(exe);
        cmd.arg("analyze").arg(path).arg("--out").arg(&tmp).arg("--readings");
        cmd.args(["--fps", HUD_FPS, "--text", TEXT, "--position-fps", POSITION_FPS, "--progress-every", "2"]);
        if let Some([x, y, w, h]) = crop {
            // the game's panel of a stream recording, scaled as a 1280x720 recording reads
            cmd.arg("--crop").arg(format!("{x}:{y}:{w}:{h}")).args(["--width", "1280"]);
        }
        cmd.current_dir(&self.root).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        quiet_child(&mut cmd, true);
        let mut child = cmd.spawn().context("starting the analysis")?;
        let err = child.stderr.take().unwrap();
        let child = Arc::new(Mutex::new(child));
        let cancelled = {
            let mut i = self.inner.lock().unwrap();
            match i.job.as_mut().filter(|j| j.id == id) {
                Some(j) => {
                    j.child = Some(child.clone());
                    j.phase = "read";
                    j.cancel
                }
                None => false,
            }
        };
        if cancelled {
            let _ = child.lock().map(|mut c| c.kill());
        }
        let mut tail: VecDeque<String> = VecDeque::new();
        // (every line, whatever its bytes: were the reading to stop at a line that is not UTF-8,
        // the analysis would fail at its next message, written into a pipe nobody reads)
        for line in crate::ffmpeg::lossy_lines(err) {
            self.on_line(id, &line);
            tail.push_back(line);
            if tail.len() > 12 {
                tail.pop_front();
            }
        }
        let status = loop {
            if let Some(s) = child.lock().unwrap().try_wait()? {
                break s;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        };
        if !status.success() {
            let _ = std::fs::remove_file(&tmp);
            bail!("{}", tail.into_iter().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join("\n"));
        }
        self.set_job(id, |j| j.phase = "save");
        let out = self.analysis_file(id);
        std::fs::rename(&tmp, &out)?;
        // a few numbers for the list, without reading the whole analysis again
        let bf = crate::battle::BattleFile::load(&out)?;
        let played: Vec<&crate::battle::Battle> = bf.battles.iter().filter(|b| b.t_start.is_some()).collect();
        let wins = played.iter().filter(|b| b.result == Some(crate::detectors::Outcome::Win)).count();
        let losses = played.iter().filter(|b| b.result == Some(crate::detectors::Outcome::Lose)).count();
        let meta = json!({ "battles": played.len(), "wins": wins, "losses": losses, "analysed": chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(), "crop": crop, "duration": info.duration });
        std::fs::write(dir.join(format!("{id}.meta.json")), serde_json::to_vec(&meta)?)?;
        Ok(())
    }

    /// Progress from the analysis' own messages.
    fn on_line(&self, id: &str, line: &str) {
        let l = line.trim();
        // "  42.0%  processed 1234s of 3000s  elapsed 60s"
        if let Some(p) = l.split('%').next().filter(|_| l.contains("% ") && l.contains("processed")).and_then(|p| p.trim().parse::<f32>().ok()) {
            self.set_job(id, |j| {
                j.phase = "read";
                j.read = (p / 100.0).clamp(0.0, 1.0);
            });
        } else if l.starts_with("analyzed ") && l.contains("battles in") {
            self.set_job(id, |j| {
                j.read = 1.0;
                j.read_done = Some(Instant::now());
                j.phase = "positions";
            });
        } else if let Some(rest) = l.strip_prefix("positions ").filter(|r| r.contains('/') && !r.contains("battles in")) {
            // "positions 3/14"
            let mut it = rest.split('/');
            if let (Some(a), Some(b)) = (it.next().and_then(|x| x.trim().parse().ok()), it.next().and_then(|x| x.split_whitespace().next()).and_then(|x| x.parse().ok())) {
                self.set_job(id, |j| {
                    j.phase = "positions";
                    j.pos = (a, b);
                });
            }
        } else if l.starts_with("saved ") {
            self.set_job(id, |j| j.phase = "save");
        }
    }

    /// The review of a recording (session_review) as JSON in `lang`: its analysis for the review,
    /// else an older analysis of the same video.
    pub fn review(&self, id: &str, lang: &str) -> Result<Arc<Vec<u8>>> {
        let path = self.path_of(id).ok_or_else(|| anyhow!("no such recording"))?;
        let new = self.analysis_file(id);
        let (file, kind) = if new.is_file() {
            (new, "new")
        } else {
            match self.old_analyses().into_iter().find(|(_, s)| same_path(s, &path)) {
                Some((f, _)) => (f, "old"),
                None => bail!("not analysed"),
            }
        };
        let t = std::fs::metadata(&file)?.modified()?;
        let key = (id.to_string(), lang.to_string());
        if let Some((at, body)) = self.inner.lock().unwrap().reviews.get(&key) {
            if *at == t {
                return Ok(body.clone());
            }
        }
        crate::lang::set_lang(lang);
        let bf = crate::battle::BattleFile::load(&file)?;
        let maps = crate::stagemap::StageMaps::load();
        let model = crate::evaluate::EvalModel::load();
        let players = crate::review::PlayersModel::load();
        let r = crate::session_review::build(&bf, &maps, model.as_ref(), players.as_ref());
        let meta = std::fs::read(self.reviews_dir().join(format!("{id}.meta.json"))).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        let mut v = serde_json::to_value(&r)?;
        if let Value::Object(m) = &mut v {
            m.insert("id".into(), json!(id));
            m.insert("name".into(), json!(path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()));
            m.insert("analysis".into(), json!(kind));
            m.insert("created".into(), json!(bf.created));
            m.insert("meta".into(), meta.unwrap_or(Value::Null));
        }
        let body = Arc::new(serde_json::to_vec(&v)?);
        self.inner.lock().unwrap().reviews.insert(key, (t, body.clone()));
        Ok(body)
    }
}

/// The recording's date for the list's order: "YYYYMMDD" from a name like "2026_01_08 ..." or
/// "2025.09.14 ...", else the file's own date; the name after it.
fn sort_key(p: &Path, modified: u64) -> String {
    let name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let b = name.as_bytes();
    let digits = |r: std::ops::Range<usize>| b.get(r.clone()).map_or(false, |x| x.iter().all(|c| c.is_ascii_digit()));
    let sep = |i: usize| b.get(i).map_or(false, |c| matches!(c, b'_' | b'.' | b'-'));
    let date = if digits(0..4) && sep(4) && digits(5..7) && sep(7) && digits(8..10) {
        format!("{}{}{}", &name[0..4], &name[5..7], &name[8..10])
    } else {
        chrono::DateTime::from_timestamp(modified as i64, 0).map(|d| d.format("%Y%m%d").to_string()).unwrap_or_default()
    };
    format!("{date} {name}")
}

/// The "source" of an analysis file (the recording it was made from), read from its first bytes.
fn source_of(path: &Path) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; 8192];
    let n = f.read(&mut buf).ok()?;
    let head = String::from_utf8_lossy(&buf[..n]);
    let i = head.find("\"source\"")?;
    let rest = head[i + 8..].trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut end = None;
    let mut esc = false;
    for (k, c) in rest.char_indices() {
        if esc {
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == '"' {
            end = Some(k);
            break;
        }
    }
    serde_json::from_str::<String>(&format!("\"{}\"", &rest[..end?])).ok()
}

// ------------------------------------------------------------------ the file dialog

fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            if k <= c.len() {
                s.push(A[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// `s` as the inside of a single-quoted PowerShell string. PowerShell ends such a string at any of
/// five apostrophes, the plain one (U+0027) and the typographic U+2018, U+2019, U+201A and U+201B,
/// and takes two of one in a row as that character: each is written twice. (A folder named
/// 「O’Brien」 in the path the dialog opens in used to end the string, and the script with it.)
fn ps_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        out.push(c);
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            out.push(c);
        }
    }
    out
}

/// The Windows "open" dialog (on top of the other windows), through PowerShell's forms: the chosen
/// file, or None when cancelled.
fn open_dialog(title: &str, filter_name: &str, all_name: &str, dir: Option<&Path>) -> Result<Option<PathBuf>> {
    let q = |s: &str| ps_text(s).replace('|', " ");
    let exts = VIDEO_EXT.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";");
    let script = format!(
        "Add-Type -AssemblyName System.Windows.Forms\n\
         [Console]::OutputEncoding = [System.Text.Encoding]::UTF8\n\
         $o = New-Object System.Windows.Forms.Form\n\
         $o.TopMost = $true\n\
         $o.ShowInTaskbar = $false\n\
         $d = New-Object System.Windows.Forms.OpenFileDialog\n\
         $d.Title = '{}'\n\
         $d.Filter = '{}|{exts}|{}|*.*'\n\
         $d.InitialDirectory = '{}'\n\
         if ($d.ShowDialog($o) -eq [System.Windows.Forms.DialogResult]::OK) {{ [Console]::Out.Write($d.FileName) }}\n\
         $o.Dispose()\n",
        q(title),
        q(filter_name),
        q(all_name),
        q(&dir.map(|d| d.to_string_lossy().to_string()).unwrap_or_default())
    );
    let utf16: Vec<u8> = script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-STA", "-ExecutionPolicy", "Bypass", "-EncodedCommand"]).arg(base64(&utf16));
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    quiet_child(&mut cmd, false);
    let out = cmd.output().context("opening the file dialog")?;
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if path.is_empty() {
        return Ok(None);
    }
    let p = PathBuf::from(path);
    if !p.is_file() {
        bail!("{} is not a file", p.display());
    }
    Ok(Some(p))
}

// ------------------------------------------------------------------ where the game is in the picture

/// Grey frames (w x h) at `times` of a video, through ffmpeg (a seek per frame).
fn grey_frames(path: &Path, times: &[f64], w: usize, h: usize, crop: Option<[usize; 4]>) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for &t in times {
        let vf = match crop {
            Some([x, y, cw, ch]) => format!("crop={cw}:{ch}:{x}:{y},scale={w}:{h}:flags=area,format=gray"),
            None => format!("scale={w}:{h}:flags=area,format=gray"),
        };
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-v", "error", "-ss", &format!("{t:.2}"), "-i"]).arg(path).args(["-frames:v", "1", "-vf", &vf, "-f", "rawvideo", "-"]);
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        quiet_child(&mut cmd, false);
        if let Ok(o) = cmd.output() {
            if o.stdout.len() == w * h {
                out.push(o.stdout);
            }
        }
    }
    out
}

/// The game's rectangle (x, y, w, h in video pixels) when the recording shows it in a part of the
/// picture (a recording of the stream page), None when the game fills the frame (`gamearea`).
pub fn detect_game_area(path: &Path, vw: usize, vh: usize, duration: f64) -> Result<Option<[usize; 4]>> {
    use crate::gamearea::{self, FULL_FROM, FULL_TO, SMALL_H, SMALL_W};
    if vw < 320 || vh < 180 || duration < 30.0 {
        return Ok(None);
    }
    let times = gamearea::sample_times(duration);
    let small = grey_frames(path, &times, SMALL_W, SMALL_H, None);
    // (the full-size frames are only fetched for a recording whose game does not fill the frame)
    if gamearea::detect(&small, &[], vw, vh).is_none() {
        return Ok(None);
    }
    let full = grey_frames(path, &times[FULL_FROM..FULL_TO], vw, vh, None);
    Ok(gamearea::detect(&small, &full, vw, vh))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_ignore_case_and_slashes() {
        assert_eq!(rec_id(Path::new("V:/projects/s3_analyzer/video/A.mp4")), rec_id(Path::new("v:\\projects\\s3_analyzer\\video\\a.MP4")));
        assert_ne!(rec_id(Path::new("V:/a.mp4")), rec_id(Path::new("V:/b.mp4")));
        assert_eq!(rec_id(Path::new(r"\\?\V:\a.mp4")), rec_id(Path::new(r"V:\a.mp4")));
        assert!(same_path(r"V:\video\x.mp4", Path::new(r"\\?\v:/video/X.MP4")));
        assert_eq!(rec_id(Path::new("x")).len(), 16);
    }

    #[test]
    fn base64_as_powershell_wants_it() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn the_dialogs_script_takes_every_apostrophe() {
        assert_eq!(ps_text(r"V:\projects\s3_analyzer\video"), r"V:\projects\s3_analyzer\video");
        assert_eq!(ps_text("it's"), "it''s");
        // the typographic ones end a PowerShell string as the plain one does: a profile folder
        // named 「O’Brien」
        assert_eq!(ps_text("C:\\Users\\O\u{2019}Brien\\Videos"), "C:\\Users\\O\u{2019}\u{2019}Brien\\Videos");
        assert_eq!(ps_text("\u{2018}a\u{201a}b\u{201b}"), "\u{2018}\u{2018}a\u{201a}\u{201a}b\u{201b}\u{201b}");
        // (anything else is text between single quotes)
        assert_eq!(ps_text("a \"b\" $c `d \u{201c}e\u{201d}"), "a \"b\" $c `d \u{201c}e\u{201d}");
    }

    #[test]
    fn list_order_by_the_date_in_the_name() {
        assert_eq!(&sort_key(Path::new("V:/v/2025.09.14 a.mp4"), 0)[..8], "20250914");
        assert_eq!(&sort_key(Path::new("V:/v/2026_01_08 b.mp4"), 0)[..8], "20260108");
        assert_eq!(&sort_key(Path::new("V:/v/clip.mp4"), 1_762_000_000)[..8], "20251101");
        assert!(sort_key(Path::new("2026_01_08 b.mp4"), 0) > sort_key(Path::new("2025.12.30 a.mp4"), 0));
    }

    /// `S3_CROP_PROBE="<video>;<video>" cargo test --release --lib crop_probe -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn crop_probe() {
        let Ok(list) = std::env::var("S3_CROP_PROBE") else { return };
        for v in list.split(';').filter(|s| !s.is_empty()) {
            let info = crate::ffmpeg::probe(Path::new(v)).unwrap();
            let t = Instant::now();
            let c = detect_game_area(Path::new(v), info.width, info.height, info.duration).unwrap();
            println!("{v}: {}x{} -> {c:?} ({:.1} s)", info.width, info.height, t.elapsed().as_secs_f64());
        }
    }

    #[test]
    fn source_from_the_first_bytes() {
        let dir = std::env::temp_dir().join(format!("s3_lib_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.json");
        std::fs::write(&p, "{\n  \"version\": \"0.2.0\",\n  \"source\": \"V:\\\\video\\\\x \\\"y\\\".mp4\",\n  \"battles\": []\n}").unwrap();
        assert_eq!(source_of(&p).as_deref(), Some("V:\\video\\x \"y\".mp4"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
