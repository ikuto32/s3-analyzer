// Every control of every page, pressed. A check of the browser app that can be run again and again:
// it opens the pages in a headless browser (the Edge or Chrome installed on this PC, driven over
// its DevTools protocol; nothing is downloaded), brings each page into the states a player meets,
// and then
//   - presses every button, link, input and key the page offers and notes what answered: a control
//     that changes nothing on the page, opens nothing and asks for nothing is reported;
//   - walks the page with the Tab key: every control has to be reached and has to show where the
//     focus is;
//   - collects what the browser's console and network say (errors, failed requests);
//   - measures what a player would see as broken: the page wider than the window, text against its
//     background below WCAG AA, controls without a name, clickable things that are not controls;
//   - takes a picture of every state.
//
//   node tools/ui_check.mjs [--site dist] [--base URL] [--host URL|auto] [--live URL|auto] [--out FOLDER]
//                           [--only NAME[,NAME]] [--jobs N] [--list] [--plan] [--clip FILE] [--headed] [--keep]
//
// The states are listed in tools/ui_scenarios.mjs (`--list` prints their names). Some states build
// on what an earlier one left in the browser (a recording read, a live session): run the whole
// list, or name the earlier state too.
//
// Several browsers at once (`--jobs`): the states are run by several headless browsers, each with
// its own profile, side by side. A state that keeps what the state before it left (`fresh: false`)
// runs right after that one in the same browser, so such a chain stays in order as in one browser;
// the states of one given `s3 app` (or `s3 live`, `--host URL`) share what that program keeps and
// run as one chain too, while with `--host auto` each chain gets an `s3 app` of its own, started
// fresh. The longest chains start first (the time each state took last time is kept in the
// report's folder, `timings.json`). The report is the same as from one browser: findings and
// states in the list's order, whichever browser met them when. Then the chains that had findings
// run once more, with little else running (fresh browsers, at most three at a time): a finding met
// both times is a finding; one met only once is listed apart in the report ("1 回だけ出たこと":
// it depends on the load of the whole run or on timing) and does not fail the check
// (`--no-confirm` leaves this out: every finding of the one run counts, as with one browser).
//
// --site    the folder to serve and check (default: dist; `rust/web/app` checks the working copy
//           over dist's data: the pages first, then dist). Served without any extra header, as a
//           plain web host does. The states that need the stage drawings and the position
//           estimation (`full`) run only when the site has them (its `data/manifest.json` does not
//           name them in "without"); while they are switched off (`position::ENABLED`) no site has
//           them, and those states are left out: the check says which.
// --base    check a site that is already being served instead (for example http://127.0.0.1:8770/)
// --host    the address of a local `s3 app` to check the states that need one, or `auto`: the check
//           starts `s3 app` itself (rust/target/release/s3.exe, or `--s3 FILE`) on a free port from a
//           scratch project folder in the report's folder (its own `data/app|battles|reviews`,
//           links to the models, the test recording as its only video, an empty home folder), so
//           the pages write their layout, battles and readings there, not into the real data
//           folder; it is stopped and the folder removed when its states are done. `--live URL|auto`
//           likewise for `s3 live --http` (reading the test recording at its own speed).
// --out     where the report (report.md, report.json) and the pictures go (default: data/ui_check)
// --only    scenarios whose name holds one of these words
// --jobs    browsers side by side (default: from the PC's logical processors, how busy they are now
//           and the free memory; at most 6). 1 runs every state in one browser, in the list's order.
// --plan    print the chains and which browser would take them, then stop
// --timings the file with each state's time (read to start the longest first, written after the run;
//           default <out>/timings.json, else tools/ui_timings.json)
// --clip    a recording with a whole battle for the states that need a reading
//           (default: rust/web/app/test/clips/battle.mp4)
// --root    the project folder to check (its site, test recordings and s3.exe; default: the one this
//           script is in); --scenarios FILE: the list of states (default: ui_scenarios.mjs beside it)
// --headed  show the browser windows; --keep leaves them open at the end
// The check runs below normal priority (the browsers and programs it starts too).
// Exits 1 when something was found.
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { lowPriority } from "./low_priority.mjs";
import { startNative } from "./ui_native.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const root = path.resolve(args.includes("--root") ? args[args.indexOf("--root") + 1] : path.resolve(here, ".."));
const opt = (name, def) => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : def; };
const flag = (name) => args.includes(name);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// ------------------------------------------------------------------------------ the browser
function findBrowser() {
  const c = [
    process.env.S3_BROWSER,
    "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
    "C:/Program Files/Microsoft/Edge/Application/msedge.exe",
    "C:/Program Files/Google/Chrome/Application/chrome.exe",
    "C:/Program Files (x86)/Google/Chrome/Application/chrome.exe",
    "/usr/bin/google-chrome", "/usr/bin/chromium", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  ].filter(Boolean);
  const hit = c.find((p) => fs.existsSync(p));
  if (!hit) throw new Error("no Edge or Chrome found (set S3_BROWSER to the browser's program)");
  return hit;
}

class Browser {
  static async launch({ headed, extra = [] }) {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "s3-ui-check-"));
    const proc = spawn(findBrowser(), [
      headed ? "--window-size=1400,900" : "--headless=new",
      `--user-data-dir=${dir}`, "--remote-debugging-port=0", "--no-first-run", "--no-default-browser-check",
      "--disable-extensions", "--disable-sync", "--disable-background-networking", "--disable-component-update",
      "--disable-features=Translate,msEdgeSidebarV2,msHubApps,OptimizationHints", "--hide-scrollbars=false",
      // a capture card the page may open without asking: the browser's own test picture, or a recording
      "--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream", "--autoplay-policy=no-user-gesture-required",
      ...extra, "about:blank",
    ], { stdio: "ignore" });
    const portFile = path.join(dir, "DevToolsActivePort");
    let port = 0;
    for (let i = 0; i < 200 && !port; i++) {
      await sleep(100);
      try { port = parseInt(fs.readFileSync(portFile, "utf8").split("\n")[0], 10) || 0; } catch (e) { /* not yet */ }
    }
    if (!port) { proc.kill(); throw new Error("the browser did not start"); }
    const info = await (await fetch(`http://127.0.0.1:${port}/json/version`)).json();
    const b = new Browser();
    b.proc = proc;
    b.dir = dir;
    b.downloads = path.join(dir, "downloads");
    fs.mkdirSync(b.downloads, { recursive: true });
    b.version = info.Browser;
    await b.connect(info.webSocketDebuggerUrl);
    await b.send("Target.setDiscoverTargets", { discover: true });
    await b.send("Browser.setDownloadBehavior", { behavior: "allowAndName", downloadPath: b.downloads, eventsEnabled: true });
    return b;
  }

  connect(url) {
    this.ws = new WebSocket(url);
    this.next = 1;
    this.waiting = new Map();
    this.handlers = new Set();
    return new Promise((resolve, reject) => {
      this.ws.onopen = resolve;
      this.ws.onerror = () => reject(new Error("cannot reach the browser"));
      this.ws.onmessage = (ev) => {
        const m = JSON.parse(ev.data);
        if (m.id) {
          const w = this.waiting.get(m.id);
          this.waiting.delete(m.id);
          if (w) (m.error ? w.reject(new Error(`${w.method}: ${m.error.message}`)) : w.resolve(m.result));
        } else {
          for (const h of this.handlers) h(m);
        }
      };
    });
  }

  send(method, params = {}, sessionId) {
    const id = this.next++;
    return new Promise((resolve, reject) => {
      this.waiting.set(id, { resolve, reject, method });
      this.ws.send(JSON.stringify({ id, method, params, sessionId }));
    });
  }

  on(fn) { this.handlers.add(fn); return () => this.handlers.delete(fn); }

  async close() {
    // (the answer may never come when the browser closes its end first)
    await Promise.race([this.send("Browser.close").catch(() => {}), sleep(3000)]);
    await sleep(300);
    try { this.proc.kill(); } catch (e) { /* gone */ }
    // the browser's helper processes too (a renderer or the GPU process may outlive the main one)
    if (process.platform === "win32") {
      await new Promise((r) => { const k = spawn("taskkill", ["/PID", String(this.proc.pid), "/T", "/F"], { stdio: "ignore" }); k.on("exit", r); k.on("error", r); });
    }
    for (let i = 0; i < 10; i++) {
      try { fs.rmSync(this.dir, { recursive: true, force: true }); break; } catch (e) { await sleep(300); }
    }
  }
}

