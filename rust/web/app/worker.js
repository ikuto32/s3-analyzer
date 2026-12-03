// The analyzer (the s3 analysis core compiled to WebAssembly) in a worker: frames come in as
// ImageBitmaps or straight from the capture track, the dashboard state goes out as JSON. The
// session's battles are kept in the browser's storage from here (IndexedDB, `store.js`), so a
// page loaded again takes its session up where it was.
import init, { Analyzer, set_data_file, version } from "./pkg/s3_web.js";
import { Timeline } from "./clock.js";
import { handCore } from "./data.js";
import * as store from "./store.js";

const W = 1280, H = 720;
let an = null;
let ctx = null;
// The core threw while it read a frame: it is not to be trusted with another (a panic leaves it
// in no state to go on). The page is told once that the analysis stopped; frames that still come
// are closed unread.
let broken = false;
function broke(err) {
  if (broken) return;
  broken = true;
  postMessage({ type: "stopped", msg: String(err && err.message || err) });
}
let lastSeq = -1;
let lastPost = 0;
let battles = 0;
let cfg = {};
// the session this worker analyses: { key, started, epoch }
let session = null;

const pad = (n) => String(n).padStart(2, "0");
const stamp = (ms) => { const d = new Date(ms); return `${d.getFullYear()}${pad(d.getMonth() + 1)}${pad(d.getDate())}_${pad(d.getHours())}${pad(d.getMinutes())}${pad(d.getSeconds())}`; };

// One page analyses a session at a time: the worker that holds the session's lock. A second page
// capturing at the same time gets a session of its own.
function lockSession(key) {
  if (!navigator.locks) return Promise.resolve(true);
  return new Promise((resolve) => {
    navigator.locks.request("s3.session." + key, { ifAvailable: true }, (lock) => {
      resolve(!!lock);
      // held until the worker ends
      return lock ? new Promise(() => {}) : undefined;
    }).catch(() => resolve(true));
  });
}

// The session to go on with: the last one when it is recent (the page was loaded again: OBS
// restarted, the browser source refreshed), else a new one starting now. A session whose first
// battle is still under way has no file yet: its open battle is what is kept of it.
async function chooseSession(c) {
  const fresh = { key: stamp(c.now), started: c.now, epoch: c.now, resume: null };
  if (c.resumeMs > 0) {
    try {
      const last = (await store.sessions()).find((s) => s.epoch && s.battles > 0);
      const live = (await store.lives()).find((h) => h.epoch);
      const pick = live && (!last || live.updated >= last.updated)
        ? { key: live.key, started: live.started, epoch: live.epoch, updated: live.updated, rec: last && last.key === live.key ? last : await store.session(live.key) }
        : last ? { key: last.key, started: last.started, epoch: last.epoch, updated: last.updated, rec: last } : null;
      if (pick && c.now - pick.updated < c.resumeMs && await lockSession(pick.key)) {
        return { key: pick.key, started: pick.started, epoch: pick.epoch, resume: pick.rec || null };
      }
    } catch (e) { /* no storage: a new session */ }
  }
  // (two sessions started in the same second: the later one gets another name)
  for (let i = 0; i < 5 && !(await lockSession(fresh.key)); i++) fresh.key = stamp(c.now) + "_" + (i + 2);
  return fresh;
}

async function boot(c) {
  cfg = c;
  await init({ module_or_path: new URL("./pkg/s3_web_bg.wasm", import.meta.url) });
  // the data the analysis reads: glyph fonts, the stage index, the HUD and evaluation models,
  // weapon icons; stages with a 3D model (positions: the position worker runs the networks)
  const core = await handCore(set_data_file, { positions: c.positions !== false, onNote: (k, n) => { if (k === "icons") postMessage({ type: "log", msg: `weapon icons: ${n}` }); } });
  const miss = (p) => core.missing.includes(p);
  if (miss("stage/stages.json")) postMessage({ type: "warn", id: "ui.warn.no_stages" });
  if (miss("models/hud/gear_icons.json")) postMessage({ type: "warn", id: "ui.warn.no_gear_model" });
  if (miss("models/eval/live.json")) postMessage({ type: "warn", id: "ui.warn.no_eval_model" });
  session = await chooseSession(c);
  an = new Analyzer(c.hudFps, c.cameraFps, session.key, core.stages, session.epoch);
  // the language of the texts the analysis writes (death advice, names)
  if (c.catalog) an.add_catalog(c.lang, c.catalog);
  an.set_lang(c.lang || "ja");
  let resumed = 0;
  if (session.resume) {
    try {
      resumed = an.restore(await store.gunzip(session.resume.file));
      battles = an.battle_count();
      // (what the storage holds is what was just taken up: nothing to write until it changes)
      savedRev = an.session_rev();
      lastRecord = session.resume;
    } catch (e) {
      postMessage({ type: "log", msg: "the stored session could not be taken up: " + (e.message || e) });
    }
  }
  await resumeLive(c);
  posInfo.stages = core.stages.length;
  if (core.stages.length) startPositions(c.posCpu === true);
  ctx = new OffscreenCanvas(W, H).getContext("2d", { willReadFrequently: true });
  postMessage({ type: "ready", version: version(), session: { key: session.key, started: session.started, epoch: session.epoch, resumed } });
  if (resumed || liveIndex) postState(true);
}

