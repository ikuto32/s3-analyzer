// The live analysis of a page: capture (getUserMedia) -> worker (the analysis core in
// WebAssembly) -> the dashboard state, and what the page shares with the app's other pages
// (link.js). The live page (live.js) and the OBS page (stream.js) run one each.
// Everything runs in the page; the site is static files (env.js).
import { t, currentLang, catalogJson } from "./i18n.js";
import { host, appUrl } from "./env.js";
import { Publisher } from "./link.js";
import { esc } from "./dom.js";

// What a device's name says it is (inputs.json, the same list s3 live uses): "virtual" (a
// program's output, such as OBS Virtual Camera: never chosen or started by itself), "camera" (a
// webcam), "capture" (a capture card: chosen first), or "" (not known). Rank: capture 3, not
// known 2, camera 1, virtual 0.
let KINDS = null;
const loadKinds = () => KINDS || (KINDS = fetch(appUrl("inputs.json")).then((r) => r.json()).catch(() => ({ virtual: ["virtual"], camera: ["webcam"], capture: ["capture"] })));
export async function inputKinds() { return loadKinds(); }
export function kindOf(label, kinds) {
  const n = (label || "").toLowerCase();
  for (const k of ["virtual", "camera", "capture"]) if ((kinds[k] || []).some((w) => n.includes(w))) return k;
  return "";
}
const RANK = { capture: 3, "": 2, camera: 1, virtual: 0 };
const rankOf = (kind) => RANK[kind] ?? 2;

// readings a second: the HUD's, and the frames for the position estimate (on a site with stage models)
const HUD_FPS = 10, CAMERA_FPS = 15;
// (twice the HUD's rate: from a 60 fps card the HUD is read every 0.1 s exactly, as the recording
// reader reads it; the analyzer reads each at the next slot of its rate, `Analyzer::feed`)
const SEND_FPS = 2 * HUD_FPS;
// a session goes on after the page is loaded again within this long of its last battle
const RESUME_MS = 3 * 3600 * 1000;
// the worker is asked this often whether it is there; one that has not answered for PING_GONE_MS
// is gone (see `boot`)
const PING_EVERY_MS = 3000, PING_GONE_MS = 10000;

/// A device's name without the "(vid:pid)" the browser adds.
export const bare = (label) => (label || "").replace(/\s*\([0-9a-f]{4}:[0-9a-f]{4}\)\s*$/i, "").trim();
/// A device as an option of a select (a virtual camera marked as such).
export const deviceOption = (value, name, virtual) => `<option value="${esc(value)}">${esc(name + (virtual ? t("ui.setup.virtual_suffix") : ""))}</option>`;

// (what is wrong with the picture, named in full so the catalog check sees the texts used)
const LOOK = { dark: "ui.look.dark", still: "ui.look.still", no_game: "ui.look.no_game" };
/// What is wrong with the input's picture (`look.problem`: dark, still, no game for minutes), the
/// input by its name, whether it is a virtual camera, and how to change it (`fixId`).
export function lookText(problem, name, virtual, fixId) {
  return [t(LOOK[problem] || "ui.look.no_game", { input: name }), virtual ? t("ui.look.virtual") : "", t(fixId)].filter(Boolean).join(" ");
}
/// A device by its name (as saved: without the suffix) or by part of it.
export function byName(list, name) {
  if (!name) return null;
  const n = bare(name).toLowerCase();
  return list.find((d) => bare(d.label).toLowerCase() === n) || list.find((d) => d.label.toLowerCase().includes(n)) || null;
}

