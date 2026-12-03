// The live page: the capture card's picture read as it plays, with the evaluation, the flow of the
// battle, the splat log, the gear and the advice beside it. The input is chosen in the game's place
// (nothing covers the rest of the page). When another page of this browser (or, with a local
// `s3 app`, the OBS page) is already analysing, its analysis can be shown here instead. Served by
// `s3 live --http`, the page shows that program's analysis and captures nothing itself.
// While this page captures, the other pages open in a new tab (the analysis goes on here, and
// coming back shows everything at once); leaving the page asks first; the language and the text
// size change in place.
// Options in the address: video=<part of the device name>, audio=<part of the name>|none,
// sound=1, pos=off|cpu (no stage positions | on the CPU), view=1 (show the other page's analysis).
import { SITE } from "./features.js";
import { startPage, prefs, query, pageUrl, textSize, relabelShell } from "./shell.js";
import { $, esc, setHtml, setHidden, setText } from "./dom.js";
import { t, setLang, localizeDom } from "./i18n.js";
import { render, rerender, setTextScale, setShown, battleOver } from "./dashboard.js";
import { mountPanels, ALL } from "./panels.js";
import { createEngine, devices, byName, bare, inputKinds, kindOf, deviceOption, lookText } from "./engine.js";
import { Subscriber, capturingHere } from "./link.js";
import { createRecorder, saveFile } from "./recorder.js";
import { isolate, host, appUrl } from "./env.js";
import { warmCore } from "./data.js";

let engine = null, sub = null;
let viewing = false, viewAge = null, running = false;
// `s3 live` is the one analysing (the page is served by it): what its input is doing, and the
// device it reads (`api/input`)
let native = false, nativeInput = "", nativeOk = false, nativeName = "";
// what device names say they are (inputs.json); the pictures the browser offers, best first
let KINDS = { virtual: [], camera: [], capture: [] }, videoList = [];
// which page the analysis on show comes from ("stream" | "live"), while viewing
let viewFrom = "stream";
// (the texts for another tab's live analysis, named in full so the catalog check sees them used)
const VIEW_LIVE = { "ui.status.viewing": "ui.status.viewing_live", "ui.mode.viewing": "ui.mode.viewing_live" };
const viewText = (k) => t(viewFrom === "live" ? VIEW_LIVE[k] || k : k);

// What a screen reader is told (one quiet place for it, `#say`): the status line and the recording
// line when what they say changes in kind (the analysis runs, the input is gone, a battle's
// recording begins, one is kept). The lines themselves change all the time (frames a second,
// megabytes written): read out at every change, they would never stop.
const told = {};
function tell(what, kind, text) {
  if (told[what] === kind) return;
  told[what] = kind;
  if (text) setText($("say"), text);
}

function status() {
  drawRec();
  let html, kind;
  if (viewing && native) {
    const live = viewAge != null && viewAge < 6000;
    kind = live && nativeOk ? "native " + nativeInput : live ? "native_no_input" : "native_wait";
    html = live && nativeOk ? `<span class="dot"></span>${esc(nativeInput || t("ui.status.viewing"))}` : `<span class="warn">${esc(live ? nativeInput || t("ui.status.no_input") : t("ui.status.native_wait"))}</span>`;
  } else if (viewing) {
    const live = viewAge != null && viewAge < 6000;
    kind = live ? "viewing " + viewFrom : "view_wait";
    html = live ? `<span class="dot"></span>${esc(viewText("ui.status.viewing"))}` : `<span class="warn">${esc(t("ui.status.view_wait"))}</span>`;
  } else if (engine.failed) {
    // (the analysis could not start, or stopped: said here for as long as the page stands)
    kind = engine.failed;
    html = `<span class="warn">${esc(t(engine.failed === "boot" ? "ui.status.boot_failed" : "ui.status.stopped"))}</span>`;
  } else if (!engine.started) { kind = "idle"; html = `<span class="meta">${esc(t("ui.status.idle"))}</span>`; }
  else if (!engine.ready) { kind = "loading"; html = `<span class="meta">${esc(t("ui.status.loading"))}</span>`; }
  else if (!engine.inputOk) { kind = "no_input"; html = `<span class="warn">${esc(t("ui.status.no_input"))}</span>`; }
  else { kind = "running " + engine.inputMsg; html = `<span class="dot"></span>${esc(t("ui.status.running", { n: engine.rate ? engine.rate.toFixed(0) : "-" }))} <span class="meta">${esc(engine.inputMsg)}</span>`; }
  // (asked for several times a second while viewing: written when it changed)
  setHtml($("status"), html);
  // ("analysing" is told once its speed is known)
  if (!kind.startsWith("running") || engine.rate) tell("status", kind, $("status").textContent);
}