// ------------------------------------------------------------------------------ what runs in the page
// Notes what the page does, so that a press can be told to have had an answer: changes of the
// document, and the calls a page makes when it opens, saves, copies, plays or asks for something.
const PROBE = `(() => {
  if (window.__uic) return;
  const now = () => performance.now();
  // (\`gone\`: how many of the oldest records were let go: a mark counts from the first one ever)
  const rec = { muts: [], calls: [], gone: { m: 0, c: 0 } };
  const pathOf = (n) => {
    const parts = [];
    for (let e = n, k = 0; e && e.nodeType === 1 && k < 5; e = e.parentElement, k++) {
      const cls = typeof e.className === "string" ? e.className.trim().split(/\\s+/).filter(Boolean).slice(0, 2).join(".") : "";
      parts.unshift(e.tagName.toLowerCase() + (e.id ? "#" + e.id : "") + (cls ? "." + cls : ""));
      if (e.id) break;
    }
    return parts.join(">");
  };
  const mo = new MutationObserver((list) => {
    for (const m of list) {
      const el = m.target.nodeType === 1 ? m.target : m.target.parentElement;
      if (!el) continue;
      rec.muts.push({ t: now(), p: pathOf(el), k: m.type === "attributes" ? "@" + m.attributeName : m.type === "childList" ? "children" : "text" });
    }
    if (rec.muts.length > 40000) { rec.muts.splice(0, 20000); rec.gone.m += 20000; }
  });
  const watch = () => mo.observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
  watch();
  const call = (name, detail) => { rec.calls.push({ t: now(), name, d: detail == null ? "" : String(detail).slice(0, 160) }); if (rec.calls.length > 20000) { rec.calls.splice(0, 10000); rec.gone.c += 10000; } };
  const wrap = (obj, key, name, instead) => {
    try {
      const orig = obj && obj[key];
      if (typeof orig !== "function") return;
      obj[key] = function (...a) {
        call(name, a[0] && typeof a[0] === "object" ? (a[0].url || a[0].href || "") : a[0]);
        return instead ? instead.call(this, orig, a) : orig.apply(this, a);
      };
    } catch (e) { /* not ours to wrap */ }
  };
  wrap(window, "fetch", "fetch");
  wrap(window, "open", "window.open");
  wrap(navigator.clipboard, "writeText", "clipboard", () => Promise.resolve());
  wrap(navigator.mediaDevices, "getUserMedia", "getUserMedia");
  wrap(HTMLMediaElement.prototype, "play", "media.play");
  wrap(HTMLMediaElement.prototype, "pause", "media.pause");
  wrap(history, "pushState", "history");
  wrap(history, "replaceState", "history");
  wrap(HTMLDialogElement.prototype, "showModal", "dialog.open");
  wrap(HTMLDialogElement.prototype, "show", "dialog.open");
  wrap(HTMLDialogElement.prototype, "close", "dialog.close");
  wrap(Element.prototype, "requestFullscreen", "fullscreen", () => Promise.resolve());
  wrap(Element.prototype, "scrollIntoView", "scroll");
  wrap(window, "scrollTo", "scroll");
  // a file picker cannot be answered by a check: the page is told that the player closed it
  // (pickerFails: that the browser has none, so that the page falls back to a file input)
  for (const k of ["showOpenFilePicker", "showSaveFilePicker", "showDirectoryPicker"]) {
    if (typeof window[k] !== "function") continue;
    window[k] = function () {
      call("picker", k);
      return Promise.reject(new DOMException("closed by the check", window.__uic.pickerFails ? "SecurityError" : "AbortError"));
    };
  }
  for (const ev of ["change", "input", "toggle", "submit", "play", "pause", "seeked", "ratechange", "volumechange"]) {
    document.addEventListener(ev, (e) => call("event:" + ev, pathOf(e.target)), true);
  }
  let seq = 0;
  const marks = new Map();
  window.__uic = {
    rec, pathOf, pickerFails: false,
    mark() { const id = ++seq; marks.set(id, { m: rec.gone.m + rec.muts.length, c: rec.gone.c + rec.calls.length, url: location.href, active: pathOf(document.activeElement), dialogs: document.querySelectorAll("dialog[open], [role=dialog]:not([hidden])").length, sy: scrollY }); return id; },
    since(id) {
      const mk = marks.get(id);
      marks.delete(id);
      const muts = {};
      for (const m of rec.muts.slice(Math.max(0, mk.m - rec.gone.m))) muts[m.p + " " + m.k] = (muts[m.p + " " + m.k] || 0) + 1;
      return { muts, calls: rec.calls.slice(Math.max(0, mk.c - rec.gone.c)).map((c) => c.name + (c.d ? " " + c.d : "")), url: location.href !== mk.url ? location.href : "", active: pathOf(document.activeElement) !== mk.active ? pathOf(document.activeElement) : "", scrolled: Math.abs(scrollY - mk.sy) > 4 };
    },
  };
})();`;

// The controls a player can use right now, and what they are called.
const CONTROLS = `(() => {
  const u = window.__uic;
  const visible = (el) => {
    if (!el.isConnected) return false;
    const r = el.getBoundingClientRect();
    if (r.width < 1 || r.height < 1) return false;
    for (let e = el; e && e.nodeType === 1; e = e.parentElement) {
      const cs = getComputedStyle(e);
      if (cs.display === "none" || cs.visibility === "hidden" || cs.visibility === "collapse" || parseFloat(cs.opacity) < 0.05) return false;
      if (e.hasAttribute("inert")) return false;
    }
    return true;
  };
  const text = (s) => (s || "").replace(/\\s+/g, " ").trim();
  const nameOf = (el) => {
    const by = el.getAttribute("aria-labelledby");
    if (by) { const s = by.split(/\\s+/).map((id) => text((document.getElementById(id) || {}).textContent)).join(" "); if (s.trim()) return text(s); }
    if (el.getAttribute("aria-label")) return text(el.getAttribute("aria-label"));
    if (el.labels && el.labels.length) { const s = text([...el.labels].map((l) => l.textContent).join(" ")); if (s) return s; }
    if (el.tagName === "INPUT" && ["button", "submit", "reset"].includes(el.type) && el.value) return text(el.value);
    if (el.tagName === "IMG" || (el.tagName === "INPUT" && el.type === "image")) return text(el.alt);
    const own = text(el.textContent);
    if (own && !["INPUT", "SELECT", "TEXTAREA"].includes(el.tagName)) return own;
    const img = el.querySelector && el.querySelector("img[alt], svg[aria-label], [aria-label]");
    if (img) return text(img.getAttribute("alt") || img.getAttribute("aria-label"));
    return text(el.getAttribute("title")) || "";
  };
  const NATIVE = "a[href], button, input:not([type=hidden]), select, textarea, summary, video[controls], audio[controls]";
  const ROLES = "[role=button], [role=link], [role=tab], [role=menuitem], [role=checkbox], [role=radio], [role=switch], [role=slider], [role=option], [contenteditable=true], [tabindex]";
  const seen = new Set();
  const out = [];
  const add = (el, how) => {
    if (seen.has(el) || !visible(el)) return;
    seen.add(el);
    const r = el.getBoundingClientRect();
    const disabled = el.disabled === true || el.getAttribute("aria-disabled") === "true" || !!el.closest("fieldset[disabled]");
    const tag = el.tagName.toLowerCase();
    const kind = tag === "a" ? "link" : tag === "input" ? "input:" + el.type : tag === "summary" ? "summary" : ["select", "textarea", "button", "video", "audio"].includes(tag) ? tag : el.getAttribute("role") || how;
    const name = nameOf(el);
    out.push({
      el, kind, name, tag, disabled, how, path: u.pathOf(el),
      href: tag === "a" ? el.href : "", target: tag === "a" ? el.target : "",
      focusable: el.tabIndex >= 0 && !disabled,
      rect: [Math.round(r.left), Math.round(r.top), Math.round(r.width), Math.round(r.height)],
    });
  };
  for (const el of document.querySelectorAll(NATIVE)) add(el, "native");
  for (const el of document.querySelectorAll(ROLES)) { if (el.tabIndex >= 0 || el.getAttribute("role")) add(el, "role"); }
  // things that show a hand under the pointer but are not controls: they answer a click, and a
  // keyboard cannot reach them
  for (const el of document.querySelectorAll("body *")) {
    if (seen.has(el) || el.closest(NATIVE + ", " + ROLES) || el.querySelector(NATIVE)) continue;
    if (getComputedStyle(el).cursor !== "pointer") continue;
    const lab = el.closest("label");
    if (lab && lab.control) continue;
    const p = el.parentElement;
    if (p && getComputedStyle(p).cursor === "pointer" && !p.matches("body, html")) continue;
    add(el, "pointer");
  }
  // one key per control that stays the same when the page is drawn again
  const count = {};
  for (const c of out) {
    const base = c.kind + "|" + c.name.slice(0, 60) + "|" + c.path.split(">").slice(0, 2).join(">");
    count[base] = (count[base] || 0) + 1;
    c.key = base + (count[base] > 1 ? "#" + count[base] : "");
  }
  u.controls = out;
  return out.map(({ el, ...c }) => c);
})()`;

