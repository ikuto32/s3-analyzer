// The review page's job worker: analyses a recording chosen in the browser, all of it before the
// review opens (not in real time: as fast as this computer goes), and keeps the result in the
// browser's storage. Nothing is uploaded.
//
//   1. a look at the file (`review_worker.js` "probe"): what it is, whether this browser decodes
//      it, where the game is in the picture (a recording of the stream page), how bright it is
//   2. the battles: the recording split into time ranges, one worker per range, each with its own
//      decoder and its own instance of the analysis core; a worker goes on past its range until
//      its battle ends and reports the battles that started in its range; the results are merged
//   3. the review can open now; the positions on the stage follow in the background, battle by
//      battle (`pos_worker.js`: the networks on the GPU), and are saved as they come
//
// The page talks to this worker with messages (see `onmessage`); progress comes back as
// `{type: "progress", id, phase, part, remaining}`.
import init, { Recording, plan_ranges, set_data_file, version } from "./pkg/s3_web.js";
import { fetchBytes, list } from "./data.js";
import * as store from "./store.js";
import { loadFeatures } from "./features.js";

// How a recording is read. Chosen by measurement against the player's stat.ink record (README
// 精度検証): ten HUD readings a second.
const SETTINGS = { hud: 10, between: 0, tail: 600, decoder: "software", positionFps: 1 };

let booted = null;
function boot() {
  if (!booted) {
    booted = (async () => {
      await init({ module_or_path: new URL("./pkg/s3_web_bg.wasm", import.meta.url) });
      // what the review is built with: the stage index (drawings, spawns), the evaluation, the
      // players' typical numbers
      for (const p of ["stage/stages.json", "models/eval/live.json", "models/eval/players.json"]) {
        try { set_data_file(p, await fetchBytes(p)); } catch (e) { /* the review goes without it */ }
      }
    })();
  }
  return booted;
}

// recordings held in memory: id -> Recording (the analysis parsed once)
const held = new Map();
async function recordingOf(id) {
  if (held.has(id)) return held.get(id);
  const bytes = await store.analysis(id);
  if (!bytes) return null;
  const rec = Recording.load(bytes);
  hold(id, rec);
  return rec;
}
function hold(id, rec) {
  if (held.has(id) && held.get(id) !== rec) held.get(id).free();
  held.set(id, rec);
  // a few at most (each is tens of megabytes)
  while (held.size > 3) {
    const [old, r] = held.entries().next().value;
    if (jobs.has(old)) break;
    r.free();
    held.delete(old);
  }
}

const updateRecord = (id, fields) => store.updateRecording(id, fields);

// One recording is read at a time (a reading takes every core) and one at a time gets its
// positions (they share the GPU): each kind of work waits in its own line, so a recording's
// positions do not hold up the reading of the next one.
let readLane = Promise.resolve(), posLane = Promise.resolve();
const jobs = new Map(); // id -> { cancelled, workers: Set<Worker>, phase }
// the index of a file found by the first look at it (a file without one of its own is scanned)
const hintsOf = new Map();
const progress = (id, phase, part, extra) => postMessage({ type: "progress", id, phase, part, ...(extra || {}) });

function spawn(job, url) {
  const w = new Worker(new URL(url, import.meta.url), { type: "module" });
  job.workers.add(w);
  return w;
}
function retire(job, w) {
  job.workers.delete(w);
  w.terminate();
}

class Cancelled extends Error {}
class Failed extends Error {
  constructor(code, detail) { super(code); this.code = code; this.detail = detail || ""; }
}

// ------------------------------------------------------------------ 1. a look at the file
function probe(job, file) {
  return new Promise((resolve, reject) => {
    const w = spawn(job, "./review_worker.js");
    w.onmessage = (e) => {
      const m = e.data;
      if (m.type === "progress") progress(job.id, "prepare", m.part);
      else if (m.type === "probed") { retire(job, w); resolve(m.result); }
      else if (m.type === "failed") { retire(job, w); reject(new Failed("read", m.error)); }
    };
    w.onerror = (e) => { retire(job, w); reject(new Failed("read", e.message || "worker")); };
    w.postMessage({ type: "probe", file, decoder: SETTINGS.decoder });
  });
}

