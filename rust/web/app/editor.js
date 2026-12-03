// The stream layout editor: the stream stage with handles. Panels move and resize by dragging
// (snapping to the stage, the centre lines and the other panels), the sidebar switches panels on
// and off and sets their text size and background. Every change is saved at once.
//
// Two places it runs in:
//   - the layout page (layout.html) in a normal browser: the stage scaled into the window, a sample
//     battle (or the capturing page's live data) in the panels. The layout is saved in this browser, and in
//     the local host's file when the pages are served by `s3 app` (the OBS page then follows
//     within a second). On a plain web host the OBS page is another browser with its own copy:
//     the layout gets there as a layout code in the page's address, or as a file.
//   - inside the stream page itself (`embedded`): OBS's Interact window gives the page a pointer,
//     and the editor opens over the live stage. What is edited there is the OBS page's own layout.
// `hooks`: embedded, onSaved(layout), onClose(), remount() (the panels' markup again, after the
// display language changed).
import { STAGE_TEXT, PANELS, PRESETS, panelInfo, panelName, panelDesc, optLabel, presetName, presetLayout, normalize, STAGE_W, STAGE_H } from "./layout_model.js";
import { applyLayout, fitText, stageScale } from "./stage.js";
import { saveLayout, loadLayout, watchLayout, layoutCode, parseLayoutCode, downloadLayout, readLayoutFile } from "./layout_store.js";
import { rerender } from "./dashboard.js";
import { setLang, localizeDom, t, languages } from "./i18n.js";
import { langOptions } from "./shell.js";
import { appUrl, host } from "./env.js";
import { inputKinds, kindOf, devices, bare, deviceOption } from "./engine.js";
import { $, esc, setText, setClass } from "./dom.js";

const GAP = 10;
let L = null, sel = null, drag = null, saveTimer = null, saving = Promise.resolve();
let hooks = {};
let shared = false; // the layout lives in the local host's file (every browser on this PC sees it)
let watching = false;
// the layout as last read from or saved to the store: what this editor's own edits are relative to
let base = null;
const copyOf = x => JSON.parse(JSON.stringify(x));
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

export async function startEditor(layout, h) {
  hooks = h || {};
  L = normalize(layout);
  base = copyOf(L);
  shared = !!((await host()) || {}).layout;
  buildFrames();
  buildSidebar();
  apply(false);
  window.addEventListener("keydown", onKey);
  // changes made elsewhere (another editor, the input set from another page) come in here too
  if (!watching && !hooks.embedded) {
    watching = true;
    watchLayout(nl => adoptExternal(normalize(nl)), L);
  }
}

/// Take the editor off the stage again (the stream page edited in place).
/// The handles again (the panels' markup was replaced: another display language).
export function reframe() {
  if (!L) return;
  buildFrames();
  select(sel);
  apply(false);
}

export function stopEditor() {
  window.removeEventListener("keydown", onKey);
  for (const f of document.querySelectorAll(".ed-frame")) f.remove();
  for (const el of document.querySelectorAll("#stage .panel")) el.classList.remove("sel", "overflow");
  showGuides([]);
  sel = null;
  const ed = $("editor");
  ed.hidden = true;
  ed.innerHTML = "";
}

// The stored layout with this editor's own edits laid over it: an editor left open must not put
// back what was changed elsewhere in the meantime (seen live: an old editor tab saved a text size
// and dropped the capture card's audio device, and the stream lost its game sound).
function mergeOver(cur) {
  const out = copyOf(cur);
  for (const k of ["preset", "bg", "lang", "text"]) if (!same(L[k], base[k])) out[k] = L[k];
  const bp = new Map((base.panels || []).map(p => [p.id, p]));
  const sp = new Map((cur.panels || []).map(p => [p.id, p]));
  out.panels = (L.panels || []).map(p => (same(p, bp.get(p.id)) && sp.has(p.id) ? sp.get(p.id) : p));
  out.capture = { ...(cur.capture || {}) };
  const lc = L.capture || {}, bc = base.capture || {};
  for (const k of new Set([...Object.keys(lc), ...Object.keys(bc)])) {
    if (same(lc[k], bc[k])) continue;
    if (lc[k] === undefined) delete out.capture[k];
    else out.capture[k] = lc[k];
  }
  return out;
}

