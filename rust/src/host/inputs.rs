//! The capture devices `s3 live` can read (DirectShow, listed by ffmpeg) and which one it reads.
//! A virtual camera (OBS Virtual Camera and the like: a program's output) is never chosen by
//! itself; capture cards come first. What a name says it is comes from the pages' own list
//! (`web/app/inputs.json`), so the browser and `s3 live` choose alike. The device chosen on the
//! live page is kept for the next start (`data/app/live_input.json`).

use anyhow::{Context, Result};
use serde::Serialize;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// A picture device: its DirectShow name, what the name says it is ("virtual", "camera",
/// "capture" or ""), and its rank (capture 3, not known 2, camera 1, virtual 0).
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Device {
    pub name: String,
    pub kind: &'static str,
    pub rank: u8,
}

struct Kinds {
    virt: Vec<String>,
    camera: Vec<String>,
    capture: Vec<String>,
}

fn kinds() -> &'static Kinds {
    static K: OnceLock<Kinds> = OnceLock::new();
    K.get_or_init(|| {
        let v: serde_json::Value = serde_json::from_str(include_str!("../../web/app/inputs.json")).unwrap_or_default();
        let list = |k: &str| v[k].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_lowercase)).collect()).unwrap_or_default();
        Kinds { virt: list("virtual"), camera: list("camera"), capture: list("capture") }
    })
}

/// What a device's name says it is: "virtual", "camera", "capture" or "" (not known).
pub fn kind_of(name: &str) -> &'static str {
    let n = name.to_lowercase();
    let k = kinds();
    for (kind, words) in [("virtual", &k.virt), ("camera", &k.camera), ("capture", &k.capture)] {
        if words.iter().any(|w| n.contains(w.as_str())) {
            return kind;
        }
    }
    ""
}

pub fn rank_of(kind: &str) -> u8 {
    match kind {
        "capture" => 3,
        "camera" => 1,
        "virtual" => 0,
        _ => 2,
    }
}

pub fn device(name: &str) -> Device {
    let kind = kind_of(name);
    Device { name: name.to_string(), kind, rank: rank_of(kind) }
}

/// The video and audio device names in ffmpeg's `-list_devices true -f dshow -i dummy` output
/// (the newer form, `"name" (video)`, and the older one under "DirectShow video devices").
pub fn parse_list(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut video, mut audio) = (Vec::new(), Vec::new());
    let mut section = "";
    for line in text.lines() {
        if line.contains("DirectShow video devices") {
            section = "video";
            continue;
        }
        if line.contains("DirectShow audio devices") {
            section = "audio";
            continue;
        }
        if line.contains("Alternative name") {
            continue;
        }
        let Some(a) = line.find('"') else { continue };
        let Some(b) = line[a + 1..].find('"') else { continue };
        let name = line[a + 1..a + 1 + b].to_string();
        let rest = &line[a + 1 + b + 1..];
        let kind = if rest.contains("(video") || rest.contains(", video)") {
            "video"
        } else if rest.contains("(audio") {
            "audio"
        } else if rest.contains("(none)") {
            continue;
        } else {
            section
        };
        let list = match kind {
            "video" => &mut video,
            "audio" => &mut audio,
            _ => continue,
        };
        if !name.is_empty() && !list.contains(&name) {
            list.push(name);
        }
    }
    (video, audio)
}

/// The picture devices ffmpeg sees now, best first (ties in ffmpeg's order), and the sound ones.
pub fn list() -> Result<(Vec<Device>, Vec<String>)> {
    let out = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"])
        .output()
        .context("ffmpeg not found on PATH")?;
    let (video, audio) = parse_list(&String::from_utf8_lossy(&out.stderr));
    Ok((ranked(&video), audio))
}

pub fn ranked(names: &[String]) -> Vec<Device> {
    let mut v: Vec<Device> = names.iter().map(|n| device(n)).collect();
    v.sort_by(|a, b| b.rank.cmp(&a.rank));
    v
}