function note(msg, bad) {
  const el = $("notes");
  // (the same thing said again, a save that fails every few seconds: it stands there already)
  if (el.lastElementChild && el.lastElementChild.textContent === msg) return;
  const li = document.createElement("li");
  li.textContent = msg;
  if (bad) li.className = "bad";
  el.appendChild(li);
  while (el.children.length > 4) el.firstChild.remove();
}

// the panels; 「新しいセッションを始める」 is there while this page's own session has battles
// (while a battle is on they are out of sight: not drawn, `hold`)
let shown = null;
function show(s) {
  shown = s;
  // (a new battle closes the finished one opened from the list)
  const b = s.battle;
  if (b && !b.finalized && liveIndex !== b.index) { liveIndex = b.index; opened = null; }
  hold(s);
  drawPanels(s);
  // (the battle being read is recorded while this page captures it)
  if (recorder && running && !viewing) recorder.follow(s);
  drawRec();
  setHidden($("new_session"), viewing || !(s.history || []).length);
  drawEnd(s);
  lookWarn(s);
}

// 「試合終了」: while a battle is open in the analysis on show (this page's, another tab's, or
// `s3 live`'s), it closes the battle by hand when its end was not read (a result screen missed,
// the next screen not taken for the lobby): closed as an automatic end closes it, with its review,
// advice and recording. Asked first: the rest of the battle is not read.
// (`ended`: the battle just ended, out of the button's sight until the state that says it closed)
let ending = false, ended = null;
function drawEnd(s) {
  const b = s && s.battle;
  if (!b || b.finalized || b.index !== ended) ended = null;
  setHidden($("end_battle"), !(b && !b.finalized && ended == null && (running || viewing)));
  $("end_battle").disabled = ending;
}
async function endBattle() {
  const b = shown && shown.battle;
  if (!b || b.finalized || ending) return;
  if (!confirm(t("lv.end.confirm", { n: b.index }))) return;
  ending = true;
  $("end_battle").disabled = true;
  let ok = null;
  try { ok = viewing ? await sub.endBattle() : await engine.endBattle(); } catch (e) { ok = null; }
  ending = false;
  if (ok === true) ended = b.index;
  if (shown) drawEnd(shown);
  if (ok === true) note(t("lv.end.done", { n: b.index }));
  else note(t(ok === false ? "lv.end.none" : "lv.end.failed"), ok !== false);
}

// A finished battle of the session opened from the list: its review in the panels in place of the
// battle under way (「いまの試合に戻る」 closes it). Its review data comes from this page's analysis,
// or from the page whose analysis this one shows (`detailOf`).
let opened = null, liveIndex = null, detailOf = null;
const drawPanels = (s) => render(s, { opened, canOpen: true });
async function openBattle(index) {
  if (!detailOf) return;
  const d = await detailOf(index);
  if (!d) return;
  opened = d;
  if (shown) drawPanels(shown);
}
function closeBattle() {
  opened = null;
  if (shown) drawPanels(shown);
}

