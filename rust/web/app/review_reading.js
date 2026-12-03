// The review page's job worker (`review_job.js`: reads recordings, keeps their analyses, builds
// the reviews) and the recording files the player chose.
import { t } from "./i18n.js";
import { $, saveAs } from "./dom.js";
import { appUrl } from "./env.js";
import * as store from "./store.js";
import { S } from "./review_state.js";
import { libMsg, refreshLibrary, drawProgress, errorText, stem } from "./review_library.js";
import { sessionNote, openReview, reloadReview } from "./review_open.js";

// ------------------------------------------------------------------ the job worker
// (reads recordings, keeps their analyses, builds the reviews: `review_job.js`)
let jobW = null, rid = 0, core = null;
const replies = new Map();
// recordings being worked on: id -> { phase, part, remaining, done, of, waiting }
export const running = new Map();
// files chosen or opened again in this page: recording id -> File
export const files = new Map();

export function jobWorker() {
  if (!jobW) {
    jobW = new Worker(appUrl("review_job.js"), { type: "module" });
    jobW.onmessage = onJob;
    jobW.onerror = () => {
      // the worker is gone, with what it was doing: whoever waits is told, the list shows no
      // reading that will never end, and the next request starts a new worker (the readings
      // already kept are in the browser's storage)
      const dead = jobW;
      jobW = null;
      try { dead.terminate(); } catch (e) { /* gone already */ }
      for (const r of replies.values()) r({ error: "worker" });
      replies.clear();
      running.clear();
      S.waitingFor = null;
      libMsg(t("rv.worker_failed"), true);
      refreshLibrary();
    };
  }
  return jobW;
}
export const ask = m => new Promise(res => { const r = ++rid; replies.set(r, res); jobWorker().postMessage({ ...m, rid: r }); });

function onJob(e) {
  const m = e.data;
  if (m.type === "reply") {
    const r = replies.get(m.rid);
    replies.delete(m.rid);
    if (r) r(m);
  } else if (m.type === "progress") {
    const was = running.get(m.id);
    const now = { phase: m.phase, part: m.part || 0, remaining: m.remaining != null ? m.remaining : null, done: m.done, of: m.of, waiting: !!m.waiting };
    running.set(m.id, now);
    if (!was || was.phase !== now.phase || was.waiting !== now.waiting) refreshLibrary();
    else drawProgress(m.id);
    if (S.src && S.src.kind === "rec" && S.src.id === m.id) sessionNote();
  } else if (m.type === "read_done") {
    running.set(m.id, { phase: "positions", part: 0, remaining: null, waiting: true });
    if (S.waitingFor === m.id && !$("library").hidden) {
      S.waitingFor = null;
      openReview({ kind: "rec", id: m.id }, null, null);
    } else {
      refreshLibrary();
      if (S.src && S.src.kind === "rec" && S.src.id === m.id) reloadReview();
    }
  } else if (m.type === "positions") {
    // a battle got its positions: on the map from now on
    if (S.src && S.src.kind === "rec" && S.src.id === m.id) reloadReview();
  } else if (m.type === "positions_skipped") {
    refreshLibrary();
  } else if (m.type === "finished" || m.type === "cancelled" || m.type === "failed") {
    running.delete(m.id);
    if (S.waitingFor === m.id) S.waitingFor = null;
    if (m.type === "failed" && m.reading) libMsg(t("rv.state.failed") + ": " + errorText({ code: m.code }), true);
    refreshLibrary();
    if (S.src && S.src.kind === "rec" && S.src.id === m.id) { sessionNote(); if (m.type === "finished") reloadReview(); }
  }
}

export function startRead(id, file) {
  running.set(id, { phase: "wait", part: 0, remaining: null });
  jobWorker().postMessage({ type: "analyse", id, file, name: file.name });
}
// the positions of a recording read before (the pass was stopped, or left out without a GPU)
export function startPositions(id, file, onCpu) {
  if (running.has(id)) return;
  running.set(id, { phase: "positions", part: 0, remaining: null, waiting: true });
  jobWorker().postMessage({ type: "positions", id, file, cpuPositions: !!onCpu });
}

