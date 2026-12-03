// Sending the battles of the review on show to stat.ink (https://stat.ink, API v3 `POST /api/v3/battle`).
// Nothing is sent before the player presses a button: the dialog lists every battle as the payload
// the analysis makes of it (`Recording.statink_json`), with what stat.ink would refuse it for and
// where it disagrees with itself (`statink::check_payload`); "確かめる" asks stat.ink to check the
// chosen battles without keeping them (`test: "yes"`), "送る" sends them. The player's API key goes
// only to stat.ink, in the request's Authorization header; it stays in this browser only when the
// player asks for that. A battle sent once is marked (its uuid and stat.ink's page) in this browser;
// stat.ink keeps one battle per uuid, so a battle sent again is not doubled there.
import { t } from "./i18n.js";
import { $, esc, setHtml } from "./dom.js";
import { S } from "./review_state.js";
import { ask } from "./review_reading.js";

const API = "https://stat.ink/api/v3/battle";
const KEY = "s3.statink.key", SENT = "s3.statink.sent";

// (the browser's storage may be off or full: the dialog works without it)
const load_ = (k) => { try { return localStorage.getItem(k); } catch (e) { return null; } };
const save_ = (k, v) => { try { if (v == null) localStorage.removeItem(k); else localStorage.setItem(k, v); } catch (e) { /* not kept */ } };
function sent() {
  try { return JSON.parse(load_(SENT) || "{}") || {}; } catch (e) { return {}; }
}
function markSent(uuid, url) {
  const m = sent();
  m[uuid] = url || "";
  save_(SENT, JSON.stringify(m));
}

let rows = [];
let busy = false;
// the battles are being read for the dialog
let loading = false;
// the API key for this page's life (and in the browser's storage when "remember" is on)
let key = "";

export const canSend = (src) => !!src && (src.kind === "rec" || src.kind === "session");

const status = (text) => { $("st_status").textContent = text; };

// the wall-clock time of the recording's start the player put in (ms), or 0
function epoch() {
  const v = $("st_start").value;
  const ms = v ? new Date(v).getTime() : NaN;
  return Number.isFinite(ms) ? ms : 0;
}

async function payloads() {
  const r = await ask({ type: "statink", kind: S.src.kind, id: S.src.id, epoch: epoch() });
  if (r.error) throw new Error(r.error);
  rows = JSON.parse(r.json);
}

// a row's state: sent / cannot be sent (why) / needs the time / ready (with its warnings)
function stateOf(r) {
  const url = sent()[r.uuid];
  if (url != null) return { kind: "sent", url };
  if (!r.sendable) return { kind: "no", text: t("st.row.incomplete") };
  if (r.errors.length) return { kind: "no", text: t("st.row.refused", { why: r.errors.join(" / ") }) };
  if (!r.timed) return { kind: "time", text: t("st.row.no_time") };
  return { kind: "ok", text: r.warnings.length ? t("st.row.warn", { why: r.warnings.join(" / ") }) : "" };
}

function draw() {
  const untimed = rows.some((r) => r.sendable && !r.timed);
  $("st_time").hidden = !untimed && !$("st_start").value;
  $("st_from_file").hidden = !(S.src.kind === "rec" && S.src.record && S.src.record.modified && S.src.record.duration);
  const html = rows.map((r) => {
    const st = stateOf(r);
    const can = st.kind === "ok";
    const check = `<input type="checkbox" class="st-pick" data-i="${r.index}" aria-label="${esc(t("st.row.pick", { n: r.index }))}"${can ? " checked" : " disabled"}>`;
    const note = st.kind === "sent"
      ? (st.url ? `<a href="${esc(st.url)}" target="_blank" rel="noopener noreferrer">${esc(t("st.row.sent"))}</a>` : esc(t("st.row.sent")))
      : `<span class="${st.kind === "ok" ? "meta" : "st-no"}">${esc(st.text)}</span>`;
    return `<tr><td>${check}</td><td>${r.index}</td><td class="l">${esc(r.label)}</td><td class="l">${note}</td></tr>`;
  }).join("") || `<tr><td colspan="4" class="l meta">${esc(t(loading ? "st.loading" : "st.none"))}</td></tr>`;
  setHtml($("st_rows"), html);
  buttons();
}