// ------------------------------------------------------------------ 2. the battles
// workers that make sense here: the processor's threads less two for the page and the decoders'
// own, and no more than the memory allows (a worker holds about a third of a gigabyte)
function workerCount() {
  const cores = navigator.hardwareConcurrency || 4;
  const mem = navigator.deviceMemory || 8;
  return Math.max(1, Math.min(16, cores - 2, Math.floor(mem * 2)));
}

function readRange(job, file, hints, range, cfg, onDone) {
  return new Promise((resolve, reject) => {
    const w = spawn(job, "./review_worker.js");
    w.onmessage = (e) => {
      const m = e.data;
      if (m.type === "progress") onDone(m.done);
      else if (m.type === "done") { retire(job, w); onDone(range.end - range.start); resolve(m); }
      else if (m.type === "cancelled") { retire(job, w); reject(new Cancelled()); }
      else if (m.type === "failed") { retire(job, w); reject(new Failed("read", m.error)); }
    };
    w.onerror = (e) => { retire(job, w); reject(new Failed("read", e.message || "worker")); };
    w.postMessage({ type: "run", file, hints, range, cfg });
  });
}

// a recording named after its start, as OBS names them ("2026-11-10 21-04-05.mkv"): that moment
function startOf(name) {
  const m = /(\d{4})-(\d\d)-(\d\d)[ _T](\d\d)-(\d\d)-(\d\d)/.exec(name || "");
  if (!m) return 0;
  const d = new Date(+m[1], +m[2] - 1, +m[3], +m[4], +m[5], +m[6]);
  return isNaN(d.getTime()) ? 0 : d.getTime();
}

function analyse(m) {
  if (jobs.has(m.id)) return;
  const job = { id: m.id, cancelled: false, workers: new Set(), phase: "wait" };
  jobs.set(m.id, job);
  progress(m.id, "wait", 0);
  readLane = readLane.then(() => read(job, m));
}

// what ends a job, whatever it was doing
async function ended(job, e) {
  for (const w of job.workers) w.terminate();
  job.workers.clear();
  if (jobs.get(job.id) === job) jobs.delete(job.id);
  if (e instanceof Cancelled || job.cancelled) {
    postMessage({ type: "cancelled", id: job.id });
    return;
  }
  const code = e instanceof Failed ? e.code : "read";
  const detail = e instanceof Failed ? e.detail : String(e && e.message || e);
  if (job.reading) await updateRecord(job.id, { error: { code, detail } }).catch(() => {});
  postMessage({ type: "failed", id: job.id, code, detail, reading: !!job.reading });
}