// While a battle is on, the page shows only that it reads (and records): the analysis looked at
// during the battle would be the tool helping the player. The battle's review comes when it is over.
let holding = null;
function hold(s) {
  const b = s && s.battle;
  const on = !battleOver(s);
  document.body.classList.toggle("in-battle", on);
  setHidden($("battle_hold"), !on);
  const title = on ? t("lv.hold.title", { n: b.index }) : "";
  if (on && holding !== title) $("hold_title").textContent = title;
  holding = on ? title : null;
}

// ------------------------------------------------------------------ the battle's recording
// On: each battle this page reads is recorded from its intro to its result (recorder.js); the last
// one that ended is kept in this browser, to review beside its analysis or to save as a file.
let recorder = null, recLast = null, recKey = "";
const mb = (b) => (b / 1e6).toFixed(b < 1e7 ? 1 : 0);
// (drawn with every state and status: written only when something changed)
function drawRec() {
  if (!recorder) return;
  const r = recorder.recording;
  recLast = recorder.last;
  const parts = [];
  if (r) parts.push(t(r.hw ? "lv.rec.recording_hw" : "lv.rec.recording", { n: r.index, mb: mb(r.bytes) }));
  else if (recorder.enabled && running && !recorder.problem) parts.push(t("lv.rec.waiting"));
  if (recLast) parts.push(t("lv.rec.last", { n: recLast.index, mb: mb(recLast.size || 0) }));
  const text = parts.join(" ・ ");
  const key = JSON.stringify([recorder.enabled, text, recLast && recLast.name, recorder.problem, viewing || native]);
  if (key === recKey) return;
  recKey = key;
  $("rec_on").checked = recorder.enabled;
  $("rec_state").textContent = text;
  tell("rec", [r ? r.index : "", recLast ? recLast.name : "", parts.length].join("|"), text);
  $("rec_review").hidden = !recLast;
  $("rec_save").hidden = !recLast;
  $("rec_delete").hidden = !recLast;
  if (recLast) {
    const u = new URL(pageUrl("review.html"));
    u.searchParams.set("session", recLast.session);
    u.searchParams.set("b", recLast.index);
    $("rec_review").href = u.href;
  }
  $("rec_problem").hidden = !recorder.problem;
  $("rec_problem").textContent = recorder.problem;
  // (a page showing another page's analysis records nothing: the capturing page does)
  $("recbar").hidden = viewing || native;
}

// The input shows no game (a black or still picture, no screen of the game for minutes): said
// above the panels, with how to change it (this page's capture, or s3 live's)
function lookWarn(s) {
  const el = $("input_warn");
  const p = s && s.look && s.look.problem;
  if (!p || !(running || native)) { setHidden(el, true); return; }
  const name = (native ? nativeName : bare(engine.inputLabel)) || t("ui.look.this_input");
  const virt = kindOf(name, KINDS) === "virtual";
  setText($("input_warn_text"), lookText(p, name, virt, native ? "ui.look.fix_native" : "ui.look.fix"));
  setHidden(el, false);
}

// while this page captures, a link to another page opens a new tab: the analysis goes on here
function keepRunning(on) {
  for (const a of document.querySelectorAll(".appbar a[href], main a[href]")) {
    if (a.getAttribute("href").startsWith("#")) continue;
    if (on) { a.target = "_blank"; a.rel = "noopener"; } else { a.removeAttribute("target"); a.removeAttribute("rel"); }
  }
  $("newtab_note").hidden = !on;
}
let leaving = false;
// 「新しいセッションを始める」 was pressed before this load: a new session instead of the last one
let freshSession = false;

