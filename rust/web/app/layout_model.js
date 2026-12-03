// The stream layout: which panels there are and what they can show, the presets, and a layout made
// whole (`normalize`: what a saved layout lacks filled in, every box kept on the 1920x1080 stage).
import { t } from "./i18n.js";
import { SITE } from "./features.js";

export const STAGE_W = 1920, STAGE_H = 1080;

// (texts: `ed.panel.<id>` and `ed.panel.<id>.desc`, options `ed.opt.<panel>.<key>`, in the catalogs)
const T = { k: "title", def: true };
export const PANELS = [
  { id: "game", opts: [] },
  { id: "score", opts: [] },
  { id: "eval", opts: [T, { k: "curve", def: true }, { k: "swings", def: true }, { k: "review", def: true }] },
  { id: "flow", opts: [T, { k: "legend", def: true }] },
  { id: "map", opts: [T, { k: "legend", def: false }] },
  { id: "deaths", opts: [T, { k: "gear", def: true }, { k: "sum", def: false }, { k: "advice", def: false }] },
  { id: "gear", opts: [T, { k: "ap", def: true }, { k: "notes", def: true }] },
  { id: "players", opts: [T, { k: "result", def: true }, { k: "vs", def: true }, { k: "help", def: false }] },
  { id: "advice", opts: [T] },
  { id: "session", opts: [T] },
];
/// A panel's name, what it shows, and an option's label, in the display language.
export const panelName = id => t(`ed.panel.${id}`);
export const panelDesc = id => t(`ed.panel.${id}.desc`);
export const optLabel = (id, k) => t(k === "title" ? "ed.opt.title" : `ed.opt.${id}.${k}`);
export const presetName = key => t(`ed.preset.${key}`);
export const panelInfo = id => PANELS.find(p => p.id === id);
/// The panels this site has (no map on a site without the stage drawings).
const sitePanels = () => PANELS.filter(p => p.id !== "map" || SITE.map);
// the presets on a site without the map: the map's box goes to the splat log
const NO_MAP = { big: { deaths: { y: 220, h: 590 } }, info: { deaths: { on: true, x: 1290, y: 190, w: 620, h: 440 } } };

// x, y, w, h on the 1920x1080 stage; z = text size; a = background opacity
export const PRESETS = [
  { key: "big", bg: "dark", panels: [
    { id: "game", x: 0, y: 0, w: 1440, h: 810 },
    { id: "score", x: 1452, y: 10, w: 458, h: 200, z: 1.0 },
    { id: "map", x: 1452, y: 220, w: 458, h: 330, z: 1.1 },
    { id: "deaths", x: 1452, y: 560, w: 458, h: 250, z: 1.1 },
    { id: "flow", x: 10, y: 820, w: 960, h: 250, z: 1.05 },
    { id: "eval", x: 980, y: 820, w: 460, h: 250, z: 1.0 },
    { id: "advice", x: 1452, y: 820, w: 458, h: 250, z: 1.1 },
    { id: "session", on: false, x: 1452, y: 560, w: 458, h: 250, z: 1.1 },
    { id: "gear", on: false, x: 1452, y: 560, w: 458, h: 250, z: 0.9 },
    { id: "players", on: false, x: 10, y: 820, w: 960, h: 250, z: 1.0 },
  ] },
  { key: "full", bg: "black", panels: [
    { id: "game", x: 0, y: 0, w: 1920, h: 1080 },
    // below the game's own top-left lead badge, above its bottom-left signal labels
    { id: "score", x: 20, y: 120, w: 340, h: 206, z: 1.0, a: 0.72 },
    { id: "map", x: 20, y: 340, w: 340, h: 300, z: 1.0, a: 0.55 },
    { id: "deaths", x: 1500, y: 236, w: 400, h: 250, z: 1.0, a: 0.72 },
    { id: "advice", x: 1500, y: 500, w: 400, h: 190, z: 1.0, a: 0.72 },
    { id: "eval", x: 1500, y: 700, w: 400, h: 280, z: 1.0, a: 0.72, o: { review: false } },
    { id: "flow", on: false, x: 400, y: 780, w: 1060, h: 210, z: 1.1, a: 0.72 },
    { id: "session", on: false, x: 1500, y: 700, w: 400, h: 220, z: 1.0, a: 0.72 },
    { id: "gear", on: false, x: 1500, y: 236, w: 400, h: 330, z: 0.9, a: 0.72 },
    { id: "players", on: false, x: 400, y: 780, w: 1060, h: 210, z: 1.0, a: 0.72 },
  ] },
  { key: "info", bg: "dark", panels: [
    { id: "game", x: 0, y: 0, w: 1280, h: 720 },
    { id: "score", x: 1290, y: 10, w: 620, h: 170, z: 1.25 },
    { id: "map", x: 1290, y: 190, w: 620, h: 440, z: 1.15 },
    { id: "session", x: 1290, y: 640, w: 620, h: 430, z: 1.2 },
    { id: "flow", x: 10, y: 730, w: 860, h: 340, z: 1.2 },
    { id: "eval", x: 880, y: 730, w: 400, h: 340, z: 1.05 },
    { id: "deaths", on: false, x: 880, y: 730, w: 400, h: 340, z: 1.1, o: { sum: true } },
    { id: "advice", on: false, x: 880, y: 730, w: 400, h: 340, z: 1.1 },
    { id: "gear", on: false, x: 880, y: 730, w: 400, h: 340, z: 1.0 },
    { id: "players", on: false, x: 10, y: 730, w: 860, h: 340, z: 1.1 },
  ] },
];

