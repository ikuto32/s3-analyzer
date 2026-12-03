// The review page: recordings are chosen in the browser and read in full before their review
// opens (as fast and as accurately as this computer goes, not in real time; no recording is ever
// uploaded: only battles the player sends to stat.ink leave the browser, review_statink.js),
// and each battle is reviewed next to the recording. The charts and lists are the dashboard's
// panels for the battle on show; a click on a chart, on a death or on a big swing shows that
// moment, the evaluation and the map follow the playhead, and the battle on show follows it too.
//   review.html                         the recordings and the live sessions kept in this browser
//   review.html?rec=<id>&b=<n>&t=<s>    a recording read here: battle n, at s seconds of the video
//   review.html?session=<key>           a live session (no video: the playhead is a clock of its own;
//                                       a battle the live page recorded plays its recording)
//   review.html?host=<id>               a recording read by the local `s3 app` (only when it serves the site)
// Its parts: review_reading.js (the job worker, the files), review_library.js (the list),
// review_host.js (the local s3 app's recordings), review_open.js (a review opened),
// review_player.js (the playhead), review_charts.js (the panels and the charts), review_lives.js
// (life by life); what they share is review_state.js.
import { saveFile as saveRecording } from "./recorder.js";
import { setSeek, setTextScale } from "./dashboard.js";
import { t } from "./i18n.js";
import { startPage, query as q, textSize } from "./shell.js";
import { $ } from "./dom.js";
import { mountPanels } from "./panels.js";
import { host, isolate } from "./env.js";
import { S } from "./review_state.js";
import { pickRecordings, addFiles, importAnalysis, exportRecording, exportSession, running } from "./review_reading.js";
import { hostPick, hostAction, setHostInfo, refreshHost } from "./review_host.js";
import { showLibrary, recAction, sessAction, READING } from "./review_library.js";
import { readAgain, selectBattle, openReview } from "./review_open.js";
import { relink, useVideo, seek_, video, follow, onTime, head, noVideo, step, nextBattle } from "./review_player.js";
import { chartClicks, drawBattle } from "./review_charts.js";
import { stepLife, playLife } from "./review_lives.js";
import { wireSend } from "./review_statink.js";

