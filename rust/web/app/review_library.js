// The review page's list: the recordings read in this browser and the live sessions it keeps,
// each with what it can do.
import { SITE } from "./features.js";
import { mmss } from "./dashboard.js";
import { t } from "./i18n.js";
import { query as q, dateOnly as dateOf, dateTime as dateTimeOf, storageText, nameTab } from "./shell.js";
import { $, esc } from "./dom.js";
import * as store from "./store.js";
import { S } from "./review_state.js";
import { detachVideo } from "./review_player.js";
import { refreshHost } from "./review_host.js";
import { running, jobWorker, canRead, fileFor, startRead, pickRecordings, startPositions, exportRecording, files, exportSession } from "./review_reading.js";
import { openReview } from "./review_open.js";

export const hms = s => mmss(s, "");
export const stem = name => (name || "").replace(/(\.json)?(\.gz)?$/i, "").replace(/\.[^.]+$/, "") || name || "";
export const READING = ["wait", "prepare", "read", "save"];
export const HOST_RUNNING = ["wait", "prepare", "read", "positions", "save"];

// ------------------------------------------------------------------ the list
let records = [];
export function libMsg(text, bad) {
  const el = $("lib_msg");
  el.textContent = text || "";
  el.classList.toggle("bad", !!bad);
}

export function showLibrary() {
  detachVideo();
  S.src = null;
  S.rec = null;
  S.cur = null;
  $("session").hidden = true;
  $("library").hidden = false;
  nameTab();
  history.replaceState(null, "", location.pathname + (q.get("lang") ? `?lang=${encodeURIComponent(q.get("lang"))}` : ""));
  refreshLibrary();
  refreshHost();
}

export function leftText(sec) {
  if (sec == null) return "";
  return sec >= 90 ? t("rv.job.left_min", { n: Math.ceil(sec / 60) }) : t("rv.job.left_sec", { n: Math.max(5, Math.round(sec / 5) * 5) });
}
function phaseText(j) {
  if (j.phase === "positions") {
    if (j.waiting) return t("rv.state.positions_wait");
    return [t("rv.phase.positions"), j.of ? t("rv.state.positions", { done: j.done || 0, of: j.of }) : "", leftText(j.remaining)].filter(Boolean).join(" ・ ");
  }
  return [t("rv.phase." + j.phase), j.phase === "read" ? `${Math.floor(j.part * 100)}%` : "", leftText(j.remaining)].filter(Boolean).join(" ・ ");
}
// a reading's bar and what it is doing (`part`: 0-1); this browser's and the local s3 app's
export const progressHtml = (part, text) => `<div class="prog" role="progressbar" aria-label="${esc(t("rv.progress"))}" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${Math.round(part * 100)}"><i style="--part:${(+part || 0).toFixed(3)}"></i></div><span class="meta rv-phase">${esc(text)}</span>`;

export function errorText(err) {
  const code = err && ["container", "codec", "webcodecs", "decode", "read", "storage", "none"].includes(err.code) ? err.code : "read";
  return t("rv.err." + code);
}

// a row's buttons: what the player most likely wants stands out, the rest is small, deleting is marked
export const btn = (act, label, primary) => `<button type="button" class="${primary ? "primary" : act === "delete" ? "danger small" : "quiet small"}" data-act="${act}">${esc(t(label))}</button>`;