// what changed elsewhere and not here: the input, the language, the background (the panels stay
// as they are on the stage while they may be being dragged)
function adoptExternal(cur) {
  let changed = false;
  for (const k of ["bg", "lang", "text"]) {
    if (same(L[k], base[k]) && !same(L[k], cur[k])) { L[k] = cur[k]; changed = true; }
    base[k] = copyOf(cur[k]);
  }
  if (same(L.capture, base.capture) && !same(L.capture, cur.capture)) { L.capture = copyOf(cur.capture || {}); changed = true; }
  base.capture = copyOf(cur.capture || {});
  if (!changed) return;
  const cap = L.capture || {};
  const set = (id, v) => { const el = $(id); if (el && [...el.options].some(o => o.value === v)) el.value = v; };
  set("ed_vdev", cap.video || "");
  set("ed_adev", cap.audio || "");
  set("ed_res", cap.res || "max");
  if ($("ed_sound")) $("ed_sound").checked = cap.sound !== false;
  apply(false);
  setLang(L.lang || "ja").then(() => { localizeDom(); relabel(); rerender(); });
}

function panel(id) { return L.panels.find(p => p.id === id); }

// ------------------------------------------------------------------ stage handles
function buildFrames() {
  for (const f of document.querySelectorAll(".ed-frame")) f.remove();
  for (const el of document.querySelectorAll("#stage .panel")) {
    const id = el.dataset.panel;
    const f = document.createElement("div");
    f.className = "ed-frame";
    f.innerHTML = `<span class="ed-label">${esc(panelName(id))}</span><span class="ed-size"></span><span class="ed-warn">${esc(t("ed.warn"))}</span>` +
      ["nw", "n", "ne", "w", "e", "sw", "s", "se"].map(d => `<span class="ed-h ${d}" data-h="${d}"></span>`).join("");
    el.appendChild(f);
    f.addEventListener("pointerdown", onDown);
    f.addEventListener("pointermove", onMove);
    f.addEventListener("pointerup", onUp);
    f.addEventListener("pointercancel", onUp);
  }
  if (!buildFrames.wired) {
    buildFrames.wired = true;
    $("viewport").addEventListener("pointerdown", ev => { if (L && !ev.target.closest(".ed-frame")) select(null); });
  }
}

function onDown(ev) {
  const frame = ev.currentTarget;
  const id = frame.parentElement.dataset.panel;
  select(id);
  const p = panel(id);
  drag = { id, mode: ev.target.dataset.h || "move", sx: ev.clientX, sy: ev.clientY, start: { x: p.x, y: p.y, w: p.w, h: p.h }, moved: false };
  frame.setPointerCapture(ev.pointerId);
  ev.preventDefault();
}

function targets(id, axis) {
  const T = axis === "x" ? [0, GAP, STAGE_W / 2, STAGE_W - GAP, STAGE_W] : [0, GAP, STAGE_H / 2, STAGE_H - GAP, STAGE_H];
  for (const q of L.panels) {
    if (!q.on || q.id === id) continue;
    const a = axis === "x" ? q.x : q.y, s = axis === "x" ? q.w : q.h;
    T.push(a, a + s, a + s / 2, a - GAP, a + s + GAP);
  }
  return T;
}
// the shift that puts one of `edges` on a target (within `tol`), or null
function snapOf(edges, T, tol) {
  let best = null;
  for (const e of edges) for (const tt of T) {
    const d = tt - e;
    if (Math.abs(d) <= tol && (!best || Math.abs(d) < Math.abs(best.d))) best = { d, at: tt };
  }
  return best;
}