// ------------------------------------------------------------------ choosing the input
const setupHtml = () => `<div id="setup" role="group" aria-labelledby="setup_h">
  <h2 id="setup_h">${esc(t("lv.setup.title"))}</h2>
  <p class="intro" id="lv_lead">${esc(t("lv.setup.lead"))}</p>
  <div class="banner" id="relay_offer" hidden><span>${esc(t("ui.setup.relay"))}</span> <button id="view_relay" type="button">${esc(t("ui.setup.view_relay"))}</button></div>
  <p class="banner bad" id="setup_msg" role="alert" hidden></p>
  <div id="ask_box" hidden>
    <p id="ask_text">${esc(t("lv.setup.ask"))}</p>
    <div class="foot"><button class="primary" id="ask_devices" type="button"></button></div>
  </div>
  <form id="setup_form" hidden>
    <div class="grid">
      <div class="field"><label for="vdev">${esc(t("ui.setup.video"))}</label><select id="vdev" aria-describedby="vdev_note"></select></div>
      <div class="field"><label for="adev">${esc(t("ui.setup.audio"))}</label><select id="adev"></select></div>
      <div class="field"><label for="res">${esc(t("ui.setup.res"))}</label><select id="res"><option value="max">${esc(t("ui.setup.res.max"))}</option><option value="1080">1920×1080</option><option value="720">1280×720</option></select></div>
    </div>
    <p class="banner" id="vdev_note" hidden></p>
    <label class="check"><input type="checkbox" id="sound"> <span>${esc(t("ui.setup.sound"))}</span></label>
    <div class="foot">
      <button class="primary" id="start" type="submit">${esc(t("ui.setup.start"))}</button>
      <button id="rescan" type="button">${esc(t("lv.setup.rescan"))}</button>
      <button id="setup_close" type="button" class="quiet" hidden>${esc(t("ui.close"))}</button>
    </div>
  </form>
  <form id="native_form" hidden>
    <p class="intro" id="native_lead">${esc(t("lv.native.lead"))}</p>
    <div class="grid">
      <div class="field"><label for="ndev">${esc(t("ui.setup.video"))}</label><select id="ndev" aria-describedby="ndev_note"></select></div>
    </div>
    <p class="banner" id="ndev_note" hidden></p>
    <div class="foot">
      <button class="primary" id="nuse" type="submit">${esc(t("lv.native.use"))}</button>
      <button id="nrescan" type="button">${esc(t("lv.setup.rescan"))}</button>
      <button id="nclose" type="button" class="quiet">${esc(t("ui.close"))}</button>
    </div>
  </form>
  <p class="other" id="setup_other"><a href="./review.html" id="setup_review">${esc(t("ui.setup.review"))}</a></p>
</div>`;

function showSetup(on) {
  $("setup").hidden = !on;
  $("p_game").classList.toggle("choosing", on);
  // (the button that opens the box is there while the box is not; the one that closes it, while
  // there is a picture to go back to). Served by s3 live, the box chooses that program's input.
  $("open_setup").hidden = on;
  $("setup_close").hidden = !(running || viewing);
  for (const id of ["setup_form", "ask_box", "relay_offer", "setup_other"]) if (native) $(id).hidden = true;
  $("native_form").hidden = !native;
  $("lv_lead").hidden = native;
}

function setupMsg(text) {
  const el = $("setup_msg");
  el.textContent = text || "";
  el.hidden = !text;
}

