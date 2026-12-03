// The splat log (each splat, its summary) and the battle's advice.
import { SITE } from "./features.js";
import { t } from "./i18n.js";
import { $, esc, setHtml, forget } from "./dom.js";
import { mmss, KIND, ZONE, seekBtn } from "./dash_base.js";
import { killerGear, killerBuild } from "./dash_gear.js";

/// What splatted the player in a death, as the splat log writes it: the weapon (sub, special) with
/// what kind it is, else why it was not read.
export function causeCell(d) {
  return d.cause ? `${esc(d.cause.name)}<span class="kind">${esc(t(KIND[d.cause.kind] || "kind.other"))}</span>` : `<span class="meta">${esc(t(d.cause_text ? "ui.deaths.unread" : "ui.deaths.map_first"))}</span>`;
}

/// A splat's cells as the splat log and the review's life list show them: the players alive on
/// each side, the count, and the special gauge before → after.
export function deathCells(d) {
  const al = d.alive_ours != null ? esc(t("ui.vs", { o: d.alive_ours, t: d.alive_theirs })) : "-";
  const cnt = d.count_ours != null ? `${d.count_ours}-${d.count_theirs}` : "-";
  const sp = d.special_before != null ? (d.special_full ? esc(t("ui.deaths.full")) : `${d.special_before}%`) + (d.special_after != null ? `→${d.special_after}%` : "") : "-";
  return { al, cnt, sp };
}

export function drawDeaths(ds, sm, adv, g, opts) {
  const trim = !opts || opts.trim !== false;
  const w = $("dwrap"), body = $("dtable");
  const rows = ds.map((d, i) => {
    const cause = causeCell(d) + killerGear(d, g);
    const { al, cnt, sp } = deathCells(d);
    return `<tr><td>${seekBtn(d.t - 6, t("rv.seek.death"))}${i + 1}</td><td>${mmss(d.timer)}</td><td class="l c-by">${cause}</td><td class="l c-zone">${esc(ZONE(d.progress))}</td><td class="c-alive">${al}</td><td class="c-count">${cnt}</td><td>${sp}</td><td class="c-life">${d.life != null ? esc(t("ui.secs", { n: Math.round(d.life) })) : "-"}</td></tr>` + killerBuild(d, g) + adviceRow(d.advice, 8);
  }).join("") || `<tr><td colspan="8" class="l meta">${esc(t("ui.deaths.none"))}</td></tr>`;
  // (the summary and the advice under the table first: the room the table has is known then)
  const { sum, advice } = drawDeathSummary(sm, adv);
  // A panel of the stream stage too short for every death shows the latest ones (under the column
  // names); a death's second line (the splatter's build) and its advice go with it. The rows are
  // written whole again when the panel's room may have changed (its box, what is under the table).
  const panel = trim && w.closest("#stage.onstage .panel");
  const room = panel ? `${panel.style.cssText}|${panel.className.replace(/\b(sel|overflow)\b/g, "")}|${panel.parentElement.style.cssText}|${sum}|${advice}` : "";
  if (deathsRoom.get(body) !== room) { forget(body); deathsRoom.set(body, room); }
  if (setHtml(body, rows) && panel) trimDeaths(w, body);
}
/// The splats' summary and the splat log's advice under the table (`#dsum`, `#dadvice`).
export function drawDeathSummary(sm, adv) {
  let sum = "";
  if (sm) {
    const sep = t("ui.list.sep");
    const top = (sm.by_cause || []).slice(0, 4).map(([k, n]) => `${esc(k)} <b>${n}</b>`).join(sep);
    const types = (sm.by_type || []).slice(0, 3).map(([k, n]) => `${esc(k)} <b>${n}</b>`).join(sep);
    const zones = (sm.by_zone || []).map(([k, n]) => `${esc(k)} <b>${n}</b>`).join(sep);
    sum = `<span>${t("ui.dsum.total", { n: sm.deaths, b: sm.battles })}</span>` + (top ? `<span>${t("ui.dsum.top", { list: top })}</span>` : "") + (types ? `<span>${t("ui.dsum.types", { list: types })}</span>` : "") +
      (zones && SITE.positions ? `<span>${t("ui.dsum.zones", { list: zones })}</span>` : "") + `<span>${t("ui.dsum.special_full", { n: sm.special_full })}</span>` +
      (sm.special_loss != null ? `<span>${t("ui.dsum.sp_loss", { n: Math.round(sm.special_loss) })}</span>` : "");
  }
  const advice = (adv || []).map(a => `<li>${esc(a)}</li>`).join("");
  setHtml($("dsum"), sum);
  setHtml($("dadvice"), advice);
  return { sum, advice };
}
const deathsRoom = new WeakMap();
// (the rows that do not fit, measured at once and taken out together, then checked once more: one
// or two layouts instead of one per row)
function trimDeaths(w, body) {
  const main = (r) => !r.classList.contains("kgr") && !r.classList.contains("advr");
  const ch = w.clientHeight, over = w.scrollHeight - ch - 1;
  if (!ch || over <= 0) return;
  const rows = [...body.rows], heights = rows.map((r) => r.offsetHeight);
  let left = rows.filter(main).length, cut = 0, gone = 0;
  // whole deaths from the top while it is sure that more has to go (a pixel kept in hand for rounding)
  while (left > 1) {
    let end = cut + 1, h = heights[cut];
    while (end < rows.length && !main(rows[end])) h += heights[end++];
    if (gone + h >= over - 1) break;
    gone += h;
    cut = end;
    left--;
  }
  for (let k = 0; k < cut; k++) body.deleteRow(0);
  while (w.scrollHeight > w.clientHeight + 1 && body.querySelectorAll("tr:not(.kgr):not(.advr)").length > 1) {
    body.deleteRow(0);
    while (body.rows[0] && !main(body.rows[0])) body.deleteRow(0);
  }
}

