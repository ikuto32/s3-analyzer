// The stage's drawing with the spawns, the player's trail and position, kills and splats.
import { t } from "./i18n.js";
import { fileUrl } from "./env.js";
import { siteHas } from "./tags.js";
import { $, esc, setHtml, setText, setHidden, setAttr } from "./dom.js";
import { C } from "./dash_base.js";

let mapKey = null;
/// The drawing is put up again with the next map (the panels were built anew).
export function resetMap() { mapKey = null; }
// Stage drawings are in the site's data folder (the paths in stages.json start at it). A built
// site keeps them under plain names (`stage/<rule>/<stage>.jpg`), so a battle read elsewhere (the
// editor's sample battle, an analysis brought over from the local app) names files this site does
// not have: its drawing is then found by rule and stage. null: the site has no drawing for it
// (nothing is asked for, the map says so).
function stageImage(sm, rule) {
  const path = String((sm.rules && sm.rules[rule]) || sm.file || "").replace(/\\/g, "/");
  const rel = path.replace(/^\/?data\//, "");
  if (!rel) return null;
  if (siteHas(rel) !== false) return fileUrl(path);
  const ext = (rel.match(/\.[A-Za-z0-9]+$/) || [".jpg"])[0].toLowerCase();
  const plain = `stage/${sm.rules && sm.rules[rule] ? rule : "nawabari"}/${sm.key}${ext}`;
  return siteHas(plain) ? fileUrl(plain) : null;
}

export function drawMap(sm, rule, ownSpawn, deaths, kills, trail, pos, hasModel, live, underway = false) {
  const map = $("map");
  // (a site without the stage drawings has no map panel)
  if (!map) { mapKey = null; return; }
  if (!sm) {
    // (live: between battles, or in a battle whose stage is not read yet)
    setHtml(map, `<div class="nomap">${esc(t(!live ? "ui.map.unknown" : underway ? "ui.map.stage_unread" : "ui.waiting"))}</div>`);
    mapKey = null;
    return;
  }
  const key = sm.key + "|" + rule + "|" + (hasModel ? 1 : 0);
  const box = sm.content || [0, 0, sm.width, sm.height];
  // (drawn again when the panels were built anew: the language switched in place; the same drawing
  // is kept as it is, a picture that did not load included)
  if (mapKey !== key || !map.querySelector("g.ov")) {
    const drawing = stageImage(sm, rule);
    if (setHtml(map, `<svg class="stage" viewBox="${box[0]} ${box[1]} ${box[2] - box[0]} ${box[3] - box[1]}">` +
      (drawing ? `<image href="${drawing}" x="0" y="0" width="${sm.width}" height="${sm.height}"/>` : "") + `<g class="ov"></g></svg>`)) {
      map.classList.toggle("nodrawing", !drawing);
    }
    setAttr(map, "data-nodrawing", t("ui.map.no_drawing"));
    mapKey = key;
  }
  const svg = map.querySelector("g.ov");
  const r = (box[2] - box[0]) * 0.012;
  let g = "";
  ((sm.rule_spawns && sm.rule_spawns[rule]) || sm.spawns || []).forEach((p, i) => {
    const known = ownSpawn != null;
    const own = known && ownSpawn === i;
    const col = !known ? "#8a94a0" : own ? C.ours : C.theirs;
    g += `<circle cx="${p[0]}" cy="${p[1]}" r="${r * 1.8}" fill="none" stroke="${col}" stroke-width="${r / 2}"/>`;
    if (known) g += `<text x="${p[0]}" y="${p[1] - r * 2.6}" fill="${col}" stroke="#fff" stroke-width="${r * 0.3}" paint-order="stroke" font-size="${r * 2.4}" text-anchor="middle" font-weight="700">${esc(t(own ? "zone.own" : "zone.enemy"))}</text>`;
  });
  if (trail && trail.length > 1) g += `<polyline points="${trail.map(q => q[0].toFixed(0) + "," + q[1].toFixed(0)).join(" ")}" fill="none" stroke="#3ec46d" stroke-width="${r / 2}" stroke-opacity="${live ? 0.55 : 0.3}" stroke-linejoin="round"/>`;
  for (const k of (kills || [])) {
    if (k[1] == null || isNaN(k[1])) continue;
    g += `<text x="${k[1]}" y="${k[2] + r}" fill="${C.ours}" stroke="#333" stroke-width="${r * 0.2}" paint-order="stroke" font-size="${r * 2.6}" text-anchor="middle">★</text>`;
  }
  (deaths || []).forEach((d, i) => {
    if (d.x == null) return;
    const k = r * 1.5;
    g += `<g><title>${i + 1}: ${esc(d.cause ? d.cause.name : t("ui.deaths.unknown"))}</title>` +
      `<path d="M${d.x - k} ${d.y - k} L${d.x + k} ${d.y + k} M${d.x + k} ${d.y - k} L${d.x - k} ${d.y + k}" stroke="#fff" stroke-width="${r * 0.9}" stroke-linecap="round"/>` +
      `<path d="M${d.x - k} ${d.y - k} L${d.x + k} ${d.y + k} M${d.x + k} ${d.y - k} L${d.x - k} ${d.y + k}" stroke="#e03131" stroke-width="${r * 0.5}" stroke-linecap="round"/>` +
      `<text x="${d.x + k * 1.2}" y="${d.y - k * 0.6}" fill="#e03131" stroke="#fff" stroke-width="${r * 0.25}" paint-order="stroke" font-size="${r * 2}" font-weight="700">${i + 1}</text></g>`;
  });
  if (pos) {
    const col = pos.fresh ? "#3ec46d" : "#888";
    const a = pos.heading * Math.PI / 180, Lh = r * 5;
    const tip = [pos.x + Math.cos(a) * Lh, pos.y + Math.sin(a) * Lh];
    const lft = [pos.x + Math.cos(a + 2.6) * r * 2, pos.y + Math.sin(a + 2.6) * r * 2];
    const rgt = [pos.x + Math.cos(a - 2.6) * r * 2, pos.y + Math.sin(a - 2.6) * r * 2];
    g += `<polygon points="${tip.join(",")} ${lft.join(",")} ${rgt.join(",")}" fill="${col}" stroke="#fff" stroke-width="${r / 3}" opacity="0.95"/>` +
      `<circle cx="${pos.x}" cy="${pos.y}" r="${r * 1.5}" fill="${col}" stroke="#fff" stroke-width="${r / 2}"/>`;
  }
  setHtml(svg, g);
}

// Why the map shows no position, in the player's words (a live battle on a known stage only):
// no 3D model of the stage, the networks still loading or failing, no fix yet, or fixes on the CPU
export function mapNote(s) {
  const el = $("map_note");
  if (!el) return;
  const pos = (s.page && s.page.pos) || null;
  let msg = "";
  if (s.battle && s.battle.stage && s.stage_map && !(s.battle.finalized) && pos && pos.stages > 0) {
    if (!s.position_model) msg = t("ui.map.no_model");
    else if (pos.error) msg = t("ui.map.pos_error", { err: pos.error });
    else if (!pos.ready) msg = t("ui.map.pos_loading");
    else if (!s.position) msg = t("ui.map.pos_wait");
    else if (pos.device === "CPU") msg = t("ui.map.pos_cpu");
  }
  setText(el, msg);
  setHidden(el, !msg);
}
