//! An optional local host of the browser app (`rust/web/app/`). The app is a static site that
//! needs no server (`s3 site build`, see `site`); this serves the same pages straight from the
//! project folder and adds what only a program on this PC can do: a relay between the app's pages in
//! different browsers (the OBS browser source and a normal browser share no storage), the stream
//! layout kept in a file, and the faster native reading of recordings on this PC. The pages ask
//! `api/host` whether those are there and work without them.
//!
//! Files: the data files the pages read (`site::is_site_data`: glyph fonts, icons, stage drawings,
//! stage 3D models, the networks, the HUD and evaluation models; listed in `data/manifest.json`,
//! made on request) and the win/loss analysis `s3 stats insights` made; never cookies, battles,
//! logs or the tables the analysis is made from.
//!
//! Relay (`/api/...`): the page that captures (usually the OBS browser source, `stream.html`) posts
//! its live dashboard state, a small snapshot of the game and every finished battle; other pages (the
//! stream layout editor, a dashboard on a second screen) read them. The capturing page's battles are
//! also written to `data/battles/browser_<start>.json` (the same file `s3 analyze` writes), and the
//! stream layout is kept in `data/app/stream_layout.json`.
//!
//! `s3 live --http` serves the same pages (`serve_live`): its own analysis stands in the relay as the
//! capturing page's, so the live page shows it; nothing can be posted over it.
//!
//! Recordings (`/api/recordings...`, the review page): the list of recordings, the Windows file
//! dialog for another one, an analysis of one (`s3 analyze` run here, see `library`), its review,
//! and the video itself (only listed recordings, streamed by byte range).

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use crate::library::Library;

/// Data files the pages may fetch from this host beyond the site's own (`site::is_site_data`): the
/// win/loss analysis made here (`s3 stats insights`; not the tables it is made from).
const DATA_FILES: &[&str] = &["statink/insights.json"];

/// Largest bodies the relay takes.
const MAX_STATE: usize = 16 << 20;
const MAX_FRAME: usize = 4 << 20;
const MAX_LAYOUT: usize = 1 << 20;
const MAX_BATTLES: usize = 128 << 20;

/// A page that read the relay within this long still watches it.
const WATCH: Duration = Duration::from_secs(10);

fn mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("json") => "application/json; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("onnx" | "bin" | "f32") => "application/octet-stream",
        Some("mp4" | "m4v") => "video/mp4",
        Some("mkv") => "video/x-matroska",
        Some("webm") => "video/webm",
        Some("mov") => "video/quicktime",
        Some("ts") => "video/mp2t",
        Some("flv") => "video/x-flv",
        _ => "application/octet-stream",
    }
}

/// `rel` as a path under `root`, refusing anything that climbs out (`..`, absolute, drive).
fn under(root: &Path, rel: &str) -> Option<PathBuf> {
    let p = Path::new(rel);
    if p.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    Some(root.join(p))
}

fn decode_url(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Where a request path is served from, if anywhere.
pub fn resolve(app: &Path, data: &Path, url_path: &str) -> Option<PathBuf> {
    let path = decode_url(url_path.split('?').next().unwrap_or("/"));
    let rel = path.trim_start_matches('/');
    if let Some(d) = rel.strip_prefix("data/") {
        if !crate::site::is_site_data(d) && !DATA_FILES.contains(&d) {
            return None;
        }
        return under(data, d);
    }
    let rel = if rel.is_empty() { "index.html" } else { rel };
    under(app, rel)
}

/// `bytes=a-b` / `bytes=a-` of a Range header, clamped to a file of `len` bytes.
fn byte_range(h: &str, len: u64) -> Option<(u64, u64)> {
    let r = h.trim().strip_prefix("bytes=")?.split(',').next()?.trim();
    let (a, b) = r.split_once('-')?;
    let (start, end) = if a.is_empty() {
        // the last b bytes
        let n: u64 = b.parse().ok()?;
        (len.saturating_sub(n), len.checked_sub(1)?)
    } else {
        let start: u64 = a.parse().ok()?;
        let end = if b.is_empty() { len.checked_sub(1)? } else { b.parse::<u64>().ok()?.min(len.checked_sub(1)?) };
        (start, end)
    };
    (start <= end && end < len).then_some((start, end))
}

fn header(k: &str, v: &str) -> tiny_http::Header {
    tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).expect("valid header")
}

fn header_value(req: &tiny_http::Request, name: &'static str) -> Option<String> {
    req.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str().to_string())
}

/// The host name of a Host header value ("127.0.0.1:8765" -> "127.0.0.1", "[::1]:8765" -> "::1").
fn host_name(host: &str) -> &str {
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split(']').next().unwrap_or("");
    }
    host.rsplit_once(':').map(|(n, _)| n).unwrap_or(host)
}

/// Requests must name this machine by address or as localhost: a web site that points its own
/// name at 127.0.0.1 (DNS rebinding) is refused.
fn host_ok(host: Option<&str>) -> bool {
    match host {
        None => true,
        Some(h) => {
            let n = host_name(h);
            n.eq_ignore_ascii_case("localhost") || n.parse::<std::net::IpAddr>().is_ok()
        }
    }
}

/// A write must come from one of the app's own pages (or from a program, which sends no Origin).
fn same_origin(origin: Option<&str>, host: Option<&str>) -> bool {
    match (origin, host) {
        (None, _) => true,
        (Some(o), Some(h)) => o.strip_prefix("http://").map(|o| o.eq_ignore_ascii_case(h)).unwrap_or(false),
        (Some(_), None) => false,
    }
}

/// Whether a request for `path` may be answered, by where the browser says it comes from
/// (`Sec-Fetch-Site`). What this host does and knows (`/api/...`: the devices, the recordings, the
/// snapshot of the game) is for the app's own pages ("same-origin"), an address typed or kept as
/// a bookmark ("none") and programs (no such header; a browser too old to send it): a page of
/// another web site ("cross-site") or of another port of this machine ("same-site") is refused,
/// whatever it asks with. The pages themselves are files anyone may fetch.
fn site_ok(path: &str, fetch_site: Option<&str>) -> bool {
    if !path.starts_with("/api/") {
        return true;
    }
    match fetch_site.map(str::trim) {
        None => true,
        Some(s) => s.eq_ignore_ascii_case("same-origin") || s.eq_ignore_ascii_case("none"),
    }
}

fn content_type_is(req: &tiny_http::Request, want: &str) -> bool {
    header_value(req, "Content-Type").map(|v| v.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case(want)).unwrap_or(false)
}