// ------------------------------------------------------------------ wiring
function wire() {
  $("pick").addEventListener("click", pickRecordings);
  $("pick_input").addEventListener("change", () => {
    addFiles([...$("pick_input").files].map(file => ({ file, handle: null })));
    $("pick_input").value = "";
  });
  $("import").addEventListener("click", () => $("import_input").click());
  $("import_input").addEventListener("change", async () => {
    for (const f of [...$("import_input").files]) await importAnalysis(f);
    $("import_input").value = "";
  });
  $("host_pick").addEventListener("click", hostPick);
  $("to_library").addEventListener("click", showLibrary);
  $("reanalyse").addEventListener("click", readAgain);
  $("export").addEventListener("click", () => {
    if (S.src && S.src.kind === "rec") exportRecording(S.src.id, S.src.name);
    else if (S.src && S.src.kind === "session") exportSession(S.src.id);
  });
  wireSend();
  $("relink").addEventListener("click", relink);
  $("save_live").addEventListener("click", () => { if (S.liveRec) saveRecording(S.liveRec.meta); });
  $("relink_input").addEventListener("change", () => {
    const f = $("relink_input").files[0];
    $("relink_input").value = "";
    if (f) useVideo(f, null);
  });
  $("library").addEventListener("click", ev => {
    const b = ev.target.closest("button[data-act]");
    const tr = ev.target.closest("tr[data-id]");
    if (!b || !tr) return;
    const id = tr.dataset.id, act = b.dataset.act;
    if (tr.dataset.src === "rec") recAction(id, act);
    else if (tr.dataset.src === "session") sessAction(id, act);
    else hostAction(id, act);
  });
  // recordings dropped on the list
  const drop = $("drop");
  const hasFiles = ev => ev.dataTransfer && [...ev.dataTransfer.types].includes("Files");
  drop.addEventListener("dragover", ev => { if (hasFiles(ev)) { ev.preventDefault(); drop.classList.add("over"); } });
  drop.addEventListener("dragleave", () => drop.classList.remove("over"));
  drop.addEventListener("drop", async ev => {
    if (!hasFiles(ev)) return;
    ev.preventDefault();
    drop.classList.remove("over");
    // (the handles must be asked for before the event is over)
    const waits = [...ev.dataTransfer.items].filter(i => i.kind === "file").map(i => {
      const file = i.getAsFile();
      const h = i.getAsFileSystemHandle ? i.getAsFileSystemHandle().catch(() => null) : Promise.resolve(null);
      return h.then(handle => ({ file, handle: handle && handle.kind === "file" ? handle : null }));
    });
    addFiles((await Promise.all(waits)).filter(x => x.file));
  });
  // a file dropped anywhere else must not replace the page
  window.addEventListener("dragover", ev => { if (hasFiles(ev)) ev.preventDefault(); });
  window.addEventListener("drop", ev => { if (hasFiles(ev)) ev.preventDefault(); });

  $("history").addEventListener("click", ev => {
    const btn = ev.target.closest("button[data-i]");
    if (!btn || !S.rec) return;
    const b = S.rec.battles.find(x => x.view.index === +btn.dataset.i);
    if (b) selectBattle(b, true);
  });
  setSeek(time => seek_(time, true));
  document.addEventListener("click", ev => {
    const b = ev.target.closest("button.seek[data-t]");
    if (b) seek_(+b.dataset.t, true);
  });
  chartClicks("flow");
  chartClicks("ev_curve");
  video.addEventListener("play", follow);
  video.addEventListener("seeked", onTime);
  // (animation frames stop in a hidden tab: the video's own time updates keep the panels following)
  video.addEventListener("timeupdate", onTime);
  // a recording this browser reads but does not play: the review goes on without the picture
  video.addEventListener("error", () => { if (head.video && S.src && video.getAttribute("src")) noVideo("cannot_play"); });
  $("vp_play").addEventListener("click", () => { if (head.paused()) head.play(); else head.pause(); });
  $("vp_pos").addEventListener("input", () => seek_(+$("vp_pos").value, false));
  $("vp_rate").addEventListener("change", () => { head.rate = +$("vp_rate").value || 1; });
  document.addEventListener("keydown", ev => {
    if ($("session").hidden || ev.ctrlKey || ev.metaKey || ev.altKey) return;
    const tag = (ev.target.tagName || "").toLowerCase();
    if (["input", "select", "textarea"].includes(tag)) return;
    // the player's own controls take the keys while it has the focus
    if (ev.target === video && ["Space", "ArrowLeft", "ArrowRight"].includes(ev.code)) return;
    if (ev.code === "Space" && tag !== "button") { ev.preventDefault(); if (head.paused()) head.play(); else head.pause(); }
    else if (ev.code === "ArrowLeft") { ev.preventDefault(); step(-1, !ev.shiftKey); }
    else if (ev.code === "ArrowRight") { ev.preventDefault(); step(1, !ev.shiftKey); }
    else if (ev.key === "[") nextBattle(-1);
    else if (ev.key === "]") nextBattle(1);
    else if (ev.key === ",") stepLife(-1);
    else if (ev.key === ".") stepLife(1);
  });
  let resizeT = null;
  window.addEventListener("resize", () => { clearTimeout(resizeT); resizeT = setTimeout(() => { if (S.cur && !$("session").hidden) drawBattle(); }, 150); });
  // a reading in progress is lost with the page
  window.addEventListener("beforeunload", ev => {
    if ([...running.values()].some(j => READING.includes(j.phase))) { ev.preventDefault(); ev.returnValue = ""; }
  });
}

async function init() {
  // (shared memory for the position networks without a GPU: a host that does not send the
  // headers for it gets them from the service worker, after one reload; so before anything else.
  // A worker slower than this serves the next load: the page is not loaded again once it is up)
  await isolate(1500);
  setTextScale(textSize());
  // (a new text size: the charts draw their text again)
  await startPage({ title: "rv.title", onTextSize: (v) => { setTextScale(v); if (S.cur && !$("session").hidden) drawBattle(); } });
  // the battle's panels beside the recording: the flow, the advice, the battle life by life (the
  // splat log) and every player's numbers under the video, the battles, the evaluation, the map and the gear at the side
  mountPanels($("rv_main_panels"), ["flow", "advice", "lives", "players"], { review: true });
  mountPanels($("rv_side"), ["session", "eval", "map", "gear"], { review: true });
  $("lives").addEventListener("click", (ev) => { const b = ev.target.closest("button[data-life]"); if (b) playLife(+b.dataset.life); });
  $("life_prev").addEventListener("click", () => stepLife(-1));
  $("life_next").addEventListener("click", () => stepLife(1));
  wire();
  if (!("VideoDecoder" in window)) {
    $("lib_warn").textContent = t("rv.need_webcodecs");
    $("lib_warn").hidden = false;
  }
  // the local s3 app, when it serves the site: its own recordings, read on the PC (a recording of
  // its library named in the address is opened only there: a plain web host has none to ask for)
  const h = await host();
  const hostRecs = !!(h && h.recordings);
  const open = q.get("rec") ? { kind: "rec", id: q.get("rec") } : q.get("session") ? { kind: "session", id: q.get("session") } : q.get("host") && hostRecs ? { kind: "host", id: q.get("host") } : null;
  const valid = open && (open.kind === "session" ? /^[\w-]{1,40}$/.test(open.id) : /^[0-9a-f]{16}$/.test(open.id));
  if (valid) openReview(open, q.get("b") != null ? +q.get("b") : null, q.get("t") != null ? +q.get("t") : null);
  else showLibrary();
  setHostInfo(h);
  $("host_lib").hidden = !hostRecs;
  refreshHost();
}
init();