// the devices into the form; which part of the box shows depends on what the browser tells
async function fillSetup(ask) {
  const d = await devices(ask);
  videoList = d.video;
  // (a page that showed another page's analysis is turned to the capture card: what the analysis
  // needs to start is asked for now; a page that captures asked for it as it opened, `main`)
  if (ask || d.named) warmCore();
  const vsel = $("vdev"), asel = $("adev");
  // (best first: capture cards, then the devices not known, webcams, virtual cameras marked as such)
  vsel.innerHTML = d.video.map((x, i) => deviceOption(x.deviceId, x.label || t("ui.setup.camera", { n: i + 1 }), x.virtual)).join("");
  asel.innerHTML = `<option value="">${esc(t("ui.setup.none"))}</option>` + d.audio.map((x, i) => deviceOption(x.deviceId, x.label || t("ui.setup.mic", { n: i + 1 }), false)).join("");
  const pick = (sel, list, want, saved) => {
    const x = byName(list, want) || (saved && list.find((y) => y.label === saved));
    if (x) sel.value = x.deviceId;
  };
  // (neither named in the address nor chosen before: the first, the best of them)
  pick(vsel, d.video, query.get("video"), prefs.get("video"));
  vdevNote();
  if (query.get("audio") === "none") asel.value = "";
  else pick(asel, d.audio, query.get("audio"), prefs.get("audio"));
  $("res").value = prefs.get("res") || "1080";
  $("sound").checked = query.get("sound") === "1" || (query.get("sound") == null && prefs.get("sound") === "1");
  // what to show: the form when the cards are known by name; the question when the browser has
  // not been asked yet; else why there is nothing to choose, with a button to look again
  const form = d.named, first = !form && !ask && !d.none && d.video.length > 0;
  $("setup_form").hidden = !form;
  $("ask_box").hidden = form || !!d.none;
  $("ask_text").hidden = !first;
  $("ask_devices").textContent = t(first ? "lv.setup.ask_button" : "lv.setup.rescan");
  setupMsg(d.none ? t("lv.setup.unsupported") : form || first ? "" : t(d.denied ? "lv.setup.denied" : "ui.setup.no_camera"));
  // (another page's analysis: this page's own, sent while it captures, is not offered)
  const live = sub ? await sub.latest() : { age: null };
  const other = live.from == null ? !running : live.from !== engine.publisher.id;
  $("relay_offer").hidden = viewing || !(other && live.age != null && live.age < 6000 && capturing(live.s));
  return d;
}

// a virtual camera chosen in the form: what it is, and that the capture card is the one to choose
function vdevNote() {
  const dev = videoList.find((x) => x.deviceId === $("vdev").value);
  const el = $("vdev_note");
  el.hidden = !(dev && dev.virtual);
  el.textContent = dev && dev.virtual ? t("lv.setup.virtual_note", { name: bare(dev.label) }) : "";
}

// ------------------------------------------------------------------ s3 live's input (served by it)
// The devices that program sees, best first, the one it reads, and why it reads that one
async function fillNative(refresh) {
  let r = null;
  try {
    const res = await fetch(appUrl("api/input" + (refresh ? "?refresh=1" : "")), { cache: "no-store" });
    if (res.ok) r = await res.json();
  } catch (e) { /* the program has gone */ }
  const sel = $("ndev");
  if (!r) { sel.innerHTML = ""; setupMsg(t("lv.native.unreachable")); return null; }
  nativeName = r.name || "";
  const list = r.devices || [];
  sel.innerHTML = list.map((x) => deviceOption(x.name, x.name, x.kind === "virtual")).join("");
  if (r.name && list.some((x) => x.name === r.name)) sel.value = r.name;
  setupMsg(r.error ? t("lv.native.failed", { err: r.error }) : r.how === "none" ? t(list.length ? "lv.native.none" : "lv.native.no_devices") : "");
  $("native_lead").textContent = r.file ? t("lv.native.file", { name: r.name || r.source || "" }) : t("lv.native.lead");
  ndevNote(list);
  return r;
}
function ndevNote(list) {
  const x = (list || []).find((d) => d.name === $("ndev").value);
  const el = $("ndev_note");
  el.hidden = !(x && x.kind === "virtual");
  el.textContent = x && x.kind === "virtual" ? t("lv.setup.virtual_note", { name: x.name }) : "";
}
let nativeList = [];
async function openNative(refresh) {
  showSetup(true);
  const r = await fillNative(refresh);
  nativeList = (r && r.devices) || [];
  return r;
}

async function start(videoId, audioId, res, sound, label) {
  leaveViewing();
  setupMsg("");
  $("start").disabled = true;
  $("start").textContent = t("lv.setup.opening");
  const err = await engine.startCapture(videoId, audioId, res, sound, label);
  $("start").disabled = false;
  $("start").textContent = t("ui.setup.start");
  // (the card could not be opened, or the analysis could not start: the card is let go, and the
  // box says why)
  if (err) { engine.stopCapture(); running = false; keepRunning(false); setupMsg(err); showSetup(true); return false; }
  running = true;
  keepRunning(true);
  engine.publisher.start();
  showSetup(false);
  return true;
}