// What a player would see as broken on the page as it stands.
const MEASURE = `(() => {
  const visible = (el) => { const r = el.getBoundingClientRect(); if (r.width < 1 || r.height < 1) return false; for (let e = el; e && e.nodeType === 1; e = e.parentElement) { const cs = getComputedStyle(e); if (cs.display === "none" || cs.visibility === "hidden" || parseFloat(cs.opacity) < 0.05) return false; } return true; };
  const parse = (c) => { const m = /rgba?\\(([^)]+)\\)/.exec(c); if (!m) return null; const p = m[1].split(/[ ,/]+/).filter(Boolean).map(Number); return { r: p[0], g: p[1], b: p[2], a: p.length > 3 ? p[3] : 1 }; };
  const over = (top, under) => ({ r: top.r * top.a + under.r * (1 - top.a), g: top.g * top.a + under.g * (1 - top.a), b: top.b * top.a + under.b * (1 - top.a), a: 1 });
  const lum = (c) => { const f = (v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); }; return 0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b); };
  const ratio = (a, b) => { const x = lum(a), y = lum(b); return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05); };
  // the colour behind an element: its own and its ancestors' backgrounds, laid over each other;
  // null where a picture, a gradient or a video is behind the text (it cannot be told)
  const behind = (el) => {
    const layers = [];
    for (let e = el; e && e.nodeType === 1; e = e.parentElement) {
      const cs = getComputedStyle(e);
      if (cs.backgroundImage && cs.backgroundImage !== "none") return null;
      const c = parse(cs.backgroundColor);
      if (c && c.a > 0) { layers.push(c); if (c.a >= 0.999) break; }
    }
    let bg = { r: 17, g: 20, b: 24, a: 1 };
    const root = parse(getComputedStyle(document.documentElement).backgroundColor);
    const body = parse(getComputedStyle(document.body).backgroundColor);
    if (root && root.a > 0) bg = over(root, bg);
    if (body && body.a > 0) bg = over(body, bg);
    for (const c of layers.reverse()) bg = over(c, bg);
    return bg;
  };
  const u = window.__uic;
  const contrast = [];
  const seenC = new Set();
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    const s = n.nodeValue.replace(/\\s+/g, " ").trim();
    if (!s) continue;
    const el = n.parentElement;
    if (!el || el.closest("script, style, noscript, svg, option, [aria-hidden=true]") || !visible(el)) continue;
    if (el.closest(":disabled, [aria-disabled=true]")) continue;
    const cs = getComputedStyle(el);
    const fg0 = parse(cs.color);
    const bg = behind(el);
    if (!fg0 || !bg) continue;
    const fg = over(fg0, bg);
    const size = parseFloat(cs.fontSize), bold = parseInt(cs.fontWeight, 10) >= 700;
    const need = size >= 24 || (size >= 18.66 && bold) ? 3 : 4.5;
    const r = ratio(fg, bg);
    if (r + 0.005 < need) {
      const key = u.pathOf(el) + "|" + cs.color + "|" + Math.round(r * 10);
      if (seenC.has(key)) continue;
      seenC.add(key);
      contrast.push({ path: u.pathOf(el), text: s.slice(0, 40), ratio: Math.round(r * 100) / 100, need, color: cs.color, size });
    }
  }
  // wider than the window: the page itself, and the first things that reach past its right edge
  const vw = document.documentElement.clientWidth;
  const wide = [];
  if (document.documentElement.scrollWidth > vw + 1) {
    for (const el of document.querySelectorAll("body *")) {
      if (!visible(el)) continue;
      const r = el.getBoundingClientRect();
      if (r.right > vw + 1 && r.width < vw * 3 && !el.closest("[data-wide-ok]")) { wide.push({ path: u.pathOf(el), right: Math.round(r.right - vw) }); if (wide.length >= 5) break; }
    }
  }
  const shown = (el) => { for (let e = el; e && e.nodeType === 1; e = e.parentElement) { if (getComputedStyle(e).display === "none") return false; } return true; };
  const h1 = [...document.querySelectorAll("h1")].filter(shown).length;
  const images = [...document.querySelectorAll("img")].filter((i) => visible(i) && !i.hasAttribute("alt")).map((i) => u.pathOf(i));
  return {
    contrast, wide, pageWidth: document.documentElement.scrollWidth, windowWidth: vw,
    lang: document.documentElement.lang, title: document.title, h1,
    landmarks: { main: document.querySelectorAll("main, [role=main]").length, nav: document.querySelectorAll("nav, [role=navigation]").length, header: document.querySelectorAll("header, [role=banner]").length },
    imagesWithoutAlt: images,
  };
})()`;

// A test recording as a File in the page: `await __uicFile("battle.mp4")`. The pages' policy
// (their Content-Security-Policy) lets nothing in from another address, and a capture card is no
// request either: the recording that stands in for one comes the way a player's own file does. The
// page makes a file input and asks (the binding `__uicClip`); the check puts the file into it
// (`Page.giveClip`), as a choice in the browser's file dialog would.
const CLIP_FILE = `(() => {
  let n = 0;
  // (a recording the page has is not asked for again: the card opened a second time is there at once)
  const kept = new Map();
  window.__uicFile = (name) => {
    if (kept.has(name)) return kept.get(name);
    const got = new Promise((resolve, reject) => {
      const input = document.createElement("input");
      input.type = "file";
      input.hidden = true;
      input.id = "__uic_clip_" + (++n);
      const no = () => { input.remove(); kept.delete(name); reject(new DOMException("the test recording " + name + " did not come", "NotReadableError")); };
      const timer = setTimeout(no, 20000);
      input.addEventListener("change", () => { clearTimeout(timer); const f = input.files[0]; input.remove(); if (f) resolve(f); else no(); });
      document.documentElement.appendChild(input);
      window.__uicClip(JSON.stringify({ id: input.id, name }));
    });
    kept.set(name, got);
    return got;
  };
})();`;

// ------------------------------------------------------------------------------ one page of the browser
class Page {
  /// The folders the test recordings are in (`__uicFile` in a page takes one by its name).
  static clipRoots = [path.resolve(here, "..", "rust", "web", "app", "test", "clips")];

  static async open(browser, { width = 1280, height = 800, inject = null } = {}) {
    const p = new Page();
    p.b = browser;
    const { targetId } = await browser.send("Target.createTarget", { url: "about:blank" });
    p.targetId = targetId;
    p.sid = (await browser.send("Target.attachToTarget", { targetId, flatten: true })).sessionId;
    p.events = [];
    p.popups = [];
    p.off = browser.on((m) => p.onEvent(m));
    for (const d of ["Page", "Runtime", "Network", "Log", "DOM"]) await p.send(d + ".enable");
    await p.send("Runtime.addBinding", { name: "__uicClip" });
    await p.send("Page.addScriptToEvaluateOnNewDocument", { source: CLIP_FILE });
    // (the scenario's own script first: what it puts in the browser's place is watched like the real thing)
    if (inject) await p.send("Page.addScriptToEvaluateOnNewDocument", { source: inject });
    await p.send("Page.addScriptToEvaluateOnNewDocument", { source: PROBE });
    await p.send("Page.setInterceptFileChooserDialog", { enabled: true });
    await p.size(width, height);
    return p;
  }

  send(method, params) { return this.b.send(method, params, this.sid); }

  onEvent(m) {
    if (m.method === "Target.targetCreated" && m.params.targetInfo.type === "page" && m.params.targetInfo.openerId === this.targetId) {
      // a window the page opened: noted and closed
      this.popups.push(m.params.targetInfo.url);
      this.log("window", m.params.targetInfo.url || "(new window)");
      setTimeout(() => this.b.send("Target.closeTarget", { targetId: m.params.targetInfo.targetId }).catch(() => {}), 600);
      return;
    }
    if (m.method === "Browser.downloadWillBegin") { this.log("download", m.params.suggestedFilename); this.lastDownload = path.join(this.b.downloads, m.params.guid); return; }
    if (m.sessionId !== this.sid) return;
    const p = m.params;
    switch (m.method) {
      case "Runtime.consoleAPICalled":
        if (p.type === "error" || p.type === "assert") this.log("console", p.args.map((a) => a.value ?? a.description ?? "").join(" ").slice(0, 400));
        break;
      case "Log.entryAdded":
        // (a failed request is told by the network already)
        if (p.entry.level === "error" && !/^Failed to load resource/.test(p.entry.text)) this.log("console", `${p.entry.text} ${p.entry.url || ""}`.slice(0, 400));
        break;
      case "Runtime.exceptionThrown":
        this.log("console", ((p.exceptionDetails.exception && p.exceptionDetails.exception.description) || p.exceptionDetails.text || "exception").slice(0, 400));
        break;
      case "Network.responseReceived":
        if (p.response.status >= 400) this.log("request", `${p.response.status} ${p.response.url}`);
        break;
      case "Network.loadingFailed":
        // (blocked by the inspector: an address the state itself keeps from the page, `block`)
        if (!p.canceled && p.errorText !== "net::ERR_ABORTED" && p.blockedReason !== "inspector") this.log("request", `${p.errorText} ${this.urls.get(p.requestId) || ""}`);
        break;
      case "Network.requestWillBeSent":
        this.urls.set(p.requestId, p.request.url);
        break;
      case "Page.javascriptDialogOpening":
        this.log("dialog", `${p.type}: ${p.message}`.slice(0, 200));
        // (the check leaves a page on purpose: "leave this site?" is answered yes)
        this.send("Page.handleJavaScriptDialog", { accept: p.type === "beforeunload" || this.acceptDialogs === true }).catch(() => {});
        break;
      case "Page.fileChooserOpened":
        this.log("chooser", p.mode);
        if (this.files && this.files.length && p.backendNodeId) this.send("DOM.setFileInputFiles", { files: this.files, backendNodeId: p.backendNodeId }).catch(() => {});
        break;
      case "Page.frameNavigated":
        if (!p.frame.parentId) this.log("navigated", p.frame.url);
        break;
      case "Runtime.bindingCalled":
        if (p.name === "__uicClip") this.giveClip(p.payload).catch(() => {});
        break;
      case "Target.attachedToTarget": {
        // (`block`: a worker the page starts waits until it has been told the addresses, then runs)
        const sid = p.sessionId, worker = p.targetInfo && p.targetInfo.type === "worker";
        (async () => {
          if (worker && this.blocked) {
            await this.b.send("Network.enable", {}, sid).catch(() => {});
            await this.b.send("Network.setBlockedURLs", { urls: this.blocked }, sid).catch(() => {});
          }
          await this.b.send("Runtime.runIfWaitingForDebugger", {}, sid).catch(() => {});
        })();
        break;
      }
      default:
    }
  }

  /// Keep addresses from the page and from the workers it starts (`urls`: patterns with `*`): a
  /// request for one fails, as on a connection that dropped. (A worker asks for its files itself,
  /// and is not held by what the page was told: each is told the same before it runs.)
  async block(urls) {
    this.blocked = urls;
    await this.send("Network.setBlockedURLs", { urls });
    await this.send("Target.setAutoAttach", { autoAttach: true, waitForDebuggerOnStart: true, flatten: true });
  }

  /// The page asked for a test recording (`__uicFile`): the file goes into the input it made.
  /// (One that is not there is not given: the page's own time limit says so.)
  async giveClip(payload) {
    const { id, name } = JSON.parse(payload);
    const file = Page.clipRoots.map((d) => path.join(d, path.basename(String(name)))).find((f) => fs.existsSync(f));
    if (!file) return;
    const r = await this.send("Runtime.evaluate", { expression: `document.getElementById(${JSON.stringify(String(id))})` });
    if (r.result && r.result.objectId) await this.send("DOM.setFileInputFiles", { files: [file], objectId: r.result.objectId });
  }