fn read_body(req: &mut tiny_http::Request, limit: usize) -> Option<Vec<u8>> {
    if req.body_length().map(|n| n > limit).unwrap_or(false) {
        return None;
    }
    let mut buf = Vec::new();
    req.as_reader().take(limit as u64 + 1).read_to_end(&mut buf).ok()?;
    (buf.len() <= limit).then_some(buf)
}

/// A session key from the page ("2026-11-10T21:04:05.123Z") as a file name part ("20261110_210405").
fn session_stem(key: &str) -> Option<String> {
    let digits: String = key.chars().filter(|c| c.is_ascii_digit()).take(14).collect();
    (digits.len() == 14).then(|| format!("{}_{}", &digits[..8], &digits[8..]))
}

struct Blob {
    at: Instant,
    body: Arc<Vec<u8>>,
}

/// What the capturing page shares with the app's other pages.
struct Relay {
    live: Mutex<Option<Blob>>,
    frame: Mutex<Option<Blob>>,
    /// finished battles' review data by battle index
    details: Mutex<BTreeMap<usize, Arc<Vec<u8>>>>,
    /// the latest analysis file of the session (`s3 analyze` format)
    battles: Mutex<Option<Arc<Vec<u8>>>>,
    /// when another page last read the live state / the snapshot
    live_read: Mutex<Option<Instant>>,
    frame_read: Mutex<Option<Instant>>,
    data: PathBuf,
    /// one writer of the layout file at a time
    layout_lock: Mutex<()>,
    /// `s3 live`: the state of its own analysis is what the relay gives out
    native: Option<crate::web::Shared>,
    /// `s3 live`: what it reads, and the devices the page can choose instead (`api/input`)
    input: Option<crate::inputs::SharedInput>,
}

impl Relay {
    fn new(data: PathBuf) -> Self {
        Relay {
            live: Mutex::new(None),
            frame: Mutex::new(None),
            details: Mutex::new(BTreeMap::new()),
            battles: Mutex::new(None),
            live_read: Mutex::new(None),
            frame_read: Mutex::new(None),
            data,
            layout_lock: Mutex::new(()),
            native: None,
            input: None,
        }
    }

    fn layout_file(&self) -> PathBuf {
        self.data.join("app").join("stream_layout.json")
    }
}

fn watched(at: &Mutex<Option<Instant>>) -> bool {
    at.lock().ok().and_then(|t| *t).map(|t| t.elapsed() < WATCH).unwrap_or(false)
}

fn touch(at: &Mutex<Option<Instant>>) {
    if let Ok(mut t) = at.lock() {
        *t = Some(Instant::now());
    }
}

/// Write `bytes` to `path` through a temporary file (a reader never sees half a file).
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

type Resp = tiny_http::Response<std::io::Cursor<Vec<u8>>>;

/// The body of a write that must come as `content_type` (else 415 with `refusal`) and in at most
/// `limit` bytes (else 413).
fn write_body(req: &mut tiny_http::Request, content_type: &str, refusal: &str, limit: usize) -> Result<Vec<u8>, Resp> {
    if !content_type_is(req, content_type) {
        return Err(text_resp(415, refusal));
    }
    read_body(req, limit).ok_or_else(|| text_resp(413, "too large"))
}

fn json_resp(status: u16, body: impl Into<Vec<u8>>) -> Resp {
    tiny_http::Response::from_data(body.into())
        .with_status_code(status)
        .with_header(header("Content-Type", "application/json; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"))
}

fn text_resp(status: u16, msg: &str) -> Resp {
    tiny_http::Response::from_data(msg.as_bytes().to_vec())
        .with_status_code(status)
        .with_header(header("Content-Type", "text/plain; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"))
}

fn blob_resp(b: &Blob, mime: &str) -> Resp {
    tiny_http::Response::from_data(b.body.as_ref().clone())
        .with_header(header("Content-Type", mime))
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("X-Age-Ms", &b.at.elapsed().as_millis().to_string()))
}

/// A query parameter's value.
fn param(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|kv| kv.strip_prefix(name).and_then(|v| v.strip_prefix('='))).map(decode_url)
}

/// `/api/recordings/<id>/<what>`: (id, what). An id is 16 hex digits.
fn recording_route(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix("/api/recordings/")?;
    let (id, what) = rest.split_once('/')?;
    (id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())).then_some((id, what))
}