// ------------------------------------------------------------------ another page's analysis
let snapUrl = null, viewRun = 0;
// Whether another page's last message says it is capturing: its analysis (a timeline), or, while it
// is starting, a note that its input works (a page whose capture card failed is not one to watch)
const capturing = (s) => !!s && (!!s.timeline || s.input_ok === true);

async function startViewing() {
  viewing = true;
  document.body.classList.add("viewing");
  engine.stopCapture();
  running = false;
  keepRunning(false);
  showSetup(false);
  $("new_session").hidden = true;
  $("mode_note").textContent = t(native ? "ui.mode.native" : "ui.mode.viewing");
  detailOf = (index) => sub.detail(index);
  // (one looking at a time: looking that was left and taken up again within a second does not
  // go on twice)
  const me = ++viewRun;
  // (a state already on show is not taken again: the other page sends a new one when it changed)
  let seen = null;
  const loop = async () => {
    if (!viewing || me !== viewRun) return;
    const { age, s } = await sub.latest();
    viewAge = age;
    if (s && s !== seen) {
      seen = s;
      nativeInput = s.input || ""; nativeOk = !!s.input_ok;
      if (s.page && s.page.layout && !native) {
        viewFrom = s.page.layout === "live" ? "live" : "stream";
        $("mode_note").textContent = viewText("ui.mode.viewing");
      }
      if (s.timeline) show(s);
    }
    status();
    setTimeout(loop, 400);
  };
  loop();
  const frames = async () => {
    if (!viewing || me !== viewRun) return;
    const blob = await sub.frame();
    if (blob) {
      const u = URL.createObjectURL(blob);
      $("snap").src = u;
      if (snapUrl) URL.revokeObjectURL(snapUrl);
      snapUrl = u;
    }
    setTimeout(frames, 1000);
  };
  frames();
}
function leaveViewing() {
  if (!viewing) return;
  viewing = false;
  document.body.classList.remove("viewing");
  $("mode_note").textContent = "";
  detailOf = (index) => engine.detail(index);
}

// ------------------------------------------------------------------ the panels
// The panels with the box for the input in the game's place, and what their controls do. Built
// again when the language changes (the capture's video element is kept).
function buildPanels() {
  const video = $("video");
  const open = $("setup") ? !$("setup").hidden : true;
  mountPanels($("stage"), ALL);
  if (video) $("video").replaceWith(video);
  $("p_game").querySelector(".inner").insertAdjacentHTML("afterbegin", setupHtml());
  $("setup_review").href = pageUrl("review.html");
  $("history").addEventListener("click", (ev) => { const b = ev.target.closest("button[data-i]"); if (b) openBattle(+b.dataset.i); });
  $("back").addEventListener("click", closeBattle);
  $("setup_form").addEventListener("submit", (ev) => {
    ev.preventDefault();
    const vsel = $("vdev"), asel = $("adev");
    // (the device's own name is kept, not the option's text with what it is)
    const vdev = videoList.find((x) => x.deviceId === vsel.value);
    const vlabel = vdev ? vdev.label : vsel.options[vsel.selectedIndex]?.text || "";
    const alabel = asel.value ? asel.options[asel.selectedIndex]?.text || "" : "";
    prefs.set("video", vlabel); prefs.set("audio", alabel); prefs.set("res", $("res").value); prefs.set("sound", $("sound").checked ? "1" : "0");
    engine.boot({ fresh: freshSession });
    start(vsel.value, asel.value, $("res").value, $("sound").checked, vlabel);
  });
  $("ask_devices").addEventListener("click", () => fillSetup(true));
  $("rescan").addEventListener("click", () => fillSetup(true));
  $("setup_close").addEventListener("click", closeSetup);
  $("setup").addEventListener("keydown", (ev) => { if (ev.key === "Escape" && !$("setup_close").hidden) { ev.preventDefault(); closeSetup(); } });
  $("view_relay").addEventListener("click", startViewing);
  $("vdev").addEventListener("change", vdevNote);
  $("ndev").addEventListener("change", () => ndevNote(nativeList));
  $("native_form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const name = $("ndev").value;
    if (!name) return;
    $("nuse").disabled = true;
    let err = "";
    try {
      const r = await fetch(appUrl("api/input"), { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ video: name }) });
      if (!r.ok) err = (await r.text()) || String(r.status);
    } catch (e) { err = t("lv.native.unreachable"); }
    $("nuse").disabled = false;
    if (err) { setupMsg(t("lv.native.failed", { err })); return; }
    nativeName = name;
    setupMsg("");
    showSetup(false);
    $("open_setup").focus();
  });
  $("nrescan").addEventListener("click", () => openNative(true));
  $("nclose").addEventListener("click", closeSetup);
  return open;
}
const closeSetup = () => { showSetup(false); $("open_setup").focus(); };