  urls = new Map();
  log(kind, text) { this.events.push({ kind, text, t: Date.now() }); }
  take(kinds) { const k = new Set(kinds); const out = this.events.filter((e) => k.has(e.kind)); this.events = this.events.filter((e) => !k.has(e.kind)); return out; }

  async size(width, height) {
    this.width = width; this.height = height;
    await this.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
  }

  async goto(url, { wait = 600 } = {}) {
    this.events = this.events.filter((e) => e.kind === "console" || e.kind === "request");
    const done = this.waitFor("Page.loadEventFired", 30000);
    await this.send("Page.navigate", { url });
    await done;
    await this.idle(wait);
  }

  waitFor(method, timeout) {
    return new Promise((resolve) => {
      const off = this.b.on((m) => { if (m.sessionId === this.sid && m.method === method) { off(); clearTimeout(timer); resolve(m.params); } });
      const timer = setTimeout(() => { off(); resolve(null); }, timeout);
    });
  }

  /// Wait until the page has made no request for `quiet` ms (at most 15 s).
  async idle(quiet = 500) {
    let last = Date.now();
    const off = this.b.on((m) => { if (m.sessionId === this.sid && m.method.startsWith("Network.")) last = Date.now(); });
    const t0 = Date.now();
    while (Date.now() - last < quiet && Date.now() - t0 < 15000) await sleep(100);
    off();
  }

  async eval(expression, { awaitPromise = true } = {}) {
    const r = await this.send("Runtime.evaluate", { expression, awaitPromise, returnByValue: true, userGesture: true });
    if (r.exceptionDetails) throw new Error((r.exceptionDetails.exception && r.exceptionDetails.exception.description) || r.exceptionDetails.text);
    return r.result.value;
  }

  /// Wait until `expression` is true in the page (false when it never is within `timeout` ms).
  async until(expression, timeout = 20000, step = 200) {
    const t0 = Date.now();
    while (Date.now() - t0 < timeout) {
      // (an expression that is a promise is waited for: its answer counts, not the promise)
      try { if (await this.eval(`(async () => !!(await (${expression})))()`)) return true; } catch (e) { /* the page is loading */ }
      await sleep(step);
    }
    return false;
  }

  /// Put files into a file input, as if the player had chosen them in the browser's file dialog.
  async setFiles(selector, files) {
    const r = await this.send("Runtime.evaluate", { expression: `document.querySelector(${JSON.stringify(selector)})` });
    if (!r.result || !r.result.objectId) throw new Error(`no ${selector} on the page`);
    await this.send("DOM.setFileInputFiles", { files, objectId: r.result.objectId });
  }

  /// Press the control `selector` names with the pointer, where it is on the screen.
  async press(selector) {
    const at = await this.eval(`(() => { const e = document.querySelector(${JSON.stringify(selector)}); if (!e) return null; e.scrollIntoView({ block: "center", inline: "center" }); const r = e.getBoundingClientRect(); return r.width ? [r.left + r.width / 2, r.top + r.height / 2] : null; })()`);
    if (!at) throw new Error(`${selector} is not on the screen`);
    await this.click(at[0], at[1]);
  }

  async key(key, { shift = false } = {}) {
    const codes = { Tab: [9, "Tab"], Enter: [13, "Enter"], " ": [32, "Space"], Escape: [27, "Escape"], ArrowRight: [39, "ArrowRight"], ArrowLeft: [37, "ArrowLeft"], ArrowDown: [40, "ArrowDown"], ArrowUp: [38, "ArrowUp"], Delete: [46, "Delete"], "[": [219, "BracketLeft"], "]": [221, "BracketRight"], ",": [188, "Comma"], ".": [190, "Period"] };
    const [vk, code] = codes[key] || [key.toUpperCase().charCodeAt(0), "Key" + key.toUpperCase()];
    const base = { key, code, windowsVirtualKeyCode: vk, nativeVirtualKeyCode: vk, modifiers: shift ? 8 : 0 };
    const text = key === "Enter" ? "\r" : key.length === 1 ? key : undefined;
    await this.send("Input.dispatchKeyEvent", { type: text ? "keyDown" : "rawKeyDown", ...base, text });
    await this.send("Input.dispatchKeyEvent", { type: "keyUp", ...base });
  }

  async click(x, y) {
    await this.send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
    await this.send("Input.dispatchMouseEvent", { type: "mousePressed", x, y, button: "left", clickCount: 1 });
    await this.send("Input.dispatchMouseEvent", { type: "mouseReleased", x, y, button: "left", clickCount: 1 });
  }

  async shot(file, { full = true } = {}) {
    let clip;
    if (full) {
      const m = await this.send("Page.getLayoutMetrics");
      const s = m.cssContentSize || m.contentSize;
      clip = { x: 0, y: 0, width: Math.max(this.width, Math.ceil(s.width)), height: Math.min(12000, Math.max(this.height, Math.ceil(s.height))), scale: 1 };
    }
    const r = await this.send("Page.captureScreenshot", { format: "png", captureBeyondViewport: !!full, ...(clip ? { clip } : {}) });
    fs.writeFileSync(file, Buffer.from(r.data, "base64"));
  }

  async close() {
    this.off();
    await this.b.send("Target.closeTarget", { targetId: this.targetId }).catch(() => {});
  }
}

// ------------------------------------------------------------------------------ pressing
const SIGNAL = /^(fetch|window\.open|clipboard|getUserMedia|media\.|history|dialog\.|fullscreen|picker|event:|scroll)/;

/// What changes on the page by itself (clocks, a running analysis): paths that are not an answer.
async function quietPaths(page, ms = 1500) {
  const id = await page.eval("__uic.mark()");
  await sleep(ms);
  const r = await page.eval(`__uic.since(${id})`);
  return new Set(Object.keys(r.muts));
}

function answer(r, events, noise) {
  const out = [];
  const muts = Object.keys(r.muts).filter((k) => !noise.has(k));
  for (const e of events) out.push(e.kind === "dialog" ? `asks: ${e.text}` : e.kind === "chooser" ? "opens a file chooser" : e.kind === "download" ? `saves ${e.text}` : e.kind === "window" ? `opens ${e.text}` : e.kind === "navigated" ? `goes to ${e.text}` : `${e.kind} ${e.text}`);
  for (const c of r.calls) if (SIGNAL.test(c)) out.push(c);
  if (r.url) out.push(`address ${r.url}`);
  if (r.active) out.push(`focus on ${r.active}`);
  if (r.scrolled) out.push("scrolls");
  if (muts.length) out.push(`page changes (${muts.length}): ${muts.slice(0, 3).join("; ")}`);
  return out;
}

