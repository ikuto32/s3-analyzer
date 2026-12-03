// The live page's recording of the battles it reads: the capture's own picture (and sound), from
// a battle's intro to its result, written as it comes into this browser's private file system for
// the site (OPFS) and sent nowhere. Kept: the last battle that ended (and the one being recorded);
// the next one to end takes its place. The review page plays a battle's recording beside its
// analysis (`liveRecording`), and either page can hand it out as a file.
//
// Format: H.264 in MP4 when the browser records it (the graphics hardware encodes H.264 on most
// PCs: WebCodecs tells whether it does here), then H.264 / VP9 / VP8 in WebM. The sound goes with
// it when the capture has sound.
import { t } from "./i18n.js";
import { saveAs } from "./dom.js";

const DIR = "live-rec";
// (`wc`: the codec WebCodecs is asked about, to know whether the graphics hardware encodes it)
const FORMATS = [
  { type: "video/mp4", video: "avc1", audio: "mp4a.40.2", ext: "mp4", wc: "avc1.640033" },
  { type: "video/webm", video: "h264", audio: "opus", ext: "webm", wc: "avc1.640033" },
  { type: "video/webm", video: "vp9", audio: "opus", ext: "webm", wc: "vp09.00.41.08" },
  { type: "video/webm", video: "vp8", audio: "opus", ext: "webm", wc: "vp8" },
];
/// Space a battle may take: 9 minutes (intro, 5 minutes, overtime, results) at the bitrate, and a margin.
const SECS_KEPT = 9 * 60;

async function dir() {
  const root = await navigator.storage.getDirectory();
  return root.getDirectoryHandle(DIR, { create: true });
}

/// The bitrate for a picture: about 0.04 bit a pixel at its frame rate, from 2 to 6 Mbit/s (5 Mbit/s
/// at 1080p60, 6 at 1440p60).
function bitrate(w, h, fps) {
  return Math.round(Math.min(6e6, Math.max(2e6, (w || 1920) * (h || 1080) * (fps || 60) * 0.04)));
}

// whether the graphics hardware encodes this codec at this size (a question the browser may leave
// unanswered: 3 s)
async function hardware(codec, w, h, fps) {
  if (!window.VideoEncoder || !VideoEncoder.isConfigSupported) return false;
  const ask = VideoEncoder.isConfigSupported({ codec, width: w || 1920, height: h || 1080, bitrate: bitrate(w, h, fps), framerate: fps || 60, hardwareAcceleration: "prefer-hardware" })
    .then((r) => !!(r && r.supported)).catch(() => false);
  return Promise.race([ask, new Promise((res) => setTimeout(() => res(false), 3000))]);
}

/// The formats to record in for this picture, best first: `[{ mime, ext, hw }]` (hw: the graphics
/// hardware encodes it), empty when the browser records in none.
async function pickFormats(w, h, fps, withSound) {
  if (!window.MediaRecorder || !MediaRecorder.isTypeSupported) return [];
  const out = [];
  for (const f of FORMATS) {
    const mime = `${f.type};codecs=${f.video}${withSound ? "," + f.audio : ""}`;
    if (!MediaRecorder.isTypeSupported(mime)) continue;
    out.push({ mime, ext: f.ext, hw: await hardware(f.wc, w, h, fps) });
  }
  // (a format the hardware encodes first, keeping the order otherwise)
  return [...out.filter((f) => f.hw), ...out.filter((f) => !f.hw)];
}

/// What is kept: `[{ name, session, index, t0, mime, size, started, ended }]` (by end).
async function list() {
  try {
    const d = await dir();
    const out = [];
    for await (const [name, h] of d.entries()) {
      if (!name.endsWith(".json") || h.kind !== "file") continue;
      try { out.push(JSON.parse(await (await h.getFile()).text())); } catch (e) { /* half written */ }
    }
    return out.sort((a, b) => (a.ended || 0) - (b.ended || 0));
  } catch (e) {
    return [];
  }
}

/// A battle's recording, for the review page: `{ meta, file }` or null.
export async function liveRecording(session, index) {
  const m = (await list()).find((x) => x.session === session && x.index === index && x.ended);
  if (!m) return null;
  try {
    const d = await dir();
    return { meta: m, file: await (await d.getFileHandle(m.name)).getFile() };
  } catch (e) {
    return null;
  }
}