function recRow(r) {
  const j = running.get(r.id);
  const s = r.summary;
  let state = "", acts = "", more = "";
  const reading = j && READING.includes(j.phase);
  if (reading) {
    state = progressHtml(j.part, phaseText(j));
    acts = btn("cancel", "rv.act.cancel");
  } else if (r.error) {
    state = `<span class="bad">${esc(t("rv.state.failed"))}</span><div class="meta">${esc(errorText(r.error))}</div>` +
      (r.error.detail ? `<details><summary>${esc(t("rv.state.why"))}</summary><pre>${esc(r.error.detail)}</pre></details>` : "");
    acts = btn("read", "rv.act.retry", true) + (r.analysed ? btn("open", "rv.act.open_old") : "");
    more = btn("delete", "rv.act.delete");
  } else if (r.analysed) {
    state = `<span class="ok">${esc(t("rv.state.new"))}</span> <span class="meta">${esc(dateOf(r.analysed))}</span>`;
    const p = r.positions;
    // (a site without the positions has nothing to say of them)
    if (!SITE.positions) {
      if (j) more = btn("cancel", "rv.act.cancel");
    } else if (j) {
      // its positions are being found (or wait for their turn)
      state += `<div class="rv-pos">${progressHtml(j.part, phaseText(j))}</div>`;
      more = btn("cancel", "rv.act.stop_positions");
    } else if (p && p.state === "no_gpu") {
      state += `<div class="meta">${esc(t("rv.state.no_gpu"))}</div>`;
      more = btn("positions_cpu", "rv.act.positions_cpu");
    } else if (!r.imported && (!p || ["running", "stopped", "failed"].includes(p.state))) {
      state += `<div class="meta">${esc(p && p.of ? t("rv.state.positions_part", { done: p.done || 0, of: p.of }) : t("rv.state.positions_none"))}</div>`;
      more = btn("positions", "rv.act.positions");
    }
    acts = btn("open", "rv.act.open", true);
    more += (r.imported ? "" : btn("reread", "rv.act.reread")) + btn("export", "rv.act.export") + btn("delete", "rv.act.delete");
  } else {
    state = `<span class="meta">${esc(t("rv.state.none"))}</span>`;
    acts = btn("read", "rv.act.analyse", true);
    more = btn("delete", "rv.act.delete");
  }
  const battles = s && s.battles != null ? esc(t("rv.lib.battles", { n: s.battles, w: s.wins, l: s.losses })) : "";
  const where = [dateOf(r.modified), r.imported ? t("rv.lib.imported") : ""].filter(Boolean).join(" ・ ");
  return `<tr data-src="rec" data-id="${esc(r.id)}" data-phase="${j ? esc(j.phase + (j.waiting ? "w" : "")) : ""}"><td class="l"><div class="rv-name">${esc(stem(r.name))}</div><div class="meta rv-where">${esc(where)}</div></td>` +
    `<td>${esc(hms(r.duration))}</td><td>${battles}</td><td class="l rv-state">${state}</td><td class="l rv-acts">${acts}${more ? `<div class="rv-more">${more}</div>` : ""}</td></tr>`;
}

// the progress of a recording in its row, without drawing the row again (its buttons stay put)
export function drawProgress(id) {
  const tr = document.querySelector(`#recs tr[data-id="${id}"]`);
  const j = running.get(id);
  if (!tr || !j) return;
  const bar = tr.querySelector(".prog"), text = tr.querySelector(".rv-phase");
  if (!bar || !text) { refreshLibrary(); return; }
  bar.setAttribute("aria-valuenow", Math.round(j.part * 100));
  bar.firstElementChild.style.setProperty("--part", (+j.part || 0).toFixed(3));
  text.textContent = phaseText(j);
}

function sessRow(s, held) {
  const battles = esc(t("rv.lib.battles", { n: s.battles || 0, w: s.wins || 0, l: s.losses || 0 }));
  const live = held.has("s3.session." + s.key);
  return `<tr data-src="session" data-id="${esc(s.key)}"><td class="l"><div class="rv-name">${esc(dateTimeOf(s.started))}</div>${live ? `<div class="meta rv-where">${esc(t("rv.sess.in_use"))}</div>` : ""}</td>` +
    `<td>${battles}</td><td class="l rv-acts">${s.battles ? btn("open", "rv.act.open", true) : ""}<div class="rv-more">${btn("export", "rv.act.export")}${live ? "" : btn("delete", "rv.act.delete")}</div></td></tr>`;
}