/// The recordings, their analyses and the review (`library`).
fn recordings_api(method: &tiny_http::Method, path: &str, query: &str, lib: &Arc<Library>) -> Option<Resp> {
    use tiny_http::Method::{Get, Post};
    let lang = param(query, "lang").filter(|l| l.len() <= 8 && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')).unwrap_or_else(|| "ja".into());
    let r = match (method, path) {
        (Get, "/api/recordings") => json_resp(200, lib.list().to_string()),
        (Get, "/api/jobs") => json_resp(200, lib.jobs().to_string()),
        (Post, "/api/recordings/pick") => {
            crate::lang::set_lang(&lang);
            let tr = |id: &str| crate::lang::t(id, &[]);
            match lib.pick(&tr("rv.pick.title"), &tr("rv.pick.videos"), &tr("rv.pick.all")) {
                Ok(Some(v)) => json_resp(200, v.to_string()),
                Ok(None) => json_resp(200, "{}"),
                Err(e) if e.to_string() == "busy" => text_resp(409, "a file dialog is already open"),
                Err(e) => text_resp(500, &format!("{e:#}")),
            }
        }
        _ => {
            let (id, what) = recording_route(path)?;
            match (method, what) {
                (Post, "analyze") => match lib.start(id) {
                    Ok(()) => json_resp(200, lib.jobs().to_string()),
                    Err(e) => text_resp(404, &format!("{e:#}")),
                },
                (Post, "cancel") => {
                    lib.cancel(id);
                    json_resp(200, lib.jobs().to_string())
                }
                (Get, "review") => match lib.review(id, &lang) {
                    Ok(b) => json_resp(200, b.as_ref().clone()),
                    Err(e) => text_resp(404, &format!("{e:#}")),
                },
                _ => return None,
            }
        }
    };
    Some(r)
}

/// The relay's answer to one `/api/...` request.
fn api(req: &mut tiny_http::Request, path: &str, relay: &Relay, lib: &Arc<Library>) -> Resp {
    use tiny_http::Method::{Get, Post, Put};
    let method = req.method().clone();
    let writing = matches!(method, Post | Put);
    if writing && !same_origin(header_value(req, "Origin").as_deref(), header_value(req, "Host").as_deref()) {
        return text_resp(403, "forbidden");
    }
    let url = req.url().to_string();
    let query = url.split_once('?').map(|(_, q)| q.to_string()).unwrap_or_default();
    if path.starts_with("/api/recordings") || path == "/api/jobs" {
        return recordings_api(&method, path, &query, lib).unwrap_or_else(|| text_resp(404, "not found"));
    }
    // `s3 live` analyses by itself: a page cannot put its own analysis in its place
    if relay.native.is_some() && writing && (matches!(path, "/api/live" | "/api/frame" | "/api/reset" | "/api/battles") || path.starts_with("/api/detail/")) {
        return text_resp(409, "s3 live is the one analysing here");
    }
    match (method, path) {
        // what this host adds to the static site (the pages ask once and work without it);
        // `native`: the analysis shown is `s3 live`'s own; `without`: the groups of data this host's
        // pages are to do without, as a built site's list names them (the stage drawings and the
        // positions while those are switched off; empty when the host has everything)
        (Get, "/api/host") => json_resp(
            200,
            serde_json::json!({
                "app": "s3",
                "version": env!("CARGO_PKG_VERSION"),
                "relay": true,
                "layout": true,
                "recordings": true,
                "insights": relay.data.join("statink").join("insights.json").is_file(),
                "native": relay.native.is_some(),
                "without": crate::site::off_groups().into_iter().map(|g| g.name()).collect::<Vec<_>>(),
            })
            .to_string(),
        ),
        // `s3 live`'s input: what it reads and why, the devices it sees (best first); a device
        // chosen here is read from then on (and next time)
        (Get, "/api/input") if relay.input.is_some() => {
            let ctl = relay.input.as_ref().unwrap();
            crate::inputs::refresh_shared(ctl, param(&query, "refresh").is_some());
            let body = ctl.lock().map(|i| i.json().to_string()).unwrap_or_else(|_| "{}".into());
            json_resp(200, body)
        }
        (Post, "/api/input") if relay.input.is_some() => {
            let name = read_body(req, 4096).and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).and_then(|v| v["video"].as_str().map(str::to_string));
            match name {
                Some(n) if !n.is_empty() => match crate::inputs::choose_on_page(relay.input.as_ref().unwrap(), &n) {
                    Ok(()) => json_resp(200, "{\"ok\":true}"),
                    Err(e) => text_resp(400, &e),
                },
                _ => text_resp(400, "{\"video\": name} expected"),
            }
        }
        // `s3 live`'s 「試合終了」: its open battle closed now, as an automatic end closes it
        // (asked as JSON: a form of another site cannot send that without asking first)
        (Post, "/api/end_battle") if relay.input.is_some() => match write_body(req, "application/json", "json only", 64) {
            Err(r) => r,
            Ok(_) => match crate::inputs::ask_end(relay.input.as_ref().unwrap(), Duration::from_secs(5)) {
                Some(ended) => json_resp(200, serde_json::json!({ "ended": ended }).to_string()),
                None => text_resp(503, "the analysis did not answer"),
            },
        },
        (Get, "/api/live") if relay.native.is_some() => {
            touch(&relay.live_read);
            let body = relay.native.as_ref().and_then(|st| st.lock().ok().map(|s| s.shown_json())).unwrap_or_else(|| "{}".into());
            blob_resp(&Blob { at: Instant::now(), body: Arc::new(body.into_bytes()) }, "application/json; charset=utf-8")
        }
        (Get, p) if relay.native.is_some() && p.starts_with("/api/detail/") => {
            match p.trim_start_matches("/api/detail/").parse::<usize>().ok().and_then(crate::web::battle_detail_json) {
                Some(b) => json_resp(200, b),
                None => text_resp(404, "no such battle"),
            }
        }
        (Get, "/api/live") => {
            touch(&relay.live_read);
            match relay.live.lock().ok().and_then(|l| l.as_ref().map(|b| blob_resp(b, "application/json; charset=utf-8"))) {
                Some(r) => r,
                None => text_resp(204, ""),
            }
        }
        (Post, "/api/live") => {
            let body = match write_body(req, "application/json", "json only", MAX_STATE) {
                Ok(b) => b,
                Err(r) => return r,
            };
            if serde_json::from_slice::<serde::de::IgnoredAny>(&body).is_err() {
                return text_resp(400, "not json");
            }
            if let Ok(mut l) = relay.live.lock() {
                *l = Some(Blob { at: Instant::now(), body: Arc::new(body) });
            }
            json_resp(200, format!("{{\"watched\":{}}}", watched(&relay.live_read)))
        }
        (Get, "/api/frame") => {
            touch(&relay.frame_read);
            match relay.frame.lock().ok().and_then(|l| l.as_ref().map(|b| blob_resp(b, "image/jpeg"))) {
                Some(r) => r,
                None => text_resp(204, ""),
            }
        }
        (Post, "/api/frame") => {
            let body = match write_body(req, "image/jpeg", "jpeg only", MAX_FRAME) {
                Ok(b) => b,
                Err(r) => return r,
            };
            if !body.starts_with(&[0xFF, 0xD8]) {
                return text_resp(400, "not a jpeg");
            }
            if let Ok(mut l) = relay.frame.lock() {
                *l = Some(Blob { at: Instant::now(), body: Arc::new(body) });
            }
            json_resp(200, format!("{{\"watched\":{}}}", watched(&relay.frame_read)))
        }
        (Post, "/api/reset") => {
            // a capturing page started: the previous page's live data is gone
            if let Ok(mut l) = relay.live.lock() {
                *l = None;
            }
            if let Ok(mut l) = relay.frame.lock() {
                *l = None;
            }
            if let Ok(mut d) = relay.details.lock() {
                d.clear();
            }
            if let Ok(mut b) = relay.battles.lock() {
                *b = None;
            }
            json_resp(200, "{}")
        }
        (Get, p) if p.starts_with("/api/detail/") => {
            let idx: Option<usize> = p.trim_start_matches("/api/detail/").parse().ok();
            match idx.and_then(|i| relay.details.lock().ok().and_then(|d| d.get(&i).cloned())) {
                Some(b) => json_resp(200, b.as_ref().clone()),
                None => text_resp(404, "no such battle"),
            }
        }
        (Post, p) if p.starts_with("/api/detail/") => {
            let Some(idx) = p.trim_start_matches("/api/detail/").parse::<usize>().ok() else { return text_resp(404, "no such battle") };
            let body = match write_body(req, "application/json", "json only", MAX_STATE) {
                Ok(b) => b,
                Err(r) => return r,
            };
            if serde_json::from_slice::<serde::de::IgnoredAny>(&body).is_err() {
                return text_resp(400, "not json");
            }
            if let Ok(mut d) = relay.details.lock() {
                d.insert(idx, Arc::new(body));
            }
            json_resp(200, "{}")
        }
        (Get, "/api/battles") => match relay.battles.lock().ok().and_then(|b| b.clone()) {
            Some(b) => json_resp(200, b.as_ref().clone()),
            None => text_resp(204, ""),
        },
        (Post, "/api/battles") => {
            // ?session=<the capturing page's start time>: the file it is kept in
            let Some(stem) = query.split('&').find_map(|kv| kv.strip_prefix("session=")).map(decode_url).and_then(|k| session_stem(&k)) else {
                return text_resp(400, "session missing");
            };
            let body = match write_body(req, "application/json", "json only", MAX_BATTLES) {
                Ok(b) => b,
                Err(r) => return r,
            };
            let ok = serde_json::from_slice::<serde_json::Value>(&body).map(|v| v.get("battles").map(|b| b.is_array()).unwrap_or(false)).unwrap_or(false);
            if !ok {
                return text_resp(400, "not an analysis file");
            }
            let path = relay.data.join("battles").join(format!("browser_{stem}.json"));
            if let Err(e) = write_atomic(&path, &body) {
                return text_resp(500, &format!("cannot write {}: {e}", path.display()));
            }
            if let Ok(mut b) = relay.battles.lock() {
                *b = Some(Arc::new(body));
            }
            json_resp(200, serde_json::json!({ "file": format!("data/battles/browser_{stem}.json") }).to_string())
        }
        (Get, "/api/layout") => match std::fs::read(relay.layout_file()) {
            Ok(b) => json_resp(200, b),
            Err(_) => text_resp(204, ""),
        },
        (Put, "/api/layout") => {
            let body = match write_body(req, "application/json", "json only", MAX_LAYOUT) {
                Ok(b) => b,
                Err(r) => return r,
            };
            if !serde_json::from_slice::<serde_json::Value>(&body).map(|v| v.is_object()).unwrap_or(false) {
                return text_resp(400, "not a layout");
            }
            let _w = relay.layout_lock.lock();
            match write_atomic(&relay.layout_file(), &body) {
                Ok(()) => json_resp(200, "{}"),
                Err(e) => text_resp(500, &format!("cannot save the layout: {e}")),
            }
        }
        (_, "/api/live" | "/api/frame" | "/api/reset" | "/api/battles" | "/api/layout") => text_resp(405, "method not allowed"),
        _ => text_resp(404, "not found"),
    }
}

