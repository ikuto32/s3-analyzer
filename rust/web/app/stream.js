// The OBS browser source: the capture and the data panels on a 1920x1080 stage, laid out as saved
// (the layout editor, layout.html). It analyses what it captures and shares that with the other
// pages. Its layout can be edited in place: OBS shows a browser source without any way to click on
// it except through its "Interact" window; moving the pointer over the page there (nothing else
// ever does) brings up a button, the E key opens the editor directly, and the editor opens over the
// stage (it is on the stream while it is open).
// Options in the address: l=<layout code> (a layout made in another browser), video=, audio=,
// sound=, pos=off|cpu, new=1.
import { SITE, loadFeatures } from "./features.js";
import { startPage, query } from "./shell.js";
import { $ } from "./dom.js";
import { t, setLang, localizeDom } from "./i18n.js";
import { render, rerender } from "./dashboard.js";
import { mountPanels, ALL } from "./panels.js";
import { normalize, presetLayout } from "./layout_model.js";
import { applyLayout, fitStage, fitText, mountStage } from "./stage.js";
import { loadLayout, watchLayout } from "./layout_store.js";
import { createEngine, devices, byName, bare, lookText } from "./engine.js";
import { isolate } from "./env.js";

let engine = null, L = null;
// the editor opened over the stage (its module, once loaded)
let edMod = null, editOn = false;

// a message over the game's place (the stream page has no other place for one): what keeps the
// capture from running, else what is wrong with its picture (look.rs)
let capMsg = "", lookMsg = "";
function gameMsg(msg) {
  capMsg = msg || "";
  drawMsg();
}
function drawMsg() {
  const el = $("gamemsg");
  const msg = capMsg || lookMsg;
  el.textContent = msg;
  el.classList.toggle("on", !!msg);
}

// The analysis could not start, or stopped (its worker ended, the core broke on a frame). Nobody
// is at an OBS source to read a message or to press anything, and a message would be on the
// stream: the page loads itself again, quietly. The session goes on where it was (a battle under
// way is kept for two minutes), the layout opens the capture again. At once the first time; when
// it fails again soon after, 15 s later, then 30 s, then every minute, until the analysis has run
// for two minutes. (How often and when last is kept in this source's session storage; where that
// cannot be kept, a minute each time: never one load after the other.)
const AGAIN = "s3.stream.again";
function startAgain() {
  let n = 0, kept = true;
  try {
    const r = JSON.parse(sessionStorage.getItem(AGAIN) || "null");
    if (r && Date.now() - r.at < 10 * 60000) n = r.n;
    sessionStorage.setItem(AGAIN, JSON.stringify({ n: n + 1, at: Date.now() }));
  } catch (e) { kept = false; }
  const wait = !kept ? 60000 : n === 0 ? 1000 : Math.min(60000, 15000 * 2 ** (n - 1));
  setTimeout(() => location.reload(), wait);
}

// the stage is drawn at most four times a second (OBS renders it into every video frame)
let showTimer = null, showDue = null;
function show(s) {
  showDue = s;
  const p = s && s.look && s.look.problem;
  const name = bare(engine ? engine.inputLabel : "") || t("ui.look.this_input");
  const next = p ? lookText(p, name, engine && engine.inputVirtual, "ui.look.fix_stream") : "";
  if (next !== lookMsg) { lookMsg = next; drawMsg(); }
  if (showTimer) return;
  showTimer = setTimeout(() => { showTimer = null; if (showDue) { render(showDue); fitText(); } }, 250);
}