/// The recording as a file the browser saves (`s3-live-<date>-<time>-battle<n>.<ext>`).
export async function saveFile(meta) {
  const d = await dir();
  const f = await (await d.getFileHandle(meta.name)).getFile();
  const day = new Date(meta.started || Date.now());
  const p2 = (n) => String(n).padStart(2, "0");
  saveAs(f, `s3-live-${day.getFullYear()}${p2(day.getMonth() + 1)}${p2(day.getDate())}-${p2(day.getHours())}${p2(day.getMinutes())}-battle${meta.index}.${meta.ext || "webm"}`);
}

async function remove(name) {
  try {
    const d = await dir();
    await d.removeEntry(name).catch(() => {});
    await d.removeEntry(name.replace(/\.\w+$/, ".json")).catch(() => {});
  } catch (e) { /* gone */ }
}

/// The recorder of a live page. `o.stream()`: the capture's MediaStream; `o.now()`: the session's
/// time now (seconds); `o.session()`: the session's key; `o.onChange()`: what is shown changed.
export function createRecorder(o) {
  let rec = null; // { mr, meta, writable, queue, index, bytes, failed, began }
  let problem = "";
  let enabled = false;
  let lastStarted = null;
  // the kept recording (the last battle that ended), as the folder has it
  let last = null;
  const refresh = async () => {
    const kept = (await list()).filter((m) => m.ended);
    last = kept.length ? kept[kept.length - 1] : null;
  };

  // the room left for the site: "" or why a battle cannot be recorded
  async function room(bps) {
    try {
      const e = await navigator.storage.estimate();
      const need = (bps / 8) * SECS_KEPT * 1.2;
      const free = (e.quota || 0) - (e.usage || 0);
      return free >= need ? "" : t("lv.rec.no_space", { need: Math.ceil(need / 1e6), free: Math.max(0, Math.floor(free / 1e6)) });
    } catch (e) {
      return "";
    }
  }
  // the picture's size and rate (the capture's, else 1080p60)
  const picture = () => {
    const s = o.stream();
    const vt = s && s.getVideoTracks()[0];
    const st = vt && vt.getSettings ? vt.getSettings() : {};
    return { w: st.width || 1920, h: st.height || 1080, fps: st.frameRate || 60 };
  };
  // told as soon as recording is switched on: no recorder in this browser, too little room
  async function precheck() {
    let why = "";
    if (!window.MediaRecorder) why = t("lv.rec.unsupported");
    else { const p = picture(); why = await room(bitrate(p.w, p.h, p.fps)); }
    if (enabled && !rec) { problem = why; o.onChange(); }
  }

  async function start(index) {
    const stream = o.stream();
    if (!stream || !stream.getVideoTracks()[0]) return;
    const p = picture();
    const formats = await pickFormats(p.w, p.h, p.fps, stream.getAudioTracks().length > 0);
    if (!formats.length) { problem = t("lv.rec.unsupported"); o.onChange(); return; }
    const bps = bitrate(p.w, p.h, p.fps);
    const full = await room(bps);
    if (full) { problem = full; o.onChange(); return; }
    // (switched off, or the battle over, while the format was being chosen)
    if (!enabled || rec) return;
    const session = o.session();
    for (const fmt of formats) {
      const name = `${session}-${index}-${Date.now()}.${fmt.ext}`;
      let writable = null;
      try {
        const d = await dir();
        writable = await (await d.getFileHandle(name, { create: true })).createWritable();
      } catch (e) {
        problem = t("lv.rec.cannot_write", { err: e.message || e.name });
        o.onChange();
        return;
      }
      let mr;
      try {
        mr = new MediaRecorder(stream, { mimeType: fmt.mime, videoBitsPerSecond: bps, audioBitsPerSecond: 128000 });
      } catch (e) {
        try { await writable.abort(); } catch (x) { /* none */ }
        await remove(name);
        problem = t("lv.rec.cannot_start", { err: e.message || e.name });
        continue;
      }
      problem = "";
      const meta = { name, session, index, t0: o.now(), mime: fmt.mime, ext: fmt.ext, hw: fmt.hw, bps, width: p.w, height: p.h, fps: p.fps, size: 0, started: Date.now(), ended: null };
      // (`began`: the battle itself started, GO: a screen taken for a battle that was not one is not kept)
      const r = { mr, meta, writable, queue: Promise.resolve(), index, bytes: 0, failed: false, began: false };
      mr.ondataavailable = (ev) => {
        if (!ev.data || !ev.data.size || r.failed) return;
        r.bytes += ev.data.size;
        r.queue = r.queue.then(() => r.writable.write(ev.data)).catch((e) => {
          // the browser's space ran out while writing: the battle is not recorded
          if (r.failed) return;
          r.failed = true;
          problem = e && e.name === "QuotaExceededError" ? t("lv.rec.full") : t("lv.rec.cannot_write", { err: e.message || e.name });
          try { r.mr.stop(); } catch (x) { /* stopped */ }
          o.onChange();
        });
        o.onChange();
      };
      // the encoder gave up (a format the browser offers but cannot record after all)
      mr.onerror = (ev) => {
        if (r.failed) return;
        r.failed = true;
        const e = ev && ev.error;
        problem = t("lv.rec.cannot_start", { err: (e && (e.message || e.name)) || "MediaRecorder" });
        if (rec === r) finish(false);
        o.onChange();
      };
      try {
        mr.start(1000);
      } catch (e) {
        try { await writable.abort(); } catch (x) { /* none */ }
        await remove(name);
        problem = t("lv.rec.cannot_start", { err: e.message || e.name });
        continue;
      }
      rec = r;
      o.onChange();
      return;
    }
    o.onChange();
  }

  // the battle's recording ends: written whole, kept as the last battle's (the one before goes)
  async function finish(keep) {
    const r = rec;
    if (!r) return;
    rec = null;
    await new Promise((res) => {
      if (r.mr.state === "inactive") { res(); return; }
      r.mr.addEventListener("stop", () => res(), { once: true });
      try { r.mr.stop(); } catch (e) { res(); }
    });
    try { await r.queue; await r.writable.close(); } catch (e) { r.failed = true; }
    if (r.failed || !keep || !r.began || !r.bytes) {
      await remove(r.meta.name);
      o.onChange();
      return;
    }
    r.meta.size = r.bytes;
    r.meta.ended = Date.now();
    r.meta.duration = (r.meta.ended - r.meta.started) / 1000;
    try {
      const d = await dir();
      const w = await (await d.getFileHandle(r.meta.name.replace(/\.\w+$/, ".json"), { create: true })).createWritable();
      await w.write(JSON.stringify(r.meta));
      await w.close();
    } catch (e) { /* kept without its note: the review cannot place it */ }
    // only the last battle's recording stays
    for (const m of await list()) if (m.name !== r.meta.name) await remove(m.name);
    await sweep(r.meta.name);
    await refresh();
    o.onChange();
  }

  // files of recordings that never finished (the page was closed while recording)
  async function sweep(keep) {
    try {
      const d = await dir();
      const notes = new Set();
      for await (const [name] of d.entries()) if (name.endsWith(".json")) notes.add(name.replace(/\.json$/, ""));
      for await (const [name] of d.entries()) {
        if (name.endsWith(".json") || name === keep || (rec && name === rec.meta.name)) continue;
        if (!notes.has(name.replace(/\.\w+$/, ""))) await d.removeEntry(name).catch(() => {});
      }
    } catch (e) { /* none */ }
  }

  return {
    get enabled() { return enabled; },
    set enabled(v) {
      enabled = !!v;
      // (the browser is asked to keep what the site stores: a recording is not dropped to make room)
      if (enabled && navigator.storage && navigator.storage.persist) navigator.storage.persist().catch(() => {});
      if (enabled) precheck();
      if (!enabled && rec) finish(false);
      if (!enabled) problem = "";
      o.onChange();
    },
    /// the battle being recorded: { index, bytes, hw } (null: none)
    get recording() { return rec ? { index: rec.index, bytes: rec.bytes, since: rec.meta.started, mime: rec.meta.mime, hw: rec.meta.hw } : null; },
    /// the kept recording's note (the last battle that ended; null: none)
    get last() { return last; },
    get problem() { return problem; },
    /// The analysis' state: a new battle starts the recording, its end (or the next battle) ends it.
    follow(s) {
      const b = s && s.battle;
      // (the battle's own start, GO, read)
      if (rec && b && b.index === rec.index && b.t_start != null) rec.began = true;
      if (rec && (!b || b.index !== rec.index)) { finish(true); return; }
      if (rec && b && b.finalized) { finish(true); return; }
      if (!rec && enabled && b && !b.finalized && b.index !== lastStarted && o.stream()) {
        lastStarted = b.index;
        start(b.index);
      }
    },
    /// The capture stopped: what was recorded of the battle is not kept.
    stop() { if (rec) finish(false); },
    /// The kept recording deleted (the player's 「録画を削除」).
    async discard() { if (last) await remove(last.name); await refresh(); o.onChange(); },
    /// What the folder keeps, after a recording the page did not finish (closed while recording)
    /// is cleared away.
    async load() { await sweep(null); await refresh(); o.onChange(); },
  };
}