/// The capture devices: `{ video, audio, named }` (`named`: the browser tells their names, which
/// it does once the page may use a camera). `ask`: ask for that first (the browser shows its
/// own question; needs a click); `o.audio`: for the sound devices too.
export async function devices(ask, o = {}) {
  if (!navigator.mediaDevices || !navigator.mediaDevices.enumerateDevices) return { video: [], audio: [], named: false, none: true };
  let ds = await navigator.mediaDevices.enumerateDevices();
  let denied = false;
  if (ask && ds.some((d) => !d.label)) {
    try { const s = await navigator.mediaDevices.getUserMedia({ video: true, audio: !!o.audio }); s.getTracks().forEach((tr) => tr.stop()); } catch (e) { denied = e && e.name === "NotAllowedError"; }
    ds = await navigator.mediaDevices.enumerateDevices();
  }
  // the pictures best first (capture cards, then the ones not known, webcams, virtual cameras),
  // each with what it is
  const kinds = await loadKinds();
  const video = ds.filter((d) => d.kind === "videoinput")
    .map((d, i) => { const type = d.label ? kindOf(d.label, kinds) : ""; return { deviceId: d.deviceId, groupId: d.groupId, kind: d.kind, label: d.label, type, virtual: type === "virtual", rank: rankOf(type), i }; })
    .sort((a, b) => b.rank - a.rank || a.i - b.i);
  const audio = ds.filter((d) => d.kind === "audioinput");
  return { video, audio, named: video.some((d) => d.label), denied };
}

// the best mode the card has at 50+ frames a second ("max"), or about 1080p / 720p
async function openMedia(videoId, audioId, res, onNote) {
  const base = videoId ? { deviceId: { exact: videoId } } : {};
  const tries = res === "max" ? [[3840, 2160], [2560, 1440], [1920, 1080]].map(([w, h]) => ({ ...base, width: { exact: w }, height: { exact: h }, frameRate: { min: 50, ideal: 60 } })) : [];
  const h = res === "720" ? 720 : 1080;
  tries.push({ ...base, width: { ideal: h * 16 / 9 }, height: { ideal: h }, frameRate: { ideal: 60 } });
  const audio = audioId ? { deviceId: { exact: audioId }, echoCancellation: false, noiseSuppression: false, autoGainControl: false } : false;
  let err = null;
  for (const v of tries) {
    try { return await navigator.mediaDevices.getUserMedia({ video: v, audio }); } catch (e) {
      err = e;
      if (e.name === "OverconstrainedError") continue;
      // the sound device may be the one that failed: try the picture alone
      if (audio) { try { const s = await navigator.mediaDevices.getUserMedia({ video: v, audio: false }); onNote(t("ui.cap.audio_failed", { err: e.message || e.name })); return s; } catch (e2) { err = e2; } }
      break;
    }
  }
  throw err;
}

