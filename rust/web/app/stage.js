// The stream stage on the screen: a 1920x1080 canvas (scaled to whatever size the OBS browser
// source has) with the game and the data panels placed by the layout, the panels' text fitted to
// their boxes.
import { $ } from "./dom.js";
import { STAGE_W, STAGE_H } from "./layout_model.js";
import { mountPanels, ALL } from "./panels.js";
import { rerender, setUnitScale, setShown } from "./dashboard.js";

/// The stage's panels put up as the layout `L` says (the stream page, the layout editor): the charts
/// measured in the stage's units (the scaled stage, the panel's text size), the panels the layout
/// switched off not drawn, the stage fitted to the window (and again whenever the window changes).
export function mountStage(L) {
  mountPanels($("stage"), ALL);
  setUnitScale((el) => stageScale() * panelZoom(el));
  setShown(onStage);
  // (fitted again whenever the stage's place changes size: the window, and on the layout page the
  // top bar above it going on to another line or the side growing with the text size)
  const refit = () => { fitStage(); rerender(); };
  if (typeof ResizeObserver === "undefined") window.addEventListener("resize", refit);
  else new ResizeObserver(refit).observe($("viewport"));
  applyLayout(L);
  fitStage();
}

/// Place the panels as the layout says (`edit`: hidden panels stay hidden too).
export function applyLayout(l) {
  const stage = $("stage");
  stage.classList.remove("bg-dark", "bg-black", "bg-transparent");
  stage.classList.add("bg-" + l.bg);
  stage.style.setProperty("--stage-text", String(l.text || 1));
  l.panels.forEach((p, i) => {
    const el = stage.querySelector(`.panel[data-panel="${p.id}"]`);
    if (!el) return;
    el.classList.toggle("off", !p.on);
    el.style.left = p.x + "px";
    el.style.top = p.y + "px";
    el.style.width = p.w + "px";
    el.style.height = p.h + "px";
    el.style.zIndex = String(i + 1);
    el.style.setProperty("--z", String(p.z));
    el.style.setProperty("--a", String(p.a));
    for (const [k, v] of Object.entries(p.o || {})) el.classList.toggle("no-" + k, !v);
  });
}

/// Whether the stage shows the panel `id` (one the layout switched off is out of sight: not drawn).
export function onStage(id) {
  const el = $("p_" + id);
  return !!el && !el.classList.contains("off");
}

let scale = 1;
/// How far the stage is scaled on screen.
export const stageScale = () => scale;

/// Scale the 1920x1080 stage into its viewport (centred).
export function fitStage() {
  const vp = $("viewport");
  const stage = $("stage");
  const W = vp.clientWidth, H = vp.clientHeight;
  if (!W || !H) return scale;
  scale = Math.min(W / STAGE_W, H / STAGE_H);
  const ox = (W - STAGE_W * scale) / 2, oy = (H - STAGE_H * scale) / 2;
  stage.style.transform = `translate(${ox}px, ${oy}px) scale(${scale})`;
  document.documentElement.style.setProperty("--inv", String(1 / scale));
  return scale;
}

/// Shrink the text of block panels (the match situation, every player's numbers)
/// whose contents do not fit their box, down to 55 % of the chosen size; grow it back when there
/// is room. The gear panel shown by name is fitted too (`fitGear`).
/// Each larger size is looked at before it stays: one too large is taken back, and it is not tried
/// again while the contents and the box stay as they are (the sizes between are tried instead). The
/// players' two tables stand side by side or one under the other by the text's size, so a little
/// more text can make them twice as tall: grown there, shrunk to fit and grown again, the panel
/// flickered between the two every second or so. (Each step is measured before the page is painted:
/// none of them shows.) A panel whose contents and box did not change since it was fitted, and that
/// was fitted as far as it goes, is not measured again.
const fitSeen = new WeakMap();
export function fitText() {
  for (const id of ["score", "players"]) {
    const el = document.querySelector(`#stage .panel[data-panel="${id}"]`);
    if (!el || el.classList.contains("off")) continue;
    const inner = el.querySelector(".inner");
    const moved = changed(el, inner);
    let seen = fitSeen.get(el);
    const box = boxKey(el);
    if (seen && seen.done && !moved && seen.box === box) continue;
    if (!el.offsetHeight) continue;
    const body = id === "score" ? inner.querySelector(".sc-grid") : inner;
    const key = [el.offsetWidth, el.offsetHeight, el.style.getPropertyValue("--z"), body.innerHTML.length].join("|");
    // (`cap`: the smallest size found too large for these contents in this box)
    if (!seen || seen.key !== key) { seen = { key, cap: Infinity }; fitSeen.set(el, seen); }
    seen.box = box;
    seen.done = false;
    const set = (f) => el.style.setProperty("--fit", f.toFixed(3));
    // the room the contents have at the size set now: over 1 to spare, under 1 too large
    const room = () => {
      const fit = parseFloat(el.style.getPropertyValue("--fit")) || 1;
      const box = el.getBoundingClientRect();
      const kids = [...body.children].map(c => c.getBoundingClientRect()).filter(r => r.height > 0);
      if (!kids.length || !box.height) return null;
      const top = Math.min(...kids.map(r => r.top)), bottom = Math.max(...kids.map(r => r.bottom));
      // the inner's padding (8 px top and bottom at its text size) on screen
      const z = parseFloat(el.style.getPropertyValue("--z")) || 1;
      const pad = 16 * z * fit * (box.height / el.offsetHeight);
      return box.height / (bottom - top + pad);
    };
    let fit = parseFloat(el.style.getPropertyValue("--fit")) || 1;
    let r = room();
    if (r == null) { seen.done = true; continue; }
    // too large: smaller, in proportion
    for (let k = 0; k < 3 && r != null && r < 1 && fit > 0.55; k++) {
      seen.cap = Math.min(seen.cap, fit);
      fit = Math.max(0.55, fit * r * 0.98);
      set(fit);
      r = room();
    }
    // (too large even at the smallest size: as far as it goes)
    if (r == null || (r < 1 && fit <= 0.55)) seen.done = true;
    // room to spare: larger, a step at a time (at most a fifth more), halfway to a size found too large
    for (let k = 0; k < 4 && r >= 1; k++) {
      let next = Math.min(1, fit * Math.min(r, 1.2));
      if (seen.cap < Infinity) next = Math.min(next, (fit + seen.cap) / 2);
      if (next - fit < 0.015) { seen.done = true; break; }
      set(next);
      const r2 = room();
      if (r2 == null || r2 < 1) { seen.cap = next; set(fit); continue; }
      fit = next;
      r = r2;
    }
  }
  fitGear();
}