/// The content type a recording goes to the review page's player with: a video type by the
/// file's extension, else plain bytes. A file opened through the dialog can be anything (the
/// dialog offers "all files"), and it must never come back as a page, a drawing with scripts or
/// a script of this host's own origin, where it could ask this host for everything.
fn video_mime(path: &Path) -> &'static str {
    let kind = mime(path);
    if kind.starts_with("video/") {
        kind
    } else {
        "application/octet-stream"
    }
}

/// A file, or the byte range the request asks for, streamed from disk (a recording is gigabytes:
/// a video element asks for `bytes=0-` first and then seeks). `kind`: its content type; `as_said`:
/// the browser is to take it as that type and nothing else (no guessing from the bytes).
fn send_file(req: tiny_http::Request, path: &Path, kind: &str, as_said: bool, cache: &str) {
    use std::io::{Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        let _ = req.respond(tiny_http::Response::from_data(b"cannot read".to_vec()).with_status_code(500));
        return;
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let range = req.headers().iter().find(|h| h.field.equiv("Range")).and_then(|h| byte_range(h.value.as_str(), len));
    // cross-origin isolated: the position networks' CPU parts run on several threads
    // (SharedArrayBuffer); everything the page loads is from here
    let mut headers = vec![
        header("Cross-Origin-Opener-Policy", "same-origin"),
        header("Cross-Origin-Embedder-Policy", "require-corp"),
        header("Content-Type", kind),
        header("Accept-Ranges", "bytes"),
        header("Cache-Control", cache),
    ];
    if as_said {
        headers.push(header("X-Content-Type-Options", "nosniff"));
    }
    let _ = match range {
        Some((a, b)) => {
            let n = b - a + 1;
            if file.seek(SeekFrom::Start(a)).is_err() {
                let _ = req.respond(tiny_http::Response::from_data(b"cannot read".to_vec()).with_status_code(500));
                return;
            }
            headers.push(header("Content-Range", &format!("bytes {a}-{b}/{len}")));
            req.respond(tiny_http::Response::new(tiny_http::StatusCode(206), headers, file.take(n), Some(n as usize), None))
        }
        None => req.respond(tiny_http::Response::new(tiny_http::StatusCode(200), headers, file, Some(len as usize), None)),
    };
}

fn respond(mut req: tiny_http::Request, app: &Path, data: &Path, relay: &Relay, lib: &Arc<Library>) {
    if !host_ok(header_value(&req, "Host").as_deref()) {
        let _ = req.respond(text_resp(403, "forbidden"));
        return;
    }
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("/").to_string();
    // (a page of another site reaches nothing under /api/: it could have this host list the
    // devices again and again, or show its snapshot and its recordings)
    if !site_ok(&path, header_value(&req, "Sec-Fetch-Site").as_deref()) {
        let _ = req.respond(text_resp(403, "forbidden"));
        return;
    }
    // a recording for the review page's player: only the listed ones, and only ever as a video
    if let Some((id, "video")) = recording_route(&path) {
        match lib.path_of(id) {
            Some(p) => send_file(req, &p, video_mime(&p), true, "no-cache"),
            None => {
                let _ = req.respond(text_resp(404, "no such recording"));
            }
        }
        return;
    }
    if path.starts_with("/api/") {
        let resp = api(&mut req, &path, relay, lib);
        let _ = req.respond(resp);
        return;
    }
    // the list of data files (a built site has it as a file; here it is made from the data folder)
    if path == "/data/manifest.json" {
        let body = crate::site::live_manifest(data).to_string();
        let _ = req.respond(
            json_resp(200, body)
                .with_header(header("Cross-Origin-Opener-Policy", "same-origin"))
                .with_header(header("Cross-Origin-Embedder-Policy", "require-corp")),
        );
        return;
    }
    let Some(path) = resolve(app, data, &url).filter(|p| p.is_file()) else {
        let _ = req.respond(tiny_http::Response::from_data(b"not found".to_vec()).with_status_code(404));
        return;
    };
    // the page and the wasm build change while developing; data files rarely (the analysis whenever
    // it is made again)
    let cache = if url.starts_with("/data/") && !url.starts_with("/data/statink/") { "max-age=600" } else { "no-cache" };
    send_file(req, &path, mime(&path), false, cache);
}

/// What requests are answered with: the app's pages, the data folder, the relay, the recordings.
#[derive(Clone)]
struct Served {
    app: Arc<PathBuf>,
    data: Arc<PathBuf>,
    relay: Arc<Relay>,
    lib: Arc<Library>,
}

impl Served {
    /// Answer one request on a thread of its own. When no thread can be had (no memory or no
    /// handle left for a moment) the request is told so and the server goes on with the next.
    fn answer(&self, req: tiny_http::Request) {
        // (the request waits in a slot: a thread that never started leaves it there)
        let slot = Arc::new(Mutex::new(Some(req)));
        let (me, taken) = (self.clone(), slot.clone());
        let spawned = std::thread::Builder::new().name("app-request".into()).spawn(move || {
            if let Some(req) = taken.lock().ok().and_then(|mut s| s.take()) {
                respond(req, &me.app, &me.data, &me.relay, &me.lib);
            }
        });
        if let Err(e) = spawned {
            eprintln!("ページの配信: 要求に応えるスレッドを作れません ({e})");
            if let Some(req) = slot.lock().ok().and_then(|mut s| s.take()) {
                let _ = req.respond(text_resp(503, "busy"));
            }
        }
    }

    /// Answer the requests of `server` as they come, until its listener fails: why it failed,
    /// and whether it had answered anything before.
    fn answer_all(&self, server: &tiny_http::Server) -> (std::io::Error, bool) {
        let mut answered = false;
        loop {
            match server.recv() {
                Ok(req) => {
                    answered = true;
                    self.answer(req);
                }
                Err(e) => return (e, answered),
            }
        }
    }

    /// The connections a failed listener had taken stay open (a browser keeps one for its next
    /// requests): what comes over them is answered until nothing has come for ten minutes (a
    /// browser closes a connection it has not used for five).
    fn answer_rest(&self, old: tiny_http::Server) {
        while let Ok(Some(req)) = old.recv_timeout(Duration::from_secs(600)) {
            self.answer(req);
        }
    }
}

/// What to tell the player when the host listens on `addr` (as bound: "ip:port") and that is not
/// this computer alone: every route is then open to whoever reaches the address (the pages, the
/// recordings listed, the layout, starting an analysis), and a program that sends no `Origin` is
/// not held back by the checks made for browsers. None for a loopback address.
fn open_address_note(addr: &str) -> Option<String> {
    let ip = addr.parse::<std::net::SocketAddr>().ok()?.ip();
    if ip.is_loopback() {
        return None;
    }
    let reach = if ip.is_unspecified() { "この PC に届くすべてのネットワーク".to_string() } else { format!("{ip} のネットワーク") };
    Some(format!(
        "注意: {addr} で待ち受けています。{reach}から、このアプリのページ・録画の一覧と映像・レイアウトの書き換え・読み取りの開始に、だれでも届きます。\n      この PC だけで使うなら 127.0.0.1 (既定) にしてください。"
    ))
}

/// A listener on `addr`, tried up to `tries` times a fifth of a second apart (the crate's thread
/// lets go of a failed listener's address a moment after it failed).
fn listen(addr: &str, tries: u32) -> Result<tiny_http::Server> {
    let mut failed = 0;
    loop {
        match tiny_http::Server::http(addr) {
            Ok(server) => return Ok(server),
            Err(e) => {
                failed += 1;
                if failed >= tries {
                    anyhow::bail!("{addr} で待ち受けられません: {e}");
                }
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// A failed listener is bound again for five seconds before that is given up.
const REBIND_TRIES: u32 = 25;

/// How long to wait before a failed listener is bound again: a moment, and twice as long each
/// time a new listener failed before it answered anything (`barren` of them in a row), up to ten
/// seconds, so a listener that cannot work is not tried in a tight loop.
fn rebind_wait(barren: u32) -> Duration {
    Duration::from_millis(200u64 << barren.min(6)).min(Duration::from_secs(10))
}

/// The server and what it serves.
struct Host {
    server: tiny_http::Server,
    /// where it listens (the listener is bound again there when it fails)
    addr: String,
    served: Served,
}

impl Host {
    fn open(addr: &str, native: Option<crate::web::Shared>, input: Option<crate::inputs::SharedInput>) -> Result<Host> {
        let root = crate::config::project_root();
        let app = root.join("rust").join("web").join("app");
        let data = crate::config::data_dir();
        if !app.join("index.html").exists() {
            anyhow::bail!("{} がありません", app.join("index.html").display());
        }
        let server = listen(addr, 1)?;
        if let Some(note) = server.server_addr().to_ip().and_then(|a| open_address_note(&a.to_string())) {
            eprintln!("{note}");
        }
        let relay = Arc::new(Relay { native, input, ..Relay::new(data.clone()) });
        let lib = Library::new(root.clone(), data.clone());
        Ok(Host { server, addr: addr.to_string(), served: Served { app: Arc::new(app), data: Arc::new(data), relay, lib } })
    }

    /// Answer requests until the process ends (a thread per request).
    fn run(self) -> Result<()> {
        let Host { server, addr, served } = self;
        serve_on(server, &addr, &served, || listen(&addr, REBIND_TRIES))
    }
}

/// Answer the requests that come to `server` (it listens on `addr`), and to the listener
/// `again` makes when that one fails, until the process ends.
///
/// tiny_http stops listening for good at the first connection it fails to take (one that was
/// reset before it was accepted, no handle left for it). The loop over its requests used to end
/// there with `Ok`: `s3 app` exited with status 0 and under `s3 live --http` the pages went dead,
/// both without a word. Now that is said and a new listener is bound on the same address; an
/// error only when that cannot be done.
fn serve_on(mut server: tiny_http::Server, addr: &str, served: &Served, mut again: impl FnMut() -> Result<tiny_http::Server>) -> Result<()> {
    // listeners in a row that failed before they answered anything
    let mut barren = 0u32;
    loop {
        let (err, answered) = served.answer_all(&server);
        barren = if answered { 0 } else { barren.saturating_add(1) };
        eprintln!("ページの配信の待ち受けが止まりました ({err})。{addr} で待ち受け直します");
        std::thread::sleep(rebind_wait(barren));
        let old = std::mem::replace(&mut server, again()?);
        eprintln!("ページの配信を再開しました: http://{addr}/");
        let rest = served.clone();
        if let Err(e) = std::thread::Builder::new().name("app-old-listener".into()).spawn(move || rest.answer_rest(old)) {
            eprintln!("ページの配信: 前の接続に応えるスレッドを作れません ({e})");
        }
    }
}

/// Serve the app on `addr` until the process ends.
pub fn serve(addr: &str) -> Result<()> {
    Host::open(addr, None, None)?.run()
}

/// What `s3 live` hands the pages besides its state: a small picture of the game now and then.
pub struct LiveFeed {
    relay: Arc<Relay>,
    last_frame: Mutex<Option<Instant>>,
}

impl LiveFeed {
    /// A frame of the capture: the snapshot the pages show, renewed about once a second while a
    /// page is looking.
    pub fn frame(&self, frame: &crate::frame::Frame) {
        if !watched(&self.relay.frame_read) {
            return;
        }
        match self.last_frame.lock() {
            Ok(mut last) => {
                if last.map(|t| t.elapsed() < Duration::from_millis(900)).unwrap_or(false) {
                    return;
                }
                *last = Some(Instant::now());
            }
            Err(_) => return,
        }
        let small = frame.resize(640, 360);
        // (frames are BGR)
        let mut rgb = Vec::with_capacity(small.data.len());
        for px in small.data.chunks_exact(3) {
            rgb.extend_from_slice(&[px[2], px[1], px[0]]);
        }
        let mut out = Vec::new();
        if image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 72).encode(&rgb, 640, 360, image::ExtendedColorType::Rgb8).is_ok() {
            if let Ok(mut l) = self.relay.frame.lock() {
                *l = Some(Blob { at: Instant::now(), body: Arc::new(out) });
            }
        }
    }
}

/// Serve the app on `addr` from a background thread for `s3 live`: `state` (the live analysis of
/// this program) is what the pages get as the live state, so the live page shows it; `input` is
/// what it reads (the live page's 「入力の設定」 lists the devices and chooses another).
pub fn serve_live(addr: &str, state: crate::web::Shared, input: crate::inputs::SharedInput) -> Result<LiveFeed> {
    let host = Host::open(addr, Some(state), Some(input))?;
    let feed = LiveFeed { relay: host.served.relay.clone(), last_frame: Mutex::new(None) };
    std::thread::Builder::new()
        .name("app".into())
        .spawn(move || {
            if let Err(e) = host.run() {
                eprintln!("ダッシュボードの配信が止まりました: {e:#}");
            }
        })
        .context("spawning the dashboard thread")?;
    Ok(feed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(byte_range("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(byte_range("bytes=900-", 1000), Some((900, 999)));
        assert_eq!(byte_range("bytes=-100", 1000), Some((900, 999)));
        assert_eq!(byte_range("bytes=990-2000", 1000), Some((990, 999)));
        assert_eq!(byte_range("bytes=1000-", 1000), None);
    }

    #[test]
    fn serves_only_the_app_and_listed_data() {
        let (app, data) = (Path::new("/app"), Path::new("/data"));
        assert_eq!(resolve(app, data, "/"), Some(PathBuf::from("/app/index.html")));
        assert_eq!(resolve(app, data, "/pkg/s3_web.js"), Some(PathBuf::from("/app/pkg/s3_web.js")));
        assert_eq!(resolve(app, data, "/data/glyphs/fonts.json"), Some(PathBuf::from("/data/glyphs/fonts.json")));
        assert_eq!(resolve(app, data, "/data/cookies.txt"), None);
        assert_eq!(resolve(app, data, "/data/battles/x.json"), None);
        assert_eq!(resolve(app, data, "/data/app/stream_layout.json"), None);
        assert_eq!(resolve(app, data, "/data/statink/insights.json"), Some(PathBuf::from("/data/statink/insights.json")));
        assert_eq!(resolve(app, data, "/data/statink/mine.json"), None);
        assert_eq!(resolve(app, data, "/data/models/eval/live.json"), Some(PathBuf::from("/data/models/eval/live.json")));
        assert_eq!(resolve(app, data, "/data/statink/global.bin"), None);
        assert_eq!(resolve(app, data, "/data/glyphs/harvest/a.png"), None);
        assert_eq!(resolve(app, data, "/data/models/statink/global.json"), Some(PathBuf::from("/data/models/statink/global.json")));
        assert_eq!(resolve(app, data, "/data/glyphs/../cookies.txt"), None);
        assert_eq!(resolve(app, data, "/../secret"), None);
        assert_eq!(resolve(app, data, "/data/stage/%E7%94%BB%E5%83%8F/a.jpg"), Some(PathBuf::from("/data/stage/画像/a.jpg")));
    }

    #[test]
    fn hosts_and_origins() {
        assert!(host_ok(Some("127.0.0.1:8765")));
        assert!(host_ok(Some("localhost:8765")));
        assert!(host_ok(Some("LOCALHOST")));
        assert!(host_ok(Some("[::1]:8765")));
        assert!(host_ok(Some("192.168.1.20:8765")));
        assert!(!host_ok(Some("evil.example:8765")));
        assert!(!host_ok(Some("127.0.0.1.nip.io:8765")));
        assert!(same_origin(None, Some("127.0.0.1:8765")));
        assert!(same_origin(Some("http://127.0.0.1:8765"), Some("127.0.0.1:8765")));
        assert!(!same_origin(Some("http://evil.example"), Some("127.0.0.1:8765")));
        assert!(!same_origin(Some("null"), Some("127.0.0.1:8765")));
    }

    #[test]
    fn only_the_apps_own_pages_reach_the_api() {
        // no header: a program (the checks, curl), or a browser too old to send it
        assert!(site_ok("/api/host", None));
        // the app's own pages (OBS's browser source too), and an address typed or bookmarked
        assert!(site_ok("/api/live", Some("same-origin")));
        assert!(site_ok("/api/recordings/0123456789abcdef/video", Some("same-origin")));
        assert!(site_ok("/api/recordings/0123456789abcdef/video", Some("none")));
        assert!(site_ok("/api/host", Some(" Same-Origin ")));
        // a page of another site, or of another port of this machine
        assert!(!site_ok("/api/input", Some("cross-site")));
        assert!(!site_ok("/api/input", Some("same-site")));
        assert!(!site_ok("/api/frame", Some("cross-site")));
        assert!(!site_ok("/api/recordings/0123456789abcdef/video", Some("cross-site")));
        // (a value no browser sends today is not the app's own page either)
        assert!(!site_ok("/api/host", Some("")));
        assert!(!site_ok("/api/host", Some("same-origin, cross-site")));
        // the pages and their data files are fetched from anywhere, as from any web host
        assert!(site_ok("/", Some("cross-site")));
        assert!(site_ok("/live.html", Some("cross-site")));
        assert!(site_ok("/data/glyphs/fonts.json", Some("same-site")));
    }

    #[test]
    fn recording_routes_and_params() {
        assert_eq!(recording_route("/api/recordings/0123456789abcdef/video"), Some(("0123456789abcdef", "video")));
        assert_eq!(recording_route("/api/recordings/0123456789abcdef/review"), Some(("0123456789abcdef", "review")));
        assert_eq!(recording_route("/api/recordings/../video"), None);
        assert_eq!(recording_route("/api/recordings/0123456789abcdeg/video"), None);
        assert_eq!(recording_route("/api/recordings/pick"), None);
        assert_eq!(param("lang=en&x=1", "lang").as_deref(), Some("en"));
        assert_eq!(param("x=1&lang=ja", "lang").as_deref(), Some("ja"));
        assert_eq!(param("xlang=en", "lang"), None);
        assert_eq!(mime(Path::new("a.MKV")), "video/x-matroska");
    }

    #[test]
    fn a_recording_is_served_as_a_video_or_as_plain_bytes() {
        // every kind of file the library lists by itself goes out as a video
        for ext in crate::library::VIDEO_EXT {
            let kind = video_mime(Path::new(&format!("V:/video/2026-11-10 21-04-05.{ext}")));
            assert!(kind.starts_with("video/"), "{ext}: {kind}");
        }
        assert_eq!(video_mime(Path::new("a.MKV")), "video/x-matroska");
        assert_eq!(video_mime(Path::new("a.mp4")), "video/mp4");
        // a file opened through the dialog can be anything: never a page, a drawing or a script
        for name in ["a.html", "a.HTML", "a.svg", "a.js", "a.mjs", "a.json", "a.css", "a.png", "a.wasm", "a.avi", "a.mp4.html", "a"] {
            assert_eq!(video_mime(Path::new(name)), "application/octet-stream", "{name}");
        }
        // (the app's own files keep their types)
        assert_eq!(mime(Path::new("review.html")), "text/html; charset=utf-8");
    }

    #[test]
    fn session_file_names() {
        assert_eq!(session_stem("2026-11-10T21:04:05.123Z").as_deref(), Some("20261110_210405"));
        assert_eq!(session_stem("../../x"), None);
    }

    /// One GET to the server at `addr` (this machine, a port of its own choosing) over a
    /// connection of its own: the status, the answer's head in lower case, its body. None when no
    /// answer came (nothing listens there).
    fn try_fetch(addr: std::net::SocketAddr, path: &str, more: &[(&str, &str)]) -> Option<(u16, String, Vec<u8>)> {
        use std::io::Write;
        let mut s = std::net::TcpStream::connect(addr).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(30))).ok()?;
        let mut head = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
        for (k, v) in more {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("\r\n");
        s.write_all(head.as_bytes()).ok()?;
        let mut all = Vec::new();
        s.read_to_end(&mut all).ok()?;
        let cut = all.windows(4).position(|w| w == b"\r\n\r\n")?;
        let head = String::from_utf8_lossy(&all[..cut]).to_lowercase();
        let status = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
        Some((status, head, all[cut + 4..].to_vec()))
    }

    fn fetch(addr: std::net::SocketAddr, path: &str, more: &[(&str, &str)]) -> (u16, String, Vec<u8>) {
        try_fetch(addr, path, more).expect("an answer from the test's server")
    }

    /// A GET over the connection `s`, which stays open (as a browser keeps one): the status and
    /// the body.
    fn ask(s: &mut std::net::TcpStream, addr: std::net::SocketAddr, path: &str) -> (u16, Vec<u8>) {
        use std::io::Write;
        s.write_all(format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n\r\n").as_bytes()).unwrap();
        // the head up to its empty line, then as many bytes as it says
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            s.read_exact(&mut byte).expect("an answer over the open connection");
            head.push(byte[0]);
        }
        let head = String::from_utf8_lossy(&head).to_lowercase();
        let status = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
        let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
        let mut body = vec![0u8; len];
        s.read_exact(&mut body).unwrap();
        (status, body)
    }

    /// What a test's server answers with: an app folder with one page, an empty data folder.
    fn served_from(tmp: &Path) -> Served {
        let _ = std::fs::remove_dir_all(tmp);
        let (app, data) = (tmp.join("app"), tmp.join("data"));
        std::fs::create_dir_all(&app).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(app.join("index.html"), b"<html></html>").unwrap();
        Served { app: Arc::new(app), data: Arc::new(data.clone()), relay: Arc::new(Relay::new(data.clone())), lib: Library::new(tmp.to_path_buf(), data) }
    }

    #[test]
    fn requests_are_answered_over_a_socket() {
        let tmp = std::env::temp_dir().join(format!("s3_host_test_{}", std::process::id()));
        let served = served_from(&tmp);
        let server = Arc::new(listen("127.0.0.1:0", 1).unwrap());
        let addr = server.server_addr().to_ip().unwrap();
        let answering = {
            let (served, server) = (served.clone(), server.clone());
            std::thread::spawn(move || served.answer_all(&server))
        };
        // a page: as any web host serves it
        let (status, head, body) = fetch(addr, "/", &[]);
        assert_eq!((status, body.as_slice()), (200, &b"<html></html>"[..]));
        assert!(head.contains("content-type: text/html") && !head.contains("x-content-type-options"), "{head}");
        assert_eq!(fetch(addr, "/", &[("Sec-Fetch-Site", "cross-site")]).0, 200);
        assert_eq!(fetch(addr, "/nothing.html", &[]).0, 404);
        // what the host knows: for a program, the app's own pages and a typed address, not for a
        // page of another site or of another port
        for (site, want) in [(None, 200), (Some("same-origin"), 200), (Some("none"), 200), (Some("same-site"), 403), (Some("cross-site"), 403)] {
            let more: Vec<(&str, &str)> = site.iter().map(|s| ("Sec-Fetch-Site", *s)).collect();
            let (status, _, body) = fetch(addr, "/api/host", &more);
            assert_eq!(status, want, "{site:?}");
            assert_eq!(String::from_utf8_lossy(&body).contains("\"app\":\"s3\""), want == 200, "{site:?}");
        }
        // what its pages are to do without: the stage drawings and the positions while those are
        // switched off (a built site's list names the same groups)
        let host: serde_json::Value = serde_json::from_slice(&fetch(addr, "/api/host", &[]).2).unwrap();
        let without: Vec<String> = crate::site::off_groups().into_iter().map(|g| g.name()).collect();
        assert_eq!(host["without"], serde_json::json!(without));
        assert_eq!(without.is_empty(), crate::position::ENABLED);
        assert!(crate::position::ENABLED || without == ["stages", "positions"]);
        // the listener ends (here told to, as when it fails): the loop hands that back
        server.unblock();
        let (_, answered) = answering.join().unwrap();
        assert!(answered);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn an_address_open_to_others_is_said_so() {
        assert!(open_address_note("127.0.0.1:8765").is_none());
        assert!(open_address_note("[::1]:8765").is_none());
        let all = open_address_note("0.0.0.0:8765").unwrap();
        assert!(all.contains("0.0.0.0:8765") && all.contains("すべてのネットワーク"), "{all}");
        let lan = open_address_note("192.168.1.20:8765").unwrap();
        assert!(lan.contains("192.168.1.20 のネットワーク"), "{lan}");
        // (no address: nothing to say; the listener itself refuses it)
        assert!(open_address_note("localhost").is_none());
    }

    #[test]
    fn a_recording_goes_out_with_its_type_and_no_guessing() {
        let tmp = std::env::temp_dir().join(format!("s3_host_video_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let (page, clip) = (tmp.join("picked.html"), tmp.join("2026-11-10 21-04-05.mp4"));
        std::fs::write(&page, b"<script>fetch('/api/recordings')</script>").unwrap();
        std::fs::write(&clip, b"0123456789").unwrap();
        let server = listen("127.0.0.1:0", 1).unwrap();
        let addr = server.server_addr().to_ip().unwrap();
        // (what the video route does with a listed recording, for three requests in turn)
        let sending = {
            let files = [page.clone(), clip.clone(), clip.clone()];
            std::thread::spawn(move || {
                for p in files {
                    let req = server.recv().unwrap();
                    send_file(req, &p, video_mime(&p), true, "no-cache");
                }
            })
        };
        // a page opened through the dialog: bytes, and the browser told not to look for a type
        let (status, head, body) = fetch(addr, "/api/recordings/0123456789abcdef/video", &[]);
        assert_eq!((status, body), (200, std::fs::read(&page).unwrap()));
        assert!(head.contains("content-type: application/octet-stream") && head.contains("x-content-type-options: nosniff"), "{head}");
        // a video, whole and by the byte range a player seeks with
        let (status, head, body) = fetch(addr, "/api/recordings/0123456789abcdef/video", &[]);
        assert_eq!((status, body.as_slice()), (200, &b"0123456789"[..]));
        assert!(head.contains("content-type: video/mp4") && head.contains("x-content-type-options: nosniff"), "{head}");
        let (status, head, body) = fetch(addr, "/api/recordings/0123456789abcdef/video", &[("Range", "bytes=2-5")]);
        assert_eq!((status, body.as_slice()), (206, &b"2345"[..]));
        assert!(head.contains("content-range: bytes 2-5/10"), "{head}");
        sending.join().unwrap();
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_failed_listener_is_bound_again_where_it_was() {
        // a moment, twice as long each time a new listener failed at once, ten seconds at most
        assert_eq!(rebind_wait(0), Duration::from_millis(200));
        assert_eq!(rebind_wait(1), Duration::from_millis(400));
        assert_eq!(rebind_wait(3), Duration::from_millis(1600));
        assert_eq!(rebind_wait(6), Duration::from_secs(10));
        assert_eq!(rebind_wait(u32::MAX), Duration::from_secs(10));
        let first = listen("127.0.0.1:0", 1).unwrap();
        let addr = first.server_addr().to_ip().unwrap();
        // while a listener holds the address, one try says so at once
        assert!(listen(&addr.to_string(), 1).is_err());
        // once it is gone its thread lets go of the address a moment later: tried until then
        drop(first);
        let again = listen(&addr.to_string(), REBIND_TRIES).unwrap();
        assert_eq!(again.server_addr().to_ip(), Some(addr));
    }

    /// Cancel what a thread is waiting for on the socket `raw` (Windows' CancelIoEx): the
    /// `accept` the crate's thread sits in comes back with an error, as it does when a connection
    /// cannot be taken. Whether there was anything to cancel.
    #[cfg(windows)]
    fn fail_accept(raw: std::os::windows::io::RawSocket) -> bool {
        #[link(name = "kernel32")]
        extern "system" {
            fn CancelIoEx(file: *mut std::ffi::c_void, overlapped: *mut std::ffi::c_void) -> i32;
        }
        // (the listener's own handle, open for as long as it listens; nothing is closed here)
        unsafe { CancelIoEx(raw as usize as *mut std::ffi::c_void, std::ptr::null_mut()) != 0 }
    }

    #[cfg(windows)]
    #[test]
    fn a_listener_that_fails_is_replaced_and_open_connections_are_still_answered() {
        use std::os::windows::io::AsRawSocket;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let tmp = std::env::temp_dir().join(format!("s3_host_listener_test_{}", std::process::id()));
        let served = served_from(&tmp);
        // a listener whose handle the test knows, to make it fail as the crate sees one fail
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (addr, raw) = (listener.local_addr().unwrap(), listener.as_raw_socket());
        let server = tiny_http::Server::from_listener(listener, None).unwrap();
        let bound_again = Arc::new(AtomicUsize::new(0));
        {
            let (served, n) = (served.clone(), bound_again.clone());
            std::thread::spawn(move || {
                let at = addr.to_string();
                serve_on(server, &at, &served, || {
                    n.fetch_add(1, Ordering::SeqCst);
                    listen(&at, REBIND_TRIES)
                })
            });
        }
        // a connection a browser keeps open, and a request over it
        let mut kept = std::net::TcpStream::connect(addr).unwrap();
        kept.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        assert_eq!(ask(&mut kept, addr, "/api/host").0, 200);
        // the listener fails to take a connection: the crate stops listening at that
        let since = Instant::now();
        while !fail_accept(raw) {
            assert!(since.elapsed() < Duration::from_secs(10), "the listener was not waiting for a connection");
            std::thread::sleep(Duration::from_millis(5));
        }
        let since = Instant::now();
        while bound_again.load(Ordering::SeqCst) == 0 {
            assert!(since.elapsed() < Duration::from_secs(30), "the failed listener was not bound again");
            std::thread::sleep(Duration::from_millis(10));
        }
        // the connection from before is still answered (the loop is on the new listener by now)
        assert_eq!(ask(&mut kept, addr, "/api/host").0, 200);
        // and new connections are taken at the same address
        let since = Instant::now();
        let status = loop {
            if let Some((status, _, _)) = try_fetch(addr, "/", &[]) {
                break status;
            }
            assert!(since.elapsed() < Duration::from_secs(30), "nothing listens at the address again");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(status, 200);
        assert_eq!(bound_again.load(Ordering::SeqCst), 1);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