/// The device to read when none was named: the best capture card or device whose name says
/// nothing (never a webcam, never a virtual camera).
pub fn choose(devices: &[Device]) -> Option<&Device> {
    // (the first of the best: ffmpeg's order among equals)
    let mut best: Option<&Device> = None;
    for d in devices.iter().filter(|d| d.rank >= 2) {
        if best.map_or(true, |b| d.rank > b.rank) {
            best = Some(d);
        }
    }
    best
}

fn saved_file() -> std::path::PathBuf {
    crate::config::data_dir().join("app").join("live_input.json")
}

/// The device chosen on the live page last time.
pub fn saved() -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(saved_file()).ok()?).ok()?;
    v["video"].as_str().map(str::to_string).filter(|s| !s.is_empty())
}

pub fn save(name: &str) -> Result<()> {
    let f = saved_file();
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&f, serde_json::json!({ "video": name }).to_string())?;
    Ok(())
}

/// What `s3 live` reads and why, shared with its pages (`api/input`): the capture loop opens
/// `source` and opens it again when the page chose another device (`changed`).
#[derive(Default)]
pub struct LiveInput {
    /// what is read: "video=<name>", a file or an address; none: nothing chosen yet
    pub source: Option<String>,
    /// why: "given" (--source), "saved" (chosen on the page before), "auto" (found), "page"
    /// (chosen on the page now), "none" (nothing to read)
    pub how: &'static str,
    pub devices: Vec<Device>,
    pub audio: Vec<String>,
    pub listed: Option<Instant>,
    /// a request of the pages is listing the devices now (`refresh_shared`: one ffmpeg at a time)
    pub listing: bool,
    /// why the devices could not be listed
    pub error: Option<String>,
    pub changed: bool,
    /// the page's 「試合終了」 (`POST api/end_battle`): asked, and the capture loop's answer once it
    /// has closed the open battle (true) or found none open (false)
    pub end_asked: bool,
    pub end_answer: Option<bool>,
}

pub type SharedInput = Arc<Mutex<LiveInput>>;

/// The pages get the devices listed again once the list is 20 s old, or 2 s old when a page asks
/// for a new one (`force`), however often they ask.
const LIST_KEPT: Duration = Duration::from_secs(20);
const LIST_FLOOR: Duration = Duration::from_secs(2);
/// A request waits this long at most for the listing another request started.
const LIST_WAIT: Duration = Duration::from_secs(5);

/// Whether the devices are listed again for a request: a list `age` old (none: never listed).
fn listing_due(force: bool, age: Option<Duration>, floor: Duration) -> bool {
    age.map_or(true, |a| a >= if force { floor } else { LIST_KEPT.max(floor) })
}

/// List the devices again for the pages (at most every 20 s, every 2 s when `force`), without
/// holding the lock while ffmpeg runs (the capture loop looks at it between frames). One request
/// lists at a time: the others wait for it and take its list.
pub fn refresh_shared(ctl: &SharedInput, force: bool) {
    refresh_with(ctl, force, LIST_FLOOR, list);
}