// ------------------------------------------------------------------ files
export const VIDEO_TYPES = { "video/*": [".mp4", ".mkv", ".webm", ".mov", ".m4v"] };
const isAnalysisFile = f => /\.(json|gz)$/i.test(f.name);

// the file of a recording: the one chosen in this page, or the one the browser kept a handle of
// (`asking`: the browser may ask the player to allow reading it again; needs a click)
export async function fileFor(r, asking) {
  if (files.has(r.id)) return files.get(r.id);
  if (!r.handle || !r.handle.queryPermission) return null;
  try {
    let p = await r.handle.queryPermission({ mode: "read" });
    if (p !== "granted" && asking) p = await r.handle.requestPermission({ mode: "read" });
    if (p !== "granted") return null;
    const f = await r.handle.getFile();
    files.set(r.id, f);
    return f;
  } catch (e) {
    // moved, renamed or deleted since
    return null;
  }
}

export async function pickRecordings() {
  if (!window.showOpenFilePicker) { $("pick_input").click(); return; }
  let hs = [];
  try {
    hs = await window.showOpenFilePicker({ id: "s3-recordings", multiple: true, startIn: "videos", types: [{ description: t("rv.pick.videos"), accept: VIDEO_TYPES }] });
  } catch (e) {
    if (e && e.name !== "AbortError") $("pick_input").click();
    return;
  }
  const items = [];
  for (const h of hs) {
    try { items.push({ file: await h.getFile(), handle: h }); } catch (e) { /* gone */ }
  }
  addFiles(items);
}

// recordings (and analysis files) chosen or dropped: the new ones are read, one already read opens
export async function addFiles(items) {
  let first = null, started = 0;
  for (const { file, handle } of items) {
    if (isAnalysisFile(file)) { await importAnalysis(file); continue; }
    const id = store.recordingId(file.name, file.size, file.lastModified);
    files.set(id, file);
    let known = null;
    try {
      known = await store.recording(id);
      const fields = { name: file.name, size: file.size, modified: file.lastModified };
      if (handle) fields.handle = handle;
      await store.updateRecording(id, fields);
    } catch (e) {
      libMsg(t("rv.lib.no_storage"), true);
      return;
    }
    const wanted = S.need && S.need.id === id ? S.need.act : "";
    if (wanted.startsWith("positions")) {
      // (the file asked for is here: the request to choose it is answered)
      libMsg("");
      startPositions(id, file, wanted === "positions_cpu");
      continue;
    }
    const read = !known || !known.analysed || !!known.error || wanted === "read" || wanted === "reread";
    if (read && !running.has(id)) {
      if (!canRead()) continue;
      startRead(id, file);
      started++;
    }
    if (!first) first = { id, read };
  }
  S.need = null;
  await refreshLibrary();
  if (!first) return;
  if (first.read) {
    if (running.has(first.id)) { S.waitingFor = first.id; libMsg(t("rv.lib.started")); }
  } else if (items.length === 1) {
    openReview({ kind: "rec", id: first.id }, null, null);
  }
}

// whether this browser can read a recording at all (the picture decoders pages can use)
export function canRead() {
  if ("VideoDecoder" in window) return true;
  libMsg(t("rv.need_webcodecs"), true);
  return false;
}

export async function importAnalysis(file) {
  libMsg(t("rv.import.reading", { name: file.name }));
  const a = await ask({ type: "import", file });
  if (a.error || !a.id) { libMsg(t("rv.import.failed", { name: file.name }), true); return; }
  libMsg(t("rv.import.done", { name: file.name, n: a.summary.battles }));
  await refreshLibrary();
}

export async function exportRecording(id, name) {
  const blob = await store.get("analyses", id);
  if (!blob) return;
  saveAs(new Blob([await store.gunzip(blob)], { type: "application/json" }), `${stem(name)}_battles.json`);
}

export async function exportSession(key) {
  const s = await store.session(key);
  if (s) saveAs(new Blob([await store.gunzip(s.file)], { type: "application/json" }), `s3_session_${key}.json`);
}

/// The analysis core's version (what a recording read before was read with), asked once.
export async function coreVersion() {
  return core || (core = (await ask({ type: "busy" })).core || "");
}