// The rows of a list drawn again, changing only the cells that changed: while a recording is read,
// its row's 「中止」 stays the same button through the reading's steps (a focus on it stays, a press
// is not lost to the row being drawn again). A focused button whose cell had to change gives its
// focus to the same button of the row drawn again.
function patchRows(tbody, html) {
  const tpl = document.createElement("template");
  tpl.innerHTML = html;
  const next = [...tpl.content.children], old = [...tbody.children];
  const f = document.activeElement;
  const fRow = f && f !== tbody && tbody.contains(f) ? f.closest("tr") : null;
  const fAct = fRow && f.dataset ? f.dataset.act : null;
  const same = next.length === old.length && next.every((r, i) => r.dataset.id && r.dataset.id === old[i].dataset.id && r.dataset.src === old[i].dataset.src && r.cells.length === old[i].cells.length);
  if (!same) tbody.replaceChildren(...next);
  else next.forEach((r, i) => {
    const o = old[i];
    for (const a of r.getAttributeNames()) if (o.getAttribute(a) !== r.getAttribute(a)) o.setAttribute(a, r.getAttribute(a));
    [...r.cells].forEach((c, k) => {
      const oc = o.cells[k];
      if (oc.className !== c.className) oc.className = c.className;
      if (oc.innerHTML !== c.innerHTML) oc.replaceChildren(...c.childNodes);
    });
  });
  if (fRow && !f.isConnected) {
    const row = [...tbody.children].find((r) => r.dataset.id === fRow.dataset.id && r.dataset.src === fRow.dataset.src);
    const b = row && ((fAct && row.querySelector(`button[data-act="${fAct}"]`)) || row.querySelector("button"));
    if (b) b.focus();
  }
}

let refreshing = null;
export function refreshLibrary() {
  if (!refreshing) refreshing = (async () => {
    await Promise.resolve();
    refreshing = null;
    if ($("library").hidden) return;
    let sessions = [];
    try {
      [records, sessions] = await Promise.all([store.recordings(), store.sessions()]);
    } catch (e) {
      records = [];
      $("recs").innerHTML = `<tr><td colspan="5" class="l bad">${esc(t("rv.lib.no_storage"))}</td></tr>`;
      $("sess_lib").hidden = true;
      return;
    }
    // the live sessions a capture page is writing to right now
    const held = new Set();
    try { if (navigator.locks) for (const l of (await navigator.locks.query()).held || []) held.add(l.name); } catch (e) { /* not told */ }
    patchRows($("recs"), records.map(recRow).join("") || `<tr><td colspan="5" class="l meta">${esc(t("rv.lib.empty"))}</td></tr>`);
    patchRows($("sess"), sessions.map(s => sessRow(s, held)).join(""));
    $("sess_lib").hidden = !sessions.length;
    const used = await storageText("rv.lib.usage");
    $("lib_store").textContent = t("rv.lib.storage") + (used ? " " + used : "");
  })();
  return refreshing;
}

export async function recAction(id, act) {
  const r = await store.recording(id);
  if (!r) { refreshLibrary(); return; }
  if (act === "open") {
    openReview({ kind: "rec", id }, null, null);
  } else if (act === "cancel") {
    jobWorker().postMessage({ type: "cancel", id });
  } else if (act === "read" || act === "reread") {
    if (!canRead()) return;
    const f = await fileFor(r, true);
    if (f) {
      startRead(id, f);
      S.waitingFor = id;
      libMsg(t("rv.lib.started"));
      refreshLibrary();
    } else {
      // no way back to the file from here: the player chooses it again
      S.need = { id, act };
      libMsg(t("rv.lib.need_file", { name: r.name }));
      pickRecordings();
    }
  } else if (act === "positions" || act === "positions_cpu") {
    const f = await fileFor(r, true);
    if (f) {
      startPositions(id, f, act === "positions_cpu");
      refreshLibrary();
    } else {
      S.need = { id, act };
      libMsg(t("rv.lib.need_file", { name: r.name }));
      pickRecordings();
    }
  } else if (act === "export") {
    exportRecording(id, r.name);
  } else if (act === "delete") {
    if (!confirm(t("rv.del.confirm", { name: stem(r.name) }))) return;
    if (running.has(id)) jobWorker().postMessage({ type: "cancel", id });
    running.delete(id);
    files.delete(id);
    await store.deleteRecording(id);
    refreshLibrary();
  }
}

export async function sessAction(key, act) {
  if (act === "open") {
    openReview({ kind: "session", id: key }, null, null);
  } else if (act === "export") {
    exportSession(key);
  } else if (act === "delete") {
    if (!confirm(t("rv.del.session_confirm"))) return;
    await store.deleteSession(key);
    refreshLibrary();
  }
}