const clamp = (v, a, b) => Math.min(b, Math.max(a, v));
const num = (v, d) => (typeof v === "number" && isFinite(v) ? v : d);

/// A layout from a preset (a fresh copy).
export function presetLayout(key, capture) {
  const p = PRESETS.find(x => x.key === key) || PRESETS[0];
  let panels = p.panels.map(x => ({ ...x }));
  if (!SITE.map) {
    const fix = NO_MAP[p.key] || {};
    panels = panels.filter(x => x.id !== "map").map(x => (fix[x.id] ? { ...x, ...fix[x.id] } : x));
  }
  return normalize({ v: 1, preset: p.key, bg: p.bg, panels, capture: capture || {} });
}

/// Fill in what a saved layout lacks (new panels, options) and keep every box on the stage.
export function normalize(l) {
  const base = PRESETS[0];
  const src = l && Array.isArray(l.panels) ? l.panels : base.panels;
  const out = [];
  const seen = new Set();
  for (const p0 of src) {
    // (the coach's box of a layout saved before 2026-11-14 holds the battle's advice now)
    const p = p0 && p0.id === "coach" && !src.some((x) => x && x.id === "advice") ? { ...p0, id: "advice" } : p0;
    const info = panelInfo(p && p.id);
    // (a site without the map leaves its box out, even of a layout saved where it was)
    if (!info || seen.has(p.id) || (p.id === "map" && !SITE.map)) continue;
    seen.add(p.id);
    out.push(fixPanel(p, info));
  }
  for (const info of sitePanels()) {
    if (seen.has(info.id)) continue;
    const d = base.panels.find(x => x.id === info.id) || { id: info.id, x: 40, y: 40, w: 480, h: 300 };
    out.push(fixPanel({ ...d, on: false }, info));
  }
  return {
    v: 1,
    preset: l && PRESETS.some((p) => p.key === l.preset) ? l.preset : null,
    bg: ["dark", "black", "transparent"].includes(l && l.bg) ? l.bg : "dark",
    panels: out,
    capture: fixCapture(l && l.capture),
    // the display language of the stream page (message catalogs locales/<lang>.json)
    lang: l && typeof l.lang === "string" && /^[a-z]{2}(-[a-z]+)?$/i.test(l.lang) ? l.lang : "ja",
    // the text size of the whole stream page, times each panel's own (OBS keeps its own storage:
    // the size travels with the layout)
    text: clamp(num(l && l.text, 1), 0.7, 2),
  };
}

// The input a layout names (the devices by name, the picture's size, whether the sound plays): each
// kept only when it is of its kind. A layout comes from a file, a code or an address as well as
// from the editor, and the stream page reads the names as text.
function fixCapture(c) {
  const out = {};
  if (!c || typeof c !== "object") return out;
  for (const k of ["video", "audio"]) if (typeof c[k] === "string" && c[k].length <= 200) out[k] = c[k];
  if (["max", "1080", "720"].includes(c.res)) out.res = c.res;
  if (typeof c.sound === "boolean") out.sound = c.sound;
  return out;
}

function fixPanel(p, info) {
  const w = clamp(Math.round(num(p.w, 480)), 80, STAGE_W), h = clamp(Math.round(num(p.h, 300)), 60, STAGE_H);
  const o = {};
  for (const opt of info.opts) o[opt.k] = p.o && typeof p.o[opt.k] === "boolean" ? p.o[opt.k] : opt.def;
  return {
    id: info.id,
    on: p.on !== false,
    x: clamp(Math.round(num(p.x, 0)), 0, STAGE_W - w),
    y: clamp(Math.round(num(p.y, 0)), 0, STAGE_H - h),
    w, h,
    z: clamp(num(p.z, 1.15), 0.5, 3),
    a: clamp(num(p.a, 0.9), 0, 1),
    o,
  };
}

/// The text sizes the stream page offers (the layout's `text`).
export const STAGE_TEXT = [0.8, 0.9, 1, 1.15, 1.3, 1.5, 1.75, 2];