/// Press every control of the page as it stands. `again()` brings the page back into the state
/// when a press left it (another address, a control gone).
async function pressAll(page, sc, again, report) {
  const noise = await quietPaths(page);
  let list = await page.eval(CONTROLS);
  const keys = list.map((c) => c.key);
  const skip = sc.skip || (() => false);
  const results = [];
  for (const key of keys) {
    list = await page.eval(CONTROLS);
    let c = list.find((x) => x.key === key);
    if (!c) {
      await again();
      list = await page.eval(CONTROLS);
      c = list.find((x) => x.key === key);
      if (!c) { results.push({ key, state: "gone" }); continue; }
    }
    const base = { key, kind: c.kind, name: c.name, path: c.path };
    if (c.disabled) { results.push({ ...base, state: "disabled" }); continue; }
    if (skip(c)) { results.push({ ...base, state: "skipped" }); continue; }
    if (!c.name && c.how !== "pointer") report.problem(sc, "名前のない操作", `${c.kind} ${c.path}`);
    if (c.how === "pointer") report.problem(sc, "クリックできるが操作部品ではない(キーボードで使えない)", `${c.path} 「${c.name.slice(0, 30)}」`);
    if (c.kind === "link") {
      // a link is followed by asking for its page (the check stays on this one)
      let ok = true, note = c.href;
      if (/^https?:/.test(c.href) && new URL(c.href).origin === new URL(await page.eval("location.href")).origin) {
        const status = await page.eval(`fetch(${JSON.stringify(c.href)}, { method: "GET", cache: "no-store" }).then((r) => r.status, () => 0)`);
        ok = status >= 200 && status < 400;
        note = `${status} ${c.href}`;
        page.take(["request"]).length;
      }
      results.push({ ...base, state: ok ? "ok" : "dead", answer: [note] });
      if (!ok) report.problem(sc, "リンク先がない", `「${c.name}」 ${note}`);
      continue;
    }
    // where a pointer would land
    const i = list.indexOf(c);
    const hit = await page.eval(`(() => { const c = __uic.controls[${i}]; if (!c) return null; c.el.scrollIntoView({ block: "center", inline: "center" }); const r = c.el.getBoundingClientRect(); const x = Math.min(innerWidth - 2, Math.max(1, r.left + r.width / 2)), y = Math.min(innerHeight - 2, Math.max(1, r.top + r.height / 2)); const at = document.elementFromPoint(x, y); const ok = !!at && (at === c.el || c.el.contains(at) || at.contains(c.el) || (at.closest("label") && at.closest("label").control === c.el)); return { x, y, ok, at: at ? __uic.pathOf(at) : "", inside: r.bottom > 0 && r.top < innerHeight && r.right > 0 && r.left < innerWidth }; })()`);
    if (!hit || !hit.inside) { results.push({ ...base, state: "unreachable" }); report.problem(sc, "画面の中に出せない操作", `「${c.name}」 ${c.path}`); continue; }
    if (!hit.ok) { results.push({ ...base, state: "covered", answer: [hit.at] }); report.problem(sc, "ほかのものに覆われて押せない", `「${c.name}」 ${c.path} ← ${hit.at}`); continue; }
    page.take(["dialog", "chooser", "download", "window", "navigated"]);
    const before = await page.eval(`(() => { const e = __uic.controls[${i}].el; return [e.value, e.checked, e.open, e.selectedIndex, e.getAttribute("aria-pressed"), e.getAttribute("aria-expanded"), e.getAttribute("aria-selected")].join("|"); })()`);
    const mark = await page.eval("__uic.mark()");
    let how = "click";
    let single = false;
    if (c.kind === "select") {
      how = "choose";
      // (a list with one entry shows what is chosen; there is nothing else to choose)
      single = await page.eval(`(() => { const e = __uic.controls[${i}].el; e.focus(); if (e.options.length > 1) { e.selectedIndex = (e.selectedIndex + 1) % e.options.length; e.dispatchEvent(new Event("input", { bubbles: true })); e.dispatchEvent(new Event("change", { bubbles: true })); return false; } return true; })()`);
    } else if (/^input:(text|search|url|email|number|tel|password)$/.test(c.kind) || c.kind === "textarea") {
      how = "type";
      await page.click(hit.x, hit.y);
      await page.eval(`(() => { const e = __uic.controls[${i}].el; const v = e.type === "number" ? String((parseFloat(e.value) || 0) + 1) : (e.value || "") + "a"; const set = Object.getOwnPropertyDescriptor(e.tagName === "TEXTAREA" ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype, "value").set; set.call(e, v); e.dispatchEvent(new Event("input", { bubbles: true })); e.dispatchEvent(new Event("change", { bubbles: true })); })()`);
    } else if (c.kind === "input:range") {
      how = "slide";
      await page.eval(`(() => { const e = __uic.controls[${i}].el; e.focus(); const min = parseFloat(e.min || 0), max = parseFloat(e.max || 100), step = parseFloat(e.step) || 1; let v = parseFloat(e.value) + step * 3; if (v > max) v = parseFloat(e.value) - step * 3; if (v < min) v = min; e.value = String(v); e.dispatchEvent(new Event("input", { bubbles: true })); e.dispatchEvent(new Event("change", { bubbles: true })); })()`);
    } else {
      await page.click(hit.x, hit.y);
    }
    await sleep(sc.settle || 450);
    await page.idle(250);
    let r = null, after = before;
    try {
      r = await page.eval(`__uic.since(${mark})`);
      after = await page.eval(`(() => { const c = __uic.controls[${i}]; const e = c && c.el; if (!e || !e.isConnected) return "gone"; return [e.value, e.checked, e.open, e.selectedIndex, e.getAttribute("aria-pressed"), e.getAttribute("aria-expanded"), e.getAttribute("aria-selected")].join("|"); })()`);
    } catch (e) { /* the press left the page */ }
    const events = page.take(["dialog", "chooser", "download", "window", "navigated"]);
    const errors = page.take(["console", "request"]);
    const ans = r ? answer(r, events, noise) : events.map((e) => `${e.kind} ${e.text}`);
    if (after !== before) ans.push("its own state changes");
    if (single && !ans.length) ans.push("one entry only (nothing else to choose)");
    const state = ans.length ? "ok" : "silent";
    results.push({ ...base, state, how, answer: ans.slice(0, 6), errors: errors.map((e) => e.text) });
    if (state === "silent") report.problem(sc, "押しても何も起きない", `「${c.name}」 (${c.kind}) ${c.path}`);
    for (const e of errors) report.problem(sc, e.kind === "console" ? "コンソールのエラー" : "失敗したリクエスト", `「${c.name}」を押したあと: ${e.text}`);
    // back to the state the scenario set up: a dialog of the page closed, another address left
    const moved = !r || r.url || events.some((e) => e.kind === "navigated");
    if (moved) { await again(); continue; }
    // (the text size chosen on the top bar is kept by the browser: put back, or every state after
    // this one that keeps the browser's storage would be looked at in another size)
    if (c.kind === "select" && /(^|>)select#textsize$/.test(c.path)) {
      await page.eval(`(() => { const e = document.querySelector("#textsize"); const v = ${JSON.stringify(before.split("|")[0])}; if (e && e.value !== v) { e.value = v; e.dispatchEvent(new Event("change", { bubbles: true })); } })()`).catch(() => {});
    }
    // (a dialog the press opened is closed in every state, its own restore step or not: a modal
    // one left open covers every control after it)
    const opened = r.calls.some((x) => x.startsWith("dialog.open"));
    if (opened) await page.key("Escape");
    if (sc.restore) await sc.restore(page, c, r);
    else if (!opened && r.active) await page.key("Escape");
    const left = await page.eval(CONTROLS);
    const lost = keys.filter((k) => !left.some((x) => x.key === k)).length;
    if (lost > keys.length * 0.3) await again();
  }
  return results;
}

/// Walk the page with the Tab key: which controls the focus reaches, and whether it shows.
async function tabWalk(page, sc, report) {
  const list = await page.eval(CONTROLS);
  const want = list.filter((c) => !c.disabled && c.how !== "pointer" && c.kind !== "link:skip");
  await page.eval("(document.activeElement && document.activeElement.blur && document.activeElement.blur(), window.scrollTo(0, 0), document.body.focus())");
  const STYLE = "(e) => { const s = getComputedStyle(e); return [s.outlineStyle, s.outlineWidth, s.outlineColor, s.boxShadow, s.borderTopColor, s.borderBottomColor, s.backgroundColor, s.textDecorationLine].join(\"|\"); }";
  const plain = await page.eval(`__uic.controls.map(c => (${STYLE})(c.el))`);
  const reached = new Set(), unseen = [];
  let stuck = 0, last = -2;
  for (let k = 0; k < want.length * 2 + 12; k++) {
    await page.key("Tab");
    const at = await page.eval(`(() => { const a = document.activeElement; const i = __uic.controls.findIndex(c => c.el === a); return { i, path: a ? __uic.pathOf(a) : "", style: i >= 0 ? (${STYLE})(a) : "", inFrame: !a || a === document.body }; })()`);
    if (at.i >= 0) {
      if (!reached.has(at.i) && at.style === plain[at.i]) unseen.push(list[at.i]);
      reached.add(at.i);
    }
    // (the focus stays on one thing: a trap, or the end of what Tab reaches; a video's own controls
    // take several presses while the focus stays on the video)
    stuck = at.i === last && at.i >= 0 ? stuck + 1 : 0;
    last = at.i;
    if (stuck > (at.i >= 0 && /^(video|audio)$/.test(list[at.i].kind) ? 12 : 2)) break;
    if (reached.size >= want.length) break;
  }
  // (of a group of radio buttons, Tab stops at one)
  const radios = new Set(list.filter((c, i) => reached.has(i) && c.kind === "input:radio").map((c) => c.path.split(">").slice(0, -1).join(">")));
  const missed = want.filter((c) => !reached.has(list.indexOf(c)) && !(c.kind === "input:radio" && radios.has(c.path.split(">").slice(0, -1).join(">"))));
  for (const c of missed) report.problem(sc, "Tab キーで届かない", `「${c.name}」 (${c.kind}) ${c.path}`);
  for (const c of unseen) report.problem(sc, "フォーカスが見えない", `「${c.name}」 (${c.kind}) ${c.path}`);
  return { controls: want.length, reached: want.length - missed.length, focusShown: reached.size - unseen.length };
}