async function read(job, m) {
  const id = m.id;
  // (cancelled while it waited)
  if (jobs.get(id) !== job) return;
  job.reading = true;
  job.phase = "prepare";
  const t0 = performance.now();
  try {
    await boot();
    progress(id, "prepare", 0);
    const p = await probe(job, m.file);
    if (job.cancelled) throw new Cancelled();
    if (p.error) throw new Failed(p.error, p.detail);
    const info = p.info;
    await updateRecord(id, { name: m.name, size: m.file.size, modified: m.file.lastModified, duration: info.duration, video: { codec: info.codec_name, width: info.width, height: info.height, fps: info.fps }, crop: p.crop || null, white: p.white || 0, error: null });
    if (p.hints) {
      hintsOf.delete(id);
      hintsOf.set(id, p.hints);
      // (the last few recordings' only: an index is up to megabytes of text, and is found again when missing)
      while (hintsOf.size > 4) hintsOf.delete(hintsOf.keys().next().value);
    }
    // the battles
    job.phase = "read";
    const plan = JSON.parse(plan_ranges(0, info.duration, m.jobs || workerCount(), SETTINGS.tail));
    const cfg = { label: m.name, hud: SETTINGS.hud, between: SETTINGS.between, crop: p.crop || null, white: p.white || 0, decoder: SETTINGS.decoder, epoch: startOf(m.name) };
    const done = new Array(plan.length).fill(0);
    const tRead = performance.now();
    let lastNote = 0;
    const note = () => {
      const now = performance.now();
      if (now - lastNote < 300) return;
      lastNote = now;
      const part = Math.min(1, done.reduce((a, b) => a + b, 0) / Math.max(1, info.duration));
      const el = (now - tRead) / 1000;
      // (the first seconds say little: the workers are still loading)
      progress(id, "read", part, { remaining: part > 0.03 && el > 4 ? el * (1 - part) / part : null, workers: plan.length });
    };
    progress(id, "read", 0, { workers: plan.length });
    const results = await Promise.all(plan.map((range, i) => readRange(job, m.file, p.hints || "", range, cfg, (d) => { done[i] = Math.min(d, range.end - range.start); note(); })));
    if (job.cancelled) throw new Cancelled();
    job.phase = "save";
    progress(id, "save", 0);
    const rec = Recording.merge(m.name, results.map(r => r.bytes));
    hold(id, rec);
    const sum = JSON.parse(rec.summary_json());
    const readSecs = (performance.now() - tRead) / 1000;
    const stats = {
      seconds: (performance.now() - t0) / 1000, read_seconds: readSecs, speed: info.duration / Math.max(0.001, readSecs), workers: plan.length,
      frames: results.reduce((a, r) => a + r.stats.frames, 0), hud_frames: results.reduce((a, r) => a + r.stats.hud_frames, 0),
      busy_ms: results.reduce((a, r) => a + r.stats.busy_ms, 0), decoded: results.reduce((a, r) => a + r.stats.decoded, 0),
    };
    // (no room left in the browser's storage is its own kind of failure: the reading itself was fine)
    try { await store.putAnalysis(id, rec.to_bytes(true)); } catch (e) { throw new Failed("storage", String(e && e.message || e)); }
    await updateRecord(id, { analysed: Date.now(), summary: { battles: sum.battles, wins: sum.wins, losses: sum.losses }, settings: { hud: SETTINGS.hud, between: SETTINGS.between, core: version() }, stats, positions: null, error: null });
    store.persist();
    job.reading = false;
    postMessage({ type: "read_done", id, summary: sum, stats });
    // the positions follow in their own line (a site without them: the reading is all there is)
    if ((await loadFeatures()).positions) queuePositions(job, rec, m.file, { hints: p.hints || "", crop: p.crop || null, white: p.white || 0 }, m.cpuPositions);
    else {
      jobs.delete(job.id);
      postMessage({ type: "finished", id: job.id });
    }
  } catch (e) {
    await ended(job, e);
  }
}

function queuePositions(job, rec, file, p, allowCpu) {
  job.phase = "positions_wait";
  posLane = posLane.then(async () => {
    if (jobs.get(job.id) !== job) return;
    try {
      if (job.cancelled) throw new Cancelled();
      await positions(job, rec, file, p, allowCpu);
      jobs.delete(job.id);
      postMessage({ type: "finished", id: job.id });
    } catch (e) {
      await ended(job, e);
    }
  });
}

