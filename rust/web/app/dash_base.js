// What the dashboard's panels share: the teams' colours, the chart units of the page (the stage's
// scale, the player's text size), charts measured before anything is drawn (and drawn again when
// their box changes), the review page's seek buttons, a picture that does not load.
import { t } from "./i18n.js";
import { esc } from "./dom.js";

/// A time as a clock shows it (m:ss, from an hour h:mm:ss); `empty` when there is none.
export const mmss = (s, empty = "-:--") => {
  if (s == null || isNaN(s)) return empty;
  s = Math.max(0, Math.round(s));
  const h = Math.floor(s / 3600), m = Math.floor(s / 60) % 60, x = s % 60;
  return (h ? h + ":" + String(m).padStart(2, "0") : String(m)) + ":" + String(x).padStart(2, "0");
};
/// The length of a battle's clock in seconds: 5:00, or what the battle says where it is another
/// (`clock_length`: 180 in Turf War and Tricolor). `v`: the battle as the analysis describes it.
export const clockLength = v => (v && v.clock_length > 0 ? v.clock_length : 300);
/// What a clock of `len` seconds shows `e` seconds after GO: the time left (overtime: +m:ss).
export const clockAt = (e, len = 300) => (e <= len ? mmss(len - e) : "+" + mmss(e - len));
export const KIND = { main: "kind.main", sub: "kind.sub", special: "kind.special" };
export const ZONE = p => p == null ? "-" : t(p < 0.38 ? "zone.own" : p <= 0.62 ? "zone.mid" : "zone.enemy");
/// A battle's result as it is written beside the battle ("" while it has none).
export const resultWord = r => r === "win" ? t("ui.result.win") : r === "lose" ? t("ui.result.lose") : "";
// the review page: `fn(videoSeconds)` shows the recording there (death rows and big swings get a
// button for it, the charts take clicks); the live pages have none
let seekTo = null;
export function setSeek(fn) { seekTo = fn; }
export const seekBtn = (t, label) => seekTo && t != null && !isNaN(t) ? `<button class="seek" type="button" data-t="${t.toFixed(2)}" title="${esc(label)}" aria-label="${esc(label)}">▶</button>` : "";

// the teams' ink colours of the battle on show (read on the HUD icons), lifted when too dark for
// the dark panels; yellow and blue until a battle is read
const DEFAULT_COLORS = { ours: "#f2c300", theirs: "#7f9cff" };
export let C = { ...DEFAULT_COLORS };
// a team's colour as it is written on the dark panels: lightened until it stands 5:1 against them
// (WCAG's relative luminance; text needs 4.5:1)
function readable(hex) {
  const n = parseInt(hex.slice(1), 16);
  let c = [n >> 16, (n >> 8) & 255, n & 255];
  const lin = v => { v /= 255; return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); };
  const lum = x => 0.2126 * lin(x[0]) + 0.7152 * lin(x[1]) + 0.0722 * lin(x[2]);
  // (the panels are #161b22: luminance 0.011)
  const need = 5 * (0.011 + 0.05) - 0.05;
  for (let k = 0; k < 40 && lum(c) < need; k++) c = c.map(v => v + (255 - v) * 0.06);
  return "#" + c.map(v => Math.round(v).toString(16).padStart(2, "0")).join("");
}
export const rgba = (hex, a) => { const n = parseInt(hex.slice(1), 16); return `rgba(${n >> 16},${(n >> 8) & 255},${n & 255},${a})`; };
export function applyColors(tc) {
  const next = tc && tc[0] && tc[1] ? { ours: readable(tc[0]), theirs: readable(tc[1]) } : { ...DEFAULT_COLORS };
  if (next.ours === C.ours && next.theirs === C.theirs) return;
  C = next;
  document.documentElement.style.setProperty("--ours", C.ours);
  document.documentElement.style.setProperty("--theirs", C.theirs);
}
// screen pixels per chart unit of an element: the normal page grows its charts with the width (as
// the native page does); the stream stage says how far it is scaled (and the panel's text size)
let unitScale = (el, rect) => Math.max(1, rect.width / 960);
export function setUnitScale(fn) { unitScale = fn; }
// the player's text size on the pages with a top bar (1: as designed); the charts' text follows it
let textScale = 1;
export function setTextScale(v) { textScale = v > 0 ? v : 1; }

// A picture that does not load (the site's list of files tells which pictures it has, `tags.js`,
// so this is a file lost on the way, or a site without a list): an icon becomes its short name, a
// weapon's row shows the weapon's name, the map says that the drawing is missing.
if (typeof document !== "undefined") {
  document.addEventListener("error", ev => {
    const el = ev.target;
    if (el instanceof HTMLImageElement && el.dataset.tag != null) {
      const s = document.createElement("span");
      s.title = el.title;
      if (el.dataset.tag) {
        s.className = el.className + " txt";
        s.textContent = el.dataset.tag;
      } else {
        s.className = el.className + " none";
        const row = el.closest(".gp");
        if (row) row.classList.add("now");
      }
      el.replaceWith(s);
    } else if (el instanceof SVGImageElement && el.closest("#map")) {
      el.closest("#map").classList.add("nodrawing");
      el.remove();
    }
  }, true);
}

// A chart's box on the screen and the screen pixels per chart unit there. `render` measures its
// charts before it writes anything (a size read after a write makes the browser lay the page out
// there and then); a chart drawn on its own (the review page) is measured when it is drawn.
export const measured = new Map(); // svg -> { r, k }
export function measure(svg) {
  const r = svg.getBoundingClientRect();
  return { r, k: r.width && r.height ? (unitScale(svg, r) || 1) * textScale : 1 };
}
export const boxOf = svg => measured.get(svg) || measure(svg);
// the chart's size in its own units: the panel's shape, text about as large as the panel's text
export function chartSize(svg, defW, defH) {
  observe(svg);
  return unitsOf(boxOf(svg), defW, defH);
}
function unitsOf({ r, k }, defW, defH) {
  if (!r.width || !r.height) return [defW, defH];
  // a chart smaller than 320 x 120 is drawn in a larger box of the same shape (its text gets
  // smaller; the chart still fills its place instead of shrinking into the middle of it)
  const w = r.width / k, h = r.height / k;
  const s = Math.max(1, 320 / w, 120 / h);
  return [w * s, h * s];
}
// A chart whose box changed after it was drawn (the rest of its panel was written after it was
// measured, the panel came into sight) is drawn again, as the browser lays the page out
// (`onChartResize`: the dashboard's redrawing).
let redraw = () => {};
export function onChartResize(fn) { redraw = fn; }
const charts = new WeakSet();
const resized = typeof ResizeObserver === "undefined" ? null : new ResizeObserver((entries) => {
  for (const { target: svg } of entries) {
    const vb = svg.isConnected && svg.getAttribute("viewBox");
    if (!vb) continue;
    const box = measure(svg);
    if (!box.r.width || !box.r.height) continue;
    const [W, H] = unitsOf(box, 0, 0);
    if (vb !== `0 0 ${W.toFixed(1)} ${H.toFixed(1)}`) { redraw(); return; }
  }
});
function observe(svg) {
  if (resized && !charts.has(svg)) { charts.add(svg); resized.observe(svg); }
}