function onMove(ev) {
  if (!drag) return;
  const s = stageScale();
  const dx = (ev.clientX - drag.sx) / s, dy = (ev.clientY - drag.sy) / s;
  if (!drag.moved && Math.abs(dx) + Math.abs(dy) < 2 / s) return;
  drag.moved = true;
  const p = panel(drag.id);
  const st = drag.start, m = drag.mode;
  const tol = 8 / s, snap = !ev.altKey;
  const guides = [];
  let { x, y, w, h } = st;
  if (m === "move") {
    x += dx; y += dy;
    w = st.w; h = st.h;
    if (snap) {
      const gx = snapOf([x, x + w / 2, x + w], targets(p.id, "x"), tol);
      const gy = snapOf([y, y + h / 2, y + h], targets(p.id, "y"), tol);
      if (gx) { x += gx.d; guides.push(["v", gx.at]); }
      if (gy) { y += gy.d; guides.push(["h", gy.at]); }
    }
    x = Math.min(Math.max(0, x), STAGE_W - w);
    y = Math.min(Math.max(0, y), STAGE_H - h);
  } else {
    if (m.includes("e")) w = st.w + dx;
    if (m.includes("s")) h = st.h + dy;
    if (m.includes("w")) { x = st.x + dx; w = st.w - dx; }
    if (m.includes("n")) { y = st.y + dy; h = st.h - dy; }
    if (snap) {
      if (m.includes("e")) { const g = snapOf([x + w], targets(p.id, "x"), tol); if (g) { w += g.d; guides.push(["v", g.at]); } }
      if (m.includes("w")) { const g = snapOf([x], targets(p.id, "x"), tol); if (g) { x += g.d; w -= g.d; guides.push(["v", g.at]); } }
      if (m.includes("s")) { const g = snapOf([y + h], targets(p.id, "y"), tol); if (g) { h += g.d; guides.push(["h", g.at]); } }
      if (m.includes("n")) { const g = snapOf([y], targets(p.id, "y"), tol); if (g) { y += g.d; h -= g.d; guides.push(["h", g.at]); } }
    }
    // the game keeps 16:9 unless Shift is held
    if (p.id === "game" && !ev.shiftKey) {
      const r = 16 / 9;
      if (m === "e" || m === "w") h = w / r;
      else if (m === "n" || m === "s") w = h * r;
      else if (w / h > r) h = w / r; else w = h * r;
      if (m.includes("w")) x = st.x + st.w - w;
      if (m.includes("n")) y = st.y + st.h - h;
      guides.length = 0;
    }
    w = Math.max(80, w); h = Math.max(60, h);
    if (x < 0) { w += x; x = 0; }
    if (y < 0) { h += y; y = 0; }
    w = Math.min(w, STAGE_W - x); h = Math.min(h, STAGE_H - y);
  }
  Object.assign(p, { x: Math.round(x), y: Math.round(y), w: Math.round(w), h: Math.round(h) });
  showGuides(guides);
  apply(false);
}

function onUp(ev) {
  if (!drag) return;
  const moved = drag.moved;
  drag = null;
  showGuides([]);
  try { ev.currentTarget.releasePointerCapture(ev.pointerId); } catch (e) { /* already released */ }
  if (moved) { apply(true); rerender(); }
}

function showGuides(gs) {
  for (const g of document.querySelectorAll(".ed-guide")) g.remove();
  const stage = $("stage");
  for (const [k, at] of gs) {
    const d = document.createElement("div");
    d.className = "ed-guide " + k;
    if (k === "v") d.style.left = at + "px"; else d.style.top = at + "px";
    stage.appendChild(d);
  }
}

function onKey(ev) {
  if (!L) return;
  if (ev.key === "Escape" && !sel && hooks.embedded && hooks.onClose) { hooks.onClose(); return; }
  if (!sel || /^(INPUT|SELECT|TEXTAREA)$/.test(document.activeElement && document.activeElement.tagName)) return;
  const p = panel(sel);
  const step = ev.shiftKey ? 10 : 1;
  const mv = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }[ev.key];
  if (mv) {
    p.x = Math.min(Math.max(0, p.x + mv[0]), STAGE_W - p.w);
    p.y = Math.min(Math.max(0, p.y + mv[1]), STAGE_H - p.h);
    apply(true);
    ev.preventDefault();
  } else if (ev.key === "Delete" || ev.key === "Backspace") {
    p.on = false;
    select(null);
    apply(true);
    ev.preventDefault();
  } else if (ev.key === "Escape") {
    select(null);
  }
}

function select(id) {
  sel = id;
  for (const el of document.querySelectorAll("#stage .panel")) el.classList.toggle("sel", el.dataset.panel === id);
  drawList();
  drawSel();
}

// ------------------------------------------------------------------ sidebar
// the address the OBS browser source loads: the stream page, with this layout in it when the
// layout is not shared through a local host
async function streamUrl() {
  const u = new URL(appUrl("stream.html"));
  if (!shared) u.searchParams.set("l", await layoutCode(L));
  return u.href;
}