// ------------------------------------------------------------------ 3. positions
// Battles on a stage with a 3D model get the player's position once a second (four times a
// second before a splat). The networks run on the GPU: two workers share it (their decoding and
// the work around the networks overlap). Without a GPU a fix takes seconds, and the pass is left
// to be started by hand.
async function positions(job, rec, file, p, allowCpu) {
  const stages = (await list("position/models/")).filter(k => k.endsWith("/model.json")).map(k => k.split("/")[2]);
  const hasNets = (await list("models/position/")).some(k => k.endsWith("lightglue_aliked.onnx"));
  const todo = stages.length && hasNets ? JSON.parse(rec.position_battles(stages)).filter(b => !b.done) : [];
  const all = stages.length && hasNets ? JSON.parse(rec.position_battles(stages)).length : 0;
  if (!todo.length) {
    await updateRecord(job.id, { positions: { done: all, of: all, state: all ? "done" : "none" } });
    return;
  }
  job.phase = "positions";
  let finished = all - todo.length;
  const total = all;
  const state = (s, extra) => updateRecord(job.id, { positions: { done: finished, of: total, state: s, ...(extra || {}) } });
  await state("running");
  progress(job.id, "positions", finished / total, { done: finished, of: total });
  const queue = todo.slice();
  const tStart = performance.now();
  let lastSave = performance.now(), dirty = false, skipped = null;
  const save = async (force) => {
    if (!dirty || (!force && performance.now() - lastSave < 20000)) return;
    dirty = false;
    lastSave = performance.now();
    await store.putAnalysis(job.id, rec.to_bytes(true));
  };
  const parts = new Map(); // battle index -> share done
  const runOne = () => new Promise((resolve) => {
    const w = spawn(job, "./pos_worker.js");
    let current = null;
    const next = () => {
      if (job.cancelled || skipped || !queue.length) { retire(job, w); resolve(); return; }
      current = queue.shift();
      w.postMessage({ type: "battle", id: job.id, index: current.index, file, hints: p.hints, crop: p.crop, white: p.white, battle: rec.battle_json(current.index), fps: SETTINGS.positionFps, decoder: SETTINGS.decoder });
    };
    w.onmessage = async (e) => {
      const m = e.data;
      if (m.type === "ready") {
        // (on the CPU a battle takes most of an hour: only when asked for)
        if (m.device !== "GPU" && !allowCpu) { skipped = "cpu"; retire(job, w); resolve(); return; }
        next();
      } else if (m.type === "battle_progress") {
        parts.set(m.index, m.part);
        const part = (finished + [...parts.values()].reduce((a, b) => a + b, 0)) / total;
        const el = (performance.now() - tStart) / 1000;
        const doneNow = part - (total - todo.length) / total;
        progress(job.id, "positions", part, { done: finished, of: total, remaining: doneNow > 0.02 ? el * (1 - part) / doneNow : null });
      } else if (m.type === "battle_done") {
        parts.delete(m.index);
        if (m.result && rec.attach_positions(m.result)) dirty = true;
        finished++;
        await save(false);
        await state("running");
        postMessage({ type: "positions", id: job.id, index: m.index, done: finished, of: total });
        next();
      } else if (m.type === "error") {
        // the networks cannot be started here
        skipped = "failed";
        retire(job, w);
        resolve();
      }
    };
    w.onerror = () => { skipped = skipped || "failed"; retire(job, w); resolve(); };
  });
  const n = Math.min(todo.length, 2);
  await Promise.all(Array.from({ length: n }, runOne));
  await save(true);
  if (job.cancelled) { await state("stopped"); throw new Cancelled(); }
  await state(skipped ? (skipped === "cpu" ? "no_gpu" : "failed") : "done");
  if (skipped) postMessage({ type: "positions_skipped", id: job.id, reason: skipped, done: finished, of: total });
}

// positions for a recording analysed before (the pass was stopped, or left out without a GPU)
async function positionsOnly(m) {
  const id = m.id;
  if (jobs.has(id)) return;
  const job = { id, cancelled: false, workers: new Set(), phase: "positions_wait" };
  jobs.set(id, job);
  progress(id, "positions", 0, { waiting: true });
  try {
    await boot();
    const rec = await recordingOf(id);
    if (!rec) throw new Failed("none", "");
    const r = await store.recording(id);
    // (without the index found when the file was read, the first worker to open it finds it again)
    queuePositions(job, rec, m.file, { hints: hintsOf.get(id) || "", crop: (r && r.crop) || null, white: (r && r.white) || 0 }, m.cpuPositions);
  } catch (e) {
    await ended(job, e);
  }
}

function cancel(id) {
  const job = jobs.get(id);
  if (!job) return;
  job.cancelled = true;
  // still waiting for its turn: gone at once
  if (job.phase === "wait" || job.phase === "positions_wait") {
    jobs.delete(id);
    postMessage({ type: "cancelled", id });
    return;
  }
  for (const w of job.workers) w.postMessage({ type: "cancel", id });
  // workers that do not answer (busy with a frame or a position) are stopped, and what waited on
  // them is told so through their error handler: otherwise the job never ended, the page kept
  // showing it running and the recordings after it never got their turn
  setTimeout(() => {
    for (const w of [...job.workers]) {
      w.terminate();
      job.workers.delete(w);
      if (typeof w.onerror === "function") w.onerror({ message: "stopped" });
    }
  }, 1500);
}

// ------------------------------------------------------------------ the page's requests
const reply = (rid, value, transfer) => postMessage({ type: "reply", rid, ...value }, transfer || []);