async function main() {
  await isolate();
  // (what the site has decides the panels: no map, no positions on the public site)
  await loadFeatures();
  L = normalize(await loadLayout({ address: true }) || presetLayout("big"));
  await startPage({ lang: L.lang, title: "ui.obs.title" });
  mountStage(L);
  const capKey = (c) => JSON.stringify([c.video || "", c.audio || "", c.res || "max", c.sound !== false]);
  let current = null, retry = null;
  // The capture is opened again every 5 s for as long as it does not run (nobody is at an OBS source
  // to press anything): the card may be plugged in later, OBS may let go of it, and a picture that
  // broke off in the middle (the card unplugged and put back, the PC woken up) comes back too.
  const again = () => {
    clearTimeout(retry);
    retry = setTimeout(() => { if (current === capKey(L.capture || {}) && !engine.inputOk) capture(); }, 5000);
  };
  engine = createEngine({
    page: "stream", video: $("video"),
    positions: SITE.positions && query.get("pos") !== "off", posCpu: query.get("pos") === "cpu",
    onState: show,
    onNote: () => {},
    onStatus: () => {},
    onProblem: (msg) => { gameMsg(msg); if (msg) again(); },
    onStopped: startAgain,
  });
  engine.boot({ fresh: query.get("new") === "1" });
  engine.publisher.start();
  // (the analysis has run for two minutes: the next time it stops, the page starts again at once)
  setTimeout(() => { if (engine.ready && !engine.failed) { try { sessionStorage.removeItem(AGAIN); } catch (e) { /* no storage */ } } }, 120000);

  const capture = async () => {
    const c = L.capture || {};
    current = capKey(c);
    const want = query.get("video") || c.video;
    if (!want) {
      gameMsg(t("ui.cap.none_chosen"));
      engine.setInput(false, t("ui.cap.none_chosen_short"));
      return;
    }
    const d = await devices(true);
    const dev = byName(d.video, want);
    // OBS Virtual Camera (or any virtual camera) inside OBS: OBS's own output would come back in
    // (a picture of the stream page itself); not opened
    if (dev && dev.virtual && window.obsstudio) {
      gameMsg(t("ui.cap.virtual_in_obs", { name: bare(dev.label) }));
      engine.setInput(false, t("ui.cap.virtual_in_obs_short", { name: bare(dev.label) }));
      return;
    }
    if (!dev) {
      // (kept trying: the card may be plugged in later, or OBS may let go of it)
      gameMsg(t("ui.cap.not_found", { want }) + (d.named ? "" : t("ui.cap.obs_flag")));
      engine.setInput(false, t("ui.cap.not_found_short", { want }));
      again();
      return;
    }
    const aud = query.get("audio") === "none" ? null : byName(d.audio, query.get("audio") || c.audio);
    const sound = query.get("sound") != null ? query.get("sound") === "1" : c.sound !== false;
    const err = await engine.startCapture(dev.deviceId, aud ? aud.deviceId : "", c.res || "max", sound, bare(dev.label));
    if (err) again();
  };
  // the layout changed (another page of this browser, the local host's file, or the editor in
  // this page): apply it; a changed input reopens the capture
  const adopt = (nl) => {
    const n = normalize(nl);
    if (!query.get("lang") && (n.lang || "ja") !== (L.lang || "ja")) {
      setLang(n.lang).then((got) => { localizeDom(); remount(); engine.setLang(got); });
    }
    L = n;
    applyLayout(L);
    rerender();
    fitText();
    if (capKey(L.capture || {}) !== current) capture();
  };
  // the panels' own texts in another language: their markup again, the capture kept
  const remount = () => {
    const video = $("video");
    const msg = $("gamemsg").textContent;
    mountPanels($("stage"), ALL);
    $("video").replaceWith(video);
    gameMsg(msg);
    applyLayout(L);
    rerender();
    fitText();
    if (editOn && edMod) edMod.reframe();
  };
  watchLayout(adopt, null);
  editing(() => L, adopt, remount);
  capture();
}

function editing(getLayout, adopt, remount) {
  const bar = $("obsbar");
  let hideTimer = null;
  const showBar = () => {
    if (editOn) return;
    bar.hidden = false;
    clearTimeout(hideTimer);
    hideTimer = setTimeout(() => { bar.hidden = true; }, 4000);
  };
  window.addEventListener("pointermove", showBar);
  window.addEventListener("keydown", (ev) => {
    if (editOn || ev.ctrlKey || ev.metaKey || ev.altKey) return;
    if (ev.key === "e" || ev.key === "E") open();
    else if (ev.key === "Tab") showBar();
  });
  bar.addEventListener("focusin", () => { clearTimeout(hideTimer); });
  const close = () => {
    editOn = false;
    document.body.classList.remove("editing");
    if (edMod) edMod.stopEditor();
    fitStage();
    rerender();
  };
  const open = async () => {
    if (editOn) return;
    editOn = true;
    bar.hidden = true;
    document.body.classList.add("editing");
    edMod = edMod || await import("./editor.js");
    await edMod.startEditor(getLayout(), { embedded: true, onSaved: adopt, onClose: close, remount });
    fitStage();
    rerender();
  };
  $("obs_edit").addEventListener("click", open);
}

main();