function buildSidebar() {
  const ed = $("editor");
  ed.hidden = false;
  const emb = !!hooks.embedded;
  // (the page's heading on the layout page; on the stream page the stage has its own)
  const h = emb ? "h2" : "h1";
  ed.innerHTML = `
    <${h} id="ed_title" class="edtitle">${esc(t("ed.title"))}</${h}>
    ${emb ? `<div class="tools2"><button id="ed_done" class="primary" type="button">${esc(t("ed.done"))}</button><button id="ed_side" type="button">${esc(t("ed.side"))}</button></div>` : ""}
    <div class="saved" id="ed_saved" role="status">${esc(t(emb ? "ed.saved.hint_here" : shared ? "ed.saved.hint_host" : "ed.saved.hint_local"))}</div>
    ${emb ? "" : `<div class="live off" id="ed_live">${esc(t(shared ? "ed.live.none_host" : "ed.live.none"))}</div><div class="vh" id="ed_live_say" role="status"></div>`}

    <h2>${esc(t("ed.step.arrange"))}</h2>
    <h3>${esc(t("ed.presets"))}</h3>
    <div class="presets">${PRESETS.map(p => `<button type="button" data-preset="${p.key}">${esc(presetName(p.key))}</button>`).join("")}</div>
    <h3 id="ed_panelsh">${esc(t("ed.panels"))}</h3>
    <ul class="plist" id="ed_plist" aria-labelledby="ed_panelsh"></ul>
    <h3 id="ed_selh">${esc(t("ed.selected"))}</h3>
    <div id="ed_sel"></div>
    <h3 id="ed_bgh">${esc(t("ed.bg"))}</h3>
    <div class="radio" role="radiogroup" aria-labelledby="ed_bgh">
      <label><input type="radio" name="ed_bg" value="dark"> ${esc(t("ed.bg.dark"))}</label>
      <label><input type="radio" name="ed_bg" value="black"> ${esc(t("ed.bg.black"))}</label>
      <label><input type="radio" name="ed_bg" value="transparent"> ${esc(t("ed.bg.transparent"))}</label>
    </div>
    <h3><label for="ed_text">${esc(t("ed.text"))}</label></h3>
    <select id="ed_text">${STAGE_TEXT.map(v => `<option value="${v}">${Math.round(v * 100)}%</option>`).join("")}</select>
    <div class="hint">${esc(t("ed.text.hint"))}</div>
    <h3><label for="ed_lang">${esc(t("ed.lang"))}</label></h3>
    <select id="ed_lang"></select>
    <div class="hint">${esc(t("ed.lang.hint"))}</div>

    <h2>${esc(t("ed.input"))}</h2>
    <div id="ed_devnote" class="hint"></div>
    <label class="blk" for="ed_vdev">${esc(t("ui.setup.video"))}</label><select id="ed_vdev" aria-describedby="ed_vnote"></select>
    <div id="ed_vnote" class="hint bad" hidden></div>
    <label class="blk" for="ed_adev">${esc(t("ui.setup.audio"))}</label><select id="ed_adev"></select>
    <label class="blk" for="ed_res">${esc(t("ui.setup.res"))}</label>
    <select id="ed_res"><option value="max">${esc(t("ui.setup.res.max"))}</option><option value="1080">1920×1080</option><option value="720">1280×720</option></select>
    <label style="display:block;margin-top:8px"><input type="checkbox" id="ed_sound"> ${esc(t("ed.input.sound"))}</label>

    ${emb ? "" : `<h2>${esc(t("ed.obs"))}</h2>
    <ol>
      <li>${esc(t("ed.obs.1"))}<div class="url"><code id="ed_url" tabindex="0" aria-label="${esc(t("ed.obs.url"))}"></code><button id="ed_copy" type="button">${esc(t("ed.copy"))}</button></div><a id="ed_open" class="btn small quiet" target="_blank" rel="noopener" href="./stream.html">${esc(t("ed.obs.open"))}</a></li>
      <li>${esc(t("ed.obs.2"))}</li>
      <li>${esc(t("ed.obs.3"))}</li>
      <li>${esc(t("ed.obs.4"))}</li>
      <li>${esc(t("ed.obs.5"))}</li>
      <li>${esc(t("ed.obs.6"))}</li>
      <li>${esc(t("ed.obs.7"))}</li>
      <li>${esc(t("ed.obs.8"))}</li>
    </ol>`}

    <h2>${esc(t("ed.move"))}</h2>
    <div class="hint">${esc(t(emb ? "ed.move.hint_here" : shared ? "ed.move.hint_host" : "ed.move.hint_local"))}</div>
    <div class="tools2"><button id="ed_export" type="button">${esc(t("ed.file.export"))}</button><button id="ed_import" type="button">${esc(t("ed.file.import"))}</button><input id="ed_file" type="file" accept=".json,.txt,application/json" hidden aria-label="${esc(t("ed.file.import"))}"></div>
    <label class="blk" for="ed_code">${esc(t("ed.code"))}</label>
    <textarea id="ed_code" spellcheck="false" aria-describedby="ed_codemsg"></textarea>
    <div class="tools2"><button id="ed_codecopy" type="button">${esc(t("ed.code.copy"))}</button><button id="ed_codeapply" type="button">${esc(t("ed.code.apply"))}</button></div>
    <div class="msg" id="ed_codemsg" role="status"></div>
    <div class="hint">${esc(t("ed.hint"))}</div>`;
  for (const b of ed.querySelectorAll("[data-preset]")) b.addEventListener("click", () => {
    L = presetLayout(b.dataset.preset, L.capture);
    L.lang = base.lang;
    select(null);
    apply(true);
    rerender();
  });
  for (const r of ed.querySelectorAll("input[name=ed_bg]")) r.addEventListener("change", () => { L.bg = r.value; apply(true); });
  // the whole stream page's text size (each panel's own size stays as set)
  $("ed_text").addEventListener("change", () => { L.text = parseFloat($("ed_text").value) || 1; apply(true); rerender(); });
  // the display language: the languages in locales/index.json; the stream page follows
  languages().then(list => {
    const s = $("ed_lang");
    if (!s) return;
    s.innerHTML = langOptions(list);
    s.value = L.lang || "ja";
    s.addEventListener("change", async () => {
      L.lang = s.value;
      apply(true);
      await setLang(L.lang);
      localizeDom();
      relabel();
      rerender();
    });
  });
  if (emb) {
    $("ed_done").addEventListener("click", () => hooks.onClose && hooks.onClose());
    $("ed_side").addEventListener("click", () => ed.classList.toggle("left"));
  } else {
    $("ed_copy").addEventListener("click", async () => {
      const url = await streamUrl();
      try { await navigator.clipboard.writeText(url); $("ed_copy").textContent = t("ed.copied"); } catch (e) { $("ed_copy").textContent = t("ed.copy_select"); }
      setTimeout(() => { if ($("ed_copy")) $("ed_copy").textContent = t("ed.copy"); }, 1500);
    });
  }
  $("ed_export").addEventListener("click", () => downloadLayout(L));
  $("ed_import").addEventListener("click", () => $("ed_file").click());
  $("ed_file").addEventListener("change", async () => {
    const f = $("ed_file").files[0];
    $("ed_file").value = "";
    if (!f) return;
    const nl = await readLayoutFile(f);
    takeLayout(nl);
  });
  $("ed_codecopy").addEventListener("click", async () => {
    const code = await layoutCode(L);
    $("ed_code").value = code;
    try { await navigator.clipboard.writeText(code); $("ed_codemsg").textContent = t("ed.copied"); } catch (e) { $("ed_code").select(); $("ed_codemsg").textContent = t("ed.copy_select"); }
  });
  $("ed_codeapply").addEventListener("click", async () => {
    // a layout code, or the stream page's whole address with one in it
    let txt = $("ed_code").value.trim();
    const m = /[?&]l=([^&#\s]+)/.exec(txt);
    if (m) txt = decodeURIComponent(m[1]);
    takeLayout(await parseLayoutCode(txt));
  });
  const cap = () => L.capture || (L.capture = {});
  $("ed_vdev").addEventListener("change", () => { cap().video = $("ed_vdev").value; vnote(); apply(true); });
  $("ed_adev").addEventListener("change", () => { cap().audio = $("ed_adev").value; apply(true); });
  $("ed_res").addEventListener("change", () => { cap().res = $("ed_res").value; apply(true); });
  $("ed_sound").addEventListener("change", () => { cap().sound = $("ed_sound").checked; apply(true); });
  fillDevices(false);
  refreshUrl();
}

// a layout from a file or a code replaces this one (its input settings too)
function takeLayout(nl) {
  const msg = $("ed_codemsg");
  if (!nl) { msg.textContent = t("ed.code.bad"); return; }
  L = normalize(nl);
  select(null);
  fillDevices(false);
  apply(true);
  setLang(L.lang || "ja").then(() => { localizeDom(); relabel(); rerender(); });
  msg.textContent = t("ed.code.applied");
}

// the sidebar and the handles again, in the language just chosen
function relabel() {
  const left = $("editor").classList.contains("left");
  if (hooks.remount) hooks.remount();
  buildFrames();
  buildSidebar();
  $("editor").classList.toggle("left", left);
  select(sel);
  apply(false);
}

let urlTimer = null;
function refreshUrl() {
  clearTimeout(urlTimer);
  urlTimer = setTimeout(async () => {
    const el = $("ed_url");
    if (!el) return;
    const url = await streamUrl();
    el.textContent = url;
    if ($("ed_open")) $("ed_open").href = url;
  }, 300);
}

function drawList() {
  const ul = $("ed_plist");
  if (!ul) return;
  const had = document.activeElement && ul.contains(document.activeElement) ? [document.activeElement.closest("li").dataset.id, document.activeElement.tagName] : null;
  // always in the same order (which panel lies over which is changed with 「いちばん前へ」). A panel
  // on the stage is chosen with its button; one that is not shown has its name as the box's label
  const order = PANELS.map(i => panel(i.id)).filter(Boolean);
  ul.innerHTML = order.map(p => {
    const name = `${esc(panelName(p.id))}<small>${esc(panelDesc(p.id))}</small>`;
    return `<li data-id="${p.id}" class="${sel === p.id ? "sel" : ""}${p.on ? "" : " off"}"><input type="checkbox" id="ed_show_${p.id}" aria-label="${esc(t("ed.show", { name: panelName(p.id) }))}" ${p.on ? "checked" : ""}>` +
      (p.on ? `<button type="button" aria-pressed="${sel === p.id}">${name}</button>` : `<label for="ed_show_${p.id}">${name}</label>`) + `</li>`;
  }).join("");
  for (const li of ul.querySelectorAll("li")) {
    const id = li.dataset.id;
    li.querySelector("input").addEventListener("change", ev => {
      panel(id).on = ev.target.checked;
      if (ev.target.checked) select(id); else if (sel === id) select(null); else drawList();
      apply(true);
      rerender();
    });
    const b = li.querySelector("button");
    if (b) b.addEventListener("click", () => select(sel === id ? null : id));
  }
  // (the list is drawn again on every selection: the focus stays where it was)
  if (had) {
    const el = ul.querySelector(`li[data-id="${had[0]}"] ${had[1] === "INPUT" ? "input" : "button"}`);
    if (el) el.focus(); else { const alt = ul.querySelector(`li[data-id="${had[0]}"] input`); if (alt) alt.focus(); }
  }
}

function drawSel() {
  const box = $("ed_sel");
  if (!box) return;
  const p = sel && panel(sel);
  $("ed_selh").textContent = p ? t("ed.selected.name", { name: panelName(p.id) }) : t("ed.selected");
  if (!p) { box.innerHTML = `<div class="none">${esc(t("ed.selected.none"))}</div>`; return; }
  const info = panelInfo(p.id);
  const isGame = p.id === "game";
  box.innerHTML = `
    <div class="grid2">
      <label for="ed_x">${esc(t("ed.x"))}</label><input type="number" id="ed_x" value="${p.x}" min="0" max="${STAGE_W}">
      <label for="ed_y">${esc(t("ed.y"))}</label><input type="number" id="ed_y" value="${p.y}" min="0" max="${STAGE_H}">
      <label for="ed_w">${esc(t("ed.w"))}</label><input type="number" id="ed_w" value="${p.w}" min="80" max="${STAGE_W}">
      <label for="ed_h">${esc(t("ed.h"))}</label><input type="number" id="ed_h" value="${p.h}" min="60" max="${STAGE_H}">
    </div>
    ${isGame ? "" : `<div class="slider"><label for="ed_z">${esc(t("ed.z"))}</label><input type="range" id="ed_z" min="0.6" max="2.4" step="0.05" value="${p.z}"><span id="ed_zv">${Math.round(p.z * 100)}%</span></div>
    <div class="slider"><label for="ed_a">${esc(t("ed.a"))}</label><input type="range" id="ed_a" min="0" max="1" step="0.05" value="${p.a}"><span id="ed_av">${Math.round(p.a * 100)}%</span></div>`}
    ${info.opts.length ? `<div class="opts">${info.opts.map(o => `<label><input type="checkbox" data-opt="${o.k}" ${p.o[o.k] ? "checked" : ""}> ${esc(optLabel(p.id, o.k))}</label>`).join("")}</div>` : ""}
    <div class="btns"><button id="ed_front" type="button">${esc(t("ed.front"))}</button><button id="ed_back" type="button">${esc(t("ed.back"))}</button>${isGame ? `<button id="ed_fill" type="button">${esc(t("ed.fill"))}</button>` : ""}<button id="ed_hide" type="button">${esc(t("ed.hide"))}</button></div>`;
  const numIn = (id, k) => $(id).addEventListener("change", () => {
    const v = parseInt($(id).value, 10);
    if (isNaN(v)) return;
    p[k] = v;
    Object.assign(p, normalize({ panels: [p] }).panels.find(q => q.id === p.id));
    apply(true);
    rerender();
  });
  numIn("ed_x", "x"); numIn("ed_y", "y"); numIn("ed_w", "w"); numIn("ed_h", "h");
  if (!isGame) {
    $("ed_z").addEventListener("input", () => { p.z = parseFloat($("ed_z").value); $("ed_zv").textContent = Math.round(p.z * 100) + "%"; apply(false); });
    $("ed_z").addEventListener("change", () => { apply(true); rerender(); });
    $("ed_a").addEventListener("input", () => { p.a = parseFloat($("ed_a").value); $("ed_av").textContent = Math.round(p.a * 100) + "%"; apply(false); });
    $("ed_a").addEventListener("change", () => apply(true));
  }
  for (const c of box.querySelectorAll("[data-opt]")) c.addEventListener("change", () => { p.o[c.dataset.opt] = c.checked; apply(true); rerender(); });
  $("ed_front").addEventListener("click", () => { L.panels = L.panels.filter(q => q !== p).concat([p]); apply(true); });
  $("ed_back").addEventListener("click", () => { L.panels = [p].concat(L.panels.filter(q => q !== p)); apply(true); });
  if (isGame) $("ed_fill").addEventListener("click", () => { Object.assign(p, { x: 0, y: 0, w: STAGE_W, h: STAGE_H }); apply(true); rerender(); });
  $("ed_hide").addEventListener("click", () => { p.on = false; select(null); apply(true); rerender(); });
}

function drawSizes() {
  for (const p of L.panels) {
    const el = document.querySelector(`#stage .panel[data-panel="${p.id}"] .ed-size`);
    if (el) el.textContent = `${p.x}, ${p.y}  ${p.w}×${p.h}`;
  }
  if (sel) {
    const p = panel(sel);
    for (const [id, k] of [["ed_x", "x"], ["ed_y", "y"], ["ed_w", "w"], ["ed_h", "h"]]) {
      const el = $(id);
      if (el && document.activeElement !== el) el.value = p[k];
    }
  }
}

function apply(save) {
  applyLayout(L);
  fitText();
  drawSizes();
  for (const r of document.querySelectorAll("input[name=ed_bg]")) r.checked = r.value === L.bg;
  const tx = $("ed_text");
  if (tx) {
    // (a size between the listed ones, from a layout file: the nearest one)
    const near = STAGE_TEXT.reduce((a, v) => (Math.abs(v - (L.text || 1)) < Math.abs(a - (L.text || 1)) ? v : a), 1);
    if (document.activeElement !== tx) tx.value = String(near);
  }
  if (!document.querySelector("#ed_plist li")) drawList();
  if (save) scheduleSave();
}

function scheduleSave() {
  clearTimeout(saveTimer);
  const el = $("ed_saved");
  if (el) { el.textContent = t("ed.saved.saving"); el.className = "saved"; }
  saveTimer = setTimeout(() => {
    saving = saving.then(async () => {
      // laid over the stored layout, so only what was edited here changes
      const cur = hooks.embedded ? null : await loadLayout();
      const copy = cur ? normalize(mergeOver(normalize(cur))) : copyOf(L);
      const ok = await saveLayout(copy);
      if (ok) {
        // what came from the store is this editor's now too (panel objects kept: a drag holds them)
        base = copyOf(copy);
        L.capture = copyOf(copy.capture || {});
        L.lang = copy.lang;
        L.bg = copy.bg;
        L.preset = copy.preset;
        for (const cp of copy.panels || []) {
          const lp = L.panels.find(p => p.id === cp.id);
          if (lp && !same(lp, cp)) Object.assign(lp, copyOf(cp));
        }
      }
      const s = $("ed_saved");
      if (s) {
        s.textContent = t(ok ? (hooks.embedded ? "ed.saved.ok_here" : shared ? "ed.saved.ok_host" : "ed.saved.ok_local") : "ed.saved.failed");
        s.className = "saved " + (ok ? "ok" : "bad");
      }
      refreshUrl();
      if (hooks.onSaved) hooks.onSaved(copy);
    });
  }, 250);
}

// ------------------------------------------------------------------ capture devices (by name: the
// OBS page has its own device ids)
async function fillDevices(askFirst) {
  // (asked for the picture and the sound: in use by OBS or denied, the names may still be listed;
  // best first: capture cards, then the devices not known, webcams, virtual cameras marked)
  let d = { video: [], audio: [] };
  try { d = await devices(askFirst, { audio: true }); } catch (e) { /* no media devices */ }
  if (!$("ed_vdev")) return;
  kinds = await inputKinds();
  const vs = d.video.filter(x => x.label).map(x => bare(x.label));
  const as = d.audio.filter(x => x.label).map(x => bare(x.label));
  const cap = L.capture || {};
  const keep = (list, v) => (v && !list.includes(v) ? [v].concat(list) : list);
  const vlist = keep([...new Set(vs)], cap.video), alist = keep([...new Set(as)], cap.audio);
  $("ed_vdev").innerHTML = `<option value="">${esc(t("ed.input.none_video"))}</option>` + vlist.map(v => deviceOption(v, v, kindOf(v, kinds) === "virtual")).join("");
  $("ed_adev").innerHTML = `<option value="">${esc(t("ui.setup.none"))}</option>` + alist.map(v => deviceOption(v, v, false)).join("");
  $("ed_vdev").value = cap.video || "";
  vnote();
  $("ed_adev").value = cap.audio || "";
  $("ed_res").value = cap.res || "max";
  $("ed_sound").checked = cap.sound !== false;
  const note = $("ed_devnote");
  if (!vs.length && !as.length) {
    note.innerHTML = `${esc(t("ed.input.ask"))} <button id="ed_devask" type="button">${esc(t("ed.input.ask_button"))}</button>`;
    $("ed_devask").addEventListener("click", () => fillDevices(true));
  } else {
    note.textContent = t(hooks.embedded ? "ed.input.note_here" : "ed.input.note");
  }
}

// a virtual camera chosen for the stream page: inside OBS it would read OBS's own output
let kinds = { virtual: [], camera: [], capture: [] };
function vnote() {
  const v = $("ed_vdev").value, el = $("ed_vnote");
  const virt = !!v && kindOf(v, kinds) === "virtual";
  el.hidden = !virt;
  el.textContent = virt ? t("ed.input.virtual_note", { name: v }) : "";
}

/// Mark panels whose contents do not fit (lists and tables keep their newest rows on purpose; a
/// table that is too wide for its panel counts). Looked at again when something on the stage
/// changed (and every few seconds, for what moves without a change: a picture that loaded); every
/// panel is measured first and marked after, so the page is laid out once.
let fitWatch = null, fitAt = 0;
export function checkFit() {
  const stage = $("stage");
  if (!stage) return;
  if (!fitWatch || fitWatch.stage !== stage) {
    if (fitWatch) fitWatch.mo.disconnect();
    fitWatch = { stage, dirty: true, mo: null };
    const w = fitWatch;
    w.mo = new MutationObserver(() => { w.dirty = true; });
    w.mo.observe(stage, { subtree: true, childList: true, characterData: true, attributes: true });
  }
  if (fitWatch.mo.takeRecords().length) fitWatch.dirty = true;
  const now = performance.now();
  if (!fitWatch.dirty && now - fitAt < 5000) return;
  fitWatch.dirty = false;
  fitAt = now;
  const marks = [];
  for (const el of stage.querySelectorAll(".panel")) {
    const id = el.dataset.panel;
    if (id === "game" || el.classList.contains("off")) { marks.push([el, false]); continue; }
    const inner = el.querySelector(".inner");
    let over = false;
    if (id === "deaths" || id === "session") {
      const tb = el.querySelector("table");
      over = tb.scrollWidth > inner.clientWidth + 2;
    } else if (id !== "advice") {
      // what is drawn past the panel's edges (scrollHeight counts padding oddly in a zoomed box)
      const box = el.getBoundingClientRect();
      const tol = 2 * (box.height / Math.max(1, el.offsetHeight));
      for (const d of inner.querySelectorAll("*")) {
        // a chart clips its own drawing
        if (d.ownerSVGElement) continue;
        const r = d.getBoundingClientRect();
        if (r.height > 0 && (r.bottom > box.bottom + tol || r.top < box.top - tol || r.right > box.right + tol)) { over = true; break; }
      }
    }
    marks.push([el, over]);
  }
  for (const [el, over] of marks) el.classList.toggle("overflow", over);
  // (its own marks are nothing to look at again)
  fitWatch.mo.takeRecords();
}

/// Status line of the capturing page: `age` ms since its last state, its input message.
export function showLive(age, input, inputOk, sample) {
  const el = $("ed_live");
  if (!el) return;
  // (twice a second: written when it changed)
  let kind;
  if (age == null || age > 6000) {
    kind = sample ? "none" : "stopped";
    setClass(el, "live off");
    setText(el, t(sample ? (shared ? "ed.live.none_host" : "ed.live.none") : "ed.live.stopped"));
  } else {
    kind = `on ${inputOk === false ? "off" : "on"} ${input || ""}`;
    setClass(el, "live " + (inputOk === false ? "off" : "on"));
    setText(el, t("ed.live.on", { input: input || t("ed.live.analysing"), age: (age / 1000).toFixed(1) }));
  }
  // (a screen reader is told when the line says another thing, not at every tick of its seconds)
  const say = $("ed_live_say");
  if (say && say.dataset.kind !== kind) { say.dataset.kind = kind; say.textContent = el.textContent; }
}