// another language, without loading again: the texts, the panels, the analysis' own texts
async function relabel(code) {
  const got = await setLang(code);
  localizeDom();
  relabelShell();
  query.delete("lang");
  for (const a of document.querySelectorAll(".appbar a[data-page], main a[data-page]")) a.href = pageUrl(a.dataset.page);
  const open = buildPanels();
  keepRunning(running);
  showSetup(open);
  if (!$("setup").hidden) await fillSetup(false);
  if (viewing) $("mode_note").textContent = native ? t("ui.mode.native") : viewText("ui.mode.viewing");
  engine.setLang(got);
  show(shown || {});
  status();
}

// ------------------------------------------------------------------ the page
async function main() {
  // shared memory for the position networks' CPU fallback: the host's headers or the service
  // worker (one reload on the first visit)
  await isolate();
  setTextScale(textSize());
  // (what device names say they are: asked for with the page's texts, not after them)
  const kinds = inputKinds();
  await startPage({ title: "nav.live", onLang: relabel, onTextSize: (v) => { setTextScale(v); rerender(); } });
  KINDS = await kinds;
  // (no panel but the game's is in sight while a battle is on)
  setShown(() => !document.body.classList.contains("in-battle"));
  // the panels first: the engine plays the capture in the game panel's video
  buildPanels();
  // (before the first battle: every panel says what it will show)
  show({});
  sub = new Subscriber();
  engine = createEngine({
    page: "live", video: $("video"),
    // (a site without the positions never starts their networks)
    positions: SITE.positions && query.get("pos") !== "off", posCpu: query.get("pos") === "cpu",
    onState: (s) => { if (!viewing) show(s); },
    onNote: note,
    onStatus: status,
    // the capture stopped (the card was unplugged, another program took it): choose again
    onProblem: async (msg) => {
      if (!msg) return;
      if (recorder) recorder.stop();
      running = false;
      showSetup(true);
      await fillSetup(false);
      setupMsg(msg);
    },
    // The analysis stopped while it ran (the status line and a note say so, and that the page is
    // to be loaded again): nothing is read any more, so the battle's recording ends, the other
    // pages open in this tab again, and leaving the page asks nothing.
    onStopped: () => {
      if (recorder) recorder.stop();
      running = false;
      keepRunning(false);
    },
  });
  detailOf = (index) => engine.detail(index);
  recorder = createRecorder({
    stream: () => (running ? engine.stream : null),
    now: () => engine.now(),
    session: () => engine.session && engine.session.key,
    onChange: drawRec,
  });
  recorder.enabled = prefs.get("record") === "1";
  $("rec_on").addEventListener("change", () => { prefs.set("record", $("rec_on").checked ? "1" : "0"); recorder.enabled = $("rec_on").checked; });
  $("rec_save").addEventListener("click", () => { if (recLast) saveFile(recLast); });
  $("rec_delete").addEventListener("click", () => { if (recLast && confirm(t("lv.rec.delete_confirm", { n: recLast.index }))) recorder.discard(); });
  // (a recording the page did not finish, when it was closed while recording, is not kept)
  recorder.load();
  // 「新しいセッション」 was pressed before this load: start one instead of going on with the last
  try { freshSession = sessionStorage.getItem("s3.fresh") === "1"; sessionStorage.removeItem("s3.fresh"); } catch (e) { /* no storage */ }
  // leaving the page stops the analysis: the browser asks first (the other pages open in a new tab)
  window.addEventListener("beforeunload", (ev) => {
    if (running && !leaving) { ev.preventDefault(); ev.returnValue = ""; }
  });
  // (the keyboard's focus goes into the box and back to the button that opened it)
  $("input_warn_fix").addEventListener("click", () => $("open_setup").click());
  $("open_setup").addEventListener("click", async () => {
    if (native) {
      await openNative(false);
      $("setup_h").scrollIntoView({ block: "nearest" });
      $("ndev").focus();
      return;
    }
    showSetup(true);
    await fillSetup(false);
    $("setup_h").scrollIntoView({ block: "nearest" });
    const first = [$("vdev"), $("ask_devices")].find((el) => el.offsetParent !== null);
    if (first) first.focus();
  });
  $("end_battle").addEventListener("click", endBattle);
  $("new_session").addEventListener("click", () => {
    if (!confirm(t("ui.sess.new_confirm"))) return;
    try { sessionStorage.setItem("s3.fresh", "1"); } catch (e) { /* no storage: the session goes on */ }
    leaving = true;
    location.reload();
  });
  status();
  // served by `s3 live`: its analysis is what there is to see (the capture card is its own)
  const h = await host();
  if (h && h.native) {
    native = true;
    startViewing();
    // nothing to read yet (no capture card found, none chosen): the program's devices to choose from
    const r = await fillNative(false);
    nativeList = (r && r.devices) || [];
    if (r && (r.how === "none" || r.error)) showSetup(true);
    return;
  }
  showSetup(true);

  if (query.get("view") === "1") { startViewing(); return; }
  // another page is capturing (the stream page, a live page in another tab): its analysis here,
  // the whole battle so far (opening the card a second time would fight it for the device);
  // 「入力の設定」 still lets this page capture on its own
  if (!query.get("video")) {
    // (a capturing page of this browser holds a lock and answers a watcher within a moment: its
    // answer is waited for; with no such page there is nobody to wait for. Where the browser
    // does not tell, a short wait as before. A page in another browser is asked through `s3 app`.)
    const here = await capturingHere();
    if (here !== false) await sub.heard(here ? 1000 : 350);
    const live = await sub.latest();
    if (live.age != null && live.age < 6000 && capturing(live.s)) { startViewing(); return; }
  }
  // (this page is the one to capture: what the analysis needs to start is asked for now, while the
  // player chooses the card, and waits in the browser's cache when 「開始」 is pressed; never where
  // the browser asks to save data, and only on a built site: data.js `warmCore`)
  warmCore();
  const d = await fillSetup(false);
  // the card used last time is there (and no other page is capturing): go on at once
  const live = await sub.latest();
  if (live.age != null && live.age < 6000) return;
  const named = query.get("video") || prefs.get("video");
  const dev = byName(d.video, query.get("video")) || (prefs.get("video") ? d.video.find((x) => x.label === prefs.get("video")) : null);
  // (a virtual camera chosen before is not started by itself: the form says what it is; one named
  // in the address is)
  if (named && dev && (!dev.virtual || query.get("video"))) {
    engine.boot({ fresh: freshSession });
    await start(dev.deviceId, $("adev").value, $("res").value, $("sound").checked, dev.label);
  }
}
main();