// ------------------------------------------------------------------ the open battle in storage
// While a battle goes on, its state and a piece with the readings since the last one are kept
// every few seconds (and as the page goes away), so a page loaded again in the middle of it goes
// on with the same battle; what was not read meanwhile shows as a gap.
const LIVE_EVERY_MS = 3000;
// how long after the last keeping the battle is gone on with (a reload, OBS switching scenes or
// refreshing its source, the browser restarted); later, the battle so far is closed as it was read
const LIVE_RESUME_MS = 120000;
// an open battle of another session kept longer than this (a session is gone on with for 3 hours)
const LIVE_STALE_MS = 3 * 3600 * 1000;
let liveIndex = 0, liveSaved = 0, liveBusy = false, liveLast = 0;
async function saveLive(force) {
  if (!an || !session || liveBusy) return;
  const now = Date.now();
  if (!force && now - liveLast < LIVE_EVERY_MS) return;
  liveLast = now;
  const index = an.live_index();
  liveBusy = true;
  try {
    if (index !== liveIndex) {
      // the battle ended (the session's file has it) or another began: what was kept goes
      if (liveIndex) await store.clearLive(session.key);
      liveIndex = index;
      liveSaved = 0;
    }
    if (!index) return;
    // (the state and the new readings as they are now: taken together, before anything is awaited)
    const n = an.live_reading_count();
    const piece = n > liveSaved ? { from: liveSaved, json: an.live_readings_json(liveSaved) } : null;
    const state = an.live_state_json();
    await store.putLive({ key: session.key, started: session.started, epoch: session.epoch, index, n, updated: now, state: await store.gzip(state) }, piece);
    liveSaved = n;
  } catch (e) {
    postMessage({ type: "warn", id: "ui.warn.store_failed", params: { err: String(e && e.message || e) } });
  } finally {
    liveBusy = false;
  }
}
// The open battle an earlier page kept: gone on with when it is recent, else closed as it was read
// (it lands in the session's battles); open battles of sessions too old to go on with go.
async function resumeLive(c) {
  try {
    // (another session's, past the time a session is gone on with: another tab's stays)
    for (const h of await store.lives()) {
      if (h.key !== session.key && c.now - h.updated > LIVE_STALE_MS) await store.clearLive(h.key);
    }
    const kept = c.resumeMs > 0 ? await store.getLive(session.key) : null;
    if (!kept) return;
    const { head, pieces } = kept;
    let taken = false;
    if (head.index === an.battle_count() + 1) {
      const state = new TextDecoder().decode(await store.gunzip(head.state));
      const readings = "[" + pieces.map((p) => p.trim().slice(1, -1)).filter((x) => x.trim()).join(",") + "]";
      taken = an.resume_live(state, readings);
    }
    if (taken && c.now - head.updated <= LIVE_RESUME_MS) {
      liveIndex = head.index;
      liveSaved = head.n;
      postMessage({ type: "log", msg: "went on with battle " + head.index + " (" + head.n + " readings kept)" });
      return;
    }
    if (taken) {
      // away too long: the battle so far is closed as it was read
      an.finish();
      battles = an.battle_count();
      await persist();
    }
    await store.clearLive(session.key);
  } catch (e) {
    postMessage({ type: "log", msg: "the open battle could not be taken up: " + (e.message || e) });
  }
}