// A review for the page in parts, read here and not on the page: `head` (the review with each battle
// cut down to its index and times: the list, the playhead's battle) and each battle as text, which
// the page reads when it shows that battle. Asked again (`since`: the `token` of what the page
// holds), only the battles that changed come again (`changed`: their text, null for the others):
// a battle's positions found, the page reads that battle alone.
// (the page has one review on show: what was sent of the one before it is let go, megabytes of
// text a recording)
let sentReview = null; // { key, token, battles: [text] }
let reviewTokens = 0;
function reviewParts(key, json, since) {
  const r = JSON.parse(json);
  const bs = r.battles || [];
  const battles = bs.map((b) => JSON.stringify(b));
  r.battles = bs.map((b) => ({ view: { index: b.view.index }, t_intro: b.t_intro, t_start: b.t_start, t_end: b.t_end, t_result: b.t_result, t_scoreboard: b.t_scoreboard }));
  const last = sentReview && sentReview.key === key ? sentReview : null;
  const token = ++reviewTokens;
  sentReview = { key, token, battles };
  const head = JSON.stringify(r);
  if (last && since === last.token && last.battles.length === battles.length) {
    return { token, head, changed: battles.map((s, i) => (s === last.battles[i] ? null : s)) };
  }
  return { token, head, battles };
}

onmessage = async (e) => {
  const m = e.data;
  try {
    if (m.type === "analyse") {
      analyse(m);
    } else if (m.type === "positions") {
      positionsOnly(m);
    } else if (m.type === "cancel") {
      cancel(m.id);
    } else if (m.type === "review") {
      // a recording's review in a language (the analysis in storage, or the one just made); in
      // parts when asked (`parts`), else whole as text
      await boot();
      const rec = await recordingOf(m.id);
      if (!rec) { reply(m.rid, { error: "none" }); return; }
      const json = rec.review_json(m.lang);
      reply(m.rid, m.parts ? reviewParts(`rec ${m.id} ${m.lang}`, json, m.since) : { json });
    } else if (m.type === "session") {
      // a live session's review
      await boot();
      const s = await store.session(m.key);
      if (!s) { reply(m.rid, { error: "none" }); return; }
      const rec = Recording.load(await store.gunzip(s.file));
      const json = rec.review_json(m.lang);
      rec.free();
      reply(m.rid, { ...(m.parts ? reviewParts(`session ${m.key} ${m.lang}`, json, m.since) : { json }), started: s.started });
    } else if (m.type === "statink") {
      // every battle as the stat.ink payload it would be sent as, checked (a recording, or a live
      // session); `epoch`: the recording's start the player put in (ms, 0: none)
      await boot();
      let rec = null, own = false;
      if (m.kind === "session") {
        const s = await store.session(m.id);
        if (s) { rec = Recording.load(await store.gunzip(s.file)); own = true; }
      } else {
        rec = await recordingOf(m.id);
      }
      if (!rec) { reply(m.rid, { error: "none" }); return; }
      const json = rec.statink_json(m.epoch || 0);
      if (own) rec.free();
      reply(m.rid, { json });
    } else if (m.type === "import") {
      // an analysis file written by this app or by `s3 analyze`: a recording without its video
      await boot();
      const bytes = await store.gunzip(m.file);
      const rec = Recording.load(bytes);
      const sum = JSON.parse(rec.summary_json());
      const name = (sum.source || m.file.name || "").split(/[\\/]/).pop() || m.file.name;
      const id = store.recordingId(name, bytes.length, sum.created || "");
      hold(id, rec);
      await store.putAnalysis(id, bytes);
      await updateRecord(id, { name, size: null, modified: Date.parse(sum.created || "") || Date.now(), duration: null, analysed: Date.parse(sum.created || "") || Date.now(), summary: { battles: sum.battles, wins: sum.wins, losses: sum.losses }, settings: { core: sum.version || "" }, imported: m.file.name, error: null });
      reply(m.rid, { id, summary: sum });
    } else if (m.type === "busy") {
      await boot();
      reply(m.rid, { jobs: [...jobs.values()].map(j => ({ id: j.id, phase: j.phase })), core: version() });
    }
  } catch (err) {
    if (m.rid) reply(m.rid, { error: String(err && err.message || err) });
    else postMessage({ type: "failed", id: m.id, code: "read", detail: String(err && err.message || err) });
  }
};