/// The engine of a page. `o`:
///   page      "live" | "stream" (told to the other pages)
///   video     the <video> the capture plays in
///   positions false: no stage positions; posCpu: on the CPU even with a GPU
///   onState(state)   a new dashboard state
///   onNote(msg, bad) something the player should read
///   onStatus()       the status line may have changed (ready, input, frames a second, `failed`)
///   onProblem(msg)   the capture cannot run (shown where the game would be)
///   onStopped(kind)  the analysis could not start ("boot") or stopped ("stopped"): once
export function createEngine(o) {
  const video = o.video;
  const diag = [];
  let worker = null, ready = false, busy = false, frames = 0, rateT = performance.now(), rate = 0;
  // "" | "boot" | "stopped": the analysis could not start, or stopped (the worker ended or does
  // not answer, the core broke on a frame)
  let failed = "";
  // the session the worker analyses: { key, started, epoch, resumed } (`epoch`: the wall-clock
  // time in ms of the session's time 0; frames are timed from it, so a session taken up again
  // goes on where its clock is)
  let session = null, whenReady = null, lastState = null, pagePos = null;
  let stream = null, inputOk = false, inputMsg = "", inputLabel = "", inputVirtual = false, piped = false, scheduled = false, lastSent = 0;
  const pending = new Map();
  let reqId = 0;
  const ask = (msg) => new Promise((res) => { const id = ++reqId; pending.set(id, res); worker.postMessage({ ...msg, id }); });
  const remember = (msg) => { diag.push(msg); if (diag.length > 50) diag.shift(); };
  const note = (msg, bad) => { remember(msg); o.onNote(msg, !!bad); };
  // The analysis could not start or stopped: said once, in the page's words (what the worker or
  // the browser said of it is kept with the notes the other pages can read, not shown), and the
  // page is told: the live page says so and waits for the player, the stream page starts again.
  const failText = () => t(failed === "boot" ? "ui.warn.boot_failed" : "ui.warn.stopped");
  let readyDone = null;
  function fail(kind, why) {
    if (failed) return;
    failed = kind;
    if (why) remember(String(why));
    // (what is left of the worker goes, and the capture with it: nothing reads the card any more,
    // and another program or page may open it)
    stopCapture();
    try { if (worker) worker.terminate(); } catch (e) { /* gone */ }
    note(failText(), true);
    // (a capture waiting for the core to be ready is let go: it hears why)
    if (readyDone) readyDone();
    o.onStatus();
    if (o.onStopped) o.onStopped(kind);
  }

  const publisher = new Publisher({
    // which page sends and how its position worker is doing: a browser source in OBS has no
    // console to look at
    page: () => ({ layout: o.page, session: session && session.key, pos: pagePos, notes: diag.slice(-12), webgpu: "gpu" in navigator, isolated: self.crossOriginIsolated === true }),
    detail: (index) => (worker && ready ? ask({ type: "detail", index }) : null),
    battles: () => (worker && ready ? ask({ type: "battles", readings: false }) : null),
    endBattle: () => endBattle(),
    snapshot: async () => {
      if (!video.videoWidth) return null;
      const bmp = await createImageBitmap(video, { resizeWidth: 640, resizeHeight: 360, resizeQuality: "medium" });
      const c = new OffscreenCanvas(640, 360);
      c.getContext("2d").drawImage(bmp, 0, 0);
      bmp.close();
      return c.convertToBlob({ type: "image/jpeg", quality: 0.72 });
    },
  });

  /// The player's 「試合終了」: the open battle closed now (true), or none was open (false).
  function endBattle() {
    return worker && ready && !failed ? ask({ type: "end_battle" }) : Promise.resolve(false);
  }

  // a battle finished (with a local host: the session's file is written there too)
  async function battlesDone(json) {
    let idx = [];
    try { idx = JSON.parse(json).battles.map((b) => b.index); } catch (e) { return; }
    const err = await publisher.battles(json, session.key, idx);
    if (err) note(t("ui.save.failed", { err }), true);
  }

  /// Start the analysis core (once). `fresh`: a new session instead of going on with the last.
  function boot({ fresh } = {}) {
    if (worker) return whenReady;
    let resolveReady;
    whenReady = new Promise((r) => { resolveReady = r; });
    readyDone = resolveReady;
    worker = new Worker(new URL("./worker.js", import.meta.url), { type: "module" });
    worker.onmessage = (e) => {
      const m = e.data;
      if (m.type === "ready") {
        ready = true;
        session = m.session;
        if (session.resumed) { note(t("ui.session.resumed", { n: session.resumed })); publisher.shareAll(); }
        if (inputMsg) worker.postMessage({ type: "input", ok: inputOk, msg: inputMsg });
        o.onStatus();
        resolveReady();
      } else if (m.type === "done") { busy = false; frames++; }
      else if (m.type === "state") {
        lastState = JSON.parse(m.state);
        if (m.pos) pagePos = m.pos;
        // (how the positions are doing: the map says why it shows none)
        lastState.page = { ...(lastState.page || {}), pos: pagePos };
        o.onState(lastState);
        publisher.state(m.state);
      } else if (m.type === "battles") {
        if (m.json && !m.id) battlesDone(m.json);
        if (m.id && pending.has(m.id)) { pending.get(m.id)(m.json); pending.delete(m.id); }
      } else if (m.type === "detail") {
        if (pending.has(m.id)) { pending.get(m.id)(m.json ? JSON.parse(m.json) : null); pending.delete(m.id); }
      } else if (m.type === "ended") {
        if (pending.has(m.id)) { pending.get(m.id)(!!m.ok); pending.delete(m.id); }
      } else if (m.type === "pong") { pongAt = performance.now(); }
      else if (m.type === "boot_failed") { fail("boot", m.msg); }
      else if (m.type === "stopped") { fail("stopped", m.msg); }
      else if (m.type === "warn" || m.type === "error") {
        // (by the text's id; one without an id is kept with the notes, not shown as it came)
        if (m.id) note(t(m.id, m.params), m.type === "error");
        else if (m.msg) remember(m.msg);
      } else if (m.type === "log" || m.type === "pos_timing") {
        diag.push(m.type === "log" ? m.msg : `pos ${Math.round(m.ms)} ms`);
        if (diag.length > 50) diag.shift();
      }
    };
    // (the worker's script could not be had, or it threw outside a request)
    worker.onerror = (e) => fail(ready ? "stopped" : "boot", e.message || "worker error");
    // A worker the browser ended (out of memory) says nothing, and one that hangs neither: once
    // it is ready it is asked every few seconds, and answers within a moment even while it reads
    // frames. One that has left a question unanswered for 10 s is taken for gone. Not while it
    // starts (its files may take longer than that to come on a slow line), and not across a time
    // the page itself did not run: a page in the background or put to sleep runs its timers late,
    // and the answer may be waiting behind them; the question is asked again then.
    let pingAt = 0, pongAt = 0, tick = 0;
    setInterval(() => {
      if (failed || !ready) return;
      const now = performance.now();
      const late = tick && now - tick > 3 * 1000;
      tick = now;
      if (late) pingAt = 0;
      if (pingAt && pongAt < pingAt) { if (now - pingAt >= PING_GONE_MS) fail("stopped", "the analysis worker does not answer"); return; }
      if (pingAt && now - pingAt < PING_EVERY_MS) return;
      pingAt = now;
      worker.postMessage({ type: "ping" });
    }, 1000);
    const lang = currentLang();
    host().then((h) => {
      worker.postMessage({ type: "boot", cfg: {
        hudFps: HUD_FPS, cameraFps: CAMERA_FPS, positions: o.positions !== false, posCpu: !!o.posCpu, lang, catalog: lang === "ja" || lang === "en" ? "" : catalogJson(),
        now: Date.now(), resumeMs: fresh ? 0 : RESUME_MS, hostBattles: !!(h && h.relay),
      } });
    });
    // (the page going away keeps the battle under way: a page loaded again goes on with it)
    window.addEventListener("pagehide", () => worker.postMessage({ type: "pagehide" }));
    setInterval(() => {
      const now = performance.now();
      rate = frames / ((now - rateT) / 1000);
      frames = 0; rateT = now;
      o.onStatus();
    }, 2000);
    o.onStatus();
    return whenReady;
  }

  function setInput(ok, msg) {
    inputOk = ok; inputMsg = msg;
    if (worker && ready) worker.postMessage({ type: "input", ok, msg });
    publisher.note(msg, ok);
    o.onStatus();
  }

  // the page's clock at the session's time 0 (performance.now() units; negative for a session
  // taken up again)
  const t0 = () => session.epoch - performance.timeOrigin;

  function stopCapture() {
    if (piped && worker) worker.postMessage({ type: "unpipe" });
    piped = false;
    if (stream) { stream.getTracks().forEach((tr) => tr.stop()); stream = null; }
    video.srcObject = null;
  }

  /// Open the capture device and analyse it. Resolves to an empty text when it runs, to what went
  /// wrong (for the player) when it does not.
  async function startCapture(videoId, audioId, res, sound, label) {
    // (the analysis could not start, or has stopped: the card is not opened for nothing)
    if (failed) return failText();
    stopCapture();
    inputLabel = label || "";
    inputVirtual = kindOf(inputLabel, await loadKinds()) === "virtual";
    try {
      stream = await openMedia(videoId, audioId, res, note);
    } catch (e) {
      const name = e && e.name;
      const why = name === "NotAllowedError" ? t("ui.cap.denied") : name === "NotReadableError" ? t("ui.cap.busy") : name === "NotFoundError" || name === "OverconstrainedError" ? t("ui.cap.gone") : (e && (e.message || e.name)) || "";
      const msg = t("ui.cap.open_failed", { label, err: why });
      // (told where the game would be; kept for the other pages' view of this one)
      remember(msg);
      o.onProblem(msg);
      setInput(false, t("ui.cap.cannot_open", { label }));
      return msg;
    }
    // (the analysis could not start, or stopped, while the card was being opened: it is let go
    // again; the same after the picture has started, below. A video whose picture was taken away
    // meanwhile is not asked to play again: it would wait for one for ever.)
    if (failed) { stopCapture(); return failText(); }
    video.srcObject = stream;
    video.muted = !sound;
    await video.play().catch(async () => { if (!video.srcObject) return; video.muted = true; await video.play().catch(() => {}); });
    if (failed) { stopCapture(); return failText(); }
    const vt = stream.getVideoTracks()[0];
    const st = vt.getSettings ? vt.getSettings() : {};
    setInput(true, t("ui.cap.input", { label }) + (st.width ? ` ${st.width}×${st.height}` + (st.frameRate ? ` ${Math.round(st.frameRate)}fps` : "") : ""));
    o.onProblem("");
    for (const tr of stream.getVideoTracks()) tr.onended = () => { setInput(false, t("ui.cap.ended", { label })); remember(t("ui.cap.ended", { label })); o.onProblem(t("ui.cap.ended", { label })); };
    // frames are timed on the session's clock: known once the analyzer is ready
    await boot();
    // (the core could not start, or has stopped: no frame goes to it; the page is told why)
    if (failed) return failText();
    if (stream && stream.getVideoTracks()[0] === vt && !pipe(vt)) schedule();
    return "";
  }

  // frames to the worker: at most SEND_FPS a second, and only when it is free
  async function onFrame(now) {
    if (ready && !failed && !busy && inputOk && now - lastSent >= 1000 / SEND_FPS - 4 && video.videoWidth) {
      busy = true;
      lastSent = now;
      try {
        const bitmap = await createImageBitmap(video, { resizeWidth: 1280, resizeHeight: 720, resizeQuality: "medium" });
        worker.postMessage({ type: "frame", t: (now - t0()) / 1000, bitmap }, [bitmap]);
      } catch (e) {
        busy = false;
      }
    }
    schedule();
  }
  // the track's frames straight into the worker (no rendering loop, so a hidden tab keeps going)
  function pipe(track) {
    if (!("MediaStreamTrackProcessor" in window) || !track) return false;
    try {
      const proc = new MediaStreamTrackProcessor({ track });
      worker.postMessage({ type: "stream", readable: proc.readable, fps: SEND_FPS, origin: session.epoch }, [proc.readable]);
      piped = true;
      return true;
    } catch (e) {
      return false;
    }
  }
  function schedule() {
    if (piped || scheduled || !stream) return;
    scheduled = true;
    const go = (now) => { scheduled = false; onFrame(now); };
    if (video.requestVideoFrameCallback) video.requestVideoFrameCallback(go);
    else requestAnimationFrame(go);
  }

  return {
    boot, startCapture, stopCapture, setInput, publisher, endBattle,
    detail: (index) => ask({ type: "detail", index }),
    setLang(lang) { if (worker) worker.postMessage({ type: "lang", lang, catalog: lang === "ja" || lang === "en" ? "" : catalogJson() }); },
    get started() { return !!worker; },
    get ready() { return ready; },
    /// "" | "boot" | "stopped": the analysis could not start, or stopped
    get failed() { return failed; },
    get inputOk() { return inputOk; },
    get inputMsg() { return inputMsg; },
    /// the name of the device being read (as the page chose it)
    get inputLabel() { return inputLabel; },
    /// the capture's stream (null while none runs): what the recorder records
    get stream() { return stream; },
    /// the session's time now (seconds: the analysis' times)
    now() { return session ? (performance.now() - t0()) / 1000 : 0; },
    /// whether that device is a virtual camera (a program's output)
    get inputVirtual() { return inputVirtual; },
    get rate() { return rate; },
    get session() { return session; },
  };
}