// ------------------------------------------------------------------ the session in storage
// The session's file is written when its finished battles changed (`session_rev`: a battle closed,
// or its scoreboard, its gear panel or its X power came in after it), not every time something on
// screen did: a file holds every battle with its readings, a megabyte a battle. The record also
// says when its page last ran (`updated`: a page loaded again goes on with a session that is not
// older than 3 hours), so between changes the record as it was last written is put again with the
// time (`touch`), which costs no analysis.
let saving = false, saveAgain = false, savedRev = -1, saveTimer = null, lastRecord = null;
const TOUCH_MS = 300000;
async function persist() {
  if (!an || !session || !an.battle_count()) return;
  if (saving) { saveAgain = true; return; }
  // (taken before the file: what changes while it is written is written the next time)
  const rev = an.session_rev();
  if (rev === savedRev) return;
  saving = true;
  try {
    const bytes = an.battles_file(true);
    const sum = JSON.parse(an.session_summary());
    const rec = { key: session.key, started: session.started, updated: Date.now(), epoch: session.epoch, battles: sum.battles, wins: sum.wins, losses: sum.losses, file: await store.gzip(bytes) };
    await store.putSession(rec);
    lastRecord = rec;
    savedRev = rev;
    store.persist();
  } catch (e) {
    postMessage({ type: "warn", id: "ui.warn.store_failed", params: { err: String(e && e.message || e) } });
  } finally {
    saving = false;
    if (saveAgain) { saveAgain = false; persist(); }
  }
}
async function touch() {
  if (saving || !lastRecord || Date.now() - lastRecord.updated < TOUCH_MS) return;
  try {
    lastRecord = { ...lastRecord, updated: Date.now() };
    await store.putSession(lastRecord);
  } catch (e) { /* the next save tells */ }
}
// what comes in after a battle was closed (its scoreboard, the gear panel, the X power) is kept too
setInterval(() => {
  if (!an || !battles || pumpingBattle()) return;
  if (an.session_rev() !== savedRev) persist();
  else touch();
}, 30000);
const pumpingBattle = () => { try { return JSON.parse(an.stats_json()).scene === "Battle"; } catch (e) { return false; } };

// ------------------------------------------------------------------ positions
let pos = null, posReady = false, posBusy = false;
// how the position worker is doing (sent with every state, shared with the other pages: an OBS
// browser source shows no console)
const posInfo = { stages: 0, ready: false, device: "", jobs: 0, skipped: 0, done: 0, fixes: 0, ms: null, error: "" };
function startPositions(cpu) {
  pos = new Worker(new URL("./pos_worker.js" + (cpu ? "?pos=cpu" : ""), import.meta.url), { type: "module" });
  pos.onmessage = (e) => {
    const m = e.data;
    if (m.type === "ready") {
      posReady = true;
      posInfo.ready = true;
      posInfo.device = m.device;
      postMessage({ type: "log", msg: `positions: ${m.device}` });
    } else if (m.type === "result") {
      posBusy = false;
      posInfo.done++;
      try { posInfo.fixes += JSON.parse(m.fixes).length; } catch (err) { /* not a list */ }
      if (an) an.position_result(m.stage, m.fixes);
    } else if (m.type === "timing") {
      posInfo.ms = Math.round(m.ms);
      postMessage({ type: "pos_timing", ms: m.ms });
    } else {
      if (m.type === "error") posInfo.error = m.msg || m.id || "error";
      postMessage(m);
    }
  };
  pos.onerror = (e) => {
    posInfo.error = e.message || "error";
    postMessage({ type: "error", id: "ui.warn.pos_stopped", params: { err: posInfo.error } });
  };
}
// after a frame was analysed: the localisation it asked for goes to the position worker
function positionJob(rgba) {
  if (!an || !pos) return;
  const job = an.position_job();
  if (!job) return;
  const j = JSON.parse(job);
  posInfo.jobs++;
  if (!posReady || posBusy) { posInfo.skipped++; an.position_result(j.stage, "[]"); return; }
  posBusy = true;
  const copy = new Uint8Array(rgba).buffer;
  pos.postMessage({ type: "job", t: j.t, stage: j.stage, resets: j.resets, rgba: copy }, [copy]);
}

// A battle that closed is kept in the browser before the pages show it closed: a page shut as soon
// as it shows the battle's end (or the player's tab closed then) still has it. The states wait for
// that save (a save already under way first), 5 s at most.
let holding = false;
async function saved() {
  while (saving) await new Promise((r) => setTimeout(r, 20));
  await persist();
}
function postState(force) {
  if (holding) return;
  const seq = an.state_seq();
  const now = performance.now();
  if (!force && (seq === lastSeq || now - lastPost < 120)) return;
  const n = an.battle_count();
  if (n !== battles) {
    battles = n;
    holding = true;
    Promise.race([saved(), new Promise((r) => setTimeout(r, 5000))]).finally(() => { holding = false; postState(true); });
    // the scoreboard and the gear panel come in the minute after the battle: keep them too
    clearTimeout(saveTimer);
    saveTimer = setTimeout(persist, 75000);
    // (a local host writes the session as a file too: the page hands it on)
    postMessage({ type: "battles", count: n, json: cfg.hostBattles ? an.battles_json(false) : "" });
    return;
  }
  lastSeq = seq;
  lastPost = now;
  postMessage({ type: "state", state: an.state_json(), pos: posInfo });
}