// Whether a panel's contents changed since this was last asked (a MutationObserver on its contents,
// made the first time; what the fitting itself changes there is told apart by `settled`).
const watched = new WeakMap(); // panel -> { mo, dirty }
function changed(el, inner) {
  let w = watched.get(el);
  if (!w) {
    w = { dirty: true, mo: null };
    w.mo = new MutationObserver(() => { w.dirty = true; });
    w.mo.observe(inner, { subtree: true, childList: true, characterData: true, attributes: true });
    watched.set(el, w);
  }
  if (w.mo.takeRecords().length) w.dirty = true;
  const d = w.dirty;
  w.dirty = false;
  return d;
}
const settled = (el) => { const w = watched.get(el); if (w) w.mo.takeRecords(); };
// the panel's box as the layout sets it (its size, its text sizes, its options): read without
// laying the page out
const boxKey = (el) => [el.style.width, el.style.height, el.style.getPropertyValue("--z"), el.parentElement && el.parentElement.style.getPropertyValue("--stage-text"), el.className.replace(/\b(sel|overflow)\b/g, "").trim()].join("|");

let gearFitted = "", gearBox = "";
/// The gear panel on a site without the icons: by name a player's gear takes more room than as
/// icons, and the box is as large as the layout says. When the rows do not fit it, the text
/// shrinks a little (to 85 % of the chosen size); if that is not enough the builds show the main
/// slots alone (as they do in a panel under 400 px, and as the icons do there) and the text
/// shrinks as far as 70 %. (With icons the panel is left as it is.)
function fitGear() {
  const el = document.querySelector('#stage .panel[data-panel="gear"]');
  if (!el || el.classList.contains("off") || !document.documentElement.classList.contains("no-icons")) return;
  const body = el.querySelector(".gear-body");
  if (!body) return;
  // (measured again only when the rows or the box changed)
  const moved = changed(el, el.querySelector(".inner"));
  const box = boxKey(el);
  if (!moved && box === gearBox && gearFitted) return;
  if (!el.offsetHeight) return;
  gearBox = box;
  const key = [el.offsetWidth, el.offsetHeight, el.style.getPropertyValue("--z"), el.className.replace(/\b(sel|overflow)\b/g, "").trim(), body.innerHTML].join("|");
  if (key === gearFitted) return;
  gearFitted = key;
  try {
    fitRows(el, body);
  } finally {
    settled(el);
  }
}
function fitRows(el, body) {
  const fits = () => {
    const box = el.getBoundingClientRect();
    const tol = 2 * (box.height / el.offsetHeight);
    for (const row of body.children) {
      const r = row.getBoundingClientRect();
      if (r.height > 0 && r.bottom > box.bottom + tol) return false;
    }
    return true;
  };
  // the largest text from `from` down to `to` at which the rows fit
  const shrink = (from, to) => {
    for (let fit = from; fit > to - 0.001; fit -= 0.05) {
      el.style.setProperty("--fit", fit.toFixed(2));
      if (fits()) return true;
    }
    return false;
  };
  // a little short of room: slightly smaller text keeps every ability on show
  body.classList.remove("mains-only");
  if (shrink(1, 0.85)) return;
  body.classList.add("mains-only");
  shrink(1, 0.7);
}

/// The panel's text size (the layout's `z`, times the whole stage's) of an element inside it.
export function panelZoom(el) {
  const p = el.closest(".panel");
  if (!p) return 1;
  const st = p.closest("#stage");
  const whole = st ? parseFloat(getComputedStyle(st).getPropertyValue("--stage-text")) || 1 : 1;
  return (parseFloat(getComputedStyle(p).getPropertyValue("--z")) || 1) * whole;
}