fn refresh_with(ctl: &SharedInput, force: bool, floor: Duration, lister: impl FnOnce() -> Result<(Vec<Device>, Vec<String>)>) {
    let asked = Instant::now();
    loop {
        {
            let Ok(mut i) = ctl.lock() else { return };
            if !i.listing {
                if !listing_due(force, i.listed.map(|t| t.elapsed()), floor) {
                    return;
                }
                i.listing = true;
                break;
            }
        }
        // (a listing that does not end: the request is answered with the list there is)
        if asked.elapsed() >= LIST_WAIT {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let r = lister();
    if let Ok(mut i) = ctl.lock() {
        match r {
            Ok((v, a)) => {
                i.devices = v;
                i.audio = a;
                i.error = None;
            }
            Err(e) => i.error = Some(format!("{e:#}")),
        }
        i.listed = Some(Instant::now());
        i.listing = false;
    }
}

/// The page's 「試合終了」 (`POST api/end_battle`): the capture loop is asked to close the open
/// battle (`take_end`, between frames and while it waits for its input) and its answer waited for:
/// a battle was ended (true), none was open (false), or the loop did not answer within `wait`.
pub fn ask_end(ctl: &SharedInput, wait: Duration) -> Option<bool> {
    {
        let mut i = ctl.lock().ok()?;
        i.end_asked = true;
        i.end_answer = None;
    }
    let asked = Instant::now();
    while asked.elapsed() < wait {
        if let Some(a) = ctl.lock().ok().and_then(|mut i| i.end_answer.take()) {
            return Some(a);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    // (not taken up in time: the request goes, not to close a later battle)
    if let Ok(mut i) = ctl.lock() {
        i.end_asked = false;
    }
    None
}

/// The capture loop's side of `ask_end`: whether the page asked for the battle's end (the request
/// is taken; `answer_end` tells what came of it).
pub fn take_end(ctl: &SharedInput) -> bool {
    ctl.lock().map_or(false, |mut i| std::mem::take(&mut i.end_asked))
}

pub fn answer_end(ctl: &SharedInput, ended: bool) {
    if let Ok(mut i) = ctl.lock() {
        i.end_answer = Some(ended);
    }
}

/// The device the page chose (`POST api/input`): read from now on, and next time.
pub fn choose_on_page(ctl: &SharedInput, name: &str) -> Result<(), String> {
    refresh_shared(ctl, true);
    let mut i = ctl.lock().map_err(|_| "busy".to_string())?;
    if !i.devices.iter().any(|d| d.name == name) {
        return Err(format!("no video device named {name:?}"));
    }
    i.source = Some(format!("video={name}"));
    i.how = "page";
    i.changed = true;
    drop(i);
    if let Err(e) = save(name) {
        eprintln!("選んだ入力を覚えられません: {e:#}");
    }
    Ok(())
}

impl LiveInput {
    /// The device's name when a device is read (not a file or a stream).
    pub fn name(&self) -> Option<&str> {
        self.source.as_deref().and_then(|s| s.strip_prefix("video="))
    }

    /// List the devices again (at most every few seconds unless `force`).
    pub fn refresh(&mut self, force: bool) {
        if !force && self.listed.map_or(false, |t| t.elapsed().as_secs() < 20) {
            return;
        }
        match list() {
            Ok((v, a)) => {
                self.devices = v;
                self.audio = a;
                self.error = None;
            }
            Err(e) => self.error = Some(format!("{e:#}")),
        }
        self.listed = Some(Instant::now());
    }

    /// What the page is told (`GET api/input`).
    pub fn json(&self) -> serde_json::Value {
        let file = self.source.as_deref().map_or(false, |s| !s.starts_with("video="));
        serde_json::json!({
            "source": self.source,
            "name": self.name().map(str::to_string).or_else(|| if file { self.source.clone() } else { None }),
            "kind": self.name().map(kind_of),
            "how": self.how,
            "file": file,
            "devices": self.devices,
            "audio": self.audio,
            "error": self.error,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_are_read_from_both_list_forms() {
        let new = r#"[dshow @ 0000012] "Live Gamer EXTREME 3" (video)
[dshow @ 0000012]   Alternative name "@device_pnp_\\?\usb#vid_07ca"
[dshow @ 0000012] "OBS Virtual Camera" (video)
[dshow @ 0000012]   Alternative name "@device_sw_{860BB310}"
[dshow @ 0000012] "HDMI/Line In (Live Gamer EXTREME 3)" (audio)
[dshow @ 0000012] "Something" (none)
dummy: Immediate exit requested"#;
        let (v, a) = parse_list(new);
        assert_eq!(v, vec!["Live Gamer EXTREME 3", "OBS Virtual Camera"]);
        assert_eq!(a, vec!["HDMI/Line In (Live Gamer EXTREME 3)"]);
        let old = "[dshow @ 01] DirectShow video devices (some may be both video and audio devices)\n[dshow @ 01]  \"USB Video\"\n[dshow @ 01]     Alternative name \"@device_pnp\"\n[dshow @ 01] DirectShow audio devices\n[dshow @ 01]  \"Digital Audio Interface (USB Digital Audio)\"\n";
        let (v, a) = parse_list(old);
        assert_eq!(v, vec!["USB Video"]);
        assert_eq!(a, vec!["Digital Audio Interface (USB Digital Audio)"]);
    }

    #[test]
    fn a_capture_card_is_chosen_never_a_virtual_camera_or_a_webcam() {
        assert_eq!(kind_of("OBS Virtual Camera"), "virtual");
        assert_eq!(kind_of("Live Gamer EXTREME 3"), "capture");
        assert_eq!(kind_of("Elgato Game Capture HD60 S"), "capture");
        assert_eq!(kind_of("Elgato Virtual Camera"), "virtual");
        assert_eq!(kind_of("HD Pro Webcam C920"), "camera");
        assert_eq!(kind_of("USB2.0 HD UVC WebCam"), "camera");
        assert_eq!(kind_of("Some Box"), "");
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let d = ranked(&names(&["OBS Virtual Camera", "Integrated Camera", "Live Gamer EXTREME 3"]));
        assert_eq!(choose(&d).map(|x| x.name.as_str()), Some("Live Gamer EXTREME 3"));
        assert_eq!(d[0].name, "Live Gamer EXTREME 3");
        let d = ranked(&names(&["OBS Virtual Camera", "Integrated Camera"]));
        assert_eq!(choose(&d), None);
        let d = ranked(&names(&["OBS Virtual Camera", "Some Box"]));
        assert_eq!(choose(&d).map(|x| x.name.as_str()), Some("Some Box"));
    }

    #[test]
    fn a_list_is_made_again_only_once_it_is_old_enough() {
        let s = Duration::from_secs_f64;
        // never listed: listed for whoever asks
        assert!(listing_due(false, None, LIST_FLOOR));
        assert!(listing_due(true, None, LIST_FLOOR));
        // asked for anew by a page: not within two seconds of the last list
        assert!(!listing_due(true, Some(s(0.0)), LIST_FLOOR));
        assert!(!listing_due(true, Some(s(1.9)), LIST_FLOOR));
        assert!(listing_due(true, Some(s(2.0)), LIST_FLOOR));
        // otherwise a list is kept twenty seconds
        assert!(!listing_due(false, Some(s(19.9)), LIST_FLOOR));
        assert!(listing_due(false, Some(s(20.0)), LIST_FLOOR));
    }

    #[test]
    fn one_request_lists_the_devices_at_a_time() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        // (a floor of an hour: what is counted here does not depend on how fast the test runs)
        let floor = Duration::from_secs(3600);
        let ctl: SharedInput = Arc::default();
        let runs = Arc::new(AtomicUsize::new(0));
        let lister = |runs: &Arc<AtomicUsize>| {
            let runs = runs.clone();
            move || {
                runs.fetch_add(1, Ordering::SeqCst);
                Ok((vec![device("Live Gamer EXTREME 3")], vec!["Line In".to_string()]))
            }
        };
        refresh_with(&ctl, true, floor, lister(&runs));
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        assert_eq!(ctl.lock().unwrap().devices.len(), 1);
        assert!(!ctl.lock().unwrap().listing && ctl.lock().unwrap().listed.is_some());
        // asked again at once, however often: the list there is, no ffmpeg
        for _ in 0..5 {
            refresh_with(&ctl, true, floor, lister(&runs));
        }
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        // while another request lists, this one waits for it and takes its list
        {
            let mut i = ctl.lock().unwrap();
            i.listing = true;
            i.devices.clear();
        }
        let waiting = {
            let (ctl, runs) = (ctl.clone(), runs.clone());
            std::thread::spawn(move || {
                refresh_with(&ctl, true, floor, lister(&runs));
                let n = ctl.lock().unwrap().devices.len();
                n
            })
        };
        std::thread::sleep(Duration::from_millis(120));
        {
            let mut i = ctl.lock().unwrap();
            i.devices = vec![device("USB Video"), device("Live Gamer EXTREME 3")];
            i.listed = Some(Instant::now());
            i.listing = false;
        }
        assert_eq!(waiting.join().unwrap(), 2);
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }
}