// ------------------------------------------------------------------------------ the report
// Findings are kept by state and written in the list's order (within a state, in the order they
// were met), whichever browser met them and when: a run on several browsers writes the report a
// run on one browser writes.
// After a run on several browsers, the chains with findings are run once more with little else
// running (`confirm`): a finding met both times is a finding; one met only once (only under the
// load of the whole run, or only the second time) is listed apart, as depending on load or timing.
const sameKey = (p) => `${p.scenario}|${p.kind}|${String(p.text).replace(/127\.0\.0\.1:\d+/g, "127.0.0.1:*")}`;
class Report {
  constructor(out, names) { this.out = out; this.names = names; this.found = new Map(); this.entries = new Map(); this.again = null; }
  problem(sc, kind, text) {
    if (!this.found.has(sc.name)) this.found.set(sc.name, []);
    const list = this.found.get(sc.name);
    const key = `${sc.name}|${kind}|${text}`;
    if (list.some((p) => p.key === key)) return;
    list.push({ key, scenario: sc.name, kind, text });
  }
  count(sc) { return (this.found.get(sc.name) || []).length; }
  /// Every finding of the run (in the list's order).
  get all() { return this.names.flatMap((n) => this.found.get(n) || []); }
  /// The findings: all of them, or, after a confirming run, those it met again.
  get problems() {
    if (!this.again) return this.all;
    const twice = new Set(this.again.all.map(sameKey));
    return this.all.filter((p) => twice.has(sameKey(p)));
  }
  /// After a confirming run: what only one of the two runs met, with which.
  get once() {
    if (!this.again) return [];
    const first = new Set(this.all.map(sameKey)), second = new Set(this.again.all.map(sameKey));
    return [
      ...this.all.filter((p) => !second.has(sameKey(p))).map((p) => ({ ...p, when: "all" })),
      ...this.again.all.filter((p) => !first.has(sameKey(p))).map((p) => ({ ...p, when: "again" })),
    ].sort((a, b) => this.names.indexOf(a.scenario) - this.names.indexOf(b.scenario));
  }
  get scenarios() { return this.names.filter((n) => this.entries.has(n)).map((n) => this.entries.get(n)); }
  write(meta) {
    const problems = this.problems, scenarios = this.scenarios, once = this.once;
    const lines = [`# UI check`, "", `${meta.when}  ・  ${meta.browser}  ・  ${meta.site}`, ""];
    if (meta.jobs) lines.push(`${scenarios.length} 状態  ・  ブラウザー ${meta.jobs} 個で並列  ・  ${Math.floor(meta.seconds / 60)} 分 ${meta.seconds % 60} 秒${meta.confirmed ? `(そのうち、見つかったことのある ${meta.confirmed} 個の鎖をもう一度回した確認 ${Math.round(meta.confirmSeconds)} 秒)` : ""}`, "");
    const by = {};
    for (const p of problems) (by[p.kind] = by[p.kind] || []).push(p);
    lines.push(`## 見つかったこと: ${problems.length} 件`, "");
    if (!problems.length) lines.push("なし。", "");
    for (const [kind, ps] of Object.entries(by)) {
      lines.push(`### ${kind} (${ps.length})`, "");
      for (const p of ps) lines.push(`- [${p.scenario}] ${p.text}`);
      lines.push("");
    }
    if (once.length) {
      lines.push(`## 1 回だけ出たこと: ${once.length} 件`, "", "全部を同時に回したときと、その状態をもう一度回したときの片方だけで出たもの(負荷や時間の取り方で変わる)。", "");
      for (const p of once) lines.push(`- [${p.scenario}] ${p.kind}: ${p.text}  (${p.when === "all" ? "全部を同時に回したときだけ" : "もう一度回したときだけ"})`);
      lines.push("");
    }
    lines.push("## 状態ごとの結果", "", "| 状態 | 操作 | 反応あり | 反応なし | 押せない | 使えない表示 | Tab で届く | フォーカスが見える | 写真 |", "|---|---|---|---|---|---|---|---|---|");
    for (const s of scenarios) {
      const n = (st) => s.presses.filter((p) => p.state === st).length;
      lines.push(`| ${s.name} | ${s.presses.length} | ${n("ok")} | ${n("silent")} | ${n("covered") + n("unreachable") + n("dead")} | ${n("disabled")} | ${s.tab ? `${s.tab.reached}/${s.tab.controls}` : "-"} | ${s.tab ? `${s.tab.focusShown}/${s.tab.reached}` : "-"} | ${s.shot ? `[${path.basename(s.shot)}](shots/${path.basename(s.shot)})` : ""} |`);
    }
    lines.push("");
    for (const s of scenarios) {
      lines.push(`### ${s.name}`, "", `${s.url}  (${s.width}×${s.height})`, "");
      for (const p of s.presses) lines.push(`- ${p.state === "ok" ? "○" : p.state === "silent" ? "×" : p.state === "disabled" ? "－" : p.state === "skipped" ? "・" : "△"} 「${(p.name || "").slice(0, 50)}」 (${p.kind || ""})${p.how && p.how !== "click" ? " " + p.how : ""}: ${p.state === "ok" ? (p.answer || []).slice(0, 2).join(" / ").slice(0, 200) : p.state}`);
      lines.push("");
    }
    fs.writeFileSync(path.join(this.out, "report.md"), lines.join("\n"));
    fs.writeFileSync(path.join(this.out, "report.json"), JSON.stringify({ meta, problems: problems.map(({ key, ...p }) => p), once: once.map(({ key, ...p }) => p), scenarios }, null, 1));
  }
}

// ------------------------------------------------------------------------------ the run
/// What a site has of the stage drawings (`map`) and the position estimation (`positions`): what
/// its list of files does not name in "without" (`siteDir`, a built site's folder, or asked from
/// the server at `base`); a server with no list (a local host) says it in `api/host`. One that
/// says nothing is taken to have neither.
async function sitesFeatures(base, siteDir) {
  let without = null;
  try {
    if (siteDir) without = JSON.parse(fs.readFileSync(path.join(siteDir, "data", "manifest.json"), "utf8")).without || [];
    else {
      const m = await fetch(new URL("data/manifest.json", base)).then((r) => (r.ok ? r.json() : null)).catch(() => null);
      if (m) without = m.without || [];
      else {
        const h = await fetch(new URL("api/host", base)).then((r) => (r.ok ? r.json() : null)).catch(() => null);
        if (h && h.app === "s3") without = h.without || [];
      }
    }
  } catch (e) { /* not known */ }
  if (!Array.isArray(without)) return { map: false, positions: false };
  return { map: !without.includes("stages"), positions: !without.includes("positions") };
}