// ------------------------------------------------------------------ advice
// Advice and knowledge for the whole battle, each splat and each life, after the battle. An item
// is a text, or { text, kind: "why" | "advice" | "knowledge" | "note", t } (why: a reason the player was splatted; note: what a life was; t: where to play from, seconds).
const ADVICE_KIND = { why: "ui.advice.kind.why", advice: "ui.advice.kind.advice", knowledge: "ui.advice.kind.knowledge", note: "ui.advice.kind.note" };
const adviceOf = (a) => (typeof a === "string" ? { text: a } : a && typeof a === "object" ? a : { text: "" });
function adviceLi(a0) {
  const a = adviceOf(a0);
  const kind = ADVICE_KIND[a.kind] ? `<span class="adv-kind ${a.kind}">${esc(t(ADVICE_KIND[a.kind]))}</span>` : "";
  const seek = a.t != null && isFinite(a.t) ? seekBtn(a.t - 4, t("rv.seek.advice")) : "";
  return `<li>${seek}${kind}<span class="adv-text">${esc(a.text || "")}</span></li>`;
}
/// A table's row of advice under a row (a splat, a life): none without advice.
export function adviceRow(list, cols) {
  return list && list.length ? `<tr class="advr"><td></td><td class="l" colspan="${cols - 1}"><ul class="adv-items">${list.map(adviceLi).join("")}</ul></td></tr>` : "";
}
/// The advice panel: the battle's advice (the analysis' `advice`, else the splat log's), shown once
/// the battle is over.
export function drawAdvice(list, fallback, over) {
  const el = $("advice_list");
  if (!el) return;
  const items = list && list.length ? list : fallback || [];
  setHtml(el, !over ? `<li class="meta">${esc(t("ui.advice.after"))}</li>` : items.map(adviceLi).join("") || `<li class="meta">${esc(t("ui.advice.none"))}</li>`);
}