function picked() {
  const on = new Set([...document.querySelectorAll(".st-pick:checked")].map((x) => +x.dataset.i));
  return rows.filter((r) => on.has(r.index));
}

function buttons() {
  const n = picked().length;
  const ready = !busy && n > 0 && $("st_key").value.trim() !== "";
  $("st_test").disabled = !ready;
  $("st_send").disabled = !ready;
  $("st_send").textContent = t("st.send_n", { n });
}

// one battle to stat.ink: { ok, url, error }
async function post(r, test) {
  const body = { ...r.payload };
  if (test) body.test = "yes";
  let res;
  try {
    res = await fetch(API, {
      method: "POST",
      headers: { "Authorization": `Bearer ${key}`, "Content-Type": "application/json" },
      body: JSON.stringify(body),
      credentials: "omit",
      referrerPolicy: "no-referrer",
    });
  } catch (e) {
    return { ok: false, error: t("st.err.network") };
  }
  let data = null;
  try { data = await res.json(); } catch (e) { /* not JSON */ }
  if (res.status === 401) return { ok: false, stop: true, error: t("st.err.key") };
  if (res.ok) return { ok: true, url: data && typeof data.url === "string" && /^https:\/\/stat\.ink\//.test(data.url) ? data.url : "" };
  const err = data && data.error ? Object.entries(data.error).map(([k, v]) => `${k}: ${[].concat(v).join(", ")}`).join(" / ") : `HTTP ${res.status}`;
  return { ok: false, error: err };
}

async function run(test) {
  if (busy) return;
  key = $("st_key").value.trim();
  save_(KEY, $("st_remember").checked ? key : null);
  const list = picked();
  if (!key || !list.length) return;
  busy = true;
  buttons();
  let done = 0, failed = 0;
  const why = [];
  for (const r of list) {
    status(t(test ? "st.progress_test" : "st.progress", { i: done + failed + 1, n: list.length }));
    const got = await post(r, test);
    if (got.ok) {
      done++;
      if (!test) markSent(r.uuid, got.url);
    } else {
      failed++;
      why.push(`#${r.index} ${got.error}`);
      if (got.stop) break;
    }
  }
  busy = false;
  draw();
  status([t(test ? "st.done_test" : "st.done", { ok: done, bad: failed }), ...why].join("\n"));
}

export async function openSend() {
  if (!canSend(S.src)) return;
  const remembered = load_(KEY);
  key = key || remembered || "";
  $("st_key").value = key;
  $("st_remember").checked = !!remembered;
  status("");
  // open at once and fill it in when the battles are ready (the worker reads them from the
  // recording: a press that showed nothing until then would look like it did nothing)
  rows = [];
  loading = true;
  draw();
  $("st_dialog").showModal();
  try {
    await payloads();
  } catch (e) {
    status(t("st.err.load", { why: e.message || String(e) }));
    rows = [];
  }
  loading = false;
  draw();
}

export function wireSend() {
  $("st_open").addEventListener("click", openSend);
  $("st_rows").addEventListener("change", buttons);
  $("st_key").addEventListener("input", buttons);
  $("st_test").addEventListener("click", () => run(true));
  $("st_send").addEventListener("click", () => run(false));
  // the time put in: the battles' times again
  $("st_start").addEventListener("change", async () => {
    try { await payloads(); } catch (e) { status(t("st.err.load", { why: e.message || String(e) })); }
    draw();
  });
  // the recording file's time, less the recording's length: its start, when the file was written
  // as it was recorded (a copied or downloaded file has the time it was copied)
  $("st_from_file").addEventListener("click", async () => {
    const r = S.src.record;
    const d = new Date(r.modified - r.duration * 1000);
    const pad = (x) => String(x).padStart(2, "0");
    $("st_start").value = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
    $("st_start").dispatchEvent(new Event("change"));
  });
  $("st_forget").addEventListener("click", () => {
    save_(KEY, null);
    key = "";
    $("st_key").value = "";
    $("st_remember").checked = false;
    buttons();
    status(t("st.forgot"));
  });
}