async function serve(folder, more = []) {
  const roots = folder.split(",").map((f) => path.resolve(root, f.trim()));
  const proc = spawn(process.execPath, [path.join(here, "serve.mjs"), ...roots.flatMap((r) => ["--root", r]), "--port", "0", ...more], { stdio: ["ignore", "pipe", "inherit"] });
  const url = await new Promise((resolve, reject) => {
    let buf = "";
    proc.stdout.on("data", (d) => { buf += d; const m = /http:\/\/127\.0\.0\.1:(\d+)\//.exec(buf); if (m) resolve(m[0]); });
    proc.on("exit", () => reject(new Error("the file server did not start")));
    setTimeout(() => reject(new Error("the file server did not start")), 8000);
  });
  return { url, stop: () => proc.kill() };
}

// the page is there: loaded, its texts and its top bar filled (a first visit may load twice: the
// pages' service worker takes one reload)
const READY = `document.readyState === "complete" && (!document.querySelector("#lang") || document.querySelector("#lang").options.length > 0)`;

/// One state, in a browser of its own lane: brought about, looked at, pressed, walked with Tab.
/// `lane`: { browser, other (a second browser, made when a state asks for one), host, live (the
/// addresses of the native programs, when the state's chain has them) }.
async function runScenario(sc, lane, env) {
  const { ctx, report, shots, base } = env;
  const t0 = Date.now();
  const browser = lane.browser;
  const page = await Page.open(browser, { width: sc.width || 1280, height: sc.height || 800, inject: sc.inject || null });
  page.files = sc.files || null;
  // (a state whose page cannot have some of its files, as on a connection that dropped: the
  // addresses of `sc.block` fail; a request refused here is the state's own doing, not a finding)
  if (sc.block) await page.block(sc.block);
  const origin = sc.needsLive ? lane.live : sc.needsHost ? lane.host : base;
  const url = sc.url.startsWith("http") ? sc.url : new URL(sc.url, origin).href;
  // what a scenario may use: more pages of the same browser (closed when it is over), pictures
  const helpers = [];
  const shotName = (extra) => path.join(shots, (sc.name + (extra ? "." + extra : "")).replace(/[^\w.-]+/g, "_") + ".png");
  const sctx = {
    ...ctx, origin,
    async open(rel, o = {}) { const p2 = await Page.open(browser, { width: o.width || 1280, height: o.height || 800, inject: o.inject || null }); helpers.push(p2); await p2.goto(new URL(rel, origin).href); return p2; },
    // (a second browser: the states where a page of another browser (OBS) is the one capturing)
    async openElsewhere(rel, o = {}) { lane.other = lane.other || await Browser.launch({ headed: false }); const p2 = await Page.open(lane.other, { width: o.width || 1280, height: o.height || 800, inject: o.inject || null }); helpers.push(p2); await p2.goto(new URL(rel, origin).href); return p2; },
    async shot(extra, o = {}) { if (o.top !== false) await page.eval("window.scrollTo(0, 0)"); await page.shot(shotName(extra), { full: o.full !== false }); },
    downloads: browser.downloads,
    shotPath: (extra) => shotName(extra),
    /// The file the last download of `p` wrote, once it is whole (null when nothing came within 15 s).
    async waitDownload(p) {
      let last = -1;
      for (let i = 0; i < 60; i++) {
        await sleep(250);
        const f = p.lastDownload;
        const n = f && fs.existsSync(f) ? fs.statSync(f).size : -1;
        if (n > 0 && n === last) return f;
        last = n;
      }
      return null;
    },
  };
  const settle = async () => {
    await page.until(sc.ready ? `(${READY}) && (${sc.ready})` : READY, 20000);
    await sleep(350);
    await page.until(sc.ready ? `(${READY}) && (${sc.ready})` : READY, 20000);
  };
  sctx.goto = async (rel) => { await page.goto(new URL(rel, origin).href); await settle(); };
  const arrive = async () => {
    page.acceptDialogs = false;
    for (const h of helpers.splice(0)) await h.close();
    await page.goto(url);
    await settle();
    if (sc.setup) await sc.setup(page, sctx);
    await page.idle(300);
  };
  const entry = { name: sc.name, url, width: page.width, height: page.height, presses: [], tab: null, shot: null, measure: null };
  try {
    if (sc.fresh !== false) {
      // nothing kept from an earlier state: storage of the site emptied
      await page.send("Network.clearBrowserCookies").catch(() => {});
      await page.send("Storage.clearDataForOrigin", { origin: new URL(url).origin, storageTypes: "all" }).catch(() => {});
    }
    await arrive();
    for (const e of page.take(["console"])) report.problem(sc, "コンソールのエラー", e.text);
    for (const e of page.take(["request"])) report.problem(sc, "失敗したリクエスト", e.text);
    entry.shot = shotName("");
    await page.eval("window.scrollTo(0, 0)");
    await page.shot(entry.shot, { full: sc.fullShot !== false });
    const m = await page.eval(MEASURE);
    entry.measure = m;
    if (m.wide.length && !sc.wideOk) report.problem(sc, "窓より横に広い", `ページ ${m.pageWidth}px / 窓 ${m.windowWidth}px: ${m.wide.map((w) => `${w.path} (+${w.right}px)`).join(", ")}`);
    for (const c of m.contrast) report.problem(sc, "文字と背景のコントラストが足りない", `${c.ratio} (必要 ${c.need}) 「${c.text}」 ${c.path} ${c.color} ${c.size}px`);
    if (m.h1 !== 1 && !sc.noHeading) report.problem(sc, "見出し (h1) が 1 つではない", `${m.h1} 個`);
    if (sc.lang && m.lang !== sc.lang) report.problem(sc, "ページの言語の指定が表示と違う", `lang="${m.lang}" (表示は ${sc.lang})`);
    for (const i of m.imagesWithoutAlt) report.problem(sc, "代わりの文字 (alt) のない画像", i);
    if (sc.expect) for (const [what, expr] of Object.entries(sc.expect)) { if (!(await page.eval(`(async () => !!(await (${expr})))()`).catch(() => false))) report.problem(sc, "あるはずの表示がない", what); }
    if (sc.press !== false) entry.presses = await pressAll(page, sc, arrive, report);
    if (sc.after) { await arrive(); await sc.after(page, sctx, (what, ok) => { if (!ok) report.problem(sc, "操作の結果が違う", what); }); }
    if (sc.tab !== false) { await arrive(); entry.tab = await tabWalk(page, sc, report); }
    for (const e of page.take(["console"])) report.problem(sc, "コンソールのエラー", e.text);
    for (const e of page.take(["request"])) report.problem(sc, "失敗したリクエスト", e.text);
  } catch (e) {
    report.problem(sc, "確認が途中で止まった", (e && e.message) || String(e));
  }
  for (const h of helpers.splice(0)) await h.close().catch(() => {});
  entry.seconds = Math.round((Date.now() - t0) / 100) / 10;
  report.entries.set(sc.name, entry);
  if (!flag("--keep")) await page.close();
  return entry;
}

/// How busy the processors are (0-1), over `ms`.
async function busyShare(ms = 1000) {
  const a = os.cpus();
  await sleep(ms);
  const b = os.cpus();
  let idle = 0, all = 0;
  b.forEach((c, i) => { for (const k of Object.keys(c.times)) { const d = c.times[k] - a[i].times[k]; all += d; if (k === "idle") idle += d; } });
  return all > 0 ? Math.max(0, 1 - idle / all) : 0;
}

/// How many browsers side by side when not told: one per four logical processors free now (six
/// browsers kept about 12 of 32 busy on average, reading a recording or decoding a battle at 8x
/// more for a while), one per 2 GB of free memory, at most 6: the rest of the PC stays the player's.
async function defaultJobs() {
  const cpus = os.availableParallelism ? os.availableParallelism() : os.cpus().length;
  const busy = await busyShare(1000);
  const free = os.freemem();
  const jobs = Math.max(1, Math.min(6, Math.floor((cpus * (1 - busy)) / 4), Math.floor(free / 2 ** 31)));
  return { jobs, why: `${cpus} logical processors, ${Math.round(busy * 100)} % busy, ${(free / 2 ** 30).toFixed(0)} GB free` };
}

/// The states as chains that one browser runs in this order: a state that keeps what the state
/// before it left (`fresh: false`) goes on right after that one, in its browser. The states that
/// need `s3 app` share what one given server keeps (its layout file, battles, readings), likewise
/// those of `s3 live`: with an address given (`--host URL`) they are one chain; with `auto` each
/// chain gets a server of its own, started fresh, and they need not wait for each other.
/// A chain lists the states' indexes in the list's order.
function chainsOf(list, { shareHost = true, shareLive = true } = {}) {
  const parent = list.map((_, i) => i);
  const find = (x) => (parent[x] === x ? x : (parent[x] = find(parent[x])));
  const join = (a, b) => { a = find(a); b = find(b); if (a !== b) parent[Math.max(a, b)] = Math.min(a, b); };
  list.forEach((sc, i) => { if (sc.fresh === false && i > 0) join(i - 1, i); });
  for (const [key, share] of [["needsHost", shareHost], ["needsLive", shareLive]]) {
    if (!share) continue;
    const ids = list.map((sc, i) => (sc[key] ? i : -1)).filter((i) => i >= 0);
    for (const i of ids.slice(1)) join(ids[0], i);
  }
  const by = new Map();
  list.forEach((sc, i) => { const r = find(i); if (!by.has(r)) by.set(r, []); by.get(r).push(i); });
  return [...by.values()];
}

const readJson = (f) => { try { return JSON.parse(fs.readFileSync(f, "utf8")); } catch (e) { return null; } };
/// Seconds a state is thought to take before it is first timed.
const UNKNOWN_SECONDS = 40;

async function main() {
  // below normal priority for the check and every browser and program it starts (a player's own
  // analysis on the same PC goes first)
  lowPriority();
  const started = Date.now();
  const { scenarios } = await import(pathToFileURL(path.resolve(opt("--scenarios", path.join(here, "ui_scenarios.mjs")))).href);
  const out = path.resolve(root, opt("--out", "data/ui_check"));
  fs.mkdirSync(out, { recursive: true });
  const shots = path.join(out, "shots");
  const only = (opt("--only", "") || "").split(",").map((s) => s.trim()).filter(Boolean);
  let site = null, base = opt("--base", null);
  if (!base) { site = await serve(opt("--site", "dist")); base = site.url; }
  // What the site under test has of the stage drawings and the position estimation (both switched
  // off for now, `position::ENABLED`: no site has them): the states that need them run only on a
  // site that has them, and the checks of them inside other states only there.
  const siteDir = site ? opt("--site", "dist").split(",").map((f) => path.resolve(root, f.trim())).find((d) => fs.existsSync(path.join(d, "data", "manifest.json"))) || null : null;
  const has = await sitesFeatures(base, siteDir);
  const clipPath = path.resolve(root, opt("--clip", "rust/web/app/test/clips/battle.mp4"));
  // the test recordings, for the pages that are given one in place of a capture card (as a file,
  // by its name: `__uicFile` in the page, `Page.clipRoots` here; no address serves them, the
  // pages' policy would refuse one); a virtual camera's still picture for the states with OBS
  // Virtual Camera first in the list, made in the report's folder when the recordings' folder has
  // none (that folder may be another working copy's)
  const clipsDir = path.dirname(clipPath);
  const roots = [clipsDir];
  if (!fs.existsSync(path.join(clipsDir, "vcam_still.mp4"))) {
    const extra = path.join(out, "clips_extra");
    fs.mkdirSync(extra, { recursive: true });
    const still = path.join(extra, "vcam_still.mp4");
    if (!fs.existsSync(still)) spawnSync("ffmpeg", ["-v", "error", "-y", "-f", "lavfi", "-i", "color=c=0x2b2e38:s=1280x720:r=30:d=4", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-tune", "stillimage", still]);
    roots.push(extra);
  }
  Page.clipRoots = roots;
  const ctx = {
    base, host: opt("--host", null), live: opt("--live", null), root, sleep, out, serve,
    // the folders of the site under test (none when it is somebody else's server: --base), the
    // built one among them (its list of files: `data/manifest.json`), and what it has
    site: site ? opt("--site", "dist") : null, siteDir, has,
    clip: clipPath, clipName: path.basename(clipPath),
    broken: path.join(out, "not_a_recording.mp4"),
    export: path.resolve(root, "rust/web/app/test/clips/sample_export.json.gz"),
  };
  const stopServers = () => { if (site) site.stop(); };
  const everything = has.map && has.positions;
  const named = scenarios(ctx).filter((s) => (!only.length || only.some((w) => s.name.includes(w))) && (!s.needsHost || ctx.host) && (!s.needsLive || ctx.live));
  const list = named.filter((s) => !s.full || everything);
  if (list.length < named.length) console.log(`(the site under test has no ${[!has.map && "stage drawings", !has.positions && "position estimation"].filter(Boolean).join(" and no ")}: the ${named.length - list.length} states that need them are left out: ${named.filter((s) => !list.includes(s)).map((s) => s.name).join(", ")})`);
  if (flag("--list")) { for (const s of list) console.log(s.name); stopServers(); return; }

  // ---- the chains, the longest first (each state's time from the last run)
  const timingsFile = path.resolve(root, opt("--timings", path.join(out, "timings.json")));
  const known = { ...(readJson(path.join(here, "ui_timings.json")) || {}), ...(readJson(timingsFile) || {}) };
  // (a state not timed yet may be a long one: it is thought to be as long as the longest known, so
  // that it starts among the first and never holds up the end; a short one costs nothing there)
  const unknown = Math.max(UNKNOWN_SECONDS, ...Object.values(known).filter((v) => typeof v === "number"));
  const guess = (sc) => known[sc.name] ?? unknown;
  const untimed = list.filter((sc) => known[sc.name] == null).length;
  const hostOpt = opt("--host", null), liveOpt = opt("--live", null);
  const chains = chainsOf(list, { shareHost: hostOpt !== "auto", shareLive: liveOpt !== "auto" }).map((ids) => ({ ids, est: ids.reduce((a, i) => a + guess(list[i]), 0) }));
  let jobs = parseInt(opt("--jobs", "0"), 10) || 0, why = "--jobs";
  if (!jobs) ({ jobs, why } = await defaultJobs());
  jobs = Math.max(1, Math.min(jobs, chains.length));
  // (one browser: the list's order, as the check always ran; several: the longest chains first)
  if (jobs > 1) chains.sort((a, b) => b.est - a.est || a.ids[0] - b.ids[0]);
  else chains.sort((a, b) => a.ids[0] - b.ids[0]);
  if (flag("--plan")) {
    // (as the browsers would take them: each takes the longest chain left when it is free)
    const load = new Array(jobs).fill(0), took = load.map(() => []);
    for (const c of chains) { const k = load.indexOf(Math.min(...load)); took[k].push(c); load[k] += c.est; }
    console.log(`${list.length} states, ${chains.length} chains, ${jobs} browsers (${why}); expected ${Math.round(Math.max(...load) / 60)} min${untimed ? ` (${untimed} states not timed yet, counted as ${Math.round(unknown)} s each)` : ""}`);
    took.forEach((cs, k) => {
      console.log(`browser ${k + 1}: ${Math.round(load[k])} s`);
      for (const c of cs) console.log(`  ${String(Math.round(c.est)).padStart(5)} s  ${c.ids.map((i) => list[i].name).join(" > ")}`);
    });
    stopServers();
    return;
  }

  // (pictures of an earlier run are replaced: the folder holds this run's only)
  fs.rmSync(shots, { recursive: true, force: true });
  fs.mkdirSync(shots, { recursive: true });
  fs.writeFileSync(ctx.broken, "this is not a recording\n".repeat(200));
  // What needs no browser is looked at first and reported as a state of its own: what the pages
  // repeat from the catalog and from each other (their built-in texts, the top bar, their modules:
  // tools/pages.mjs), the texts' ids (tools/locales.py check), and the page modules' own tests
  // (rust/web/app/test: the names in place of icons, the capture's time line, the stream layout).
  const pagesTool = path.join(root, "tools", "pages.mjs");
  const STATIC = { name: "pages.static" };
  const withStatic = fs.existsSync(pagesTool) && (!only.length || only.some((w) => STATIC.name.includes(w)));
  const report = new Report(out, [...(withStatic ? [STATIC.name] : []), ...list.map((s) => s.name)]);
  if (withStatic) {
    const t1 = Date.now();
    const { pages } = await import(pathToFileURL(pagesTool).href);
    const r = pages(root, { check: true });
    for (const p of r.problems) report.problem(STATIC, "ページの作りが元と合わない", p);
    for (const n of r.changed) report.problem(STATIC, "ページの作りが元と合わない", `${n}: カタログの文字・上のバー・先読みの一覧のどれかが元と違う (node tools/pages.mjs で書き直す)`);
    const py = path.join(root, ".venv", process.platform === "win32" ? "Scripts/python.exe" : "bin/python");
    const runs = [
      ...(fs.existsSync(py) && fs.existsSync(path.join(root, "tools", "locales.py")) ? [["文字の ID がカタログと合わない (tools/locales.py check)", py, ["-I", path.join(root, "tools", "locales.py"), "check"]]] : []),
      ...["tags.mjs", "clock.mjs", "layout.mjs"].map((f) => path.join(root, "rust", "web", "app", "test", f)).filter((f) => fs.existsSync(f)).map((f) => [`ページの部品のテストが通らない (${path.basename(f)})`, process.execPath, [f]]),
    ];
    for (const [kind, cmd, argv] of runs) {
      const x = spawnSync(cmd, argv, { cwd: root, encoding: "utf8" });
      // (what the check said first: its findings, or the line that threw)
      if (x.status !== 0) report.problem(STATIC, kind, ((x.stdout || "") + "\n" + (x.stderr || "")).split("\n").map((l) => l.trim()).filter((l) => l && !/^at |^\^+$|^Node\.js v/.test(l)).slice(0, 8).join(" / ").slice(0, 600) || `exit ${x.status}`);
    }
    report.entries.set(STATIC.name, { name: STATIC.name, url: "rust/web/app/*.html, tools/locales.py, rust/web/app/test/*.mjs", width: 0, height: 0, presses: [], tab: null, shot: null, measure: null, seconds: Math.round((Date.now() - t1) / 100) / 10 });
    console.log(`  ${STATIC.name}: ${r.pages} pages, ${runs.length} checks, ${report.count(STATIC)} findings`);
  }
  const env = { ctx, report, shots, base };
  console.log(`${list.length} states in ${chains.length} chains on ${jobs} browser${jobs > 1 ? "s" : ""} (${why}); ${base}`);
  let version = "";
  // `s3 app` / `s3 live --http` for a chain that needs one: the address given, or started for it
  // (a folder and a log of its own: several can run at once)
  let natives = 0;
  const native = async (kind, given) => {
    if (given !== "auto") return { url: given, stop: async () => {} };
    const n = ++natives;
    return startNative(kind, { root, dir: path.join(out, `${kind}_root_${n}`), exe: opt("--s3", null) ? path.resolve(opt("--s3", null)) : null, clip: clipPath, log: path.join(out, `${kind}_${n}.log`) });
  };
  /// Run `todo` (chains) on `n` browsers of their own, each taking the next chain when free.
  const runChains = async (todo, n, env, tag = "") => {
    const queue = todo.slice();
    const lanes = [];
    const total = todo.reduce((a, c) => a + c.ids.length, 0);
    let finished = 0;
    const runLane = async (k) => {
      // (the browsers start a moment apart)
      await sleep(k * 500);
      const lane = { k, browser: null, other: null, host: null, live: null };
      lanes.push(lane);
      const say = (s) => console.log(`  ${tag}${n > 1 ? `[${k + 1}] ` : ""}${s}`);
      while (queue.length) {
        const chain = queue.shift();
        const scs = chain.ids.map((i) => list[i]);
        const servers = [];
        try {
          if (!lane.browser) {
            lane.browser = await Browser.launch({ headed: flag("--headed"), extra: (opt("--browser-args", "") || "").split(" ").filter(Boolean) });
            version = version || lane.browser.version;
          }
          if (scs.some((s) => s.needsHost)) { const s = await native("host", hostOpt); servers.push(s); lane.host = s.url; }
          if (scs.some((s) => s.needsLive)) { const s = await native("live", liveOpt); servers.push(s); lane.live = s.url; }
          for (const sc of scs) {
            const entry = await runScenario(sc, lane, env);
            finished++;
            const silent = entry.presses.filter((p) => p.state === "silent").length;
            say(`${sc.name}: ${entry.presses.length} controls, ${silent} silent, ${env.report.count(sc)} findings  (${entry.seconds.toFixed(0)} s)${n > 1 ? `  ${finished}/${total}` : ""}`);
          }
        } catch (e) {
          // (the chain could not be set up: each of its states says so)
          for (const sc of scs) {
            if (env.report.entries.has(sc.name)) continue;
            env.report.problem(sc, "確認が途中で止まった", (e && e.message) || String(e));
            env.report.entries.set(sc.name, { name: sc.name, url: sc.url, width: sc.width, height: sc.height, presses: [], tab: null, shot: null, measure: null, seconds: 0 });
            finished++;
            say(`${sc.name}: not run: ${(e && e.message) || e}`);
          }
          // (a browser that went away is started again for the next chain)
          if (lane.browser && lane.browser.proc.exitCode != null) lane.browser = null;
        } finally {
          for (const s of servers) await s.stop().catch((e) => say(`(could not stop a native program: ${e.message})`));
          lane.host = lane.live = null;
        }
      }
    };
    await Promise.all(Array.from({ length: n }, (_, k) => runLane(k)));
    if (!flag("--keep")) for (const l of lanes) { if (l.browser) await l.browser.close(); }
    for (const l of lanes) if (l.other) await l.other.close();
  };
  await runChains(chains, jobs, env);
  const firstSeconds = (Date.now() - started) / 1000;
  // each state's time, for the order of the next run (the first pass only)
  const timed = { ...(readJson(timingsFile) || {}) };
  for (const e of report.scenarios) if (e.seconds) timed[e.name] = Math.round(e.seconds);
  fs.mkdirSync(path.dirname(timingsFile), { recursive: true });
  fs.writeFileSync(timingsFile, JSON.stringify(Object.fromEntries(Object.entries(timed).sort(([a], [b]) => (a < b ? -1 : 1))), null, 1) + "\n");
  // the chains with findings once more, with little else running (fresh browsers; at most three
  // at a time): what is met again is a finding, what is not depended on the load of the whole run
  let confirmed = 0, confirmSeconds = 0;
  const withFindings = chains.filter((c) => c.ids.some((i) => report.count(list[i]) > 0));
  if (jobs > 1 && withFindings.length && !flag("--no-confirm")) {
    const t1 = Date.now();
    const again = new Report(out, report.names);
    const n2 = Math.min(3, withFindings.length);
    console.log(`the ${withFindings.length} chain${withFindings.length > 1 ? "s" : ""} with findings once more, on ${n2} browser${n2 > 1 ? "s" : ""}:`);
    const againShots = path.join(shots, "again");
    fs.mkdirSync(againShots, { recursive: true });
    await runChains(withFindings, n2, { ctx, report: again, shots: againShots, base }, "again ");
    report.again = again;
    confirmed = withFindings.length;
    confirmSeconds = (Date.now() - t1) / 1000;
  }
  const seconds = (Date.now() - started) / 1000;
  report.write({ when: new Date().toISOString(), browser: version, site: base, jobs, seconds: Math.round(seconds), firstSeconds: Math.round(firstSeconds), confirmed, confirmSeconds: Math.round(confirmSeconds) });
  const once = report.once.length;
  const whole = Math.round(seconds);
  console.log(`${report.problems.length} findings${once ? ` (and ${once} met only once: see the report)` : ""}; ${list.length} states in ${Math.floor(whole / 60)} min ${whole % 60} s on ${jobs} browser${jobs > 1 ? "s" : ""}; report: ${path.join(out, "report.md")}`);
  stopServers();
  process.exit(report.problems.length ? 1 : 0);
}

// (run as a program; as a module it lends its browser and file server to other scripts)
export { Browser, Page, serve };
if (import.meta.url === pathToFileURL(process.argv[1]).href) main().catch((e) => { console.error(e); process.exit(2); });
