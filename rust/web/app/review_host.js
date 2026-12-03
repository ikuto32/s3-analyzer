// The recordings of the local `s3 app`, when it serves the site: read on the PC itself.
import { t, currentLang } from "./i18n.js";
import { dateOnly as dateOf } from "./shell.js";
import { $, esc } from "./dom.js";
import { appUrl } from "./env.js";
import { openReview } from "./review_open.js";
import { HOST_RUNNING, progressHtml, leftText, btn, stem, hms } from "./review_library.js";

let hostInfo = null, hostTimer = null, hostWaiting = null;

// ------------------------------------------------------------------ recordings of the local s3 app
// (only when the site is served by it: the reading runs on the PC, natively)
export const hostApi = rel => appUrl("api/" + rel);

export async function refreshHost() {
  clearTimeout(hostTimer);
  if (!hostInfo || !hostInfo.recordings || $("library").hidden) return;
  let data = null;
  try {
    const r = await fetch(hostApi(`recordings?lang=${currentLang()}`), { cache: "no-store" });
    if (r.ok) data = await r.json();
  } catch (e) { /* stopped */ }
  if ($("library").hidden) return;
  if (!data) {
    $("host_recs").innerHTML = `<tr><td colspan="5" class="l bad">${esc(t("rv.lib.no_server"))}</td></tr>`;
    hostTimer = setTimeout(refreshHost, 5000);
    return;
  }
  $("host_recs").innerHTML = (data.recordings || []).map(hostRow).join("") || `<tr><td colspan="5" class="l meta">${esc(t("rv.host.empty"))}</td></tr>`;
  const j = data.job;
  if (hostWaiting && j && j.id === hostWaiting && j.phase === "done") {
    const id = hostWaiting;
    hostWaiting = null;
    openReview({ kind: "host", id }, null, null);
    return;
  }
  hostTimer = setTimeout(refreshHost, j && HOST_RUNNING.includes(j.phase) ? 1000 : 8000);
}

function hostRow(r) {
  const s = r.summary, j = r.job;
  let state = "", acts = "";
  if (j && HOST_RUNNING.includes(j.phase)) {
    const part = j.progress || 0;
    state = progressHtml(part, [t("rv.phase." + j.phase), j.phase === "read" || j.phase === "positions" ? `${Math.floor(part * 100)}%` : "", leftText(j.remaining != null ? j.remaining : null)].filter(Boolean).join(" ・ "));
    acts = btn("cancel", "rv.act.cancel");
  } else if (j && j.phase === "failed") {
    state = `<span class="bad">${esc(t("rv.state.failed"))}</span>` + (j.error ? `<details><summary>${esc(t("rv.state.why"))}</summary><pre>${esc(j.error)}</pre></details>` : "");
    acts = btn("read", "rv.act.retry", true);
  } else if (r.analysis === "new") {
    state = `<span class="ok">${esc(t("rv.state.new"))}</span>` + (s && s.analysed ? ` <span class="meta">${esc(s.analysed)}</span>` : "");
    acts = btn("open", "rv.act.open", true);
  } else if (r.analysis === "old") {
    state = `<span>${esc(t("rv.state.old"))}</span>`;
    acts = btn("read", "rv.act.analyse", true) + btn("open", "rv.act.open_old");
  } else {
    state = `<span class="meta">${esc(t("rv.state.none"))}</span>`;
    acts = btn("read", "rv.act.analyse", true);
  }
  const battles = s && s.battles != null ? esc(t("rv.lib.battles", { n: s.battles, w: s.wins, l: s.losses })) : "";
  return `<tr data-src="host" data-id="${esc(r.id)}"><td class="l"><div class="rv-name">${esc(stem(r.name))}</div><div class="meta rv-where">${esc([dateOf(r.modified * 1000), r.folder].filter(Boolean).join(" ・ "))}</div></td>` +
    `<td>${esc(hms(r.duration))}</td><td>${battles}</td><td class="l rv-state">${state}</td><td class="l rv-acts">${acts}</td></tr>`;
}

function hostMsg(text, bad) {
  const el = $("host_msg");
  el.textContent = text || "";
  el.classList.toggle("bad", !!bad);
}

async function hostPost(rel) {
  const r = await fetch(hostApi(rel), { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" });
  if (!r.ok) throw new Error(await r.text());
  return r.json();
}

export async function hostRead(id) {
  try {
    await hostPost(`recordings/${id}/analyze`);
    hostWaiting = id;
    hostMsg(t("rv.lib.started"));
  } catch (e) {
    hostMsg(t("rv.lib.cannot", { err: e.message }), true);
  }
  refreshHost();
}

export async function hostPick() {
  const b = $("host_pick");
  b.disabled = true;
  hostMsg(t("rv.lib.picking"));
  try {
    const r = await fetch(hostApi(`recordings/pick?lang=${currentLang()}`), { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" });
    if (r.status === 409) { hostMsg(t("rv.lib.pick_open")); return; }
    if (!r.ok) throw new Error(await r.text());
    const j = await r.json();
    if (j.id) await hostRead(j.id);
    else hostMsg("");
  } catch (e) {
    hostMsg(t("rv.lib.cannot", { err: e.message }), true);
  } finally {
    b.disabled = false;
    refreshHost();
  }
}

export function hostAction(id, act) {
  if (act === "open") openReview({ kind: "host", id }, null, null);
  else if (act === "read") hostRead(id);
  else if (act === "cancel") hostPost(`recordings/${id}/cancel`).then(refreshHost, refreshHost);
}

/// What the local s3 app offers (null: none); its list stops being asked for while a review is open.
export function setHostInfo(h) { hostInfo = h; }
export function stopHost() { clearTimeout(hostTimer); }