// frames from a video track: analysed when due (`fps`), the rest closed at once; the stream drops
// frames on its own while one is being analysed. One time line across tracks (`clock.js`): a
// reopened capture card goes on with the session's time instead of starting again at 0.
// A pipe let go (the capture stopped, another taken up) is read to its end with each frame closed
// unread: frames left in it would be dropped by the browser unclosed (its warning on the page). It
// ends as soon as the page stops the track; one that does not within 3 s is cancelled.
let pumping = null;
const clock = new Timeline();
async function pump(readable, fps, origin) {
  const reader = readable.getReader();
  const me = {};
  pumping = me;
  clock.track(origin);
  let last = -1e9, leftAt = 0;
  try {
    for (;;) {
      if (pumping !== me && !leftAt) {
        leftAt = performance.now();
        setTimeout(() => reader.cancel().catch(() => {}), 3000);
      }
      const { value: frame, done } = await reader.read();
      if (done) break;
      if (pumping !== me) { frame.close(); continue; }
      let img = null, t = 0;
      try {
        t = clock.at(frame.timestamp / 1e6, performance.timeOrigin + performance.now());
        if (!an || broken || t - last < 1 / fps - 0.004 && t >= last) continue;
        last = t;
        ctx.drawImage(frame, 0, 0, W, H);
      } finally {
        frame.close();
      }
      img = ctx.getImageData(0, 0, W, H);
      try {
        const a = performance.now();
        an.feed(t, img.data, W, H);
        positionJob(img.data);
        const ms = performance.now() - a;
        postState(false);
        postMessage({ type: "done", ms });
        saveLive(false);
      } catch (err) {
        // (the pipe is read on, its frames closed unread: it is not left to fill up)
        broke(err);
      }
    }
  } catch (err) {
    // (the pipe itself broke while it was the one being read: nothing more comes through it)
    if (pumping === me) broke(err);
  } finally {
    try { reader.releaseLock(); } catch (e) { /* closed */ }
  }
}

onmessage = async (e) => {
  const m = e.data;
  try {
    if (m.type === "ping") {
      // (the page asks whether this worker is still there: `engine.js`)
      postMessage({ type: "pong" });
    } else if (m.type === "boot") {
      await boot(m.cfg);
    } else if (m.type === "frame") {
      if (!an || broken) { m.bitmap.close(); postMessage({ type: "done" }); return; }
      ctx.drawImage(m.bitmap, 0, 0, W, H);
      m.bitmap.close();
      const img = ctx.getImageData(0, 0, W, H);
      const a = performance.now();
      an.feed(m.t, img.data, W, H);
      positionJob(img.data);
      const ms = performance.now() - a;
      postState(false);
      postMessage({ type: "done", ms });
      saveLive(false);
    } else if (m.type === "stream") {
      pump(m.readable, m.fps || 15, m.origin);
    } else if (m.type === "unpipe") {
      pumping = null;
    } else if (m.type === "input") {
      if (an) { an.set_input(m.ok, m.msg); postState(true); }
    } else if (m.type === "lang") {
      if (an) { if (m.catalog) an.add_catalog(m.lang, m.catalog); an.set_lang(m.lang || "ja"); postState(true); }
    } else if (m.type === "detail") {
      const d = an ? an.battle_detail_json(m.index) : "";
      postMessage({ type: "detail", id: m.id, json: d });
    } else if (m.type === "battles") {
      postMessage({ type: "battles", count: an ? an.battle_count() : 0, json: an ? an.battles_json(!!m.readings) : "", id: m.id });
    } else if (m.type === "end_battle") {
      // the player's 「試合終了」: the open battle closed as an automatic end closes it; the pages
      // hear it with the state after it is kept (`postState`), and the open battle kept for a page
      // loaded again goes (`saveLive`)
      const ok = !!an && !broken && an.end_battle();
      if (ok) {
        while (liveBusy) await new Promise((r) => setTimeout(r, 20));
        postState(true);
        await saveLive(true);
      }
      postMessage({ type: "ended", id: m.id, ok });
    } else if (m.type === "pagehide") {
      // the page goes away (loaded again, closed): the battle under way is kept as it is now
      await saveLive(true);
    }
  } catch (err) {
    const msg = String(err && err.message || err);
    // The page hears what this means for the player, not the error as it came: the analysis could
    // not start; it stopped (a frame the core broke on); or a question could not be answered (the
    // page is not left waiting for the answer, and the reason is kept with its notes).
    if (m.type === "boot") postMessage({ type: "boot_failed", msg });
    else if (m.type === "frame") { broke(err); postMessage({ type: "done" }); }
    else {
      postMessage({ type: "log", msg: `${m.type}: ${msg}` });
      if (m.type === "detail") postMessage({ type: "detail", id: m.id, json: "" });
      else if (m.type === "battles" && m.id) postMessage({ type: "battles", count: 0, json: "", id: m.id });
      else if (m.type === "end_battle") postMessage({ type: "ended", id: m.id, ok: false });
    }
  }
};
